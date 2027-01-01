"""
Submixr 前端全场景自动化截图与 DOM/几何/对比度深度审计工具（CDP 驱动）。

功能特性：
1. 自动启停本地前端服务（支持 Vite dev / 独立产物 dist-ui-audit preview / 复用外部服务），结束自动清理进程树。
2. 覆盖四类独立窗口与全部最新页面、双主题、交互展开态、640x460 最小窗压测及无障碍模式。
3. 深度几何与视觉检测：
   - 零原生 `<select>` / 零 Emoji / 零多余 FPS 文案
   - 真实合成背景 WCAG 2.1 AA 对比度遍历（最恶劣反色壁纸压测）
   - 零页面水平溢出与零浮层视口越界
   - 浮层轮廓丢失检查（无边框且无阴影）与祖先 `overflow: hidden` 裁切检查
   - 多行 `<textarea rows>=2>` 异常扁平（高度塌陷）检查
   - 同排工具栏/底栏按钮高度偏差检查与按钮文字意外换行/截断检查
   - 兄弟交互按钮视觉重叠与过小字号（< 11px）统计
4. 生成全量 PNG 截图及结构化报告 `audit-report.json` / `audit-report.md`。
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
from pathlib import Path
from typing import Any

try:
    import websocket  # type: ignore
except ImportError:
    print("缺少依赖 websocket-client，请先安装：python -m pip install websocket-client", file=sys.stderr)
    sys.exit(2)

logging.basicConfig(
    level=logging.INFO,
    format="[%(levelname)s] %(message)s",
)
logger = logging.getLogger("submixr.ui_audit")

EDGE_CANDIDATES: list[Path] = [
    Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
    Path(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
    Path(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
]

# 全场景矩阵：按组分类，便于快速定向复测或全量审计
SCENARIOS: list[dict[str, Any]] = [
    # 1. 托盘左键音量浮窗（380px 定宽，新版全设备平铺）
    {
        "id": "dark-popover",
        "group": "popover",
        "theme": "dark",
        "w": 380,
        "h": 540,
        "q": "?view=popover",
    },
    {
        "id": "light-popover",
        "group": "popover",
        "theme": "light",
        "w": 380,
        "h": 540,
        "q": "?view=popover",
    },
    {
        "id": "dark-popover-bt",
        "group": "popover",
        "theme": "dark",
        "w": 380,
        "h": 620,
        "q": "?view=popover&btState=streaming",
    },
    {
        "id": "light-popover-bt",
        "group": "popover",
        "theme": "light",
        "w": 380,
        "h": 620,
        "q": "?view=popover&btState=streaming",
    },
    {
        "id": "dark-onboarding",
        "group": "popover",
        "theme": "dark",
        "w": 380,
        "h": 480,
        "q": "?view=popover&onboarding=0",
    },
    {
        "id": "light-onboarding",
        "group": "popover",
        "theme": "light",
        "w": 380,
        "h": 480,
        "q": "?view=popover&onboarding=0",
    },
    # 2. 自定义托盘右键菜单（224px 定宽）
    {
        "id": "dark-tray-menu",
        "group": "tray-menu",
        "theme": "dark",
        "w": 224,
        "h": 340,
        "q": "?view=tray-menu&btState=streaming",
    },
    {
        "id": "light-tray-menu",
        "group": "tray-menu",
        "theme": "light",
        "w": 224,
        "h": 340,
        "q": "?view=tray-menu&btState=streaming",
    },
    # 3. 独立工作区：多媒体控制（标准 780x560 + 最小窗 640x460 压测）
    {
        "id": "dark-apps-list",
        "group": "apps",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=list",
    },
    {
        "id": "light-apps-list",
        "group": "apps",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=list",
    },
    {
        "id": "dark-apps-list-narrow",
        "group": "apps",
        "theme": "dark",
        "w": 640,
        "h": 460,
        "q": "?view=workspace&tab=apps&appsView=list",
    },
    {
        "id": "dark-apps-grid",
        "group": "apps",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=grid",
    },
    {
        "id": "light-apps-grid",
        "group": "apps",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=grid",
    },
    {
        "id": "dark-apps-profiles",
        "group": "apps",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=list",
        "actions": ["open_profiles"],
    },
    {
        "id": "light-apps-profiles",
        "group": "apps",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=list",
        "actions": ["open_profiles"],
    },
    {
        "id": "dark-apps-profiles-import",
        "group": "apps",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=list",
        "actions": ["open_profiles", "open_profiles_import"],
    },
    {
        "id": "dark-app-detail",
        "group": "apps",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&detail=Discord.exe",
    },
    {
        "id": "light-app-detail",
        "group": "apps",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&detail=Discord.exe",
    },
    {
        "id": "dark-app-detail-narrow",
        "group": "apps",
        "theme": "dark",
        "w": 640,
        "h": 460,
        "q": "?view=workspace&tab=apps&detail=Discord.exe",
    },
    {
        "id": "dark-app-detail-ude-missing",
        "group": "apps",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&scenario=ude_missing&detail=Discord.exe",
    },
    {
        "id": "light-app-detail-fallback",
        "group": "apps",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&scenario=fallback&detail=cloudmusic.exe",
    },
    # 4. 独立工作区：设备管理
    {
        "id": "dark-devices-render",
        "group": "devices",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=devices",
    },
    {
        "id": "light-devices-render",
        "group": "devices",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=devices",
    },
    {
        "id": "dark-devices-expanded",
        "group": "devices",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=devices",
        "actions": ["expand_first_device", "expand_other_batteries"],
    },
    {
        "id": "light-devices-expanded",
        "group": "devices",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=devices",
        "actions": ["expand_first_device", "expand_other_batteries"],
    },
    {
        "id": "dark-devices-capture",
        "group": "devices",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=devices",
        "actions": ["switch_devices_capture"],
    },
    {
        "id": "dark-devices-narrow",
        "group": "devices",
        "theme": "dark",
        "w": 640,
        "h": 460,
        "q": "?view=workspace&tab=devices",
    },
    *[
        {
            "id": f"{theme}-devices-bluetooth{suffix}",
            "group": "devices",
            "theme": theme,
            "w": width,
            "h": height,
            "q": "?view=workspace&tab=devices",
            "actions": ["switch_devices_bluetooth"],
        }
        for theme in ("dark", "light")
        for suffix, width, height in (("", 780, 560), ("-narrow", 640, 460))
    ],
    # 5. 独立工作区：蓝牙接收
    {
        "id": "dark-bluetooth-streaming",
        "group": "bluetooth",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=bluetooth&btState=streaming",
    },
    {
        "id": "light-bluetooth-streaming",
        "group": "bluetooth",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=bluetooth&btState=streaming",
    },
    {
        "id": "dark-bluetooth-cod",
        "group": "bluetooth",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=bluetooth&btState=streaming",
        "actions": ["expand_bt_cod", "scroll_main_bottom"],
    },
    # 6. 独立工作区：设置中心
    {
        "id": "dark-settings-general",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=general&blacklist=1",
    },
    {
        "id": "light-settings-general",
        "group": "settings",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=general&blacklist=1",
    },
    {
        "id": "dark-settings-general-blacklist",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=general&blacklist=1",
        "actions": ["scroll_to_blacklist", "open_blacklist"],
    },
    {
        "id": "dark-settings-general-bottom",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=general&blacklist=1",
        "actions": ["scroll_main_bottom"],
    },
    {
        "id": "dark-settings-denoise",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=denoise",
    },
    {
        "id": "light-settings-denoise",
        "group": "settings",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=denoise",
    },
    {
        "id": "dark-settings-denoise-eqapo",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=denoise",
        "actions": ["expand_eqapo", "scroll_main_bottom"],
    },
    {
        "id": "dark-settings-engine",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=engine",
    },
    {
        "id": "light-settings-engine",
        "group": "settings",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=engine",
    },
    {
        "id": "dark-settings-appearance",
        "group": "settings",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=appearance",
    },
    {
        "id": "light-settings-appearance",
        "group": "settings",
        "theme": "light",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=settings&section=appearance",
    },
    # 7. 无障碍模拟
    {
        "id": "a11y-reduced-motion",
        "group": "a11y",
        "theme": "dark",
        "w": 380,
        "h": 540,
        "q": "?view=popover",
        "rm": True,
    },
    {
        "id": "a11y-reduced-transparency",
        "group": "a11y",
        "theme": "light",
        "w": 380,
        "h": 540,
        "q": "?view=popover",
        "rt": True,
    },
    {
        "id": "a11y-high-contrast",
        "group": "a11y",
        "theme": "dark",
        "w": 780,
        "h": 560,
        "q": "?view=workspace&tab=apps&appsView=list",
        "hc": True,
    },
    # 8. 自制安装 / 卸载向导（720x540）
    {
        "id": "dark-installer-welcome",
        "group": "installer",
        "theme": "dark",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=install&step=1&theme=dark",
    },
    {
        "id": "light-installer-welcome",
        "group": "installer",
        "theme": "light",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=install&step=1&theme=light",
    },
    {
        "id": "dark-installer-options",
        "group": "installer",
        "theme": "dark",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=install&step=2&theme=dark",
    },
    {
        "id": "light-installer-options",
        "group": "installer",
        "theme": "light",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=install&step=2&theme=light",
    },
    {
        "id": "dark-installer-progress",
        "group": "installer",
        "theme": "dark",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=install&step=3&theme=dark",
    },
    {
        "id": "dark-installer-done-warn",
        "group": "installer",
        "theme": "dark",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=install&step=4&mockWarn=1&theme=dark",
        "actions": ["expand_installer_logs"],
    },
    {
        "id": "light-installer-uninstall",
        "group": "installer",
        "theme": "light",
        "w": 720,
        "h": 540,
        "q": "?view=installer&mode=uninstall&step=1&theme=light",
        "actions": ["toggle_uninstall_driver"],
    },
]


def add_interactive_views() -> None:
    """复用同一组窗口参数与模拟设备，校验操作后的独立窗口和次级状态。"""
    templates = {case["id"]: case for case in SCENARIOS}
    for theme in ("dark", "light"):
        for base, suffix, action in [
            ("onboarding", "ready", "onboarding_next"),
            ("apps-grid", "outputs", "open_outputs"),
            ("bluetooth-streaming", "outputs", "expand_bt_output"),
        ]:
            source = templates[f"{theme}-{base}"]
            SCENARIOS.append({**source, "id": f"{theme}-{base}-{suffix}", "actions": [action]})
        SCENARIOS.append({
            **templates[f"{theme}-popover-bt"], "id": f"{theme}-popover-bt-full",
        })
        for step, suffix in [(2, "progress"), (3, "done")]:
            SCENARIOS.append({
                **templates[f"{theme}-installer-welcome"], "id": f"{theme}-uninstall-{suffix}",
                "q": f"?view=installer&mode=uninstall&step={step}&theme={theme}",
            })
    SCENARIOS.append({
        **templates["dark-devices-capture"], "id": "light-devices-capture", "theme": "light",
    })
    SCENARIOS.append({
        **templates["dark-settings-general-blacklist"],
        "id": "light-settings-general-blacklist", "theme": "light", "w": 640, "h": 460,
    })
    SCENARIOS.append({
        **templates["dark-settings-general"],
        "id": "dark-settings-general-narrow", "w": 640, "h": 460,
    })


add_interactive_views()


@dataclass
class ManagedServer:
    """自动拉起的本地前端服务器句柄。"""

    url: str
    proc: subprocess.Popen[bytes] | None


def pick_free_port() -> int:
    """获取本机空闲 TCP 端口，避免与现有调试会话冲突。"""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def find_browser() -> Path:
    """查找本机 Edge 或 Chrome 可执行文件路径。"""
    for candidate in EDGE_CANDIDATES:
        if candidate.is_file():
            return candidate
    raise SystemExit("未找到 msedge.exe 或 chrome.exe，请检查浏览器安装路径")


def url_reachable(url: str, timeout_s: float = 2.0) -> bool:
    """检查目标 URL 是否返回正常 HTTP 响应。"""
    try:
        with urllib.request.urlopen(url, timeout=timeout_s) as resp:
            return 200 <= resp.status < 500
    except Exception:
        return False


def wait_http(url: str, timeout_s: float = 30.0) -> None:
    """轮询等待本地前端服务就绪。"""
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        if url_reachable(url, timeout_s=1.5):
            return
        time.sleep(0.3)
    raise SystemExit(f"等待前端服务就绪超时：{url}")


def kill_process_tree(proc: subprocess.Popen[bytes] | None) -> None:
    """在 Windows 下使用 taskkill /T /F 彻底清理子进程树。"""
    if proc is None:
        return
    if proc.poll() is not None:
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
    """按指定策略连接或自动拉起本地 Vite 服务。"""
    base_url = explicit_url.rstrip("/")
    if mode == "none":
        if not url_reachable(base_url):
            raise SystemExit(f"前端服务不可达：{base_url}")
        logger.info("复用外部前端服务：%s", base_url)
        return ManagedServer(url=base_url, proc=None)

    if mode == "auto" and url_reachable(base_url):
        logger.info("检测到现有前端服务，直接复用：%s", base_url)
        return ManagedServer(url=base_url, proc=None)

    npm_bin = shutil.which("npm.cmd") or shutil.which("npm")
    npx_bin = shutil.which("npx.cmd") or shutil.which("npx")
    if not npm_bin or not npx_bin:
        raise SystemExit("未在 PATH 中找到 npm / npx，无法自动启动前端服务")

    port = pick_free_port()
    target_url = f"http://127.0.0.1:{port}"

    if mode == "preview":
        # 输出到独立目录 dist-ui-audit，绝不污染用于出包的 dist/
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
        cmd = [npx_bin, "vite", "preview", "--host", "127.0.0.1", "--port", str(port), "--strictPort", "--outDir", "dist-ui-audit"]
        logger.info("启动独立预览服务器：%s", target_url)
    else:
        cmd = [npx_bin, "vite", "--host", "127.0.0.1", "--port", str(port), "--strictPort"]
        logger.info("自动启动临时 Vite 开发服务器：%s", target_url)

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
    """等待浏览器 CDP 调试端口就绪。"""
    deadline = time.time() + timeout_s
    last_err: Exception | None = None
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version", timeout=2) as r:
                return json.load(r)
        except Exception as exc:
            last_err = exc
            time.sleep(0.25)
    raise SystemExit(f"CDP 端口 {port} 未就绪：{last_err}")


def find_page_tab(port: int, needles: tuple[str, ...] = ("localhost", "127.0.0.1")) -> dict[str, Any]:
    """定位首个本地页面目标标签页。"""
    deadline = time.time() + 15.0
    tabs: list[dict[str, Any]] = []
    while time.time() < deadline:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=2) as r:
            tabs = json.load(r)
        page = next(
            (t for t in tabs if t.get("type") == "page" and any(n in t.get("url", "") for n in needles)),
            None,
        )
        if page:
            return page
        time.sleep(0.25)
    urls = [t.get("url") for t in tabs]
    raise SystemExit(f"找不到页面标签页。当前：{urls}")


class CdpSession:
    """轻量 Chrome DevTools Protocol WebSocket 会话。"""

    def __init__(self, ws_url: str) -> None:
        self.ws = websocket.create_connection(ws_url, timeout=40)
        self._id = 0

    def send(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        self._id += 1
        mid = self._id
        self.ws.send(json.dumps({"id": mid, "method": method, "params": params or {}}))
        while True:
            msg = json.loads(self.ws.recv())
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

    def set_viewport(self, width: int, height: int, scale: float) -> None:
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

    def capture_png(self, path: Path) -> int:
        res = self.send("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})
        data = base64.b64decode(res["data"])
        path.write_bytes(data)
        return len(data)

    def close(self) -> None:
        try:
            self.ws.close()
        except Exception:
            pass


def run_action(cdp: CdpSession, action: str) -> None:
    """执行场景前置交互动作。"""
    targets = {
        "open_blacklist": "btn-manage-blacklist",
        "open_outputs": "grid-output-trigger-Spotify.exe",
        "onboarding_next": "onboarding-next",
        "expand_bt_output": "bt-output-toggle",
        "switch_devices_bluetooth": "devices-tab-bluetooth",
    }
    if action in targets:
        cdp.eval_js(f"""document.querySelector('[data-testid="{targets[action]}"]').click()""")
        time.sleep(0.35)
    elif action == "open_profiles":
        cdp.eval_js('document.querySelector(\'[data-testid="profile-menu-btn"]\')?.click()')
        time.sleep(0.28)
    elif action == "open_profiles_import":
        cdp.eval_js(
            """
            (() => {
              const btns = Array.from(document.querySelectorAll('[data-testid="profile-popover-menu"] button'));
              const imp = btns.find((b) => (b.textContent || '').includes('导入'));
              imp?.click();
            })()
            """
        )
        time.sleep(0.25)
    elif action == "expand_first_device":
        cdp.eval_js('document.querySelector(\'[data-testid="managed-device-card"]\')?.click()')
        time.sleep(0.35)
    elif action == "expand_other_batteries":
        cdp.eval_js(
            """
            (() => {
              const btn = document.querySelector('[data-testid="other-wireless-batteries-card"] > button');
              btn?.click();
            })()
            """
        )
        time.sleep(0.35)
    elif action == "switch_devices_capture":
        cdp.eval_js('document.querySelector(\'[data-testid="devices-tab-capture"]\')?.click()')
        time.sleep(0.28)
    elif action == "expand_bt_cod":
        cdp.eval_js('document.querySelector(\'[data-testid="bt-cod-toggle"]\')?.click()')
        time.sleep(0.3)
    elif action == "expand_eqapo":
        cdp.eval_js('document.querySelector(\'[data-testid="eqapo-trigger"]\')?.click()')
        time.sleep(0.3)
    elif action == "expand_installer_logs":
        cdp.eval_js('document.querySelector(\'[data-testid="installer-done-toggle-logs"]\')?.click()')
        time.sleep(0.25)
    elif action == "toggle_uninstall_driver":
        cdp.eval_js('document.querySelector(\'[data-testid="uninstall-driver-switch"]\')?.click()')
        time.sleep(0.25)
    elif action == "scroll_to_blacklist":
        cdp.eval_js(
            """
            (() => {
              const card = document.querySelector('[data-testid="settings-blacklist-card"]');
              card?.scrollIntoView({ block: 'center' });
            })()
            """
        )
        time.sleep(0.25)
    elif action == "scroll_main_bottom":
        cdp.eval_js(
            """
            (() => {
              const candidates = Array.from(document.querySelectorAll('main div, [data-testid="main-panel"] div'));
              const scrollable = candidates
                .filter((el) => {
                  const st = getComputedStyle(el);
                  return (st.overflowY === 'auto' || st.overflowY === 'scroll') && el.scrollHeight > el.clientHeight + 8;
                })
                .sort((a, b) => (b.scrollHeight - b.clientHeight) - (a.scrollHeight - a.clientHeight));
              if (scrollable[0]) {
                scrollable[0].scrollTop = scrollable[0].scrollHeight;
              }
            })()
            """
        )
        time.sleep(0.25)


JS_AUDIT_SCRIPT = """
(() => {
  const sc = __SCENARIO_JSON__;
  const errors = [];
  const warnings = [];
  const metrics = {};

  const isVisibleEl = (el) => {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) <= 0.01) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0.5 && r.height > 0.5;
  };

  // 1. 严禁原生 <select>
  const nativeSelects = document.querySelectorAll('select');
  if (nativeSelects.length > 0) {
    errors.push(`发现 ${nativeSelects.length} 个未替换的原生 <select> 元素`);
  }

  // 2. 根布局边界与水平溢出检查
  if (document.documentElement.clientWidth !== window.innerWidth) {
    errors.push(`clientWidth(${document.documentElement.clientWidth}) !== innerWidth(${window.innerWidth})`);
  }
  const shell = document.querySelector('.app-shell');
  if (!shell) {
    errors.push('缺少 .app-shell 根容器');
  } else {
    const sw = shell.getBoundingClientRect().width;
    if (sw < sc.w - 2) {
      errors.push(`.app-shell 宽度过窄: ${sw.toFixed(1)} < ${sc.w - 2}`);
    }
  }
  if (document.documentElement.scrollWidth > document.documentElement.clientWidth + 1) {
    errors.push(`页面水平溢出: scrollWidth=${document.documentElement.scrollWidth} > clientWidth=${document.documentElement.clientWidth}`);
  }

  // 3. 浮层边界、轮廓（border/shadow）与祖先 overflow:hidden 裁切检测
  for (const floatEl of document.querySelectorAll('.sel-menu, .scene-popover, .scene-ctx-menu')) {
    if (!isVisibleEl(floatEl)) continue;
    const r = floatEl.getBoundingClientRect();
    const st = getComputedStyle(floatEl);
    if (r.left < -1 || r.top < -1 || r.right > window.innerWidth + 1 || r.bottom > window.innerHeight + 1) {
      errors.push(`浮层超出视口边界(${floatEl.className}): [${r.left.toFixed(0)},${r.top.toFixed(0)},${r.right.toFixed(0)},${r.bottom.toFixed(0)}] vs ${window.innerWidth}x${window.innerHeight}`);
    }
    const borderVisible =
      (parseFloat(st.borderTopWidth) > 0 && st.borderTopColor !== 'rgba(0, 0, 0, 0)' && st.borderTopColor !== 'transparent');
    if (!borderVisible && (!st.boxShadow || st.boxShadow === 'none')) {
      errors.push(`浮层缺少边框与阴影轮廓(${floatEl.className}): border=${st.borderTopWidth} ${st.borderTopColor}, boxShadow=${st.boxShadow}`);
    }
    let anc = floatEl.parentElement;
    while (anc && anc !== document.body) {
      const ast = getComputedStyle(anc);
      if (ast.overflow === 'hidden' || ast.overflowY === 'hidden' || ast.overflow === 'clip' || ast.overflowY === 'clip') {
        const ar = anc.getBoundingClientRect();
        if (r.bottom > ar.bottom + 1 || r.right > ar.right + 1 || r.top < ar.top - 1 || r.left < ar.left - 1) {
          // 固定定位的菜单可以逃逸滚动容器。超界时在四条边实际命中测试，仍要检查外层祖先。
          const x = (r.left + r.right) / 2, y = (r.top + r.bottom) / 2;
          const edges = [[x, r.top + 1], [x, r.bottom - 1], [r.left + 1, y], [r.right - 1, y]];
          if (edges.every(([px, py]) => floatEl.contains(document.elementFromPoint(px, py)))) break;
          errors.push(`浮层被祖先 overflow:hidden 裁切(${floatEl.className}): float=[${r.left.toFixed(0)},${r.top.toFixed(0)},${r.right.toFixed(0)},${r.bottom.toFixed(0)}] vs clip=[${ar.left.toFixed(0)},${ar.top.toFixed(0)},${ar.right.toFixed(0)},${ar.bottom.toFixed(0)}]`);
          break;
        }
      }
      anc = anc.parentElement;
    }
  }

  // 4. 零 Emoji / 符号字符与零 FPS 遥测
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

  // 5. 多行 textarea 高度塌陷检测（例如被全局 .inpx 固定 height 锁死）
  for (const ta of document.querySelectorAll('textarea')) {
    if (!isVisibleEl(ta)) continue;
    const rows = parseInt(ta.getAttribute('rows') || '2', 10);
    const h = ta.getBoundingClientRect().height;
    if (rows >= 2 && h < 44) {
      errors.push(`多行文本域高度异常塌陷: rows=${rows} 但实际高度=${h.toFixed(1)}px (class="${ta.className}")`);
    }
  }

  // 6. 顶栏、工具栏与底栏按钮对齐与高度一致性检查
  const rowSelectors = [
    '[data-testid="popover-footer"]',
    '[data-testid="devices-toolbar"]',
    '[data-testid="installer-footer"]',
    'header',
  ];
  for (const sel of rowSelectors) {
    const row = document.querySelector(sel);
    if (!row || !isVisibleEl(row)) continue;
    const directBtns = Array.from(row.querySelectorAll(':scope > button, :scope > div > button')).filter((b) => {
      if (!isVisibleEl(b)) return false;
      // 跳过导航分段内部与开关，专注主操作按钮行
      if (b.classList.contains('seg-btn') || b.getAttribute('role') === 'switch') return false;
      return true;
    });
    if (sel === '[data-testid="popover-footer"]' && directBtns.length >= 2) {
      const hs = directBtns.map((b) => b.getBoundingClientRect().height);
      const diff = Math.max(...hs) - Math.min(...hs);
      if (diff > 1.5) {
        warnings.push(`底栏按钮高度不一致(${sel}): ${hs.map((x) => x.toFixed(1)).join(' / ')}px`);
      }
    }
  }

  // 7. 按钮/胶囊水平溢出与文字意外折行检测
  let tinyFontCount = 0;
  const tinyFontSamples = [];
  for (const btn of document.querySelectorAll('button')) {
    if (!isVisibleEl(btn)) continue;
    if (btn.scrollWidth > btn.clientWidth + 2) {
      const lbl = (btn.innerText || btn.getAttribute('aria-label') || '').trim().slice(0, 24);
      warnings.push(`按钮内容水平溢出: "${lbl}" scrollW=${btn.scrollWidth} > clientW=${btn.clientWidth}`);
    }
  }

  // 8. 不可滚动卡片/容器横向溢出检查
  for (const el of document.querySelectorAll('.card, .toolbar-grid, .app-pill, .app-tile, .device-tile, .target-row')) {
    if (!isVisibleEl(el)) continue;
    const st = getComputedStyle(el);
    if (st.overflowX === 'auto' || st.overflowX === 'scroll') continue;
    if (el.scrollWidth > el.clientWidth + 3) {
      const idHint = el.getAttribute('data-testid') || el.className.split(' ').slice(0, 2).join('.');
      warnings.push(`容器水平内容溢出(${idHint}): scrollW=${el.scrollWidth} > clientW=${el.clientWidth}`);
    }
  }

  // 9. 无障碍状态校验
  const isInstaller = sc.id.includes('installer');
  if (sc.rt || isInstaller) {
    const visibleBlurEls = [];
    for (const el of document.querySelectorAll('*')) {
      if (!isVisibleEl(el)) continue;
      const st = getComputedStyle(el);
      const bf = st.backdropFilter || st.webkitBackdropFilter || 'none';
      if (bf && bf !== 'none') visibleBlurEls.push(el.className || el.tagName);
    }
    if (visibleBlurEls.length !== 0) {
      errors.push(`${isInstaller ? '安装向导' : 'reduced-transparency 模式'}不应存在 backdropFilter: ${visibleBlurEls.join(', ')}`);
    }
  }
  if (sc.rm && !window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
    errors.push('prefers-reduced-motion: reduce 媒体查询未生效');
  }

  // 10. 真实计算样式 WCAG 2.1 AA 对比度遍历（最恶劣壁纸压测）+ 极小字体检测
  function parseRgba(str) {
    if (!str || str === 'transparent') return [0, 0, 0, 0];
    const m = str.match(/rgba?\\(\\s*([0-9.]+)[,\\s]+([0-9.]+)[,\\s]+([0-9.]+)(?:[,/\\s]+([0-9.]+))?\\s*\\)/i);
    if (!m) return [0, 0, 0, 0];
    return [parseFloat(m[1]), parseFloat(m[2]), parseFloat(m[3]), m[4] !== undefined ? parseFloat(m[4]) : 1];
  }
  function blendOver(fg, bg) {
    const a = fg[3];
    return [fg[0] * a + bg[0] * (1 - a), fg[1] * a + bg[1] * (1 - a), fg[2] * a + bg[2] * (1 - a), 1];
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
      if (bg[3] > 0.001) acc = blendOver(bg, acc);
    }
    return acc;
  }

  const worstWall = sc.theme === 'light' ? [0, 0, 0, 1] : [240, 240, 245, 1];
  let checkedTexts = 0;
  let contrastErrs = 0;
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
    if (rect.width <= 0.5 || rect.height <= 0.5) continue;

    // 跳过屏幕外已滚出或折叠区内的文字节点
    if (rect.bottom < 0 || rect.top > window.innerHeight || rect.right < 0 || rect.left > window.innerWidth) continue;
    if (el.closest('[aria-hidden="true"], [inert]')) continue;

    let effOpacity = 1;
    let p = el;
    while (p && p.nodeType === 1) {
      effOpacity *= parseFloat(getComputedStyle(p).opacity || '1');
      p = p.parentElement;
    }
    if (effOpacity <= 0.01) continue;

    const fontSize = parseFloat(st.fontSize || '12');
    if (fontSize < 10.6) {
      tinyFontCount++;
      if (tinyFontSamples.length < 4) {
        tinyFontSamples.push(`${fontSize.toFixed(1)}px:"${(el.textContent || '').trim().slice(0, 14)}"`);
      }
    }

    const bg = effectiveBackground(el, worstWall);
    const fgRaw = parseRgba(st.color);
    const fg = blendOver([fgRaw[0], fgRaw[1], fgRaw[2], fgRaw[3] * effOpacity], bg);
    const c = contrast(fg, bg);
    const fontWeight = parseFloat(st.fontWeight || '400');
    const isLarge = fontSize >= 18 || (fontSize >= 14 && fontWeight >= 700);
    const need = isLarge ? 3.0 : 4.5;
    checkedTexts++;
    if (c + 0.02 < need && contrastErrs < 8) {
      contrastErrs++;
      const txt = (el.textContent || '').trim().slice(0, 24);
      errors.push(`对比度不足 (${c.toFixed(2)}:1 < ${need}:1): "${txt}" fg=rgb(${Math.round(fg[0])},${Math.round(fg[1])},${Math.round(fg[2])}) bg=rgb(${Math.round(bg[0])},${Math.round(bg[1])},${Math.round(bg[2])})`);
    }
  }
  if (tinyFontCount > 0) {
    warnings.push(`存在 ${tinyFontCount} 处偏小字号 (<10.6px): ${tinyFontSamples.join(', ')}`);
  }
  if (checkedTexts === 0) {
    errors.push('未检测到任何可校验的可见文本节点');
  }

  // 11. 场景专项关键结构断言
  if (sc.group === 'popover' && !sc.id.includes('onboarding')) {
    if (!document.querySelector('[data-testid="popover-status-bar"]')) {
      errors.push('托盘面板缺少顶部状态栏 popover-status-bar');
    }
    if (!document.querySelector('[data-testid="popover-device-group"]')) {
      errors.push('托盘面板缺少平铺设备分组卡片 popover-device-group');
    }
    if (!document.querySelector('[data-testid="popover-quick-mic-mute"]')) {
      errors.push('托盘底栏缺少一键闭麦快捷按钮 popover-quick-mic-mute');
    }
    const pf = document.querySelector('[data-testid="popover-footer"]');
    if (!pf || !(pf.innerText || '').includes('多媒体控制')) {
      errors.push('托盘底栏主按钮文案应包含「多媒体控制」');
    }
    if (sc.id.endsWith('-popover-bt-full')) {
      const bt = document.querySelector('[data-testid="popover-bluetooth-card"]');
      if (!bt || !pf || bt.getBoundingClientRect().bottom > pf.getBoundingClientRect().top) {
        errors.push('完整托盘的蓝牙卡片被固定底栏遮挡');
      }
    }
    if (sc.id.includes('-bt') && !document.querySelector('[data-testid="popover-bluetooth-card"]')) {
      errors.push('蓝牙活跃态托盘浮窗缺少 PopoverBluetoothCard');
    }
  }

  if (sc.group === 'tray-menu') {
    if (!document.querySelector('[data-testid="tray-context-menu"]')) {
      errors.push('托盘右键菜单容器缺失');
    }
  }

  const wsNav = document.querySelector('[data-testid="ws-top-nav"]');
  if (wsNav) {
    const r = wsNav.getBoundingClientRect();
    const navCx = (r.left + r.right) / 2;
    const winCx = window.innerWidth / 2;
    metrics.navOffsetPx = Number(Math.abs(navCx - winCx).toFixed(1));
    if (Math.abs(navCx - winCx) > 4.0) {
      warnings.push(`工作区顶栏主导航偏离居中: navCenterX=${navCx.toFixed(1)} vs winCenterX=${winCx.toFixed(1)}`);
    }
  }

  // 以卡片左上角为参照，列表与多列网格在不同缩放下均应使用同一组内边距。
  function checkRows(rowSelector, parts) {
    const rows = [...document.querySelectorAll(rowSelector)];
    for (const selector of parts) {
      const offsets = rows.flatMap(row => {
        const part = row.querySelector(selector);
        if (!part?.getClientRects().length) return [];
        const bounds = row.getBoundingClientRect();
        const box = part.getBoundingClientRect();
        // 主、次设备轨道分别为 6px 和 5px，比较中心线可避免半像素的厚度差。
        return [{ x: box.left - bounds.left, y: box.top + box.height / 2 - bounds.top, right: bounds.right - box.right }];
      });
      if (offsets.length < 2) continue;
      for (const key of ['x', 'y', 'right']) {
        if (key === 'right' && selector !== '.msl-bar') continue;
        const values = offsets.map(item => item[key]);
        if (Math.max(...values) - Math.min(...values) > 0.75) {
          errors.push('组件栅格不齐 ' + selector + ' ' + key + ' ' + values.join(', '));
        }
      }
    }
  }
  checkRows('.app-card-host', ['.app-avatar', '.app-name', '.output-summary', '.msl-bar', '.app-more-trigger']);
  checkRows('[data-testid="managed-device-card"]', ['.device-icon-slot', '.msl-bar', '.device-row-tail']);
  checkRows('[data-testid="bluetooth-device-card"]', ['.msl-bar']);
  for (const battery of document.querySelectorAll('.device-battery')) {
    const volume = battery.closest('article')?.querySelector('.device-inline-volume');
    if (volume && battery.getBoundingClientRect().right > volume.getBoundingClientRect().left + 0.5) {
      errors.push('电量徽章未在音量控件左侧');
    }
  }
  if (sc.actions?.includes('switch_devices_bluetooth')) {
    if (document.querySelectorAll('[data-testid="bluetooth-device-card"]').length !== 2) {
      errors.push('已连接耳机或已配对音箱缺失');
    }
  }
  if (sc.actions?.includes('switch_devices_capture')) {
    const tracks = [...document.querySelectorAll('[data-testid="managed-device-card"] .msl-vol')];
    if (!tracks.length || tracks.some(track => !track.classList.contains('msl-vol-mic'))) {
      errors.push('录音设备未使用绿色麦克风音量轨道');
    }
  }

  for (const [action, id] of Object.entries({
    onboarding_next: 'onboarding-device-list',
    open_blacklist: 'blacklist-dialog',
    open_outputs: 'grid-output-picker',
    expand_bt_output: 'bt-output-select-trigger',
  })) {
    if (!sc.actions?.includes(action)) continue;
    const el = document.querySelector('[data-testid="' + id + '"]');
    if (!el?.getClientRects().length || (el instanceof HTMLDialogElement && !el.open)) {
      errors.push('操作后未显示 ' + id);
    }
  }
  if (sc.id.endsWith('-onboarding') && !document.querySelector('[data-testid="onboarding-routing-diagram"]')) {
    errors.push('引导页未展示应用分流示意图');
  }
  if (sc.id.includes('-apps-list') && !document.querySelector('[data-testid="apps-list-view"]')) {
    errors.push('未渲染列表胶囊视图 apps-list-view');
  }
  if (sc.id.includes('-apps-grid') && !document.querySelector('[data-testid="apps-grid-view"]')) {
    errors.push('未渲染网格卡片视图 apps-grid-view');
  }
  if (sc.actions?.includes('open_profiles') && !document.querySelector('[data-testid="profile-popover-menu"]')) {
    errors.push('场景方案浮层未正常展开');
  }
  if (sc.id.includes('app-detail')) {
    if (!document.querySelector('[data-testid="app-detail-view"]')) errors.push('应用详情页缺失');
    if (sc.id.includes('ude-missing')) {
      const vb = document.querySelector('[data-testid="detail-virtual-banner"]');
      if (!vb || !document.querySelector('[data-testid="detail-repair-driver-btn"]')) {
        errors.push('UDE 节点缺失诊断页缺少精简告警条或一键修复按钮');
      } else if (/ROOT\\\\USBIP|VHCI|service_registered/i.test(vb.innerText || '')) {
        errors.push('详情页驱动告警条不应直露底层技术名词');
      }
    }
  }
  if (sc.group === 'devices' && !document.querySelector('[data-testid="audio-devices-panel"]')) {
    errors.push('设备管理面板 audio-devices-panel 未渲染');
  }
  if (sc.group === 'bluetooth' && !document.querySelector('[data-testid="bt-sink-panel"]')) {
    errors.push('蓝牙接收面板 bt-sink-panel 未渲染');
  }
  if (sc.id.endsWith('-settings-engine')) {
    if (!document.querySelector('[data-testid="settings-driver-health-card"]')) {
      errors.push('设置引擎页缺少驱动健康卡片');
    }
  }
  if (sc.id.endsWith('-settings-appearance')) {
    for (const v of ['auto', 'default', 'dark', 'light']) {
      if (!document.querySelector(`[data-testid="settings-icon-${v}"]`)) {
        errors.push(`设置外观页缺少品牌主图标选项 settings-icon-${v}`);
      }
    }
  }
  if (isInstaller) {
    const bgEl = document.querySelector('[data-testid="installer-svg-backdrop"]');
    if (!bgEl || !bgEl.querySelector('svg')) {
      errors.push('向导页缺少 SVG 动画背景 installer-svg-backdrop');
    }
    if (sc.id.endsWith('-installer-options')) {
      const riskCard = document.querySelector('[data-testid="installer-risk-card"]');
      const footerEl = document.querySelector('[data-testid="installer-footer"]');
      if (!riskCard || !footerEl) {
        errors.push('安装选项页缺少风险提示卡或底栏');
      } else {
        const r = riskCard.getBoundingClientRect();
        const fRect = footerEl.getBoundingClientRect();
        if (r.bottom > fRect.top + 1) {
          errors.push(`风险提示卡未完整呈现在底栏上方: bottom=${r.bottom.toFixed(0)} > footerTop=${fRect.top.toFixed(0)}`);
        }
      }
    }
  }

  metrics.checkedTexts = checkedTexts;
  metrics.scrollHeight = document.documentElement.scrollHeight;
  return {
    id: sc.id,
    group: sc.group,
    theme: sc.theme,
    viewport: `${sc.w}x${sc.h}`,
    ok: errors.length === 0,
    checkedTexts,
    errors,
    warnings,
    metrics,
  };
})()
"""


def write_markdown_report(out_dir: Path, results: list[dict[str, Any]], base_url: str) -> Path:
    """生成便于人工与子智能体审阅的 Markdown 审计报告。"""
    total = len(results)
    err_cases = [r for r in results if not r["ok"]]
    warn_cases = [r for r in results if r["warnings"]]

    lines: list[str] = [
        "# Submixr 前端截图与 DOM/布局审计报告",
        "",
        f"- **服务基址**：`{base_url}`",
        f"- **覆盖场景**：{total} 组",
        f"- **阻断错误（Error）用例**：{len(err_cases)} 组",
        f"- **布局/排版告警（Warn）用例**：{len(warn_cases)} 组",
        "",
        "## 汇总总表",
        "",
        "| 场景 ID | 分组 | 主题 | 视口 | 状态 | 校验文本 | Error 数 | Warn 数 | 截图文件 |",
        "| --- | --- | --- | --- | --- | ---: | ---: | ---: | --- |",
    ]
    for r in results:
        status = "PASS" if r["ok"] else "FAIL"
        if r["ok"] and r["warnings"]:
            status = "WARN"
        lines.append(
            f"| `{r['id']}` | {r['group']} | {r['theme']} | {r['viewport']} | "
            f"{status} | {r['checkedTexts']} | {len(r['errors'])} | {len(r['warnings'])} | `{r['screenshot']}` |"
        )

    if any(r.get("interaction") for r in results):
        lines.extend(["", "## 补充回归", ""])
        for r in results:
            if r.get("interaction"):
                lines.append(f"- `{r['id']}` {r['interaction']}")
    lines.extend(["", "## 详细问题清单", ""])
    any_issue = False
    for r in results:
        if not r["errors"] and not r["warnings"]:
            continue
        any_issue = True
        lines.append(f"### `{r['id']}` ({r['theme']} / {r['viewport']})")
        for e in r["errors"]:
            lines.append(f"- **[ERROR]** {e}")
        for w in r["warnings"]:
            lines.append(f"- **[WARN]** {w}")
        lines.append("")

    if not any_issue:
        lines.append("全部场景零 Error 且零 Warn。")

    md_path = out_dir / "audit-report.md"
    md_path.write_text("\n".join(lines), encoding="utf-8")
    return md_path


INTERACTIONS = {
    "dark-apps-list": "apps",
    "dark-apps-grid": "grid",
    "dark-settings-engine": "engine",
    "dark-app-detail": "detail",
    "dark-settings-general-narrow": "general",
    "dark-settings-general-blacklist": "blacklist",
    "dark-settings-appearance": "appearance",
    "light-settings-appearance": "appearance",
    "dark-popover": "popover",
    "dark-tray-menu": "tray-menu",
    "light-tray-menu": "tray-menu",
}


def regression_cases() -> list[dict[str, Any]]:
    """沿用基线数据，覆盖内容分界、设备像素比和平台能力。"""
    templates = {case["id"]: case for case in SCENARIOS}
    extra: list[dict[str, Any]] = []
    for width, scale in [(640, 1), (719, 1.25), (720, 1.5), (780, 2), (959, 1), (960, 1.25), (1280, 1.5)]:
        for view in ("list", "grid"):
            theme = "light" if view == "list" else "dark"
            extra.append({
                **templates[f"{theme}-apps-{view}"], "id": f"resize-apps-{view}-{width}",
                "w": width, "h": 460 if width < 780 else 560, "dpr": scale,
            })
    for name, template in [
        ("long-muted", "dark-apps-list"),
        ("failure", "light-apps-list"),
        ("retry", "dark-apps-list"),
        ("detail-order", "light-app-detail"),
        ("meter-recovery", "dark-settings-general"),
        ("meter-scheduling", "dark-apps-list"),
        ("bluetooth-resume", "dark-bluetooth-streaming"),
        ("bluetooth-audio-controls", "dark-devices-render"),
        ("bluetooth-audio-recovery", "light-devices-render"),
        ("bluetooth-audio-unavailable", "light-devices-render"),
        ("promoted-features", "light-settings-general"),
        ("dropdown", "dark-settings-engine"),
        ("picker", "light-apps-grid"),
        ("portable-general", "dark-settings-general"),
        ("portable-engine", "light-settings-engine"),
        ("portable-devices", "dark-devices-render"),
        ("refresh", "light-apps-list"),
        ("observers", "dark-apps-list"),
        ("scene-roundtrip", "light-apps-list"),
    ]:
        case = {**templates[template], "id": name, "w": 640, "h": 460}
        if name == "retry":
            case["q"] += "&failFirstAppRead=1"
        if name.startswith("portable"):
            case["q"] += "&platformPreview=portable"
        extra.append(case)
    return extra


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

    ap = argparse.ArgumentParser(description="Submixr 全场景双主题自动化截图与 DOM/布局/对比度审计工具")
    ap.add_argument("--cases", nargs="+", default=None, help="仅运行指定用例 ID 列表")
    ap.add_argument("--groups", nargs="+", default=None, help="仅运行指定分组（popover/tray-menu/apps/devices/bluetooth/settings/installer/a11y）")
    ap.add_argument("--scale", type=int, default=2, help="设备像素比，默认 2")
    ap.add_argument("--serve", choices=["auto", "dev", "preview", "none"], default="auto", help="前端服务模式，默认 auto")
    ap.add_argument("--url", default="http://localhost:1420/", help="外部前端服务基址（--serve auto/none 时检查）")
    ap.add_argument("--out", default="out/ui-browser", help="截图与报告输出目录（相对仓库根）")
    ap.add_argument("--strict-warnings", action="store_true", help="将布局告警（Warn）也视为失败退出")
    ap.add_argument("--regression", action="store_true", help="增加多尺寸、平台、异常与交互回归，需 --serve dev")
    args = ap.parse_args()
    if args.regression and args.serve != "dev":
        ap.error("--regression 只允许在 --serve dev 模拟环境使用")
    extra = regression_cases() if args.regression else []
    scripts = Path(__file__).resolve().parent
    if args.regression:
        prepare = (scripts / "regression.js").read_text(encoding="utf-8")
        interact = (scripts / "interaction_checks.js").read_text(encoding="utf-8")

    selected = [
        s
        for s in SCENARIOS + extra
        if (not args.cases or s["id"] in args.cases)
        and (not args.groups or s["group"] in args.groups)
    ]
    if not selected:
        logger.error("过滤条件未匹配到任何场景，请检查 --cases 或 --groups 参数")
        return 2

    repo = Path(__file__).resolve().parents[2]
    desktop_dir = repo / "apps" / "desktop"
    out_dir = Path(args.out) if Path(args.out).is_absolute() else (repo / args.out)
    out_dir.mkdir(parents=True, exist_ok=True)

    server: ManagedServer | None = None
    browser_proc: subprocess.Popen[bytes] | None = None
    cdp: CdpSession | None = None
    prof_dir = Path(tempfile.mkdtemp(prefix="submixr-shot-"))

    results: list[dict[str, Any]] = []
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
                "--window-size=780,560",
                f"--app={base_url}/",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )

        ver = wait_cdp(cdp_port)
        logger.info("CDP 就绪 (%s)", ver.get("Browser", "unknown"))
        tab = find_page_tab(cdp_port)
        cdp = CdpSession(tab["webSocketDebuggerUrl"])
        cdp.send("Page.enable")
        cdp.send("Runtime.enable")
        time.sleep(0.5)

        for idx, sc in enumerate(selected, start=1):
            logger.info("[%d/%d] 场景 %s (%s, %dx%d)", idx, len(selected), sc["id"], sc["theme"], sc["w"], sc["h"])
            extra_features: list[dict[str, str]] = []
            if sc.get("rm"):
                extra_features.append({"name": "prefers-reduced-motion", "value": "reduce"})
            if sc.get("rt"):
                extra_features.append({"name": "prefers-reduced-transparency", "value": "reduce"})
            if sc.get("hc"):
                extra_features.append({"name": "prefers-contrast", "value": "more"})

            cdp.set_viewport(int(sc["w"]), int(sc["h"]), sc.get("dpr", args.scale))
            cdp.set_media(str(sc["theme"]), extra_features)
            cdp.navigate(f"{base_url}/{sc['q']}")

            deadline = time.time() + 10.0
            while time.time() < deadline:
                if cdp.eval_js("Boolean(document.querySelector('.app-shell'))"):
                    break
                time.sleep(0.12)
            time.sleep(0.28)

            cdp.eval_js(
                f"""
                (async () => {{
                  document.documentElement.dataset.audit = 'true';
                  // 常规截图也要覆盖电平和峰值。独立调度用例自行控制可见性。
                  if ({json.dumps(sc not in extra)} && window.__visListeners && !window.__TAURI_INTERNALS__) {{
                    window.__run = window.__visible = true;
                    for (const notify of [...window.__visListeners]) notify(true);
                  }}
                  if ({json.dumps(bool(sc.get('rt')))}) {{
                    document.documentElement.dataset.reducedTransparency = 'true';
                  }} else {{
                    delete document.documentElement.dataset.reducedTransparency;
                  }}
                  if (typeof window.__setTheme === 'function') {{
                    await window.__setTheme({json.dumps(sc['theme'])});
                  }}
                  document.documentElement.style.background = {json.dumps('#F1F3F7' if sc['theme'] == 'light' else '#18181B')};
                }})()
                """
            )
            time.sleep(0.32)

            for act in sc.get("actions", []):
                run_action(cdp, act)

            # 模拟原生托盘随内容增高，同时保留固定小窗口用例检查滚动与底栏。
            if sc["id"].endswith("-popover-bt-full"):
                height = cdp.eval_js(
                    """
                    (() => {
                      const area = document.querySelector('[data-testid="main-panel"] > main > div');
                      return Math.ceil(innerHeight + area.scrollHeight - area.clientHeight);
                    })()
                    """
                )
                sc = {**sc, "h": int(height)}
                cdp.set_viewport(sc["w"], sc["h"], args.scale)
                time.sleep(0.18)

            # 对托盘右键菜单按内容高度紧凑适配视口，避免浏览器模式下底部拉出额外空白
            if sc["group"] == "tray-menu":
                menu_h = cdp.eval_js(
                    "Math.ceil((document.querySelector('[data-testid=\"tray-context-menu\"]')?.getBoundingClientRect().height || 280) + 2)"
                )
                if isinstance(menu_h, (int, float)) and 140 <= menu_h <= 460:
                    cdp.set_viewport(int(sc["w"]), int(menu_h), args.scale)
                    sc = {**sc, "h": int(menu_h)}
                    time.sleep(0.12)

            setup_error = None
            evidence = None
            if sc in extra:
                try:
                    evidence = cdp.eval_js(f"({prepare})({json.dumps(sc)})")
                except RuntimeError as exc:
                    setup_error = str(exc)
            audit_expr = JS_AUDIT_SCRIPT.replace("__SCENARIO_JSON__", json.dumps(sc, ensure_ascii=False))
            check = cdp.eval_js(audit_expr)
            if not isinstance(check, dict):
                check = {
                    "id": sc["id"],
                    "group": sc["group"],
                    "theme": sc["theme"],
                    "viewport": f"{sc['w']}x{sc['h']}",
                    "ok": False,
                    "checkedTexts": 0,
                    "errors": ["DOM 审计脚本返回空结果"],
                    "warnings": [],
                    "metrics": {},
                }

            shot_name = f"{sc['id']}.png"
            shot_path = out_dir / shot_name
            nbytes = cdp.capture_png(shot_path)
            check["screenshot"] = shot_name
            check["sizeKb"] = round(nbytes / 1024.0, 1)

            # 设置引擎页补充验证点击展开技术详情
            if sc["id"] in ("dark-settings-engine", "light-settings-engine"):
                expand = cdp.eval_js(
                    """
                    (async () => {
                      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
                      const btn = document.querySelector('[data-testid="btn-toggle-driver-details"]');
                      if (!btn) return { ok: false, reason: '缺少 btn-toggle-driver-details' };
                      btn.click();
                      await sleep(120);
                      return {
                        ok: Boolean(document.querySelector('[data-testid="driver-tech-details"]'))
                          && Boolean(document.querySelector('[data-testid="driver-health-chips"]')),
                      };
                    })()
                    """
                )
                if not expand or not expand.get("ok"):
                    check["ok"] = False
                    check["errors"].append("设置引擎页展开技术详情失败")

            check["scale"] = sc.get("dpr", args.scale)
            if setup_error:
                check["ok"] = False
                check["errors"].append(setup_error)
            if evidence:
                check["interaction"] = evidence
            if args.regression and sc["id"] in INTERACTIONS:
                try:
                    task = json.dumps(INTERACTIONS[sc["id"]])
                    check["interaction"] = cdp.eval_js(f"({interact})({task})")
                    if not check["interaction"]:
                        raise RuntimeError("交互回归缺少验证结果")
                except RuntimeError as exc:
                    check["ok"] = False
                    check["errors"].append(str(exc))
            results.append(check)

            if not check["ok"]:
                logger.error("  FAIL %s -> %s", sc["id"], check["errors"])
            elif check["warnings"]:
                logger.warning("  WARN %s -> %s", sc["id"], check["warnings"])
            else:
                logger.info("  PASS %s (%d 文本校验, %.1f KB)", sc["id"], check["checkedTexts"], check["sizeKb"])

    finally:
        if cdp is not None:
            cdp.close()
        kill_process_tree(browser_proc)
        if server is not None:
            kill_process_tree(server.proc)
        shutil.rmtree(prof_dir, ignore_errors=True)

    json_path = out_dir / "audit-report.json"
    json_path.write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    md_path = write_markdown_report(out_dir, results, server.url if server else args.url)

    err_total = sum(len(r["errors"]) for r in results)
    warn_total = sum(len(r["warnings"]) for r in results)
    failed_cases = [r["id"] for r in results if not r["ok"]]

    print("\n" + "=" * 76)
    print(f"审计完成：共 {len(results)} 场景 | Error 项: {err_total}（{len(failed_cases)} 场景） | Warn 项: {warn_total}")
    print(f"截图目录：{out_dir}")
    print(f"JSON 报告：{json_path}")
    print(f"MD   报告：{md_path}")
    print("=" * 76)

    if err_total > 0:
        return 1
    if args.strict_warnings and warn_total > 0:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
