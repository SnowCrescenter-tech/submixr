//! 开机自启动底层后端操作：HKCU\Run 注册表项与 Windows 计划任务查询/写删/提权助手。

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::app_settings::normalize_delay_secs;
use crate::platform::process::{shell_execute_runas_wait, CREATE_NO_WINDOW};
use crate::platform::registry::query_reg_sz;
use crate::platform::win_str::to_wide;

use super::task_xml::{build_task_xml, decode_schtasks_output, parse_task_xml, write_utf16_le_bom, TaskXmlInfo};

/// Windows 计划任务名称（位于任务计划程序根目录 `\SubmixrAutoStart`）。
pub const SUBMIXR_TASK_NAME: &str = "SubmixrAutoStart";
const RUN_REG_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "Submixr";

/// 进程级计划任务查询缓存（避免每次打开设置页重复拉起 `schtasks.exe` 子进程；写/删/提权操作自动失效）。
static SCHEDULED_TASK_CACHE: Mutex<Option<Option<TaskXmlInfo>>> = Mutex::new(None);

fn invalidate_scheduled_task_cache() {
    if let Ok(mut guard) = SCHEDULED_TASK_CACHE.lock() {
        *guard = None;
    }
}

fn query_scheduled_task_uncached() -> Option<TaskXmlInfo> {
    let out = Command::new("schtasks.exe")
        .args(["/Query", "/TN", SUBMIXR_TASK_NAME, "/XML"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let xml = decode_schtasks_output(&out.stdout);
    Some(parse_task_xml(&xml))
}

/// 查询 `\SubmixrAutoStart` 计划任务是否存在及配置参数（带内存缓存，写入或删除时自动失效）。
pub(super) fn query_scheduled_task() -> Option<TaskXmlInfo> {
    if let Ok(guard) = SCHEDULED_TASK_CACHE.lock() {
        if let Some(ref cached) = *guard {
            return cached.clone();
        }
    }
    let info = query_scheduled_task_uncached();
    if let Ok(mut guard) = SCHEDULED_TASK_CACHE.lock() {
        *guard = Some(info.clone());
    }
    info
}

/// 检查 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Submixr` 是否存在非空项。
pub(super) fn has_registry_autostart() -> bool {
    query_reg_sz(HKEY_CURRENT_USER, RUN_REG_SUBKEY, RUN_VALUE_NAME, false)
        .is_some_and(|v| !v.is_empty())
}

/// 在当前用户注册表写入普通自启动项（零 UAC 弹窗、无延迟）。
pub(super) fn set_registry_autostart(exe_path: &Path) -> Result<(), String> {
    let subkey = to_wide(RUN_REG_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
    let val_str = format!("\"{}\" --autostart", exe_path.display());
    let wide_val = to_wide(&val_str);
    // SAFETY: 注册表句柄在函数返回前关闭；宽字符缓冲区以 `\0` 结尾。
    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("打开开机启动注册表项失败：错误码 {}", rc.0));
        }
        let bytes: &[u8] =
            std::slice::from_raw_parts(wide_val.as_ptr().cast::<u8>(), wide_val.len() * 2);
        let rc2 = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        if rc2 != ERROR_SUCCESS {
            return Err(format!("写入开机启动注册表失败：错误码 {}", rc2.0));
        }
    }
    Ok(())
}

/// 清理当前用户注册表里的开机自启动项。
pub(super) fn clear_registry_autostart() {
    let subkey = to_wide(RUN_REG_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
    // SAFETY: 句柄立即关闭，键值名为有效 `\0` 结尾宽串。
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_WRITE,
            &mut hkey,
        ) == ERROR_SUCCESS
        {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

/// 直接以当前权限上下文创建或覆盖 `\SubmixrAutoStart` 计划任务。
pub(super) fn create_scheduled_task_direct(
    exe_path: &Path,
    user_id: &str,
    run_as_admin: bool,
    delay_secs: u32,
) -> Result<(), String> {
    let xml = build_task_xml(exe_path, user_id, run_as_admin, delay_secs);
    let tmp = std::env::temp_dir().join(format!("submixr-task-{}.xml", std::process::id()));
    write_utf16_le_bom(&tmp, &xml)?;
    let out = Command::new("schtasks.exe")
        .args(["/Create", "/TN", SUBMIXR_TASK_NAME, "/XML"])
        .arg(&tmp)
        .arg("/F")
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let _ = std::fs::remove_file(&tmp);
    invalidate_scheduled_task_cache();
    match out {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            let msg = if err.is_empty() {
                String::from_utf8_lossy(&o.stdout).trim().to_string()
            } else {
                err
            };
            Err(if msg.is_empty() {
                format!("创建计划任务失败（退出码 {:?}）", o.status.code())
            } else {
                format!("创建计划任务失败：{msg}")
            })
        }
        Err(e) => Err(format!("无法启动 schtasks.exe：{e}")),
    }
}

/// 删除 `\SubmixrAutoStart` 计划任务（不存在时视为成功）。
pub(super) fn delete_scheduled_task_direct() -> Result<(), String> {
    let out = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", SUBMIXR_TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法执行 schtasks /Delete：{e}"))?;
    invalidate_scheduled_task_cache();
    if out.status.success() || query_scheduled_task_uncached().is_none() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() {
        format!("删除计划任务失败（退出码 {:?}）", out.status.code())
    } else {
        err
    })
}

/// 通过 `ShellExecuteExW("runas")` 运行当前 exe 的 `--apply-startup` 子命令并等待退出。
pub(super) fn run_elevated_startup_helper(
    enable: bool,
    run_as_admin: bool,
    delay_secs: u32,
    user_sid: Option<&str>,
    exe_path: &Path,
) -> Result<(), String> {
    let cur_exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败：{e}"))?;
    let mut args = format!(
        "--apply-startup --enable {} --admin {} --delay {} --exe \"{}\"",
        u8::from(enable),
        u8::from(run_as_admin),
        normalize_delay_secs(delay_secs),
        exe_path.display()
    );
    if let Some(sid) = user_sid {
        args.push_str(&format!(" --user-sid \"{sid}\""));
    }

    let exit_code = shell_execute_runas_wait(
        &cur_exe,
        &args,
        SW_HIDE.0,
        15_000,
        "startup",
        "已取消管理员授权，未更改启动设置",
        "等待管理员配置任务完成超时",
    )?;
    invalidate_scheduled_task_cache();
    if exit_code != 0 {
        crate::debug_log::error(
            "startup",
            format!("管理员配置助手返回失败码 {exit_code}"),
        );
        return Err(format!("管理员配置助手返回失败码 {exit_code}"));
    }
    crate::debug_log::info(
        "startup",
        format!(
            "已通过 UAC 助手应用启动设置：enable={enable} admin={run_as_admin} delay={delay_secs}"
        ),
    );
    Ok(())
}
