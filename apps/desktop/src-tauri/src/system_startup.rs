//! 开机自启动、开机延迟（0/15/30 秒）与免 UAC 管理员权限自启/提权重启模块。
//!
//! # 实现原则
//! 1. **真实读写与读回验证**：所有开机自启动状态的返回均直接实时探测注册表
//!    `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Submixr` 与 Windows 计划任务
//!    `\SubmixrAutoStart` 的标准 XML 输出（避免依赖系统语言本地化文本）。
//! 2. **零 UAC 普通启动 vs 免 UAC 高权限自启**：
//!    - 普通无延迟开机自启动优先使用 `HKCU\...\Run`（无需管理员权限，瞬时生效）；
//!    - 勾选「管理员权限自启（免 UAC）」或配置延迟（15/30 秒）时，创建当前登录用户
//!      SID 绑定的 Windows 计划任务（`LogonTrigger` + 可选 `<Delay>` + `HighestAvailable`）。
//!    - 若当前主进程非管理员，创建/删除高权限计划任务通过 `ShellExecuteExW(runas)`
//!      以 `--apply-startup` 子命令静默提权执行；若用户点取消（`ERROR_CANCELLED`），
//!      精确回报取消而不谎报成功。
//! 3. **提权重启交接**：使用 `--open-settings --wait-pid <pid>` 或 `--open-apps --wait-pid <pid>`
//!    等待旧实例完全退出释放托盘与锁之后再接管展示目标工作区页签。

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_CANCELLED, ERROR_SUCCESS, HLOCAL, HWND,
    WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken, WaitForSingleObject,
    PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, ShellExecuteW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

use crate::app_settings::normalize_delay_secs;

/// Windows 计划任务名称（仅存于任务计划根目录 `\SubmixrAutoStart`）。
pub const SUBMIXR_TASK_NAME: &str = "SubmixrAutoStart";
const RUN_REG_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "Submixr";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    pub enable: bool,
    pub run_as_admin: bool,
    pub delay_secs: u32,
    pub user_sid: Option<String>,
    pub exe_path: PathBuf,
}

/// 内部解析的计划任务 XML 状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskXmlInfo {
    pub run_as_admin: bool,
    pub delay_secs: u32,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 判断当前进程是否已获得 UAC 管理员提权令牌。
#[must_use]
pub fn is_process_elevated() -> bool {
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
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

/// 获取当前线程关联进程用户的标准 Windows SID 字符串（例如 `S-1-5-21-...`）。
#[must_use]
pub fn current_user_sid() -> Option<String> {
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return None;
        }
        let mut need_len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut need_len);
        if need_len == 0 {
            let _ = CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u8; need_len as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            need_len,
            &mut need_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return None;
        }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut str_ptr = PWSTR::null();
        if ConvertSidToStringSidW(tu.User.Sid, &mut str_ptr).is_err() || str_ptr.is_null() {
            return None;
        }
        let sid = str_ptr.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(str_ptr.0.cast())));
        sid
    }
}

