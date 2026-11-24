//! 自制现代安装与卸载向导宿主运行时（替代旧版 NSIS 丑陋向导，彻底消除 32 位重定向与确认框溢出问题）。
//!
//! # 运行模式（由 `main()` 最早期 CLI 解析分流，不启动音频数据面/托盘）
//!
//! 1. `--setup-stage <stage_dir> [--version <ver>]`
//!    由极简 NSIS 提权自解压外壳拉起，释放源目录为 `<stage_dir>`。
//! 2. `--uninstall-mode`
//!    用户在开始菜单或“控制面板 -> 程序和功能”点击卸载时触发：
//!    将自身拷贝至 `%TEMP%\Submixr-Uninstall-<pid>.exe`（若非管理员则通过 UAC `runas` 提权）
//!    以 `--uninstall-runner "<install_dir>"` 拉起副本后立即退出，避免占用安装目录文件锁。
//! 3. `--uninstall-runner <install_dir>`
//!    在独立临时进程中展示卸载向导并安全删除安装目录与注册表。

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, CLSCTX_ALL,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, IShellLinkW, SHCreateItemFromParsingName,
    ShellExecuteW, ShellLink, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::driver_status;
use crate::window;

const UNINSTALL_REG_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Submixr";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INSTALLER_WIN_W: f64 = 720.0;
const INSTALLER_WIN_H: f64 = 540.0;

/// 安装/卸载 CLI 运行形态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallerCli {
    Install {
        stage_dir: PathBuf,
        version: String,
    },
    UninstallBootstrap,
    UninstallRun {
        install_dir: PathBuf,
    },
}

/// 从命令行参数识别向导模式（未匹配返回 `None`，进入正常托盘产品模式）。
#[must_use]
pub fn parse_installer_cli(args: &[String]) -> Option<InstallerCli> {
    if let Some(pos) = args.iter().position(|a| a == "--setup-stage") {
        if let Some(dir) = args.get(pos + 1).filter(|s| !s.trim().is_empty()) {
            let version = args
                .iter()
                .position(|a| a == "--version")
                .and_then(|i| args.get(i + 1))
                .cloned()
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            return Some(InstallerCli::Install {
                stage_dir: PathBuf::from(dir),
                version,
            });
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--uninstall-runner") {
        if let Some(dir) = args.get(pos + 1).filter(|s| !s.trim().is_empty()) {
            return Some(InstallerCli::UninstallRun {
                install_dir: PathBuf::from(dir),
            });
        }
    }
    if args.iter().any(|a| a == "--uninstall-mode") {
        return Some(InstallerCli::UninstallBootstrap);
    }
    None
}

/// 读取当前向导启动上下文（前端加载后拉取）。
#[derive(Debug, Clone, Serialize)]
pub struct InstallerContextDto {
    pub mode: String,
    pub version: String,
    pub default_install_dir: String,
    pub existing_install_dir: Option<String>,
    pub existing_version: Option<String>,
    pub driver_payload_available: bool,
    pub driver_installed: bool,
    pub is_admin: bool,
}

/// USB 启动安全检测结果（对应 `UsbBootGuard.ps1`）。
#[derive(Debug, Clone, Serialize)]
pub struct UsbBootCheckDto {
    /// `"ok"` | `"usb_boot"` | `"unknown"`
    pub status: String,
    pub exit_code: i32,
    pub summary: String,
    pub details: Vec<String>,
}

/// 系统恢复点创建结果。
#[derive(Debug, Clone, Serialize)]
pub struct RestorePointResultDto {
    pub ok: bool,
    pub message: String,
}

/// 前端提交的安装请求。
#[derive(Debug, Clone, Deserialize)]
pub struct InstallRequestDto {
    pub install_dir: String,
    pub install_driver: bool,
    pub risk_acknowledged: bool,
    pub create_desktop_shortcut: bool,
}

/// 前端提交的卸载请求。
#[derive(Debug, Clone, Deserialize)]
pub struct UninstallRequestDto {
    pub uninstall_driver: bool,
    pub risk_acknowledged: bool,
    pub purge_config: bool,
}

/// 异步进度/日志推送事件载荷。
#[derive(Debug, Clone, Serialize)]
pub struct InstallerProgressEvent {
    /// `"running"` | `"log"` | `"done"` | `"error"`
    pub kind: String,
    pub percent: u8,
    pub step_title: String,
    pub message: String,
    pub driver_installed: Option<bool>,
    pub warning: Option<String>,
}

/// 安装/卸载进度与日志状态快照（供前端主动轮询兜底，与事件推送 100% 同源）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InstallerProgressSnapshot {
    pub seq: u64,
    /// `"idle"` | `"running"` | `"log"` | `"done"` | `"error"`
    pub kind: String,
    pub percent: u8,
    pub step_title: String,
    pub message: String,
    pub driver_installed: Option<bool>,
    pub warning: Option<String>,
    pub logs: Vec<String>,
}

const MAX_PROGRESS_LOG_LINES: usize = 200;

impl InstallerProgressSnapshot {
    #[must_use]
    pub fn idle() -> Self {
        Self {
            seq: 0,
            kind: "idle".to_string(),
            percent: 0,
            step_title: String::new(),
            message: String::new(),
            driver_installed: None,
            warning: None,
            logs: Vec::new(),
        }
    }

    /// 重置为任务初始运行态（清空上一轮历史日志，序号从 1 起算）。
    pub fn begin_task(&mut self, percent: u8, step_title: &str, message: &str) {
        self.seq = 1;
        self.kind = "running".to_string();
        self.percent = percent;
        self.step_title = step_title.to_string();
        self.message = message.to_string();
        self.driver_installed = None;
        self.warning = None;
        self.logs.clear();
    }

