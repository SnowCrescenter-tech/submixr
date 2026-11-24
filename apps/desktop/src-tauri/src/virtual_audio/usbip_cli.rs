//! `usbip.exe` 命令行封装：端口解析、错误弹窗抑制与单条通道重试挂卸载。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use std::time::Duration;

use crate::platform::process::CREATE_NO_WINDOW;
use crate::runtime_util::sleep_interruptible;

pub(super) enum AttachAttemptError {
    Retryable(String),
    Fatal(String),
}

/// 定位 `usbip.exe`：委托给 `driver_status::find_usbip_exe` 保持单一来源。
#[must_use]
pub fn find_usbip_exe() -> Option<PathBuf> {
    crate::driver_status::find_usbip_exe()
}

/// 屏蔽 Windows 子进程系统级错误模态框（例如缺 DLL / 坏镜像时的反复弹窗），
/// 令系统将加载器异常直接转化为进程退出码回传给应用层。
pub(super) fn suppress_windows_error_dialogs() {
    #[cfg(windows)]
    {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            use windows::Win32::System::Diagnostics::Debug::{
                SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
                SEM_NOOPENFILEERRORBOX,
            };
            unsafe {
                let _ = SetErrorMode(
                    SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
                );
            }
        });
    }
}

/// 识别无法通过重试恢复的 Windows 动态加载/进程启动故障码，避免死循环弹窗或空等。
#[must_use]
pub(super) fn fatal_loader_exit_reason(code: Option<i32>) -> Option<&'static str> {
    const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135u32 as i32;
    const STATUS_ENTRYPOINT_NOT_FOUND: i32 = 0xC000_0139u32 as i32;
    const STATUS_INVALID_IMAGE_FORMAT: i32 = 0xC000_007Bu32 as i32;
    const STATUS_DLL_INIT_FAILED: i32 = 0xC000_0142u32 as i32;

    match code {
        Some(STATUS_DLL_NOT_FOUND) => Some(
            "usbip.exe 缺少运行时依赖库（libusbip.dll 或最新 VC++ 运行库，0xC0000135），请重新安装 Submixr 或更新 VC++ x64 运行库",
        ),
        Some(STATUS_ENTRYPOINT_NOT_FOUND) => Some(
            "系统 Microsoft Visual C++ 运行库版本过旧或导出符号不兼容（0xC0000139），请安装最新版 Microsoft Visual C++ Redistributable (x64)",
        ),
        Some(STATUS_INVALID_IMAGE_FORMAT) => {
            Some("usbip.exe 或关联 DLL 镜像损坏或架构不匹配（0xC000007B）")
        }
        Some(STATUS_DLL_INIT_FAILED) => Some("usbip.exe 动态链接库初始化失败（0xC0000142）"),
        _ => None,
    }
}

/// 判断 `bus_id` 是否属于 Submixr 本机通道槽位（形如 `1-1`..`1-N`）。
#[must_use]
pub(super) fn is_submixr_local_bus_id(bus_id: &str, pool_capacity: usize) -> bool {
    let Some(rest) = bus_id.strip_prefix("1-") else {
        return false;
    };
    let Ok(n) = rest.parse::<usize>() else {
        return false;
    };
    n >= 1 && n <= pool_capacity
}

/// 从 `usbip attach` 输出中提取新分配的本机端口号（如 `successfully attached to port 2.` -> `Some(2)`）。
#[must_use]
pub fn parse_attached_port(output: &str) -> Option<u32> {
    let lower = output.to_ascii_lowercase();
    let idx = lower.find("port ")?;
    let tail = &lower[idx + 5..];
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

/// 解析 `usbip.exe port` 输出，仅提取指向本机 `127.0.0.1` 的 `bus_id -> port` 映射，避免误删用户其他 USB/IP 连接。
#[must_use]
pub fn parse_usbip_port_map(output: &str) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let mut current_port: Option<u32> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower.starts_with("port ") {
            let digits: String = lower[5..].chars().take_while(|c| c.is_ascii_digit()).collect();
            current_port = if digits.is_empty() {
                None
            } else {
                digits.parse::<u32>().ok()
            };
            continue;
        }

        if let Some(port_num) = current_port {
            if let Some(pos) = lower.find("usbip://127.0.0.1") {
                let tail = &trimmed[pos + "usbip://127.0.0.1".len()..];
                if let Some(slash) = tail.find('/') {
                    let bus_part = tail[slash + 1..]
                        .split(|c: char| c.is_whitespace() || c == ',' || c == ')')
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !bus_part.is_empty() {
                        map.insert(bus_part.to_string(), port_num);
                        current_port = None;
                    }
                }
            }
        }
    }

    map
}

fn configure_usbip_cmd(cmd: &mut std::process::Command, exe: &Path) {
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

fn format_exit_code(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("{c} (0x{:08X})", c as u32),
        None => "<signal>".to_string(),
    }
}

pub(super) fn query_live_port_map(exe: &Path) -> HashMap<String, u32> {
    suppress_windows_error_dialogs();
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("port");
    configure_usbip_cmd(&mut cmd, exe);
    match cmd.output() {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            crate::debug_log::trace(
                "virt",
                format!(
                    "usbip port 退出码={} 输出={}",
                    format_exit_code(out.status.code()),
                    text.trim()
                ),
            );
            if !out.status.success() {
                crate::debug_log::warn(
                    "virt",
                    format!(
                        "usbip port 执行失败（{}，退出码={}）：{}",
                        exe.display(),
                        format_exit_code(out.status.code()),
                        text.trim()
                    ),
                );
            }
            parse_usbip_port_map(&text)
        }
        Err(e) => {
            crate::debug_log::error(
                "virt",
                format!("启动 {} port 进程失败：{e}", exe.display()),
            );
            HashMap::new()
        }
    }
}

