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

use tauri::{Manager, WebviewWindow};

/// 浮窗逻辑宽度（PRD §5.3）
pub const POPOVER_WIDTH: f64 = 380.0;
/// 抽屉展开后的总宽度 = 380 + 340（PRD §5.5）
pub const EXPANDED_WIDTH: f64 = 720.0;
/// 抽屉动画时长（PRD §5.5：180ms）
pub const EXPAND_DURATION_MS: u64 = 180;
/// 浮窗高度下限
pub const HEIGHT_MIN: f64 = 220.0;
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
        }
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

    // ⑤ 会话线程降频（可见 2s → 隐藏 10s）。
    //    全量枚举实测 6.6ms/次，2s 一次 = 199ms/分钟，占常驻 CPU 约 24%。
    app.state::<Arc<crate::AppState>>().sessions.set_fast_poll(false);

    *wm.state.lock().unwrap() = PopoverState::Hidden;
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
    let tray_cx = tray_pos.x + (tray_size.width as i32) / 2;
    let tray_top = tray_pos.y;

    // 水平居中于图标
    let mut x = tray_cx - phys_w / 2;
    // 底边贴住托盘图标上沿（= 任务栏上沿）
    let mut y = tray_top - phys_h;

    // 夹到所在显示器 work_area 内（多显示器 / 贴边场景）
    if let Ok(Some(monitor)) = w.current_monitor() {
        let wa = monitor.work_area();
        let left = wa.position.x;
        let top = wa.position.y;
        let right = wa.position.x + wa.size.width as i32;
        let bottom = wa.position.y + wa.size.height as i32;

        // 托盘在任务栏上，work_area 通常不含任务栏 → 允许 y 略低于 bottom
        x = x.clamp(left, (right - phys_w).max(left));
        y = y.clamp(top, (bottom - 8).max(top));
    }

    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 把当前浮窗位置读回来（验收用：坐标证明）。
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
    use super::compute_anchored_position;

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
}