    /// 写入一条进度更新并维护递增序列号与有界日志缓存。
    pub fn record(
        &mut self,
        kind: &str,
        percent: u8,
        step_title: &str,
        message: &str,
        driver_installed: Option<bool>,
        warning: Option<String>,
    ) {
        self.seq = self.seq.saturating_add(1);
        self.kind = kind.to_string();
        self.percent = percent;
        self.step_title = step_title.to_string();
        self.message = message.to_string();
        if driver_installed.is_some() {
            self.driver_installed = driver_installed;
        }
        if warning.is_some() {
            self.warning = warning;
        }
        if !message.is_empty() && kind != "done" {
            self.logs.push(format!("[{percent}%] {message}"));
            if self.logs.len() > MAX_PROGRESS_LOG_LINES {
                let overflow = self.logs.len() - MAX_PROGRESS_LOG_LINES;
                self.logs.drain(..overflow);
            }
        }
    }
}

/// 纯校验：检查安装请求是否合法并满足 USB 瞬断确认硬约束。
pub fn validate_install_request(req: &InstallRequestDto) -> Result<PathBuf, String> {
    let trimmed = req.install_dir.trim();
    if trimmed.is_empty() {
        return Err("安装目录不能为空".into());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err("请填写有效的绝对路径作为安装目录（如 C:\\Program Files\\Submixr）".into());
    }
    if req.install_driver && !req.risk_acknowledged {
        return Err("已勾选安装虚拟音频驱动，请先勾选确认「我已了解 USB 设备会短暂断开」".into());
    }
    Ok(path)
}

/// 纯校验：检查卸载请求是否满足 USB 瞬断确认硬约束。
pub fn validate_uninstall_request(req: &UninstallRequestDto) -> Result<(), String> {
    if req.uninstall_driver && !req.risk_acknowledged {
        return Err("已选择一并卸载虚拟音频驱动，请先勾选确认 USB 设备短暂断开提示".into());
    }
    Ok(())
}

/// 生成供控制面板 64 位注册表写入的卸载命令串。
#[must_use]
pub fn format_uninstall_string(install_dir: &Path) -> String {
    let exe = install_dir.join("submixr-desktop.exe");
    format!("\"{}\" --uninstall-mode", exe.display())
}

struct WizardState {
    mode: String,
    version: String,
    stage_dir: Option<PathBuf>,
    install_dir: PathBuf,
    busy: AtomicBool,
    final_install_dir: Mutex<PathBuf>,
    progress: Mutex<InstallerProgressSnapshot>,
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

    // 解决管理员 / Administrator Protection 模式下 WebView2 默认写 %LOCALAPPDATA% 被拒绝的问题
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
            let win = WebviewWindowBuilder::new(app, "installer", WebviewUrl::App(url.into()))
                .title("Submixr 安装向导")
                .inner_size(INSTALLER_WIN_W, INSTALLER_WIN_H)
                .decorations(false)
                .shadow(false)
                .maximizable(false)
                .transparent(true)
                .resizable(false)
                .visible(false)
                .build()?;

            // 居中放置并按屏幕工作区安全边界钳位，绝不溢出任何小屏或高 DPI 显示器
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
            let (cx, cy, cw, ch) = window::compute_workspace_centered(wa, desired_pw, desired_ph, margin_px);
            let _ = win.set_size(tauri::PhysicalSize::new(cw as u32, ch as u32));
            let _ = win.set_position(tauri::PhysicalPosition::new(cx, cy));
            // 剥离 Win10 WS_CAPTION/WS_SYSMENU 并屏蔽非客户区重绘，彻底消除原生关闭按钮重影
            window::install_frameless_chrome_guard(&win, window::WindowRole::Installer);
            // 向导保持无毛玻璃 SVG 背景，但显式启用 Win11 单一原生圆角消除双圆角
            let _ = window::apply_window_backdrop(&win, window::BackdropKind::None, !crate::apps_use_light_theme());
            let _ = win.show();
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

    // 清理临时 WebView2 用户数据目录（忽略占用报错）
    if let Some(dir) = wv2_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn run_uninstall_bootstrap() {
    let cur_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[uninstall] 读取当前可执行路径失败：{e}");
            return;
        }
    };
    let install_dir = cur_exe
        .parent()
        .map(Path::to_path_buf)
        .or_else(query_reg_install_location)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Submixr"));

    let temp_exe = std::env::temp_dir().join(format!("Submixr-Uninstall-{}.exe", std::process::id()));
    if let Err(e) = std::fs::copy(&cur_exe, &temp_exe) {
        eprintln!("[uninstall] 拷贝卸载辅助程序至临时目录失败：{e}");
        return;
    }

    let params = format!("--uninstall-runner \"{}\"", install_dir.display());
    if is_process_elevated() {
        let _ = Command::new(&temp_exe)
            .arg("--uninstall-runner")
            .arg(&install_dir)
            .spawn();
    } else {
        // 用 UAC 提权拉起临时副本，原进程立刻退出以解锁安装目录
        let verb = to_wide("runas");
        let file = to_wide(&temp_exe.to_string_lossy());
        let args = to_wide(&params);
        let rc = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR(args.as_ptr()),
                None,
                SW_SHOWNORMAL,
            )
        };
        if (rc.0 as isize) <= 32 {
            let _ = std::fs::remove_file(&temp_exe);
        }
    }
}

fn prepare_elevated_webview2_folder() -> Option<PathBuf> {
    let base = std::env::var("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base
        .join("Submixr")
        .join(format!("SetupWebView2-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dir);
        return Some(dir);
    }
    let fallback = std::env::temp_dir().join(format!("Submixr-SetupWV2-{}", std::process::id()));
    if std::fs::create_dir_all(&fallback).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &fallback);
        return Some(fallback);
    }
    None
}

