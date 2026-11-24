//! 窗口管理：浮窗 / 路由抽屉 / rAF 控制
//!
//! # 本模块是整个 UI 的性能命门
//!
//! ## 铁律 1：隐藏窗口必须由 host 显式停前端 rAF
//!
//! 实测（内部文档，2×2 对照，各 60s）：
//!
//! | 状态 | 私有工作集 | CPU（单核） |
//! |---|---|---|
//! | 隐藏 + 动画停 | 86 MB | **0.078%** |
//! | 隐藏 + 动画跑 | 138 MB | **15.13%** |
//! | 可见 + 动画停 | 88 MB | 0.234% |
//! | 可见 + 动画跑 | 125 MB | 14.74% |
//!
//! 结论：**"窗口是否隐藏"几乎不影响开销**（0.078% vs 0.234%），
//! 唯一开关是**动画循环是否在跑**（差 194 倍）。而且 `window.hide()`
//! **不会**触发前端 `visibilitychange`（实测 show→hide 全流程后
//! `visibilitychange/blur 触发=false`），所以不能依赖浏览器默认节流。
//!
//! → 必须 host 侧 `eval("window.__run = false")`，前端写成单一受控循环。
//!
//! ## 铁律 2：禁止用户自由拖拽缩放
//!
//! DWM 透明窗口在自由缩放时会闪烁。因此 `resizable: false` + 代码控制两档定宽。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_core::Interface;

use tauri::{Emitter, Manager, WebviewWindow};

/// 浮窗逻辑宽度（PRD §5.3）
pub const POPOVER_WIDTH: f64 = 380.0;
/// 抽屉展开后的总宽度 = 380 + 340（PRD §5.5）
pub const EXPANDED_WIDTH: f64 = 720.0;
/// 抽屉动画时长（PRD §5.5：180ms）
pub const EXPAND_DURATION_MS: u64 = 180;
/// 浮窗高度下限（支持紧致收缩贴合双设备卡片，杜绝底部多余空白）
pub const HEIGHT_MIN: f64 = 240.0;
/// 浮窗高度上限
pub const HEIGHT_MAX: f64 = 560.0;

/// 窗口运行态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverState {
    /// 已隐藏 —— 前端 rAF 必须停
    Hidden,
    /// 可见（浮窗模式，380px）
    VisibleCollapsed,
    /// 可见（抽屉展开，720px）
    VisibleExpanded,
}

impl PopoverState {
    /// 该状态下是否应该让前端跑动画循环。
    pub fn wants_animation(self) -> bool {
        !matches!(self, Self::Hidden)
    }
}

/// 窗口管理器（跨线程共享）。
pub struct WindowManager {
    state: Mutex<PopoverState>,
    expanded: AtomicBool,
    cold_start_first_frame_ms: AtomicU64,
    warm_show_micros: AtomicU64,
    anim_installed: AtomicBool,
    workspace_visible: AtomicBool,
    workspace_anim_installed: AtomicBool,
    workspace_positioned: AtomicBool,
    pending_workspace_tab: Mutex<String>,
    last_tray_rect: Mutex<Option<(i32, i32, i32, i32)>>,
    auto_hide_on_blur: AtomicBool,
    last_popover_show_at: Mutex<Option<Instant>>,
    last_blur_hide_at: Mutex<Option<Instant>>,
}

impl WindowManager {
    /// 新建。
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
        }
    }

    /// 设置托盘浮窗失去焦点时是否自动隐藏（自动化验收/截图模式需关闭）。
    pub fn set_auto_hide_on_blur(&self, enabled: bool) {
        self.auto_hide_on_blur.store(enabled, Ordering::SeqCst);
    }

    /// 判断是否刚因失焦而自动收起托盘（260ms 内避免点击托盘图标时重复弹出）。
    pub fn should_ignore_tray_reopen(&self) -> bool {
        if let Ok(mut guard) = self.last_blur_hide_at.lock() {
            if let Some(t) = *guard {
                if t.elapsed() < Duration::from_millis(260) {
                    *guard = None;
                    return true;
                }
            }
            *guard = None;
        }
        false
    }

    /// 记录最近请求打开的工作区页签（供工作窗冷启动挂载后主动拉取，避免 eval 丢事件）。
    pub fn set_workspace_tab(&self, tab: &str) {
        let safe = if tab == "settings" { "settings" } else { "apps" };
        if let Ok(mut g) = self.pending_workspace_tab.lock() {
            *g = safe.to_string();
        }
    }

    /// 读取当前待展示的工作区页签（`"apps"` | `"settings"`）。
    pub fn workspace_tab(&self) -> String {
        self.pending_workspace_tab
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "apps".to_string())
    }

    /// 工作主窗口当前是否可见。
    pub fn is_workspace_visible(&self) -> bool {
        self.workspace_visible.load(Ordering::SeqCst)
    }

    /// 任一窗口（托盘面板或独立工作窗）当前是否可见。
    pub fn any_visible(&self) -> bool {
        self.state() != PopoverState::Hidden || self.is_workspace_visible()
    }

    /// 当前状态。
    pub fn state(&self) -> PopoverState {
        *self.state.lock().unwrap()
    }

    /// 抽屉是否展开。
    pub fn is_expanded(&self) -> bool {
        self.expanded.load(Ordering::SeqCst)
    }

    /// 冷启动首帧（ms）。
    pub fn cold_start_ms(&self) -> u64 {
        self.cold_start_first_frame_ms.load(Ordering::SeqCst)
    }

    /// 记录冷启动首帧。
    pub fn set_cold_start_ms(&self, ms: u64) {
        self.cold_start_first_frame_ms.store(ms, Ordering::SeqCst);
    }

    /// 最近一次热窗 show() 耗时（微秒）。
    pub fn warm_show_micros(&self) -> u64 {
        self.warm_show_micros.load(Ordering::SeqCst)
    }

    /// 动画循环是否已安装。
    pub fn anim_installed(&self) -> bool {
        self.anim_installed.load(Ordering::SeqCst)
    }
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// rAF 控制（唯一允许跑 rAF 的地方）
// ---------------------------------------------------------------------------

