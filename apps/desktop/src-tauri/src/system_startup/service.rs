//! 启动状态实时探测、开机自启动/管理员自启策略应用与提权重启交接。

use std::path::PathBuf;

use serde::Serialize;

use windows::core::PCWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::app_settings::normalize_delay_secs;
use crate::platform::process::{current_user_sid, is_process_elevated};
use crate::platform::win_str::to_wide;

use super::backend::{
    clear_registry_autostart, create_scheduled_task_direct, delete_scheduled_task_direct,
    has_registry_autostart, query_scheduled_task, run_elevated_startup_helper,
    set_registry_autostart,
};

/// 暴露给前端的真实启动与权限状态快照。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StartupStatusDto {
    /// 当前 Submixr 主进程是否处于管理员权限上下文。
    pub is_elevated: bool,
    /// 开机自启动是否实际生效（注册表或计划任务其一存在）。
    pub autostart_enabled: bool,
    /// 是否以管理员权限开机自启（仅计划任务 `HighestAvailable` 为 `true`）。
    pub run_as_admin: bool,
    /// 开机延迟启动秒数（0 / 15 / 30）。
    pub delay_secs: u32,
    /// 当前底层承载模式：`"task_admin"` | `"task_user"` | `"registry"` | `"none"`。
    pub backend: String,
    /// 当前主程序绝对路径。
    pub exe_path: String,
}

/// 进程早期的 CLI 分流参数（`--apply-startup`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyStartupCli {
    /// 是否启用自启动。
    pub enable: bool,
    /// 是否要求最高管理员权限启动。
    pub run_as_admin: bool,
    /// 启动延迟秒数。
    pub delay_secs: u32,
    /// 目标用户 Windows SID。
    pub user_sid: Option<String>,
    /// 目标主程序绝对路径。
    pub exe_path: PathBuf,
}

/// 获取真实实时系统自启动与权限状态快照。
#[must_use]
pub fn get_startup_status() -> StartupStatusDto {
    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let is_elevated = is_process_elevated();

    if let Some(task) = query_scheduled_task() {
        return StartupStatusDto {
            is_elevated,
            autostart_enabled: true,
            run_as_admin: task.run_as_admin,
            delay_secs: task.delay_secs,
            backend: if task.run_as_admin {
                "task_admin".to_string()
            } else {
                "task_user".to_string()
            },
            exe_path,
        };
    }

    if has_registry_autostart() {
        return StartupStatusDto {
            is_elevated,
            autostart_enabled: true,
            run_as_admin: false,
            delay_secs: 0,
            backend: "registry".to_string(),
            exe_path,
        };
    }

    StartupStatusDto {
        is_elevated,
        autostart_enabled: false,
        run_as_admin: false,
        delay_secs: 0,
        backend: "none".to_string(),
        exe_path,
    }
}

/// 删除计划任务（根据任务级别及当前进程权限自动决定直连还是 UAC 提权执行）。
fn remove_scheduled_task_if_present(
    elevated: bool,
    sid: Option<&str>,
    exe_path: &PathBuf,
) -> Result<(), String> {
    if let Some(existing) = query_scheduled_task() {
        if existing.run_as_admin && !elevated {
            run_elevated_startup_helper(false, false, 0, sid, exe_path)?;
        } else if delete_scheduled_task_direct().is_err() && !elevated {
            run_elevated_startup_helper(false, false, 0, sid, exe_path)?;
        }
    }
    Ok(())
}