// ---------------------------------------------------------------------------
// Tauri IPC 命令
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_system_theme() -> &'static str {
    if crate::apps_use_light_theme() {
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
    let guard_script = state
        .stage_dir
        .as_ref()
        .map(|s| s.join("UsbBootGuard.ps1"))
        .filter(|p| p.exists())
        .or_else(|| {
            let fallback = state.install_dir.join("UsbBootGuard.ps1");
            fallback.exists().then_some(fallback)
        });

    let Some(script_path) = guard_script else {
        return Ok(UsbBootCheckDto {
            status: "ok".into(),
            exit_code: 0,
            summary: "未附带 USB 启动检测脚本，跳过预检。".into(),
            details: Vec::new(),
        });
    };

    Ok(tauri::async_runtime::spawn_blocking(move || run_usb_boot_guard_script(&script_path))
        .await
        .map_err(|e| format!("检测任务调度失败：{e}"))?)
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
fn installer_start_install(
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
            // 经由 explorer.exe 派发启动请求，使主程序回归登录用户标准权限（非管理员上下文），避免与普通应用会话隔离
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

// ---------------------------------------------------------------------------
// 核心安装与卸载流程（纯后台线程）
// ---------------------------------------------------------------------------

fn append_installer_log_line(kind: &str, percent: u8, step_title: &str, message: &str) {
    if message.trim().is_empty() {
        return;
    }
    let clean = format!(
        "[{}][{percent}%][{kind}] {step_title}: {}",
        chrono_like_local_ts(),
        message.replace(['\r', '\n'], " ")
    );
    let mut dirs = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        dirs.push(PathBuf::from(pd).join("Submixr").join("logs"));
    }
    let app_logs = crate::debug_log::log_dir();
    if !dirs.contains(&app_logs) {
        dirs.push(app_logs);
    }
    let date = chrono_like_local_date();
    for dir in dirs {
        if std::fs::create_dir_all(&dir).is_ok() {
            let file_path = dir.join(format!("installer-{date}.log"));
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file_path)
            {
                use std::io::Write as _;
                let _ = writeln!(f, "{clean}");
            }
        }
    }
}

fn chrono_like_local_date() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let st = unsafe { GetLocalTime() };
        format!("{:04}{:02}{:02}", st.wYear, st.wMonth, st.wDay)
    }
    #[cfg(not(windows))]
    {
        "19700101".to_string()
    }
}

fn chrono_like_local_ts() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let st = unsafe { GetLocalTime() };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
        )
    }
    #[cfg(not(windows))]
    {
        "1970-01-01 00:00:00.000".to_string()
    }
}

fn emit_progress(
    app: &tauri::AppHandle,
    kind: &str,
    percent: u8,
    step_title: &str,
    message: &str,
    driver_installed: Option<bool>,
    warning: Option<String>,
) {
    append_installer_log_line(kind, percent, step_title, message);
    if let Some(st) = app.try_state::<Arc<WizardState>>() {
        if let Ok(mut guard) = st.progress.lock() {
            guard.record(kind, percent, step_title, message, driver_installed, warning.clone());
        }
    }
    let _ = app.emit(
        "installer-progress",
        InstallerProgressEvent {
            kind: kind.to_string(),
            percent,
            step_title: step_title.to_string(),
            message: message.to_string(),
            driver_installed,
            warning,
        },
    );
}

