"""
Submixr 界面截图工具（CDP 方式）。

# 为什么用浏览器而不是截 Tauri 窗口

Submixr 的界面是 WebView2 渲染的纯 Web（Svelte + Tailwind），而 Tauri 窗口截图有四个坑：

1. `PrintWindow(PW_RENDERFULLCONTENT)` 在 `transparent:true` 的窗口上**返回全黑**
2. 屏幕抓取会被其他窗口遮挡（终端、IDE 一直在前台）
3. `SetForegroundWindow` 受系统限制，`alwaysOnTop` 也压不过某些窗口
4. DPI 缩放（本机 125%）下窗口逻辑尺寸与物理尺寸不一致，裁剪容易错位

改走浏览器 + CDP 后：
- 截图来自 **DOM 渲染结果**，与任何窗口无关
- 可精确指定视口尺寸与 `deviceScaleFactor`（2x 出高清图）
- 可切换多个状态（主界面 / 抽屉 / 配方 / 空状态）
- Vite HMR 下改样式即时生效

# 前提

1. `cd apps/desktop && npm run dev`（Vite 在 1420）
2. 前端 `lib/api.ts` 在没有 Tauri 注入时会自动切到 `mock-ipc.ts`

# 用法

```powershell
# 全套
python scripts/ui-audit/shot_web.py

# 只截主界面，2x 高清
python scripts/ui-audit/shot_web.py --states main --scale 2

# 高一点，看完整内容
python scripts/ui-audit/shot_web.py --width 380 --height 700
```
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

try:
    import websocket  # type: ignore
except ImportError:
    print("需要 websocket-client：python -m pip install websocket-client", file=sys.stderr)
    sys.exit(2)


# ---------------------------------------------------------------------------
# 常量
# ---------------------------------------------------------------------------

EDGE_CANDIDATES = [
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
]

CDP_PORT = 9223


# ---------------------------------------------------------------------------
# 工具
# ---------------------------------------------------------------------------

def find_edge() -> str:
    for p in EDGE_CANDIDATES:
        if os.path.isfile(p):
            return p
    raise SystemExit("找不到 msedge.exe，请修改 EDGE_CANDIDATES")


def wait_cdp(port: int, timeout_s: float = 15.0) -> dict:
    """轮询等 CDP 就绪（不固定 sleep，更可靠）。"""
    deadline = time.time() + timeout_s
    last_err: Exception | None = None
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version", timeout=2) as r:
                return json.load(r)
        except Exception as e:  # noqa: BLE001
            last_err = e
            time.sleep(0.25)
    raise SystemExit(f"CDP 端口 {port} 未就绪：{last_err}")


def find_page_tab(port: int, needles: tuple[str, ...] = ("localhost", "127.0.0.1")) -> dict:
    """找到 Vite 页面的 tab（不是扩展页、不是 edge:// 页面）。"""
    deadline = time.time() + 15
    while time.time() < deadline:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=2) as r:
            tabs = json.load(r)
        page = next(
            (t for t in tabs
             if t.get("type") == "page" and any(n in t.get("url", "") for n in needles)),
            None,
        )
        if page:
            return page
        time.sleep(0.3)
    urls = [t.get("url") for t in tabs]
    raise SystemExit(f"找不到页面 tab。现有：{urls}")


