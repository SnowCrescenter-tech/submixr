//! Windows 进程、权限、SID 查询与 UAC 提权执行工具。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_CANCELLED, HANDLE, HLOCAL, HWND, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};

use super::win_str::{to_wide, utf16_nul_terminated_to_string};

/// `CreateProcess` 创建无控制台窗口标志位。
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 返回系统原生 64 位 `powershell.exe` 路径，回退到 PATH 查找。
#[must_use]
pub fn resolve_64bit_powershell() -> PathBuf {
    if let Ok(root) = std::env::var("SystemRoot") {
        let ps = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if ps.is_file() || ps.exists() {
            return ps;
        }
    }
    PathBuf::from("powershell.exe")
}

/// 判断当前进程是否已具备管理员提权令牌。
#[must_use]
pub fn is_process_elevated() -> bool {
    // SAFETY: 当前进程伪句柄无须关闭，访问令牌在读取完毕后立即关闭。
    unsafe {
        let mut token = HANDLE::default();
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

/// 获取当前进程所属登录用户的 SID 字符串（如 `S-1-5-21-...`）。
#[must_use]
pub fn current_user_sid() -> Option<String> {
    // SAFETY: 通过两次 `GetTokenInformation` 获取准确字节长度，并按文档用 `LocalFree` 释放 SID 字符串内存。
    unsafe {
        let mut token = HANDLE::default();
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

/// 查询指定 `pid` 对应可执行文件的完整路径（失败返回 `None`）。
#[must_use]
pub fn exe_path_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` 句柄在读取路径后即刻关闭。
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);

        if !ok || size == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..size as usize]))
    }
}

/// 查询指定 `pid` 的进程可执行文件名（全小写）。
#[must_use]
pub fn exe_name_for_pid(pid: u32) -> Option<String> {
    exe_path_for_pid(pid)?
        .rsplit(['\\', '/'])
        .next()
        .map(|s| s.to_ascii_lowercase())
}

/// 进程级 Win32 PE 友好软件名缓存（按小写完整路径缓存，避免热路径反复触发磁盘 I/O）。
static PE_FRIENDLY_NAME_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

/// 过滤 PE 版本资源中无意义的占位词与异常超长字符串，避免污染 UI 展示名。
#[must_use]
pub fn sanitize_pe_display_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 80 {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    // 至少包含一个字母或汉字，过滤纯标点/版本号占位
    if !trimmed.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("todo:")
        || lower.starts_with("todo ")
        || matches!(
            lower.as_str(),
            "todo"
                | "placeholder"
                | "application"
                | "app"
                | "unknown"
                | "default"
                | "untitled"
                | "none"
                | "n/a"
                | "null"
                | "exe"
                | "executable"
                | "microsoft® windows® operating system"
                | "windows operating system"
        )
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// 从 PE 版本信息块按指定子路径查询 UTF-16 字符串值。
unsafe fn query_version_string(buf: &[u8], sub_block: &str) -> Option<String> {
    let sub_w = to_wide(sub_block);
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    let ok = VerQueryValueW(
        buf.as_ptr().cast(),
        PCWSTR(sub_w.as_ptr()),
        &mut ptr,
        &mut len,
    )
    .as_bool();
    if !ok || ptr.is_null() || len == 0 {
        return None;
    }
    // 防御极端损坏资源的异常长度，避免越界拷贝
    let max_u16 = (len as usize).min(512);
    let slice = std::slice::from_raw_parts(ptr.cast::<u16>(), max_u16);
    let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let text = String::from_utf16_lossy(&slice[..nul_pos]);
    sanitize_pe_display_name(&text)
}

/// 读取指定可执行文件的 Win32 PE 版本元数据友好软件名（优先 `FileDescription`，次选 `ProductName`）。
fn read_pe_friendly_name(exe_path: &str) -> Option<String> {
    let path_w = to_wide(exe_path);
    // SAFETY: 全部 Win32 版本查询仅在已分配的 `buf` 生命周期内解引用指针，且按返回长度截断。
    unsafe {
        let mut handle_out: u32 = 0;
        let size = GetFileVersionInfoSizeW(PCWSTR(path_w.as_ptr()), Some(&mut handle_out));
        if size == 0 || size > 4 * 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(
            PCWSTR(path_w.as_ptr()),
            Some(0),
            size,
            buf.as_mut_ptr().cast(),
        )
        .is_err()
        {
            return None;
        }

        let mut lang_cps: Vec<String> = Vec::with_capacity(6);
        let trans_w = to_wide(r"\VarFileInfo\Translation");
        let mut trans_ptr: *mut c_void = std::ptr::null_mut();
        let mut trans_bytes: u32 = 0;
        if VerQueryValueW(
            buf.as_ptr().cast(),
            PCWSTR(trans_w.as_ptr()),
            &mut trans_ptr,
            &mut trans_bytes,
        )
        .as_bool()
            && !trans_ptr.is_null()
            && trans_bytes >= 4
        {
            let pair_count = ((trans_bytes as usize) / 4).min(8);
            let pairs = std::slice::from_raw_parts(trans_ptr.cast::<[u16; 2]>(), pair_count);
            for &[lang, cp] in pairs {
                let code = format!("{lang:04X}{cp:04X}");
                if !lang_cps.contains(&code) {
                    lang_cps.push(code);
                }
            }
        }
        // 回退常用简体中文 Unicode 与美式英语 Unicode/ANSI 语种代码页
        for fallback in ["080404B0", "040904B0", "040904E4"] {
            if !lang_cps.iter().any(|c| c.eq_ignore_ascii_case(fallback)) {
                lang_cps.push(fallback.to_string());
            }
        }

        for field in ["FileDescription", "ProductName"] {
            for lc in &lang_cps {
                let sub = format!(r"\StringFileInfo\{lc}\{field}");
                if let Some(name) = query_version_string(&buf, &sub) {
                    return Some(name);
                }
            }
        }
        None
    }
}

/// 读取并缓存可执行文件的 Win32 PE 友好软件名（失败也缓存 `None`，避免对无版本资源或受保护路径反复查盘）。
#[must_use]
pub fn friendly_name_for_exe_path(exe_path: &str) -> Option<String> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let key = trimmed.to_ascii_lowercase();
    let cache = PE_FRIENDLY_NAME_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&key) {
            return cached.clone();
        }
    }

    let resolved = read_pe_friendly_name(trimmed);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, resolved.clone());
    }
    resolved
}

/// 根据 `exe_name` 与可选 `exe_path` 解析面向用户的友好展示名（优先 PE 友好名，回退去 `.exe` 后缀）。
#[must_use]
pub fn display_name_for_exe(exe_name: &str, exe_path: Option<&str>) -> String {
    if let Some(pe_name) = exe_path.and_then(friendly_name_for_exe_path) {
        return pe_name;
    }
    let trimmed = exe_name.trim();
    if trimmed.len() > 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe") {
        trimmed[..trimmed.len() - 4].to_string()
    } else {
        trimmed.to_string()
    }
}

/// 遍历当前系统进程快照，收集与 `exe_name`（不区分大小写）匹配的 PID 列表。
#[must_use]
pub fn find_pids_by_exe(exe_name: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    // SAFETY: `CreateToolhelp32Snapshot` 返回的快照句柄在本函数返回前关闭。
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let name = utf16_nul_terminated_to_string(&pe.szExeFile);
                if name.eq_ignore_ascii_case(exe_name) {
                    pids.push(pe.th32ProcessID);
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    pids
}

/// 通过单次 `CreateToolhelp32Snapshot` 获取全部在途进程的 `pid -> exe_name` 映射（排除系统 Idle PID 0）。
#[must_use]
pub fn running_processes_snapshot() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    // SAFETY: `CreateToolhelp32Snapshot` 返回的快照句柄在函数返回前关闭。
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                if pe.th32ProcessID != 0 {
                    let name = utf16_nul_terminated_to_string(&pe.szExeFile);
                    if !name.is_empty() {
                        map.insert(pe.th32ProcessID, name);
                    }
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    map
}

/// 缓存并返回当前可执行文件名（例如 `submixr-desktop.exe`）。
#[must_use]
pub fn current_exe_file_name() -> Option<&'static str> {
    static SELF_EXE: OnceLock<Option<String>> = OnceLock::new();
    SELF_EXE
        .get_or_init(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        })
        .as_deref()
}

/// 纯判定函数：判断指定 `(pid, exe_name)` 是否属于 Submixr 自身进程。
#[must_use]
pub fn is_self_process(
    pid: u32,
    exe_name: Option<&str>,
    self_pid: u32,
    self_exe_name: Option<&str>,
) -> bool {
    if pid != 0 && pid == self_pid {
        return true;
    }
    let Some(name) = exe_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if name.eq_ignore_ascii_case("submixr-desktop.exe")
        || name.eq_ignore_ascii_case("submixr.exe")
    {
        return true;
    }
    self_exe_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|self_name| name.eq_ignore_ascii_case(self_name))
}

/// 判断给定 `(pid, exe_name)` 是否为当前 Submixr 应用自身进程。
#[must_use]
pub fn is_current_app_process(pid: u32, exe_name: Option<&str>) -> bool {
    is_self_process(pid, exe_name, std::process::id(), current_exe_file_name())
}

/// 终止系统中所有同名的其他进程实例（可选排除当前自身 PID），返回成功终止的数量。
pub fn terminate_processes_by_name(exe_name: &str, exclude_self: bool) -> usize {
    let self_pid = std::process::id();
    let mut terminated = 0usize;
    for pid in find_pids_by_exe(exe_name) {
        if exclude_self && pid == self_pid {
            continue;
        }
        // SAFETY: 进程句柄在本迭代内打开、尝试终止并等待后立即关闭。
        unsafe {
            if let Ok(proc_handle) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid)
            {
                let _ = TerminateProcess(proc_handle, 0);
                let _ = WaitForSingleObject(proc_handle, 2_500);
                let _ = CloseHandle(proc_handle);
                terminated += 1;
            }
        }
    }
    terminated
}

/// 通过 `ShellExecuteExW("runas")` 请求 UAC 提权执行目标程序并等待退出，返回子进程退出码。
pub fn shell_execute_runas_wait(
    file: &Path,
    params: &str,
    show_cmd: i32,
    timeout_ms: u32,
    log_module: &str,
    cancel_message: &str,
    timeout_message: &str,
) -> Result<u32, String> {
    let verb_w = to_wide("runas");
    let file_w = to_wide(&file.to_string_lossy());
    let params_w = to_wide(params);

    // SAFETY: `SHELLEXECUTEINFOW` 全部宽字符串字段在调用期间持续有效；返回的进程句柄等待后立即关闭。
    unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: HWND::default(),
            lpVerb: PCWSTR(verb_w.as_ptr()),
            lpFile: PCWSTR(file_w.as_ptr()),
            lpParameters: PCWSTR(params_w.as_ptr()),
            lpDirectory: PCWSTR::null(),
            nShow: show_cmd,
            ..Default::default()
        };

        if ShellExecuteExW(&mut sei).is_err() {
            let err = GetLastError();
            if err == ERROR_CANCELLED {
                crate::debug_log::warn(log_module, cancel_message);
                return Err(cancel_message.to_string());
            }
            crate::debug_log::error(
                log_module,
                format!("ShellExecuteExW(runas) 失败：Win32={}", err.0),
            );
            return Err(format!("请求管理员权限失败（错误码 {}）", err.0));
        }

        let mut code_u32 = 0u32;
        if !sei.hProcess.is_invalid() {
            code_u32 = 1;
            let wait_res = WaitForSingleObject(sei.hProcess, timeout_ms);
            let _ = GetExitCodeProcess(sei.hProcess, &mut code_u32);
            let _ = CloseHandle(sei.hProcess);
            if wait_res != WAIT_OBJECT_0 {
                crate::debug_log::error(log_module, timeout_message);
                return Err(timeout_message.to_string());
            }
        }
        Ok(code_u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_pe_display_name_filters_placeholders_and_keeps_real_names() {
        assert_eq!(sanitize_pe_display_name("  Google Chrome  ").as_deref(), Some("Google Chrome"));
        assert_eq!(sanitize_pe_display_name("网易云音乐").as_deref(), Some("网易云音乐"));
        assert_eq!(sanitize_pe_display_name("TODO: <File description>"), None);
        assert_eq!(sanitize_pe_display_name("Application"), None);
        assert_eq!(sanitize_pe_display_name("   "), None);
        assert_eq!(sanitize_pe_display_name("1.0.0.0"), None);
    }

    #[test]
    fn friendly_name_reads_system_binary_without_panicking() {
        let cmd_path = std::env::var("SystemRoot")
            .map(|r| format!(r"{r}\System32\cmd.exe"))
            .unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_string());
        if Path::new(&cmd_path).is_file() {
            let first = friendly_name_for_exe_path(&cmd_path);
            let second = friendly_name_for_exe_path(&cmd_path);
            assert_eq!(first, second);
            assert!(first.is_some(), "cmd.exe 应能读出 PE 友好描述");
        }
        assert_eq!(friendly_name_for_exe_path(""), None);
        assert_eq!(display_name_for_exe("NahimicSvc64.exe", None), "NahimicSvc64");
    }
}
