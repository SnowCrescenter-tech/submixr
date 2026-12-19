//! 设置管理、日志诊断、开机自启、快捷键、驱动修复与矩阵状态 IPC 命令。

use std::sync::Arc;
use std::time::Duration;

use tauri::Emitter;

use crate::diagnostics::build_diagnostic_snapshot_text;
use crate::dto::{RunningProcessDto, VirtualAudioStatusDto};
use crate::installer_mode::run_usb_boot_guard_script;
use crate::routing_coordinator::{
    display_name_from_exe, reconcile_routes_inner, restart_virtual_audio_blocking,
    to_virtual_audio_dto,
};
use crate::runtime_util::lock_unpoison;
use crate::session::SessionState;
use crate::state::AppState;
use crate::tray::{sync_tray_icon, sync_tray_menu};
use crate::{
    app_routing, app_settings, debug_log, driver_repair, driver_status, hotkeys, matrix_engine,
    platform, system_startup,
};

/// 开关“虚拟蓝牙音频接收（实验性功能）”入口；关闭时同步停用蓝牙接收并回收连接。
#[tauri::command]
pub async fn set_experimental_bt_sink(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<app_settings::AppSettings, String> {
    let st = Arc::clone(&state);
    let snapshot = tauri::async_runtime::spawn_blocking(move || -> Result<app_settings::AppSettings, String> {
        if !enabled {
            let _ = st.bt_sink.deactivate();
        }
        let mut cfg = lock_unpoison(&st.settings);
        cfg.experimental_bt_sink = enabled;
        if !enabled {
            cfg.bt_sink_enabled = false;
        }
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        Ok(cfg.clone())
    })
    .await
    .map_err(|e| format!("更新实验性蓝牙开关失败：{e}"))??;

    debug_log::info(
        "settings",
        format!("实验性功能「虚拟蓝牙音频接收」已{}", if enabled { "开启" } else { "关闭" }),
    );
    sync_tray_menu(&app);
    sync_tray_icon(&app);
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

/// 开关“音频设备管理（实验性功能）”入口；关闭时同步隐藏顶栏与托盘菜单入口。
#[tauri::command]
pub async fn set_experimental_audio_devices(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<app_settings::AppSettings, String> {
    let st = Arc::clone(&state);
    let snapshot =
        tauri::async_runtime::spawn_blocking(move || -> Result<app_settings::AppSettings, String> {
            if !enabled {
                st.wireless_battery.release_native_resources();
            }
            let mut cfg = lock_unpoison(&st.settings);
            cfg.experimental_audio_devices = enabled;
            cfg.sanitize();
            app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
            Ok(cfg.clone())
        })
        .await
        .map_err(|e| format!("更新实验性音频设备管理开关失败：{e}"))??;

    debug_log::info(
        "settings",
        format!(
            "实验性功能「音频设备管理」已{}",
            if enabled { "开启" } else { "关闭" }
        ),
    );
    sync_tray_menu(&app);
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

/// 读取当前编译期嵌入的应用版本号（来自 `Cargo.toml`）。
#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// 读取持久化应用全局设置。
#[tauri::command]
pub fn get_app_settings(state: tauri::State<'_, Arc<AppState>>) -> app_settings::AppSettings {
    lock_unpoison(&state.settings).clone()
}

/// 保存“应用声音设置”视图切换偏好（`list` | `grid`）。
#[tauri::command]
pub fn set_apps_view_mode(
    state: tauri::State<'_, Arc<AppState>>,
    mode: String,
) -> Result<app_settings::AppSettings, String> {
    let mut cfg = lock_unpoison(&state.settings);
    cfg.apps_view_mode = if mode == "grid" {
        "grid".to_string()
    } else {
        "list".to_string()
    };
    app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
    Ok(cfg.clone())
}

/// 修改音频缓冲延迟档位与虚拟线缆通道上限。
#[tauri::command]
pub fn set_engine_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    buffer_profile: String,
    virtual_cable_count: usize,
) -> Result<app_settings::AppSettings, String> {
    let snapshot = {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.buffer_profile = buffer_profile;
        cfg.virtual_cable_count = virtual_cable_count;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        cfg.clone()
    };
    state.matrix_engine.set_buffer_ms(snapshot.buffer_ms());
    {
        let eps = lock_unpoison(&state.device_cache).clone();
        state.mirror_engine.set_buffer_ms(snapshot.buffer_ms(), &eps);
    }
    {
        let mut mgr = lock_unpoison(&state.app_routes);
        mgr.set_cable_limit(snapshot.virtual_cable_count);
    }
    reconcile_routes_inner(&state, false);
    debug_log::info(
        "engine",
        format!(
            "引擎设置已更新：缓冲 {}ms，动态通道上限 {}",
            snapshot.buffer_ms(),
            snapshot.virtual_cable_count
        ),
    );
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

/// 读取当前调试日志开关、级别、缓冲数量与文件大小统计。
#[tauri::command]
pub fn get_debug_log_info() -> debug_log::DebugLogInfoDto {
    debug_log::get_info()
}

/// 开启或关闭底层运行调试日志落盘，并在开启时立即补刷启动期/近期内存缓冲。
#[tauri::command]
pub fn set_debug_logging(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<debug_log::DebugLogInfoDto, String> {
    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.debug_logging = enabled;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
    }
    debug_log::set_enabled(enabled);
    let _ = app.emit("settings-updated", ());
    Ok(debug_log::get_info())
}

/// 设置底层调试日志过滤级别（`error | warn | info | debug | trace`）。
#[tauri::command]
pub fn set_debug_log_level(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    level: String,
) -> Result<debug_log::DebugLogInfoDto, String> {
    let clean = app_settings::normalize_debug_log_level(&level);
    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.debug_log_level = clean.clone();
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
    }
    debug_log::set_level(debug_log::LogLevel::parse(&clean));
    let _ = app.emit("settings-updated", ());
    Ok(debug_log::get_info())
}

/// 一键导出完整诊断报告（驱动/系统快照 + 近期内存缓冲日志 + 最近安装器日志），并用文件管理器高亮选中。
#[tauri::command]
pub fn export_diagnostic_report(state: tauri::State<'_, Arc<AppState>>) -> Result<String, String> {
    let snapshot = build_diagnostic_snapshot_text(&state);
    let path = debug_log::export_diagnostic_report(&snapshot)?;
    debug_log::info("logger", format!("已导出诊断报告：{}", path.display()));
    Ok(path.display().to_string())
}

/// 实时查询底层驱动与 UDE 节点健康状态。
#[tauri::command]
pub async fn get_driver_health() -> Result<driver_status::DriverHealthDto, String> {
    tauri::async_runtime::spawn_blocking(driver_status::probe_driver_health)
        .await
        .map_err(|e| format!("查询驱动状态失败：{e}"))
}

/// 用系统文件管理器打开调试日志目录。
#[tauri::command]
pub fn open_debug_log_dir() -> Result<(), String> {
    debug_log::open_log_dir()
}

/// 清空全部已落盘调试日志文件。
#[tauri::command]
pub fn clear_debug_logs() -> Result<debug_log::DebugLogInfoDto, String> {
    debug_log::clear_logs()
}

/// 接收前端关键错误/操作并追加到调试日志中（受日志等级与开关控制，且错误自动进内存缓冲）。
#[tauri::command]
pub fn append_frontend_log(level: String, module: String, message: String) {
    let safe_level = debug_log::LogLevel::parse(&level).as_upper();
    debug_log::log_line(safe_level, &format!("ui/{module}"), &message);
}

/// 读取 N×M 矩阵引擎实时状态与线缆池占用。
#[tauri::command]
pub fn get_matrix_status(state: tauri::State<'_, Arc<AppState>>) -> matrix_engine::MatrixStatusDto {
    let (limit, active) = {
        let mgr = lock_unpoison(&state.app_routes);
        (mgr.cable_limit(), mgr.active_cable_count())
    };
    state.matrix_engine.status(limit, active)
}

/// 读取当前进程管理员权限态、开机自启动与计划任务延迟真实状态。
#[tauri::command]
pub async fn get_startup_status() -> Result<system_startup::StartupStatusDto, String> {
    tauri::async_runtime::spawn_blocking(system_startup::get_startup_status)
        .await
        .map_err(|e| format!("读取开机自启状态失败：{e}"))
}

/// 应用开机自启动、管理员自启（免 UAC）与启动延迟配置，并读回真实系统状态。
#[tauri::command]
pub async fn set_startup_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
    run_as_admin: bool,
    delay_secs: u32,
) -> Result<system_startup::StartupStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(
        move || -> Result<system_startup::StartupStatusDto, String> {
            let status = system_startup::apply_startup_config(enabled, run_as_admin, delay_secs)?;
            {
                let mut cfg = lock_unpoison(&st.settings);
                cfg.startup_delay_secs = status.delay_secs;
                cfg.sanitize();
                let _ = app_settings::save_settings_to(&app_settings::settings_path(), &cfg);
            }
            debug_log::info(
                "startup",
                format!(
                    "更新开机自启配置：enabled={} admin={} delay={}s backend={}",
                    status.autostart_enabled, status.run_as_admin, status.delay_secs, status.backend
                ),
            );
            let _ = app.emit("settings-updated", ());
            Ok(status)
        },
    )
    .await
    .map_err(|e| format!("保存开机自启配置失败：{e}"))?
}

/// 请求 UAC 提权以管理员身份重启 Submixr 主程序（允许控制管理员权限应用）。
#[tauri::command]
pub fn restart_as_admin(app: tauri::AppHandle, tab: Option<String>) -> Result<(), String> {
    debug_log::info(
        "startup",
        format!("用户请求以管理员身份重启（tab={tab:?}）"),
    );
    system_startup::spawn_elevated_relaunch(tab.as_deref())?;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        app.exit(0);
    });
    Ok(())
}