/// 幂等安装受控动画循环。
///
/// 设计要点：把 `tick` 挂到 `window.__tickRef`，这样 host 停掉后
/// 可以用 `requestAnimationFrame(window.__tickRef)` **重启同一条链**，
/// 不需要重新安装（也不会叠加多个循环）。
///
/// 前端所有动画（电平条、抽屉过渡）都 push 进 `window.__tickHandlers`，
/// 统一由这一个循环驱动 —— 这样 host 一关就全停。
const ANIM_JS: &str = r#"
function () {
  if (window.__submixr_anim) return "already";
  window.__submixr_anim = true;
  window.__run = false;            // host 唯一控制位（rAF 闸门）
  window.__visible = false;        // host 可见性标志（定时器 / IPC 轮询闸门）
  window.__visListeners = [];
  window.__frames = 0;             // 累计帧数（验收用）
  window.__fps = 0;
  window.__tickHandlers = [];
  window.__lastFpsAt = performance.now();
  window.__fpsAcc = 0;

  window.__tickRef = function tick(now) {
    window.__frames++;
    if (!window.__run) { return; }   // ← 断链：这一行是 0.078% vs 15.13% 的分界

    var hs = window.__tickHandlers;
    for (var i = 0; i < hs.length; i++) {
      try { hs[i](now); } catch (e) { }
    }

    window.__fpsAcc++;
    if (now - window.__lastFpsAt >= 1000) {
      window.__fps = Math.round(window.__fpsAcc * 1000 / (now - window.__lastFpsAt));
      window.__fpsAcc = 0;
      window.__lastFpsAt = now;
    }
    requestAnimationFrame(window.__tickRef);
  };
  requestAnimationFrame(window.__tickRef);
  return "installed";
}
"#;

/// 安装动画循环（幂等，直接在 JS 侧按 `__submixr_anim` 去重）。
pub fn install_animation(w: &WebviewWindow, wm: &Arc<WindowManager>) {
    wm.anim_installed.store(true, Ordering::SeqCst);
    let _ = w.eval(format!("(function(){{ {} }})();", ANIM_JS));
}

/// 为独立工作窗口安装受控动画循环（幂等，直接在 JS 侧按 `__submixr_anim` 去重）。
pub fn install_workspace_animation(w: &WebviewWindow, wm: &Arc<WindowManager>) {
    wm.workspace_anim_installed.store(true, Ordering::SeqCst);
    let _ = w.eval(format!("(function(){{ {} }})();", ANIM_JS));
}

/// 广播可见性给前端所有监听器。
///
/// ⚠️ 只停 rAF **不够**：`setInterval` 不受 rAF 控制，隐藏窗口里照样每 400ms
/// 发一次 IPC。实测仅停 rAF 时常驻 CPU 仍 10.3%（本里程碑踩到的真坑）；
/// 必须同时让前端把所有定时器停掉。
const SET_VISIBLE_JS: &str = "\
(function(v){\
  window.__visible = v;\
  var ls = window.__visListeners;\
  if(ls){ for(var i=0;i<ls.length;i++){ try{ls[i](v);}catch(e){} } }\
})";

/// 恢复动画 + 标记可见：置 `__run`/`__visible` 并重启 tick 链。
pub fn resume_animation(w: &WebviewWindow) {
    let _ = w.eval(format!(
        "window.__run = true; \
         if (window.__submixr_anim && window.__tickRef) {{ requestAnimationFrame(window.__tickRef); }} \
         {} (true);",
        SET_VISIBLE_JS
    ));
}

/// 停前端动画 + 标记隐藏 —— **常驻 CPU 归零的唯一手段**。
pub fn pause_animation(w: &WebviewWindow) {
    let _ = w.eval(format!(
        "window.__run = false; {} (false);",
        SET_VISIBLE_JS
    ));
}

/// 统一挂起 WebView2：停前端 rAF/定时器 + 隐藏合成器 + 降内存至 Low。
fn suspend_webview(w: &WebviewWindow) {
    pause_animation(w);
    let _ = w.with_webview(|pw| {
        #[cfg(windows)]
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
            };
            let r = unsafe { pw.controller().SetIsVisible(false) };
            if r.is_err() {
                crate::debug_log::warn("wv2", format!("controller.SetIsVisible(false) 失败：{r:?}"));
            }
            if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
                if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                    let _ = unsafe {
                        v19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
                    };
                }
            }
        }
    });
}

/// 统一唤醒 WebView2：先恢复 Normal 内存档位（杜绝隐藏后永久被激进回收导致卡顿）再显示合成器并重启 rAF。
fn resume_webview(w: &WebviewWindow) {
    let _ = w.with_webview(|pw| {
        #[cfg(windows)]
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
            };
            if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
                if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                    let _ = unsafe {
                        v19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL)
                    };
                }
            }
            let _ = unsafe { pw.controller().SetIsVisible(true) };
        }
    });
    resume_animation(w);
}

// ---------------------------------------------------------------------------
// 显示 / 隐藏
// ---------------------------------------------------------------------------

/// 隐藏浮窗。
pub fn hide_popover(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };

    suspend_webview(&w);
    let _ = w.hide();

    *wm.state.lock().unwrap() = PopoverState::Hidden;

    if !wm.any_visible() {
        app.state::<Arc<crate::AppState>>().sessions.set_fast_poll(false);
    }
}

/// 托盘失焦自动收起（附带 200ms 刚弹出保护与自动化禁用开关）。
pub fn handle_popover_blur(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::AppState>>().wm.clone();
    if !wm.auto_hide_on_blur.load(Ordering::Acquire) || wm.state() == PopoverState::Hidden {
        return;
    }
    if let Ok(guard) = wm.last_popover_show_at.lock() {
        if let Some(shown_at) = *guard {
            if shown_at.elapsed() < Duration::from_millis(200) {
                return;
            }
        }
    }
    if let Ok(mut guard) = wm.last_blur_hide_at.lock() {
        *guard = Some(Instant::now());
    }
    hide_popover(app);
}

/// 显示浮窗（热窗路径）。返回 `show()` 调用耗时 —— PRD 要求 < 1ms。
pub fn show_popover(app: &tauri::AppHandle) -> Duration {
    let wm = app.state::<Arc<crate::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return Duration::ZERO;
    };

    if let Ok(mut guard) = wm.last_popover_show_at.lock() {
        *guard = Some(Instant::now());
    }

    let t0 = Instant::now();
    let _ = w.show();
    let _ = w.set_focus();
    let elapsed = t0.elapsed();

    resume_webview(&w);

    // 会话线程升频（隐藏 10s → 可见 2s）
    app.state::<Arc<crate::AppState>>().sessions.set_fast_poll(true);

    *wm.state.lock().unwrap() = if wm.is_expanded() {
        PopoverState::VisibleExpanded
    } else {
        PopoverState::VisibleCollapsed
    };

    wm.warm_show_micros
        .store(elapsed.as_micros() as u64, Ordering::SeqCst);
    elapsed
}

// ---------------------------------------------------------------------------
// 抽屉展开 / 收起（180ms）
// ---------------------------------------------------------------------------