fn execute_install(
    app: &tauri::AppHandle,
    stage_dir: &Path,
    target_dir: &Path,
    version: &str,
    req: &InstallRequestDto,
) -> Result<(), String> {
    emit_progress(app, "running", 10, "正在停止旧版进程", "检查并结束运行中的 Submixr 主程序…", None, None);
    let killed = terminate_other_submixr_processes();
    if killed > 0 {
        emit_progress(
            app,
            "log",
            14,
            "正在停止旧版进程",
            &format!("已安全退出 {killed} 个正在运行的 Submixr 实例。"),
            None,
            None,
        );
    }

    emit_progress(
        app,
        "running",
        28,
        "正在复制应用程序文件",
        &format!("目标路径：{}", target_dir.display()),
        None,
        None,
    );
    std::fs::create_dir_all(target_dir)
        .map_err(|e| format!("无法创建安装目录 {}：{e}", target_dir.display()))?;

    let main_src = stage_dir.join("submixr-desktop.exe");
    let main_dst = target_dir.join("submixr-desktop.exe");
    if !main_src.exists() {
        return Err(format!("安装包缺少核心主程序：{}", main_src.display()));
    }
    std::fs::copy(&main_src, &main_dst)
        .map_err(|e| format!("复制主程序失败（请确认无杀毒拦截）：{e}"))?;

    for (src_name, dst_name) in [
        ("README.txt", "Submixr-README.txt"),
        ("THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"),
        ("LICENSE.txt", "LICENSE.txt"),
        ("UsbBootGuard.ps1", "UsbBootGuard.ps1"),
    ] {
        let s = stage_dir.join(src_name);
        if s.exists() {
            let _ = std::fs::copy(&s, target_dir.join(dst_name));
        }
    }

    let stage_driver = stage_dir.join("driver");
    let dst_driver = target_dir.join("driver");
    if stage_driver.is_dir() {
        copy_dir_flat(&stage_driver, &dst_driver)?;
        let install_ps1 = stage_dir.join("Install-Driver.ps1");
        if install_ps1.exists() {
            let _ = std::fs::copy(&install_ps1, dst_driver.join("Install-Driver.ps1"));
        }
        emit_progress(app, "log", 42, "正在复制应用程序文件", "已同步驱动验证集至 driver\\ 子目录。", None, None);
    }

    emit_progress(app, "running", 52, "正在创建快捷方式与卸载入口", "写入开始菜单与控制面板 64 位注册表…", None, None);
    let _ = std::fs::remove_file(target_dir.join("Uninstall.exe"));
    create_shortcuts(target_dir, req.create_desktop_shortcut)?;
    let size_kb = estimate_dir_size_kb(target_dir);
    let mut final_driver_ok = driver_status::detect_driver_installed();
    write_uninstall_registry(target_dir, version, size_kb, final_driver_ok)?;

    let mut warning_msg: Option<String> = None;

    if req.install_driver {
        emit_progress(
            app,
            "running",
            68,
            "正在部署虚拟音频驱动",
            "即将校验微软数字签名并配置虚拟音频驱动（USB 设备将短暂重连）…",
            None,
            None,
        );
        let script_path = dst_driver.join("Install-Driver.ps1");
        let fallback_script = stage_dir.join("Install-Driver.ps1");
        let chosen_script = if script_path.exists() {
            script_path
        } else {
            fallback_script
        };

        if !chosen_script.exists() {
            final_driver_ok = false;
            let _ = write_uninstall_registry(target_dir, version, size_kb, false);
            warning_msg = Some("安装源缺少驱动部署脚本，虚拟音频驱动未安装（单设备控音仍可用）。".into());
        } else {
            match run_powershell_streaming(
                app,
                72,
                "正在部署虚拟音频驱动",
                &chosen_script,
                &["-DriverDir", &dst_driver.to_string_lossy()],
            ) {
                Ok((0, _)) => {
                    let health = driver_status::probe_driver_health();
                    final_driver_ok = health.service_registered && health.vhci_interface_present;
                    let _ = write_uninstall_registry(target_dir, version, size_kb, final_driver_ok);
                    if final_driver_ok {
                        emit_progress(
                            app,
                            "log",
                            96,
                            "正在部署虚拟音频驱动",
                            "虚拟音频驱动与系统自检全部通过，USB 设备已恢复就绪。",
                            Some(true),
                            None,
                        );
                    } else {
                        let msg = format!(
                            "驱动部署脚本已执行，但在线设备接口尚未就绪（{}）。可尝试重启电脑或在设置中点击「一键修复」。",
                            health.summary
                        );
                        warning_msg = Some(msg.clone());
                        emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
                    }
                }
                Ok((3, _)) => {
                    final_driver_ok = false;
                    let _ = write_uninstall_registry(target_dir, version, size_kb, false);
                    let msg = "虚拟音频驱动包已写入系统，但缺少最新版 Microsoft Visual C++ Redistributable (x64) 运行库。请安装微软官方 VC++ x64 运行库后在 Submixr 设置中重试。".to_string();
                    warning_msg = Some(msg.clone());
                    emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
                }
                Ok((4, summary)) => {
                    final_driver_ok = false;
                    let _ = write_uninstall_registry(target_dir, version, size_kb, false);
                    let reason = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("原因：{s}"))
                        .unwrap_or_else(|| "请展开下方安装日志查看明细。".to_string());
                    let msg = format!(
                        "虚拟音频驱动节点自检未通过（{reason}）。您仍可使用单设备音控，或重启后在设置中点击「一键修复」。"
                    );
                    warning_msg = Some(msg.clone());
                    emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
                }
                Ok((5, _)) => {
                    final_driver_ok = false;
                    let _ = write_uninstall_registry(target_dir, version, size_kb, false);
                    let msg = "虚拟音频驱动已完成部署，需要重启电脑以激活虚拟音频通道（单设备音量与切换当前可直接使用）。".to_string();
                    warning_msg = Some(msg.clone());
                    emit_progress(app, "log", 95, "正在部署虚拟音频驱动", &msg, Some(false), None);
                }
                Ok((code, summary)) => {
                    final_driver_ok = false;
                    let _ = write_uninstall_registry(target_dir, version, size_kb, false);
                    let reason = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("：{s}"))
                        .unwrap_or_else(|| "（请点击下方「查看安装日志」或「打开日志文件夹」排查）".to_string());
                    let msg = format!(
                        "虚拟音频驱动未能完成安装（错误码 {code}）{reason}。单应用控音与默认设备切换不受影响。"
                    );
                    warning_msg = Some(msg.clone());
                    emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
                }
                Err(e) => {
                    final_driver_ok = false;
                    let _ = write_uninstall_registry(target_dir, version, size_kb, false);
                    let msg = format!("启动驱动部署任务失败：{e}");
                    warning_msg = Some(msg.clone());
                    emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
                }
            }
        }
    } else {
        emit_progress(
            app,
            "log",
            90,
            "跳过虚拟音频驱动",
            "未勾选虚拟音频驱动；可稍后重新运行安装程序补充安装。",
            Some(final_driver_ok),
            None,
        );
    }

    emit_progress(
        app,
        "done",
        100,
        "安装已完成",
        "Submixr 已成功安装并就绪。",
        Some(final_driver_ok),
        warning_msg,
    );
    Ok(())
}

