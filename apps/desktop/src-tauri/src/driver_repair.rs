//! 虚拟音频驱动修复载荷校验、PowerShell 提权执行器与退出码/日志分析工具。
//!
//! 抽离自 `system_startup` 与 `installer_mode` 的交叉函数，彻底解除两者的循环依赖。

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::platform::process::{
    is_process_elevated, resolve_64bit_powershell, shell_execute_runas_wait, CREATE_NO_WINDOW,
};
use crate::platform::time::unix_millis;
use crate::platform::win_str::decode_console_bytes;

/// `Install-Driver.ps1` 所必需的全部 10 项随包驱动二进制/脚本载荷。
pub const REQUIRED_DRIVER_PAYLOAD: &[&str] = &[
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

/// 检查指定目录是否包含完整的 10 项驱动部署载荷。
#[must_use]
pub fn has_full_driver_payload(dir: &Path) -> bool {
    dir.is_dir() && REQUIRED_DRIVER_PAYLOAD.iter().all(|f| dir.join(f).is_file())
}

/// 按 Win32 `CommandLineToArgvW` 规则转义单个命令行参数（正确处理空格、引号及尾随反斜杠）。
#[must_use]
pub fn quote_ps_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\r', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 4);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// 剥离 `[yyyy-mm-dd HH:MM:SS.fff][LEVEL]` 前缀，便于提炼人类可读的错误摘要。
fn strip_driver_log_prefix(line: &str) -> &str {
    let s = line.trim();
    if let Some(after_ts) = s.strip_prefix('[') {
        if let Some(idx1) = after_ts.find("][") {
            let rest = &after_ts[idx1 + 2..];
            if let Some(idx2) = rest.find(']') {
                return rest[idx2 + 1..].trim();
            }
        }
    }
    s
}

/// 从驱动脚本 UTF-8 日志与备用输出中提炼简洁故障摘要。
#[must_use]
pub fn summarize_driver_script_log(log_text: &str, fallback_output: &str) -> String {
    let source = if !log_text.trim().is_empty() {
        log_text
    } else {
        fallback_output
    };
    let mut error_lines: Vec<String> = Vec::new();
    let mut tail_lines: Vec<String> = Vec::new();

    for raw in source.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains("[EXIT]") {
            continue;
        }
        let clean = strip_driver_log_prefix(trimmed)
            .trim_start_matches("!!")
            .trim()
            .to_string();
        if clean.is_empty() {
            continue;
        }
        let is_err = trimmed.contains("[ERROR]")
            || trimmed.contains("[STACK]")
            || trimmed.starts_with("!!")
            || clean.contains("失败")
            || clean.contains("异常")
            || clean.contains("缺少")
            || clean.contains("PropertyNotFound")
            || clean.contains("ERR:");
        if is_err {
            error_lines.push(clean.clone());
        }
        tail_lines.push(clean);
    }

    let picked: Vec<String> = if !error_lines.is_empty() {
        error_lines
            .into_iter()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    } else {
        tail_lines
            .into_iter()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    };

    let joined = picked.join("；");
    const MAX_CHARS: usize = 300;
    if joined.chars().count() > MAX_CHARS {
        let cut: String = joined.chars().take(MAX_CHARS).collect();
        format!("{cut}…")
    } else {
        joined
    }
}

/// 将驱动部署/修复脚本的完整输出转发写入结构化调试日志系统。
pub fn flush_script_log_to_debug_log(log_text: &str, fallback_output: &str) {
    let source = if !log_text.trim().is_empty() {
        log_text
    } else {
        fallback_output
    };
    for raw in source.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains("[ERROR]") || trimmed.contains("[STACK]") || trimmed.starts_with("!!") {
            crate::debug_log::warn("driver-script", trimmed);
        } else {
            crate::debug_log::info("driver-script", trimmed);
        }
    }
}

