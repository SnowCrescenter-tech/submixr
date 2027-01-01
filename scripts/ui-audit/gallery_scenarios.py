"""
Submixr 前端页面与组件交互全量采集矩阵定义。

每个采集流（CaptureFlow）代表一次页面加载后的连续交互剧本：
- 在同一页面上下文中按顺序执行交互动作（click/hover/key/input/scroll），
  并在关键节点同时采集「整页截图（page）」与「组件局部特写（component）」。
- 产出的截图将按 `category` 自动归档至对应子目录，并生成 manifest.json 与 GALLERY_INDEX.md，
  便于打包交付多模态 AI 进行 UI/UX 视觉与交互审查。
"""

from __future__ import annotations

from typing import Any


def _shot(
    shot_id: str,
    category: str,
    title: str,
    *,
    kind: str = "page",
    selector: str | None = None,
    selectors: list[str] | None = None,
    padding: int = 12,
    note: str = "",
) -> dict[str, Any]:
    """构造单张截图指令。"""
    item: dict[str, Any] = {
        "type": "capture",
        "id": shot_id,
        "category": category,
        "title": title,
        "kind": kind,
        "padding": padding,
        "note": note,
    }
    if selector:
        item["selector"] = selector
    if selectors:
        item["selectors"] = selectors
    return item


