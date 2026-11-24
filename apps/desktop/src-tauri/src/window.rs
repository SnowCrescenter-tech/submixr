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

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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
        }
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

/// 安装动画循环（幂等）。
pub fn install_animation(w: &WebviewWindow, wm: &Arc<WindowManager>) {
    if wm.anim_installed.swap(true, Ordering::SeqCst) {
        return;
    }
    // 用 IIFE 包裹，避免 eval 顶层 return 在不同 WebView2 版本上行为不一致
    let _ = w.eval(format!("(function(){{ {} }})();", ANIM_JS));
}

/// 为独立工作窗口安装受控动画循环（幂等）。
pub fn install_workspace_animation(w: &WebviewWindow, wm: &Arc<WindowManager>) {
    if wm.workspace_anim_installed.swap(true, Ordering::SeqCst) {
        return;
    }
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
         if (window.__submixr_anim) {{ requestAnimationFrame(window.__tickRef); }} \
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

// ---------------------------------------------------------------------------
// 显示 / 隐藏
// ---------------------------------------------------------------------------

/// 隐藏浮窗。
///
/// # 三步缺一不可（本里程碑实测出来的）
///
/// 1. **停前端 rAF**（`__run=false`）—— 省掉绘制逻辑
/// 2. **停前端所有定时器/IPC 轮询**（`__visible=false`）
/// 3. **`controller.SetIsVisible(false)`** —— 让 WebView2 自己的合成器停下来
///
/// 第 3 步是最隐蔽的：仅 `Window::hide()` 时，Win32 窗口虽然不可见，
/// 但 WebView2 的 `ICoreWebView2Controller` 可见性仍为 true，
/// **合成器会持续工作**。实测（45s 采样，本机）：
///
/// | 做法 | 常驻 CPU（单核） |
/// |---|---|
/// | 不 show 过（纯底座） | **0.069%** |
/// | show 过后仅 `Window::hide()`（旧实现） | **5.35% ~ 7.15%** |
/// | 加 `SetIsVisible(false)` | 见报告实测 |
///
/// 分量表也解释了为什么 exp9 只有 0.078%：那次窗口自始至终没 show 过。
pub fn hide_popover(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };

    // ① ② 停前端一切活动
    pause_animation(&w);
    // ③ 停 WebView2 合成器 + 内存档位降到 Low
    let _ = w.with_webview(|pw| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        };
        let r = unsafe { pw.controller().SetIsVisible(false) };
        if r.is_err() {
            eprintln!("[wv2] controller.SetIsVisible(false) 失败：{r:?}");
            crate::debug_log::warn("wv2", format!("controller.SetIsVisible(false) 失败：{r:?}"));
        }
        // 接口不在 controller 上：必须 controller.CoreWebView2() 再 cast
        // （exp9 踩过的坑，见 内部文档 §5）
        if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
            if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                let _ = unsafe {
                    v19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
                };
            }
        }
    });
    // ④ 隐藏 Win32 窗口
    let _ = w.hide();

    *wm.state.lock().unwrap() = PopoverState::Hidden;

    // ⑤ 仅当工作窗口也隐藏时才将后台会话线程降频
    if !wm.any_visible() {
        app.state::<Arc<crate::AppState>>().sessions.set_fast_poll(false);
    }
}

/// 显示浮窗（热窗路径）。返回 `show()` 调用耗时 —— PRD 要求 < 1ms。
pub fn show_popover(app: &tauri::AppHandle) -> Duration {
    let wm = app.state::<Arc<crate::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return Duration::ZERO;
    };

    let t0 = Instant::now();
    let _ = w.show();
    let _ = w.set_focus();
    let elapsed = t0.elapsed();

    // 恢复 WebView2 可见性（与 hide_popover 的 SetIsVisible(false) 配对）
    let _ = w.with_webview(|pw| {
        let _ = unsafe { pw.controller().SetIsVisible(true) };
    });
    resume_animation(&w);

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

/// 动态调整托盘浮窗高度（并按已缓存的托盘矩形重锚定底边，绝不越界工作区顶部）。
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
    if (cur_h - clamped_h).abs() >= 1.0 {
        let _ = w.set_size(tauri::LogicalSize::new(lw, clamped_h));
    }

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
    let _ = w.with_webview(|pw| {
        let _ = unsafe { pw.controller().SetIsVisible(true) };
    });
    resume_animation(&w);

    let _ = app.emit_to("workspace", "workspace-tab", safe_tab);
    let _ = w.eval(format!(
        "window.__pendingWorkspaceTab='{safe_tab}';\
         if(window.__setWorkspaceTab){{window.__setWorkspaceTab('{safe_tab}');}}"
    ));

    wm.workspace_visible.store(true, Ordering::SeqCst);
    st.sessions.set_fast_poll(true);

    // 切入宽工作区时顺滑收起托盘浮窗，防止两窗堆叠遮挡
    hide_popover(app);
}