/// 在管理员权限上下文中执行 64 位 PowerShell 脚本，通过 `-ExitCodeFile` 与 `-LogFile` 完整回传退出码与执行日志。
pub fn run_elevated_powershell_script(
    script: &Path,
    extra_args: &[&str],
) -> Result<(i32, String), String> {
    let ps_exe = resolve_64bit_powershell();
    let stamp = unix_millis();
    let pid = std::process::id();
    let exit_file = std::env::temp_dir().join(format!("submixr-ps-exit-{pid}-{stamp}.txt"));
    let log_file = std::env::temp_dir().join(format!("submixr-ps-log-{pid}-{stamp}.log"));
    let _ = std::fs::remove_file(&exit_file);
    let _ = std::fs::remove_file(&log_file);

    let exit_str = exit_file.to_string_lossy().into_owned();
    let log_str = log_file.to_string_lossy().into_owned();

    if is_process_elevated() {
        crate::debug_log::info(
            "driver",
            format!("当前进程已提权，直接执行修复脚本：{}", script.display()),
        );
        let mut cmd = Command::new(&ps_exe);
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script)
            .args(extra_args)
            .args(["-ExitCodeFile", &exit_str, "-LogFile", &log_str])
            .creation_flags(CREATE_NO_WINDOW);
        let out = cmd.output().map_err(|e| format!("启动 PowerShell 失败：{e}"))?;
        let raw_fallback = format!(
            "{}\n{}",
            decode_console_bytes(&out.stdout),
            decode_console_bytes(&out.stderr)
        );
        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        let file_code = std::fs::read_to_string(&exit_file)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok());
        let _ = std::fs::remove_file(&exit_file);
        let _ = std::fs::remove_file(&log_file);

        flush_script_log_to_debug_log(&log_text, &raw_fallback);
        let proc_code = out.status.code().unwrap_or(1);
        let final_code = file_code.unwrap_or(proc_code);
        if file_code.is_none() && final_code != 0 {
            crate::debug_log::warn(
                "driver",
                format!(
                    "脚本未写入 ExitCodeFile，直接按进程退出码 {proc_code} 处理（可能被策略阻断或异常中止）"
                ),
            );
        }
        let summary = summarize_driver_script_log(&log_text, &raw_fallback);
        crate::debug_log::info(
            "driver",
            format!("修复脚本执行结束：exit={final_code} 摘要={summary}"),
        );
        return Ok((final_code, summary));
    }

    let mut arg_parts = vec![
        "-NoProfile".to_string(),
        "-ExecutionPolicy".to_string(),
        "Bypass".to_string(),
        "-File".to_string(),
        quote_ps_arg(&script.to_string_lossy()),
    ];
    for a in extra_args {
        arg_parts.push(quote_ps_arg(a));
    }
    arg_parts.push("-ExitCodeFile".to_string());
    arg_parts.push(quote_ps_arg(&exit_str));
    arg_parts.push("-LogFile".to_string());
    arg_parts.push(quote_ps_arg(&log_str));
    let params = arg_parts.join(" ");

    crate::debug_log::info(
        "driver",
        format!("请求 UAC 提权执行驱动修复脚本：{} {params}", ps_exe.display()),
    );

    let code_res = shell_execute_runas_wait(
        &ps_exe,
        &params,
        SW_HIDE.0,
        180_000,
        "driver",
        "已取消管理员权限授权，未执行驱动修复",
        "等待驱动修复完成超时（180 秒）",
    );
    let proc_exit = match code_res {
        Ok(c) => c as i32,
        Err(err) => {
            let _ = std::fs::remove_file(&exit_file);
            let _ = std::fs::remove_file(&log_file);
            return Err(err);
        }
    };

    let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
    let file_code = std::fs::read_to_string(&exit_file)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok());
    let _ = std::fs::remove_file(&exit_file);
    let _ = std::fs::remove_file(&log_file);

    flush_script_log_to_debug_log(&log_text, "");
    let final_code = file_code.unwrap_or(proc_exit);
    if file_code.is_none() && final_code != 0 {
        crate::debug_log::warn(
            "driver",
            format!("UAC 脚本未写入 ExitCodeFile（proc_exit={proc_exit}），请排查系统策略或安全拦截"),
        );
    }
    let summary = summarize_driver_script_log(&log_text, "");
    crate::debug_log::info(
        "driver",
        format!("UAC 驱动修复脚本完成：exit={final_code} 摘要={summary}"),
    );
    Ok((final_code, summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_ps_arg_handles_spaces_quotes_and_trailing_backslashes() {
        assert_eq!(quote_ps_arg(r"C:\Submixr\driver"), r"C:\Submixr\driver");
        assert_eq!(
            quote_ps_arg(r"C:\Program Files\Submixr\driver"),
            r#""C:\Program Files\Submixr\driver""#
        );
        assert_eq!(
            quote_ps_arg(r"C:\Program Files\Submixr\driver\"),
            r#""C:\Program Files\Submixr\driver\\""#
        );
        assert_eq!(
            quote_ps_arg(r#"bad "arg" here"#),
            r#""bad \"arg\" here""#
        );
    }

    #[test]
    fn summarize_driver_script_log_prefers_errors() {
        let log = "\
[2026-11-24 14:00:00.000][STEP] 部署驱动包\n\
[2026-11-24 14:00:00.500][OK] usbip2_filter 已安装\n\
[2026-11-24 14:00:01.000][ERROR] Install-Driver.ps1 第 724 行发生异常：找不到属性 InstanceId\n\
[2026-11-24 14:00:01.005][EXIT] 脚本结束，退出码=1\n";
        let sum = summarize_driver_script_log(log, "");
        assert!(sum.contains("找不到属性 InstanceId"));
        assert!(!sum.contains("[EXIT]"));
    }
}