fn execute_uninstall(
    app: &tauri::AppHandle,
    install_dir: &Path,
    req: &UninstallRequestDto,
) -> Result<(), String> {
    emit_progress(app, "running", 12, "正在停止运行中的 Submixr", "准备清理安装目录与快捷方式…", None, None);
    let _ = terminate_other_submixr_processes();

    let mut warning_msg: Option<String> = None;
    if req.uninstall_driver {
        emit_progress(
            app,
            "running",
            32,
            "正在卸载虚拟音频驱动",
            "正在断开虚拟音频通道并从系统卸载驱动组件（USB 设备将短暂重连）…",
            None,
            None,
        );
        let ps = install_dir.join("driver").join("Install-Driver.ps1");
        let drv_dir = install_dir.join("driver");
        if ps.exists() && drv_dir.is_dir() {
            match run_powershell_streaming(
                app,
                48,
                "正在卸载虚拟音频驱动",
                &ps,
                &["-Uninstall", "-DriverDir", &drv_dir.to_string_lossy()],
            ) {
                Ok((0, _)) => {
                    emit_progress(app, "log", 60, "正在卸载虚拟音频驱动", "已卸载 Submixr 关联虚拟音频驱动。", None, None);
                }
                Ok((code, summary)) => {
                    let tail = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("（{s}）"))
                        .unwrap_or_default();
                    warning_msg = Some(format!("驱动卸载返回状态码 {code}{tail}，可在设备管理器或日志中确认。"));
                }
                Err(e) => {
                    warning_msg = Some(format!("驱动卸载执行异常：{e}"));
                }
            }
        } else {
            // 兼容旧版 NSIS 装出的目录（未保留 Install-Driver.ps1 时读 usbip-win2 注册表回退）
            if let Some(uninst) = query_other_uninstall_string("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\usbip-win2") {
                emit_progress(app, "log", 48, "正在卸载虚拟音频驱动", &format!("执行：{uninst}"), None, None);
                let _ = Command::new("cmd.exe").args(["/C", &uninst]).creation_flags(CREATE_NO_WINDOW).status();
            } else {
                emit_progress(app, "log", 55, "正在卸载虚拟音频驱动", "未检测到可卸载的驱动脚本与记录，已跳过。", None, None);
            }
        }
    }

    emit_progress(app, "running", 72, "正在移除快捷方式与注册表", "清理开始菜单、公共桌面快捷方式与程序列表项…", None, None);
    remove_shortcuts();
    delete_uninstall_registry();
    crate::system_startup::cleanup_autostart_on_uninstall();

    if req.purge_config {
        emit_progress(app, "running", 84, "正在清理用户配置", "清除路由记忆、均衡器设定与日志目录…", None, None);
        if let Ok(appdata) = std::env::var("APPDATA") {
            let _ = std::fs::remove_dir_all(PathBuf::from(appdata).join("Submixr"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let _ = std::fs::remove_dir_all(PathBuf::from(local).join("Submixr"));
        }
    }

    emit_progress(
        app,
        "running",
        92,
        "正在删除安装目录",
        &format!("清理 {}", install_dir.display()),
        None,
        None,
    );
    if install_dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(install_dir) {
            warning_msg = Some(match warning_msg {
                Some(prev) => format!("{prev}；目录仍有残余文件被系统占用：{e}"),
                None => format!("部分文件正在被系统短暂占用，重启后可手动清理 {}：{e}", install_dir.display()),
            });
        }
    }

    emit_progress(
        app,
        "done",
        100,
        "卸载已完成",
        "Submixr 已从当前计算机移除。",
        Some(false),
        warning_msg,
    );
    Ok(())
}

fn run_usb_boot_guard_script(script_path: &Path) -> UsbBootCheckDto {
    let out = Command::new(resolve_64bit_powershell())
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script_path.to_string_lossy(),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    match out {
        Ok(o) => {
            let code = o.status.code().unwrap_or(2);
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            let details: Vec<String> = combined
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            let (status, summary) = match code {
                0 => ("ok", "系统磁盘检测通过（非 USB/Windows To Go 启动），可安全安装虚拟音频驱动。"),
                1 => (
                    "usb_boot",
                    "检测到当前 Windows 从 USB 介质启动：usbip-win2 已知会导致 USB 启动系统无法开机，已阻止本次安装。",
                ),
                _ => (
                    "unknown",
                    "无法可靠确认当前是否从内置硬盘启动：为避免触发驱动启动故障，已保守阻止安装。",
                ),
            };
            UsbBootCheckDto {
                status: status.into(),
                exit_code: code,
                summary: summary.into(),
                details,
            }
        }
        Err(e) => UsbBootCheckDto {
            status: "unknown".into(),
            exit_code: 2,
            summary: format!("无法启动 PowerShell 执行 USB 启动安全检查：{e}"),
            details: Vec::new(),
        },
    }
}

/// 按指定 Windows 代码页把字节解码为字符串。
#[cfg(windows)]
#[must_use]
pub fn decode_with_codepage(bytes: &[u8], codepage: u32) -> Option<String> {
    use windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};

    if bytes.is_empty() {
        return Some(String::new());
    }
    let _ = i32::try_from(bytes.len()).ok()?;
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    unsafe {
        let needed = MultiByteToWideChar(codepage, flags, bytes, None);
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(codepage, flags, bytes, Some(&mut wide));
        if written <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&wide[..written as usize]))
    }
}

/// 优先按 UTF-8 解码原生控制台输出；若含中文 OEM/ANSI（如 CP936 GBK）字节则自动通过 Win32 API 还原，
/// 杜绝 `BufRead::lines()` 在遇到非 UTF-8 字节时中断并丢弃全部后续错误日志。
#[must_use]
pub fn decode_console_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{CP_ACP, CP_OEMCP};
        if let Some(s) = decode_with_codepage(bytes, CP_OEMCP) {
            return s;
        }
        if let Some(s) = decode_with_codepage(bytes, CP_ACP) {
            return s;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn read_console_lines<R: std::io::Read, F>(stream: R, mut on_line: F)
where
    F: FnMut(&str),
{
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::with_capacity(512);
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                while buf.last().is_some_and(|&b| b == b'\r' || b == b'\n') {
                    buf.pop();
                }
                let decoded = decode_console_bytes(&buf);
                let t = decoded.trim();
                if !t.is_empty() {
                    on_line(t);
                }
            }
            Err(_) => break,
        }
    }
}