/// 切换抽屉。返回新的展开态。
///
/// 用两档定宽而非连续缩放：DWM 透明窗口自由缩放会闪烁（PRD §5.5）。
pub fn toggle_drawer(app: &tauri::AppHandle) -> bool {
    let wm = app.state::<Arc<crate::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return false;
    };

    let next = !wm.is_expanded();
    wm.expanded.store(next, Ordering::SeqCst);

    let target = if next { EXPANDED_WIDTH } else { POPOVER_WIDTH };
    // 先算溢出安全目标位置（右侧空间不足自动向左平移展开），避免抽屉右半边冲出屏幕
    let scale = w.scale_factor().unwrap_or(1.0);
    let (cur_lw, cur_lh) = logical_size(&w);
    let cur_pw = (cur_lw * scale).round() as i32;
    let next_pw = (target * scale).round() as i32;
    let ph = (cur_lh * scale).round() as i32;
    if let Ok(pos) = w.outer_position() {
        let wa = work_area_tuple(&w);
        let (nx, ny) = compute_expanded_position(pos.x, pos.y, cur_pw, next_pw, ph, wa);
        if (nx, ny) != (pos.x, pos.y) {
            let _ = w.set_position(tauri::PhysicalPosition::new(nx, ny));
        }
    }

    animate_width(&w, target, EXPAND_DURATION_MS);

    if wm.state() != PopoverState::Hidden {
        *wm.state.lock().unwrap() = if next {
            PopoverState::VisibleExpanded
        } else {
            PopoverState::VisibleCollapsed
        };
    }
    next
}

/// 读取当前逻辑尺寸（供验收模式使用）。
pub fn logical_size_for_test(w: &WebviewWindow) -> (f64, f64) {
    logical_size(w)
}

/// 读取当前逻辑尺寸。
fn logical_size(w: &WebviewWindow) -> (f64, f64) {
    let sf = w.scale_factor().unwrap_or(1.0);
    match w.inner_size() {
        Ok(s) => {
            let l = s.to_logical::<f64>(sf);
            (l.width, l.height)
        }
        Err(_) => (POPOVER_WIDTH, 420.0),
    }
}

/// 宽度线性动画（host 侧步进）。
///
/// # 为什么必须这么写（本里程碑踩到的最贵的坑）
///
/// 早期实现是「11 步 × set_size(16ms)」的**逐帧改窗口宽度**动画。
/// 在 DWM 透明的无边框窗口上，每次 `set_size` 都会触发一次完整的
/// 窗口重排 + DWM 重合成；11 步只是 180ms 的动画，但**副作用是永久的**：
/// 窗口重新可见后，WebView2 合成器进入高开销状态无法回落 —— 实测
/// 展开态从 14.6% 单核飙到 **102.9%**（占满一个核）。
///
/// 现在的做法：**只设一次目标宽度**，让前端 CSS transition 承担视觉过渡。
/// 视觉上与逐帧一致（都是 180ms 完成），但只触发一次窗口重排。
fn animate_width(w: &WebviewWindow, target: f64, duration_ms: u64) {
    let (start, height) = logical_size(w);
    if (start - target).abs() < 0.5 {
        return;
    }
    let _ = duration_ms;
    // 单次落位：前端 `transition-[width] duration-[180ms]` 负责视觉过渡
    let _ = w.set_size(tauri::LogicalSize::new(target, height));
}

/// 按活跃应用数自适应高度（220–560px）。
pub fn set_content_height(w: &WebviewWindow, active_count: usize) {
    let h = (130.0 + active_count as f64 * 64.0 + 48.0).clamp(HEIGHT_MIN, HEIGHT_MAX);
    let (width, _) = logical_size(w);
    let _ = w.set_size(tauri::LogicalSize::new(width, h));
}

/// 强制禁止用户缩放（配置被改也会被兜底）。
pub fn lock_resizable(w: &WebviewWindow) {
    let _ = w.set_resizable(false);
    let _ = w.set_maximizable(false);
    let _ = w.set_minimizable(false);
}

// ---------------------------------------------------------------------------
// 托盘锚定（PRD §5.3：「锚定托盘图标正上方」）
// ---------------------------------------------------------------------------
//
// # 为什么需要这个
//
// M3 遗留缺口：浮窗显示在屏幕默认位置。PRD §5.3 明确要求锚定托盘图标。
//
// # 坐标系
//
// `TrayIconEvent::Click { rect }` 给的是**物理像素**的托盘图标矩形
// （Windows 上来自 `Shell_NotifyIconGetRect`）。
// 窗口定位 API `set_position` 接受**物理**坐标，所以不需要 dpi 换算 ——
// 这也避免了多显示器不同缩放比例下的错位。
//
// # 算法
//
// 1. 取托盘图标矩形中心 x（物理）
// 2. 浮窗宽度取**当前**逻辑宽（可能是 380 或 720），换成物理
// 3. x = 图标中心 - 浮窗宽度/2（居中对齐托盘图标）
// 4. y = 任务栏上沿 - 浮窗高度（底边贴住任务栏）
// 5. **夹在所在显示器的 work_area 内**（防止贴边溢出屏幕）
//
// 「正上方」按 Windows 惯例理解 = 浮窗底边紧贴任务栏上沿，且水平居中于图标。

