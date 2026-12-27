//! 窗口状态机常量、浮窗可见态定义与跨线程共享状态管理。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

/// 浮窗逻辑宽度（380 px）。
pub const POPOVER_WIDTH: f64 = 380.0;
/// 抽屉展开后的总逻辑宽度（380 + 340 px）。
pub const EXPANDED_WIDTH: f64 = 720.0;
/// 抽屉展开动画时长（180 ms）。
pub const EXPAND_DURATION_MS: u64 = 180;
/// 浮窗高度下限（支持紧致收缩贴合单设备或双设备卡片，杜绝底部留白）。
pub const HEIGHT_MIN: f64 = 200.0;
/// 浮窗高度上限。
pub const HEIGHT_MAX: f64 = 560.0;

/// 托盘浮窗运行态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverState {
    /// 已隐藏 —— 前端 rAF 必须停。
    Hidden,
    /// 可见（收起态，380px）。
    VisibleCollapsed,
    /// 可见（抽屉展开，720px）。
    VisibleExpanded,
}

impl PopoverState {
    /// 该状态下是否应该允许前端运行受控动画循环。
    #[allow(dead_code)]
    pub fn wants_animation(self) -> bool {
        !matches!(self, Self::Hidden)
    }
}

/// 窗口管理器（跨线程共享）。
pub struct WindowManager {
    pub(super) state: Mutex<PopoverState>,
    pub(super) expanded: AtomicBool,
    pub(super) cold_start_first_frame_ms: AtomicU64,
    pub(super) warm_show_micros: AtomicU64,
    pub(super) anim_installed: AtomicBool,
    pub(super) workspace_visible: AtomicBool,
    pub(super) workspace_anim_installed: AtomicBool,
    pub(super) workspace_positioned: AtomicBool,
    pub(super) pending_workspace_tab: Mutex<String>,
    pub(super) last_tray_rect: Mutex<Option<(i32, i32, i32, i32)>>,
    pub(super) auto_hide_on_blur: AtomicBool,
    pub(super) last_popover_show_at: Mutex<Option<Instant>>,
    pub(super) last_blur_hide_at: Mutex<Option<Instant>>,
    pub(super) tray_menu_visible: AtomicBool,
    pub(super) last_tray_menu_show_at: Mutex<Option<Instant>>,
    pub(super) last_tray_menu_rect: Mutex<Option<(i32, i32, i32, i32)>>,
    pub(super) vis_wake: (Mutex<()>, Condvar),
}

impl WindowManager {
    /// 新建窗口管理器。
    pub fn new() -> Self {
        Self {
            state: Mutex::new(PopoverState::Hidden),
            expanded: AtomicBool::new(false),
            cold_start_first_frame_ms: AtomicU64::new(0),
            warm_show_micros: AtomicU64::new(0),
            anim_installed: AtomicBool::new(false),
            workspace_visible: AtomicBool::new(false),
            workspace_anim_installed: AtomicBool::new(false),
            workspace_positioned: AtomicBool::new(false),
            pending_workspace_tab: Mutex::new("apps".to_string()),
            last_tray_rect: Mutex::new(None),
            auto_hide_on_blur: AtomicBool::new(true),
            last_popover_show_at: Mutex::new(None),
            last_blur_hide_at: Mutex::new(None),
            tray_menu_visible: AtomicBool::new(false),
            last_tray_menu_show_at: Mutex::new(None),
            last_tray_menu_rect: Mutex::new(None),
            vis_wake: (Mutex::new(()), Condvar::new()),
        }
    }

    /// 通知可见性等待者（托盘浮窗或工作主窗口弹出时触发）。
    pub fn notify_visibility(&self) {
        // 等待者检查可见性与进入休眠之间不能丢失唯一一次显示通知。
        let _guard = lock_unpoison(&self.vis_wake.0);
        self.vis_wake.1.notify_all();
    }

    /// 若全部窗口均隐藏，则零轮询阻塞直至任意窗口变为可见。
    pub fn wait_until_visible(&self) {
        if self.any_visible() {
            return;
        }
        let guard = self.vis_wake.0.lock().unwrap_or_else(|p| p.into_inner());
        drop(
            self.vis_wake
                .1
                .wait_while(guard, |_| !self.any_visible())
                .unwrap_or_else(|p| p.into_inner()),
        );
    }

