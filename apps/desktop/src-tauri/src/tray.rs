//! 系统托盘构建、四态运行图标解码与状态/主题去重刷新。

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager,
};

use crate::art_tokens;
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::theme;
use crate::window::{self, PopoverState};

/// 从 `art_tokens` 按运行态与任务栏主题解码托盘图标。
fn load_tray_icon_for(
    state: art_tokens::TrayState,
    theme: art_tokens::TaskbarTheme,
) -> tauri::image::Image<'static> {
    let Some(asset) = art_tokens::TrayAsset::for_state_theme(state, theme) else {
        eprintln!("[tray] 资产表为空，退回纯色占位");
        return solid_placeholder();
    };

    match tauri::image::Image::from_bytes(asset.png) {
        Ok(img) => {
            let (w, h) = (img.width(), img.height());
            let rgba = img.rgba();
            let non_transparent = rgba.chunks_exact(4).filter(|p| p[3] > 10).count();
            let mut sum: u64 = 0;
            for p in rgba.chunks_exact(4) {
                if p[3] > 10 {
                    sum = sum.wrapping_add(p[0] as u64 * 3 + p[1] as u64 * 5 + p[2] as u64 * 7);
                }
            }
            eprintln!(
                "[tray] 已加载谐波托盘图标（state={:?}，主题={:?}，请求尺寸={}px，实际 {}x{}，非透明像素 {}，指纹 {:016X}）",
                state,
                theme,
                art_tokens::TraySize::preferred().px(),
                w,
                h,
                non_transparent,
                sum
            );
            img
        }
        Err(e) => {
            eprintln!("[tray] 图标解码失败（{e:?}），退回纯色占位");
            solid_placeholder()
        }
    }
}

/// 启动初期构建默认托盘图标（待机态）。
pub fn make_icon() -> tauri::image::Image<'static> {
    let theme = art_tokens::TaskbarTheme::from_system_uses_light(theme::system_uses_light_theme());
    load_tray_icon_for(art_tokens::TrayState::Idle, theme)
}

/// 图标解码失败时的纯色兜底（Ocean Blue 品牌主蓝 #007AFF）。
fn solid_placeholder() -> tauri::image::Image<'static> {
    const S: u32 = 32;
    let mut rgba = vec![0u8; (S * S * 4) as usize];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = 0;
        px[1] = 122;
        px[2] = 255;
        px[3] = 255;
    }
    tauri::image::Image::new_owned(rgba, S, S)
}

/// 计算托盘四态运行优先级：Heal > Muted > Active > Idle。
fn compute_tray_state(state: &Arc<AppState>) -> art_tokens::TrayState {
    let virt_degraded = state
        .virt_audio
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|v| v.status()))
        .is_some_and(|s| s.is_failure());
    let (limit, active_cables) = state
        .app_routes
        .lock()
        .map(|m| (m.cable_limit(), m.active_cable_count()))
        .unwrap_or((4, 0));
    let matrix = state.matrix_engine.status(limit, active_cables);
    let matrix_failed = matrix.outputs.iter().any(|o| o.state == "failed");
    let eng = state.audio_engine.status();
    if virt_degraded || matrix_failed || eng.failed_branches > 0 {
        return art_tokens::TrayState::Heal;
    }
    if state.default_out_muted.load(Ordering::SeqCst) {
        return art_tokens::TrayState::Muted;
    }
    let has_active_outputs = matrix.running && !matrix.outputs.is_empty();
    if has_active_outputs || (eng.running && eng.ready_branches >= 2) {
        return art_tokens::TrayState::Active;
    }
    art_tokens::TrayState::Idle
}

/// 仅在非高频节点按需刷新系统托盘图标与提示，带 `(TrayState, TaskbarTheme)` 去重缓存。
pub fn sync_tray_icon(app: &tauri::AppHandle) {
    let st = app.state::<Arc<AppState>>();
    let next_state = compute_tray_state(&st);
    let next_theme =
        art_tokens::TaskbarTheme::from_system_uses_light(theme::system_uses_light_theme());
    let bt_enabled = lock_unpoison(&st.settings).experimental_bt_sink;
    let bt_snap = st.bt_sink.snapshot();
    let tip: String = match next_state {
        art_tokens::TrayState::Heal => "Submixr - 连接异常恢复中".to_string(),
        art_tokens::TrayState::Muted => "Submixr - 已静音".to_string(),
        art_tokens::TrayState::Active => {
            if bt_enabled && bt_snap.overall_state == "streaming" {
                let dev = bt_snap
                    .connected_device_name
                    .as_deref()
                    .unwrap_or("蓝牙设备");
                format!("Submixr - 多路同播中 · 蓝牙：{dev}")
            } else {
                "Submixr - 多路同播中".to_string()
            }
        }
        art_tokens::TrayState::Idle => {
            if bt_enabled && bt_snap.overall_state == "streaming" {
                let dev = bt_snap
                    .connected_device_name
                    .as_deref()
                    .unwrap_or("蓝牙设备");
                format!("Submixr - 蓝牙播放中（{dev}）")
            } else if bt_enabled && bt_snap.active {
                "Submixr - 蓝牙接收待命".to_string()
            } else {
                "Submixr - 待机".to_string()
            }
        }
    };

    let icon_changed;
    let tip_changed;
    {
        let mut cache = lock_unpoison(&st.tray_cache);
        match cache.as_ref() {
            Some((prev_s, prev_t, prev_tip)) => {
                icon_changed = *prev_s != next_state || *prev_t != next_theme;
                tip_changed = prev_tip != &tip;
                if !icon_changed && !tip_changed {
                    return;
                }
            }
            None => {
                icon_changed = true;
                tip_changed = true;
            }
        }
        *cache = Some((next_state, next_theme, tip.clone()));
    }

    let img = if icon_changed {
        Some(load_tray_icon_for(next_state, next_theme))
    } else {
        None
    };

    if let Ok(guard) = st.tray_icon.lock() {
        if let Some(tray) = guard.as_ref() {
            if let Some(i) = img {
                let _ = tray.set_icon(Some(i));
            }
            if tip_changed {
                let _ = tray.set_tooltip(Some(tip.as_str()));
            }
            return;
        }
    }
    if let Some(tray) = app.tray_by_id("main") {
        if let Some(i) = img {
            let _ = tray.set_icon(Some(i));
        }
        if tip_changed {
            let _ = tray.set_tooltip(Some(tip.as_str()));
        }
    }
}