/// 把浮窗定位到托盘图标正上方。
///
/// `tray_rect` 直接来自 `TrayIconEvent::Click { rect }`（物理像素）。
pub fn anchor_to_tray(app: &tauri::AppHandle, tray_rect: &tauri::Rect) {
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };

    let scale = w.scale_factor().unwrap_or(1.0);
    let (logical_w, logical_h) = logical_size(&w);
    let phys_w = (logical_w * scale).round() as i32;
    let phys_h = (logical_h * scale).round() as i32;

    // 托盘图标在物理坐标系里的位置（tauri::Rect.position 已是 Physical）
    let tray_pos = tray_rect.position.to_physical::<i32>(scale);
    let tray_size = tray_rect.size.to_physical::<u32>(scale);
    let tray_tuple = (
        tray_pos.x,
        tray_pos.y,
        tray_size.width as i32,
        tray_size.height as i32,
    );
    if let Ok(mut slot) = app.state::<Arc<crate::AppState>>().wm.last_tray_rect.lock() {
        *slot = Some(tray_tuple);
    }

    let wa = work_area_tuple(&w);
    let (x, y) = compute_anchored_position(tray_tuple.0, tray_tuple.1, tray_tuple.2, phys_w, phys_h, wa);
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 动态调整托盘浮窗高度（仅当高度变化 >= 1px 时重设尺寸与托盘锚定位置，消除无效抖动）。
pub fn set_popover_height(app: &tauri::AppHandle, logical_h: f64) {
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };
    let scale = w.scale_factor().unwrap_or(1.0);
    let wa = work_area_tuple(&w);
    let max_logical_h = match wa {
        Some((_l, top, _r, bottom)) => ((bottom - top) as f64 / scale - 24.0).max(240.0),
        None => 640.0,
    };
    let clamped_h = logical_h.clamp(240.0, max_logical_h);
    let (lw, cur_h) = logical_size(&w);
    if (cur_h - clamped_h).abs() < 1.0 {
        return;
    }
    let _ = w.set_size(tauri::LogicalSize::new(lw, clamped_h));

    let cached_rect = app
        .state::<Arc<crate::AppState>>()
        .wm
        .last_tray_rect
        .lock()
        .ok()
        .and_then(|g| *g);
    if let Some((tx, ty, tw, _th)) = cached_rect {
        let pw = (lw * scale).round() as i32;
        let ph = (clamped_h * scale).round() as i32;
        let (x, y) = compute_anchored_position(tx, ty, tw, pw, ph, wa);
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

/// 若已记录托盘位置则按上次托盘锚定，否则贴齐当前显示器工作区右下角（供托盘右键菜单唤起使用）。
pub fn anchor_to_last_or_bottom_right(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };
    let cached_rect = app
        .state::<Arc<crate::AppState>>()
        .wm
        .last_tray_rect
        .lock()
        .ok()
        .and_then(|g| *g);
    let scale = w.scale_factor().unwrap_or(1.0);
    let (lw, lh) = logical_size(&w);
    let pw = (lw * scale).round() as i32;
    let ph = (lh * scale).round() as i32;
    let wa = work_area_tuple(&w);
    let (x, y) = if let Some((tx, ty, tw, _th)) = cached_rect {
        compute_anchored_position(tx, ty, tw, pw, ph, wa)
    } else if let Some((left, top, right, bottom)) = wa {
        let margin = (12.0 * scale).round() as i32;
        ((right - pw - margin).max(left), (bottom - ph - margin).max(top))
    } else {
        return;
    };
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 打开并激活独立工作窗口（`tab`: `"apps"` | `"settings"`），自动检测屏幕工作区避免越界溢出。
pub fn open_workspace(app: &tauri::AppHandle, tab: &str) {
    let st = app.state::<Arc<crate::AppState>>();
    let wm = st.wm.clone();
    let Some(w) = app.get_webview_window("workspace") else {
        return;
    };
    install_workspace_animation(&w, &wm);

    let safe_tab = if tab == "settings" { "settings" } else { "apps" };
    wm.set_workspace_tab(safe_tab);

    let first_open = !wm.workspace_positioned.load(Ordering::SeqCst);
    // 首次打开优先对齐当前托盘弹窗所在显示器，后续重开优先遵循工作窗当前显示器
    let monitor = if first_open {
        app.get_webview_window("popover")
            .and_then(|p| p.current_monitor().ok().flatten())
            .or_else(|| w.current_monitor().ok().flatten())
    } else {
        w.current_monitor().ok().flatten().or_else(|| {
            app.get_webview_window("popover")
                .and_then(|p| p.current_monitor().ok().flatten())
        })
    };
    let wa = monitor.map(|m| {
        let r = m.work_area();
        (
            r.position.x,
            r.position.y,
            r.position.x + r.size.width as i32,
            r.position.y + r.size.height as i32,
        )
    });

    let scale = w.scale_factor().unwrap_or(1.0);
    let desired_pw = (780.0 * scale).round() as i32;
    let desired_ph = (560.0 * scale).round() as i32;
    let margin_px = (16.0 * scale).round() as i32;

    if !wm.workspace_positioned.swap(true, Ordering::SeqCst) {
        let (cx, cy, cw, ch) = compute_workspace_centered(wa, desired_pw, desired_ph, margin_px);
        let _ = w.set_size(tauri::PhysicalSize::new(cw as u32, ch as u32));
        let _ = w.set_position(tauri::PhysicalPosition::new(cx, cy));
    } else if let (Ok(pos), Ok(sz)) = (w.outer_position(), w.outer_size()) {
        let (nx, ny, nw, nh) = clamp_window_to_work_area(
            pos.x,
            pos.y,
            sz.width as i32,
            sz.height as i32,
            wa,
            margin_px,
        );
        if (nw, nh) != (sz.width as i32, sz.height as i32) {
            let _ = w.set_size(tauri::PhysicalSize::new(nw as u32, nh as u32));
        }
        if (nx, ny) != (pos.x, pos.y) {
            let _ = w.set_position(tauri::PhysicalPosition::new(nx, ny));
        }
    }

    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
    resume_webview(&w);

    let _ = app.emit_to("workspace", "workspace-tab", safe_tab);
    let _ = w.eval(format!(
        "window.__pendingWorkspaceTab='{safe_tab}';\
         if(window.__setWorkspaceTab){{window.__setWorkspaceTab('{safe_tab}');}}"
    ));

    wm.workspace_visible.store(true, Ordering::SeqCst);
    st.sessions.set_fast_poll(true);

    // 切入宽工作区时顺滑收起托盘浮窗，防止两窗堆叠遮挡
    if wm.state() != PopoverState::Hidden {
        hide_popover(app);
    }
}

/// 隐藏独立工作窗口并挂起 WebView2 合成与动画。
pub fn hide_workspace(app: &tauri::AppHandle) {
    let st = app.state::<Arc<crate::AppState>>();
    let wm = st.wm.clone();
    let Some(w) = app.get_webview_window("workspace") else {
        wm.workspace_visible.store(false, Ordering::SeqCst);
        return;
    };

    suspend_webview(&w);
    let _ = w.hide();

    wm.workspace_visible.store(false, Ordering::SeqCst);
    if !wm.any_visible() {
        st.sessions.set_fast_poll(false);
    }
}

/// 工作窗最小化到任务栏时同步挂起 WebView2（保留任务栏图标，不调 `hide()`）。
pub fn suspend_workspace_on_minimize(app: &tauri::AppHandle) {
    let st = app.state::<Arc<crate::AppState>>();
    let wm = st.wm.clone();
    if !wm.workspace_visible.swap(false, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("workspace") {
        suspend_webview(&w);
    }
    if !wm.any_visible() {
        st.sessions.set_fast_poll(false);
    }
}

/// 工作窗从最小化恢复时唤醒 WebView2 并重启轮询与 rAF。
pub fn resume_workspace_on_restore(app: &tauri::AppHandle) {
    let st = app.state::<Arc<crate::AppState>>();
    let wm = st.wm.clone();
    if wm.workspace_visible.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("workspace") {
        resume_webview(&w);
    }
    st.sessions.set_fast_poll(true);
}

/// 最小化独立工作窗口。
pub fn minimize_workspace(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("workspace") {
        let _ = w.minimize();
    }
}

fn work_area_tuple(w: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let Ok(Some(monitor)) = w.current_monitor() else {
        return None;
    };
    let wa = monitor.work_area();
    Some((
        wa.position.x,
        wa.position.y,
        wa.position.x + wa.size.width as i32,
        wa.position.y + wa.size.height as i32,
    ))
}

/// 将任意矩形尺寸与坐标约束到显示器工作区内（防止超屏与右/下溢出）。
#[must_use]
pub fn clamp_window_to_work_area(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    work_area: Option<(i32, i32, i32, i32)>,
    margin: i32,
) -> (i32, i32, i32, i32) {
    let Some((left, top, right, bottom)) = work_area else {
        return (x, y, w.max(200), h.max(200));
    };
    let m = margin.max(0);
    let avail_w = (right - left - m * 2).max(200);
    let avail_h = (bottom - top - m * 2).max(200);
    let cw = w.min(avail_w).max(200);
    let ch = h.min(avail_h).max(200);

    let min_x = left + m;
    let max_x = (right - m - cw).max(min_x);
    let min_y = top + m;
    let max_y = (bottom - m - ch).max(min_y);

    (x.clamp(min_x, max_x), y.clamp(min_y, max_y), cw, ch)
}

/// 计算工作窗口在显示器工作区内的居中且绝不溢出的坐标与尺寸。
#[must_use]
pub fn compute_workspace_centered(
    work_area: Option<(i32, i32, i32, i32)>,
    desired_w: i32,
    desired_h: i32,
    margin: i32,
) -> (i32, i32, i32, i32) {
    let Some((left, top, right, bottom)) = work_area else {
        return (120, 80, desired_w, desired_h);
    };
    let m = margin.max(0);
    let avail_w = (right - left - m * 2).max(320);
    let avail_h = (bottom - top - m * 2).max(240);
    let cw = desired_w.min(avail_w);
    let ch = desired_h.min(avail_h);
    let cx = left + ((right - left - cw) / 2).max(m);
    let cy = top + ((bottom - top - ch) / 2).max(m);
    (cx, cy, cw, ch)
}

/// 计算从 `cur_w` 切换至 `next_w` 时防右侧溢出的目标左上角坐标：
/// 右侧够放保持左缘不动；右侧不够放则向左平移（优先贴右缘或对齐展开后右边界）。
#[must_use]
pub fn compute_expanded_position(
    cur_x: i32,
    cur_y: i32,
    cur_w: i32,
    next_w: i32,
    h: i32,
    work_area: Option<(i32, i32, i32, i32)>,
) -> (i32, i32) {
    let Some((left, top, right, bottom)) = work_area else {
        return (cur_x, cur_y);
    };
    let mut nx = cur_x;
    if cur_x + next_w > right {
        // 优先保持原右边缘对齐（托盘右贴边体验最自然）
        let right_edge = (cur_x + cur_w).min(right);
        nx = right_edge - next_w;
    }
    nx = nx.clamp(left, (right - next_w).max(left));
    let ny = cur_y.clamp(top, (bottom - h).max(top));
    (nx, ny)
}

/// 窗口原生背景材质偏好。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    /// 纯净无模糊背景（例如安装向导 SVG 背景）
    None,
    /// Win11 原生云母 Mica（仅采样桌面壁纸，适合可拖动大窗且拖动满帧不卡顿）
    Mica,
    /// 亚克力/轻量高斯模糊（适合紧凑固定托盘浮窗，不拖动时零卡顿）
    Acrylic,
}

/// 无边框窗口角色（用于决定不同 Windows 版本下应强行剥离的 Win32 原生标题栏/菜单样式位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRole {
    /// 托盘紧凑弹出面板（固定不可缩放）
    Popover,
    /// 独立可调节大小工作区（Win10 去 `WS_CAPTION|WS_SYSMENU` 保留缩放与最小化；Win11 保留支持 Mica/Snap）
    Workspace,
    /// 自制安装与卸载向导窗口
    Installer,
}

