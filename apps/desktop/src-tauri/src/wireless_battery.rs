//! 无线外设电量监测（基于 `krisgfx9/Wireless-Device-Battery-Monitor` GPL-3.0 C++ 驱动核心）。
//!
//! 关键性能与防 FPS 干扰设计：
//! - **默认完全惰性**：未开启“音频设备管理”实验功能且未打开该页面前，绝不触发任何 HID/蓝牙查询；
//! - **低频自动缓存（5 分钟）**：避免高频向高回报率无线鼠标/键盘发送 HID 探测包引发掉帧；
//! - **手动刷新节流（10 秒冷却）**：防连点风暴，单互斥锁串行探测并做 0ms 非阻塞缓存读取；
//! - **安全退出清理**：`shutdown()` 释放底层蓝牙 AAP 等会话句柄。

use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::debug_log;
use crate::runtime_util::lock_unpoison;

/// 自动缓存有效期（5 分钟），大幅降低对高回报率无线电竞鼠标的 HID 探测频率。
pub const AUTO_POLL_INTERVAL: Duration = Duration::from_secs(300);
/// 手动点击刷新时的最小冷却时间（10 秒）。
pub const MANUAL_COOLDOWN: Duration = Duration::from_secs(10);

extern "C" {
    fn submixr_poll_wireless_batteries_json() -> *mut c_char;
    fn submixr_free_string(ptr: *mut c_char);
    fn submixr_shutdown_wireless_batteries();
}

/// 单个子电芯电量（如 TWS 耳机左耳 / 右耳 / 充电盒）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatteryComponentDto {
    pub name: String,
    pub percent: i32,
    pub charging: bool,
    pub full: bool,
}

/// 单个无线外设电量快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WirelessBatteryDto {
    pub key: String,
    pub name: String,
    pub via: String,
    /// `"headset"` | `"speaker"` | `"microphone"` | `"mouse"` | `"keyboard"` | `"gamepad"` | `"phone"` | `"other"`
    pub kind: String,
    /// `0..=100`，未知时为 `-1`（如仅上报分体电芯或粗粒度文本）。
    pub percent: i32,
    pub detail: String,
    pub level_text: String,
    pub charging: bool,
    pub full: bool,
    pub asleep: bool,
    pub vid: u16,
    /// 该台外设最近一次成功读取电量的时间戳（Epoch 毫秒）。
    #[serde(default)]
    pub updated_at_epoch_ms: u64,
    #[serde(default)]
    pub batteries: Vec<BatteryComponentDto>,
}

/// 缓存池完整快照。
#[derive(Debug, Clone, Default)]
pub struct BatteryCacheSnapshot {
    pub items: Vec<WirelessBatteryDto>,
    pub updated_at_epoch_ms: u64,
}

struct CacheInner {
    items: Vec<WirelessBatteryDto>,
    last_polled: Option<Instant>,
    updated_at_epoch_ms: u64,
}

/// 线程安全的无线外设电量管理器（挂载于 `AppState`）。
pub struct WirelessBatteryManager {
    cache: Mutex<CacheInner>,
    poll_lock: Mutex<()>,
    shutting_down: AtomicBool,
}