fn run_powershell_streaming(
    app: &tauri::AppHandle,
    base_pct: u8,
    step_title: &str,
    script: &Path,
    extra_args: &[&str],
) -> Result<(i32, Option<String>), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let pid = std::process::id();
    let exit_file = std::env::temp_dir().join(format!("submixr-inst-exit-{pid}-{stamp}.txt"));
    let log_file = std::env::temp_dir().join(format!("submixr-inst-log-{pid}-{stamp}.log"));
    let _ = std::fs::remove_file(&exit_file);
    let _ = std::fs::remove_file(&log_file);

    let exit_str = exit_file.to_string_lossy().into_owned();
    let log_str = log_file.to_string_lossy().into_owned();

    let mut cmd = Command::new(resolve_64bit_powershell());
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(extra_args)
        .args(["-ExitCodeFile", &exit_str, "-LogFile", &log_str])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().map_err(|e| format!("启动脚本失败：{e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let captured_err = Arc::new(Mutex::new(Vec::<String>::new()));
    let captured_out = Arc::new(Mutex::new(Vec::<String>::new()));

    let app_err = app.clone();
    let title_err = step_title.to_string();
    let cap_err_clone = Arc::clone(&captured_err);
    let err_handle = stderr.map(|s| {
        std::thread::spawn(move || {
            read_console_lines(s, |line| {
                if let Ok(mut g) = cap_err_clone.lock() {
                    g.push(line.to_string());
                }
                emit_progress(&app_err, "log", base_pct + 8, &title_err, line, None, None);
            });
        })
    });

    let mut cur_pct = base_pct;
    if let Some(out) = stdout {
        read_console_lines(out, |line| {
            if let Ok(mut g) = captured_out.lock() {
                g.push(line.to_string());
            }
            cur_pct = (cur_pct + 2).min(95);
            emit_progress(app, "log", cur_pct, step_title, line, None, None);
        });
    }
    if let Some(h) = err_handle {
        let _ = h.join();
    }

    let status = child.wait().map_err(|e| format!("等待驱动脚本结束失败：{e}"))?;
    let proc_code = status.code().unwrap_or(1);
    let file_code = std::fs::read_to_string(&exit_file)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok());
    let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
    let _ = std::fs::remove_file(&exit_file);
    let _ = std::fs::remove_file(&log_file);

    let final_code = file_code.unwrap_or(proc_code);
    if !log_text.trim().is_empty() {
        append_installer_log_line("log", base_pct + 10, "驱动脚本文本摘要", &log_text);
    }

    let summary = if final_code == 0 {
        None
    } else {
        let mut fb_parts = Vec::new();
        if let Ok(g) = captured_out.lock() {
            fb_parts.extend(g.iter().cloned());
        }
        if let Ok(g) = captured_err.lock() {
            fb_parts.extend(g.iter().cloned());
        }
        let s = crate::system_startup::summarize_driver_script_log(&log_text, &fb_parts.join("\n"));
        if s.is_empty() { None } else { Some(s) }
    };

    Ok((final_code, summary))
}

fn has_full_driver_payload(dir: &Path) -> bool {
    const REQ: &[&str] = &[
        "usbip2_ude.sys",
        "usbip2_ude.inf",
        "usbip2_ude.cat",
        "usbip2_filter.sys",
        "usbip2_filter.inf",
        "usbip2_filter.cat",
        "usbip.exe",
        "libusbip.dll",
        "resources.dll",
        "devnode.exe",
    ];
    dir.is_dir() && REQ.iter().all(|f| dir.join(f).is_file())
}

fn copy_dir_flat(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("创建目录 {} 失败：{e}", dst.display()))?;
    for entry in std::fs::read_dir(src)
        .map_err(|e| format!("读取驱动目录 {} 失败：{e}", src.display()))?
    {
        let entry = entry.map_err(|e| format!("遍历驱动文件失败：{e}"))?;
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name() {
                std::fs::copy(&p, dst.join(name))
                    .map_err(|e| format!("复制驱动文件 {} 失败：{e}", p.display()))?;
            }
        }
    }
    Ok(())
}

fn estimate_dir_size_kb(dir: &Path) -> u32 {
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file() {
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            } else if p.is_dir() {
                bytes += (estimate_dir_size_kb(&p) as u64) * 1024;
            }
        }
    }
    (bytes / 1024).min(u32::MAX as u64) as u32
}

fn terminate_other_submixr_processes() -> usize {
    let self_pid = std::process::id();
    let mut terminated = 0usize;
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return 0;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let len = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..len]);
                if pe.th32ProcessID != self_pid && name.eq_ignore_ascii_case("submixr-desktop.exe")
                {
                    if let Ok(proc_handle) = OpenProcess(
                        PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                        false,
                        pe.th32ProcessID,
                    ) {
                        let _ = TerminateProcess(proc_handle, 0);
                        let _ = WaitForSingleObject(proc_handle, 2_500);
                        let _ = CloseHandle(proc_handle);
                        terminated += 1;
                    }
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    terminated
}

fn resolve_64bit_powershell() -> PathBuf {
    if let Ok(root) = std::env::var("SystemRoot") {
        let ps = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if ps.exists() {
            return ps;
        }
    }
    PathBuf::from("powershell.exe")
}

fn is_process_elevated() -> bool {
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if windows::Win32::System::Threading::OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

fn pick_folder_dialog(initial_dir: &str) -> Option<String> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let init_ok = hr.is_ok();
        let res = (|| -> windows::core::Result<Option<String>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            let title = to_wide("选择 Submixr 安装目录");
            let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
            if !initial_dir.trim().is_empty() && Path::new(initial_dir).exists() {
                let wpath = to_wide(initial_dir);
                if let Ok(folder_item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wpath.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&folder_item);
                }
            }
            if dialog.Show(Some(HWND::default())).is_ok() {
                let item = dialog.GetResult()?;
                let pw: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH)?;
                let picked = pw.to_string().ok();
                CoTaskMemFree(Some(pw.0.cast()));
                return Ok(picked);
            }
            Ok(None)
        })();
        if init_ok {
            CoUninitialize();
        }
        res.ok().flatten()
    }
}

fn all_users_start_menu_dir() -> PathBuf {
    let prog_data = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
    PathBuf::from(prog_data).join(r"Microsoft\Windows\Start Menu\Programs\Submixr")
}

fn public_desktop_lnk() -> PathBuf {
    let public = std::env::var("PUBLIC").unwrap_or_else(|_| r"C:\Users\Public".into());
    PathBuf::from(public).join(r"Desktop\Submixr.lnk")
}

