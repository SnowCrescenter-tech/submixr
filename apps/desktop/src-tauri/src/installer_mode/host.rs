//! 安装/卸载向导窗体宿主与 Tauri IPC 命令集合。

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use crate::driver_repair::has_full_driver_payload;
use crate::driver_status;
use crate::platform::process::{is_process_elevated, resolve_64bit_powershell, CREATE_NO_WINDOW};
use crate::window;

use super::cli::{run_uninstall_bootstrap, schedule_self_temp_cleanup, InstallerCli};
use super::dto::{
    validate_install_request, validate_uninstall_request, InstallRequestDto, InstallerContextDto,
    InstallerProgressSnapshot, RestorePointResultDto, UninstallRequestDto, UsbBootCheckDto,
};
use super::flows::{emit_progress, execute_install, execute_uninstall, WizardState};
use super::ps_runner::run_usb_boot_guard_script;
use super::win32_ops::{
    pick_folder_dialog, prepare_elevated_webview2_folder, query_reg_display_version,
    query_reg_install_location,
};

const INSTALLER_WIN_W: f64 = 720.0;
const INSTALLER_WIN_H: f64 = 540.0;

#[tauri::command]
fn get_system_theme() -> &'static str {
    if crate::theme::apps_use_light_theme() {
        "light"
    } else {
        "dark"
    }
}

#[tauri::command]
fn get_window_frame_info() -> window::WindowFrameInfoDto {
    window::current_frame_info(window::BackdropKind::None)
}

#[tauri::command]
fn installer_get_context(state: tauri::State<'_, Arc<WizardState>>) -> InstallerContextDto {
    let existing_dir = query_reg_install_location().map(|p| p.display().to_string());
    let existing_ver = query_reg_display_version();
    let payload_dir = state
        .stage_dir
        .as_ref()
        .map(|s| s.join("driver"))
        .unwrap_or_else(|| state.install_dir.join("driver"));
    let driver_payload_available = has_full_driver_payload(&payload_dir);

    InstallerContextDto {
        mode: state.mode.clone(),
        version: state.version.clone(),
        default_install_dir: state.install_dir.display().to_string(),
        existing_install_dir: existing_dir,
        existing_version: existing_ver,
        driver_payload_available,
        driver_installed: driver_status::detect_driver_installed(),
        is_admin: is_process_elevated(),
    }
}

/// 查找 `UsbBootGuard.ps1` 脚本路径（依次检查暂存目录、暂存驱动目录与目标安装目录）。
fn locate_usb_boot_guard_script(stage_dir: Option<&PathBuf>, install_dir: &PathBuf) -> Option<PathBuf> {
    stage_dir
        .and_then(|s| {
            let root = s.join("UsbBootGuard.ps1");
            if root.is_file() {
                return Some(root);
            }
            let drv = s.join("driver").join("UsbBootGuard.ps1");
            drv.is_file().then_some(drv)
        })
        .or_else(|| {
            let fallback = install_dir.join("UsbBootGuard.ps1");
            fallback.is_file().then_some(fallback)
        })
}

#[tauri::command]
async fn installer_check_usb_boot(
    state: tauri::State<'_, Arc<WizardState>>,
) -> Result<UsbBootCheckDto, String> {
    if state.mode == "uninstall" {
        return Ok(UsbBootCheckDto {
            status: "ok".into(),
            exit_code: 0,
            summary: "卸载模式无需重复执行 USB 启动盘检测。".into(),
            details: Vec::new(),
        });
    }
    let guard_script = locate_usb_boot_guard_script(state.stage_dir.as_ref(), &state.install_dir);

    let Some(script_path) = guard_script else {
        // fail-closed：缺少安全校验脚本时不得放行驱动安装，回退为仅允许安装基础版
        return Ok(UsbBootCheckDto {
            status: "unknown".into(),
            exit_code: 2,
            summary: "安装包缺少系统盘安全检测脚本（UsbBootGuard.ps1），出于安全原则已禁用虚拟音频驱动，仅支持安装基础版。".into(),
            details: vec!["系统盘检测：缺少 UsbBootGuard.ps1（仅支持安装基础版）".to_string()],
        });
    };

    Ok(
        tauri::async_runtime::spawn_blocking(move || run_usb_boot_guard_script(&script_path))
            .await
            .map_err(|e| format!("检测任务调度失败：{e}"))?,
    )
}

#[tauri::command]
async fn installer_pick_directory(initial_dir: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || pick_folder_dialog(&initial_dir))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
async fn installer_create_restore_point() -> RestorePointResultDto {
    tauri::async_runtime::spawn_blocking(|| {
        let cmd = "try { Enable-ComputerRestore -Drive $env:SystemDrive -ErrorAction Stop; Checkpoint-Computer -Description Submixr-Install -RestorePointType MODIFY_SETTINGS -ErrorAction Stop; exit 0 } catch { Write-Output $_.Exception.Message; exit 1 }";
        let out = Command::new(resolve_64bit_powershell())
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match out {
            Ok(o) if o.status.success() => RestorePointResultDto {
                ok: true,
                message: "系统恢复点已创建成功（Submixr-Install）。".into(),
            },
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stdout).trim().to_string();
                let detail = if err.is_empty() {
                    "可能未启用系统保护，或距上次创建不足 24 小时。".to_string()
                } else {
                    err
                };
                RestorePointResultDto {
                    ok: false,
                    message: format!("未创建成功（{detail}）。这不阻断后续安装。"),
                }
            }
            Err(e) => RestorePointResultDto {
                ok: false,
                message: format!("无法启动 PowerShell 创建恢复点：{e}"),
            },
        }
    })
    .await
    .unwrap_or_else(|e| RestorePointResultDto {
        ok: false,
        message: format!("恢复点线程异常：{e}"),
    })
}

