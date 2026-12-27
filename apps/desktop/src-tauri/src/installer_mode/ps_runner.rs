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

/// 从 `UsbBootGuard.ps1` 原始控制台输出中提取字段并格式化为干净可读的中文磁盘摘要，
/// 彻底剔除 `========` 分隔线与冗余横幅文本。
#[must_use]
pub(crate) fn format_usb_boot_details(status: &str, raw_output: &str) -> Vec<String> {
    let mut bus_type: Option<String> = None;
    let mut interface_type: Option<String> = None;
    let mut model: Option<String> = None;
    let mut reason: Option<String> = None;
    let mut fallback_lines: Vec<String> = Vec::new();

    for raw in raw_output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // 过滤纯分隔线（如 ========、--------）及脚手架标题
        if line.chars().all(|c| matches!(c, '=' | '-' | '_' | '*' | '─' | '═')) {
            continue;
        }
        if line.contains("Submixr 安装前置检查")
            || line == "诊断明细："
            || line.starts_with("结论：")
            || line.starts_with("说明：")
            || line.starts_with("出于安全考虑")
            || line.starts_with("检测失败时保守处理")
        {
            continue;
        }

        if let Some(val) = extract_kv_value(line, "BusType (Get-Disk)")
            .or_else(|| extract_kv_value(line, "BusType"))
        {
            if !val.starts_with('<') && !val.is_empty() {
                bus_type = Some(val);
            }
            continue;
        }
        if let Some(val) = extract_kv_value(line, "InterfaceType") {
            if !val.starts_with('<') && !val.is_empty() {
                interface_type = Some(val);
            }
            continue;
        }
        if let Some(val) = extract_kv_value(line, "Model") {
            if !val.is_empty() {
                model = Some(val);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("原因：") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                reason = Some(trimmed.to_string());
            }
            continue;
        }
        // 过滤普通技术键值行，仅保留异常报错文本作为 unknown 兜底
        if !line.contains('=') {
            fallback_lines.push(line.to_string());
        }
    }

    let mut out = Vec::new();
    match status {
        "ok" => {
            let bus_label = bus_type
                .as_deref()
                .or(interface_type.as_deref())
                .unwrap_or("内置");
            out.push(format!("系统盘检测：{bus_label} 本地磁盘（校验通过）"));
            if let Some(m) = model {
                out.push(format!("系统盘型号：{m}"));
            }
        }
        "usb_boot" => {
            let bus_label = bus_type
                .as_deref()
                .or(interface_type.as_deref())
                .unwrap_or("USB");
            out.push(format!(
                "系统盘检测：{bus_label} 外置介质（已禁用虚拟驱动，仅支持基础版）"
            ));
            if let Some(r) = reason {
                out.push(r);
            }
        }
        _ => {
            out.push("系统盘检测：无法确认系统盘总线类型（仅支持安装基础版）".to_string());
            if let Some(r) = reason {
                out.push(r);
            } else if let Some(first_err) = fallback_lines.into_iter().next() {
                out.push(first_err);
            }
        }
    }
    out
}

fn extract_kv_value(line: &str, key: &str) -> Option<String> {
    // 兼容 `BusType (Get-Disk) = NVMe` 与 `SystemDisk: BusType=NVMe, IsSystem=True` 两种格式
    if let Some((lhs, rhs)) = line.split_once('=') {
        if lhs.trim().eq_ignore_ascii_case(key) {
            return Some(rhs.trim().to_string());
        }
    }
    let needle = format!("{key}=");
    if let Some(idx) = line.find(&needle) {
        let rest = &line[idx + needle.len()..];
        let val = rest.split([',', ';', ')']).next().unwrap_or(rest).trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    None
}

/// 执行 `UsbBootGuard.ps1` 检查当前系统是否从 USB/Windows To Go 介质启动。
pub fn run_usb_boot_guard_script(script_path: &Path) -> UsbBootCheckDto {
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
            let (status, summary) = match code {
                0 => (
                    "ok",
                    "系统磁盘检测通过（非 USB / Windows To Go 启动），可安全安装虚拟音频驱动。",
                ),
                1 => (
                    "usb_boot",
                    "检测到当前 Windows 从 USB 介质启动：为防止触发系统启动故障，已禁用虚拟音频驱动，仅支持安装基础版。",
                ),
                _ => (
                    "unknown",
                    "无法可靠确认当前系统盘类型：出于安全原则已禁用虚拟音频驱动，仅支持安装基础版。",
                ),
            };
            let details = format_usb_boot_details(status, &combined);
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
            summary: format!("无法启动 PowerShell 执行系统盘类型检查（仅支持安装基础版）：{e}"),
            details: vec!["系统盘检测：无法启动检测脚本（仅支持安装基础版）".to_string()],
        },
    }
}