const WS_CAPTION_BIT: u32 = 0x00C0_0000;
const WS_SYSMENU_BIT: u32 = 0x0008_0000;
const WS_THICKFRAME_BIT: u32 = 0x0004_0000;
const WS_MINIMIZEBOX_BIT: u32 = 0x0002_0000;
const WS_MAXIMIZEBOX_BIT: u32 = 0x0001_0000;

#[cfg(windows)]
const _: () = {
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };
    assert!(WS_CAPTION_BIT == WS_CAPTION.0);
    assert!(WS_SYSMENU_BIT == WS_SYSMENU.0);
    assert!(WS_THICKFRAME_BIT == WS_THICKFRAME.0);
    assert!(WS_MINIMIZEBOX_BIT == WS_MINIMIZEBOX.0);
    assert!(WS_MAXIMIZEBOX_BIT == WS_MAXIMIZEBOX.0);
};

/// 纯策略函数：根据真实 OS Build 与窗口角色计算必须从 `GWL_STYLE` 剥离并封锁的样式掩码。
///
/// 在 Win10（`< 22000`）上彻底剥离 `tao` 默认保留的 `WS_CAPTION | WS_SYSMENU`，
/// 从根源阻止系统 DWM 在透明无边框窗右上角绘制原生 `×` / `— □ ×` 按钮或重影。
#[must_use]
pub const fn frameless_strip_style_mask(build: u32, role: WindowRole) -> u32 {
    if build < 22_000 {
        match role {
            WindowRole::Popover => {
                WS_CAPTION_BIT
                    | WS_SYSMENU_BIT
                    | WS_MINIMIZEBOX_BIT
                    | WS_MAXIMIZEBOX_BIT
                    | WS_THICKFRAME_BIT
            }
            WindowRole::Workspace => WS_CAPTION_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT,
            WindowRole::Installer => {
                WS_CAPTION_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT | WS_THICKFRAME_BIT
            }
        }
    } else {
        match role {
            WindowRole::Popover => {
                WS_CAPTION_BIT
                    | WS_SYSMENU_BIT
                    | WS_MINIMIZEBOX_BIT
                    | WS_MAXIMIZEBOX_BIT
                    | WS_THICKFRAME_BIT
            }
            WindowRole::Installer => {
                WS_CAPTION_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT | WS_THICKFRAME_BIT
            }
            // Win11 独立大窗保留 `WS_CAPTION` 以便系统完整呈现 Mica、8px 原生圆角与 Snap 贴靠；
            // 由子类 `WM_NCPAINT`/`WM_NCACTIVATE` 阻止非客户区涂绘。
            WindowRole::Workspace => 0,
        }
    }
}