/// 隐藏独立工作窗口并挂起 WebView2 合成与动画。
pub fn hide_workspace(app: &tauri::AppHandle) {
    let st = app.state::<Arc<crate::AppState>>();
    let wm = st.wm.clone();
    let Some(w) = app.get_webview_window("workspace") else {
        wm.workspace_visible.store(false, Ordering::SeqCst);
        return;
    };

    pause_animation(&w);
    let _ = w.with_webview(|pw| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        };
        let _ = unsafe { pw.controller().SetIsVisible(false) };
        if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
            if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                let _ = unsafe {
                    v19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
                };
            }
        }
    });
    let _ = w.hide();

    wm.workspace_visible.store(false, Ordering::SeqCst);
    if !wm.any_visible() {
        st.sessions.set_fast_poll(false);
    }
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
    /// 亚克力实时高斯模糊（适合紧凑固定托盘浮窗，不拖动时零卡顿）
    Acrylic,
}

/// 窗口原生装饰与材质状态（透传给前端决定是否让位 Win11 单一原生圆角并关闭重复 CSS 模糊）。
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct WindowFrameInfoDto {
    /// 是否启用了 Windows 11 原生 DWM 圆角（开启后前端须取消 CSS 重复外圆角与外边框）
    pub native_rounded: bool,
    /// 是否已开启系统 DWM 原生材质模糊（开启后前端可关闭重复的 `backdrop-filter` 释放 GPU）
    pub native_backdrop: bool,
    /// 当前材质策略标识：`"win11_mica"` | `"win11_acrylic"` | `"win10_acrylic"` | `"solid_round"` | `"solid"`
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
                ("win10_acrylic", native_rounded, true)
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

/// Windows 10/11 旧版降级路径：通过 `user32!SetWindowCompositionAttribute` 应用系统 Acrylic 模糊。
#[cfg(windows)]
fn apply_legacy_acrylic(hwnd: windows::Win32::Foundation::HWND, is_dark: bool) -> bool {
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
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

    unsafe {
        let Ok(user32) = LoadLibraryExW(w!("user32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return false;
        };
        let Some(sym) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else {
            return false;
        };
        let func: SetWindowCompositionAttribFn = std::mem::transmute(sym);
        // AA BB GG RR（小端 ABGR）：极淡 1% 着色让底层桌面高斯模糊生效，精确色彩与透明度交由 WebView2 CSS 控制
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 2,
            gradient_color: if is_dark { 0x0212_0D0D } else { 0x02F5_F3F1 },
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

/// 为指定窗口配置原生 DWM 材质（Mica / Acrylic）与 Windows 11 单一原生圆角（消除 CSS 与 DWM 双圆角及拖动卡顿）。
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

            if final_native_backdrop {
                // 清除 tao 默认的空 BlurBehind 区域，再全帧扩展 DWM（tauri.conf 已关闭 shadow=false 故零缩进不生重影按钮）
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
                        if build >= 22_621 {
                            let backdrop_type = DWMSBT_TRANSIENTWINDOW;
                            if let Err(e) = DwmSetWindowAttribute(
                                hwnd,
                                DWMWA_SYSTEMBACKDROP_TYPE,
                                (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                                std::mem::size_of_val(&backdrop_type) as u32,
                            ) {
                                crate::debug_log::warn(
                                    "dwm",
                                    format!("DWMWA_SYSTEMBACKDROP_TYPE(Acrylic) 失败（build={build}）：{e}，降级 SetWindowCompositionAttribute"),
                                );
                                if apply_legacy_acrylic(hwnd, is_dark) {
                                    final_mode = "win10_acrylic".to_string();
                                } else {
                                    final_native_backdrop = false;
                                    final_mode = if native_rounded { "solid_round" } else { "solid" }.to_string();
                                }
                            }
                        } else if !apply_legacy_acrylic(hwnd, is_dark) {
                            final_native_backdrop = false;
                            final_mode = if native_rounded { "solid_round" } else { "solid" }.to_string();
                        }
                    }
                    BackdropKind::None => {}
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
            ("win10_acrylic", false, true)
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
            ("win10_acrylic", true, true)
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
}