/// 构建系统托盘右键菜单（根据实验性功能开关按需包含“设备管理”与“蓝牙接收”）。
fn build_tray_menu(
    app: &tauri::AppHandle,
    show_bluetooth: bool,
    show_audio_devices: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    let show_i = MenuItem::with_id(app, "show", "显示音量面板", true, None::<&str>)?;
    let apps_i = MenuItem::with_id(app, "apps", "多媒体控制", true, None::<&str>)?;
    let devices_i = MenuItem::with_id(app, "devices", "音频设备管理", true, None::<&str>)?;
    let bt_i = MenuItem::with_id(app, "bluetooth", "蓝牙接收", true, None::<&str>)?;
    let settings_i = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
    let hidden_i = MenuItem::with_id(app, "hide", "隐藏全部窗口", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&show_i, &apps_i];
    if show_audio_devices {
        items.push(&devices_i);
    }
    if show_bluetooth {
        items.push(&bt_i);
    }
    items.push(&settings_i);
    items.push(&hidden_i);
    items.push(&sep);
    items.push(&quit_i);
    Menu::with_items(app, &items)
}

/// 根据设置中“实验性功能”开关动态刷新托盘右键菜单项。
pub fn sync_tray_menu(app: &tauri::AppHandle) {
    let st = app.state::<Arc<AppState>>();
    let (show_bluetooth, show_audio_devices) = {
        let cfg = lock_unpoison(&st.settings);
        (cfg.experimental_bt_sink, cfg.experimental_audio_devices)
    };
    let Ok(menu) = build_tray_menu(app, show_bluetooth, show_audio_devices) else {
        return;
    };
    if let Ok(guard) = st.tray_icon.lock() {
        if let Some(tray) = guard.as_ref() {
            let _ = tray.set_menu(Some(menu));
            return;
        }
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_menu(Some(menu));
    }
}

/// 注册系统托盘菜单、左键弹出锚定事件并保存句柄到 `AppState`。
pub fn install_tray(app: &tauri::App) -> tauri::Result<()> {
    let (show_bluetooth, show_audio_devices) = {
        let st = app.state::<Arc<AppState>>();
        let cfg = lock_unpoison(&st.settings);
        (cfg.experimental_bt_sink, cfg.experimental_audio_devices)
    };
    let menu = build_tray_menu(&app.handle().clone(), show_bluetooth, show_audio_devices)?;

    let tray = TrayIconBuilder::with_id("main")
        .icon(make_icon())
        .tooltip("Submixr")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "show" => {
                window::anchor_to_last_or_bottom_right(app);
                window::show_popover(app);
                sync_tray_icon(app);
            }
            "apps" => {
                window::open_workspace(app, "apps");
                sync_tray_icon(app);
            }
            "devices" => {
                let st = app.state::<Arc<AppState>>();
                let target = if lock_unpoison(&st.settings).experimental_audio_devices {
                    "devices"
                } else {
                    "apps"
                };
                window::open_workspace(app, target);
                sync_tray_icon(app);
            }
            "bluetooth" => {
                let st = app.state::<Arc<AppState>>();
                let target = if lock_unpoison(&st.settings).experimental_bt_sink {
                    "bluetooth"
                } else {
                    "apps"
                };
                window::open_workspace(app, target);
                sync_tray_icon(app);
            }
            "settings" => {
                window::open_workspace(app, "settings");
                sync_tray_icon(app);
            }
            "hide" => {
                window::hide_popover(app);
                window::hide_workspace(app);
            }
            "quit" => {
                let st = app.state::<Arc<AppState>>();
                st.wireless_battery.shutdown();
                st.bt_sink.shutdown();
                if let Ok(g) = st.virt_audio.lock() {
                    if let Some(sub) = g.as_ref() {
                        sub.detach_all_on_exit();
                    }
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                let app = tray.app_handle();
                let st = app.state::<Arc<AppState>>();
                match st.wm.state() {
                    PopoverState::Hidden => {
                        if st.wm.should_ignore_tray_reopen() {
                            return;
                        }
                        window::anchor_to_tray(app, &rect);
                        window::show_popover(app);
                        sync_tray_icon(app);
                        if let Some(w) = app.get_webview_window("popover") {
                            if let Some((x, y, s)) = window::current_position(&w) {
                                let tp = rect.position.to_physical::<i32>(s);
                                let ts = rect.size.to_physical::<u32>(s);
                                eprintln!(
                                    "[anchor] 托盘矩形=({}, {}) {}x{} -> 浮窗=({}, {}) @{s}x",
                                    tp.x, tp.y, ts.width, ts.height, x, y
                                );
                            }
                        }
                    }
                    _ => window::hide_popover(app),
                }
            }
        })
        .build(app)?;

    if let Ok(mut guard) = app.state::<Arc<AppState>>().tray_icon.lock() {
        *guard = Some(tray);
    }
    sync_tray_icon(&app.handle().clone());
    Ok(())
}