/// 读取全局静音快捷键当前注册状态。
#[tauri::command]
pub fn get_hotkey_status(state: tauri::State<'_, Arc<AppState>>) -> hotkeys::HotkeyStatusDto {
    state.hotkey_mgr.status()
}

/// 更新并热注册全局静音快捷键，落盘设置并回传真实注册状态。
#[tauri::command]
pub async fn set_hotkeys(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    mic_mute: String,
    out_mute: String,
) -> Result<hotkeys::HotkeyStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<hotkeys::HotkeyStatusDto, String> {
        let status = st.hotkey_mgr.update_hotkeys(&mic_mute, &out_mute)?;
        {
            let mut cfg = lock_unpoison(&st.settings);
            cfg.hotkey_mic_mute = status.mic_mute.clone();
            cfg.hotkey_out_mute = status.out_mute.clone();
            cfg.sanitize();
            app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        }
        debug_log::info(
            "hotkey",
            format!(
                "全局快捷键配置：mic={:?}(ok={}), out={:?}(ok={})",
                status.mic_mute, status.mic_registered, status.out_mute, status.out_registered
            ),
        );
        let _ = app.emit("settings-updated", ());
        Ok(status)
    })
    .await
    .map_err(|e| format!("保存快捷键配置失败：{e}"))?
}