pub(super) fn run_usbip_detach_port(exe: &Path, port_num: u32) -> Result<(), String> {
    suppress_windows_error_dialogs();
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["detach", "-p", &port_num.to_string()]);
    configure_usbip_cmd(&mut cmd, exe);
    match cmd.output() {
        Ok(out) => {
            if let Some(fatal) = fatal_loader_exit_reason(out.status.code()) {
                crate::debug_log::error("virt", format!("usbip detach 致命加载故障：{fatal}"));
                return Err(format!("{fatal}（路径：{}）", exe.display()));
            }
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            crate::debug_log::debug(
                "virt",
                format!(
                    "usbip detach -p {port_num} 退出码={} 输出={}",
                    format_exit_code(out.status.code()),
                    text.trim()
                ),
            );
            let lower = text.to_ascii_lowercase();
            if out.status.success() || lower.contains("detached") || lower.contains("not attached") {
                Ok(())
            } else {
                Err(format!(
                    "exit={} {}",
                    format_exit_code(out.status.code()),
                    text.trim()
                ))
            }
        }
        Err(e) => {
            crate::debug_log::error("virt", format!("执行 usbip detach -p {port_num} 失败：{e}"));
            Err(format!("执行 usbip detach 失败：{e}"))
        }
    }
}

/// 带重试与致命加载故障短路地挂载单条线缆（`bus_id = "1-{n}"`）。
pub(super) fn attach_single_cable_with_retry(
    exe: &Path,
    port: u16,
    cable_idx: usize,
    shutdown: &AtomicBool,
    max_attempts: usize,
) -> Result<Option<u32>, AttachAttemptError> {
    const RETRY_DELAY: Duration = Duration::from_millis(350);
    let bus_id = format!("1-{}", cable_idx + 1);
    let mut last_err = String::new();

    suppress_windows_error_dialogs();
    for attempt in 1..=max_attempts {
        if shutdown.load(Ordering::Relaxed) {
            return Err(AttachAttemptError::Fatal("服务正在关闭".into()));
        }
        crate::debug_log::debug(
            "virt",
            format!(
                "尝试挂载通道 {bus_id}（第 {attempt}/{max_attempts} 次）：{} --tcp-port {port} attach -r 127.0.0.1 -b {bus_id}",
                exe.display()
            ),
        );
        let mut cmd = std::process::Command::new(exe);
        cmd.args([
            "--tcp-port",
            &port.to_string(),
            "attach",
            "-r",
            "127.0.0.1",
            "-b",
            &bus_id,
        ]);
        configure_usbip_cmd(&mut cmd, exe);
        match cmd.output() {
            Ok(out) => {
                if let Some(fatal) = fatal_loader_exit_reason(out.status.code()) {
                    crate::debug_log::error(
                        "virt",
                        format!(
                            "usbip attach {bus_id} 触发致命加载故障（退出码={}）：{fatal}",
                            format_exit_code(out.status.code())
                        ),
                    );
                    return Err(AttachAttemptError::Fatal(format!(
                        "{fatal}（路径：{}）",
                        exe.display()
                    )));
                }
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let lower = text.to_lowercase();
                if lower.contains("can't load") && lower.contains(".dll") {
                    crate::debug_log::error("virt", format!("usbip.exe 缺少运行库：{text}"));
                    return Err(AttachAttemptError::Fatal(format!(
                        "usbip.exe 缺少配套运行时库（{}）",
                        text.trim()
                    )));
                }
                if lower.contains("successfully attached")
                    || lower.contains("already")
                    || out.status.success()
                {
                    let port_num = parse_attached_port(&text)
                        .or_else(|| query_live_port_map(exe).get(&bus_id).copied());
                    crate::debug_log::info(
                        "virt",
                        format!(
                            "已挂载 {bus_id}（port={port_num:?}，尝试第 {attempt} 次，输出={}）",
                            text.trim()
                        ),
                    );
                    return Ok(port_num);
                }
                let err_line = format!(
                    "{bus_id} (exit={}): {}",
                    format_exit_code(out.status.code()),
                    text.trim()
                );
                crate::debug_log::warn(
                    "virt",
                    format!("挂载尝试 {attempt}/{max_attempts} 失败：{err_line}"),
                );
                last_err = err_line;
            }
            Err(e) => {
                let err_line = format!("启动 usbip 进程失败（{}）：{e}", exe.display());
                crate::debug_log::error("virt", &err_line);
                last_err = err_line;
            }
        }
        if attempt < max_attempts {
            sleep_interruptible(shutdown, RETRY_DELAY, Duration::from_millis(50));
            if shutdown.load(Ordering::Relaxed) {
                return Err(AttachAttemptError::Fatal("服务正在关闭".into()));
            }
        }
    }
    Err(AttachAttemptError::Retryable(last_err))
}

pub(super) fn detach_single_cable(
    exe: &Path,
    cable_idx: usize,
    port_map: &mut HashMap<String, u32>,
) -> bool {
    let bus_id = format!("1-{}", cable_idx + 1);
    let mut live_map = query_live_port_map(exe);
    let port_opt = live_map.remove(&bus_id).or_else(|| port_map.remove(&bus_id));
    let Some(port_num) = port_opt else {
        port_map.remove(&bus_id);
        return true;
    };
    match run_usbip_detach_port(exe, port_num) {
        Ok(()) => {
            port_map.remove(&bus_id);
            crate::debug_log::info(
                "virt",
                format!("已按需热卸载闲置虚拟通道 {bus_id} (port {port_num})"),
            );
            true
        }
        Err(e) => {
            crate::debug_log::warn("virt", format!("卸载 {bus_id} 失败：{e}"));
            false
        }
    }
}
