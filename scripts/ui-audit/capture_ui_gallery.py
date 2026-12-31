"""
Submixr 前端全页面与组件交互自动化截图采集脚本（CDP 驱动）。

功能说明：
1. 自动启停本地 Vite 开发服务器或独立产物预览服务，退出时彻底清理进程树。
2. 通过 Chrome DevTools Protocol 驱动本机 Headless Edge/Chrome，无需安装额外浏览器二进制。
3. 支持在单次页面加载中按剧本连续执行真实鼠标悬停、点击、键盘导航、输入、滚动等交互，
   并在各个交互态采集「整页视图截图（page）」与「组件局部精准裁剪截图（component）」。
4. 自动按页面/组件分类建立目录树，输出 `manifest.json` 与 `GALLERY_INDEX.md` 索引，
   方便直接打包交给多模态 AI 进行 UI/UX 审查。
"""

from __future__ import annotations

import argparse
import base64
import json
import logging
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from gallery_scenarios import build_capture_flows

try:
    import websocket  # type: ignore
except ImportError:
    print("缺少依赖 websocket-client，请先安装：python -m pip install websocket-client", file=sys.stderr)
    sys.exit(2)

logging.basicConfig(
    level=logging.INFO,
    format="[%(levelname)s] %(message)s",
)
logger = logging.getLogger("submixr.ui_gallery")

