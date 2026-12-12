//! 美术级自定义系统托盘右键菜单窗口（`tray-menu`）的锚定弹出、失焦收起与动态贴合高度。

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager};

use crate::runtime_util::lock_unpoison;

use super::geometry::{
    compute_anchored_position, compute_fit_height, logical_size, work_area_and_scale,
    work_area_and_scale_for_point, TRAY_WORK_AREA_MARGIN_Y,
};
use super::popover::hide_popover;
use super::webview_raf::{resume_webview, suspend_webview};

const MENU_HEIGHT_MIN: f64 = 160.0;

/// 隐藏自定义托盘右键菜单并挂起其 WebView2 合成。
pub fn hide_tray_menu(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("tray-menu") else {
        wm.tray_menu_visible.store(false, Ordering::SeqCst);
        return;
    };
    suspend_webview(&w);
    let _ = w.hide();
    wm.tray_menu_visible.store(false, Ordering::SeqCst);
}

/// 右键菜单失焦自动收起（180ms 刚弹出防抖保护，防止点击任务栏瞬态抖动误关）。
pub fn handle_tray_menu_blur(app: &tauri::AppHandle) {
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    if !wm.tray_menu_visible.load(Ordering::SeqCst) {
        return;
    }
    if let Some(shown_at) = *lock_unpoison(&wm.last_tray_menu_show_at) {
        if shown_at.elapsed() < Duration::from_millis(180) {
            return;
        }
    }
    hide_tray_menu(app);
}

/// 锚定到托盘图标正上方并弹出自定义托盘右键菜单。
pub fn show_tray_menu(app: &tauri::AppHandle, tray_rect: &tauri::Rect) {
    hide_popover(app);

    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    let Some(w) = app.get_webview_window("tray-menu") else {
        return;
    };

    let init_scale = w.scale_factor().unwrap_or(1.0);
    let tray_pos = tray_rect.position.to_physical::<i32>(init_scale);
    let tray_size = tray_rect.size.to_physical::<u32>(init_scale);
    let tray_tuple = (
        tray_pos.x,
        tray_pos.y,
        tray_size.width as i32,
        tray_size.height as i32,
    );
    *lock_unpoison(&wm.last_tray_menu_rect) = Some(tray_tuple);
    *lock_unpoison(&wm.last_tray_menu_show_at) = Some(Instant::now());

    let (wa, scale) = work_area_and_scale_for_point(
        &w,
        tray_tuple.0 + tray_tuple.2 / 2,
        tray_tuple.1 + tray_tuple.3 / 2,
    );
    let (logical_w, cur_h) = logical_size(&w);
    let logical_h = compute_fit_height(cur_h, MENU_HEIGHT_MIN, wa, scale, TRAY_WORK_AREA_MARGIN_Y);
    if (cur_h - logical_h).abs() >= 1.0 {
        let _ = w.set_size(tauri::LogicalSize::new(logical_w, logical_h));
    }
    let phys_w = (logical_w * scale).round() as i32;
    let phys_h = (logical_h * scale).round() as i32;

    let (x, y) = compute_anchored_position(
        tray_tuple.0,
        tray_tuple.1,
        tray_tuple.2,
        phys_w,
        phys_h,
        wa,
    );
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));

    let _ = w.show();
    super::dwm_backdrop::refresh_window_corners(&w);
    let _ = w.set_focus();
    resume_webview(&w);
    wm.tray_menu_visible.store(true, Ordering::SeqCst);

    let _ = app.emit_to("tray-menu", "tray-menu-opened", ());
}

/// 前端测量菜单项总高后动态贴合窗口尺寸并保持贴底对齐托盘上方（不设固定像素上限，仅防超屏）。
pub fn set_tray_menu_height(app: &tauri::AppHandle, logical_h: f64) {
    let Some(w) = app.get_webview_window("tray-menu") else {
        return;
    };
    let wm = app.state::<Arc<crate::state::AppState>>().wm.clone();
    let cached = *lock_unpoison(&wm.last_tray_menu_rect);
    let (wa, scale) = match cached {
        Some((tx, ty, tw, th)) => work_area_and_scale_for_point(&w, tx + tw / 2, ty + th / 2),
        None => work_area_and_scale(&w),
    };
    let clamped = compute_fit_height(logical_h, MENU_HEIGHT_MIN, wa, scale, TRAY_WORK_AREA_MARGIN_Y);
    let (lw, cur_h) = logical_size(&w);
    if (cur_h - clamped).abs() < 1.0 {
        return;
    }
    let _ = w.set_size(tauri::LogicalSize::new(lw, clamped));
    super::dwm_backdrop::refresh_window_corners(&w);

    if let Some((tx, ty, tw, _th)) = cached {
        let pw = (lw * scale).round() as i32;
        let ph = (clamped * scale).round() as i32;
        let (x, y) = compute_anchored_position(tx, ty, tw, pw, ph, wa);
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
    }
}
