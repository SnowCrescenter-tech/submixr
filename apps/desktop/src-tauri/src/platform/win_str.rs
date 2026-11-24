//! Windows 宽字符转换与控制台多代码页输出解码工具。

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::ffi::OsStrExt;

/// 将 UTF-8 字符串编码为以 `\0` 结尾的 UTF-16 缓冲区，供 Win32 `*W` API 使用。
#[must_use]
pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// 将以 `\0` 截断的 UTF-16 缓冲还原为 `String`。
#[must_use]
pub fn utf16_nul_terminated_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

/// 按指定 Windows 代码页把字节序列解码为 `String`。
#[cfg(windows)]
#[must_use]
pub fn decode_with_codepage(bytes: &[u8], codepage: u32) -> Option<String> {
    use windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};

    if bytes.is_empty() {
        return Some(String::new());
    }
    let _ = i32::try_from(bytes.len()).ok()?;
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: 目标缓冲按照首次查询返回的精确字符数分配，输入指针与长度均有效。
    unsafe {
        let needed = MultiByteToWideChar(codepage, flags, bytes, None);
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(codepage, flags, bytes, Some(&mut wide));
        if written <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&wide[..written as usize]))
    }
}

/// 优先按 UTF-8 解码控制台输出；若包含中文 OEM/ANSI（如 CP936 GBK）则回退 Win32 代码页转换。
#[must_use]
pub fn decode_console_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{CP_ACP, CP_OEMCP};
        if let Some(s) = decode_with_codepage(bytes, CP_OEMCP) {
            return s;
        }
        if let Some(s) = decode_with_codepage(bytes, CP_ACP) {
            return s;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 逐行读取字节流并容错解码每一行，防止遇到非 UTF-8 字节后中断整段管道读取。
pub fn read_console_lines<R: Read, F>(stream: R, mut on_line: F)
where
    F: FnMut(&str),
{
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::with_capacity(512);
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                while buf.last().is_some_and(|&b| b == b'\r' || b == b'\n') {
                    buf.pop();
                }
                let decoded = decode_console_bytes(&buf);
                let t = decoded.trim();
                if !t.is_empty() {
                    on_line(t);
                }
            }
            Err(_) => break,
        }
    }
}