class Cdp:
    """极简 CDP 客户端（只用到截图和 evaluate 两个能力）。"""

    def __init__(self, ws_url: str):
        self.ws = websocket.create_connection(ws_url, timeout=40)
        self._id = 0

    def send(self, method: str, params: dict | None = None) -> dict:
        self._id += 1
        mid = self._id
        self.ws.send(json.dumps({"id": mid, "method": method, "params": params or {}}))
        while True:
            msg = json.loads(self.ws.recv())
            if msg.get("id") == mid:
                return msg.get("result", {})
            # 忽略事件通知（我们没订阅，但保险）

    def eval_js(self, expr: str):
        r = self.send("Runtime.evaluate", {
            "expression": expr,
            "returnByValue": True,
            "awaitPromise": True,
        })
        return r.get("result", {}).get("value")

    def shot(self, path: Path) -> int:
        r = self.send("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})
        data = base64.b64decode(r["data"])
        path.write_bytes(data)
        return len(data)

    def close(self):
        try:
            self.ws.close()
        except Exception:  # noqa: BLE001
            pass


# ---------------------------------------------------------------------------
# 各状态的动作（JS 片段）
# ---------------------------------------------------------------------------

JS_CLICK_BY_TEXT = """
(() => {
  const target = %s;
  const btns = [...document.querySelectorAll('button')];
  const b = btns.find(x => (x.textContent || '').trim() === target);
  if (!b) return 'notfound:' + target;
  b.click();
  return 'clicked:' + target;
})()
"""

JS_CLICK_CONTAINS = """
(() => {
  const target = %s;
  const btns = [...document.querySelectorAll('button')];
  const b = btns.find(x => (x.textContent || '').trim().includes(target));
  if (!b) return 'notfound:' + target;
  b.click();
  return 'clicked:' + target;
})()
"""


def jstr(s: str) -> str:
    """把 Python 字符串转成 JS 字符串字面量。"""
    return json.dumps(s, ensure_ascii=False)


# ---------------------------------------------------------------------------
# 主流程
# ---------------------------------------------------------------------------

def main() -> int:
    ap = argparse.ArgumentParser(description="Submixr 界面截图（CDP 方式）")
    ap.add_argument("--states", nargs="+",
                    default=["main", "drawer", "profiles", "empty"],
                    help="要截的状态：main / drawer / profiles / empty")
    ap.add_argument("--width", type=int, default=380, help="视口宽（逻辑像素）")
    ap.add_argument("--height", type=int, default=620, help="视口高（逻辑像素）")
    ap.add_argument("--scale", type=int, default=2, help="设备像素比，2=高清")
    ap.add_argument("--url", default="http://localhost:1420/", help="Vite dev server")
    ap.add_argument("--out", default="out/ui-browser", help="输出目录（相对仓库根）")
    ap.add_argument("--settle", type=int, default=1500, help="每步稳定等待（毫秒）")
    args = ap.parse_args()

    repo = Path(__file__).resolve().parents[2]
    out_dir = (repo / args.out)
    out_dir.mkdir(parents=True, exist_ok=True)

    # ---- 1. 检查 dev server ----
    try:
        with urllib.request.urlopen(args.url, timeout=5) as r:
            print(f"OK  dev server 可达（HTTP {r.status}）")
    except Exception as e:  # noqa: BLE001
        print(f"!!  dev server 不可达：{args.url}\n    {e}\n"
              f"    请先运行：cd apps/desktop; npm run dev", file=sys.stderr)
        return 1

    edge = find_edge()
    print(f"OK  Edge: {edge}")

    prof = tempfile.mkdtemp(prefix="submixr-shot-")
    proc = subprocess.Popen(
        [
            edge,
            "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
            "--disable-extensions", "--disable-sync", "--no-default-browser-check",
            "--disable-background-networking", "--disable-component-update",
            f"--remote-debugging-port={CDP_PORT}",
            f"--user-data-dir={prof}",
            f"--window-size={args.width},{args.height}",
            f"--app={args.url}",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )

    cdp: Cdp | None = None
    try:
        ver = wait_cdp(CDP_PORT)
        print(f"OK  CDP 就绪（{ver.get('Browser')}）")

        tab = find_page_tab(CDP_PORT)
        print(f"OK  页面：{tab.get('url')}")

        cdp = Cdp(tab["webSocketDebuggerUrl"])
        cdp.send("Page.enable")
        cdp.send("Runtime.enable")
        cdp.send("Emulation.setDeviceMetricsOverride", {
            "width": args.width, "height": args.height,
            "deviceScaleFactor": args.scale, "mobile": False,
        })
        time.sleep(args.settle / 1000.0)

        # ---- 2. 逐状态截图 ----
        for state in args.states:
            print(f"\n>>> 截图状态：{state}")

            if state == "main":
                # 主界面：**不要点任何按钮**。
                #
                # 踩过的坑：早期版本无条件点 `<<`，触发 `toggleDrawer` →
                # Rust 侧改窗口宽度 + 前端切布局，在浏览器里没有 Tauri 窗口，
                # 结果整页变成白屏，截图全白（5 KB）。
                #
                # 正确做法：先检查抽屉是否真的展开，只在展开时收起。
                expanded = cdp.eval_js("""
                (() => {
                  const d = document.querySelector('.drawer');
                  if (!d) return 'no-drawer';
                  const w = d.getBoundingClientRect().width;
                  return w > 100 ? 'expanded' : 'collapsed';
                })()
                """)
                print(f"    抽屉状态：{expanded}")
                if expanded == "expanded":
                    cdp.eval_js(JS_CLICK_BY_TEXT % jstr("<<"))
                    time.sleep(0.8)

            elif state == "drawer":
                r = cdp.eval_js(JS_CLICK_BY_TEXT % jstr(">>"))
                print(f"    抽屉触发：{r}")
                time.sleep(1.2)

            elif state == "profiles":
                r = cdp.eval_js(JS_CLICK_CONTAINS % jstr("配方"))
                print(f"    配方触发：{r}")
                time.sleep(1.0)

            elif state == "empty":
                r = cdp.eval_js("""
                (() => {
                  // mock 层导出 __mockAppsOverride 时才能清空
                  if (typeof window.__mockAppsOverride === 'function') {
                    window.__mockAppsOverride([]);
                    return 'cleared';
                  }
                  return 'no-hook';
                })()
                """)
                print(f"    空状态：{r}")
                time.sleep(1.0)

            path = out_dir / f"{state}.png"
            n = cdp.shot(path)
            print(f"    SAVED {path.name}  {n / 1024:.1f} KB")

            # 复原（避免影响下一张）
            if state == "drawer":
                cdp.eval_js(JS_CLICK_BY_TEXT % jstr("<<"))
                time.sleep(0.6)
            elif state == "profiles":
                cdp.eval_js("document.body.click()")
                time.sleep(0.4)

    finally:
        if cdp:
            cdp.close()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(prof, ignore_errors=True)
        print("\nOK  已关闭 Edge 并清理临时目录")

    # ---- 3. 列出产物 ----
    pngs = sorted(out_dir.glob("*.png"), key=lambda p: p.stat().st_mtime, reverse=True)
    if pngs:
        print("\n产物：")
        for p in pngs[:10]:
            print(f"  {p.name:<22} {p.stat().st_size / 1024:7.1f} KB")
    print(f"\n全部完成。图片在：{out_dir}")

    return 0


if __name__ == "__main__":
    sys.exit(main())