#[cfg(windows)]
const FRAMELESS_SUBCLASS_ID: usize = 0x5355_424D;

#[cfg(windows)]
unsafe extern "system" fn frameless_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LPARAM, LRESULT};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT, WM_STYLECHANGING,
    };

    match umsg {
        WM_STYLECHANGING => {
            if (wparam.0 as isize) == (GWL_STYLE.0 as isize) && dwrefdata != 0 && lparam.0 != 0 {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                ss.styleNew &= !(dwrefdata as u32);
            }
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        WM_NCPAINT => LRESULT(0),
        WM_NCACTIVATE => DefSubclassProc(hwnd, WM_NCACTIVATE, wparam, LPARAM(-1)),
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(frameless_subclass_proc), uidsubclass);
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, umsg, wparam, lparam),
    }
}

/// 为无边框窗口安装 Win32 子类守卫并立刻剥离残留 `WS_CAPTION` / `WS_SYSMENU`。
///
/// 幂等安全：多次调用仅刷新同一 `FRAMELESS_SUBCLASS_ID` 的掩码数据。
pub fn install_frameless_chrome_guard(w: &WebviewWindow, role: WindowRole) {
    let build = windows_build_number();
    let strip_mask = frameless_strip_style_mask(build, role);

    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        use windows::Win32::UI::Shell::SetWindowSubclass;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        };

        unsafe {
            let ok = SetWindowSubclass(
                hwnd,
                Some(frameless_subclass_proc),
                FRAMELESS_SUBCLASS_ID,
                strip_mask as usize,
            );
            if !ok.as_bool() {
                crate::debug_log::warn(
                    "dwm",
                    format!("安装无边框子类守卫失败：窗口={} role={role:?}", w.label()),
                );
            }
            if strip_mask != 0 {
                let cur = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let next = cur & !((strip_mask as u32) as isize);
                if next != cur {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, next);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOZORDER
                            | SWP_NOACTIVATE
                            | SWP_FRAMECHANGED,
                    );
                }
            }
        }
        crate::debug_log::debug(
            "dwm",
            format!(
                "已挂载无边框样式守卫：窗口={} os_build={} role={role:?} strip=0x{strip_mask:08X}",
                w.label(),
                build
            ),
        );
    }
}

/// 窗口原生装饰与材质状态（透传给前端决定是否让位 Win11 单一原生圆角并关闭重复 CSS 模糊）。
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct WindowFrameInfoDto {
    /// 是否启用了 Windows 11 原生 DWM 圆角（开启后前端须取消 CSS 重复外圆角与外边框）
    pub native_rounded: bool,
    /// 是否已开启系统 DWM 原生材质模糊（开启后前端可关闭重复的 `backdrop-filter` 释放 GPU）
    pub native_backdrop: bool,
    /// 当前材质策略标识：`"win11_mica"` | `"win11_acrylic"` | `"win10_blur"` | `"solid_round"` | `"solid"`
    pub backdrop: String,
    /// 检测到的真实 Windows Build 号（如 22631 / 26100）
    pub os_build: u32,
}

/// 纯策略函数：根据 Windows Build 号与目标材质类型决定 `(mode, native_rounded, native_backdrop)`。
#[must_use]
pub fn resolve_backdrop_strategy(build: u32, kind: BackdropKind) -> (&'static str, bool, bool) {
    let native_rounded = build >= 22_000;
    match kind {
        BackdropKind::None => (
            if native_rounded { "solid_round" } else { "solid" },
            native_rounded,
            false,
        ),
        BackdropKind::Mica => {
            if build >= 22_621 {
                ("win11_mica", true, true)
            } else if native_rounded {
                ("solid_round", true, false)
            } else {
                ("solid", false, false)
            }
        }
        BackdropKind::Acrylic => {
            if build >= 22_621 {
                ("win11_acrylic", true, true)
            } else if build >= 17_763 {
                ("win10_blur", native_rounded, true)
            } else if native_rounded {
                ("solid_round", true, false)
            } else {
                ("solid", false, false)
            }
        }
    }
}

/// 通过 `ntdll!RtlGetVersion` 读取不被兼容模式伪造的真实 Windows Build 号。
#[cfg(windows)]
#[must_use]
pub fn windows_build_number() -> u32 {
    static BUILD_CACHE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD_CACHE.get_or_init(|| {
        use windows::core::{s, w};
        use windows::Win32::System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };

        #[repr(C)]
        struct RtlOsVersionInfoW {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
        }

        type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;

        unsafe {
            let Ok(ntdll) = LoadLibraryExW(w!("ntdll.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            else {
                return 0;
            };
            let Some(sym) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
                return 0;
            };
            let func: RtlGetVersionFn = std::mem::transmute(sym);
            let mut info: RtlOsVersionInfoW = std::mem::zeroed();
            info.dw_os_version_info_size = std::mem::size_of::<RtlOsVersionInfoW>() as u32;
            if func(&mut info) == 0 {
                info.dw_build_number
            } else {
                0
            }
        }
    })
}

#[cfg(not(windows))]
#[must_use]
pub fn windows_build_number() -> u32 {
    0
}

/// 返回当前系统原生窗口框能力摘要。
#[must_use]
pub fn current_frame_info(kind: BackdropKind) -> WindowFrameInfoDto {
    let build = windows_build_number();
    let (mode, native_rounded, native_backdrop) = resolve_backdrop_strategy(build, kind);
    WindowFrameInfoDto {
        native_rounded,
        native_backdrop,
        backdrop: mode.to_string(),
        os_build: build,
    }
}