BROWSER_CANDIDATES: list[Path] = [
    Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
    Path(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
    Path(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
]

# 常用键盘映射，供 CDP Input.dispatchKeyEvent 使用
KEY_CODE_MAP: dict[str, tuple[str, int]] = {
    "ArrowDown": ("ArrowDown", 40),
    "ArrowUp": ("ArrowUp", 38),
    "Enter": ("Enter", 13),
    "Escape": ("Escape", 27),
    "Tab": ("Tab", 9),
}


@dataclass
class ManagedServer:
    """自动拉起的本地前端服务器句柄。"""

    url: str
    proc: subprocess.Popen[bytes] | None


def pick_free_port() -> int:
    """获取本机空闲 TCP 端口，避免与现有开发服务端口冲突。"""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def find_browser() -> Path:
    """定位本机 Edge 或 Chrome 可执行文件。"""
    for candidate in BROWSER_CANDIDATES:
        if candidate.is_file():
            return candidate
    raise SystemExit("未找到 msedge.exe 或 chrome.exe，请检查浏览器安装路径")


def url_reachable(url: str, timeout_s: float = 2.0) -> bool:
    """探测目标 HTTP 地址是否可连通。"""
    try:
        with urllib.request.urlopen(url, timeout=timeout_s) as resp:
            return 200 <= resp.status < 500
    except Exception:
        return False


def wait_http(url: str, timeout_s: float = 30.0) -> None:
    """轮询等待前端服务启动完成。"""
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        if url_reachable(url, timeout_s=1.5):
            return
        time.sleep(0.3)
    raise SystemExit(f"等待前端服务就绪超时：{url}")


def kill_process_tree(proc: subprocess.Popen[bytes] | None) -> None:
    """在 Windows 下通过 taskkill /T /F 彻底结束子进程树，防止残留孤儿进程。"""
    if proc is None or proc.poll() is not None:
        return
    try:
        subprocess.run(
            ["taskkill.exe", "/PID", str(proc.pid), "/T", "/F"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=10,
            check=False,
        )
    except Exception:
        try:
            proc.kill()
        except Exception:
            pass


def start_frontend_server(mode: str, desktop_dir: Path, explicit_url: str) -> ManagedServer:
    """根据策略复用或启动本地前端开发/预览服务器。"""
    base_url = explicit_url.rstrip("/")
    if mode == "none":
        if not url_reachable(base_url):
            raise SystemExit(f"前端服务不可达：{base_url}")
        logger.info("复用外部前端服务：%s", base_url)
        return ManagedServer(url=base_url, proc=None)

    if mode == "auto" and url_reachable(base_url):
        logger.info("检测到本地已有前端服务，直接复用：%s", base_url)
        return ManagedServer(url=base_url, proc=None)

    npm_bin = shutil.which("npm.cmd") or shutil.which("npm")
    npx_bin = shutil.which("npx.cmd") or shutil.which("npx")
    if not npm_bin or not npx_bin:
        raise SystemExit("未在 PATH 中找到 npm / npx，无法自动拉起前端服务")

    port = pick_free_port()
    target_url = f"http://127.0.0.1:{port}"

    if mode == "preview":
        # 输出到独立目录 dist-ui-audit，避免覆盖用于打包的 dist/
        logger.info("执行独立前端构建（dist-ui-audit）...")
        audit_env = os.environ.copy()
        audit_env["VITE_ENABLE_MOCK"] = "true"
        build_res = subprocess.run(
            [npm_bin, "run", "build", "--", "--outDir", "dist-ui-audit"],
            cwd=str(desktop_dir),
            env=audit_env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
        if build_res.returncode != 0:
            raise SystemExit(f"前端构建失败（退出码 {build_res.returncode}）：\n{build_res.stdout}")
        cmd = [
            npx_bin,
            "vite",
            "preview",
            "--host",
            "127.0.0.1",
            "--port",
            str(port),
            "--strictPort",
            "--outDir",
            "dist-ui-audit",
        ]
        logger.info("启动独立预览服务：%s", target_url)
    else:
        cmd = [npx_bin, "vite", "--host", "127.0.0.1", "--port", str(port), "--strictPort"]
        logger.info("启动临时 Vite 开发服务：%s", target_url)

    proc = subprocess.Popen(
        cmd,
        cwd=str(desktop_dir),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        wait_http(target_url, timeout_s=30.0)
    except BaseException:
        kill_process_tree(proc)
        raise
    logger.info("前端服务已就绪：%s", target_url)
    return ManagedServer(url=target_url, proc=proc)


def wait_cdp(port: int, timeout_s: float = 20.0) -> dict[str, Any]:
    """等待浏览器 CDP 调试端口响应。"""
    deadline = time.time() + timeout_s
    last_err: Exception | None = None
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version", timeout=2) as resp:
                return json.load(resp)
        except Exception as exc:
            last_err = exc
            time.sleep(0.25)
    raise SystemExit(f"CDP 端口 {port} 未就绪：{last_err}")


def find_page_tab(port: int, needles: tuple[str, ...] = ("localhost", "127.0.0.1")) -> dict[str, Any]:
    """查找本地前端页面对应的 CDP 标签页目标。"""
    deadline = time.time() + 15.0
    tabs: list[dict[str, Any]] = []
    while time.time() < deadline:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=2) as resp:
            tabs = json.load(resp)
        page = next(
            (t for t in tabs if t.get("type") == "page" and any(n in t.get("url", "") for n in needles)),
            None,
        )
        if page:
            return page
        time.sleep(0.25)
    raise SystemExit(f"未找到页面标签页，当前列表：{[t.get('url') for t in tabs]}")


class CdpSession:
    """轻量 Chrome DevTools Protocol WebSocket 封装，支持交互事件与精准裁剪截图。"""

    def __init__(self, ws_url: str) -> None:
        self.ws = websocket.create_connection(ws_url, timeout=40)
        self._id = 0
        self.console_errors: list[str] = []

    def send(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        self._id += 1
        mid = self._id
        self.ws.send(json.dumps({"id": mid, "method": method, "params": params or {}}))
        while True:
            msg = json.loads(self.ws.recv())
            # 顺便收集异步页面异常，便于审查报告提示
            if msg.get("method") == "Runtime.exceptionThrown":
                exc_text = (
                    msg.get("params", {})
                    .get("exceptionDetails", {})
                    .get("text", "Uncaught JS Exception")
                )
                self.console_errors.append(str(exc_text))
                continue
            if msg.get("id") == mid:
                if "error" in msg:
                    raise RuntimeError(f"CDP 调用 {method} 失败：{msg['error']}")
                return msg.get("result", {})

    def eval_js(self, expr: str) -> Any:
        res = self.send(
            "Runtime.evaluate",
            {
                "expression": expr,
                "returnByValue": True,
                "awaitPromise": True,
            },
        )
        if "exceptionDetails" in res:
            raise RuntimeError(f"JS 执行异常：{res['exceptionDetails']}")
        return res.get("result", {}).get("value")

    def navigate(self, url: str) -> None:
        self.send("Page.navigate", {"url": url})

    def set_viewport(self, width: int, height: int, scale: int) -> None:
        self.send(
            "Emulation.setDeviceMetricsOverride",
            {
                "width": width,
                "height": height,
                "deviceScaleFactor": scale,
                "mobile": False,
            },
        )

    def set_media(self, color_scheme: str = "dark", features: list[dict[str, str]] | None = None) -> None:
        all_features: list[dict[str, str]] = [{"name": "prefers-color-scheme", "value": color_scheme}]
        if features:
            all_features.extend(features)
        self.send("Emulation.setEmulatedMedia", {"features": all_features})

    def move_mouse(self, x: float, y: float) -> None:
        """发送真实鼠标移动事件，触发 CSS :hover 及指针监听。"""
        self.send("Input.dispatchMouseEvent", {"type": "mouseMoved", "x": x, "y": y})

    def press_key(self, key: str) -> None:
        """发送真实键盘按下与抬起事件，触发键盘焦点导航。"""
        code, vk = KEY_CODE_MAP.get(key, (key, 0))
        self.send(
            "Input.dispatchKeyEvent",
            {"type": "keyDown", "key": key, "code": code, "windowsVirtualKeyCode": vk},
        )
        self.send(
            "Input.dispatchKeyEvent",
            {"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk},
        )

    def capture_png(self, path: Path, clip: dict[str, float] | None = None, beyond_viewport: bool = False) -> int:
        """捕获整页或指定矩形区域的 PNG 截图并写盘。"""
        params: dict[str, Any] = {
            "format": "png",
            "captureBeyondViewport": beyond_viewport,
        }
        if clip is not None:
            params["clip"] = clip
        res = self.send("Page.captureScreenshot", params)
        data = base64.b64decode(res["data"])
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return len(data)

    def close(self) -> None:
        try:
            self.ws.close()
        except Exception:
            pass


def _find_element_js(selector: str, index: int = 0, text: str | None = None) -> str:
    """生成在页面中定位可见匹配元素的 JS 表达式片段。"""
    return f"""
    (() => {{
      const isVis = (el) => {{
        const st = getComputedStyle(el);
        if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) <= 0.01) return false;
        const r = el.getBoundingClientRect();
        return r.width > 0.5 && r.height > 0.5;
      }};
      const all = Array.from(document.querySelectorAll({json.dumps(selector)}));
      const vis = all.filter(isVis);
      const pool = vis.length > 0 ? vis : all;
      const needle = {json.dumps(text)};
      const filtered = needle ? pool.filter((el) => (el.textContent || '').includes(needle)) : pool;
      return filtered[{int(index)}] || null;
    }})()
    """


def execute_interaction(cdp: CdpSession, step: dict[str, Any]) -> tuple[bool, str]:
    """执行单步交互动作，返回 (是否成功, 错误或诊断信息)。"""
    stype = str(step.get("type", ""))
    wait_s = float(step.get("wait", 0.22))

    if stype == "click":
        selector = str(step["selector"])
        index = int(step.get("index", 0))
        text = step.get("text")
        expr = f"""
        (() => {{
          const el = {_find_element_js(selector, index, text)};
          if (!el) return {{ ok: false, msg: '未找到目标元素' }};
          el.scrollIntoView({{ block: 'nearest', inline: 'nearest' }});
          el.click();
          return {{ ok: true, msg: '' }};
        }})()
        """
        res = cdp.eval_js(expr)
        time.sleep(wait_s)
        if not isinstance(res, dict) or not res.get("ok"):
            return False, f"click 失败 ({selector}, text={text}): {res}"
        return True, ""

    if stype == "hover":
        selector = str(step["selector"])
        index = int(step.get("index", 0))
        text = step.get("text")
        expr = f"""
        (() => {{
          const el = {_find_element_js(selector, index, text)};
          if (!el) return null;
          el.scrollIntoView({{ block: 'nearest', inline: 'nearest' }});
          const r = el.getBoundingClientRect();
          return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }};
        }})()
        """
        pt = cdp.eval_js(expr)
        if not isinstance(pt, dict):
            return False, f"hover 定位失败 ({selector}, text={text})"
        cdp.move_mouse(float(pt["x"]), float(pt["y"]))
        time.sleep(wait_s)
        return True, ""

    if stype == "key":
        cdp.press_key(str(step["key"]))
        time.sleep(wait_s)
        return True, ""

    if stype == "input":
        selector = str(step["selector"])
        value = str(step.get("value", ""))
        expr = f"""
        (() => {{
          const el = {_find_element_js(selector, int(step.get("index", 0)), step.get("text"))};
          if (!el) return {{ ok: false }};
          el.focus();
          const proto = el.tagName === 'TEXTAREA'
            ? window.HTMLTextAreaElement.prototype
            : window.HTMLInputElement.prototype;
          const desc = Object.getOwnPropertyDescriptor(proto, 'value');
          if (desc && desc.set) {{
            desc.set.call(el, {json.dumps(value)});
          }} else {{
            el.value = {json.dumps(value)};
          }}
          el.dispatchEvent(new Event('input', {{ bubbles: true }}));
          el.dispatchEvent(new Event('change', {{ bubbles: true }}));
          return {{ ok: true }};
        }})()
        """
        res = cdp.eval_js(expr)
        time.sleep(wait_s)
        if not isinstance(res, dict) or not res.get("ok"):
            return False, f"input 失败 ({selector})"
        return True, ""

    if stype == "scroll_to":
        selector = str(step["selector"])
        expr = f"""
        (() => {{
          const el = {_find_element_js(selector, int(step.get("index", 0)), step.get("text"))};
          if (!el) return {{ ok: false }};
          el.scrollIntoView({{ block: 'center', inline: 'nearest' }});
          return {{ ok: true }};
        }})()
        """
        res = cdp.eval_js(expr)
        time.sleep(wait_s)
        if not isinstance(res, dict) or not res.get("ok"):
            return False, f"scroll_to 失败 ({selector})"
        return True, ""

    if stype == "scroll_main":
        ratio = float(step.get("ratio", 1.0))
        expr = f"""
        (() => {{
          const candidates = Array.from(document.querySelectorAll('main, main div, [data-testid="main-panel"] main, [data-testid="main-panel"] div'));
          const scrollable = candidates
            .filter((el) => {{
              const st = getComputedStyle(el);
              return (st.overflowY === 'auto' || st.overflowY === 'scroll') && el.scrollHeight > el.clientHeight + 8;
            }})
            .sort((a, b) => (b.scrollHeight - b.clientHeight) - (a.scrollHeight - a.clientHeight));
          if (scrollable[0]) {{
            const maxTop = scrollable[0].scrollHeight - scrollable[0].clientHeight;
            scrollable[0].scrollTop = Math.round(maxTop * {ratio});
            return {{ ok: true, top: scrollable[0].scrollTop }};
          }}
          return {{ ok: true, top: 0 }};
        }})()
        """
        cdp.eval_js(expr)
        time.sleep(wait_s)
        return True, ""

    if stype == "wait":
        time.sleep(wait_s)
        return True, ""

    return False, f"未知交互类型：{stype}"


def compute_component_clip(
    cdp: CdpSession,
    selectors: list[str],
    padding: int,
    scale: int,
    vp_w: int,
    vp_h: int,
) -> tuple[dict[str, float] | None, str]:
    """计算一个或多个元素的并集裁剪区域（自动滚入可见区并限制在合理视口内）。"""
    expr = f"""
    (() => {{
      const sels = {json.dumps(selectors)};
      const isVis = (el) => {{
        const st = getComputedStyle(el);
        if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) <= 0.01) return false;
        const r = el.getBoundingClientRect();
        return r.width > 1 && r.height > 1;
      }};
      const els = [];
      for (const s of sels) {{
        const list = Array.from(document.querySelectorAll(s));
        const match = list.find(isVis) || list[0];
        if (match) els.push(match);
      }}
      if (els.length === 0) return {{ ok: false, reason: '未匹配到组件元素: ' + sels.join(', ') }};

      // 对非固定定位的首元素尝试居中滚入视口，避免浮层菜单被滚动位移破坏
      const firstSt = getComputedStyle(els[0]);
      if (sels.length === 1 && firstSt.position !== 'fixed' && firstSt.position !== 'absolute') {{
        els[0].scrollIntoView({{ block: 'center', inline: 'nearest' }});
      }}

      let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
      for (const el of els) {{
        const r = el.getBoundingClientRect();
        if (r.width <= 0.5 || r.height <= 0.5) continue;
        left = Math.min(left, r.left);
        top = Math.min(top, r.top);
        right = Math.max(right, r.right);
        bottom = Math.max(bottom, r.bottom);
      }}
      if (!Number.isFinite(left) || right <= left || bottom <= top) {{
        return {{ ok: false, reason: '元素尺寸无效' }};
      }}
      return {{ ok: true, left, top, right, bottom }};
    }})()
    """
    rect = cdp.eval_js(expr)
    if not isinstance(rect, dict) or not rect.get("ok"):
        reason = rect.get("reason", "未知错误") if isinstance(rect, dict) else "返回空"
        return None, str(reason)

    pad = float(padding)
    x = max(0.0, float(rect["left"]) - pad)
    y = max(0.0, float(rect["top"]) - pad)
    right = min(float(vp_w), float(rect["right"]) + pad)
    bottom = min(float(vp_h), float(rect["bottom"]) + pad)
    width = max(1.0, right - x)
    height = max(1.0, bottom - y)

    return {
        "x": round(x, 2),
        "y": round(y, 2),
        "width": round(width, 2),
        "height": round(height, 2),
        "scale": float(scale),
    }, ""


def write_gallery_index(
    out_dir: Path,
    records: list[dict[str, Any]],
    base_url: str,
    elapsed_s: float,
) -> Path:
    """生成结构化的 Markdown 截图目录索引，供人工查阅或直接随图包提交给多模态 AI。"""
    ok_records = [r for r in records if r["status"] == "ok"]
    fail_records = [r for r in records if r["status"] != "ok"]
    page_count = sum(1 for r in ok_records if r["kind"] == "page")
    comp_count = sum(1 for r in ok_records if r["kind"] == "component")

    grouped: dict[str, list[dict[str, Any]]] = {}
    for rec in records:
        grouped.setdefault(rec["category"], []).append(rec)

    lines: list[str] = [
        "# Submixr 前端页面与组件交互截图图鉴索引",
        "",
        "本索引记录自动采集的全部页面与组件交互态截图，按功能域分层归档，可直接打包供多模态 AI 进行界面视觉、排版、对比度与交互一致性审查。",
        "",
        f"- **生成时间**：{datetime.now().strftime('%Y-%m-%d %H:%M:%S')}",
        f"- **前端源址**：`{base_url}`",
        f"- **采集耗时**：{elapsed_s:.1f} 秒",
        f"- **总计截图**：{len(ok_records)} 张成功（整页 {page_count} 张 / 组件特写 {comp_count} 张），{len(fail_records)} 张失败",
        "",
        "## 目录分类统计",
        "",
        "| 分类目录 | 成功数 | 失败数 | 覆盖类型 |",
        "| :--- | ---: | ---: | :--- |",
    ]

    for cat in sorted(grouped.keys()):
        items = grouped[cat]
        ok_n = sum(1 for i in items if i["status"] == "ok")
        fail_n = len(items) - ok_n
        kinds = sorted({i["kind"] for i in items})
        lines.append(f"| `{cat}` | {ok_n} | {fail_n} | {', '.join(kinds)} |")

    lines.append("")
    lines.append("## 详细截图清单")
    lines.append("")

    for cat in sorted(grouped.keys()):
        lines.append(f"### `{cat}`")
        lines.append("")
        lines.append("| 相对路径 | 类型 | 主题 | 视口 | 说明 | 大小 |")
        lines.append("| :--- | :--- | :--- | :--- | :--- | ---: |")
        for rec in grouped[cat]:
            status_tag = "" if rec["status"] == "ok" else f" [FAIL: {rec['error']}]"
            note_part = f"（{rec['note']}）" if rec.get("note") else ""
            size_str = f"{rec['sizeKb']:.1f} KB" if rec["status"] == "ok" else "-"
            lines.append(
                f"| `{rec['relPath']}` | {rec['kind']} | {rec['theme']} | {rec['viewport']} | "
                f"{rec['title']}{note_part}{status_tag} | {size_str} |"
            )
        lines.append("")

    if fail_records:
        lines.append("## 失败项明细")
        lines.append("")
        for rec in fail_records:
            lines.append(f"- `{rec['relPath']}` ({rec['theme']}): {rec['error']}")
        lines.append("")

    index_path = out_dir / "GALLERY_INDEX.md"
    index_path.write_text("\n".join(lines), encoding="utf-8")
    return index_path


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

    ap = argparse.ArgumentParser(description="Submixr 前端全页面与组件交互分类截屏采集工具")
    ap.add_argument(
        "--groups",
        nargs="+",
        default=None,
        help="仅采集指定分组（popover/onboarding/tray-menu/apps/detail/devices/bluetooth/settings-general/settings-dsp/settings-engine/settings-appearance/installer/a11y）",
    )
    ap.add_argument(
        "--themes",
        nargs="+",
        choices=["dark", "light"],
        default=["dark", "light"],
        help="允许采集的主题列表，默认 dark light",
    )
    ap.add_argument(
        "--only",
        choices=["all", "page", "component"],
        default="all",
        help="仅采集整页(page)、仅采集组件特写(component)或全部(all)",
    )
    ap.add_argument("--scale", type=int, default=2, help="截图设备像素比（1 或 2），默认 2")
    ap.add_argument("--serve", choices=["auto", "dev", "preview", "none"], default="auto", help="前端服务启动模式")
    ap.add_argument("--url", default="http://localhost:1420/", help="外部前端服务基址")
    ap.add_argument("--out", default="out/ui-gallery", help="截图输出目录（默认 Submixr/out/ui-gallery）")
    ap.add_argument("--clean", action="store_true", help="采集前清空输出目录")
    ap.add_argument("--list", action="store_true", help="仅列出待采集剧本清单，不启动浏览器")
    args = ap.parse_args()

    all_flows = build_capture_flows()
    selected_flows = [
        flow for flow in all_flows if (not args.groups or flow["group"] in args.groups)
    ]
    if not selected_flows:
        logger.error("过滤条件未匹配到任何采集流，请检查 --groups 参数")
        return 2

    # 展开（采集流 x 主题）执行计划
    run_plan: list[tuple[dict[str, Any], str]] = []
    for flow in selected_flows:
        flow_themes = [t for t in flow.get("themes", ["dark"]) if t in args.themes]
        if not flow_themes:
            continue
        # 若该流内没有符合 --only 过滤的截图节点，直接跳过避免空跑
        has_target_shot = any(
            s.get("type") == "capture" and (args.only == "all" or s.get("kind", "page") == args.only)
            for s in flow["steps"]
        )
        if not has_target_shot:
            continue
        for theme in flow_themes:
            run_plan.append((flow, theme))

    if args.list:
        total_shots = 0
        for flow, theme in run_plan:
            shots = [
                s
                for s in flow["steps"]
                if s.get("type") == "capture" and (args.only == "all" or s.get("kind", "page") == args.only)
            ]
            total_shots += len(shots)
            print(f"[{flow['group']}] {flow['id']} ({theme}, {flow['w']}x{flow['h']}) -> {len(shots)} 张")
            for s in shots:
                print(f"    - {s['category']}/{theme}-{s['id']}.png [{s.get('kind', 'page')}] {s['title']}")
        print(f"\n总计计划采集：{len(run_plan)} 个流实例，{total_shots} 张截图")
        return 0

    repo = Path(__file__).resolve().parents[2]
    desktop_dir = repo / "apps" / "desktop"
    out_dir = Path(args.out) if Path(args.out).is_absolute() else (repo / args.out)
    if args.clean and out_dir.exists():
        shutil.rmtree(out_dir, ignore_errors=True)
    out_dir.mkdir(parents=True, exist_ok=True)

    server: ManagedServer | None = None
    browser_proc: subprocess.Popen[bytes] | None = None
    cdp: CdpSession | None = None
    prof_dir = Path(tempfile.mkdtemp(prefix="submixr-gallery-"))
    records: list[dict[str, Any]] = []
    t0 = time.time()

    try:
        server = start_frontend_server(args.serve, desktop_dir, args.url)
        base_url = server.url.rstrip("/")

        browser_exe = find_browser()
        cdp_port = pick_free_port()
        browser_proc = subprocess.Popen(
            [
                str(browser_exe),
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--disable-extensions",
                "--disable-sync",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-component-update",
                f"--remote-debugging-port={cdp_port}",
                f"--user-data-dir={prof_dir}",
                "--window-size=1100,760",
                f"--app={base_url}/",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )

        ver = wait_cdp(cdp_port)
        logger.info("浏览器 CDP 已连接 (%s)", ver.get("Browser", "unknown"))
        tab = find_page_tab(cdp_port)
        cdp = CdpSession(tab["webSocketDebuggerUrl"])
        cdp.send("Page.enable")
        cdp.send("Runtime.enable")
        time.sleep(0.45)

        for idx, (flow, theme) in enumerate(run_plan, start=1):
            vp_w = int(flow["w"])
            vp_h = int(flow["h"])
            logger.info(
                "[%d/%d] 采集流 %s (%s, %dx%d)",
                idx,
                len(run_plan),
                flow["id"],
                theme,
                vp_w,
                vp_h,
            )

            extra_features: list[dict[str, str]] = []
            if flow.get("rm"):
                extra_features.append({"name": "prefers-reduced-motion", "value": "reduce"})
            if flow.get("rt"):
                extra_features.append({"name": "prefers-reduced-transparency", "value": "reduce"})
            if flow.get("hc"):
                extra_features.append({"name": "prefers-contrast", "value": "more"})

            cdp.console_errors.clear()
            cdp.set_viewport(vp_w, vp_h, args.scale)
            cdp.set_media(theme, extra_features)

            # 注入 theme 参数确保安装向导等读取 URL theme 的视图也能正确同步
            query = str(flow["q"])
            if "theme=" not in query:
                sep = "&" if "?" in query else "?"
                query = f"{query}{sep}theme={theme}"
            cdp.navigate(f"{base_url}/{query.lstrip('/')}")

            # 等待根容器 .app-shell 挂载完成
            deadline = time.time() + 10.0
            while time.time() < deadline:
                if cdp.eval_js("Boolean(document.querySelector('.app-shell'))"):
                    break
                time.sleep(0.1)
            time.sleep(0.26)

            # 注入主题、无障碍属性与纯色背板（避免透明窗口截图出现异常边缘）
            cdp.eval_js(
                f"""
                (async () => {{
                  document.documentElement.dataset.audit = 'true';
                  if ({json.dumps(bool(flow.get('rt')))}) {{
                    document.documentElement.dataset.reducedTransparency = 'true';
                  }} else {{
                    delete document.documentElement.dataset.reducedTransparency;
                  }}
                  // 原生窗口显示事件负责启动电平轮询，截图时在模拟环境补发。
                  if (window.__visListeners && !window.__TAURI_INTERNALS__) {{
                    window.__run = window.__visible = true;
                    for (const notify of [...window.__visListeners]) notify(true);
                  }}
                  if (typeof window.__setTheme === 'function') {{
                    await window.__setTheme({json.dumps(theme)});
                  }}
                  document.documentElement.style.background = {json.dumps('#F1F3F7' if theme == 'light' else '#18181B')};
                }})()
                """
            )
            time.sleep(0.32)

            # 紧凑适配特殊小窗高度（如托盘右键菜单）
            fit_sel = flow.get("fit_selector")
            if fit_sel:
                fitted_h = cdp.eval_js(
                    f"Math.ceil((document.querySelector({json.dumps(fit_sel)})?.getBoundingClientRect().height || {vp_h}) + 2)"
                )
                if isinstance(fitted_h, (int, float)) and 120 <= fitted_h <= 560:
                    vp_h = int(fitted_h)
                    cdp.set_viewport(vp_w, vp_h, args.scale)
                    time.sleep(0.12)

            # 按剧本执行每一步交互与截屏
            flow_broken_msg = ""
            for step in flow["steps"]:
                stype = step.get("type")
                if stype != "capture":
                    ok, err = execute_interaction(cdp, step)
                    if not ok:
                        logger.warning("  交互步骤失败 (%s): %s", flow["id"], err)
                        flow_broken_msg = err
                    continue

                kind = str(step.get("kind", "page"))
                if args.only != "all" and kind != args.only:
                    continue

                shot_id = str(step["id"])
                category = str(step["category"])
                title = str(step["title"])
                note = str(step.get("note", ""))
                rel_path = f"{category}/{theme}-{shot_id}.png"
                abs_path = out_dir / Path(rel_path)

                rec: dict[str, Any] = {
                    "id": f"{theme}-{shot_id}",
                    "flowId": flow["id"],
                    "group": flow["group"],
                    "category": category,
                    "kind": kind,
                    "theme": theme,
                    "viewport": f"{vp_w}x{vp_h}",
                    "title": title,
                    "note": note,
                    "relPath": rel_path,
                    "status": "ok",
                    "error": "",
                    "sizeKb": 0.0,
                }

                try:
                    if kind == "component":
                        sels = list(step.get("selectors") or [])
                        if step.get("selector"):
                            sels.insert(0, str(step["selector"]))
                        clip, clip_err = compute_component_clip(
                            cdp,
                            sels,
                            int(step.get("padding", 12)),
                            args.scale,
                            vp_w,
                            vp_h,
                        )
                        if clip is None:
                            rec["status"] = "failed"
                            rec["error"] = clip_err
                            logger.error("  FAIL [component] %s -> %s", rel_path, clip_err)
                        else:
                            nbytes = cdp.capture_png(abs_path, clip=clip, beyond_viewport=False)
                            rec["sizeKb"] = round(nbytes / 1024.0, 1)
                            rec["clip"] = clip
                            logger.info("  OK   [comp] %s (%.1f KB)", rel_path, rec["sizeKb"])
                    else:
                        nbytes = cdp.capture_png(abs_path, clip=None, beyond_viewport=False)
                        rec["sizeKb"] = round(nbytes / 1024.0, 1)
                        if flow_broken_msg:
                            rec["note"] = f"{note} [前置交互警告: {flow_broken_msg}]".strip()
                        logger.info("  OK   [page] %s (%.1f KB)", rel_path, rec["sizeKb"])
                except Exception as exc:
                    rec["status"] = "failed"
                    rec["error"] = str(exc)
                    logger.error("  FAIL %s -> %s", rel_path, exc)

                if cdp.console_errors:
                    rec["consoleErrors"] = list(cdp.console_errors)
                records.append(rec)

    finally:
        if cdp is not None:
            cdp.close()
        kill_process_tree(browser_proc)
        if server is not None:
            kill_process_tree(server.proc)
        shutil.rmtree(prof_dir, ignore_errors=True)

    elapsed_s = time.time() - t0
    manifest_path = out_dir / "manifest.json"
    manifest_payload = {
        "generatedAt": datetime.now().isoformat(timespec="seconds"),
        "baseUrl": server.url if server else args.url,
        "elapsedSec": round(elapsed_s, 2),
        "total": len(records),
        "succeeded": sum(1 for r in records if r["status"] == "ok"),
        "failed": sum(1 for r in records if r["status"] != "ok"),
        "items": records,
    }
    manifest_path.write_text(json.dumps(manifest_payload, ensure_ascii=False, indent=2), encoding="utf-8")
    index_path = write_gallery_index(out_dir, records, manifest_payload["baseUrl"], elapsed_s)

    print("\n" + "=" * 78)
    print(
        f"截图采集完成：成功 {manifest_payload['succeeded']} / 总计 {manifest_payload['total']} 张"
        f"（失败 {manifest_payload['failed']} 张，耗时 {elapsed_s:.1f}s）"
    )
    print(f"输出目录：{out_dir}")
    print(f"分类索引：{index_path}")
    print(f"结构清单：{manifest_path}")
    print("=" * 78)

    return 1 if manifest_payload["failed"] > 0 else 0


if __name__ == "__main__":
    sys.exit(main())