/// 在前端快捷键录制期间临时挂起或恢复全局热键注册，防止按下已有快捷键被 Win32 截获。
#[tauri::command]
pub fn set_hotkeys_suspended(state: tauri::State<'_, Arc<AppState>>, suspended: bool) {
    state.hotkey_mgr.set_suspended(suspended);
}

/// 查询虚拟音频核心（UDE + USB/IP + 动态通道池）当前状态快照。
#[tauri::command]
pub async fn get_virtual_audio_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<VirtualAudioStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let max_cables = st
            .settings
            .lock()
            .map(|s| s.virtual_cable_count)
            .unwrap_or(4);
        let Ok(g) = st.virt_audio.lock() else {
            return VirtualAudioStatusDto {
                status: "unknown".into(),
                available: false,
                message: "虚拟音频状态读取失败".into(),
                detail: Some("virt_audio 状态锁中毒".into()),
                repairable: false,
                cable_count: 0,
                max_cables,
                dynamic_mode: true,
                port: 0,
            };
        };
        to_virtual_audio_dto(g.as_ref(), max_cables)
    })
    .await
    .map_err(|e| format!("查询虚拟音频状态失败：{e}"))
}

/// 异步重试挂载虚拟音频通道，恢复数据面与麦克风降噪链。
#[tauri::command]
pub async fn retry_virtual_audio(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<VirtualAudioStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        driver_status::invalidate_driver_health_cache();
        restart_virtual_audio_blocking(&app, &st)
    })
        .await
        .map_err(|e| format!("重试挂载任务调度失败：{e}"))
}