    /// 设置托盘浮窗失焦时是否自动隐藏（自动化验收与截图模式需关闭）。
    pub fn set_auto_hide_on_blur(&self, enabled: bool) {
        self.auto_hide_on_blur.store(enabled, Ordering::SeqCst);
    }

    /// 判断是否刚因失焦自动收起浮窗（260ms 防抖窗口，避免点托盘图标时刚收起又重弹）。
    pub fn should_ignore_tray_reopen(&self) -> bool {
        let mut guard = lock_unpoison(&self.last_blur_hide_at);
        if let Some(t) = *guard {
            if t.elapsed() < Duration::from_millis(260) {
                *guard = None;
                return true;
            }
        }
        *guard = None;
        false
    }

    /// 规范化工作区主页签标识（仅允许 `"apps"` | `"devices"` | `"bluetooth"` | `"settings"`）。
    pub fn normalize_workspace_tab(tab: &str) -> &'static str {
        let base = tab.split(':').next().unwrap_or(tab);
        match base {
            "settings" => "settings",
            "bluetooth" => "bluetooth",
            "devices" => "devices",
            _ => "apps",
        }
    }

    /// 规范化完整工作区路由（支持 `"settings:general|denoise|engine|appearance"` 与 `"apps:<exe>"`）。
    pub fn normalize_workspace_route(raw: &str) -> String {
        let trimmed = raw.trim();
        if let Some(section) = trimmed.strip_prefix("settings:") {
            return match section {
                "general" | "denoise" | "engine" | "appearance" => format!("settings:{section}"),
                _ => "settings".to_string(),
            };
        }
        if let Some(exe) = trimmed.strip_prefix("apps:") {
            let clean = exe.trim();
            let valid = !clean.is_empty()
                && clean.len() <= 128
                && !clean.chars().any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\' | '<' | '>'));
            if valid {
                return format!("apps:{clean}");
            }
            return "apps".to_string();
        }
        Self::normalize_workspace_tab(trimmed).to_string()
    }

    /// 记录待切换的工作区路由，供工作窗挂载后拉取兜底。
    pub fn set_workspace_tab(&self, tab: &str) {
        let safe = Self::normalize_workspace_route(tab);
        *lock_unpoison(&self.pending_workspace_tab) = safe;
    }

    /// 读取当前待展示的工作区页签（`"apps"` | `"devices"` | `"bluetooth"` | `"settings"`）。
    pub fn workspace_tab(&self) -> String {
        lock_unpoison(&self.pending_workspace_tab).clone()
    }

    /// 工作主窗口当前是否可见。
    pub fn is_workspace_visible(&self) -> bool {
        self.workspace_visible.load(Ordering::SeqCst)
    }

    /// 自定义托盘右键菜单当前是否可见。
    pub fn is_tray_menu_visible(&self) -> bool {
        self.tray_menu_visible.load(Ordering::SeqCst)
    }

    /// 任一主窗（托盘浮窗或独立工作窗）当前是否可见。
    pub fn any_visible(&self) -> bool {
        self.state() != PopoverState::Hidden || self.is_workspace_visible()
    }

    /// 当前托盘浮窗状态。
    pub fn state(&self) -> PopoverState {
        *lock_unpoison(&self.state)
    }

    /// 抽屉是否展开。
    pub fn is_expanded(&self) -> bool {
        self.expanded.load(Ordering::SeqCst)
    }

    /// 冷启动首帧耗时（ms）。
    pub fn cold_start_ms(&self) -> u64 {
        self.cold_start_first_frame_ms.load(Ordering::SeqCst)
    }

    /// 记录冷启动首帧耗时。
    pub fn set_cold_start_ms(&self, ms: u64) {
        self.cold_start_first_frame_ms.store(ms, Ordering::SeqCst);
    }

    /// 最近一次热窗 `show()` 耗时（微秒）。
    pub fn warm_show_micros(&self) -> u64 {
        self.warm_show_micros.load(Ordering::SeqCst)
    }
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}