/// Windows 10/11 旧版降级路径：使用单 pass 轻量 `ACCENT_ENABLE_BLURBEHIND`（避免 Win10 Acrylic state 4 拖垮 DWM 合成）。
#[cfg(windows)]
fn apply_legacy_blur_behind(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use std::ffi::c_void;
    use windows::core::{s, w};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    type SetWindowCompositionAttribFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_BLURBEHIND: u32 = 3;

    unsafe {
        let Ok(user32) = LoadLibraryExW(w!("user32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return false;
        };
        let Some(sym) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else {
            return false;
        };
        let func: SetWindowCompositionAttribFn = std::mem::transmute(sym);
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_BLURBEHIND,
            accent_flags: 2,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        func(hwnd, &mut data) != 0
    }
}

#[cfg(windows)]
fn backdrop_cache(
) -> &'static Mutex<HashMap<isize, (BackdropKind, bool, WindowFrameInfoDto)>> {
    static CACHE: OnceLock<Mutex<HashMap<isize, (BackdropKind, bool, WindowFrameInfoDto)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 为指定窗口配置原生 DWM 材质（Mica / Acrylic / 轻量 BlurBehind）与 Windows 11 单一原生圆角（内置 HWND 级去重，杜绝重复重刷）。
pub fn apply_window_backdrop(
    w: &WebviewWindow,
    kind: BackdropKind,
    is_dark: bool,
) -> WindowFrameInfoDto {
    let build = windows_build_number();
    let (strategy, native_rounded, mut final_native_backdrop) =
        resolve_backdrop_strategy(build, kind);
    let mut final_mode = strategy.to_string();

    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        let hwnd_key = hwnd.0 as isize;
        if let Ok(guard) = backdrop_cache().lock() {
            if let Some((prev_kind, prev_dark, prev_dto)) = guard.get(&hwnd_key) {
                if *prev_kind == kind && *prev_dark == is_dark {
                    return prev_dto.clone();
                }
            }
        }

        use windows_core::BOOL;
        use windows::Win32::Foundation::FALSE;
        use windows::Win32::Graphics::Dwm::{
            DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
            DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE,
            DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
            DWMWCP_ROUND,
        };
        use windows::Win32::UI::Controls::MARGINS;

        unsafe {
            // 同步 DWM 沉浸深/浅色标志
            let dark_val = BOOL::from(is_dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );

            // 锁定 Win11 系统原生单一 8px 抗锯齿圆角（前端 `[data-native-frame="true"]` 将移除重复 CSS 圆角/外框）
            if native_rounded {
                let corner_pref = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&corner_pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                    std::mem::size_of_val(&corner_pref) as u32,
                );
                let _ = w.eval("document.documentElement.dataset.nativeFrame='true';");
            }

            // Win11 22621+ 官方 DWMWA_SYSTEMBACKDROP_TYPE 需要先撤除 tao 空 region 并全帧扩展 DWM；
            // Win10 下严禁对透明无边框窗调 DwmExtendFrameIntoClientArea(-1)，否则会引出原生标题栏帧合成。
            if final_native_backdrop && build >= 22_621 {
                let bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE,
                    fEnable: FALSE,
                    ..Default::default()
                };
                let _ = DwmEnableBlurBehindWindow(hwnd, &bb);

                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

                match kind {
                    BackdropKind::Mica => {
                        let backdrop_type = DWMSBT_MAINWINDOW;
                        if let Err(e) = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                            std::mem::size_of_val(&backdrop_type) as u32,
                        ) {
                            crate::debug_log::warn(
                                "dwm",
                                format!("DWMWA_SYSTEMBACKDROP_TYPE(Mica) 失败（build={build}）：{e}"),
                            );
                            final_native_backdrop = false;
                            final_mode = if native_rounded { "solid_round" } else { "solid" }.to_string();
                        }
                    }
                    BackdropKind::Acrylic => {
                        let backdrop_type = DWMSBT_TRANSIENTWINDOW;
                        if let Err(e) = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                            std::mem::size_of_val(&backdrop_type) as u32,
                        ) {
                            crate::debug_log::warn(
                                "dwm",
                                format!("DWMWA_SYSTEMBACKDROP_TYPE(Acrylic) 失败（build={build}）：{e}，降级 BlurBehind"),
                            );
                            if apply_legacy_blur_behind(hwnd) {
                                final_mode = "win10_blur".to_string();
                            } else {
                                final_native_backdrop = false;
                                final_mode = if native_rounded { "solid_round" } else { "solid" }.to_string();
                            }
                        }
                    }
                    BackdropKind::None => {}
                }
            } else if final_native_backdrop && matches!(kind, BackdropKind::Acrylic) {
                if !apply_legacy_blur_behind(hwnd) {
                    final_native_backdrop = false;
                    final_mode = if native_rounded { "solid_round" } else { "solid" }.to_string();
                }
            } else if build >= 22_621 {
                let backdrop_none = DWMSBT_NONE;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&backdrop_none as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                    std::mem::size_of_val(&backdrop_none) as u32,
                );
            }
        }
        let _ = w.eval(format!(
            "document.documentElement.dataset.nativeBackdrop='{}';",
            if final_native_backdrop { "true" } else { "false" }
        ));

        let info = WindowFrameInfoDto {
            native_rounded,
            native_backdrop: final_native_backdrop,
            backdrop: final_mode.clone(),
            os_build: build,
        };
        if let Ok(mut guard) = backdrop_cache().lock() {
            guard.insert(hwnd_key, (kind, is_dark, info.clone()));
        }

        crate::debug_log::info(
            "dwm",
            format!(
                "窗口={} os_build={} kind={:?} is_dark={} native_rounded={} native_backdrop={} mode={}",
                w.label(),
                build,
                kind,
                is_dark,
                native_rounded,
                final_native_backdrop,
                final_mode
            ),
        );
        return info;
    }

    WindowFrameInfoDto {
        native_rounded,
        native_backdrop: final_native_backdrop,
        backdrop: final_mode,
        os_build: build,
    }
}

/// 读回浮窗坐标。
pub fn current_position(w: &WebviewWindow) -> Option<(i32, i32, f64)> {
    let scale = w.scale_factor().unwrap_or(1.0);
    match w.outer_position() {
        Ok(p) => Some((p.x, p.y, scale)),
        Err(_) => None,
    }
}