/// 定位用于驱动修复前置安全校验的 `UsbBootGuard.ps1`（依次查找驱动目录、其父目录及主程序目录）。
fn locate_usb_boot_guard_for_repair(driver_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    candidates.push(driver_dir.join("UsbBootGuard.ps1"));
    if let Some(parent) = driver_dir.parent() {
        candidates.push(parent.join("UsbBootGuard.ps1"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("UsbBootGuard.ps1"));
            candidates.push(dir.join("driver").join("UsbBootGuard.ps1"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// 以管理员权限运行随包 `Install-Driver.ps1` 修复驱动包与 `ROOT\USBIP_WIN2\UDE` 虚拟主机控制器节点，随后重连虚拟通道。
#[tauri::command]
pub async fn repair_virtual_driver(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<VirtualAudioStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let Some((script, driver_dir)) = driver_status::find_repair_driver_payload() else {
            debug_log::error("driver", "未找到随包 driver\\Install-Driver.ps1 修复载荷");
            return Err(
                "未在安装目录找到完整的 driver\\Install-Driver.ps1 驱动载荷，请重新运行 Submixr 安装程序。"
                    .into(),
            );
        };

        // 防线 2：在提权执行驱动脚本前，强制执行 UsbBootGuard 校验（fail-closed），杜绝从主程序绕过拦截
        let Some(guard_script) = locate_usb_boot_guard_for_repair(&driver_dir) else {
            debug_log::error(
                "driver",
                "未找到 UsbBootGuard.ps1 安全校验脚本，出于防变砖原则拒绝执行驱动修复",
            );
            return Err(
                "安装目录缺少 USB 启动安全检查脚本（UsbBootGuard.ps1），为防止触发系统启动故障已拒绝修复驱动，请重新运行官方安装程序。"
                    .into(),
            );
        };
        let usb_check = run_usb_boot_guard_script(&guard_script);
        if usb_check.status != "ok" {
            debug_log::warn(
                "driver",
                format!(
                    "驱动修复前置 USB 启动检测未通过（status={}, exit={}）：{}",
                    usb_check.status, usb_check.exit_code, usb_check.summary
                ),
            );
            let reason = if usb_check.status == "usb_boot" {
                "检测到当前系统正从 USB 介质启动，安装或修复虚拟音频驱动可能导致无法开机，已阻止操作。您仍可正常使用基础版单应用控音与默认输出切换。"
            } else {
                "无法可靠确认当前系统盘类型，出于防变砖安全原则已拒绝修复虚拟音频驱动。请确保系统运行于内置本地磁盘后重试。"
            };
            return Err(reason.into());
        }

        let dir_str = driver_dir.to_string_lossy().into_owned();
        let (code, output) =
            driver_repair::run_elevated_powershell_script(&script, &["-DriverDir", &dir_str])?;
        match code {
            0 => {
                driver_status::write_installer_flag(true);
                driver_status::invalidate_driver_health_cache();
                std::thread::sleep(Duration::from_millis(600));
                Ok(restart_virtual_audio_blocking(&app, &st))
            }
            3 => {
                driver_status::write_installer_flag(false);
                Err(
                    "虚拟音频组件已写入，但系统缺少最新版 Microsoft Visual C++ Redistributable (x64) 运行库。请安装 VC++ x64 运行库后点击「重新检查」。"
                        .into(),
                )
            }
            4 => {
                driver_status::write_installer_flag(false);
                let tail = if output.trim().is_empty() {
                    String::new()
                } else {
                    format!("（{}）", output.trim())
                };
                Err(format!(
                    "驱动节点修复未通过自检{tail}。请查看「技术详情」并导出诊断报告，或重启电脑后重试。"
                ))
            }
            5 => {
                driver_status::write_installer_flag(false);
                Err(
                    "虚拟音频驱动已完成部署，需要重启电脑使其生效。重启后再使用多设备输出即可。"
                        .into(),
                )
            }
            6 => {
                driver_status::write_installer_flag(false);
                Err(
                    "USB 启动盘安全预检未通过，已阻止驱动安装以防系统启动异常。基础版单应用控音不受影响。"
                        .into(),
                )
            }
            _ => {
                driver_status::write_installer_flag(false);
                let tail = if output.trim().is_empty() {
                    "请点击「导出诊断报告」查看底层日志".to_string()
                } else {
                    output.trim().to_string()
                };
                Err(format!("修复未能完成（状态码 {code}）：{tail}"))
            }
        }
    })
    .await
    .map_err(|e| format!("驱动修复任务调度失败：{e}"))?
}

#[derive(serde::Serialize)]
pub struct HiddenAppResult {
    settings: app_settings::AppSettings,
    undo_id: u32,
}

/// 以后端路由为准，手工输入名称或列表过期时也要先确认。
#[tauri::command]
pub async fn add_blacklisted_app(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    confirmed: bool,
) -> Result<Option<HiddenAppResult>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<HiddenAppResult>, String> {
        let norm = app_settings::normalize_blacklist_entry(&exe_name);
        if norm.is_empty() {
            return Err("请输入有效的应用可执行文件名".into());
        }
        if platform::process::is_current_app_process(0, Some(&norm)) {
            return Err("不能将 Submixr 自身加入黑名单".into());
        }
        let snap = st.sessions.snapshot();
        let (result, had_route) = {
            let mut cfg = lock_unpoison(&st.settings);
            let mut mgr = lock_unpoison(&st.app_routes);
            if cfg.blacklist_set().contains(&norm) {
                return Err("该应用已在黑名单中".into());
            }
            let had_route = mgr.get(&norm).is_some();
            if had_route && !confirmed {
                return Ok(None);
            }
            let mut settings = cfg.clone();
            settings.blacklisted_apps.push(norm.clone());
            settings.sanitize();
            if !settings.blacklist_set().contains(&norm) {
                return Err("黑名单已满，请先移除其他应用".into());
            }
            let mut next = mgr.clone();
            let undo_id = next.hide_app(&norm);
            next.save_blacklist_change(
                &cfg, &settings, had_route, &app_settings::settings_path(), &app_routing::routes_path(),
            )?;
            *mgr = next;
            *cfg = settings.clone();
            st.sessions.set_blacklist(&settings.blacklisted_apps);
            (HiddenAppResult { settings, undo_id }, had_route)
        };
        if had_route {
            let pid = snap.apps.iter()
                .find(|a| app_settings::normalize_blacklist_entry(&a.exe_name) == norm)
                .map(|a| a.pid);
            crate::routing_coordinator::reconcile_app_routes(&st, false, Some((&norm, pid)));
        }
        debug_log::info("settings", format!("已隐藏应用：{norm}（释放路由={had_route}）"));
        let _ = app.emit("settings-updated", ());
        let _ = app.emit("routes-updated", ());
        let _ = app.emit("apps-updated", ());
        sync_tray_icon(&app);
        Ok(Some(result))
    })
    .await
    .map_err(|e| format!("添加黑名单任务失败：{e}"))?
}

/// 只有点击原撤销提示才恢复路由，设置页手动移除仍只恢复可见性。
#[tauri::command]
pub async fn remove_blacklisted_app(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    undo_id: Option<u32>,
) -> Result<app_settings::AppSettings, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<app_settings::AppSettings, String> {
        let norm = app_settings::normalize_blacklist_entry(&exe_name);
        let (settings, restored) = {
            let mut cfg = lock_unpoison(&st.settings);
            let mut mgr = lock_unpoison(&st.app_routes);
            if !cfg.blacklist_set().contains(&norm) {
                return Err("该应用已移出黑名单，未更改当前配置".into());
            }
            let mut next = mgr.clone();
            let restored = if let Some(id) = undo_id {
                next.undo_hide(&norm, id)?
            } else {
                next.forget_hidden(&norm);
                false
            };
            let mut settings = cfg.clone();
            settings.blacklisted_apps.retain(|x| app_settings::normalize_blacklist_entry(x) != norm);
            next.save_blacklist_change(
                &cfg, &settings, restored, &app_settings::settings_path(), &app_routing::routes_path(),
            )?;
            *mgr = next;
            *cfg = settings.clone();
            st.sessions.set_blacklist(&settings.blacklisted_apps);
            (settings, restored)
        };
        st.sessions.refresh_sync();
        if restored {
            crate::routing_coordinator::reconcile_app_routes(&st, true, Some((&norm, None)));
            let _ = app.emit("routes-updated", ());
            sync_tray_icon(&app);
        }
        debug_log::info("settings", format!("应用已移出黑名单：{norm}（恢复路由={restored}）"));
        let _ = app.emit("settings-updated", ());
        let _ = app.emit("apps-updated", ());
        Ok(settings)
    })
    .await
    .map_err(|e| format!("移除黑名单任务失败：{e}"))?
}

