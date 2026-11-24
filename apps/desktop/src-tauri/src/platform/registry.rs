//! Windows 注册表读写辅助（支持显式 `KEY_WOW64_64KEY` 视图以避免 WOW64 重定向问题）。

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, KEY_READ,
    KEY_WOW64_64KEY, KEY_WRITE, REG_DWORD, REG_SAM_FLAGS, REG_SZ,
};

use super::win_str::{to_wide, utf16_nul_terminated_to_string};

fn open_flags(base: REG_SAM_FLAGS, wow64_64key: bool) -> REG_SAM_FLAGS {
    if wow64_64key {
        base | KEY_WOW64_64KEY
    } else {
        base
    }
}

/// 检查指定注册表子键是否存在（可读）。
#[must_use]
pub fn reg_key_exists(root: HKEY, subkey_str: &str) -> bool {
    let subkey = to_wide(subkey_str);
    // SAFETY: 句柄在本作用域内打开后即刻关闭，`subkey` 以 `\0` 结尾。
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(subkey.as_ptr()), None, KEY_READ, &mut hkey) != ERROR_SUCCESS
        {
            return false;
        }
        let _ = RegCloseKey(hkey);
        true
    }
}

/// 读取注册表字符串值（`REG_SZ` / `REG_EXPAND_SZ`）；`wow64_64key` 为 `true` 时访问 64 位视图。
#[must_use]
pub fn query_reg_sz(
    root: HKEY,
    subkey_str: &str,
    val_name: &str,
    wow64_64key: bool,
) -> Option<String> {
    let subkey = to_wide(subkey_str);
    let val = to_wide(val_name);
    let flags = open_flags(KEY_READ, wow64_64key);
    let mut hkey = HKEY::default();
    // SAFETY: 句柄在本作用域内打开后即刻关闭，所有宽字符串缓冲均以 `\0` 结尾。
    unsafe {
        if RegOpenKeyExW(root, PCWSTR(subkey.as_ptr()), None, flags, &mut hkey) != ERROR_SUCCESS {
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
        Some(utf16_nul_terminated_to_string(slice))
    }
}

/// 读取注册表 `REG_DWORD` 整数值（默认当前进程视图）。
#[must_use]
pub fn query_reg_dword(root: HKEY, subkey_str: &str, val_name: &str) -> Option<u32> {
    query_reg_dword_ex(root, subkey_str, val_name, false)
}

/// 读取注册表 `REG_DWORD` 整数值；`wow64_64key` 为 `true` 时访问 64 位视图。
#[must_use]
pub fn query_reg_dword_ex(
    root: HKEY,
    subkey_str: &str,
    val_name: &str,
    wow64_64key: bool,
) -> Option<u32> {
    let subkey = to_wide(subkey_str);
    let value = to_wide(val_name);
    let flags = open_flags(KEY_READ, wow64_64key);
    // SAFETY: 句柄在本作用域内关闭；`data` 与 `len` 均为有效栈变量。
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(subkey.as_ptr()), None, flags, &mut hkey) != ERROR_SUCCESS {
            return None;
        }
        let mut data: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let mut ty = REG_DWORD;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(value.as_ptr()),
            None,
            Some(&mut ty),
            Some((&mut data as *mut u32).cast::<u8>()),
            Some(&mut len),
        );
        let _ = RegCloseKey(hkey);
        if rc == ERROR_SUCCESS {
            Some(data)
        } else {
            None
        }
    }
}

/// 向已存在的注册表子键写入 `REG_DWORD`（子键不存在时安全跳过）。
pub fn set_reg_dword_existing(
    root: HKEY,
    subkey_str: &str,
    val_name: &str,
    value: u32,
    wow64_64key: bool,
) {
    let subkey = to_wide(subkey_str);
    let flags = open_flags(KEY_WRITE, wow64_64key);
    // SAFETY: 句柄在本作用域内打开、写入并立即关闭。
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(subkey.as_ptr()), None, flags, &mut hkey) == ERROR_SUCCESS {
            set_reg_dword(hkey, val_name, value);
            let _ = RegCloseKey(hkey);
        }
    }
}

/// 写入 `REG_SZ` 字符串键值（含终止 `\0`）。
pub fn set_reg_sz(hkey: HKEY, name: &str, value: &str) {
    let wname = to_wide(name);
    let wval = to_wide(value);
    // SAFETY: `wval` 生命周期覆盖 API 调用；字节切片长度严格对应 UTF-16 码元数量。
    unsafe {
        let bytes = std::slice::from_raw_parts(
            wval.as_ptr().cast::<u8>(),
            wval.len() * std::mem::size_of::<u16>(),
        );
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_SZ, Some(bytes));
    }
}

/// 写入 `REG_DWORD` 整数键值。
pub fn set_reg_dword(hkey: HKEY, name: &str, value: u32) {
    let wname = to_wide(name);
    let bytes = value.to_le_bytes();
    // SAFETY: `wname` 与 4 字节栈缓冲在调用期间均有效。
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_DWORD, Some(&bytes));
    }
}

/// 删除指定注册表子键。
pub fn delete_reg_key(root: HKEY, subkey_str: &str) {
    let subkey = to_wide(subkey_str);
    // SAFETY: `subkey` 为合法 `\0` 结尾宽字符串。
    unsafe {
        let _ = RegDeleteKeyW(root, PCWSTR(subkey.as_ptr()));
    }
}