fn create_shortcuts(install_dir: &Path, desktop_shortcut: bool) -> Result<(), String> {
    let start_dir = all_users_start_menu_dir();
    std::fs::create_dir_all(&start_dir)
        .map_err(|e| format!("创建开始菜单文件夹失败：{e}"))?;

    let exe = install_dir.join("submixr-desktop.exe");
    create_shell_shortcut(
        &start_dir.join("Submixr.lnk"),
        &exe,
        "",
        install_dir,
        "Submixr 音频控制与多路分发",
    )?;
    create_shell_shortcut(
        &start_dir.join("卸载 Submixr.lnk"),
        &exe,
        "--uninstall-mode",
        install_dir,
        "卸载 Submixr",
    )?;
    if desktop_shortcut {
        let _ = create_shell_shortcut(
            &public_desktop_lnk(),
            &exe,
            "",
            install_dir,
            "Submixr 音频控制与多路分发",
        );
    }
    Ok(())
}

fn remove_shortcuts() {
    let _ = std::fs::remove_dir_all(all_users_start_menu_dir());
    let _ = std::fs::remove_file(public_desktop_lnk());
}

fn create_shell_shortcut(
    lnk_path: &Path,
    target: &Path,
    arguments: &str,
    work_dir: &Path,
    description: &str,
) -> Result<(), String> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let init_ok = hr.is_ok();
        let res = (|| -> Result<(), String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(ShellLink) 失败：{e}"))?;
            let w_target = to_wide(&target.to_string_lossy());
            let w_dir = to_wide(&work_dir.to_string_lossy());
            let w_args = to_wide(arguments);
            let w_desc = to_wide(description);

            link.SetPath(PCWSTR(w_target.as_ptr()))
                .map_err(|e| format!("SetPath 失败：{e}"))?;
            link.SetWorkingDirectory(PCWSTR(w_dir.as_ptr()))
                .map_err(|e| format!("SetWorkingDirectory 失败：{e}"))?;
            link.SetIconLocation(PCWSTR(w_target.as_ptr()), 0)
                .map_err(|e| format!("SetIconLocation 失败：{e}"))?;
            if !arguments.is_empty() {
                link.SetArguments(PCWSTR(w_args.as_ptr()))
                    .map_err(|e| format!("SetArguments 失败：{e}"))?;
            }
            link.SetDescription(PCWSTR(w_desc.as_ptr()))
                .map_err(|e| format!("SetDescription 失败：{e}"))?;

            let pf: IPersistFile = link
                .cast()
                .map_err(|e| format!("QueryInterface(IPersistFile) 失败：{e}"))?;
            let w_lnk = to_wide(&lnk_path.to_string_lossy());
            pf.Save(PCWSTR(w_lnk.as_ptr()), true)
                .map_err(|e| format!("保存快捷方式 {} 失败：{e}", lnk_path.display()))?;
            Ok(())
        })();
        if init_ok {
            CoUninitialize();
        }
        res
    }
}

fn write_uninstall_registry(
    install_dir: &Path,
    version: &str,
    estimated_size_kb: u32,
    driver_installed: bool,
) -> Result<(), String> {
    let subkey = to_wide(UNINSTALL_REG_SUBKEY);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE | KEY_WOW64_64KEY,
            None,
            &mut hkey,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("写入 64 位卸载注册表项失败（错误码 {:?}）", status));
    }

    let install_loc = install_dir.display().to_string();
    let uninstall_str = format_uninstall_string(install_dir);
    let icon_str = install_dir.join("submixr-desktop.exe").display().to_string();

    set_reg_sz(hkey, "DisplayName", "Submixr");
    set_reg_sz(hkey, "DisplayVersion", version);
    set_reg_sz(hkey, "Publisher", "Submixr");
    set_reg_sz(hkey, "InstallLocation", &install_loc);
    set_reg_sz(hkey, "UninstallString", &uninstall_str);
    set_reg_sz(hkey, "DisplayIcon", &icon_str);
    set_reg_dword(hkey, "NoModify", 1);
    set_reg_dword(hkey, "NoRepair", 1);
    set_reg_dword(hkey, "EstimatedSize", estimated_size_kb);
    set_reg_dword(hkey, "USBIP_INSTALLED", if driver_installed { 1 } else { 0 });

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    Ok(())
}

fn delete_uninstall_registry() {
    let subkey = to_wide(UNINSTALL_REG_SUBKEY);
    unsafe {
        let _ = RegDeleteKeyW(HKEY_LOCAL_MACHINE, PCWSTR(subkey.as_ptr()));
    }
}

fn query_reg_install_location() -> Option<PathBuf> {
    query_reg_sz_64(UNINSTALL_REG_SUBKEY, "InstallLocation")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

fn query_reg_display_version() -> Option<String> {
    query_reg_sz_64(UNINSTALL_REG_SUBKEY, "DisplayVersion").filter(|s| !s.trim().is_empty())
}

fn query_other_uninstall_string(subkey: &str) -> Option<String> {
    query_reg_sz_64(subkey, "UninstallString").filter(|s| !s.trim().is_empty())
}

fn query_reg_sz_64(subkey_str: &str, val_name: &str) -> Option<String> {
    let subkey = to_wide(subkey_str);
    let val = to_wide(val_name);
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ | KEY_WOW64_64KEY,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let mut buf_bytes = [0u16; 512];
        let mut byte_len = (buf_bytes.len() * 2) as u32;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(val.as_ptr()),
            None,
            None,
            Some(buf_bytes.as_mut_ptr().cast()),
            Some(&mut byte_len),
        );
        let _ = RegCloseKey(hkey);
        if rc != ERROR_SUCCESS || byte_len < 2 {
            return None;
        }
        let u16_len = (byte_len as usize) / 2;
        let slice = &buf_bytes[..u16_len.min(buf_bytes.len())];
        let trimmed = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..trimmed]))
    }
}

fn set_reg_sz(hkey: HKEY, name: &str, value: &str) {
    let wname = to_wide(name);
    let wval = to_wide(value);
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(wval.as_ptr().cast::<u8>(), wval.len() * std::mem::size_of::<u16>())
    };
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_SZ, Some(bytes));
    }
}