/// 清空软件黑名单。
#[tauri::command]
pub fn clear_blacklisted_apps(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<app_settings::AppSettings, String> {
    let updated_cfg = {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.blacklisted_apps.clear();
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        cfg.clone()
    };

    state.sessions.set_blacklist(&updated_cfg.blacklisted_apps);
    state.sessions.refresh();
    debug_log::info("settings", "已清空软件黑名单");
    let _ = app.emit("settings-updated", ());
    let _ = app.emit("apps-updated", ());
    Ok(updated_cfg)
}

/// 枚举当前系统中可加入黑名单的运行中可执行文件名（已过滤自身、系统虚拟伪进程与已在黑名单中的项）。
#[tauri::command]
pub async fn list_running_process_names(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<String>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let blacklist = lock_unpoison(&st.settings).blacklist_set();
        let snap_procs = platform::process::running_processes_snapshot();
        let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();

        for (pid, name) in snap_procs {
            let norm = app_settings::normalize_blacklist_entry(&name);
            if norm.is_empty()
                || !norm.ends_with(".exe")
                || blacklist.contains(&norm)
                || platform::process::is_current_app_process(pid, Some(&norm))
            {
                continue;
            }
            seen.entry(norm).or_insert_with(|| name.trim().to_string());
        }

        let session_snap = st.sessions.snapshot();
        for a in session_snap.apps {
            let norm = app_settings::normalize_blacklist_entry(&a.exe_name);
            if norm.is_empty()
                || !norm.ends_with(".exe")
                || blacklist.contains(&norm)
                || platform::process::is_current_app_process(a.pid, Some(&norm))
            {
                continue;
            }
            seen.entry(norm)
                .or_insert_with(|| a.exe_name.trim().to_string());
        }

        let mut list: Vec<String> = seen.into_values().collect();
        list.sort_by_cached_key(|s| s.to_ascii_lowercase());
        list
    })
    .await
    .map_err(|e| format!("获取运行中进程列表失败：{e}"))
}

