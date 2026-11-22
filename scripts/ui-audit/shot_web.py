"""
Submixr 自动化界面截图与 DOM 无回归断言工具（CDP 方式）。

覆盖 15 组全量状态矩阵输出至 `out/ui-browser/`：
- 深色主题 6 组：dark-main, dark-icons, dark-drawer, dark-profiles, dark-empty, dark-onboarding
- 浅色主题 6 组：light-main, light-icons, light-drawer, light-profiles, light-empty, light-onboarding
- 无障碍模拟 3 组：a11y-reduced-motion, a11y-reduced-transparency, a11y-high-contrast

每次截图前均执行 CDP 注入式 DOM 边界与零回归断言，任何一项失败立刻返回非零退出码。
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

EDGE_CANDIDATES = [
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
]

CDP_PORT = 9223

ALL_CASES = [
    "dark-main",
    "dark-icons",
    "dark-drawer",
    "dark-profiles",
    "dark-empty",
    "dark-onboarding",
    "light-main",
    "light-icons",
    "light-drawer",
    "light-profiles",
    "light-empty",
    "light-onboarding",
    "a11y-reduced-motion",
    "a11y-reduced-transparency",
    "a11y-high-contrast",
]


def find_edge() -> str:
    for p in EDGE_CANDIDATES:
        if os.path.isfile(p):
            return p
    raise SystemExit("找不到 msedge.exe，请检查安装路径")


def wait_cdp(port: int, timeout_s: float = 15.0) -> dict:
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
    deadline = time.time() + 15
    tabs: list[dict] = []
    while time.time() < deadline:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=2) as r:
            tabs = json.load(r)
        page = next(
            (t for t in tabs if t.get("type") == "page" and any(n in t.get("url", "") for n in needles)),
            None,
        )
        if page:
            return page
        time.sleep(0.3)
    urls = [t.get("url") for t in tabs]
    raise SystemExit(f"找不到页面 tab。现有：{urls}")


class Cdp:
    """轻量 CDP WebSocket 会话。"""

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

    def eval_js(self, expr: str):
        r = self.send(
            "Runtime.evaluate",
            {
                "expression": expr,
                "returnByValue": True,
                "awaitPromise": True,
            },
        )
        if "exceptionDetails" in r:
            raise RuntimeError(f"JS eval 异常: {r['exceptionDetails']}")
        return r.get("result", {}).get("value")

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
        all_features = [{"name": "prefers-color-scheme", "value": color_scheme}]
        if features:
            all_features.extend(features)
        self.send("Emulation.setEmulatedMedia", {"features": all_features})

    def shot(self, path: Path) -> int:
        r = self.send("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})
        data = base64.b64decode(r["data"])
        path.write_bytes(data)
        return len(data)

    def close(self) -> None:
        try:
            self.ws.close()
        except Exception:  # noqa: BLE001
            pass


JS_ASSERT_TEMPLATE = """
(() => {
  const mode = %s;
  const expectDrawer = %s;
  const expectReducedTransparency = %s;
  const expectReducedMotion = %s;
  const errors = [];

  // 1. 防 100vw 塌缩断言
  if (document.documentElement.clientWidth !== window.innerWidth) {
    errors.push(`clientWidth(${document.documentElement.clientWidth}) !== innerWidth(${window.innerWidth})`);
  }
  const shell = document.querySelector('.app-shell');
  if (!shell) {
    errors.push('缺少 .app-shell 根容器');
  } else {
    const sw = shell.getBoundingClientRect().width;
    const minShell = expectDrawer ? 718 : 378;
    if (sw < minShell) {
      errors.push(`.app-shell 宽度过窄: ${sw} < ${minShell}`);
    }
  }
  const mainPanel = document.querySelector('[data-testid="main-panel"]');
  if (!mainPanel) {
    errors.push('缺少 [data-testid="main-panel"]');
  } else if (mainPanel.getBoundingClientRect().width < 378) {
    errors.push(`main-panel 宽度过窄: ${mainPanel.getBoundingClientRect().width}`);
  }

  // 2. 防水平溢出截断断言
  if (document.documentElement.scrollWidth > document.documentElement.clientWidth + 1) {
    errors.push(`页面水平溢出: scrollWidth=${document.documentElement.scrollWidth} > clientWidth=${document.documentElement.clientWidth}`);
  }
  if (mainPanel && mainPanel.scrollWidth > mainPanel.clientWidth + 1) {
    errors.push(`main-panel 水平溢出: ${mainPanel.scrollWidth} > ${mainPanel.clientWidth}`);
  }
  if (expectDrawer) {
    const drawer = document.querySelector('[data-testid="route-drawer"]');
    if (!drawer || drawer.getBoundingClientRect().width < 338) {
      errors.push(`抽屉未正确展开: ${drawer ? drawer.getBoundingClientRect().width : 'missing'}`);
    }
  }

  // 3. 零 Emoji / 文本符号字符残留断言
  const text = document.body.innerText || '';
  const emojiRegex = /[\\u{1F300}-\\u{1FAFF}\\u26A0\\u26A1\\u2713\\u2715\\u2295\\u27F3\\u24D8\\u2705\\u274C]/gu;
  const badChars = text.match(emojiRegex);
  if (badChars && badChars.length > 0) {
    errors.push(`发现残留 Emoji/符号字符: ${[...new Set(badChars)].join(',')}`);
  }

  // 4. 单层玻璃 / 减弱透明度断言
  const visibleBlurEls = [];
  for (const el of document.querySelectorAll('*')) {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) === 0) continue;
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) continue;
    const bf = st.backdropFilter || st.webkitBackdropFilter || 'none';
    if (bf && bf !== 'none') {
      visibleBlurEls.push(el.className || el.tagName);
    }
  }
  if (expectReducedTransparency) {
    if (visibleBlurEls.length !== 0) {
      errors.push(`reduced-transparency 模式下仍存在 backdropFilter: ${visibleBlurEls.join(', ')}`);
    }
    if (shell) {
      const bg = getComputedStyle(shell).backgroundColor;
      const m = bg.match(/rgba?\\([^)]+,\\s*([0-9.]+)\\)/);
      const alpha = m ? parseFloat(m[1]) : 1.0;
      if (alpha < 0.99) {
        errors.push(`reduced-transparency 模式下 .app-shell 背景不够实底: alpha=${alpha} (${bg})`);
      }
    }
  } else {
    if (visibleBlurEls.length !== 1) {
      errors.push(`可见 backdropFilter 元素数应严格等于 1（仅 .app-shell），实际=${visibleBlurEls.length} (${visibleBlurEls.join(', ')})`);
    }
  }

  // 5. 数值区 tabular-nums 断言
  for (const el of document.querySelectorAll('.tnum')) {
    const st = getComputedStyle(el);
    if (!st.fontVariantNumeric.includes('tabular-nums')) {
      errors.push(`.tnum 节点未应用 tabular-nums: ${el.textContent}`);
      break;
    }
  }

  // 6. reduced-motion 降级验证
  if (expectReducedMotion) {
    if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      errors.push('prefers-reduced-motion: reduce 媒体查询未生效');
    }
    if (shell && getComputedStyle(shell).transform !== 'none') {
      errors.push(`reduced-motion 下 .app-shell transform 应为 none，实际=${getComputedStyle(shell).transform}`);
    }
  }

  // 7. 三款品牌图标曝光与不溢出断言
  if (mode.endsWith('-icons')) {
    const pop = document.querySelector('[data-testid="brand-icon-popover"]');
    if (!pop) {
      errors.push('未展开 [data-testid="brand-icon-popover"]');
    } else {
      const r = pop.getBoundingClientRect();
      if (r.right > window.innerWidth + 1 || r.bottom > window.innerHeight + 1) {
        errors.push(`品牌图标选择器超出视口: right=${r.right}/${window.innerWidth}, bottom=${r.bottom}/${window.innerHeight}`);
      }
      for (const v of ['default', 'dark', 'light']) {
        if (!pop.querySelector(`[data-testid="brand-icon-opt-${v}"]`)) {
          errors.push(`缺少图标选项 brand-icon-opt-${v}`);
        }
      }
    }
  }
  if (mode.endsWith('-onboarding')) {
    const row = document.querySelector('[data-testid="onboarding-icon-variants"]');
    if (!row) {
      errors.push('引导页缺少 [data-testid="onboarding-icon-variants"]');
    } else {
      const rr = row.getBoundingClientRect();
      if (rr.right > window.innerWidth + 1 || rr.bottom > window.innerHeight + 1) {
        errors.push(`引导页图标切换条超出视口: right=${rr.right}, bottom=${rr.bottom}`);
      }
      for (const v of ['default', 'dark', 'light']) {
        if (!row.querySelector(`[data-testid="onboarding-icon-opt-${v}"]`)) {
          errors.push(`引导页缺少图标变体按钮 onboarding-icon-opt-${v}`);
        }
      }
    }
  }

  return { mode, ok: errors.length === 0, errors };
})()
"""


def reset_to_baseline(cdp: Cdp, width: int, height: int, scale: int) -> None:
    """重置窗口状态到干净的主界面基线。"""
    was_special = cdp.eval_js(
        """
        (async () => {
          let special = false;
          document.documentElement.removeAttribute('data-reduced-transparency');
          document.documentElement.dataset.audit = 'true';
          if (typeof window.__mockAppsOverride === 'function') window.__mockAppsOverride(null);
          if (typeof window.__mockOnboardingOverride === 'function') window.__mockOnboardingOverride(true);
          if (typeof window.__setTheme === 'function') await window.__setTheme('auto');
          if (typeof window.__setBrandIcon === 'function') window.__setBrandIcon('auto');
          const obClose = document.querySelector('[data-testid="onboarding-close"]');
          if (obClose) { obClose.click(); special = true; }
          if (document.querySelector('[data-testid="empty-state"]')) special = true;
          if (!document.querySelector('[data-testid="app-card"]')) special = true;
          const iconPop = document.querySelector('[data-testid="brand-icon-popover"]');
          if (iconPop) {
            const iconTrigger = document.querySelector('[data-testid="brand-icon-trigger"]');
            if (iconTrigger) iconTrigger.click();
          }
          const menu = document.querySelector('[data-testid="profile-menu"]');
          if (menu) {
            const trigger = document.querySelector('[data-testid="profile-trigger"]');
            if (trigger) trigger.click();
          }
          const drawer = document.querySelector('[data-testid="route-drawer"]');
          if (drawer && drawer.getBoundingClientRect().width > 100) {
            const toggle = document.querySelector('[data-testid="drawer-toggle"]');
            if (toggle) toggle.click();
          }
          return special;
        })()
        """
    )
    cdp.set_viewport(width, height, scale)
    if was_special:
        trigger_reload_cycle(cdp)
    else:
        time.sleep(0.5)


def trigger_reload_cycle(cdp: Cdp) -> None:
    """触发主界面重新加载应用/引导状态（利用 mock 钩子后主动点刷新或等待 1.1s 轮询）。"""
    cdp.eval_js(
        """
        (() => {
          // 如果页面有刷新按钮就触发一次即时刷新；另由 1s gatedInterval 自动收敛
          const btns = [...document.querySelectorAll('button')];
          const ref = btns.find(b => (b.textContent || '').includes('重新检测') || (b.textContent || '').includes('刷新'));
          if (ref) ref.click();
        })()
        """
    )
    time.sleep(1.15)


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

    ap = argparse.ArgumentParser(description="Submixr 13 组双主题与无障碍 CDP 截图及 DOM 断言工具")
    ap.add_argument("--cases", nargs="+", default=ALL_CASES, help="要运行的状态用例名称")
    ap.add_argument("--width", type=int, default=380, help="主浮窗逻辑宽度")
    ap.add_argument("--height", type=int, default=620, help="视口逻辑高度")
    ap.add_argument("--scale", type=int, default=2, help="设备像素比")
    ap.add_argument("--url", default="http://localhost:1420/", help="Vite dev server URL")
    ap.add_argument("--out", default="out/ui-browser", help="截图输出目录")
    args = ap.parse_args()

    repo = Path(__file__).resolve().parents[2]
    out_dir = repo / args.out
    out_dir.mkdir(parents=True, exist_ok=True)

    try:
        with urllib.request.urlopen(args.url, timeout=5) as r:
            print(f"OK  dev server 可达 (HTTP {r.status})")
    except Exception as e:  # noqa: BLE001
        print(f"FAIL  dev server 不可达：{args.url} ({e})", file=sys.stderr)
        return 1

    edge = find_edge()
    prof = tempfile.mkdtemp(prefix="submixr-shot-")
    proc = subprocess.Popen(
        [
            edge,
            "--headless=new",
            "--disable-gpu",
            "--hide-scrollbars",
            "--no-first-run",
            "--disable-extensions",
            "--disable-sync",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-component-update",
            f"--remote-debugging-port={CDP_PORT}",
            f"--user-data-dir={prof}",
            f"--window-size={args.width},{args.height}",
            f"--app={args.url}",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )

    failures: list[str] = []
    cdp: Cdp | None = None
    try:
        ver = wait_cdp(CDP_PORT)
        print(f"OK  CDP 就绪 ({ver.get('Browser')})")
        tab = find_page_tab(CDP_PORT)
        cdp = Cdp(tab["webSocketDebuggerUrl"])
        cdp.send("Page.enable")
        cdp.send("Runtime.enable")
        cdp.set_viewport(args.width, args.height, args.scale)
        cdp.set_media("dark")
        time.sleep(1.3)

        for case in args.cases:
            print(f"\n>>> 用例: {case}")
            reset_to_baseline(cdp, args.width, args.height, args.scale)

            is_light = case.startswith("light-")
            color_scheme = "light" if is_light else "dark"
            extra_features: list[dict[str, str]] = []
            expect_drawer = case.endswith("-drawer")
            expect_rt = case == "a11y-reduced-transparency"
            expect_rm = case == "a11y-reduced-motion"

            if case == "a11y-reduced-motion":
                extra_features.append({"name": "prefers-reduced-motion", "value": "reduce"})
            elif case == "a11y-reduced-transparency":
                extra_features.append({"name": "prefers-reduced-transparency", "value": "reduce"})
                cdp.eval_js("document.documentElement.dataset.reducedTransparency = 'true';")
            elif case == "a11y-high-contrast":
                extra_features.append({"name": "prefers-contrast", "value": "more"})

            cdp.set_media(color_scheme, extra_features)
            cdp.eval_js(
                f"""
                (async () => {{
                  document.documentElement.dataset.audit = 'true';
                  if (typeof window.__setTheme === 'function') {{
                    await window.__setTheme({json.dumps('light' if is_light else 'dark')});
                  }}
                  document.documentElement.style.background = {json.dumps('#F5F5F7' if is_light else '#18181B')};
                }})()
                """
            )
            time.sleep(0.45)

            if case.endswith("-icons"):
                cdp.eval_js("document.querySelector('[data-testid=\"brand-icon-trigger\"]')?.click()")
                time.sleep(0.35)
            elif case.endswith("-drawer"):
                cdp.set_viewport(720, args.height, args.scale)
                cdp.eval_js("document.querySelector('[data-testid=\"drawer-toggle\"]')?.click()")
                time.sleep(0.65)
            elif case.endswith("-profiles"):
                cdp.eval_js("document.querySelector('[data-testid=\"profile-trigger\"]')?.click()")
                time.sleep(0.35)
                # 点击应用第一个内置配方展示逐项读回反馈结果
                cdp.eval_js(
                    """
                    (() => {
                      const item = document.querySelector('[data-testid="profile-item"]');
                      if (item) item.click();
                    })()
                    """
                )
                time.sleep(0.45)
            elif case.endswith("-empty"):
                cdp.eval_js("if (typeof window.__mockAppsOverride === 'function') window.__mockAppsOverride([]);")
                trigger_reload_cycle(cdp)
            elif case.endswith("-onboarding"):
                cdp.eval_js("if (typeof window.__mockOnboardingOverride === 'function') window.__mockOnboardingOverride(false);")
                cdp.eval_js("document.querySelector('[data-testid=\"onboarding-trigger\"]')?.click()")
                time.sleep(0.55)
            elif case.startswith("a11y-"):
                trigger_reload_cycle(cdp)

            check = cdp.eval_js(
                JS_ASSERT_TEMPLATE
                % (
                    json.dumps(case),
                    json.dumps(expect_drawer),
                    json.dumps(expect_rt),
                    json.dumps(expect_rm),
                )
            )
            if not check or not check.get("ok"):
                errs = check.get("errors") if isinstance(check, dict) else ["断言返回空"]
                print(f"    FAIL 断言失败: {errs}")
                failures.append(f"{case}: {errs}")
            else:
                print("    PASS DOM 断言全部通过")

            shot_path = out_dir / f"{case}.png"
            nbytes = cdp.shot(shot_path)
            print(f"    SAVED {shot_path.name} ({nbytes / 1024:.1f} KB)")

    finally:
        if cdp:
            cdp.close()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(prof, ignore_errors=True)

    print("\n" + "=" * 74)
    print(f"执行用例总数: {len(args.cases)} | 失败: {len(failures)}")
    if failures:
        for f in failures:
            print(f"  - {f}")
        return 1
    print(f"全部 {len(args.cases)} 组截图及 DOM 断言均通过。产物目录：{out_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
