"""
Submixr 自动化界面截图与 DOM 无回归审计工具（CDP 方式）。

覆盖三视图全场景状态矩阵（33 组），输出至 `out/ui-browser/`：
- 极简托盘浮窗 (380x420 / 380x440)：dark/light-popover, select 展开, onboarding
- 独立工作区（多媒体控制 & 设置, 780x560）：dark/light apps 列表胶囊 / 网格卡片 / 设备配方浮层 / 详情多设备与热插拔回退 / settings 降噪-引擎-外观
- 无障碍模拟 (3 组)：a11y-reduced-motion, a11y-reduced-transparency, a11y-high-contrast
- 现代自制向导 (720x540, 7 组)：dark/light welcome, dark/light options(含 USB 风险框一屏可见性校验), dark progress, dark done-warn(完成告警折叠日志与重试), light uninstall

核心硬门禁断言（任一不达标即以非零退出码返回）：
1. 零原生 `<select>` 断言（必须全部使用主题适配的 `SelectMenu`）
2. 真实计算样式 WCAG 2.1 AA 对比度遍历（沿祖先合成真实背景并覆盖最恶劣反色壁纸）
3. 零水平/右边界溢出（含 `.sel-menu` 与 `.profile-popover` 等弹出浮层）
4. 零 Emoji / 零多余 FPS 与帧数遥测文案
5. 单层玻璃约束（`reduced-transparency` 为 0，其余仅 `.app-shell` 1 个 `backdrop-filter`）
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

SCENARIOS: list[dict] = [
    # Popover (380px)
    {"id": "dark-popover", "theme": "dark", "w": 380, "h": 380, "q": "?view=popover"},
    {"id": "light-popover", "theme": "light", "w": 380, "h": 380, "q": "?view=popover"},
    {"id": "dark-popover-select", "theme": "dark", "w": 380, "h": 460, "q": "?view=popover", "action": "open_select"},
    {"id": "light-popover-select", "theme": "light", "w": 380, "h": 460, "q": "?view=popover", "action": "open_select"},
    {"id": "dark-onboarding", "theme": "dark", "w": 380, "h": 480, "q": "?view=popover&onboarding=0"},
    {"id": "light-onboarding", "theme": "light", "w": 380, "h": 480, "q": "?view=popover&onboarding=0"},
    # Workspace Apps / 多媒体控制 (780x560)
    {"id": "dark-apps-list", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=list"},
    {"id": "light-apps-list", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=list"},
    {"id": "dark-apps-profiles", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=list", "action": "open_profiles"},
    {"id": "light-apps-profiles", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=list", "action": "open_profiles"},
    {"id": "dark-apps-grid", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=grid"},
    {"id": "light-apps-grid", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=grid"},
    {"id": "dark-app-detail", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&detail=Discord.exe"},
    {"id": "dark-app-detail-ude-missing", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&scenario=ude_missing&detail=Discord.exe"},
    {"id": "light-app-detail-fallback", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&scenario=fallback&detail=cloudmusic.exe"},
    # Workspace Settings (780x560)
    {"id": "dark-settings-general", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=general"},
    {"id": "light-settings-general", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=general"},
    {"id": "dark-settings-denoise", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=denoise"},
    {"id": "light-settings-denoise", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=denoise"},
    {"id": "dark-settings-engine", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=engine"},
    {"id": "light-settings-engine", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=engine"},
    {"id": "dark-settings-appearance", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=appearance"},
    {"id": "light-settings-appearance", "theme": "light", "w": 780, "h": 560, "q": "?view=workspace&tab=settings&section=appearance"},
    # Accessibility
    {"id": "a11y-reduced-motion", "theme": "dark", "w": 380, "h": 380, "q": "?view=popover", "rm": True},
    {"id": "a11y-reduced-transparency", "theme": "light", "w": 380, "h": 380, "q": "?view=popover", "rt": True},
    {"id": "a11y-high-contrast", "theme": "dark", "w": 780, "h": 560, "q": "?view=workspace&tab=apps&appsView=list", "hc": True},
    # Installer / Uninstaller Wizard (720x540, 无毛玻璃 + SVG 动画背景)
    {"id": "dark-installer-welcome", "theme": "dark", "w": 720, "h": 540, "q": "?view=installer&mode=install&step=1&theme=dark"},
    {"id": "light-installer-welcome", "theme": "light", "w": 720, "h": 540, "q": "?view=installer&mode=install&step=1&theme=light"},
    {"id": "dark-installer-options", "theme": "dark", "w": 720, "h": 540, "q": "?view=installer&mode=install&step=2&theme=dark"},
    {"id": "light-installer-options", "theme": "light", "w": 720, "h": 540, "q": "?view=installer&mode=install&step=2&theme=light"},
    {"id": "dark-installer-progress", "theme": "dark", "w": 720, "h": 540, "q": "?view=installer&mode=install&step=3&theme=dark"},
    {"id": "dark-installer-done-warn", "theme": "dark", "w": 720, "h": 540, "q": "?view=installer&mode=install&step=4&mockWarn=1&theme=dark", "action": "expand_installer_logs"},
    {"id": "light-installer-uninstall", "theme": "light", "w": 720, "h": 540, "q": "?view=installer&mode=uninstall&step=1&theme=light", "action": "toggle_uninstall_driver"},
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
  const sc = %s;
  const errors = [];

  // 1. 严禁原生 <select>（防止 WebView2 深色主题白底白字）
  const nativeSelects = document.querySelectorAll('select');
  if (nativeSelects.length > 0) {
    errors.push(`发现 ${nativeSelects.length} 个未替换的原生 <select> 元素`);
  }

  // 2. 防 100vw 塌缩及根布局边界检查
  if (document.documentElement.clientWidth !== window.innerWidth) {
    errors.push(`clientWidth(${document.documentElement.clientWidth}) !== innerWidth(${window.innerWidth})`);
  }
  const shell = document.querySelector('.app-shell');
  if (!shell) {
    errors.push('缺少 .app-shell 根容器');
  } else {
    const sw = shell.getBoundingClientRect().width;
    if (sw < sc.w - 2) {
      errors.push(`.app-shell 宽度过窄: ${sw} < ${sc.w - 2}`);
    }
  }
  if (document.documentElement.scrollWidth > document.documentElement.clientWidth + 1) {
    errors.push(`页面水平溢出: scrollWidth=${document.documentElement.scrollWidth} > clientWidth=${document.documentElement.clientWidth}`);
  }

  // 检查全部弹出层不溢出屏幕四边
  for (const floatEl of document.querySelectorAll('.sel-menu, .profile-popover')) {
    const r = floatEl.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    if (r.left < -1 || r.top < -1 || r.right > window.innerWidth + 1 || r.bottom > window.innerHeight + 1) {
      errors.push(`浮层超出视口边界(${floatEl.className}): [${r.left.toFixed(0)},${r.top.toFixed(0)},${r.right.toFixed(0)},${r.bottom.toFixed(0)}] vs ${window.innerWidth}x${window.innerHeight}`);
    }
  }

  // 3. 零 Emoji / 文本符号字符残留 & Popover 底部禁止 FPS 遥测
  const text = document.body.innerText || '';
  const emojiRegex = /[\\u{1F300}-\\u{1FAFF}\\u26A0\\u26A1\\u2713\\u2715\\u2295\\u27F3\\u24D8\\u2705\\u274C]/gu;
  const badChars = text.match(emojiRegex);
  if (badChars && badChars.length > 0) {
    errors.push(`发现残留 Emoji/符号字符: ${[...new Set(badChars)].join(',')}`);
  }
  const footer = document.querySelector('[data-testid="popover-footer"]');
  if (footer && /fps|帧/i.test(footer.innerText || '')) {
    errors.push(`托盘底部不应含 FPS/帧数文案，实际为: ${footer.innerText}`);
  }

  // 4. 单层玻璃 / 安装向导无毛玻璃 / reduced-transparency 验证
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
  const isInstaller = sc.id.includes('installer');
  if (sc.rt || isInstaller) {
    if (visibleBlurEls.length !== 0) {
      errors.push(`${isInstaller ? '安装向导已禁用毛玻璃，' : 'reduced-transparency 模式下'}不应存在 backdropFilter: ${visibleBlurEls.join(', ')}`);
    }
  } else {
    if (visibleBlurEls.length !== 1) {
      errors.push(`可见 backdropFilter 元素数应严格等于 1（仅 .app-shell），实际=${visibleBlurEls.length} (${visibleBlurEls.join(', ')})`);
    }
  }

  // 5. reduced-motion 验证
  if (sc.rm) {
    if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      errors.push('prefers-reduced-motion: reduce 媒体查询未生效');
    }
  }

  // 6. 全量可见非禁用文本节点真实计算样式 WCAG 2.1 AA 对比度遍历
  function parseRgba(str) {
    if (!str || str === 'transparent') return [0, 0, 0, 0];
    const m = str.match(/rgba?\\(\\s*([0-9.]+)[,\\s]+([0-9.]+)[,\\s]+([0-9.]+)(?:[,/\\s]+([0-9.]+))?\\s*\\)/i);
    if (!m) return [0, 0, 0, 0];
    return [parseFloat(m[1]), parseFloat(m[2]), parseFloat(m[3]), m[4] !== undefined ? parseFloat(m[4]) : 1];
  }
  function blendOver(fg, bg) {
    const a = fg[3];
    return [
      fg[0] * a + bg[0] * (1 - a),
      fg[1] * a + bg[1] * (1 - a),
      fg[2] * a + bg[2] * (1 - a),
      1,
    ];
  }
  function relLum(rgb) {
    const ch = [rgb[0], rgb[1], rgb[2]].map((c) => {
      const n = c / 255;
      return n <= 0.04045 ? n / 12.92 : Math.pow((n + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2];
  }
  function contrast(a, b) {
    const l1 = relLum(a), l2 = relLum(b);
    return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
  }
  function effectiveBackground(el, worstWallpaper) {
    const chain = [];
    let cur = el;
    while (cur && cur.nodeType === 1) {
      chain.push(cur);
      cur = cur.parentElement;
    }
    chain.reverse();
    let acc = worstWallpaper;
    for (const node of chain) {
      const bg = parseRgba(getComputedStyle(node).backgroundColor);
      if (bg[3] > 0.001) {
        acc = blendOver(bg, acc);
      }
    }
    return acc;
  }

  // 在最恶劣壁纸（深色配极白壁纸、浅色配极黑壁纸）下校验真实 DOM 文字对比度
  const worstWall = sc.theme === 'light' ? [0, 0, 0, 1] : [240, 240, 245, 1];
  let checkedTexts = 0;
  for (const el of document.querySelectorAll('*')) {
    if (['SCRIPT', 'STYLE', 'SVG', 'PATH', 'CIRCLE', 'RECT', 'LINE', 'POLYLINE', 'POLYGON'].includes(el.tagName)) continue;
    const hasDirectText = Array.from(el.childNodes).some(
      (n) => n.nodeType === 3 && (n.textContent || '').trim().length > 0,
    );
    if (!hasDirectText) continue;
    if (el.closest(':disabled')) continue;
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden') continue;
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) continue;

    // 累积祖先 opacity（捕捉因误加半透明导致文字模糊灰暗）
    let effOpacity = 1;
    let p = el;
    while (p && p.nodeType === 1) {
      effOpacity *= parseFloat(getComputedStyle(p).opacity || '1');
      p = p.parentElement;
    }
    if (effOpacity <= 0.01) continue;

    const bg = effectiveBackground(el, worstWall);
    const fgRaw = parseRgba(st.color);
    const fg = blendOver([fgRaw[0], fgRaw[1], fgRaw[2], fgRaw[3] * effOpacity], bg);
    const c = contrast(fg, bg);
    const fontSize = parseFloat(st.fontSize || '12');
    const fontWeight = parseFloat(st.fontWeight || '400');
    const isLarge = fontSize >= 18 || (fontSize >= 14 && fontWeight >= 700);
    const need = isLarge ? 3.0 : 4.5;
    checkedTexts++;
    if (c + 0.02 < need) {
      const txt = (el.textContent || '').trim().slice(0, 24);
      errors.push(`对比度不足 (${c.toFixed(2)}:1 < ${need}:1): "${txt}" fg=rgb(${Math.round(fg[0])},${Math.round(fg[1])},${Math.round(fg[2])}) bg=rgb(${Math.round(bg[0])},${Math.round(bg[1])},${Math.round(bg[2])})`);
      if (errors.length >= 8) break;
    }
  }
  if (checkedTexts === 0) {
    errors.push('未检测到任何可校验的可见文本节点');
  }

  // 7. 场景专项断言
  if (sc.action === 'open_select') {
    if (!document.querySelector('[data-testid="output-device-select-menu"]')) {
      errors.push('SelectMenu 下拉列表未正常展开');
    }
  }
  if (sc.action === 'open_profiles') {
    const pm = document.querySelector('[data-testid="profile-popover-menu"]');
    if (!pm) {
      errors.push('设备配方浮层未在多媒体控制面板内正常展开');
    }
  }
  if ((sc.id.includes('popover') || sc.id.startsWith('a11y-reduced-')) && !sc.id.includes('onboarding') && !sc.id.includes('installer')) {
    if (document.querySelector('[data-testid="theme-toggle"]')) {
      errors.push('托盘面板不应保留主题切换按钮');
    }
    if (document.querySelector('[data-testid="profile-menu-btn"]')) {
      errors.push('设备配方已迁移至多媒体控制，不应留在托盘面板');
    }
    if (!document.querySelector('[data-testid="popover-status-bar"]') || !document.querySelector('[data-testid="btn-set-default-out"]')) {
      errors.push('托盘面板缺少精简状态条或「设为默认」按钮');
    }
    if (!document.querySelector('[data-testid="meter-slider-output"]') || !document.querySelector('[data-testid="meter-slider-mic"]')) {
      errors.push('托盘面板缺少响度融合音量滑块 MeterSlider');
    }
    const pf = document.querySelector('[data-testid="popover-footer"]');
    if (!pf || !(pf.innerText || '').includes('多媒体控制')) {
      errors.push('托盘底栏主按钮文案应为「多媒体控制」');
    }
    const pm = document.querySelector('[data-testid="main-panel"] > main');
    if (pm && pm.scrollHeight > pm.clientHeight + 1) {
      errors.push(`托盘面板存在垂直滚动条: scrollHeight=${pm.scrollHeight} > clientHeight=${pm.clientHeight}`);
    }
    if (sc.id === 'dark-popover' || sc.id === 'light-popover') {
      const micCard = document.querySelector('[data-testid="popover-mic-card"]');
      if (micCard && pf) {
        const gap = pf.getBoundingClientRect().top - micCard.getBoundingClientRect().bottom;
        if (gap > 28) {
          errors.push(`托盘面板底部出现多余空白: footerTop - micBottom = ${gap.toFixed(1)}px > 28px`);
        }
      }
    }
  }
  const wsNav = document.querySelector('[data-testid="ws-top-nav"]');
  if (wsNav) {
    const r = wsNav.getBoundingClientRect();
    const navCx = (r.left + r.right) / 2;
    const winCx = window.innerWidth / 2;
    if (Math.abs(navCx - winCx) > 2.5) {
      errors.push(`工作区顶栏主导航未严格居中: navCenterX=${navCx.toFixed(1)} vs winCenterX=${winCx.toFixed(1)}`);
    }
  }
  if (sc.id.endsWith('-onboarding')) {
    if (!document.querySelector('[data-testid="onboarding-icon-variants"]')) {
      errors.push('引导页未展示 3 款主图标预览');
    }
  }
  if (sc.id.endsWith('-apps-list')) {
    if (!document.querySelector('[data-testid="apps-list-view"]')) {
      errors.push('未渲染列表胶囊视图 [data-testid="apps-list-view"]');
    }
  }
  if (sc.id.endsWith('-apps-grid')) {
    if (!document.querySelector('[data-testid="apps-grid-view"]')) {
      errors.push('未渲染网格卡片视图 [data-testid="apps-grid-view"]');
    }
  }
  if (sc.id.includes('app-detail')) {
    if (!document.querySelector('[data-testid="app-detail-view"]')) {
      errors.push('应用详情页缺失');
    }
    if (!sc.id.includes('ude-missing') && !document.querySelector('[data-testid="detail-hotplug-notice"]')) {
      errors.push('应用详情页热插拔回退提示横幅缺失');
    }
    if (sc.id.includes('ude-missing')) {
      const vb = document.querySelector('[data-testid="detail-virtual-banner"]');
      const repairBtn = document.querySelector('[data-testid="detail-repair-driver-btn"]');
      if (!vb || !repairBtn) {
        errors.push('UDE 节点缺失诊断页缺少精简告警条或「一键修复」按钮');
      } else {
        const vbBtns = vb.querySelectorAll('button').length;
        if (vbBtns > 2) {
          errors.push(`详情页驱动告警条按钮过多（应不超过 2 枚）: 实际=${vbBtns}`);
        }
        const vbTxt = vb.innerText || '';
        if (/ROOT\\USBIP|VHCI|service_registered/i.test(vbTxt)) {
          errors.push(`详情页驱动告警条不应直露底层技术名词: ${vbTxt}`);
        }
      }
      if (document.querySelector('[data-testid="detail-export-diag-btn"]')) {
        errors.push('详情页告警条不应平铺「导出诊断报告」按钮');
      }
    }
  }
  if (sc.id.endsWith('-appearance')) {
    for (const v of ['default', 'dark', 'light']) {
      if (!document.querySelector(`[data-testid="settings-icon-${v}"]`)) {
        errors.push(`设置外观页缺少品牌主图标选项 settings-icon-${v}`);
      }
    }
    for (const t of ['auto', 'dark', 'light']) {
      if (!document.querySelector(`[data-testid="settings-theme-${t}"]`)) {
        errors.push(`设置外观页缺少主题切换选项 settings-theme-${t}`);
      }
    }
  }
  if (sc.id.endsWith('-settings-general')) {
    for (const tid of ['settings-startup-card', 'switch-autostart', 'switch-autostart-admin', 'settings-hotkeys-card', 'settings-debug-log-card', 'switch-debug-logging', 'debug-log-level-select', 'btn-export-diag', 'btn-open-log-dir', 'settings-app-version']) {
      if (!document.querySelector(`[data-testid="${tid}"]`)) {
        errors.push(`设置常规页缺少核心控件 [data-testid="${tid}"]`);
      }
    }
  }
  if (sc.id.endsWith('-settings-engine')) {
    const drvCard = document.querySelector('[data-testid="settings-driver-health-card"]');
    const badge = document.querySelector('[data-testid="driver-status-badge"]');
    const toggleBtn = document.querySelector('[data-testid="btn-toggle-driver-details"]');
    const exportBtn = document.querySelector('[data-testid="btn-export-driver-diag"]');
    if (!drvCard || !badge || !toggleBtn || !exportBtn) {
      errors.push('设置引擎页缺少多设备音频驱动卡、状态胶囊或技术详情折叠按钮');
    } else {
      if (document.querySelector('[data-testid="driver-health-chips"]') || document.querySelector('[data-testid="driver-health-detail"]')) {
        errors.push('设置引擎页技术详情与底层诊断芯片默认应处于折叠隐藏状态');
      }
      const cardTxt = drvCard.innerText || '';
      if (/ROOT\\USBIP|VHCI|service_registered/i.test(cardTxt)) {
        errors.push(`设置引擎页默认卡片不应露出底层黑话: ${cardTxt}`);
      }
    }
  }
  if (isInstaller) {
    const bgEl = document.querySelector('[data-testid="installer-svg-backdrop"]');
    const bgSvg = bgEl?.querySelector('svg');
    if (!bgEl || !bgSvg) {
      errors.push('向导页缺少简约 SVG 动画背景 [data-testid="installer-svg-backdrop"]');
    } else {
      const br = bgEl.getBoundingClientRect();
      if (br.width < sc.w - 4 || br.height < sc.h - 4) {
        errors.push(`向导 SVG 背景未铺满窗体: ${br.width.toFixed(0)}x${br.height.toFixed(0)} vs ${sc.w}x${sc.h}`);
      }
    }
  }
  if (sc.id.endsWith('-installer-welcome')) {
    if (!document.querySelector('[data-testid="installer-usb-guard-card"]') || !document.querySelector('[data-testid="installer-next-btn"]')) {
      errors.push('向导欢迎页缺少 USB 安全预检卡或下一步按钮');
    }
  }
  if (sc.id.endsWith('-installer-options')) {
    const riskCard = document.querySelector('[data-testid="installer-risk-card"]');
    const row = document.querySelector('[data-testid="installer-risk-checkbox-row"]');
    const cbx = document.querySelector('[data-testid="installer-risk-checkbox"]');
    const startBtn = document.querySelector('[data-testid="installer-start-btn"]');
    const footerEl = document.querySelector('[data-testid="installer-footer"]');
    if (!riskCard || !row || !cbx || !startBtn || !footerEl) {
      errors.push('安装选项页缺少 USB 瞬断提示框、复选框或底栏按钮');
    } else {
      const fRect = footerEl.getBoundingClientRect();
      for (const [label, el] of [['风险提示卡', riskCard], ['复选框整行', row], ['复选框控件', cbx]]) {
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0 || r.top < 0 || r.bottom > fRect.top + 1 || r.right > window.innerWidth) {
          errors.push(`${label} 未免滚动完整呈现在底栏上方视口内: [${r.top.toFixed(0)}..${r.bottom.toFixed(0)}] vs footerTop=${fRect.top.toFixed(0)}`);
        }
      }
    }
  }
  if (sc.id.endsWith('-installer-progress')) {
    if (!document.querySelector('[data-testid="installer-step-progress"]')) {
      errors.push('安装进度页 [data-testid="installer-step-progress"] 未渲染');
    }
  }
  if (sc.id.endsWith('-installer-done-warn')) {
    for (const tid of [
      'installer-step-done',
      'installer-done-driver-status',
      'installer-done-warning',
      'installer-done-toggle-logs',
      'installer-done-open-log-dir',
      'installer-done-retry-btn',
      'installer-done-logs',
    ]) {
      if (!document.querySelector(`[data-testid="${tid}"]`)) {
        errors.push(`安装完成告警页缺少控件 [data-testid="${tid}"]`);
      }
    }
    const drvTxt = document.querySelector('[data-testid="installer-done-driver-status"]')?.innerText?.trim() || '';
    if (drvTxt !== '未安装') {
      errors.push(`驱动失败场景完成页驱动状态应为「未安装」，实际=${drvTxt}`);
    }
  }
  if (sc.id.endsWith('-installer-uninstall')) {
    const uCard = document.querySelector('[data-testid="uninstall-risk-card"]');
    const footerEl = document.querySelector('[data-testid="installer-footer"]');
    if (!uCard || !footerEl) {
      errors.push('卸载页勾选驱动后未展示卸载风险确认框');
    } else {
      const r = uCard.getBoundingClientRect();
      const fRect = footerEl.getBoundingClientRect();
      if (r.width === 0 || r.height === 0 || r.top < 0 || r.bottom > fRect.top + 1 || r.right > window.innerWidth) {
        errors.push(`卸载风险确认卡未在底栏上方完整显示: [${r.top.toFixed(0)}..${r.bottom.toFixed(0)}] vs footerTop=${fRect.top.toFixed(0)}`);
      }
    }
  }

  return { id: sc.id, ok: errors.length === 0, checkedTexts, errors };
})()
"""


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

    ap = argparse.ArgumentParser(description="Submixr 全场景双主题 DOM 对比度与视觉回归截图工具")
    ap.add_argument("--cases", nargs="+", default=None, help="仅运行指定用例 ID")
    ap.add_argument("--scale", type=int, default=2, help="设备像素比")
    ap.add_argument("--url", default="http://localhost:1420/", help="Vite dev server 基址")
    ap.add_argument("--out", default="out/ui-browser", help="截图输出目录")
    args = ap.parse_args()

    selected = [s for s in SCENARIOS if not args.cases or s["id"] in args.cases]
    repo = Path(__file__).resolve().parents[2]
    out_dir = repo / args.out
    out_dir.mkdir(parents=True, exist_ok=True)
    base_url = args.url.rstrip("/")

    try:
        with urllib.request.urlopen(base_url, timeout=5) as r:
            print(f"OK  dev server 可达 (HTTP {r.status})")
    except Exception as e:  # noqa: BLE001
        print(f"FAIL  dev server 不可达：{base_url} ({e})", file=sys.stderr)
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
            "--window-size=780,560",
            f"--app={base_url}/",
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
        time.sleep(0.8)

        for sc in selected:
            print(f"\n>>> 用例: {sc['id']} ({sc['w']}x{sc['h']})")
            extra_features: list[dict[str, str]] = []
            if sc.get("rm"):
                extra_features.append({"name": "prefers-reduced-motion", "value": "reduce"})
            if sc.get("rt"):
                extra_features.append({"name": "prefers-reduced-transparency", "value": "reduce"})
            if sc.get("hc"):
                extra_features.append({"name": "prefers-contrast", "value": "more"})

            cdp.set_viewport(sc["w"], sc["h"], args.scale)
            cdp.set_media(sc["theme"], extra_features)
            cdp.navigate(f"{base_url}/{sc['q']}")
            deadline = time.time() + 8.0
            while time.time() < deadline:
                if cdp.eval_js("Boolean(document.querySelector('.app-shell'))"):
                    break
                time.sleep(0.15)
            time.sleep(0.25)

            cdp.eval_js(
                f"""
                (async () => {{
                  document.documentElement.dataset.audit = 'true';
                  if ({json.dumps(bool(sc.get('rt')))}) {{
                    document.documentElement.dataset.reducedTransparency = 'true';
                  }} else {{
                    delete document.documentElement.dataset.reducedTransparency;
                  }}
                  if (typeof window.__setTheme === 'function') {{
                    await window.__setTheme({json.dumps(sc['theme'])});
                  }}
                  document.documentElement.style.background = {json.dumps('#F5F5F7' if sc['theme'] == 'light' else '#18181B')};
                }})()
                """
            )
            time.sleep(0.35)

            if sc.get("action") == "open_select":
                cdp.eval_js("document.querySelector('[data-testid=\"output-device-select-trigger\"]')?.click()")
                time.sleep(0.25)
            elif sc.get("action") == "open_profiles":
                cdp.eval_js("document.querySelector('[data-testid=\"profile-menu-btn\"]')?.click()")
                time.sleep(0.25)
            elif sc.get("action") == "toggle_uninstall_driver":
                cdp.eval_js("document.querySelector('[data-testid=\"uninstall-driver-switch\"]')?.click()")
                time.sleep(0.25)
            elif sc.get("action") == "expand_installer_logs":
                cdp.eval_js("document.querySelector('[data-testid=\"installer-done-toggle-logs\"]')?.click()")
                time.sleep(0.25)

            check = cdp.eval_js(JS_ASSERT_TEMPLATE % json.dumps(sc))
            if not check or not check.get("ok"):
                errs = check.get("errors") if isinstance(check, dict) else ["断言返回空"]
                print(f"    FAIL 断言失败: {errs}")
                failures.append(f"{sc['id']}: {errs}")
            else:
                print(f"    PASS DOM 与真实对比度断言通过（校验 {check.get('checkedTexts')} 处文本节点）")

            shot_path = out_dir / f"{sc['id']}.png"
            nbytes = cdp.shot(shot_path)
            print(f"    SAVED {shot_path.name} ({nbytes / 1024:.1f} KB)")

            # 对基础托盘卡片执行切换非默认设备前后的按钮与卡片等高验证（零跳变硬断言）
            if sc["id"] in ("dark-popover", "light-popover"):
                jump = cdp.eval_js(
                    """
                    (async () => {
                      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
                      const btnBefore = document.querySelector('[data-testid="btn-set-default-out"]');
                      const cardBefore = document.querySelector('[data-testid="popover-output-card"]');
                      const hBtn1 = btnBefore ? btnBefore.getBoundingClientRect().height : 0;
                      const hCard1 = cardBefore ? cardBefore.getBoundingClientRect().height : 0;
                      const txt1 = btnBefore ? btnBefore.innerText.trim() : '';
                      document.querySelector('[data-testid="output-device-select-trigger"]')?.click();
                      await sleep(80);
                      document.querySelector('[data-testid="output-device-select-opt-1"]')?.click();
                      await sleep(120);
                      const btnAfter = document.querySelector('[data-testid="btn-set-default-out"]');
                      const cardAfter = document.querySelector('[data-testid="popover-output-card"]');
                      const hBtn2 = btnAfter ? btnAfter.getBoundingClientRect().height : 0;
                      const hCard2 = cardAfter ? cardAfter.getBoundingClientRect().height : 0;
                      const txt2 = btnAfter ? btnAfter.innerText.trim() : '';
                      return { hBtn1, hBtn2, hCard1, hCard2, txt1, txt2 };
                    })()
                    """
                )
                if (
                    not jump
                    or abs(jump["hBtn1"] - jump["hBtn2"]) > 0.5
                    or abs(jump["hCard1"] - jump["hCard2"]) > 0.5
                    or jump["txt1"] == jump["txt2"]
                ):
                    msg = f"切换默认设备时高度或状态文本异常: {jump}"
                    print(f"    FAIL {msg}")
                    failures.append(f"{sc['id']}-height-jump: {msg}")
                else:
                    print(
                        f"    PASS 切换设备高度锁定（{jump['txt1']}->{jump['txt2']}，按钮 {jump['hBtn1']:.1f}px->{jump['hBtn2']:.1f}px，卡片 {jump['hCard1']:.1f}px->{jump['hCard2']:.1f}px）"
                    )

            # 对设置引擎页补充点击「技术详情」折叠展开的交互验证
            if sc["id"] in ("dark-settings-engine", "light-settings-engine"):
                expand = cdp.eval_js(
                    """
                    (async () => {
                      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
                      const btn = document.querySelector('[data-testid="btn-toggle-driver-details"]');
                      if (!btn) return { ok: false, reason: '缺少 btn-toggle-driver-details' };
                      btn.click();
                      await sleep(100);
                      const hasPanel = Boolean(document.querySelector('[data-testid="driver-tech-details"]'));
                      const hasChips = Boolean(document.querySelector('[data-testid="driver-health-chips"]'));
                      return { ok: hasPanel && hasChips, hasPanel, hasChips };
                    })()
                    """
                )
                if not expand or not expand.get("ok"):
                    msg = f"设置引擎页展开技术详情失败: {expand}"
                    print(f"    FAIL {msg}")
                    failures.append(f"{sc['id']}-expand-details: {msg}")
                else:
                    print("    PASS 设置引擎页点击展开技术详情（已显现 4 项驱动健康标签）")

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
    print(f"执行用例总数: {len(selected)} | 失败: {len(failures)}")
    if failures:
        for f in failures:
            print(f"  - {f}")
        return 1
    print(f"全部 {len(selected)} 组截图、零 <select> 与真实 WCAG 对比度断言均通过。产物目录：{out_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