#[tauri::command]
async fn installer_start_install(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<WizardState>>,
    request: InstallRequestDto,
) -> Result<(), String> {
    let target_dir = validate_install_request(&request)?;
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("安装正在进行中，请勿重复提交".into());
    }
    let Some(stage_dir) = state.stage_dir.clone() else {
        state.busy.store(false, Ordering::SeqCst);
        return Err("缺少安装包释放源目录，无法继续安装".into());
    };

    // 防线 3：只要请求安装虚拟音频驱动，后端必须强制同步通过 UsbBootGuard 校验（fail-closed）
    if request.install_driver {
        let guard_script = locate_usb_boot_guard_script(Some(&stage_dir), &state.install_dir);
        let Some(script_path) = guard_script else {
            state.busy.store(false, Ordering::SeqCst);
            return Err(
                "安装包缺少 USB 启动安全检查脚本（UsbBootGuard.ps1），已拒绝安装虚拟音频驱动；可关闭「安装虚拟音频支持」后仅安装基础版。"
                    .into(),
            );
        };
        let check = tauri::async_runtime::spawn_blocking(move || {
            run_usb_boot_guard_script(&script_path)
        })
        .await
        .map_err(|e| {
            state.busy.store(false, Ordering::SeqCst);
            format!("执行系统盘安全校验失败：{e}")
        })?;
        if check.status != "ok" {
            state.busy.store(false, Ordering::SeqCst);
            let msg = if check.status == "usb_boot" {
                "检测到当前 Windows 从 USB 介质启动，出于防变砖安全原则禁止安装虚拟音频驱动；请关闭「安装虚拟音频支持」后安装基础版。"
            } else {
                "无法确认当前系统盘类型，出于安全原则已拒绝安装虚拟音频驱动；请关闭「安装虚拟音频支持」后安装基础版。"
            };
            return Err(msg.into());
        }
    }

    *state.final_install_dir.lock().unwrap() = target_dir.clone();
    state
        .progress
        .lock()
        .unwrap()
        .begin_task(5, "正在初始化安装任务", "校验目标路径与权限状态…");

    let st = Arc::clone(&state);
    let version = state.version.clone();
    std::thread::Builder::new()
        .name("submixr-install-worker".into())
        .spawn(move || {
            let res = execute_install(&app, &stage_dir, &target_dir, &version, &request);
            st.busy.store(false, Ordering::SeqCst);
            if let Err(err) = res {
                emit_progress(&app, "error", 100, "安装未完成", &err, None, None);
            }
        })
        .map_err(|e| {
            state.busy.store(false, Ordering::SeqCst);
            format!("启动安装后台线程失败：{e}")
        })?;
    Ok(())
}

#[tauri::command]
fn installer_start_uninstall(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<WizardState>>,
    request: UninstallRequestDto,
) -> Result<(), String> {
    validate_uninstall_request(&request)?;
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("卸载正在进行中，请勿重复操作".into());
    }
    state
        .progress
        .lock()
        .unwrap()
        .begin_task(6, "正在初始化卸载任务", "准备停止运行实例…");
    let st = Arc::clone(&state);
    let install_dir = state.install_dir.clone();
    std::thread::Builder::new()
        .name("submixr-uninstall-worker".into())
        .spawn(move || {
            let res = execute_uninstall(&app, &install_dir, &request);
            st.busy.store(false, Ordering::SeqCst);
            if let Err(err) = res {
                emit_progress(&app, "error", 100, "卸载未完成", &err, None, None);
            }
        })
        .map_err(|e| {
            state.busy.store(false, Ordering::SeqCst);
            format!("启动卸载后台线程失败：{e}")
        })?;
    Ok(())
}

#[tauri::command]
fn installer_get_progress(state: tauri::State<'_, Arc<WizardState>>) -> InstallerProgressSnapshot {
    state.progress.lock().unwrap().clone()
}

#[tauri::command]
fn installer_launch_app_and_exit(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<WizardState>>,
    launch: bool,
) {
    if state.busy.load(Ordering::SeqCst) {
        return;
    }
    if launch && state.mode == "install" {
        let dir = state.final_install_dir.lock().unwrap().clone();
        let exe = dir.join("submixr-desktop.exe");
        if exe.exists() {
            // 经由 explorer.exe 派发启动请求，使主程序回归登录用户标准权限
            let _ = Command::new("explorer.exe").arg(&exe).spawn();
        }
    }
    if state.mode == "uninstall" {
        schedule_self_temp_cleanup();
    }
    app.exit(0);
}

