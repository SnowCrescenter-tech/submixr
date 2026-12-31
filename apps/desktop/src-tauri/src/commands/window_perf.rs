//! 窗口生命周期、性能探测与外观材质同步 IPC 命令。

use std::sync::Arc;

use tauri::Manager;

use crate::app_settings;
use crate::dto::PerfReport;
use crate::runtime_util::lock_unpoison;
use crate::session::MeterWindow;
use crate::state::AppState;
use crate::theme;
use crate::window::{self, PopoverState};

fn backdrop_kind_for_label(_label: &str) -> window::BackdropKind {
    window::BackdropKind::None
}

#[tauri::command]
pub fn get_perf(state: tauri::State<'_, Arc<AppState>>) -> PerfReport {
    let st = state.wm.state();
    PerfReport {
        cold_start_ms: state.wm.cold_start_ms(),
        warm_show_us: state.wm.warm_show_micros(),
        drawer_expanded: state.wm.is_expanded(),
        popover_state: match st {
            PopoverState::Hidden => "hidden",
            PopoverState::VisibleCollapsed => "collapsed",
            PopoverState::VisibleExpanded => "expanded",
        },
        telemetry: state.telemetry.stats(),
        onboarding_ms: state.onboarding.elapsed_ms(),
        onboarding_done: state.onboarding.completed(),
        onboarding_step: state.onboarding.step(),
    }
}

#[tauri::command]
pub async fn poll_meter(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    fresh: Option<bool>,
) -> Result<tauri::ipc::Response, ()> {
    let frame = match MeterWindow::from_label(window.label()) {
        Some(reader) => {
            state
                .telemetry
                .poll(&state.sessions, &state.wm, reader, fresh.unwrap_or(false))
                .await
        }
        None => None,
    };
    Ok(tauri::ipc::Response::new(frame.unwrap_or_default()))
}

#[tauri::command]
pub async fn stream_meter(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    frames: tauri::ipc::Channel<tauri::ipc::Response>,
    sources: Option<crate::ipc::MeterSources>,
) -> Result<(), ()> {
    let reader = MeterWindow::from_label(window.label()).ok_or(())?;
    state
        .telemetry
        .stream(
            &state.sessions,
            &state.wm,
            reader,
            frames,
            sources.unwrap_or_default(),
        )
        .await;
    Ok(())
}

#[tauri::command]
pub fn update_meter_stream(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    id: u32,
    active: bool,
    idle: bool,
) {
    if let Some(reader) = MeterWindow::from_label(window.label()) {
        state.telemetry.update_stream(reader, id, active, idle);
    }
}

#[tauri::command]
pub fn hide_popover(app: tauri::AppHandle) {
    window::hide_popover(&app);
}

#[tauri::command]
pub fn hide_tray_menu(app: tauri::AppHandle) {
    window::hide_tray_menu(&app);
}

#[tauri::command]
pub fn set_tray_menu_height(app: tauri::AppHandle, height: f64) {
    window::set_tray_menu_height(&app, height);
}

#[tauri::command]
pub fn tray_menu_action(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    action: String,
) {
    window::hide_tray_menu(&app);
    match action.as_str() {
        "show" => {
            window::anchor_to_last_or_bottom_right(&app);
            window::show_popover(&app);
            crate::tray::sync_tray_icon(&app);
        }
        "apps" => {
            window::open_workspace(&app, "apps");
            crate::tray::sync_tray_icon(&app);
        }
        "devices" => {
            let target = if lock_unpoison(&state.settings).experimental_audio_devices {
                "devices"
            } else {
                "apps"
            };
            window::open_workspace(&app, target);
            crate::tray::sync_tray_icon(&app);
        }
        "bluetooth" => {
            let target = if lock_unpoison(&state.settings).experimental_bt_sink {
                "bluetooth"
            } else {
                "apps"
            };
            window::open_workspace(&app, target);
            crate::tray::sync_tray_icon(&app);
        }
        "settings" => {
            window::open_workspace(&app, "settings");
            crate::tray::sync_tray_icon(&app);
        }
        "hide" => {
            window::hide_popover(&app);
            window::hide_workspace(&app);
        }
        "quit" => {
            state.wireless_battery.shutdown();
            state.bt_sink.shutdown();
            state.mirror_engine.stop();
            crate::routing_coordinator::stop_virtual_audio(&state);
            app.exit(0);
        }
        _ => {}
    }
}