fn set_reg_dword(hkey: HKEY, name: &str, value: u32) {
    let wname = to_wide(name);
    let bytes = value.to_le_bytes();
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_DWORD, Some(&bytes));
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn schedule_self_temp_cleanup() {
    let Ok(cur) = std::env::current_exe() else {
        return;
    };
    let name = cur
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.starts_with("submixr-uninstall-") {
        let cmd = format!("ping -n 2 127.0.0.1 >nul & del /f /q \"{}\"", cur.display());
        let _ = Command::new("cmd.exe")
            .args(["/C", &cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_install_and_uninstall_cli_flags() {
        let install_args = vec![
            "submixr-desktop.exe".into(),
            "--setup-stage".into(),
            r"C:\Temp\stage".into(),
            "--version".into(),
            "0.2.0".into(),
        ];
        assert_eq!(
            parse_installer_cli(&install_args),
            Some(InstallerCli::Install {
                stage_dir: PathBuf::from(r"C:\Temp\stage"),
                version: "0.2.0".into(),
            })
        );

        let boot_args = vec!["submixr-desktop.exe".into(), "--uninstall-mode".into()];
        assert_eq!(
            parse_installer_cli(&boot_args),
            Some(InstallerCli::UninstallBootstrap)
        );

        let run_args = vec![
            "Submixr-Uninstall-123.exe".into(),
            "--uninstall-runner".into(),
            r"C:\Program Files\Submixr".into(),
        ];
        assert_eq!(
            parse_installer_cli(&run_args),
            Some(InstallerCli::UninstallRun {
                install_dir: PathBuf::from(r"C:\Program Files\Submixr"),
            })
        );

        let normal_args = vec!["submixr-desktop.exe".into()];
        assert_eq!(parse_installer_cli(&normal_args), None);
    }

    #[test]
    fn install_request_requires_risk_ack_only_when_driver_selected() {
        let without_ack_with_driver = InstallRequestDto {
            install_dir: r"C:\Program Files\Submixr".into(),
            install_driver: true,
            risk_acknowledged: false,
            create_desktop_shortcut: true,
        };
        assert!(validate_install_request(&without_ack_with_driver).is_err());

        let without_ack_without_driver = InstallRequestDto {
            install_dir: r"C:\Program Files\Submixr".into(),
            install_driver: false,
            risk_acknowledged: false,
            create_desktop_shortcut: false,
        };
        assert!(validate_install_request(&without_ack_without_driver).is_ok());

        let relative_path = InstallRequestDto {
            install_dir: r"Submixr".into(),
            install_driver: false,
            risk_acknowledged: false,
            create_desktop_shortcut: false,
        };
        assert!(validate_install_request(&relative_path).is_err());
    }

    #[test]
    fn uninstall_request_requires_risk_ack_when_driver_removal_selected() {
        let bad = UninstallRequestDto {
            uninstall_driver: true,
            risk_acknowledged: false,
            purge_config: false,
        };
        assert!(validate_uninstall_request(&bad).is_err());

        let keep_driver = UninstallRequestDto {
            uninstall_driver: false,
            risk_acknowledged: false,
            purge_config: true,
        };
        assert!(validate_uninstall_request(&keep_driver).is_ok());
    }

    #[test]
    fn uninstall_registry_command_quotes_path() {
        let p = PathBuf::from(r"C:\Program Files\Submixr");
        assert_eq!(
            format_uninstall_string(&p),
            "\"C:\\Program Files\\Submixr\\submixr-desktop.exe\" --uninstall-mode"
        );
    }

    #[test]
    fn progress_snapshot_records_logs_and_caps_history() {
        let mut snap = InstallerProgressSnapshot::idle();
        assert_eq!(snap.seq, 0);
        assert_eq!(snap.kind, "idle");

        snap.begin_task(5, "初始化", "校验路径");
        assert_eq!(snap.seq, 1);
        assert_eq!(snap.kind, "running");
        assert!(snap.logs.is_empty());

        for i in 0..210 {
            snap.record(
                "log",
                50,
                "执行中",
                &format!("步骤日志 #{i}"),
                None,
                None,
            );
        }
        assert_eq!(snap.seq, 211);
        assert_eq!(snap.logs.len(), MAX_PROGRESS_LOG_LINES);
        assert_eq!(snap.logs.first().unwrap(), "[50%] 步骤日志 #10");
        assert_eq!(snap.logs.last().unwrap(), "[50%] 步骤日志 #209");

        snap.record(
            "done",
            100,
            "安装已完成",
            "Submixr 已成功安装并就绪。",
            Some(true),
            Some("测试提示".into()),
        );
        assert_eq!(snap.seq, 212);
        assert_eq!(snap.kind, "done");
        assert_eq!(snap.driver_installed, Some(true));
        assert_eq!(snap.warning.as_deref(), Some("测试提示"));
        assert_eq!(snap.logs.len(), MAX_PROGRESS_LOG_LINES);
    }

    #[test]
    fn decode_console_preserves_utf8_and_gbk_bytes_without_dropping() {
        let utf8 = "正常中文提示 line2".as_bytes();
        assert_eq!(decode_console_bytes(utf8), "正常中文提示 line2");

        // GBK/CP936 编码的 "找不到" 接 ASCII ": InstanceId"
        let gbk = [0xD5u8, 0xD2, 0xB2, 0xBB, 0xB5, 0xBD, b':', b' ', b'I', b'D'];
        #[cfg(windows)]
        {
            assert_eq!(
                decode_with_codepage(&gbk, 936).as_deref(),
                Some("找不到: ID")
            );
            let decoded = decode_console_bytes(&gbk);
            assert!(decoded.ends_with(": ID"), "绝不能因前段非 UTF-8 字节丢失后续信息");
        }
        let cursor = std::io::Cursor::new(b"\xd5\xd2\nnext_line\n".to_vec());
        let mut lines = Vec::new();
        read_console_lines(cursor, |l| lines.push(l.to_string()));
        assert_eq!(lines.len(), 2, "遇到非 UTF-8 行后不得终止后续管道行读取");
        assert_eq!(lines[1], "next_line");
    }
}
