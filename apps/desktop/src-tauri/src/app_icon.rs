//! 应用真实图标提取与内存缓存（Win32 HICON -> 32-bit RGBA -> PNG DataURL）。
//!
//! 严格按 `exe_path` 小写缓存，避免在会话刷新或 UI 轮询热路径重复磁盘 I/O 与 GDI 分配；
//! 提取过程中全部 GDI 句柄（HICON / HBITMAP / HDC）均成对销毁，零句柄泄漏。

use std::collections::HashMap;
use std::sync::Mutex;

/// 应用图标内存缓存（键为小写的 `exe_path`）。
#[derive(Default)]
pub struct IconCache {
    entries: Mutex<HashMap<String, Option<String>>>,
}

impl IconCache {
    /// 新建空缓存。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 获取或提取指定可执行文件的 PNG DataURL（提取失败缓存 `None`，避免反复重试）。
    pub fn get_or_extract(&self, exe_path: Option<&str>) -> Option<String> {
        let path = exe_path?.trim();
        if path.is_empty() {
            return None;
        }
        let key = path.to_ascii_lowercase();
        if let Ok(g) = self.entries.lock() {
            if let Some(cached) = g.get(&key) {
                return cached.clone();
            }
        }

        let extracted = extract_exe_icon_data_url(path);
        if let Ok(mut g) = self.entries.lock() {
            g.insert(key, extracted.clone());
        }
        extracted
    }
}

/// 从 Windows 可执行文件路径提取大图标（32x32）并编码为 `data:image/png;base64,...`。
#[allow(unsafe_code)]
fn extract_exe_icon_data_url(path: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{
        ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);

    // SAFETY: wide 为合法以 NUL 结尾的 UTF-16 路径，获取的 HICON 在末尾销毁。
    let mut hicon: HICON = unsafe {
        let mut sfi = SHFILEINFOW::default();
        let res = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res != 0 && !sfi.hIcon.is_invalid() {
            sfi.hIcon
        } else {
            let mut large = HICON::default();
            let count = ExtractIconExW(
                PCWSTR(wide.as_ptr()),
                0,
                Some(&mut large),
                None,
                1,
            );
            if count > 0 && !large.is_invalid() {
                large
            } else {
                return None;
            }
        }
    };

    let out = hicon_to_png_data_url(hicon);
    unsafe {
        let _ = DestroyIcon(hicon);
    }
    let _ = &mut hicon;
    out
}

/// 将 Win32 `HICON` 读取为自上而下 RGBA 像素并编码 PNG DataURL。
#[allow(unsafe_code)]
fn hicon_to_png_data_url(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<String> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    unsafe {
        let mut ii = ICONINFO::default();
        if GetIconInfo(hicon, &mut ii).is_err() {
            return None;
        }

        let res = (|| -> Option<String> {
            let target_bmp = if !ii.hbmColor.is_invalid() {
                ii.hbmColor
            } else if !ii.hbmMask.is_invalid() {
                ii.hbmMask
            } else {
                return None;
            };

            let mut bm = BITMAP::default();
            let copied = GetObjectW(
                HGDIOBJ(target_bmp.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            );
            if copied == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
                return None;
            }

            let width = bm.bmWidth as u32;
            let height = if ii.hbmColor.is_invalid() && bm.bmHeight >= 2 {
                // 单色图标的 hbmMask 上半是 AND 掩码、下半是 XOR 图案
                (bm.bmHeight / 2) as u32
            } else {
                bm.bmHeight as u32
            };
            if width == 0 || height == 0 || width > 256 || height > 256 {
                return None;
            }

            let hdc = CreateCompatibleDC(None);
            if hdc.is_invalid() {
                return None;
            }

            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // 负高度表示 top-down 扫描序，直接对齐 PNG 行序
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };

            let len = (width as usize) * (height as usize) * 4;
            let mut bgra = vec![0u8; len];
            let rows = GetDIBits(
                hdc,
                target_bmp,
                0,
                height,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(hdc);

            if rows == 0 {
                return None;
            }

            // BGRA -> RGBA
            let mut has_alpha = false;
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
                if px[3] != 0 {
                    has_alpha = true;
                }
            }

            // 部分老式 24-bit 图标 Alpha 通道全为 0，需要按掩码或全不透明补全
            if !has_alpha {
                for px in bgra.chunks_exact_mut(4) {
                    if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                        px[3] = 255;
                    }
                }
            }

            encode_rgba_to_png_data_url(width, height, &bgra)
        })();

        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }

        res
    }
}

/// 纯 Rust 无压缩 PNG 编码器（RFC 2083 + zlib stored block），零外部依赖。
pub fn encode_rgba_to_png_data_url(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }

    let raw_row_len = 1 + (width as usize) * 4;
    let mut raw_scanlines = Vec::with_capacity(raw_row_len * (height as usize));
    for y in 0..height as usize {
        raw_scanlines.push(0); // filter = None
        let start = y * (width as usize) * 4;
        let end = start + (width as usize) * 4;
        raw_scanlines.extend_from_slice(&rgba[start..end]);
    }

    // 构造 zlib 流（CMF=0x78, FLG=0x01, 无压缩 stored blocks + Adler32）
    let mut zlib = Vec::with_capacity(raw_scanlines.len() + 64);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut pos = 0usize;
    while pos < raw_scanlines.len() {
        let remaining = raw_scanlines.len() - pos;
        let chunk_len = remaining.min(65_535);
        let is_final = pos + chunk_len == raw_scanlines.len();
        zlib.push(if is_final { 0x01 } else { 0x00 });
        let len_u16 = chunk_len as u16;
        let nlen_u16 = !len_u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&nlen_u16.to_le_bytes());
        zlib.extend_from_slice(&raw_scanlines[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    zlib.extend_from_slice(&adler32(&raw_scanlines).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth = 8
    ihdr[9] = 6; // color type = RGBA
    ihdr[10] = 0; // compression = deflate
    ihdr[11] = 0; // filter = adaptive
    ihdr[12] = 0; // interlace = none
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);

    Some(format!("data:image/png;base64,{}", base64_encode(&png)))
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(chunk_type);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_png_data_url() {
        // 2x2 RGBA（蓝/绿/红/透明）
        let rgba = [
            0, 122, 255, 255, 52, 199, 89, 255, // row 0
            255, 59, 48, 255, 0, 0, 0, 0, // row 1
        ];
        let url = encode_rgba_to_png_data_url(2, 2, &rgba).expect("编码不应失败");
        assert!(url.starts_with("data:image/png;base64,"));
        // 2x2 PNG 签名在 Base64 下前 11 位固定对应 89 50 4E 47 0D 0A 1A 0A -> iVBORw0KGgo
        assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"));
    }

    #[test]
    fn rejects_mismatched_buffer() {
        assert!(encode_rgba_to_png_data_url(2, 2, &[0u8; 4]).is_none());
        assert!(encode_rgba_to_png_data_url(0, 2, &[]).is_none());
    }
}
