//! 桌面端 Tauri 运行时启动编排、全局状态装配、后台工作线程与窗口事件分发。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager, RunEvent, WindowEvent};

use crate::commands::{
    bluetooth_sink as cmd_bt_sink, dsp_profiles, legacy_routing, onboarding, routing,
    settings_ops, system_audio as cmd_sysaudio, window_perf,
};
use crate::routing_coordinator::{
    apply_dsp_to_engine, reconcile_routes_inner, spawn_route_watcher,
    spawn_virtual_audio_subsystem,
};
use crate::runtime_util::lock_unpoison;
use crate::state::{AppState, DspSettings, Onboarding};
use crate::{
    app_icon, app_routing, app_settings, audio_engine, bluetooth_sink, cli_auto, debug_log,
    hotkeys, ipc, matrix_engine, mirror_engine, router::Router, rule_runtime, session, storage,
    system_audio, system_startup, theme, tray, ui_audit, window, wireless_battery,
};

struct LaunchOptions {
    verbose: bool,
    open_on_launch: Option<&'static str>,
    auto_mode: Option<String>,
    skip_warmup: bool,
    no_session: bool,
    no_telemetry: bool,
    no_audio: bool,
    no_rules: bool,
    ui_audit_cfg: Option<ui_audit::UiAuditConfig>,
    profile_path: PathBuf,
}

impl LaunchOptions {
    fn parse(args: &[String]) -> Self {
        let open_on_launch = if args.iter().any(|a| a == "--open-settings") {
            Some("settings")
        } else if args.iter().any(|a| a == "--open-devices") {
            Some("devices")
        } else if args.iter().any(|a| a == "--open-bluetooth") {
            Some("bluetooth")
        } else if args.iter().any(|a| a == "--open-apps") {
            Some("apps")
        } else {
            None
        };
        let auto_mode = args
            .iter()
            .position(|a| a == "--auto")
            .and_then(|i| args.get(i + 1))
            .cloned();
        let profile_path = args
            .iter()
            .position(|a| a == "--profile")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from)
            .unwrap_or_else(|| storage::config_dir().join("active_profile.submixr.json"));

        Self {
            verbose: args.iter().any(|a| a == "--verbose"),
            open_on_launch,
            auto_mode,
            skip_warmup: args.iter().any(|a| a == "--no-warmup"),
            no_session: args.iter().any(|a| a == "--no-session"),
            no_telemetry: args.iter().any(|a| a == "--no-telemetry"),
            no_audio: args.iter().any(|a| a == "--no-audio-data"),
            no_rules: args.iter().any(|a| a == "--no-rules"),
            ui_audit_cfg: ui_audit::UiAuditConfig::from_args(args),
            profile_path,
        }
    }
}

