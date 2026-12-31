//! 应用真实图标提取与内存缓存（Win32 HICON -> 32-bit RGBA -> PNG DataURL）。
//!
//! 严格按 `exe_path` 小写缓存，避免在会话刷新或 UI 轮询热路径重复磁盘 I/O 与 GDI 分配；
//! 提取过程中全部 GDI 句柄（HICON / HBITMAP / HDC）均成对销毁，零句柄泄漏。

use std::collections::HashMap;
use std::sync::Mutex;

// 进程列表可能遍历大量短命程序。字节预算限制路径和图标内容，条数预算也覆盖失败记录。
const MAX_ICON_ENTRIES: usize = 512;
const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;

struct CachedIcon {
    url: Option<Box<str>>,
    last_used: u64,
}

#[derive(Default)]
struct IconEntries {
    icons: HashMap<Box<str>, CachedIcon>,
    bytes: usize,
    clock: u64,
}

impl IconEntries {
    fn get(&mut self, key: &str) -> Option<&CachedIcon> {
        let icon = self.icons.get_mut(key)?;
        self.clock += 1;
        icon.last_used = self.clock;
        Some(icon)
    }

    fn remove(&mut self, key: &str) {
        if let Some(icon) = self.icons.remove(key) {
            self.bytes -= key.len() + icon.url.as_deref().map_or(0, str::len);
        }
    }

    fn insert(&mut self, key: String, url: Option<&str>) {
        let size = key.len() + url.map_or(0, str::len);
        if size > MAX_ICON_BYTES {
            return;
        }
        // 提取在锁外执行，并发返回的失败结果不能覆盖已成功提取的图标。
        if url.is_none() && self.icons.contains_key(key.as_str()) {
            return;
        }
        self.remove(&key);
        // 命中只需更新序号，达到上限时才扫描有限条目淘汰最久未用的一项。
        while self.icons.len() >= MAX_ICON_ENTRIES || self.bytes + size > MAX_ICON_BYTES {
            let Some(oldest) = self
                .icons
                .iter()
                .min_by_key(|(_, icon)| icon.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
        self.clock += 1;
        self.icons.insert(
            key.into_boxed_str(),
            CachedIcon {
                url: url.map(Box::<str>::from),
                last_used: self.clock,
            },
        );
        self.bytes += size;
    }
}

/// 应用图标内存缓存（键为小写的 `exe_path`）。
#[derive(Default)]
pub struct IconCache {
    entries: Mutex<IconEntries>,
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
        if let Ok(mut g) = self.entries.lock() {
            if let Some(cached) = g.get(&key) {
                return cached.url.as_deref().map(str::to_owned);
            }
        }

        let extracted = extract_exe_icon_data_url(path);
        if let Ok(mut g) = self.entries.lock() {
            g.insert(key, extracted.as_deref());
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
            let count = ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut large), None, 1);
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

/// 保留全部 RGBA 通道，用快速无损压缩降低缓存、会话快照和 IPC 的图标开销。
pub fn encode_rgba_to_png_data_url(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    let png = encode_rgba_to_png(width, height, rgba)?;
    Some(png_data_url(&png))
}

fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if expected == 0 || rgba.len() != expected {
        return None;
    }

    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(bytes)
}

const PNG_URL_PREFIX: &str = "data:image/png;base64,";

fn png_data_url(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(PNG_URL_PREFIX.len() + input.len().div_ceil(3) * 4);
    out.push_str(PNG_URL_PREFIX);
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

    fn decode_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().expect("应能读取 PNG 头");
        let size = reader.output_buffer_size().expect("图标缓冲区大小应有效");
        let mut rgba = vec![0; size];
        let frame = reader.next_frame(&mut rgba).expect("应能解码 PNG 像素");
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        assert_eq!(frame.bit_depth, png::BitDepth::Eight);
        rgba.truncate(frame.buffer_size());
        (frame.width, frame.height, rgba)
    }

    #[test]
    fn encodes_valid_png_data_url() {
        // 透明像素的隐藏颜色与半透明边缘都要逐字节保留。
        let rgba = [
            0, 122, 255, 255, 52, 199, 89, 127, 255, 59, 48, 1, 9, 7, 5, 0,
        ];
        let png = encode_rgba_to_png(2, 2, &rgba).expect("编码不应失败");
        assert_eq!(decode_rgba(&png), (2, 2, rgba.to_vec()));
        let url = encode_rgba_to_png_data_url(2, 2, &rgba).expect("编码不应失败");
        assert_eq!(url, png_data_url(&png));
        assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"));
    }

