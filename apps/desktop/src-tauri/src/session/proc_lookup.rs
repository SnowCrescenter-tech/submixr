//! 进程路径及可执行名查询（`OpenProcess` + `NtQuerySystemInformation` 两级内核兜底）。

use std::ffi::c_void;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::ProcessStatus::K32GetModuleBaseNameW;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};

use crate::platform::process::exe_path_for_pid;

const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(
        class: u32,
        info: *mut c_void,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
}

/// `SYSTEM_PROCESS_INFORMATION` 的前部结构布局（用于读取 `ImageName` 与 `UniqueProcessId`）。
#[repr(C)]
struct SystemProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    _ws_private: i64,
    _hard_fault: u32,
    _threads_high_water: u32,
    _cycle_time: u64,
    _create_time: i64,
    _user_time: i64,
    _kernel_time: i64,
    image_name: UnicodeString,
}

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

/// 遍历内核 `SystemProcessInformation` 链表，向回调提供每个 `(pid, image_name)`。
fn for_each_system_process<F>(mut visit: F)
where
    F: FnMut(u32, Option<String>) -> bool,
{
    let mut size: u32 = 0;
    // SAFETY: 标准两段式 NtQuerySystemInformation 探测所需缓冲大小。
    unsafe {
        let st = NtQuerySystemInformation(
            SYSTEM_PROCESS_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut size,
        );
        if st != STATUS_INFO_LENGTH_MISMATCH && size == 0 {
            return;
        }
    }
    let alloc = (size.max(65_536) as usize) + 65_536;
    let mut buf: Vec<u8> = vec![0u8; alloc];

    // SAFETY: `buf` 容量至少 128KB，按 `NextEntryOffset` 遍历并在末尾安全终止。
    unsafe {
        let mut ret_len: u32 = 0;
        let st = NtQuerySystemInformation(
            SYSTEM_PROCESS_INFORMATION,
            buf.as_mut_ptr().cast::<c_void>(),
            alloc as u32,
            &mut ret_len,
        );
        if st < 0 {
            return;
        }

        let mut off = 0usize;
        while off + std::mem::size_of::<SystemProcessInformation>() <= ret_len as usize {
            let entry = &*(buf.as_ptr().add(off) as *const SystemProcessInformation);
            let pid_off = off + 0x50;
            if pid_off + std::mem::size_of::<usize>() > ret_len as usize {
                break;
            }
            let pid = *(buf.as_ptr().add(pid_off) as *const usize) as u32;
            let us = &entry.image_name;
            let name = if us.buffer.is_null() || us.length == 0 {
                None
            } else {
                let chars = (us.length / 2) as usize;
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(us.buffer, chars));
                (!s.is_empty()).then_some(s)
            };

            if !visit(pid, name) {
                break;
            }
            if entry.next_entry_offset == 0 {
                break;
            }
            off += entry.next_entry_offset as usize;
        }
    }
}

/// 读取进程完整路径（委派平台层实现）。
pub(super) fn exe_path_from_pid(pid: u32) -> Option<String> {
    exe_path_for_pid(pid)
}

/// 尝试通过 `OpenProcess` + `K32GetModuleBaseNameW` 读取进程文件名。
fn open_process_base_name(pid: u32) -> Option<String> {
    // SAFETY: `OpenProcess` 句柄在读取模块名后立即关闭。
    unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid)
            .ok()
            .and_then(|handle| {
                let mut buf = [0u16; 260];
                let len = K32GetModuleBaseNameW(handle, None, &mut buf);
                let _ = CloseHandle(handle);
                if len == 0 {
                    None
                } else {
                    Some(String::from_utf16_lossy(&buf[..len as usize]))
                }
            })
    }
}

/// 通过内核进程信息快照查找指定 `pid` 的进程名（可用于提权/管理员进程）。
fn ntsi_lookup_exe_name(target_pid: u32) -> Option<String> {
    let mut found = None;
    for_each_system_process(|pid, name| {
        if pid == target_pid {
            found = name;
            return false;
        }
        true
    });
    found
}

/// 从 PID 读可执行文件名：`OpenProcess` 优先，失败时回退 `NtQuerySystemInformation`。
pub(super) fn exe_name_from_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    if let Some(name) = open_process_base_name(pid) {
        return Some(name);
    }
    ntsi_lookup_exe_name(pid)
}

/// 命令行 `--verify-exe-names` 诊断：验证两级进程名兜底策略对高权限进程的覆盖率。
pub fn verify_exe_name_fallback() -> String {
    let mut all_pids: Vec<u32> = Vec::new();
    for_each_system_process(|pid, _| {
        if pid != 0 {
            all_pids.push(pid);
        }
        true
    });
    all_pids.sort_unstable();
    all_pids.dedup();

    let mut open_ok = 0usize;
    let mut ntsi_ok = 0usize;
    let mut only_ntsi: Vec<(u32, String)> = Vec::new();

    for &pid in &all_pids {
        let via_open = open_process_base_name(pid);
        let via_ntsi = ntsi_lookup_exe_name(pid);
        if via_open.is_some() {
            open_ok += 1;
        }
        if via_ntsi.is_some() {
            ntsi_ok += 1;
        }
        if via_open.is_none() {
            if let Some(n) = via_ntsi {
                only_ntsi.push((pid, n));
            }
        }
    }

    let mut s = String::new();
    s.push_str(&format!("总进程数 = {}\n", all_pids.len()));
    s.push_str(&format!("OpenProcess 成功 = {open_ok}\n"));
    s.push_str(&format!("NtQSI      成功 = {ntsi_ok}\n"));
    s.push_str(&format!(
        "**仅 NtQSI 能读到 = {} 个**（这就是兜底的价值）\n",
        only_ntsi.len()
    ));
    for (pid, name) in only_ntsi.iter().take(12) {
        s.push_str(&format!("  pid {pid:>6}  {name}\n"));
    }
    s
}