/// XML 特殊字符转义。
#[must_use]
pub fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 生成符合 Task Scheduler 1.2 规范的任务 XML（UTF-16 文本内容）。
#[must_use]
pub fn build_task_xml(exe_path: &Path, user_id: &str, run_as_admin: bool, delay_secs: u32) -> String {
    let delay = normalize_delay_secs(delay_secs);
    let run_level = if run_as_admin {
        "HighestAvailable"
    } else {
        "LeastPrivilege"
    };
    let delay_xml = if delay > 0 {
        format!("\n      <Delay>PT{delay}S</Delay>")
    } else {
        String::new()
    };
    let escaped_user = escape_xml_text(user_id);
    let escaped_cmd = escape_xml_text(&exe_path.to_string_lossy());
    let work_dir = exe_path
        .parent()
        .map(|p| escape_xml_text(&p.to_string_lossy()))
        .unwrap_or_default();

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Author>Submixr</Author>\r\n\
    <Description>Submixr 音频控制中心开机自启动任务</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>{delay_xml}\r\n\
      <UserId>{escaped_user}</UserId>\r\n\
    </LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <UserId>{escaped_user}</UserId>\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>{run_level}</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>true</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <IdleSettings>\r\n\
      <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
      <RestartOnIdle>false</RestartOnIdle>\r\n\
    </IdleSettings>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
    <WakeToRun>false</WakeToRun>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>7</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>\"{escaped_cmd}\"</Command>\r\n\
      <Arguments>--autostart</Arguments>\r\n\
      <WorkingDirectory>{work_dir}</WorkingDirectory>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

/// 解析 `schtasks /Query /XML` 输出文本解码结果。
#[must_use]
pub fn decode_schtasks_output(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 提取 XML 中 `<Tag>...</Tag>` 内容。
fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

/// 从任务 XML 解析运行权限级别与延迟秒数。
#[must_use]
pub fn parse_task_xml(xml: &str) -> TaskXmlInfo {
    let run_as_admin = extract_xml_tag(xml, "RunLevel")
        .map(|v| v.eq_ignore_ascii_case("HighestAvailable"))
        .unwrap_or(false);
    let raw_delay = extract_xml_tag(xml, "Delay")
        .and_then(|v| {
            let trimmed = v.trim();
            let inner = trimmed
                .strip_prefix("PT")
                .or_else(|| trimmed.strip_prefix("pt"))?;
            let digits = inner
                .strip_suffix('S')
                .or_else(|| inner.strip_suffix('s'))?;
            digits.parse::<u32>().ok()
        })
        .unwrap_or(0);
    let delay_secs = if raw_delay == 0 {
        0
    } else {
        normalize_delay_secs(raw_delay)
    };
    TaskXmlInfo {
        run_as_admin,
        delay_secs,
    }
}

fn query_scheduled_task() -> Option<TaskXmlInfo> {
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

fn has_registry_autostart() -> bool {
    let subkey = to_wide(RUN_REG_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let mut len = 0u32;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            None,
            None,
            Some(&mut len),
        );
        let _ = RegCloseKey(hkey);
        rc == ERROR_SUCCESS && len > 2
    }
}

fn set_registry_autostart(exe_path: &Path) -> Result<(), String> {
    let subkey = to_wide(RUN_REG_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
    let val_str = format!("\"{}\" --autostart", exe_path.display());
    let wide_val = to_wide(&val_str);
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

fn clear_registry_autostart() {
    let subkey = to_wide(RUN_REG_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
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

fn write_utf16_le_bom(path: &Path, content: &str) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(2 + content.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);
    for unit in content.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| format!("写入计划任务配置失败：{e}"))
}

fn create_scheduled_task_direct(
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

fn delete_scheduled_task_direct() -> Result<(), String> {
    let out = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", SUBMIXR_TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法执行 schtasks /Delete：{e}"))?;
    if out.status.success() || query_scheduled_task().is_none() {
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
fn run_elevated_startup_helper(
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

    let verb_w = to_wide("runas");
    let file_w = to_wide(&cur_exe.to_string_lossy());
    let params_w = to_wide(&args);

    unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: HWND::default(),
            lpVerb: PCWSTR(verb_w.as_ptr()),
            lpFile: PCWSTR(file_w.as_ptr()),
            lpParameters: PCWSTR(params_w.as_ptr()),
            lpDirectory: PCWSTR::null(),
            nShow: SW_HIDE.0,
            ..Default::default()
        };

        if ShellExecuteExW(&mut sei).is_err() {
            let err = GetLastError();
            if err == ERROR_CANCELLED {
                crate::debug_log::warn("startup", "用户取消了管理员 UAC 授权（未更改开机自启）");
                return Err("已取消管理员授权，未更改启动设置".into());
            }
            crate::debug_log::error("startup", format!("ShellExecuteExW(runas) 失败：Win32={}", err.0));
            return Err(format!("请求管理员权限失败（错误码 {}）", err.0));
        }

        if !sei.hProcess.is_invalid() {
            let wait_res = WaitForSingleObject(sei.hProcess, 15_000);
            let mut exit_code = 1u32;
            let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
            let _ = CloseHandle(sei.hProcess);
            if wait_res != WAIT_OBJECT_0 {
                crate::debug_log::error("startup", "等待管理员配置助手退出超时（15s）");
                return Err("等待管理员配置任务完成超时".into());
            }
            if exit_code != 0 {
                crate::debug_log::error("startup", format!("管理员配置助手返回失败码 {exit_code}"));
                return Err(format!("管理员配置助手返回失败码 {exit_code}"));
            }
        }
    }
    crate::debug_log::info("startup", format!("已通过 UAC 助手应用启动设置：enable={enable} admin={run_as_admin} delay={delay_secs}"));
    Ok(())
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

/// 剥离 `[yyyy-mm-dd HH:MM:SS.fff][LEVEL]` 前缀，便于提炼给人读的错误摘要。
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

/// 从驱动脚本 UTF-8 日志与备用输出中提炼简洁的故障摘要，并将全量输出写入调试日志系统。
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

fn flush_script_log_to_debug_log(log_text: &str, fallback_output: &str) {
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

/// 在管理员权限上下文中执行 64 位 PowerShell 脚本，配合 `-ExitCodeFile` 与 `-LogFile` 完整回传退出码与执行日志。
pub fn run_elevated_powershell_script(
    script: &Path,
    extra_args: &[&str],
) -> Result<(i32, String), String> {
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let ps_64 = PathBuf::from(&sys_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let ps_exe = if ps_64.is_file() {
        ps_64
    } else {
        PathBuf::from("powershell.exe")
    };

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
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
            crate::installer_mode::decode_console_bytes(&out.stdout),
            crate::installer_mode::decode_console_bytes(&out.stderr)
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
                format!("脚本未写入 ExitCodeFile，直接按进程退出码 {proc_code} 处理（可能被策略阻断或异常中止）"),
            );
        }
        let summary = summarize_driver_script_log(&log_text, &raw_fallback);
        crate::debug_log::info("driver", format!("修复脚本执行结束：exit={final_code} 摘要={summary}"));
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

    let verb_w = to_wide("runas");
    let file_w = to_wide(&ps_exe.to_string_lossy());
    let params_w = to_wide(&params);

    let proc_exit = unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: HWND::default(),
            lpVerb: PCWSTR(verb_w.as_ptr()),
            lpFile: PCWSTR(file_w.as_ptr()),
            lpParameters: PCWSTR(params_w.as_ptr()),
            lpDirectory: PCWSTR::null(),
            nShow: SW_HIDE.0,
            ..Default::default()
        };

        if ShellExecuteExW(&mut sei).is_err() {
            let err = GetLastError();
            let _ = std::fs::remove_file(&exit_file);
            let _ = std::fs::remove_file(&log_file);
            if err == ERROR_CANCELLED {
                crate::debug_log::warn("driver", "用户取消 UAC 授权，放弃驱动节点修复");
                return Err("已取消管理员权限授权，未执行驱动修复".into());
            }
            crate::debug_log::error("driver", format!("UAC 拉起驱动修复脚本失败：Win32={}", err.0));
            return Err(format!("请求管理员权限失败（错误码 {}）", err.0));
        }

        let mut code_u32 = 1u32;
        if !sei.hProcess.is_invalid() {
            let wait_res = WaitForSingleObject(sei.hProcess, 180_000);
            let _ = GetExitCodeProcess(sei.hProcess, &mut code_u32);
            let _ = CloseHandle(sei.hProcess);
            if wait_res != WAIT_OBJECT_0 {
                let _ = std::fs::remove_file(&exit_file);
                let _ = std::fs::remove_file(&log_file);
                crate::debug_log::error("driver", "等待驱动修复脚本结束超时（180s）");
                return Err("等待驱动修复完成超时（180 秒）".into());
            }
        }
        code_u32 as i32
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
        if let Some(existing) = query_scheduled_task() {
            if existing.run_as_admin && !elevated {
                run_elevated_startup_helper(false, false, 0, sid.as_deref(), &exe_path)?;
            } else if delete_scheduled_task_direct().is_err() && !elevated {
                run_elevated_startup_helper(false, false, 0, sid.as_deref(), &exe_path)?;
            }
        }
        return Ok(get_startup_status());
    }

    // 情况 A：普通开机自启且无延迟 -> 用 HKCU\Run 零弹窗即时生效
    if !admin && delay == 0 {
        if let Some(existing) = query_scheduled_task() {
            if existing.run_as_admin && !elevated {
                run_elevated_startup_helper(false, false, 0, sid.as_deref(), &exe_path)?;
            } else if delete_scheduled_task_direct().is_err() && !elevated {
                run_elevated_startup_helper(false, false, 0, sid.as_deref(), &exe_path)?;
            }
        }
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
    let enable = arg_val("--enable").map(|v| v == "1" || v == "true").unwrap_or(false);
    let run_as_admin = arg_val("--admin").map(|v| v == "1" || v == "true").unwrap_or(false);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_xml_generation_and_roundtrip_parse() {
        let exe = PathBuf::from(r"C:\Program Files\Submixr\submixr-desktop.exe");
        let xml_admin = build_task_xml(&exe, "S-1-5-21-1000-2000-3000-1001", true, 15);
        assert!(xml_admin.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml_admin.contains("<Delay>PT15S</Delay>"));
        assert!(xml_admin.contains("<UserId>S-1-5-21-1000-2000-3000-1001</UserId>"));
        assert!(xml_admin.contains("<Arguments>--autostart</Arguments>"));

        let parsed = parse_task_xml(&xml_admin);
        assert_eq!(
            parsed,
            TaskXmlInfo {
                run_as_admin: true,
                delay_secs: 15,
            }
        );

        let xml_user_instant = build_task_xml(&exe, "S-1-5-21-1-2-3-4", false, 0);
        assert!(xml_user_instant.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(!xml_user_instant.contains("<Delay>"));
        let parsed2 = parse_task_xml(&xml_user_instant);
        assert_eq!(
            parsed2,
            TaskXmlInfo {
                run_as_admin: false,
                delay_secs: 0,
            }
        );
    }

    #[test]
    fn xml_escapes_special_chars_and_decodes_utf16le_bom() {
        let exe = PathBuf::from(r"C:\A&B\Sub<mixr>\app.exe");
        let xml = build_task_xml(&exe, r"DOMAIN\User&1", true, 30);
        assert!(xml.contains("A&amp;B"));
        assert!(xml.contains("&lt;mixr&gt;"));
        assert!(xml.contains("DOMAIN\\User&amp;1"));

        let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
        for unit in xml.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded = decode_schtasks_output(&utf16_bytes);
        let parsed = parse_task_xml(&decoded);
        assert!(parsed.run_as_admin);
        assert_eq!(parsed.delay_secs, 30);
    }

    #[test]
    fn parse_apply_startup_cli_extracts_all_flags() {
        let args = vec![
            "submixr-desktop.exe".into(),
            "--apply-startup".into(),
            "--enable".into(),
            "1".into(),
            "--admin".into(),
            "1".into(),
            "--delay".into(),
            "28".into(),
            "--user-sid".into(),
            "S-1-5-21-99".into(),
            "--exe".into(),
            r"C:\Submixr\submixr-desktop.exe".into(),
        ];
        let parsed = parse_apply_startup_cli(&args).expect("应解析成功");
        assert!(parsed.enable);
        assert!(parsed.run_as_admin);
        assert_eq!(parsed.delay_secs, 30);
        assert_eq!(parsed.user_sid.as_deref(), Some("S-1-5-21-99"));
        assert_eq!(parsed.exe_path, PathBuf::from(r"C:\Submixr\submixr-desktop.exe"));
    }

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