/// 计算「若锚定到给定托盘矩形，窗口应在哪」—— 纯函数，便于单测。
///
/// 返回 `(x, y)` 物理坐标。
pub fn compute_anchored_position(
    tray_x: i32,
    tray_y: i32,
    tray_w: i32,
    win_w: i32,
    win_h: i32,
    work_area: Option<(i32, i32, i32, i32)>,
) -> (i32, i32) {
    let tray_cx = tray_x + tray_w / 2;
    let mut x = tray_cx - win_w / 2;
    let mut y = tray_y - win_h;

    if let Some((left, top, right, bottom)) = work_area {
        x = x.clamp(left, (right - win_w).max(left));
        y = y.clamp(top, (bottom - 8).max(top));
    }
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::{
        clamp_window_to_work_area, compute_anchored_position, compute_expanded_position,
        compute_workspace_centered, resolve_backdrop_strategy, windows_build_number,
    };

    #[test]
    fn anchors_above_and_centered() {
        // 托盘图标在 (1800, 1040)，32x32；窗口 380x420
        // 期望：x = 1800 + 16 - 190 = 1626；y = 1040 - 420 = 620
        let (x, y) = compute_anchored_position(1800, 1040, 32, 380, 420, None);
        assert_eq!((x, y), (1626, 620));
    }

    #[test]
    fn clamps_into_work_area_on_right_edge() {
        // 图标贴右边缘，居中心会溢出 → 必须夹回 work_area
        let (x, _y) = compute_anchored_position(1900, 1040, 32, 720, 420, Some((0, 0, 1920, 1040)));
        assert_eq!(x, 1920 - 720, "右边缘夹紧");
    }

    #[test]
    fn clamps_into_work_area_on_left_edge() {
        let (x, _y) = compute_anchored_position(4, 1040, 32, 720, 420, Some((0, 0, 1920, 1040)));
        assert_eq!(x, 0, "左边缘夹紧");
    }

    #[test]
    fn y_never_above_work_area_top() {
        // 窗口比工作区还高（极端）→ y 夹到 top
        let (_x, y) = compute_anchored_position(960, 100, 32, 380, 420, Some((0, 0, 1920, 1040)));
        assert!(y >= 0, "y 不得为负");
    }

    #[test]
    fn multi_monitor_negative_origin() {
        // 左侧副屏（work_area = -1920..0）时**不应**被夹到 0
        //
        // 计算：图标中心 = -1600 + 16 = -1584；居中 = -1584 - 190 = -1774
        // work_area 左界 = -1920，右界 = 0
        //   x 下界: max(-1920, ...) → -1774 合法
        //   x 上界: right - win_w = 0 - 380 = -380 → clamp(-1774, -1920, -380) = -1774
        let (x, _y) =
            compute_anchored_position(-1600, 1040, 32, 380, 420, Some((-1920, 0, 0, 1080)));
        assert_eq!(x, -1774, "副屏负坐标必须保留，不能被夹到 0");
    }

    #[test]
    fn expanded_position_shifts_left_when_right_edge_overflows() {
        // 380px 浮窗原本锚定在屏幕右下角 (1530, 620)，1920x1040 工作区
        // 向右展开到 720px 时 1530+720=2250 > 1920，必须保持右缘对齐向左退到 1910-720=1190
        let (nx, ny) = compute_expanded_position(1530, 620, 380, 720, 420, Some((0, 0, 1920, 1040)));
        assert!(nx + 720 <= 1920, "展开后右边界绝不能超出屏幕工作区：{nx}");
        assert_eq!(nx, 1190);
        assert_eq!(ny, 620);
    }

    #[test]
    fn workspace_centered_shrinks_on_small_or_high_dpi_screen() {
        // 小屏幕 800x600（或 150% DPI 相当于小工作区）下，780x560 + 16*2 margin 超出 -> 自动缩窄并居中
        let (x, y, w, h) = compute_workspace_centered(Some((0, 0, 720, 500)), 780, 560, 16);
        assert!(x >= 16 && x + w <= 704);
        assert!(y >= 16 && y + h <= 484);
        assert_eq!(w, 688);
        assert_eq!(h, 468);
    }

    #[test]
    fn clamp_handles_negative_multi_monitor_work_area() {
        let (x, y, w, h) =
            clamp_window_to_work_area(-50, -50, 780, 560, Some((-1920, 0, 0, 1040)), 16);
        assert!(x >= -1904 && x + w <= -16);
        assert!(y >= 16 && y + h <= 1024);
    }

    #[test]
    fn backdrop_strategy_matches_os_build_tiers() {
        assert_eq!(
            resolve_backdrop_strategy(19_045, super::BackdropKind::Acrylic),
            ("win10_blur", false, true)
        );
        assert_eq!(
            resolve_backdrop_strategy(19_045, super::BackdropKind::Mica),
            ("solid", false, false)
        );
        assert_eq!(
            resolve_backdrop_strategy(19_045, super::BackdropKind::None),
            ("solid", false, false)
        );
        assert_eq!(
            resolve_backdrop_strategy(22_000, super::BackdropKind::Acrylic),
            ("win10_blur", true, true)
        );
        assert_eq!(
            resolve_backdrop_strategy(22_000, super::BackdropKind::Mica),
            ("solid_round", true, false)
        );
        assert_eq!(
            resolve_backdrop_strategy(22_621, super::BackdropKind::Acrylic),
            ("win11_acrylic", true, true)
        );
        assert_eq!(
            resolve_backdrop_strategy(22_621, super::BackdropKind::Mica),
            ("win11_mica", true, true)
        );
        assert_eq!(
            resolve_backdrop_strategy(26_100, super::BackdropKind::None),
            ("solid_round", true, false)
        );
        #[cfg(windows)]
        assert!(windows_build_number() >= 17_763, "真实 Windows 环境应能读取到 Build 号");
    }

    #[test]
    fn frameless_strip_mask_removes_caption_on_win10_and_preserves_win11_workspace() {
        use super::{
            frameless_strip_style_mask, WindowRole, WS_CAPTION_BIT, WS_MAXIMIZEBOX_BIT,
            WS_MINIMIZEBOX_BIT, WS_SYSMENU_BIT, WS_THICKFRAME_BIT,
        };

        let win10_pop = frameless_strip_style_mask(19_045, WindowRole::Popover);
        assert_ne!(win10_pop & WS_CAPTION_BIT, 0);
        assert_ne!(win10_pop & WS_SYSMENU_BIT, 0);
        assert_ne!(win10_pop & WS_MINIMIZEBOX_BIT, 0);
        assert_ne!(win10_pop & WS_MAXIMIZEBOX_BIT, 0);
        assert_ne!(win10_pop & WS_THICKFRAME_BIT, 0);

        let win10_ws = frameless_strip_style_mask(19_045, WindowRole::Workspace);
        assert_ne!(win10_ws & WS_CAPTION_BIT, 0);
        assert_ne!(win10_ws & WS_SYSMENU_BIT, 0);
        assert_ne!(win10_ws & WS_MAXIMIZEBOX_BIT, 0);
        assert_eq!(win10_ws & WS_THICKFRAME_BIT, 0, "Win10 工作窗需保留边缘调整大小");
        assert_eq!(win10_ws & WS_MINIMIZEBOX_BIT, 0, "Win10 工作窗需保留任务栏最小化/还原");

        let win10_inst = frameless_strip_style_mask(19_045, WindowRole::Installer);
        assert_ne!(win10_inst & WS_CAPTION_BIT, 0);
        assert_ne!(win10_inst & WS_SYSMENU_BIT, 0);
        assert_eq!(win10_inst & WS_MINIMIZEBOX_BIT, 0);

        assert_eq!(
            frameless_strip_style_mask(22_631, WindowRole::Workspace),
            0,
            "Win11 工作窗保留系统标题样式以支持 Mica 与 Snap"
        );
    }
}