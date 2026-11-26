//! 托盘浮窗（Popover）显示/隐藏、失焦自动收起、抽屉展开及托盘矩形锚定。

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::Manager;

use crate::runtime_util::lock_unpoison;

use super::geometry::{compute_anchored_position, compute_expanded_position, logical_size, work_area_tuple};
use super::state::{
    PopoverState, EXPANDED_WIDTH, EXPAND_DURATION_MS, HEIGHT_MAX, HEIGHT_MIN, POPOVER_WIDTH,
};
use super::webview_raf::{resume_webview, suspend_webview};

/// 隐藏浮窗，挂起 WebView2 并视情况将后台会话降频。
pub fn hide_popover(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };

    suspend_webview(&w);
    let _ = w.hide();

    *lock_unpoison(&wm.state) = PopoverState::Hidden;

    if !wm.any_visible() {
        app.state::<Arc<crate::state::AppState>>().sessions.set_fast_poll(false);
    }
}

/// 托盘失焦自动收起（带 200ms 刚弹出防抖保护与自动化禁用开关）。
pub fn handle_popover_blur(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    if !wm.auto_hide_on_blur.load(Ordering::Acquire) || wm.state() == PopoverState::Hidden {
        return;
    }
    if let Some(shown_at) = *lock_unpoison(&wm.last_popover_show_at) {
        if shown_at.elapsed() < Duration::from_millis(200) {
            return;
        }
    }
    *lock_unpoison(&wm.last_blur_hide_at) = Some(Instant::now());
    hide_popover(app);
}

/// 显示浮窗（热窗路径），返回 `show()` 调用耗时。
pub fn show_popover(app: &tauri::AppHandle) -> Duration {
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return Duration::ZERO;
    };

    *lock_unpoison(&wm.last_popover_show_at) = Some(Instant::now());

    let t0 = Instant::now();
    let _ = w.show();
    super::dwm_backdrop::refresh_window_corners(&w);
    let _ = w.set_focus();
    let elapsed = t0.elapsed();

    resume_webview(&w);

    app.state::<Arc<crate::state::AppState>>().sessions.set_fast_poll(true);

    *lock_unpoison(&wm.state) = if wm.is_expanded() {
        PopoverState::VisibleExpanded
    } else {
        PopoverState::VisibleCollapsed
    };
    wm.notify_visibility();

    wm.warm_show_micros
        .store(elapsed.as_micros() as u64, Ordering::SeqCst);
    elapsed
}

/// 切换抽屉宽度（380px <-> 720px），单次设定目标宽度并让前端 CSS transition 承担视觉过渡。
pub fn toggle_drawer(app: &tauri::AppHandle) -> bool {
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("popover") else {
        return false;
    };

    let next = !wm.is_expanded();
    wm.expanded.store(next, Ordering::SeqCst);

    let target = if next { EXPANDED_WIDTH } else { POPOVER_WIDTH };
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

    let _ = EXPAND_DURATION_MS;
    if (cur_lw - target).abs() >= 0.5 {
        let _ = w.set_size(tauri::LogicalSize::new(target, cur_lh));
    }

    if wm.state() != PopoverState::Hidden {
        *lock_unpoison(&wm.state) = if next {
            PopoverState::VisibleExpanded
        } else {
            PopoverState::VisibleCollapsed
        };
    }
    next
}

/// 按活跃应用数自适应浮窗高度（240–560px）。
pub fn set_content_height(w: &tauri::WebviewWindow, active_count: usize) {
    let h = (130.0 + active_count as f64 * 64.0 + 48.0).clamp(HEIGHT_MIN, HEIGHT_MAX);
    let (width, _) = logical_size(w);
    let _ = w.set_size(tauri::LogicalSize::new(width, h));
}

/// 把浮窗锚定到托盘图标正上方，并记录矩形供后续重调高度时维持底部对齐。
pub fn anchor_to_tray(app: &tauri::AppHandle, tray_rect: &tauri::Rect) {
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };

    let scale = w.scale_factor().unwrap_or(1.0);
    let (logical_w, logical_h) = logical_size(&w);
    let phys_w = (logical_w * scale).round() as i32;
    let phys_h = (logical_h * scale).round() as i32;

    let tray_pos = tray_rect.position.to_physical::<i32>(scale);
    let tray_size = tray_rect.size.to_physical::<u32>(scale);
    let tray_tuple = (
        tray_pos.x,
        tray_pos.y,
        tray_size.width as i32,
        tray_size.height as i32,
    );
    *lock_unpoison(&app.state::<Arc<crate::state::AppState>>().wm.last_tray_rect) = Some(tray_tuple);

    let wa = work_area_tuple(&w);
    let (x, y) = compute_anchored_position(
        tray_tuple.0,
        tray_tuple.1,
        tray_tuple.2,
        phys_w,
        phys_h,
        wa,
    );
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 动态调整托盘浮窗高度（变化 >= 1px 时同步刷新托盘锚定位置）。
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

    let cached_rect = *lock_unpoison(&app.state::<Arc<crate::state::AppState>>().wm.last_tray_rect);
    if let Some((tx, ty, tw, _th)) = cached_rect {
        let pw = (lw * scale).round() as i32;
        let ph = (clamped_h * scale).round() as i32;
        let (x, y) = compute_anchored_position(tx, ty, tw, pw, ph, wa);
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

/// 优先按最近记忆的托盘矩形定位，否则贴齐当前工作区右下角。
pub fn anchor_to_last_or_bottom_right(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };
    let cached_rect = *lock_unpoison(&app.state::<Arc<crate::state::AppState>>().wm.last_tray_rect);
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