/// 枚举当前系统中可加入黑名单的运行中进程详情（按小写 exe 名去重，附带 PE 友好名、缓存图标与音频活跃标记）。
///
/// 对非提权下无权读取路径的受保护系统音频服务（如 `NahimicSvc64.exe`、`WavesSvc64.exe`）绝不丢弃，
/// 而是回退 `icon_data_url: None` 与去 `.exe` 后缀的展示名。
#[tauri::command]
pub async fn list_running_processes(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<RunningProcessDto>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        struct Entry {
            exe_name: String,
            exe_path: Option<String>,
            pids: Vec<u32>,
            is_audio_active: bool,
        }

        let blacklist = lock_unpoison(&st.settings).blacklist_set();
        let session_snap = st.sessions.snapshot();
        let mut by_key: std::collections::HashMap<String, Entry> = std::collections::HashMap::new();

        // 优先合并 WASAPI 会话快照中的路径与发声状态，减少重复 OpenProcess 开销
        for a in session_snap.apps {
            let norm = app_settings::normalize_blacklist_entry(&a.exe_name);
            if norm.is_empty()
                || !norm.ends_with(".exe")
                || blacklist.contains(&norm)
                || platform::process::is_current_app_process(a.pid, Some(&norm))
            {
                continue;
            }
            let active_now = a.state == SessionState::Active;
            let entry = by_key.entry(norm).or_insert_with(|| Entry {
                exe_name: a.exe_name.trim().to_string(),
                exe_path: a.exe_path.clone(),
                pids: Vec::new(),
                is_audio_active: active_now,
            });
            entry.is_audio_active |= active_now;
            if entry.exe_path.is_none() && a.exe_path.is_some() {
                entry.exe_path = a.exe_path;
            }
            if a.pid > 0 && !entry.pids.contains(&a.pid) {
                entry.pids.push(a.pid);
            }
        }

        // 合并全系统运行中进程快照（包含无音频会话或受保护的系统服务进程）
        for (pid, name) in platform::process::running_processes_snapshot() {
            let norm = app_settings::normalize_blacklist_entry(&name);
            if norm.is_empty()
                || !norm.ends_with(".exe")
                || blacklist.contains(&norm)
                || platform::process::is_current_app_process(pid, Some(&norm))
            {
                continue;
            }
            let entry = by_key.entry(norm).or_insert_with(|| Entry {
                exe_name: name.trim().to_string(),
                exe_path: None,
                pids: Vec::new(),
                is_audio_active: false,
            });
            if pid > 0 && !entry.pids.contains(&pid) {
                entry.pids.push(pid);
            }
        }

        let mut list: Vec<RunningProcessDto> = Vec::with_capacity(by_key.len());
        for (_, mut entry) in by_key {
            if entry.exe_path.is_none() {
                // 同名多进程仅查到首个可读路径即停，避免 Chrome/Edge 等多子进程重复查询
                for pid in entry.pids {
                    if let Some(path) = platform::process::exe_path_for_pid(pid) {
                        entry.exe_path = Some(path);
                        break;
                    }
                }
            }
            let icon_data_url = st.icon_cache.get_or_extract(entry.exe_path.as_deref());
            let display_name = entry
                .exe_path
                .as_deref()
                .and_then(platform::process::friendly_name_for_exe_path)
                .unwrap_or_else(|| display_name_from_exe(&entry.exe_name));
            list.push(RunningProcessDto {
                exe_name: entry.exe_name,
                display_name,
                icon_data_url,
                is_audio_active: entry.is_audio_active,
            });
        }

        // 活跃发声应用置顶，其余按展示名与 exe 名稳定字母序排列
        list.sort_by(|a, b| {
            b.is_audio_active
                .cmp(&a.is_audio_active)
                .then_with(|| {
                    a.display_name
                        .to_ascii_lowercase()
                        .cmp(&b.display_name.to_ascii_lowercase())
                })
                .then_with(|| {
                    a.exe_name
                        .to_ascii_lowercase()
                        .cmp(&b.exe_name.to_ascii_lowercase())
                })
        });
        list
    })
    .await
    .map_err(|e| format!("获取运行中进程详情列表失败：{e}"))
}