#[tauri::command]
pub fn open_workspace(app: tauri::AppHandle, tab: Option<String>) -> bool {
    let tab = tab.as_deref().unwrap_or("apps");
    crate::debug_log::debug("ui", format!("打开独立工作区窗口（tab={tab}）"));
    window::open_workspace(&app, tab);
    true
}

#[tauri::command]
pub fn get_workspace_tab(state: tauri::State<'_, Arc<AppState>>) -> String {
    state.wm.workspace_tab()
}

#[tauri::command]
pub fn close_workspace(app: tauri::AppHandle) {
    window::hide_workspace(&app);
}

#[tauri::command]
pub fn minimize_workspace(app: tauri::AppHandle) {
    window::minimize_workspace(&app);
}

#[tauri::command]
pub fn set_popover_height(app: tauri::AppHandle, height: f64) {
    window::set_popover_height(&app, height);
}

#[tauri::command]
pub fn set_meter_focus(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    output_id: Option<String>,
    input_id: Option<String>,
) {
    if let Some(reader) = MeterWindow::from_label(window.label()) {
        state.sessions.set_meter_focus(reader, output_id, input_id);
    }
}

#[tauri::command]
pub fn toggle_drawer(app: tauri::AppHandle) -> bool {
    window::toggle_drawer(&app)
}

#[tauri::command]
pub fn get_system_theme() -> &'static str {
    if theme::apps_use_light_theme() {
        "light"
    } else {
        "dark"
    }
}

#[tauri::command]
pub fn get_window_frame_info(window: tauri::WebviewWindow) -> window::WindowFrameInfoDto {
    window::current_frame_info(backdrop_kind_for_label(window.label()))
}

#[tauri::command]
pub fn sync_window_backdrop(
    app: tauri::AppHandle,
    theme: String,
) -> Result<window::WindowFrameInfoDto, String> {
    let is_dark = !theme.eq_ignore_ascii_case("light");
    let mut last_info = window::current_frame_info(window::BackdropKind::None);
    for label in ["popover", "workspace", "tray-menu"] {
        if let Some(w) = app.get_webview_window(label) {
            last_info = window::apply_window_backdrop(&w, backdrop_kind_for_label(label), is_dark);
        }
    }
    Ok(last_info)
}

#[tauri::command]
pub fn set_glass_opacity(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    opacity: f32,
) -> Result<app_settings::AppSettings, String> {
    use tauri::Emitter;
    let snapshot = {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.glass_opacity = opacity;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        cfg.clone()
    };
    crate::debug_log::debug(
        "ui",
        format!("毛玻璃透明度调整为 {:.2}", snapshot.glass_opacity),
    );
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

#[tauri::command]
pub fn report_diag(
    kind: String,
    frames_delta: i64,
    run: bool,
    anim: bool,
    note: Option<String>,
) {
    let note = note.filter(|s| !s.is_empty());
    match note {
        Some(n) => eprintln!(
            "[diag:{kind}] 2s 内新增帧={frames_delta} __run={run} 循环已安装={anim} | {n}"
        ),
        None => eprintln!(
            "[diag:{kind}] 2s 内新增帧={frames_delta} __run={run} 循环已安装={anim}"
        ),
    }
}

#[tauri::command]
pub fn report_first_frame(ms: u64, state: tauri::State<'_, Arc<AppState>>) {
    state.wm.set_cold_start_ms(ms);
    eprintln!("[page] first frame {ms}ms");
}