/// 应用开机自启动、管理员自启与延迟配置，执行后读回真实系统状态。
pub fn apply_startup_config(
    enabled: bool,
    run_as_admin: bool,
    delay_secs: u32,
) -> Result<StartupStatusDto, String> {
    let exe_path = std::env::current_exe().map_err(|e| format!("读取当前程序路径失败：{e}"))?;
    let delay = normalize_delay_secs(delay_secs);
    let admin = enabled && run_as_admin;
    let elevated = is_process_elevated();
    let sid = current_user_sid();

    if !enabled {
        clear_registry_autostart();
        remove_scheduled_task_if_present(elevated, sid.as_deref(), &exe_path)?;
        return Ok(get_startup_status());
    }

    // 情况 A：普通开机自启且无延迟 -> 用 HKCU\Run 零弹窗即时生效
    if !admin && delay == 0 {
        remove_scheduled_task_if_present(elevated, sid.as_deref(), &exe_path)?;
        set_registry_autostart(&exe_path)?;
        return Ok(get_startup_status());
    }

    // 情况 B：管理员权限自启或需要延迟启动 -> 使用 Windows 计划任务
    clear_registry_autostart();
    let user_id = sid
        .as_deref()
        .map(str::to_string)
        .or_else(|| std::env::var("USERNAME").ok())
        .ok_or_else(|| "无法读取当前登录用户标识".to_string())?;

    if admin && !elevated {
        run_elevated_startup_helper(true, true, delay, Some(&user_id), &exe_path)?;
    } else if create_scheduled_task_direct(&exe_path, &user_id, admin, delay).is_err() {
        if !elevated {
            run_elevated_startup_helper(true, admin, delay, Some(&user_id), &exe_path)?;
        } else {
            return create_scheduled_task_direct(&exe_path, &user_id, admin, delay)
                .map(|_| get_startup_status());
        }
    }

    Ok(get_startup_status())
}

/// 请求 UAC 立即以管理员权限重新拉起 Submixr 主程序，并在重启后打开指定工作区页签。
pub fn spawn_elevated_relaunch(open_tab: Option<&str>) -> Result<(), String> {
    if is_process_elevated() {
        return Ok(());
    }
    let cur_exe = std::env::current_exe().map_err(|e| format!("读取当前可执行路径失败：{e}"))?;
    let tab_flag = match open_tab {
        Some("apps") => "--open-apps",
        _ => "--open-settings",
    };
    let params = format!("{tab_flag} --wait-pid {}", std::process::id());
    let verb_w = to_wide("runas");
    let file_w = to_wide(&cur_exe.to_string_lossy());
    let params_w = to_wide(&params);

    // SAFETY: `ShellExecuteW` 的全部宽字符串参数生命周期覆盖调用。
    let rc = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(file_w.as_ptr()),
            PCWSTR(params_w.as_ptr()),
            None,
            SW_SHOWNORMAL,
        )
    };
    if (rc.0 as isize) <= 32 {
        return Err("已取消或未能授予管理员权限".into());
    }
    Ok(())
}

/// 在提权重启的新实例中等待旧实例完全退出（最多 `timeout_ms` 毫秒），防端口与托盘冲突。
pub fn wait_for_pid_exit(pid: u32, timeout_ms: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    // SAFETY: 打开并等待同步句柄，退出作用域前关闭。
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, timeout_ms);
            let _ = CloseHandle(h);
        }
    }
}

/// 卸载时彻底清理所有自启动项（注册表 + 计划任务）。
pub fn cleanup_autostart_on_uninstall() {
    clear_registry_autostart();
    let _ = delete_scheduled_task_direct();
}

/// 从命令行识别静默自启动配置子命令（`--apply-startup ...`）。
#[must_use]
pub fn parse_apply_startup_cli(args: &[String]) -> Option<ApplyStartupCli> {
    if !args.iter().any(|a| a == "--apply-startup") {
        return None;
    }
    let arg_val = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let enable = arg_val("--enable")
        .map(|v| v == "1" || v == "true")
        .unwrap_or(false);
    let run_as_admin = arg_val("--admin")
        .map(|v| v == "1" || v == "true")
        .unwrap_or(false);
    let delay_secs = arg_val("--delay")
        .and_then(|v| v.parse::<u32>().ok())
        .map(normalize_delay_secs)
        .unwrap_or(0);
    let user_sid = arg_val("--user-sid").filter(|s| !s.trim().is_empty());
    let exe_path = arg_val("--exe")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default();

    Some(ApplyStartupCli {
        enable,
        run_as_admin,
        delay_secs,
        user_sid,
        exe_path,
    })
}

/// 执行提权子命令并退出，返回 OS 退出码（0 = 成功，非 0 = 失败）。
#[must_use]
pub fn run_apply_startup_cli(cli: &ApplyStartupCli) -> i32 {
    if !cli.enable {
        let _ = delete_scheduled_task_direct();
        return 0;
    }
    let user_id = cli
        .user_sid
        .clone()
        .or_else(current_user_sid)
        .unwrap_or_default();
    if user_id.is_empty() || cli.exe_path.as_os_str().is_empty() {
        return 2;
    }
    match create_scheduled_task_direct(&cli.exe_path, &user_id, cli.run_as_admin, cli.delay_secs) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("[startup-helper] {e}");
            1
        }
    }
}
