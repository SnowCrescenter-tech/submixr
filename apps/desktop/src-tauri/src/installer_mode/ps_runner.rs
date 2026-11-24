//! 安装/卸载向导内的 PowerShell 脚本流式执行器与 USB 启动安全预检。

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::driver_repair::summarize_driver_script_log;
use crate::platform::process::{resolve_64bit_powershell, CREATE_NO_WINDOW};
use crate::platform::time::unix_millis;
use crate::platform::win_str::read_console_lines;

use super::dto::UsbBootCheckDto;
use super::flows::emit_progress;
use super::win32_ops::append_installer_log_line;

/// 流式执行需要 `-ExitCodeFile` / `-LogFile` 协议的 PowerShell 脚本，实时向前端推送进度日志。
pub(super) fn run_powershell_streaming(
    app: &tauri::AppHandle,
    base_pct: u8,
    step_title: &str,
    script: &Path,
    extra_args: &[&str],
) -> Result<(i32, Option<String>), String> {
    let stamp = unix_millis();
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
        let s = summarize_driver_script_log(&log_text, &fb_parts.join("\n"));
        if s.is_empty() { None } else { Some(s) }
    };

    Ok((final_code, summary))
}

/// 执行 `UsbBootGuard.ps1` 检查当前系统是否从 USB/Windows To Go 介质启动。
pub(super) fn run_usb_boot_guard_script(script_path: &Path) -> UsbBootCheckDto {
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