#[tauri::command]
fn installer_close(app: tauri::AppHandle, state: tauri::State<'_, Arc<WizardState>>) {
    if state.busy.load(Ordering::SeqCst) {
        return;
    }
    if state.mode == "uninstall" {
        schedule_self_temp_cleanup();
    }
    app.exit(0);
}

#[tauri::command]
fn installer_minimize(app: tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("installer") {
        let _ = w.minimize();
    }
}

#[tauri::command]
fn installer_open_log_dir() -> Result<(), String> {
    let primary = std::env::var("ProgramData")
        .map(|pd| PathBuf::from(pd).join("Submixr").join("logs"))
        .ok();
    let fallback = crate::debug_log::log_dir();
    let dir = match primary {
        Some(p) if p.is_dir() => p,
        Some(p) => {
            if std::fs::create_dir_all(&p).is_ok() {
                p
            } else {
                fallback
            }
        }
        None => fallback,
    };
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(windows)]
    {
        let _ = Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败：{e}"))?;
    }
    Ok(())
}

/// 向导入口：分发卸载自举或启动单窗体 WebView2 安装/卸载 UI。
pub fn run(cli: InstallerCli) {
    if let InstallerCli::UninstallBootstrap = cli {
        run_uninstall_bootstrap();
        return;
    }

    let (mode, version, stage_dir, default_dir) = match cli {
        InstallerCli::Install { stage_dir, version } => {
            let def = query_reg_install_location()
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Submixr"));
            ("install".to_string(), version, Some(stage_dir), def)
        }
        InstallerCli::UninstallRun { install_dir } => {
            let ver = query_reg_display_version()
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            ("uninstall".to_string(), ver, None, install_dir)
        }
        InstallerCli::UninstallBootstrap => unreachable!(),
    };

    let wv2_dir = prepare_elevated_webview2_folder();
    let state = Arc::new(WizardState {
        mode: mode.clone(),
        version,
        stage_dir,
        install_dir: default_dir.clone(),
        busy: AtomicBool::new(false),
        final_install_dir: Mutex::new(default_dir),
        progress: Mutex::new(InstallerProgressSnapshot::idle()),
    });

    let mut ctx = tauri::generate_context!();
    ctx.config_mut().app.windows.clear();

    let res = tauri::Builder::default()
        .manage(Arc::clone(&state))
        .invoke_handler(tauri::generate_handler![
            get_system_theme,
            get_window_frame_info,
            installer_get_context,
            installer_check_usb_boot,
            installer_pick_directory,
            installer_create_restore_point,
            installer_start_install,
            installer_start_uninstall,
            installer_get_progress,
            installer_open_log_dir,
            installer_launch_app_and_exit,
            installer_close,
            installer_minimize,
        ])
        .setup(move |app| {
            let url = format!("index.html?view=installer&mode={mode}");
            let win10_rounded =
                window::needs_software_rounded_window(window::windows_build_number());
            let win = WebviewWindowBuilder::new(app, "installer", WebviewUrl::App(url.into()))
                .title("Submixr 安装向导")
                .inner_size(INSTALLER_WIN_W, INSTALLER_WIN_H)
                .decorations(false)
                .shadow(false)
                .maximizable(false)
                .transparent(win10_rounded)
                .resizable(false)
                .visible(false)
                .build()?;

            let wa = win.current_monitor().ok().flatten().map(|m| {
                let r = m.work_area();
                (
                    r.position.x,
                    r.position.y,
                    r.position.x + r.size.width as i32,
                    r.position.y + r.size.height as i32,
                )
            });
            let scale = win.scale_factor().unwrap_or(1.0);
            let desired_pw = (INSTALLER_WIN_W * scale).round() as i32;
            let desired_ph = (INSTALLER_WIN_H * scale).round() as i32;
            let margin_px = (16.0 * scale).round() as i32;
            let (cx, cy, cw, ch) =
                window::compute_workspace_centered(wa, desired_pw, desired_ph, margin_px);
            let _ = win.set_size(tauri::PhysicalSize::new(cw as u32, ch as u32));
            let _ = win.set_position(tauri::PhysicalPosition::new(cx, cy));
            window::install_frameless_chrome_guard(&win, window::WindowRole::Installer);
            let _ = window::apply_window_backdrop(
                &win,
                window::BackdropKind::None,
                !crate::theme::apps_use_light_theme(),
            );
            let _ = win.show();
            window::refresh_window_corners(&win);
            let _ = win.set_focus();
            Ok(())
        })
        .build(ctx);

    let res = match res {
        Ok(app) => {
            let guard_state = Arc::clone(&state);
            app.run(move |_app, event| {
                if let tauri::RunEvent::WindowEvent {
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } = event
                {
                    if guard_state.busy.load(Ordering::Acquire) {
                        api.prevent_close();
                    }
                }
            });
            Ok(())
        }
        Err(e) => Err(e),
    };

    if let Err(e) = res {
        eprintln!("[installer] 向导启动失败：{e}");
    }

    if let Some(dir) = wv2_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
}