    #[test]
    fn rejects_mismatched_buffer() {
        assert!(encode_rgba_to_png_data_url(2, 2, &[0u8; 4]).is_none());
        assert!(encode_rgba_to_png_data_url(0, 2, &[]).is_none());
        assert!(encode_rgba_to_png_data_url(u32::MAX, u32::MAX, &[]).is_none());
    }

    #[test]
    fn duplicate_insert_replaces_size_and_preserves_success() {
        let mut cache = IconEntries::default();
        cache.insert("app".into(), None);
        assert!(cache.get("app").unwrap().url.is_none());
        cache.insert("app".into(), Some("longer"));
        cache.insert("app".into(), Some("ok"));
        cache.insert("app".into(), None);
        assert_eq!(cache.icons.len(), 1);
        assert_eq!(cache.bytes, "app".len() + "ok".len());
        assert_eq!(cache.get("app").unwrap().url.as_deref(), Some("ok"));
    }

    #[test]
    fn failed_lookups_are_bounded_and_hits_refresh_lru() {
        let mut cache = IconEntries::default();
        for id in 0..MAX_ICON_ENTRIES {
            cache.insert(id.to_string(), None);
        }
        assert!(cache.get("0").unwrap().url.is_none());
        cache.insert("new".into(), Some("icon"));
        assert_eq!(cache.icons.len(), MAX_ICON_ENTRIES);
        assert!(cache.get("0").is_some());
        assert!(cache.get("1").is_none());
        assert!(cache.get("new").is_some());
    }

    #[test]
    fn byte_budget_includes_paths_and_evicts_only_as_needed() {
        let mut cache = IconEntries::default();
        let half = "a".repeat(MAX_ICON_BYTES / 2 - 1);
        cache.insert("a".into(), Some(&half));
        cache.insert("b".into(), Some(&half));
        assert_eq!(cache.bytes, MAX_ICON_BYTES);
        cache.insert("a".into(), Some(&half));
        assert_eq!(cache.icons.len(), 2);
        cache.insert("c".into(), None);
        assert!(cache.get("b").is_none());
        assert_eq!(cache.bytes, MAX_ICON_BYTES / 2 + 1);
        let oversized = "d".repeat(MAX_ICON_BYTES);
        cache.insert("d".into(), Some(&oversized));
        assert!(cache.get("d").is_none());
        assert!(cache.get("a").is_some());
        assert!(cache.get("c").is_some());
        assert_eq!(cache.bytes, MAX_ICON_BYTES / 2 + 1);
    }

    #[test]
    #[ignore = "手动对照仓库内代表图标的无损压缩体积"]
    fn bench_icon_png_sizes() {
        let samples: &[(&str, &[u8])] = &[
            ("托盘", include_bytes!("../icons/tray/active-32-dark.png")),
            ("静音", include_bytes!("../icons/tray/muted-48-dark.png")),
            ("应用", include_bytes!("../icons/32x32.png")),
            ("应用", include_bytes!("../icons/64x64.png")),
            ("应用", include_bytes!("../icons/128x128.png")),
            ("应用", include_bytes!("../icons/128x128@2x.png")),
        ];
        let mut old_total = 0;
        let mut new_total = 0;
        for &(label, data) in samples {
            let (width, height, rgba) = decode_rgba(data);
            let png = encode_rgba_to_png(width, height, &rgba).expect("编码不应失败");
            assert_eq!(decode_rgba(&png), (width, height, rgba));
            // 旧编码器包含 57 字节 PNG 容器、6 字节 zlib 头尾及每块 5 字节头。
            let raw = (width as usize * 4 + 1) * height as usize;
            let old_png = 63 + raw + 5 * raw.div_ceil(65_535);
            let old = PNG_URL_PREFIX.len() + old_png.div_ceil(3) * 4;
            let new = png_data_url(&png).len();
            old_total += old;
            new_total += new;
            println!("{label} {width}×{height} 图标地址由 {old} 字节降至 {new} 字节");
        }
        println!("图标地址合计由 {old_total} 字节降至 {new_total} 字节");
        assert!(new_total < old_total);
    }
}