/// 启动并运行 Submixr 桌面端主事件循环。
pub fn run(args: Vec<String>) {
    let opts = LaunchOptions::parse(&args);
    let wm = Arc::new(window::WindowManager::new());
    let router = Arc::new(Router::new());
    let telemetry = Arc::new(ipc::Telemetry::new());
    let sessions = session::spawn();

    if !opts.no_telemetry {
        ipc::spawn_pusher(telemetry.clone(), wm.clone(), sessions.clone());
    }
    if opts.no_session {
        eprintln!("[probe] --no-session：会话线程已禁用");
    }

    let process_start = Instant::now();
    let rule_runtime = init_rule_runtime(&opts, &sessions);
    let rule_stop = Arc::new(AtomicBool::new(false));
    let _rule_thread = if opts.no_session || opts.no_rules {
        eprintln!("[rules] 规则引擎已禁用（--no-session 或 --no-rules）");
        None
    } else {
        Some(rule_runtime::spawn_runtime(
            Arc::clone(&rule_runtime),
            sessions.clone(),
            Arc::clone(&rule_stop),
        ))
    };

    let loaded_settings = app_settings::load_settings();
    sessions.set_blacklist(&loaded_settings.blacklisted_apps);
    debug_log::init_from_settings(
        loaded_settings.debug_logging,
        &loaded_settings.debug_log_level,
    );
    log_boot_banner(&loaded_settings);

    let initial_cable_limit = loaded_settings.virtual_cable_count;
    let initial_buffer_ms = loaded_settings.buffer_ms();
    let initial_onboarding_done = loaded_settings.onboarding_completed;
    let initial_mic_hotkey = loaded_settings.hotkey_mic_mute.clone();
    let initial_out_hotkey = loaded_settings.hotkey_out_mute.clone();
    let initial_dsp = DspSettings::from_app_settings(&loaded_settings);
    let loaded_routes =
        app_routing::AppRouteManager::load_from(&app_routing::routes_path(), initial_cable_limit);

    let initial_experimental_bt = loaded_settings.experimental_bt_sink;
    let initial_bt_enabled = loaded_settings.bt_sink_enabled;
    let initial_bt_auto_discover = loaded_settings.bt_sink_auto_discover;
    let initial_bt_auto_reconnect = loaded_settings.bt_sink_auto_reconnect;
    let initial_bt_last_id = loaded_settings.bt_sink_last_device_id.clone();

    let app_state = Arc::new(AppState {
        wm: wm.clone(),
        router,
        sessions,
        telemetry,
        onboarding: Arc::new(Onboarding::new_with_completed(initial_onboarding_done)),
        device_cache: Mutex::new(Vec::new()),
        route_memory: Mutex::new(Vec::new()),
        dsp: Mutex::new(initial_dsp),
        virt_audio: Mutex::new(None),
        bt_sink: Arc::new(bluetooth_sink::BluetoothSinkManager::new()),
        wireless_battery: Arc::new(wireless_battery::WirelessBatteryManager::new()),
        audio_engine: Arc::new(audio_engine::AudioEngine::new()),
        matrix_engine: Arc::new(matrix_engine::MatrixEngine::new(initial_buffer_ms)),
        mirror_engine: Arc::new(mirror_engine::MirrorEngine::new(initial_buffer_ms)),
        app_routes: Mutex::new(loaded_routes),
        settings: Mutex::new(loaded_settings),
        icon_cache: app_icon::IconCache::new(),
        last_applied_bindings: Mutex::new(HashMap::new()),
        default_render_cache: Mutex::new(None),
        default_out_muted: AtomicBool::new(false),
        tray_icon: Mutex::new(None),
        tray_cache: Mutex::new(None),
        hotkey_mgr: hotkeys::HotkeyManager::new(),
        reconcile_lock: Mutex::new(()),
    });

    let no_audio = opts.no_audio;
    let skip_warmup = opts.skip_warmup;
    let open_on_launch = opts.open_on_launch;
    let verbose = opts.verbose;
    let auto_mode = opts.auto_mode.clone();
    let ui_audit_cfg = opts.ui_audit_cfg.clone();

    build_tauri_builder()
        .manage(app_state)
        .setup(move |app| {
            let handle = app.handle().clone();
            {
                let st_hk = app.state::<Arc<AppState>>();
                st_hk
                    .hotkey_mgr
                    .start(handle.clone(), &initial_mic_hotkey, &initial_out_hotkey);
            }

            if let Some(def_out) = system_audio::get_default_render() {
                if let Ok(muted) = system_audio::get_endpoint_mute(&def_out) {
                    app.state::<Arc<AppState>>()
                        .default_out_muted
                        .store(muted, Ordering::SeqCst);
                }
            }

            tray::install_tray(app)?;
            tray::sync_tray_icon(&handle);
            {
                let h_bt = handle.clone();
                let st_bt = app.state::<Arc<AppState>>();
                let st_bt_cb = Arc::clone(&st_bt);
                st_bt.bt_sink.set_change_listener(Arc::new(move |snap| {
                    // 手机端主动连接时同样持久化最近连接设备 ID，保障下次启动自动重连与偏好切换不回退旧设备
                    if let Some(conn_id) = snap.connected_device_id.as_deref().filter(|s| !s.is_empty()) {
                        let need_save = {
                            let mut cfg = lock_unpoison(&st_bt_cb.settings);
                            if cfg.bt_sink_last_device_id != conn_id {
                                cfg.bt_sink_last_device_id = conn_id.to_string();
                                cfg.sanitize();
                                Some(cfg.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(cfg_to_save) = need_save {
                            let h_save = h_bt.clone();
                            std::thread::Builder::new()
                                .name("submixr-bt-save-last".into())
                                .spawn(move || {
                                    let _ = app_settings::save_settings_to(
                                        &app_settings::settings_path(),
                                        &cfg_to_save,
                                    );
                                    let _ = h_save.emit("settings-updated", ());
                                })
                                .ok();
                        }
                    }
                    let _ = h_bt.emit("bt-sink-updated", snap);
                    tray::sync_tray_icon(&h_bt);
                }));
                if initial_experimental_bt && initial_bt_enabled && !no_audio {
                    let bt_mgr = Arc::clone(&st_bt.bt_sink);
                    let last_id = initial_bt_last_id.clone();
                    std::thread::Builder::new()
                        .name("submixr-bt-autostart".into())
                        .spawn(move || {
                            if let Err(e) = bt_mgr.activate(
                                initial_bt_auto_discover,
                                initial_bt_auto_reconnect,
                                last_id,
                            ) {
                                debug_log::warn(
                                    "bt",
                                    format!("启动时自动激活蓝牙接收失败：{e}"),
                                );
                            }
                        })
                        .ok();
                }
            }
            init_windows(app, &wm);
            start_audio_pipeline(&handle, no_audio);

            if skip_warmup {
                if let Some(tab) = open_on_launch {
                    window::open_workspace(&handle, tab);
                }
                return Ok(());
            }

            spawn_warmup(handle.clone(), wm.clone(), open_on_launch, verbose, process_start);

            if let Some(mode) = auto_mode {
                let h3 = handle.clone();
                std::thread::spawn(move || cli_auto::auto_run(&h3, &mode, verbose));
            }

            if let Some(cfg) = ui_audit_cfg {
                spawn_ui_audit(handle, cfg);
            }

            Ok(())
        })
        .build({
            let mut ctx = tauri::generate_context!();
            let win10_rounded =
                window::needs_software_rounded_window(window::windows_build_number());
            if win10_rounded {
                for win_cfg in &mut ctx.config_mut().app.windows {
                    win_cfg.transparent = true;
                }
            }
            ctx
        })
        .expect("Tauri 启动失败")
        .run(handle_run_event);
}

fn init_rule_runtime(
    opts: &LaunchOptions,
    sessions: &session::SessionHandle,
) -> Arc<rule_runtime::RuleRuntime> {
    let runtime = Arc::new(
        match rule_runtime::RuleRuntime::load_from_profile(&opts.profile_path) {
            Ok(rt) => {
                eprintln!(
                    "[rules] 配方：{} → {} 条规则",
                    opts.profile_path.display(),
                    rt.rule_count()
                );
                rt
            }
            Err(e) => {
                eprintln!("[rules] 配方加载失败（{e}），以空规则启动");
                rule_runtime::RuleRuntime::new(Vec::new())
            }
        },
    );

    if !opts.no_session && !opts.no_rules {
        if let Some(rec) = Arc::clone(&runtime).recover_from_crash(sessions) {
            eprintln!(
                "[rules] ✅ 已从上次异常退出恢复（触发者 {}，{} 个会话）",
                rec.triggered_by,
                rec.original_volumes.len()
            );
        }
    }
    runtime
}

fn log_boot_banner(cfg: &app_settings::AppSettings) {
    let frame = window::current_frame_info(window::BackdropKind::None);
    let exe_s = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".into());
    let elevated = system_startup::is_process_elevated();
    debug_log::info(
        "boot",
        format!(
            "Submixr v{} 启动 | os_build={} | elevated={} | exe={} | buffer={}ms | max_cables={} | log_enabled={} | log_level={}",
            env!("CARGO_PKG_VERSION"),
            frame.os_build,
            elevated,
            exe_s,
            cfg.buffer_ms(),
            cfg.virtual_cable_count,
            cfg.debug_logging,
            cfg.debug_log_level
        ),
    );
}

fn init_windows(app: &tauri::App, wm: &Arc<window::WindowManager>) {
    let initial_is_dark = !theme::apps_use_light_theme();
    if let Some(w) = app.get_webview_window("popover") {
        window::lock_resizable(&w);
        window::install_frameless_chrome_guard(&w, window::WindowRole::Popover);
        window::install_animation(&w, wm);
        let _ = window::apply_window_backdrop(&w, window::BackdropKind::None, initial_is_dark);
    }
    if let Some(w) = app.get_webview_window("workspace") {
        window::install_frameless_chrome_guard(&w, window::WindowRole::Workspace);
        window::install_workspace_animation(&w, wm);
        let _ = window::apply_window_backdrop(&w, window::BackdropKind::None, initial_is_dark);
    }
    if let Some(w) = app.get_webview_window("tray-menu") {
        window::lock_resizable(&w);
        window::install_frameless_chrome_guard(&w, window::WindowRole::Popover);
        let _ = window::apply_window_backdrop(&w, window::BackdropKind::None, initial_is_dark);
    }
}

fn start_audio_pipeline(handle: &tauri::AppHandle, no_audio: bool) {
    let st: Arc<AppState> = Arc::clone(&handle.state::<Arc<AppState>>());
    let subsystem = spawn_virtual_audio_subsystem(handle, &st);
    let status = subsystem.status();
    eprintln!("[virt] 启动结果：{status:?}");
    if !status.is_available() {
        eprintln!("[virt] {}", status.user_message());
    }
    if let Ok(mut g) = st.virt_audio.lock() {
        *g = Some(subsystem);
    }

    reconcile_routes_inner(&st, true);
    let engine_ev = Arc::clone(&st.audio_engine);
    engine_ev.start_device_events();

    if no_audio {
        eprintln!("[audio] --no-audio-data：数据面已禁用（因素分解用）");
        return;
    }

    spawn_route_watcher(handle, &st);
    spawn_audio_boot(handle.clone(), st);
}

fn spawn_audio_boot(handle_boot: tauri::AppHandle, st: Arc<AppState>) {
    std::thread::Builder::new()
        .name("submixr-audio-boot".into())
        .spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            let registry = {
                let st2 = Arc::clone(&st);
                loop {
                    let (status, reg) = {
                        let guard = lock_unpoison(&st2.virt_audio);
                        match guard.as_ref() {
                            Some(s) => (Some(s.status()), s.registry()),
                            None => (None, None),
                        }
                    };
                    match status {
                        Some(s) if s.is_available() => break reg,
                        Some(s) if s.is_failure() => {
                            let reason = s.detailed_message();
                            eprintln!(
                                "[audio] 虚拟音频不可用，矩阵数据面不启动（单设备路由与降级不受影响）：{reason}"
                            );
                            debug_log::warn(
                                "boot",
                                format!("虚拟音频启动降级，矩阵数据面未开启：{reason}"),
                            );
                            tray::sync_tray_icon(&handle_boot);
                            return;
                        }
                        _ => {}
                    }
                    if Instant::now() >= deadline {
                        eprintln!("[audio] 等虚拟音频就绪超时（30s），矩阵数据面不启动");
                        debug_log::error("boot", "等待虚拟音频通道就绪超时（30s），矩阵数据面未启动");
                        tray::sync_tray_icon(&handle_boot);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            };

            let Some(registry) = registry else {
                eprintln!("[audio] 拿不到设备注册表，矩阵数据面不启动");
                return;
            };

            let buffer_ms = lock_unpoison(&st.settings).buffer_ms();
            st.matrix_engine.start_with_registry(registry, buffer_ms);
            reconcile_routes_inner(&st, true);
            for _ in 0..10 {
                let has_virt_ep = lock_unpoison(&st.device_cache)
                    .iter()
                    .any(|e| audio_engine::is_our_endpoint_name(e.name()));
                if has_virt_ep {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
                reconcile_routes_inner(&st, true);
            }
            apply_dsp_to_engine(&st);
            let _ = handle_boot.emit("routes-updated", ());
            tray::sync_tray_icon(&handle_boot);
        })
        .ok();
}

fn spawn_warmup(
    h2: tauri::AppHandle,
    wm2: Arc<window::WindowManager>,
    open_on_launch: Option<&'static str>,
    verbose: bool,
    process_start: Instant,
) {
    std::thread::spawn(move || {
        let Some(w) = h2.get_webview_window("popover") else {
            return;
        };

        let t_show = Instant::now();
        let _ = w.show();

        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(25));
            if w.eval("1").is_ok() {
                std::thread::sleep(Duration::from_millis(60));
                break;
            }
        }

        let _ = w.eval(
            "window.__ffAt=null;\
             (function(){\
               function L(){\
                 if(window.__ffAt===null){\
                   window.__ffAt=1;\
                   try{var T=window.__TAURI__;\
                     var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                     if(inv)inv('report_first_frame',{ms:Math.round(performance.now())});\
                   }catch(e){}\
                 }\
               }\
               requestAnimationFrame(L);\
             })();"
                .to_string(),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if wm2.cold_start_ms() > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        window::hide_popover(&h2);
        // 冷启动收尾时主动挂起未展示的隐藏 WebView2（降为 Low 内存档位并停用合成器），避免常驻内存虚高
        if !wm2.is_tray_menu_visible() {
            if let Some(tm) = h2.get_webview_window("tray-menu") {
                window::suspend_webview(&tm);
            }
        }
        if let Some(tab) = open_on_launch {
            window::open_workspace(&h2, tab);
        } else if !wm2.is_workspace_visible() {
            if let Some(ws) = h2.get_webview_window("workspace") {
                window::suspend_webview(&ws);
            }
        }
        if verbose {
            eprintln!(
                "[perf] show()={:?} 冷启动首帧={}ms 进程启动→常驻={:?}",
                t_show.elapsed(),
                wm2.cold_start_ms(),
                process_start.elapsed()
            );
        }
    });
}

fn spawn_ui_audit(h4: tauri::AppHandle, cfg: ui_audit::UiAuditConfig) {
    std::thread::spawn(move || {
        let st = h4.state::<Arc<AppState>>();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let wm = st.wm.clone();
            let warm_done = wm.cold_start_ms() > 0;
            let hidden = h4
                .get_webview_window("popover")
                .and_then(|w| w.is_visible().ok())
                .map(|v| !v)
                .unwrap_or(false);
            if warm_done && hidden {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("[ui-audit] warmup 已收尾，接管窗口");
        ui_audit::enter(&h4, &cfg);
    });
}

fn handle_run_event(app: &tauri::AppHandle, event: RunEvent) {
    match event {
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "popover" => {
            api.prevent_close();
            window::hide_popover(app);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Focused(false),
            ..
        } if label == "popover" => {
            window::handle_popover_blur(app);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "tray-menu" => {
            api.prevent_close();
            window::hide_tray_menu(app);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Focused(false),
            ..
        } if label == "tray-menu" => {
            window::handle_tray_menu_blur(app);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "workspace" => {
            api.prevent_close();
            window::hide_workspace(app);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Resized(_),
            ..
        } if label == "workspace" => {
            if let Some(w) = app.get_webview_window("workspace") {
                if w.is_minimized().unwrap_or(false) {
                    window::suspend_workspace_on_minimize(app);
                } else if w.is_visible().unwrap_or(false) {
                    window::resume_workspace_on_restore(app);
                }
            }
        }
        RunEvent::ExitRequested { .. } => {}
        RunEvent::Exit => {
            let st = Arc::clone(&app.state::<Arc<AppState>>());
            st.wireless_battery.shutdown();
            st.bt_sink.shutdown();
            st.mirror_engine.stop();
            if let Ok(g) = st.virt_audio.lock() {
                if let Some(sub) = g.as_ref() {
                    sub.detach_all_on_exit();
                }
            };
        }
        _ => {}
    }
}

fn build_tauri_builder() -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default().invoke_handler(tauri::generate_handler![
        window_perf::get_perf,
        window_perf::poll_meter,
        window_perf::hide_popover,
        window_perf::hide_tray_menu,
        window_perf::set_tray_menu_height,
        window_perf::tray_menu_action,
        window_perf::open_workspace,
        window_perf::get_workspace_tab,
        window_perf::close_workspace,
        window_perf::minimize_workspace,
        window_perf::set_popover_height,
        window_perf::set_meter_focus,
        window_perf::toggle_drawer,
        window_perf::get_system_theme,
        window_perf::get_window_frame_info,
        window_perf::sync_window_backdrop,
        window_perf::set_glass_opacity,
        settings_ops::get_debug_log_info,
        settings_ops::set_debug_logging,
        settings_ops::set_debug_log_level,
        settings_ops::export_diagnostic_report,
        settings_ops::get_driver_health,
        settings_ops::retry_virtual_audio,
        settings_ops::repair_virtual_driver,
        settings_ops::open_debug_log_dir,
        settings_ops::clear_debug_logs,
        settings_ops::append_frontend_log,
        cmd_sysaudio::play_volume_preview_tone,
        routing::list_devices,
        routing::list_devices_cached,
        cmd_sysaudio::list_physical_outputs,
        cmd_sysaudio::list_physical_inputs,
        routing::get_popover_app_counts,
        routing::get_popover_mixer_snapshot,
        routing::list_apps,
        routing::set_session_volume,
        routing::set_session_mute,
        legacy_routing::set_branch_ratio,
        legacy_routing::set_branch_delay,
        legacy_routing::set_app_branches,
        routing::set_app_custom_route,
        routing::set_app_route_strategy,
        routing::set_app_target_gain,
        routing::set_app_target_delay,
        routing::reset_app_route,
        routing::clear_all_custom_routes,
        settings_ops::get_app_version,
        settings_ops::get_app_settings,
        settings_ops::set_apps_view_mode,
        settings_ops::set_engine_settings,
        settings_ops::set_experimental_bt_sink,
        settings_ops::set_experimental_audio_devices,
        settings_ops::get_matrix_status,
        settings_ops::get_startup_status,
        settings_ops::set_startup_config,
        settings_ops::restart_as_admin,
        settings_ops::get_hotkey_status,
        settings_ops::set_hotkeys,
        settings_ops::set_hotkeys_suspended,
        settings_ops::add_blacklisted_app,
        settings_ops::remove_blacklisted_app,
        settings_ops::clear_blacklisted_apps,
        settings_ops::list_running_process_names,
        settings_ops::list_running_processes,
        routing::refresh_sessions,
        onboarding::onboarding_begin,
        onboarding::onboarding_step,
        onboarding::onboarding_finish,
        onboarding::onboarding_completed,
        onboarding::skip_onboarding,
        onboarding::reset_onboarding,
        legacy_routing::enable_multi_out,
        routing::enumerate_outputs,
        legacy_routing::effective_gain,
        window_perf::report_first_frame,
        dsp_profiles::get_dsp_settings,
        dsp_profiles::set_denoise,
        dsp_profiles::set_denoise_advanced,
        dsp_profiles::set_eq_enabled,
        dsp_profiles::set_eq_preamp,
        dsp_profiles::set_eq_band,
        dsp_profiles::set_eq_bands,
        dsp_profiles::get_mic_chain_status,
        dsp_profiles::load_eqapo_config,
        dsp_profiles::list_profiles,
        dsp_profiles::apply_profile,
        dsp_profiles::save_profile,
        dsp_profiles::rename_profile,
        dsp_profiles::duplicate_profile,
        dsp_profiles::export_profile_json,
        dsp_profiles::import_profile_json,
        dsp_profiles::delete_profile,
        window_perf::report_diag,
        legacy_routing::route_app,
        legacy_routing::restore_app_routing,
        legacy_routing::clear_all_routing,
        legacy_routing::probe_route_support,
        legacy_routing::get_app_route,
        legacy_routing::remember_app_route,
        legacy_routing::list_route_memory,
        settings_ops::get_virtual_audio_status,
        cmd_sysaudio::list_output_endpoints,
        cmd_sysaudio::list_input_endpoints,
        cmd_sysaudio::get_default_output,
        cmd_sysaudio::get_default_input,
        cmd_sysaudio::set_default_output,
        cmd_sysaudio::set_default_input,
        cmd_sysaudio::set_endpoint_volume,
        cmd_sysaudio::get_endpoint_volume,
        cmd_sysaudio::set_endpoint_mute,
        cmd_sysaudio::get_endpoint_mute,
        cmd_sysaudio::probe_system_audio,
        cmd_sysaudio::list_managed_audio_devices,
        cmd_sysaudio::set_device_default_role,
        cmd_sysaudio::set_audio_device_enabled,
        cmd_sysaudio::open_windows_sound_panel,
        legacy_routing::get_audio_engine_status,
        legacy_routing::set_audio_targets,
        legacy_routing::restart_audio_engine,
        legacy_routing::retry_failed_branches,
        cmd_bt_sink::get_bt_sink_status,
        cmd_bt_sink::set_bt_sink_active,
        cmd_bt_sink::set_bt_discoverable,
        cmd_bt_sink::refresh_bt_sink_devices,
        cmd_bt_sink::connect_bt_sink_device,
        cmd_bt_sink::disconnect_bt_sink_device,
        cmd_bt_sink::reconnect_bt_sink_stream,
        cmd_bt_sink::set_bt_sink_preferences,
        cmd_bt_sink::open_bt_system_settings,
        cmd_bt_sink::open_bt_about_settings,
        cmd_bt_sink::apply_bt_cod_preset,
        cmd_bt_sink::recover_bt_adapter,
    ])
}