impl Default for WirelessBatteryManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WirelessBatteryManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(CacheInner {
                items: Vec::new(),
                last_polled: None,
                updated_at_epoch_ms: 0,
            }),
            poll_lock: Mutex::new(()),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// 获取电量快照：默认命中 5 分钟缓存；`force == true` 时遵守 10 秒冷却节流后执行实测。
    pub fn snapshot_or_poll(&self, force: bool) -> BatteryCacheSnapshot {
        if self.shutting_down.load(Ordering::Acquire) {
            return self.cached_snapshot();
        }
        {
            let g = lock_unpoison(&self.cache);
            if let Some(last) = g.last_polled {
                let threshold = if force {
                    MANUAL_COOLDOWN
                } else {
                    AUTO_POLL_INTERVAL
                };
                if last.elapsed() < threshold {
                    return BatteryCacheSnapshot {
                        items: g.items.clone(),
                        updated_at_epoch_ms: g.updated_at_epoch_ms,
                    };
                }
            }
        }

        let _poll_guard = lock_unpoison(&self.poll_lock);
        if self.shutting_down.load(Ordering::Acquire) {
            return self.cached_snapshot();
        }
        // 双重检查：避免并发等待锁的线程重复探测
        {
            let g = lock_unpoison(&self.cache);
            if let Some(last) = g.last_polled {
                let threshold = if force {
                    MANUAL_COOLDOWN
                } else {
                    AUTO_POLL_INTERVAL
                };
                if last.elapsed() < threshold {
                    return BatteryCacheSnapshot {
                        items: g.items.clone(),
                        updated_at_epoch_ms: g.updated_at_epoch_ms,
                    };
                }
            }
        }

        let started = Instant::now();
        let mut polled = poll_native_batteries();
        let elapsed_ms = started.elapsed().as_millis();
        let now_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        for item in &mut polled {
            item.updated_at_epoch_ms = now_epoch;
        }

        debug_log::debug(
            "battery",
            format!("完成无线外设电量采样：命中 {} 台，耗时 {}ms", polled.len(), elapsed_ms),
        );

        let mut g = lock_unpoison(&self.cache);
        g.items = polled.clone();
        g.last_polled = Some(Instant::now());
        g.updated_at_epoch_ms = now_epoch;
        BatteryCacheSnapshot {
            items: polled,
            updated_at_epoch_ms: now_epoch,
        }
    }

    /// 零阻塞读取当前已缓存电量（不触发硬件探测）。
    #[must_use]
    pub fn cached_snapshot(&self) -> BatteryCacheSnapshot {
        let g = lock_unpoison(&self.cache);
        BatteryCacheSnapshot {
            items: g.items.clone(),
            updated_at_epoch_ms: g.updated_at_epoch_ms,
        }
    }

    /// 关闭实验开关时即时释放底层无线驱动会话并清空缓存（支持重新开启后再次按需采样）。
    pub fn release_native_resources(&self) {
        let _guard = lock_unpoison(&self.poll_lock);
        // SAFETY: 由 C ABI 桥接层内部做完整异常捕获与资源释放。
        unsafe {
            submixr_shutdown_wireless_batteries();
        }
        let mut g = lock_unpoison(&self.cache);
        g.items.clear();
        g.last_polled = None;
        g.updated_at_epoch_ms = 0;
    }

    /// 进程退出时幂等释放底层无线驱动会话。
    pub fn shutdown(&self) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        self.release_native_resources();
    }
}

impl Drop for WirelessBatteryManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn poll_native_batteries() -> Vec<WirelessBatteryDto> {
    // SAFETY: C++ 桥接函数返回以 NUL 结尾的堆分配 UTF-8 JSON 字符串，此处立即复制并配对释放。
    let json_text = unsafe {
        let ptr = submixr_poll_wireless_batteries_json();
        if ptr.is_null() {
            return Vec::new();
        }
        let text = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        submixr_free_string(ptr);
        text
    };

    match serde_json::from_str::<Vec<WirelessBatteryDto>>(&json_text) {
        Ok(list) => list,
        Err(e) => {
            debug_log::warn("battery", format!("解析无线电量 JSON 失败：{e}"));
            Vec::new()
        }
    }
}

/// 判断该无线外设是否属于音频类外设（耳机 / 音箱 / 麦克风）。
#[must_use]
pub fn is_audio_battery_kind(kind: &str) -> bool {
    matches!(kind, "headset" | "speaker" | "microphone")
}

