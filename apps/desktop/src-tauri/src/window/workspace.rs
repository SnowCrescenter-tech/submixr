//! 独立工作窗口（Workspace）的打开、最小化挂起、还原与隐藏控制。

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{Emitter, Manager};

use super::geometry::{clamp_window_to_work_area, compute_workspace_centered};
use super::popover::hide_popover;
use super::state::{PopoverState, WindowManager};
use super::webview_raf::{install_workspace_animation, resume_webview, suspend_webview};

/// 打开并激活独立工作窗口（`tab`: `"apps"` | `"devices"` | `"bluetooth"` | `"settings"`），按工作区安全界限居中防溢出。
pub fn open_workspace(app: &tauri::AppHandle, tab: &str) {
    let st = app.state::<Arc<crate::state::AppState>>();
    let wm = st.wm.clone();
    let Some(w) = app.get_webview_window("workspace") else {
        return;
    };
    install_workspace_animation(&w, &wm);

    let mut safe_route = WindowManager::normalize_workspace_route(tab);
    let safe_base = WindowManager::normalize_workspace_tab(&safe_route);
    let (exp_bt, exp_devices) = {
        let cfg = crate::runtime_util::lock_unpoison(&st.settings);
        (cfg.experimental_bt_sink, cfg.experimental_audio_devices)
    };
    if (safe_base == "bluetooth" && !exp_bt) || (safe_base == "devices" && !exp_devices) {
        safe_route = "apps".to_string();
    }
    wm.set_workspace_tab(&safe_route);

    let first_open = !wm.workspace_positioned.load(Ordering::SeqCst);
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
    super::dwm_backdrop::refresh_window_corners(&w);
    let _ = w.set_focus();
    resume_webview(&w);

    let _ = app.emit_to("workspace", "workspace-tab", safe_route.as_str());
    let js_route = serde_json::to_string(&safe_route).unwrap_or_else(|_| "\"apps\"".to_string());
    let _ = w.eval(format!(
        "window.__pendingWorkspaceTab={js_route};\
         if(window.__setWorkspaceTab){{window.__setWorkspaceTab({js_route});}}"
    ));

    wm.workspace_visible.store(true, Ordering::SeqCst);
    wm.notify_visibility();
    st.sessions.set_fast_poll(true);

    if wm.state() != PopoverState::Hidden {
        hide_popover(app);
    }
}

/// 隐藏独立工作窗口并挂起 WebView2 合成与动画。
pub fn hide_workspace(app: &tauri::AppHandle) {
    let st = app.state::<Arc<crate::state::AppState>>();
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

/// 工作窗最小化到任务栏时同步挂起 WebView2。
pub fn suspend_workspace_on_minimize(app: &tauri::AppHandle) {
    let st = app.state::<Arc<crate::state::AppState>>();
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
    let st = app.state::<Arc<crate::state::AppState>>();
    let wm = st.wm.clone();
    if wm.workspace_visible.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("workspace") {
        resume_webview(&w);
    }
    wm.notify_visibility();
    st.sessions.set_fast_poll(true);
}

/// 最小化独立工作窗口。
pub fn minimize_workspace(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("workspace") {
        let _ = w.minimize();
    }
}