def build_capture_flows() -> list[dict[str, Any]]:
    """构建覆盖 Submixr 全部窗口、页面、组件与交互状态的采集流列表。"""
    return [
        # =====================================================================
        # 1. 托盘左键浮窗（TrayPopover）
        # =====================================================================
        {
            "id": "popover-default",
            "group": "popover",
            "themes": ["dark", "light"],
            "w": 380,
            "h": 560,
            "q": "?view=popover",
            "steps": [
                _shot(
                    "popover-main",
                    "01-popover",
                    "托盘浮窗-默认全设备平铺混音视图",
                    note="展示顶部状态栏、所有在线输出分组卡片、应用音量条及底部快捷栏",
                ),
                _shot(
                    "comp-popover-device-group",
                    "14-components/popover",
                    "组件-托盘默认输出设备分组卡",
                    kind="component",
                    selector='[data-testid="popover-device-group"]',
                    note="包含设备名、默认标签、主音量电平条及下挂应用音量行",
                ),
                _shot(
                    "comp-popover-footer",
                    "14-components/popover",
                    "组件-托盘底部快捷操作栏",
                    kind="component",
                    selector='[data-testid="popover-footer"]',
                    note="包含一键闭麦按钮、设置按钮及多媒体控制入口角标",
                ),
                # 交互：悬停首张设备卡并点击下挂应用静音 + 一键闭麦
                {"type": "hover", "selector": '[data-testid="popover-device-group"]', "wait": 0.15},
                {"type": "click", "selector": '[data-testid="popover-app-row"] button[aria-label*="静音"]', "wait": 0.2},
                {"type": "click", "selector": '[data-testid="popover-quick-mic-mute"]', "wait": 0.2},
                _shot(
                    "popover-muted-states",
                    "01-popover",
                    "托盘浮窗-应用静音与一键闭麦激活态",
                    note="验证应用红字静音态与底栏一键闭麦红态高亮",
                ),
                # 交互：主输出静音（状态栏同步反馈）
                {"type": "click", "selector": '[data-testid="popover-device-group"] button[aria-label*="静音"]', "wait": 0.2},
                _shot(
                    "popover-master-muted",
                    "01-popover",
                    "托盘浮窗-默认输出主静音状态",
                    note="顶栏状态条同步显示默认输出已静音提示",
                ),
                # 交互：折叠首个设备卡片的应用列表
                {"type": "click", "selector": '[data-testid="popover-device-group"] button[aria-expanded]', "wait": 0.28},
                _shot(
                    "popover-group-collapsed",
                    "01-popover",
                    "托盘浮窗-设备下挂应用列表折叠态",
                    note="折叠主设备卡片下的应用列表，验证手风琴收起排版",
                ),
                # 交互：切换第二个非默认设备设为默认
                {"type": "click", "selector": '[data-testid="popover-device-group"] button', "text": "设为默认", "wait": 0.25},
                _shot(
                    "popover-switched-default",
                    "01-popover",
                    "托盘浮窗-切换系统默认播放设备后",
                    note="点击非默认设备卡片的设为默认按钮后的状态更新",
                ),
            ],
        },
        {
            "id": "popover-bt-streaming",
            "group": "popover",
            "themes": ["dark", "light"],
            "w": 380,
            "h": 620,
            "q": "?view=popover&btState=streaming",
            "steps": [
                _shot(
                    "popover-bt-streaming",
                    "01-popover",
                    "托盘浮窗-蓝牙接收播放中状态",
                    note="顶栏与内部卡片同时显示蓝牙 A2DP 播放中状态",
                ),
                _shot(
                    "comp-popover-bt-streaming",
                    "14-components/popover",
                    "组件-托盘蓝牙接收播放中卡片",
                    kind="component",
                    selector='[data-testid="popover-bluetooth-card"]',
                    note="展示已连接设备名称、状态徽章与断开/打开按钮",
                ),
            ],
        },
        {
            "id": "popover-bt-listening",
            "group": "popover",
            "themes": ["dark"],
            "w": 380,
            "h": 620,
            "q": "?view=popover&btState=listening",
            "steps": [
                _shot(
                    "popover-bt-listening",
                    "01-popover",
                    "托盘浮窗-蓝牙待命与发现倒计时态",
                    note="蓝牙开启但未连接，显示 98s 发现倒计时",
                ),
                _shot(
                    "comp-popover-bt-listening",
                    "14-components/popover",
                    "组件-托盘蓝牙待命卡片",
                    kind="component",
                    selector='[data-testid="popover-bluetooth-card"]',
                ),
            ],
        },
        {
            "id": "popover-empty",
            "group": "popover",
            "themes": ["dark", "light"],
            "w": 380,
            "h": 240,
            "q": "?view=popover&scenario=empty",
            "steps": [
                _shot(
                    "popover-empty-apps",
                    "01-popover",
                    "托盘浮窗-无活跃音频应用空态",
                    note="验证无音频会话时的设备卡片与空状态提示",
                ),
            ],
        },
        # =====================================================================
        # 2. 首次使用引导（Onboarding）
        # =====================================================================
        {
            "id": "onboarding-normal",
            "group": "onboarding",
            "themes": ["dark", "light"],
            "w": 380,
            "h": 480,
            "q": "?view=popover&onboarding=0",
            "steps": [
                _shot(
                    "onboarding-step1-default",
                    "02-onboarding",
                    "首次引导-步骤1应用分流示意图与核心价值",
                    note="展示应用分流矢量示意图与核心特性卡片",
                ),
                {"type": "click", "selector": '[data-testid="onboarding-next"]', "wait": 0.28},
                _shot(
                    "onboarding-step2-ready",
                    "02-onboarding",
                    "首次引导-步骤2硬件与驱动就绪摘要",
                    note="展示驱动状态摘要与进入托盘/多媒体控制按钮",
                ),
            ],
        },
        {
            "id": "onboarding-ude-missing",
            "group": "onboarding",
            "themes": ["dark"],
            "w": 380,
            "h": 480,
            "q": "?view=popover&onboarding=0&scenario=ude_missing",
            "steps": [
                {"type": "click", "selector": '[data-testid="onboarding-next"]', "wait": 0.28},
                _shot(
                    "onboarding-step2-ude-missing",
                    "02-onboarding",
                    "首次引导-步骤2虚拟驱动缺失降级提示",
                    note="驱动异常时的黄色降级提示卡片",
                ),
            ],
        },
        # =====================================================================
        # 3. 自定义托盘右键菜单（TrayContextMenu）
        # =====================================================================
        {
            "id": "tray-menu-full",
            "group": "tray-menu",
            "themes": ["dark", "light"],
            "w": 224,
            "h": 340,
            "fit_selector": '[data-testid="tray-context-menu"]',
            "q": "?view=tray-menu&btState=streaming",
            "steps": [
                _shot(
                    "tray-menu-bt-streaming",
                    "03-tray-menu",
                    "托盘右键菜单-全部入口与蓝牙播放中",
                    note="包含设备管理、蓝牙接收绿点播放中状态与退出危险项",
                ),
                {"type": "hover", "selector": '[data-testid="tray-item-bluetooth"]', "wait": 0.15},
                _shot(
                    "tray-menu-hover-item",
                    "03-tray-menu",
                    "托盘右键菜单-普通菜单项悬停高亮态",
                    note="真实鼠标悬停在蓝牙接收条目上的高亮反馈",
                ),
                {"type": "hover", "selector": '[data-testid="tray-item-quit"]', "wait": 0.15},
                _shot(
                    "tray-menu-hover-quit",
                    "03-tray-menu",
                    "托盘右键菜单-危险退出项悬停高亮态",
                    note="鼠标悬停在底部危险退出按钮上的红色高亮态",
                ),
            ],
        },
        {
            "id": "tray-menu-basic",
            "group": "tray-menu",
            "themes": ["dark"],
            "w": 224,
            "h": 260,
            "fit_selector": '[data-testid="tray-context-menu"]',
            "q": "?view=tray-menu",
            "steps": [
                _shot(
                    "tray-menu-standard",
                    "03-tray-menu",
                    "托盘右键菜单-默认入口与蓝牙接收未激活状态",
                ),
                {"type": "key", "key": "ArrowDown", "wait": 0.12},
                {"type": "key", "key": "ArrowDown", "wait": 0.12},
                _shot(
                    "tray-menu-keyboard-focus",
                    "03-tray-menu",
                    "托盘右键菜单-键盘方向键聚焦态",
                    note="验证 .tray-menu-item-focused 键盘导航视觉状态",
                ),
            ],
        },
        # =====================================================================
        # 4. 独立工作区：多媒体控制与场景方案（AppAudioPanel + ProfilePopoverMenu）
        # =====================================================================
        {
            "id": "workspace-apps-list-and-profiles",
            "group": "apps",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&appsView=list",
            "steps": [
                _shot(
                    "apps-list-default",
                    "04-workspace-apps",
                    "多媒体控制-列表胶囊默认视图",
                    note="包含 4 项顶栏导航、搜索框、场景方案入口、列表/网格切换与多类路由状态行",
                ),
                _shot(
                    "comp-ws-top-nav",
                    "14-components/apps-and-profiles",
                    "组件-工作区顶栏居中分段导航",
                    kind="component",
                    selector='header',
                    padding=4,
                    note="包含品牌图标、居中 4 项分段导航、主题切换与窗口控制按钮",
                ),
                _shot(
                    "comp-app-row-spotify",
                    "14-components/apps-and-profiles",
                    "组件-应用列表行（正常多设备同播）",
                    kind="component",
                    selector='[data-testid="app-row-Spotify.exe"]',
                ),
                _shot(
                    "comp-app-row-discord",
                    "14-components/apps-and-profiles",
                    "组件-应用列表行（部分设备离线降级）",
                    kind="component",
                    selector='[data-testid="app-row-Discord.exe"]',
                ),
                # 交互：悬停并静音单个应用
                {"type": "hover", "selector": '[data-testid="app-row-Spotify.exe"]', "wait": 0.12},
                {"type": "click", "selector": '[data-testid="app-row-Spotify.exe"] button[aria-label^="静音"]', "wait": 0.2},
                _shot(
                    "apps-list-item-muted",
                    "04-workspace-apps",
                    "多媒体控制-应用快捷静音红徽章状态",
                    note="Spotify 切换为静音后的行内视觉与红字徽章",
                ),
                # 交互：打开场景方案浮层
                {"type": "click", "selector": '[data-testid="profile-menu-btn"]', "wait": 0.28},
                _shot(
                    "apps-profiles-popover",
                    "04-workspace-apps",
                    "多媒体控制-场景方案浮层展开",
                    note="展示自定义方案与内置方案列表、保存/导入工具栏",
                ),
                _shot(
                    "comp-profile-popover",
                    "14-components/apps-and-profiles",
                    "组件-场景方案主浮层",
                    kind="component",
                    selector='[data-testid="profile-popover-menu"]',
                    padding=10,
                ),
                # 交互：展开首条自定义方案的更多菜单
                {"type": "click", "selector": '[data-testid="scene-more-btn"]', "index": 0, "wait": 0.22},
                _shot(
                    "apps-profiles-context-menu",
                    "04-workspace-apps",
                    "多媒体控制-场景方案更多右键操作菜单",
                    note="自定义方案展开的完整 7 项操作菜单",
                ),
                _shot(
                    "comp-scene-context-menu",
                    "14-components/apps-and-profiles",
                    "组件-场景方案条目右键操作菜单",
                    kind="component",
                    selectors=['[data-testid="profile-popover-menu"]', '[data-testid="scene-context-menu"]'],
                    padding=10,
                ),
                # 交互：点击查看方案明细
                {"type": "click", "selector": '[data-testid="scene-context-menu"] button', "text": "查看方案明细", "wait": 0.24},
                _shot(
                    "apps-profiles-detail-expanded",
                    "04-workspace-apps",
                    "多媒体控制-场景方案内联明细展开态",
                    note="展示方案包含的默认设备、多路同播明细与 DSP 参数",
                ),
                # 交互：展开保存当前方案表单
                {"type": "click", "selector": '[data-testid="scene-save-trigger"]', "wait": 0.24},
                {"type": "input", "selector": '[data-testid="scene-save-form"] input[type="text"]', "value": "夜间游戏语音混音", "wait": 0.15},
                _shot(
                    "apps-profiles-save-form",
                    "04-workspace-apps",
                    "多媒体控制-保存当前场景方案表单",
                    note="含方案名称输入与是否包含 DSP 配置复选框",
                ),
                _shot(
                    "comp-scene-save-form",
                    "14-components/apps-and-profiles",
                    "组件-保存场景方案表单",
                    kind="component",
                    selector='[data-testid="profile-popover-menu"]',
                    padding=10,
                ),
                # 交互：切换为导入 JSON 表单
                {"type": "click", "selector": '[data-testid="profile-popover-menu"] button', "text": "导入", "wait": 0.24},
                _shot(
                    "apps-profiles-import-form",
                    "04-workspace-apps",
                    "多媒体控制-导入场景 JSON 表单",
                    note="验证多行 textarea 高度与按钮排版",
                ),
                _shot(
                    "comp-scene-import-form",
                    "14-components/apps-and-profiles",
                    "组件-导入场景 JSON 表单浮层",
                    kind="component",
                    selector='[data-testid="profile-popover-menu"]',
                    padding=10,
                ),
            ],
        },
        {
            "id": "workspace-apps-profile-edit-and-search",
            "group": "apps",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&appsView=list",
            "steps": [
                # 重命名与删除二次确认态
                {"type": "click", "selector": '[data-testid="profile-menu-btn"]', "wait": 0.25},
                {"type": "click", "selector": '[data-testid="scene-more-btn"]', "index": 0, "wait": 0.2},
                {"type": "click", "selector": '[data-testid="scene-context-menu"] button', "text": "重命名方案", "wait": 0.22},
                _shot(
                    "apps-profiles-rename-inline",
                    "04-workspace-apps",
                    "多媒体控制-场景方案行内重命名态",
                    note="卡片内联编辑框与确认/取消按钮",
                ),
                # 取消重命名并触发删除确认态
                {"type": "click", "selector": '[data-testid="scene-item-row"] button', "text": "取消", "wait": 0.2},
                {"type": "click", "selector": '[data-testid="scene-more-btn"]', "index": 0, "wait": 0.2},
                {"type": "click", "selector": '[data-testid="scene-context-menu"] button', "text": "删除方案", "wait": 0.22},
                _shot(
                    "apps-profiles-delete-confirm",
                    "04-workspace-apps",
                    "多媒体控制-场景方案删除二次确认态",
                    note="行尾切换为红色确认删除与取消按钮",
                ),
                # 取消删除并点击应用某个内置方案，截应用成功横幅
                {"type": "click", "selector": '[data-testid="scene-item-row"] button', "text": "取消", "wait": 0.2},
                {"type": "click", "selector": '[data-testid="scene-item-row"] button', "text": "语音开黑", "wait": 0.3},
                _shot(
                    "apps-profile-applied-notice",
                    "04-workspace-apps",
                    "多媒体控制-应用场景方案后的悬浮 Toast 反馈",
                    note="验证底部居中悬浮 Toast 成功提示样式",
                ),
                # 搜索命中单条 & 搜索无结果空态
                {"type": "input", "selector": '[data-testid="apps-search-input"]', "value": "Spotify", "wait": 0.2},
                _shot(
                    "apps-search-filtered",
                    "04-workspace-apps",
                    "多媒体控制-搜索过滤命中单条结果",
                    note="输入关键字后展示清空图标与过滤结果",
                ),
                {"type": "input", "selector": '[data-testid="apps-search-input"]', "value": "not-exist-app", "wait": 0.2},
                _shot(
                    "apps-search-empty",
                    "04-workspace-apps",
                    "多媒体控制-搜索无匹配空状态",
                    note="展示 apps-empty-state 空状态视觉",
                ),
            ],
        },
        {
            "id": "workspace-apps-grid",
            "group": "apps",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&appsView=grid",
            "steps": [
                _shot(
                    "apps-grid-default",
                    "04-workspace-apps",
                    "多媒体控制-网格卡片视图",
                    note="按窗口宽度分列，呈现图标、音量条与设备摘要",
                ),
                _shot(
                    "comp-app-tile-chrome",
                    "14-components/apps-and-profiles",
                    "组件-应用网格卡片（3设备同播）",
                    kind="component",
                    selector='[data-testid="app-tile-chrome.exe"]',
                ),
                _shot(
                    "comp-app-tile-discord",
                    "14-components/apps-and-profiles",
                    "组件-应用网格卡片（含离线降级告警）",
                    kind="component",
                    selector='[data-testid="app-tile-Discord.exe"]',
                ),
                {"type": "click", "selector": '[data-testid="grid-output-trigger-Spotify.exe"]', "wait": 0.25},
                _shot("apps-grid-output-picker", "04-workspace-apps", "输出快选-多设备勾选窗口"),
            ],
        },
        {
            "id": "workspace-apps-fallback-and-empty",
            "group": "apps",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&scenario=fallback",
            "steps": [
                _shot(
                    "apps-list-fallback-scenario",
                    "04-workspace-apps",
                    "多媒体控制-目标设备全断回退默认场景",
                    note="cloudmusic.exe 展示全断自动回退默认的黄色状态标签",
                ),
            ],
        },
        {
            "id": "workspace-apps-zero-empty",
            "group": "apps",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&scenario=empty",
            "steps": [
                _shot(
                    "apps-zero-empty",
                    "04-workspace-apps",
                    "多媒体控制-无音频应用完全空态",
                ),
            ],
        },
        # =====================================================================
        # 5. 独立工作区：应用路由详情页（AppDetailView）
        # =====================================================================
        {
            "id": "detail-spotify-interactions",
            "group": "detail",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&detail=Spotify.exe",
            "steps": [
                _shot(
                    "detail-spotify-virtual-cable",
                    "05-workspace-app-detail",
                    "应用详情-双设备正常同播（虚拟线缆策略）",
                    note="展示应用总音量、策略分段切换与多目标物理设备行",
                ),
                # 切换拷贝镜像策略
                {"type": "click", "selector": '[data-testid="strategy-loopback-mirror"]', "wait": 0.25},
                _shot(
                    "detail-spotify-loopback-mirror",
                    "05-workspace-app-detail",
                    "应用详情-切换为拷贝镜像策略后",
                    note="展开拷贝镜像说明文案，设备行切换为原生直出/镜像输出标签",
                ),
                # 触发屏蔽此应用二次确认态
                {"type": "click", "selector": '[data-testid="detail-blacklist-btn"]', "wait": 0.22},
                _shot(
                    "detail-spotify-blacklist-confirm",
                    "05-workspace-app-detail",
                    "应用详情-屏蔽此应用二次确认态",
                    note="顶部操作区展示取消与红色确认屏蔽按钮",
                ),
            ],
        },
        {
            "id": "detail-discord-degraded",
            "group": "detail",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&detail=Discord.exe",
            "steps": [
                _shot(
                    "detail-discord-degraded",
                    "05-workspace-app-detail",
                    "应用详情-含离线设备降级告警",
                    note="展示热插拔降级横幅与已离线设备行的视觉区分",
                ),
                _shot(
                    "comp-detail-device-row",
                    "14-components/apps-and-profiles",
                    "组件-应用详情多设备行（含分路增益与延迟步进器）",
                    kind="component",
                    selector='[data-testid="detail-device-{0.0.0.00000000}.{phys-a-desk}"]',
                ),
            ],
        },
        {
            "id": "detail-chrome-three-outputs",
            "group": "detail",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&detail=chrome.exe",
            "steps": [
                _shot(
                    "detail-chrome-multi-delay",
                    "05-workspace-app-detail",
                    "应用详情-三设备同播与延迟步进微调",
                    note="展示 3 路勾选、各自独立分路滑块与毫秒延迟补偿步进器",
                ),
                {"type": "click", "selector": '[data-testid="detail-device-{0.0.0.00000000}.{phys-c-tws}"] .delay-stepper button[aria-label="增加 5 毫秒延迟"]', "wait": 0.2},
                _shot(
                    "comp-detail-device-delay",
                    "14-components/apps-and-profiles",
                    "组件-蓝牙设备延迟补偿步进器交互后",
                    kind="component",
                    selector='[data-testid="detail-device-{0.0.0.00000000}.{phys-c-tws}"]',
                ),
            ],
        },
        {
            "id": "detail-ude-missing",
            "group": "detail",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&scenario=ude_missing&detail=Spotify.exe",
            "steps": [
                _shot(
                    "detail-ude-missing",
                    "05-workspace-app-detail",
                    "应用详情-虚拟音频驱动缺失告警态",
                    note="展示精简告警横幅、一键修复与重试按钮",
                ),
                _shot(
                    "comp-driver-health-banner",
                    "14-components/apps-and-profiles",
                    "组件-虚拟驱动异常告警横幅",
                    kind="component",
                    selector='[data-testid="detail-virtual-banner"]',
                ),
            ],
        },
        {
            "id": "detail-fallback",
            "group": "detail",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=apps&scenario=fallback&detail=cloudmusic.exe",
            "steps": [
                _shot(
                    "detail-cloudmusic-fallback",
                    "05-workspace-app-detail",
                    "应用详情-目标全断自动回退默认设备态",
                ),
            ],
        },
        # =====================================================================
        # 6. 独立工作区：设备管理（AudioDevicesPanel）
        # =====================================================================
        {
            "id": "devices-render-and-interactions",
            "group": "devices",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=devices",
            "steps": [
                _shot(
                    "devices-render-grid",
                    "06-workspace-devices",
                    "设备管理-播放设备默认网格态",
                    note="包含播放/录音切换、工具栏按钮、设备卡片与蓝牙电量胶囊",
                ),
                _shot(
                    "comp-device-card-collapsed",
                    "14-components/devices-and-bt",
                    "组件-音频设备卡片（收起态含无线电量胶囊）",
                    kind="component",
                    selector='[data-testid="managed-device-card"][data-endpoint-id="{0.0.0.00000000}.{phys-c-tws}"]',
                ),
                # 展开蓝牙耳机设备卡（手风琴跨全宽）
                {"type": "click", "selector": '[data-testid="managed-device-card"][data-endpoint-id="{0.0.0.00000000}.{phys-c-tws}"]', "wait": 0.35},
                _shot(
                    "devices-render-card-expanded",
                    "06-workspace-devices",
                    "设备管理-音频设备卡片展开手风琴详情",
                    note="展示设为默认、通信默认、测试音频、禁用设备按钮与完整设备信息",
                ),
                _shot(
                    "comp-device-card-expanded",
                    "14-components/devices-and-bt",
                    "组件-音频设备卡片（全宽展开操作态）",
                    kind="component",
                    selector='[data-testid="managed-device-card"][data-endpoint-id="{0.0.0.00000000}.{phys-c-tws}"]',
                ),
                # 点击测试音频，触发顶部反馈横幅
                {"type": "click", "selector": '[data-testid="btn-test-tone"]', "wait": 0.25},
                _shot(
                    "devices-test-tone-notice",
                    "06-workspace-devices",
                    "设备管理-点击播放测试音后的提示横幅",
                ),
                # 展开其他无线外设电量区并点击其中一张外设卡
                {"type": "click", "selector": '[data-testid="other-wireless-batteries-card"] > button', "wait": 0.3},
                {"type": "scroll_main", "ratio": 1.0, "wait": 0.2},
                {"type": "click", "selector": '[data-testid="other-wireless-batteries-card"] .device-tile', "index": 0, "wait": 0.25},
                _shot(
                    "devices-other-batteries-expanded",
                    "06-workspace-devices",
                    "设备管理-其他无线外设电量区展开与单卡详情",
                    note="展示无线鼠标等非音频外设电量网格及展开信息",
                ),
                _shot(
                    "comp-other-wireless-batteries",
                    "14-components/devices-and-bt",
                    "组件-其他无线外设电量折叠卡片",
                    kind="component",
                    selector='[data-testid="other-wireless-batteries-card"]',
                ),
            ],
        },
        {
            "id": "devices-inactive-capture-search",
            "group": "devices",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=devices",
            "steps": [
                # 显示已禁用设备并展开禁用卡
                {"type": "click", "selector": '[data-testid="btn-toggle-inactive-devices"]', "wait": 0.28},
                {"type": "click", "selector": '[data-testid="managed-device-card"][data-endpoint-id="{0.0.0.00000000}.{phys-d-hdmi}"]', "wait": 0.3},
                _shot(
                    "devices-inactive-expanded",
                    "06-workspace-devices",
                    "设备管理-显示已禁用设备并展开启用操作",
                    note="包含显示器 HDMI 已禁用设备与启用设备按钮",
                ),
                # 切到录音（麦克风）页签
                {"type": "click", "selector": '[data-testid="devices-tab-capture"]', "wait": 0.28},
                _shot(
                    "devices-capture-tab",
                    "06-workspace-devices",
                    "设备管理-录音设备（麦克风）网格视图",
                ),
                # 切到蓝牙音频外设管理页签
                {"type": "click", "selector": '[data-testid="devices-tab-bluetooth"]', "wait": 0.28},
                _shot(
                    "devices-bluetooth-tab",
                    "06-workspace-devices",
                    "设备管理-蓝牙音频外设连接与状态视图",
                    note="展示已配对蓝牙耳机与音箱的连接、断开、重连与系统设置入口",
                ),
                # 切回播放页签再测试搜索无结果空态
                {"type": "click", "selector": '[data-testid="devices-tab-render"]', "wait": 0.24},
                {"type": "input", "selector": '[data-testid="devices-search-input"]', "value": "no-such-device", "wait": 0.2},
                _shot(
                    "devices-search-empty",
                    "06-workspace-devices",
                    "设备管理-搜索无匹配空态",
                ),
            ],
        },
        # =====================================================================
        # 7. 独立工作区：蓝牙接收（BluetoothSinkPanel）
        # =====================================================================
        {
            "id": "bt-streaming-full",
            "group": "bluetooth",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=bluetooth&btState=streaming",
            "steps": [
                _shot(
                    "bt-streaming-top",
                    "07-workspace-bluetooth",
                    "蓝牙接收-正在播放态（上半部）",
                    note="展示总控卡、蓝牙设备连接列表与刷新音频通路按钮",
                ),
                _shot(
                    "comp-bt-controller-card",
                    "14-components/devices-and-bt",
                    "组件-蓝牙接收总控状态卡片",
                    kind="component",
                    selector='[data-testid="bt-controller-card"]',
                ),
                _shot(
                    "comp-bt-devices-card",
                    "14-components/devices-and-bt",
                    "组件-蓝牙已配对设备与自动策略卡片",
                    kind="component",
                    selector='[data-testid="bt-devices-card"]',
                ),
                # 滚到目标输出卡并展开输出下拉菜单
                {"type": "click", "selector": '[data-testid="bt-output-toggle"]', "wait": 0.25},
                {"type": "scroll_to", "selector": '[data-testid="bt-output-card"]', "wait": 0.2},
                {"type": "click", "selector": '[data-testid="bt-output-select-trigger"]', "wait": 0.25},
                _shot(
                    "bt-output-select-open",
                    "07-workspace-bluetooth",
                    "蓝牙接收-目标播放输出自定义下拉菜单展开",
                    note="验证 SelectMenu 浮层在蓝牙面板中的定位与层级",
                ),
                _shot(
                    "comp-bt-output-select",
                    "14-components/devices-and-bt",
                    "组件-蓝牙目标输出卡与下拉选单",
                    kind="component",
                    selectors=['[data-testid="bt-output-card"]', '[data-testid="bt-output-select-menu"]'],
                    padding=10,
                ),
                # 关闭下拉并点击静音触发黄色静音告警条
                {"type": "click", "selector": '[data-testid="bt-output-select-trigger"]', "wait": 0.18},
                {"type": "click", "selector": '[data-testid="bt-output-card"] button[aria-label*="静音"]', "wait": 0.22},
                _shot(
                    "bt-output-muted-alert",
                    "07-workspace-bluetooth",
                    "蓝牙接收-目标输出已静音黄色告警条",
                    note="验证 bt-output-muted-alert 警告框及一键取消静音按钮",
                ),
                # 展开高级 CoD 伪装设置并滚动到底部
                {"type": "click", "selector": '[data-testid="bt-cod-toggle"]', "wait": 0.3},
                {"type": "scroll_main", "ratio": 1.0, "wait": 0.22},
                _shot(
                    "bt-cod-expanded",
                    "07-workspace-bluetooth",
                    "蓝牙接收-高级 CoD 蓝牙伪装预设展开态",
                    note="展示 4 种设备类别伪装选项卡与生效按钮",
                ),
                _shot(
                    "comp-bt-cod-card",
                    "14-components/devices-and-bt",
                    "组件-蓝牙 CoD 伪装高级设置卡",
                    kind="component",
                    selector='[data-testid="bt-cod-card"]',
                ),
            ],
        },
        {
            "id": "bt-listening-and-inactive",
            "group": "bluetooth",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=bluetooth&btState=listening",
            "steps": [
                _shot(
                    "bt-listening-countdown",
                    "07-workspace-bluetooth",
                    "蓝牙接收-监听待命与 98s 发现倒计时态",
                ),
            ],
        },
        {
            "id": "bt-inactive-empty",
            "group": "bluetooth",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=bluetooth",
            "steps": [
                _shot(
                    "bt-inactive-onboarding",
                    "07-workspace-bluetooth",
                    "蓝牙接收-未启用与无配对设备引导态",
                ),
            ],
        },
        # =====================================================================
        # 8. 独立工作区：设置 - 常规（SettingsGeneralTab）
        # =====================================================================
        {
            "id": "settings-general-main",
            "group": "settings-general",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=settings&section=general&blacklist=1",
            "steps": [
                _shot(
                    "settings-general-top",
                    "08-workspace-settings-general",
                    "设置常规-顶部（启动与权限、全局快捷键）",
                    note="普通用户权限徽章、开机自启开关与快捷键配置区",
                ),
                # 开启开机自启 -> 展开启动延迟分段
                {"type": "click", "selector": '[data-testid="switch-autostart"]', "wait": 0.25},
                _shot(
                    "settings-general-autostart-on",
                    "08-workspace-settings-general",
                    "设置常规-开启开机自启并展开启动延迟选项",
                    note="展示立即/15秒/30秒启动延迟分段控件",
                ),
                # 进入麦克风静音快捷键行内录制态
                {"type": "click", "selector": '[data-testid="hotkey-mic-recorder-trigger"]', "wait": 0.25},
                _shot(
                    "settings-general-hotkey-dropdown",
                    "08-workspace-settings-general",
                    "设置常规-全局快捷键行内录制展开态",
                ),
                _shot(
                    "comp-settings-hotkeys-dropdown",
                    "14-components/settings-and-dsp",
                    "组件-全局快捷键卡片与行内录制态",
                    kind="component",
                    selectors=['[data-testid="settings-hotkeys-card"]', '[data-testid="hotkey-mic-recorder"]'],
                    padding=10,
                ),
                # 退出录制态，滚动到软件黑名单与可视化进程列表
                {"type": "click", "selector": '[data-testid="hotkey-mic-recorder-cancel"]', "wait": 0.18},
                {"type": "scroll_to", "selector": '[data-testid="settings-blacklist-card"]', "wait": 0.22},
                {"type": "click", "selector": '[data-testid="btn-manage-blacklist"]', "wait": 0.25},
                _shot(
                    "settings-general-blacklist-picker",
                    "08-workspace-settings-general",
                    "设置常规-软件黑名单与可视化运行中进程列表",
                    note="展示独立管理窗口、搜索与手动添加、运行中进程和仅看已选筛选",
                ),
                _shot(
                    "comp-settings-blacklist-card",
                    "14-components/settings-and-dsp",
                    "组件-软件黑名单卡片（含进程选择器展开）",
                    kind="component",
                    selector='[data-testid="blacklist-dialog"]',
                ),
                {"type": "click", "selector": '[data-testid="btn-cancel-blacklist"]', "wait": 0.25},
                # 触发清空黑名单二次确认
                {"type": "click", "selector": '[data-testid="btn-clear-blacklist"]', "wait": 0.2},
                _shot(
                    "settings-general-blacklist-clear-confirm",
                    "08-workspace-settings-general",
                    "设置常规-清空黑名单二次确认态",
                ),
                # 滚到底部展示实验性功能空状态、调试日志与重置清理区
                {"type": "scroll_main", "ratio": 1.0, "wait": 0.25},
                {"type": "click", "selector": '[data-testid="switch-debug-logging"]', "wait": 0.22},
                _shot(
                    "settings-general-bottom",
                    "08-workspace-settings-general",
                    "设置常规-底部（实验性功能空状态、调试日志开启、重置区与版本）",
                    note="展示实验功能卡片、调试日志级别选择器与底部重置操作",
                ),
                # 点击清空全部路由记忆二次确认
                {"type": "click", "selector": '[data-testid="settings-general-view"] button', "text": "清空全部", "wait": 0.22},
                _shot(
                    "settings-general-reset-confirm",
                    "08-workspace-settings-general",
                    "设置常规-清空路由记忆二次确认态",
                ),
            ],
        },
        {
            "id": "settings-general-elevated",
            "group": "settings-general",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=settings&section=general&elevated=1",
            "steps": [
                _shot(
                    "settings-general-admin-badge",
                    "08-workspace-settings-general",
                    "设置常规-管理员权限运行状态徽章",
                    note="elevated=1 展示管理员运行徽章并隐藏提权重启按钮",
                ),
                _shot(
                    "comp-settings-startup-admin",
                    "14-components/settings-and-dsp",
                    "组件-启动与权限卡（管理员态）",
                    kind="component",
                    selector='[data-testid="settings-startup-card"]',
                ),
            ],
        },
        # =====================================================================
        # 9. 独立工作区：设置 - 降噪与均衡器（DspPanel）
        # =====================================================================
        {
            "id": "settings-dsp-full",
            "group": "settings-dsp",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=settings&section=denoise",
            "steps": [
                _shot(
                    "settings-dsp-active",
                    "09-workspace-settings-dsp",
                    "设置降噪与EQ-AI 降噪与 10 段均衡器开启态",
                    note="顶部 AI 降噪参数、实时 VAD 指示条及 10 段推子预览",
                ),
                _shot(
                    "comp-dsp-denoise-card",
                    "14-components/settings-and-dsp",
                    "组件-AI 降噪与 VAD 门控卡片（开启态）",
                    kind="component",
                    selector='[data-testid="dsp-panel"] > section:nth-of-type(1)',
                ),
                # 滚到均衡器区域，截取完整 EQ 卡片
                {"type": "scroll_to", "selector": '[data-testid="dsp-panel"] > section:nth-of-type(2)', "wait": 0.22},
                _shot(
                    "settings-dsp-eq-view",
                    "09-workspace-settings-dsp",
                    "设置降噪与EQ-10 段均衡器纵向推子全貌",
                ),
                _shot(
                    "comp-dsp-eq-card",
                    "14-components/settings-and-dsp",
                    "组件-10 段纵向推子均衡器卡片",
                    kind="component",
                    selector='[data-testid="dsp-panel"] > section:nth-of-type(2)',
                ),
                # 切换 EQ 预设（如人声）并展开 EqualizerAPO 导入框
                {"type": "click", "selector": '.preset-chip', "text": "人声", "wait": 0.2},
                {"type": "click", "selector": '[data-testid="eqapo-trigger"]', "wait": 0.28},
                {"type": "scroll_main", "ratio": 1.0, "wait": 0.22},
                _shot(
                    "settings-dsp-eqapo-expanded",
                    "09-workspace-settings-dsp",
                    "设置降噪与EQ-切换人声预设并展开 EqualizerAPO 导入面板",
                    note="验证多行配置导入 textarea 与按钮对齐",
                ),
                # 关闭降噪与 EQ 开关，展示关闭禁用态
                {"type": "scroll_main", "ratio": 0.0, "wait": 0.2},
                {"type": "click", "selector": '[data-testid="settings-denoise-switch"]', "wait": 0.2},
                {"type": "click", "selector": 'button[aria-label="均衡器开关"]', "wait": 0.2},
                _shot(
                    "settings-dsp-disabled",
                    "09-workspace-settings-dsp",
                    "设置降噪与EQ-降噪与均衡器关闭直通禁用态",
                    note="验证关闭开关后滑块禁用视觉与零延迟直通提示",
                ),
            ],
        },
        # =====================================================================
        # 10. 独立工作区：设置 - 引擎与驱动（SettingsEngineTab）
        # =====================================================================
        {
            "id": "settings-engine-healthy",
            "group": "settings-engine",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=settings&section=engine",
            "steps": [
                _shot(
                    "settings-engine-default",
                    "10-workspace-settings-engine",
                    "设置引擎-默认健康态（缓冲延迟、通道上限与驱动卡）",
                ),
                # 展开通道上限下拉菜单
                {"type": "click", "selector": '[data-testid="settings-cable-count-select-trigger"]', "wait": 0.24},
                _shot(
                    "settings-engine-cable-dropdown",
                    "10-workspace-settings-engine",
                    "设置引擎-多设备虚拟通道上限下拉菜单展开",
                ),
                {"type": "click", "selector": '[data-testid="settings-cable-count-select-trigger"]', "wait": 0.16},
                # 展开驱动技术详情
                {"type": "click", "selector": '[data-testid="btn-toggle-driver-details"]', "wait": 0.26},
                {"type": "scroll_main", "ratio": 1.0, "wait": 0.2},
                _shot(
                    "settings-engine-driver-details",
                    "10-workspace-settings-engine",
                    "设置引擎-展开驱动技术详情与各路延迟水位",
                ),
                _shot(
                    "comp-driver-health-healthy",
                    "14-components/settings-and-dsp",
                    "组件-多设备驱动健康卡（健康态含技术详情）",
                    kind="component",
                    selector='[data-testid="settings-driver-health-card"]',
                ),
            ],
        },
        {
            "id": "settings-engine-ude-missing",
            "group": "settings-engine",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=settings&section=engine&scenario=ude_missing",
            "steps": [
                {"type": "click", "selector": '[data-testid="btn-toggle-driver-details"]', "wait": 0.26},
                {"type": "scroll_main", "ratio": 1.0, "wait": 0.2},
                _shot(
                    "settings-engine-ude-missing",
                    "10-workspace-settings-engine",
                    "设置引擎-虚拟驱动缺失异常诊断与修复按钮态",
                    note="展示异常徽章、一键修复/重试连接按钮及详细诊断信息",
                ),
                _shot(
                    "comp-driver-health-error",
                    "14-components/settings-and-dsp",
                    "组件-多设备驱动健康卡（异常诊断态）",
                    kind="component",
                    selector='[data-testid="settings-driver-health-card"]',
                ),
            ],
        },
        # =====================================================================
        # 11. 独立工作区：设置 - 外观（SettingsAppearanceTab）
        # =====================================================================
        {
            "id": "settings-appearance",
            "group": "settings-appearance",
            "themes": ["dark", "light"],
            "w": 780,
            "h": 560,
            "q": "?view=workspace&tab=settings&section=appearance",
            "steps": [
                _shot(
                    "settings-appearance-default",
                    "11-workspace-settings-appearance",
                    "设置外观-主题配色与品牌图标矩阵",
                ),
                _shot(
                    "comp-settings-brand-icons",
                    "14-components/settings-and-dsp",
                    "组件-品牌图标自动跟随与三种固定样式",
                    kind="component",
                    selector='[data-testid="settings-brand-icons"]',
                ),
                {"type": "click", "selector": '[data-testid="settings-icon-default"]', "wait": 0.22},
                _shot(
                    "settings-appearance-icon-ocean",
                    "11-workspace-settings-appearance",
                    "设置外观-切换海洋蓝品牌图标选中态",
                ),
            ],
        },
        # =====================================================================
        # 12. 安装 / 卸载向导（InstallerWizard）
        # =====================================================================
        {
            "id": "installer-step1-ok",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=1",
            "steps": [
                _shot(
                    "installer-step1-welcome",
                    "12-installer",
                    "安装向导-步骤1欢迎页与系统盘检测通过",
                ),
                {"type": "click", "selector": '[data-testid="installer-usb-guard-card"] button', "text": "许可与明细", "wait": 0.25},
                _shot(
                    "installer-step1-details-open",
                    "12-installer",
                    "安装向导-步骤1展开许可与磁盘检测明细",
                ),
                _shot(
                    "comp-installer-usb-ok",
                    "14-components/installer",
                    "组件-安装安全检测卡（通过+明细展开）",
                    kind="component",
                    selector='[data-testid="installer-usb-guard-card"]',
                ),
            ],
        },
        {
            "id": "installer-step1-usb-blocked",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=1&usbBoot=usb_boot",
            "steps": [
                _shot(
                    "installer-step1-usb-blocked",
                    "12-installer",
                    "安装向导-步骤1 USB 启动盘红警拦截态",
                    note="底栏继续按钮禁用并给出红色阻断说明",
                ),
                _shot(
                    "comp-installer-usb-blocked",
                    "14-components/installer",
                    "组件-安装安全检测卡（USB启动阻止红警）",
                    kind="component",
                    selector='[data-testid="installer-usb-guard-card"]',
                ),
            ],
        },
        {
            "id": "installer-step1-usb-unknown",
            "group": "installer",
            "themes": ["dark"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=1&usbBoot=unknown",
            "steps": [
                _shot(
                    "installer-step1-usb-unknown",
                    "12-installer",
                    "安装向导-步骤1磁盘状态未知阻断态",
                ),
            ],
        },
        {
            "id": "installer-step2-options",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=2",
            "steps": [
                _shot(
                    "installer-step2-options-locked",
                    "12-installer",
                    "安装向导-步骤2安装选项（未勾选风险确认锁定态）",
                    note="展示安装路径、虚拟驱动开关、USB断连风险卡与禁用态开始按钮",
                ),
                # 点击创建系统还原点并勾选风险确认框
                {"type": "click", "selector": '[data-testid="installer-restore-point-btn"]', "wait": 0.35},
                {"type": "click", "selector": '[data-testid="installer-risk-checkbox"]', "wait": 0.2},
                _shot(
                    "installer-step2-options-ready",
                    "12-installer",
                    "安装向导-步骤2已创建还原点且勾选确认解锁态",
                    note="还原点绿色成功提示 + 底栏开始安装按钮解锁高亮",
                ),
                _shot(
                    "comp-installer-risk-card",
                    "14-components/installer",
                    "组件-安装驱动风险提示与还原点反馈卡",
                    kind="component",
                    selector='[data-testid="installer-risk-card"]',
                ),
                # 关闭虚拟驱动开关（不装驱动，风险卡隐藏）
                {"type": "click", "selector": '[data-testid="installer-driver-switch"]', "wait": 0.25},
                _shot(
                    "installer-step2-no-driver",
                    "12-installer",
                    "安装向导-步骤2关闭虚拟驱动开关态",
                    note="隐藏风险提示卡，允许仅装主程序直接安装",
                ),
            ],
        },
        {
            "id": "installer-step3-progress",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=3",
            "steps": [
                _shot(
                    "installer-step3-progress",
                    "12-installer",
                    "安装向导-步骤3正在部署进度条与实时日志",
                ),
            ],
        },
        {
            "id": "installer-step4-done-ok",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=4",
            "steps": [
                _shot(
                    "installer-step4-done-success",
                    "12-installer",
                    "安装向导-步骤4安装全部成功完成页",
                ),
            ],
        },
        {
            "id": "installer-step4-done-warn",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=install&step=4&mockWarn=1",
            "steps": [
                _shot(
                    "installer-step4-done-warn-collapsed",
                    "12-installer",
                    "安装向导-步骤4驱动安装告警页（日志收起）",
                ),
                {"type": "click", "selector": '[data-testid="installer-done-toggle-logs"]', "wait": 0.25},
                _shot(
                    "installer-step4-done-warn-logs",
                    "12-installer",
                    "安装向导-步骤4驱动安装告警页（展开详细日志）",
                ),
                _shot(
                    "comp-installer-done-logs",
                    "14-components/installer",
                    "组件-安装告警详细日志面板",
                    kind="component",
                    selector='[data-testid="installer-done-logs"]',
                ),
            ],
        },
        {
            "id": "installer-uninstall-flow",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=uninstall&step=1",
            "steps": [
                _shot(
                    "uninstall-step1-default",
                    "12-installer",
                    "卸载向导-步骤1默认卸载选项（保留驱动）",
                ),
                {"type": "click", "selector": '[data-testid="uninstall-driver-switch"]', "wait": 0.25},
                {"type": "click", "selector": 'button[aria-label="清除个人配置"]', "wait": 0.2},
                _shot(
                    "uninstall-step1-with-driver-risk",
                    "12-installer",
                    "卸载向导-步骤1勾选卸载驱动展开风险警告卡",
                ),
                _shot(
                    "comp-uninstall-risk-card",
                    "14-components/installer",
                    "组件-卸载驱动风险确认卡片",
                    kind="component",
                    selector='[data-testid="uninstall-risk-card"]',
                ),
                # 勾选风险确认框解锁红色开始卸载按钮
                {"type": "click", "selector": '[data-testid="uninstall-risk-card"] input[type="checkbox"]', "wait": 0.2},
                _shot(
                    "uninstall-step1-ready",
                    "12-installer",
                    "卸载向导-步骤1确认风险后解锁危险卸载按钮",
                ),
            ],
        },
        {
            "id": "installer-uninstall-progress",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=uninstall&step=2",
            "steps": [
                _shot("uninstall-step2-progress", "12-installer", "卸载向导-步骤2卸载进度"),
            ],
        },
        {
            "id": "installer-uninstall-done",
            "group": "installer",
            "themes": ["dark", "light"],
            "w": 720,
            "h": 540,
            "q": "?view=installer&mode=uninstall&step=3",
            "steps": [
                _shot(
                    "uninstall-step3-done",
                    "12-installer",
                    "卸载向导-步骤3卸载完成页",
                ),
            ],
        },
        # =====================================================================
        # 13. 响应式（窄窗 640x460 / 宽屏 1100x680）与无障碍模式
        # =====================================================================
        {
            "id": "responsive-narrow-apps",
            "group": "a11y",
            "themes": ["dark"],
            "w": 640,
            "h": 460,
            "q": "?view=workspace&tab=apps&appsView=list",
            "steps": [
                _shot(
                    "narrow-640x460-apps-list",
                    "13-responsive-and-a11y",
                    "响应式最小窗 640x460-多媒体控制列表",
                    note="验证顶栏 4 项导航与窄窗工具栏不溢出不挤压",
                ),
            ],
        },
        {
            "id": "responsive-narrow-detail",
            "group": "a11y",
            "themes": ["dark"],
            "w": 640,
            "h": 460,
            "q": "?view=workspace&tab=apps&detail=Discord.exe",
            "steps": [
                _shot(
                    "narrow-640x460-app-detail",
                    "13-responsive-and-a11y",
                    "响应式最小窗 640x460-应用路由详情",
                ),
            ],
        },
        {
            "id": "responsive-narrow-devices",
            "group": "a11y",
            "themes": ["dark"],
            "w": 640,
            "h": 460,
            "q": "?view=workspace&tab=devices",
            "steps": [
                _shot(
                    "narrow-640x460-devices",
                    "13-responsive-and-a11y",
                    "响应式最小窗 640x460-设备管理",
                ),
            ],
        },
        {
            "id": "responsive-wide-workspace",
            "group": "a11y",
            "themes": ["dark"],
            "w": 1100,
            "h": 680,
            "q": "?view=workspace&tab=apps&appsView=grid",
            "steps": [
                _shot(
                    "wide-1100x680-apps-grid",
                    "13-responsive-and-a11y",
                    "响应式宽屏 1100x680-多媒体控制网格视图",
                    note="验证大尺寸窗口下的网格列数分布与留白比例",
                ),
            ],
        },
        {
            "id": "a11y-high-contrast",
            "group": "a11y",
            "themes": ["dark"],
            "w": 780,
            "h": 560,
            "hc": True,
            "q": "?view=workspace&tab=apps&appsView=list",
            "steps": [
                _shot(
                    "a11y-high-contrast-apps",
                    "13-responsive-and-a11y",
                    "无障碍-高对比度模式（多媒体控制）",
                ),
            ],
        },
        {
            "id": "a11y-reduced-transparency",
            "group": "a11y",
            "themes": ["light"],
            "w": 380,
            "h": 540,
            "rt": True,
            "q": "?view=popover",
            "steps": [
                _shot(
                    "a11y-reduced-transparency-popover",
                    "13-responsive-and-a11y",
                    "无障碍-浅色减少透明模式（托盘浮窗）",
                ),
            ],
        },
        {
            "id": "a11y-reduced-motion",
            "group": "a11y",
            "themes": ["dark"],
            "w": 720,
            "h": 540,
            "rm": True,
            "q": "?view=installer&mode=install&step=3",
            "steps": [
                _shot(
                    "a11y-reduced-motion-installer",
                    "13-responsive-and-a11y",
                    "无障碍-减少动态效果模式（安装向导进度页）",
                ),
            ],
        },
    ]