/// 归一化设备名称以便跨 WASAPI 端点与蓝牙/HID 名称匹配：
/// 去除常见 Windows 音频后缀与括号修饰，保留字母数字与中文词元。
#[must_use]
pub fn normalize_device_tokens(raw: &str) -> Vec<String> {
    let mut s = raw.to_ascii_lowercase();
    for noise in [
        "hands-free ag audio",
        "hands-free",
        "stereo",
        "headphones",
        "headset",
        "headphone",
        "earphone",
        "earbuds",
        "speakers",
        "speaker",
        "microphone",
        "wireless",
        "bluetooth",
        "gaming",
        "audio",
        "chat",
        "game",
        "avrcp",
        "头戴式耳机",
        "耳机",
        "耳麦",
        "扬声器",
        "音箱",
        "麦克风",
        "免提",
        "立体声",
    ] {
        s = s.replace(noise, " ");
    }

    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            cur.push(ch);
        } else if !cur.is_empty() {
            let tok = std::mem::take(&mut cur);
            if tok.chars().count() >= 2 || tok.chars().all(|c| c.is_ascii_digit()) {
                // 剔除类似 "2-" USB 序号纯数字前缀
                if !(tok.len() == 1 && tok.chars().all(|c| c.is_ascii_digit())) {
                    tokens.push(tok);
                }
            }
        }
    }
    if !cur.is_empty() && cur.chars().count() >= 2 {
        tokens.push(cur);
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

/// 为指定 WASAPI 音频端点匹配最契合的无线外设电量条目。
///
/// 优先匹配 `headset/speaker/microphone/other`（不把纯鼠标/键盘错绑到音频设备上）。
#[must_use]
pub fn match_battery_for_audio_endpoint<'a>(
    friendly_name: &str,
    device_desc: &str,
    container_id: &str,
    candidates: &'a [WirelessBatteryDto],
) -> Option<&'a WirelessBatteryDto> {
    let ep_norm = format!("{friendly_name} {device_desc}");
    let ep_tokens = normalize_device_tokens(&ep_norm);
    let cid_clean = container_id
        .trim()
        .trim_matches(|c| c == '{' || c == '}')
        .to_ascii_lowercase();

    let mut best: Option<(i32, &'a WirelessBatteryDto)> = None;
    for item in candidates {
        // 绝不把明确识别为鼠标/键盘/手柄/手机的设备错误绑定到音频端点上
        if matches!(item.kind.as_str(), "mouse" | "keyboard" | "gamepad" | "phone") {
            continue;
        }

        let mut score = 0i32;

        // 1. 若上游 key 中嵌入了相同的 Windows PnP Container ID，直接最高分命中
        if cid_clean.len() >= 16
            && !cid_clean.starts_with("00000000-0000-0000")
            && item.key.to_ascii_lowercase().contains(&cid_clean)
        {
            score += 100;
        }

        // 2. 名称包含与词元重合度打分
        let item_lower = item.name.trim().to_ascii_lowercase();
        let ep_lower = friendly_name.to_ascii_lowercase();
        if item_lower.len() >= 4 && ep_lower.contains(&item_lower) {
            score += 60;
        }

        let item_tokens = normalize_device_tokens(&item.name);
        if !item_tokens.is_empty() && !ep_tokens.is_empty() {
            let overlap = item_tokens
                .iter()
                .filter(|t| ep_tokens.iter().any(|e| e == *t || (t.len() >= 4 && e.contains(t.as_str()))))
                .count();
            if overlap > 0 {
                let ratio = (overlap * 100) / item_tokens.len();
                if overlap >= 2 || ratio >= 60 {
                    score += 30 + (overlap as i32 * 12) + (ratio as i32 / 5);
                }
            }
        }

        if is_audio_battery_kind(&item.kind) && score > 0 {
            score += 10;
        }

        if score >= 45 {
            if best.is_none_or(|(prev, _)| score > prev) {
                best = Some((score, item));
            }
        }
    }

    best.map(|(_, item)| item)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(key: &str, name: &str, kind: &str, pct: i32) -> WirelessBatteryDto {
        WirelessBatteryDto {
            key: key.into(),
            name: name.into(),
            via: "Bluetooth".into(),
            kind: kind.into(),
            percent: pct,
            detail: String::new(),
            level_text: String::new(),
            charging: false,
            full: false,
            asleep: false,
            vid: 0,
            updated_at_epoch_ms: 0,
            batteries: Vec::new(),
        }
    }

    #[test]
    fn matches_bluetooth_headset_ignoring_windows_stereo_suffix() {
        let list = vec![
            sample("bt:sony", "WH-1000XM5", "headset", 82),
            sample("hid:mouse", "Logitech G Pro X Superlight", "mouse", 64),
        ];
        let hit = match_battery_for_audio_endpoint(
            "耳机 (WH-1000XM5 Stereo)",
            "WH-1000XM5",
            "",
            &list,
        );
        assert_eq!(hit.map(|d| d.percent), Some(82));
    }

    #[test]
    fn never_binds_mouse_battery_to_audio_endpoint_even_with_similar_brand() {
        let list = vec![sample("hid:mouse", "Logitech G Pro X Superlight", "mouse", 55)];
        let hit = match_battery_for_audio_endpoint(
            "耳机 (Logitech G Pro X Wireless)",
            "Logitech G Pro X",
            "",
            &list,
        );
        assert!(hit.is_none());
    }

    #[test]
    fn matches_airpods_with_container_or_model_name() {
        let list = vec![sample("aap:airpods", "AirPods Pro", "headset", 90)];
        let hit = match_battery_for_audio_endpoint(
            "耳机 (AirPods Pro Stereo)",
            "AirPods Pro",
            "",
            &list,
        );
        assert_eq!(hit.map(|d| d.name.as_str()), Some("AirPods Pro"));
    }
}
