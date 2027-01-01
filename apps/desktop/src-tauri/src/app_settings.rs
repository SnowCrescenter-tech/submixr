//! 应用全局设置与首次引导状态持久化（`%APPDATA%\Submixr\app_settings.json`）。
//!
//! 解决旧版 `Onboarding` 仅存内存导致每次重启都重复弹出的问题，
//! 同时集中持久化应用视图偏好、虚拟线缆池上限、缓冲延迟档位与高级降噪/EQ 参数。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 软件黑名单的容量，同时限制批量隐藏时需要保留的撤销记录数。
pub(crate) const MAX_BLACKLIST_APPS: usize = 256;

/// 最小虚拟线缆数量。
pub const MIN_CABLE_COUNT: usize = 2;
/// 最大虚拟线缆数量（受 `usbip-win2` UDE 默认 30 端口限制收窄到实用范围）。
pub const MAX_CABLE_COUNT: usize = 12;
/// 默认预创建虚拟线缆数量。
pub const DEFAULT_CABLE_COUNT_SETTING: usize = 4;

fn default_view_mode() -> String {
    "list".to_string()
}

fn default_cable_count() -> usize {
    DEFAULT_CABLE_COUNT_SETTING
}

fn default_buffer_profile() -> String {
    "balanced".to_string()
}

fn default_denoise_mix() -> u8 {
    100
}

fn default_max_attenuation_db() -> f32 {
    24.0
}

/// 最小玻璃背景不透明度。
pub const MIN_GLASS_OPACITY: f32 = 0.35;
/// 最大玻璃背景不透明度。
pub const MAX_GLASS_OPACITY: f32 = 0.95;
/// 默认玻璃背景不透明度。
pub const DEFAULT_GLASS_OPACITY: f32 = 0.78;

fn default_band_gains() -> Vec<f32> {
    vec![0.0; 10]
}

fn default_glass_opacity() -> f32 {
    DEFAULT_GLASS_OPACITY
}

fn default_debug_log_level() -> String {
    "info".to_string()
}

fn default_bt_auto_discover() -> bool {
    true
}

fn default_bt_auto_reconnect() -> bool {
    true
}

fn default_bt_cod_preset() -> String {
    "default".to_string()
}

/// 合法化日志级别串：仅允许 `error | warn | info | debug | trace`。
#[must_use]
pub fn normalize_debug_log_level(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "error" | "err" => "error".to_string(),
        "warn" | "warning" => "warn".to_string(),
        "debug" | "dbg" => "debug".to_string(),
        "trace" => "trace".to_string(),
        _ => "info".to_string(),
    }
}

/// 合法化启动延迟（秒）：仅允许 0 / 15 / 30 秒，就近归整。
#[must_use]
pub fn normalize_delay_secs(secs: u32) -> u32 {
    match secs {
        0..=7 => 0,
        8..=22 => 15,
        _ => 30,
    }
}

/// 持久化设置载体。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    /// 是否已完成（或关闭跳过）首次引导。
    #[serde(default)]
    pub onboarding_completed: bool,
    /// 应用声音设置列表视图偏好：`"list"` | `"grid"`。
    #[serde(default = "default_view_mode")]
    pub apps_view_mode: String,
    /// 虚拟多路通道上限（2..=12，重启或引擎重载生效）。
    #[serde(default = "default_cable_count")]
    pub virtual_cable_count: usize,
    /// 音频引擎缓冲档位：`"low"` (80ms) / `"balanced"` (140ms) / `"stable"` (250ms)。
    #[serde(default = "default_buffer_profile")]
    pub buffer_profile: String,
    /// 麦克风 AI 降噪开关。
    #[serde(default)]
    pub denoise_enabled: bool,
    /// 降噪干湿混度（0..=100）。
    #[serde(default = "default_denoise_mix")]
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0 = 关闭，0.0..=0.95）。
    #[serde(default)]
    pub denoise_vad_threshold: f32,
    /// VAD 门控未触发时的最大衰减（dB，0.0..=40.0）。
    #[serde(default = "default_max_attenuation_db")]
    pub denoise_max_attenuation_db: f32,
    /// 10 段参量均衡器开关。
    #[serde(default)]
    pub eq_enabled: bool,
    /// EQ 预放大（dB，-20.0..=20.0）。
    #[serde(default)]
    pub preamp_db: f32,
    /// 10 段 EQ 增益（dB，-24.0..=24.0）。
    #[serde(default = "default_band_gains")]
    pub band_gains: Vec<f32>,
    /// 开机延迟启动秒数（0 / 15 / 30）。
    #[serde(default)]
    pub startup_delay_secs: u32,
    /// 全局一键静音麦克风快捷键（空串表示关闭）。
    #[serde(default)]
    pub hotkey_mic_mute: String,
    /// 全局一键静音主输出快捷键（空串表示关闭）。
    #[serde(default)]
    pub hotkey_out_mute: String,
    /// 毛玻璃背景不透明度（0.35..=0.95，默认 0.78）。
    #[serde(default = "default_glass_opacity")]
    pub glass_opacity: f32,
    /// 是否开启底层运行调试日志落盘。
    #[serde(default)]
    pub debug_logging: bool,
    /// 调试日志记录级别（`"error"` | `"warn"` | `"info"` | `"debug"` | `"trace"`）。
    #[serde(default = "default_debug_log_level")]
    pub debug_log_level: String,
    /// 应用黑名单（小写可执行文件名列表，如 `["nahimicsvc64.exe"]`）。
    #[serde(default)]
    pub blacklisted_apps: Vec<String>,
    /// 保留旧版蓝牙入口配置，接收服务的启停仅由 `bt_sink_enabled` 决定。
    #[serde(default)]
    pub experimental_bt_sink: bool,
    /// 保留旧版设备入口配置，设备管理与按需电量采样不读取此标志。
    #[serde(default)]
    pub experimental_audio_devices: bool,
    /// 是否默认开启蓝牙音频接收（A2DP Sink）。
    #[serde(default)]
    pub bt_sink_enabled: bool,
    /// 激活蓝牙接收时是否自动开启 120 秒可发现窗口。
    #[serde(default = "default_bt_auto_discover")]
    pub bt_sink_auto_discover: bool,
    /// 激活蓝牙接收时是否自动重连上次成功连接的蓝牙设备。
    #[serde(default = "default_bt_auto_reconnect")]
    pub bt_sink_auto_reconnect: bool,
    /// 最近一次成功连接的蓝牙音频源设备 ID。
    #[serde(default)]
    pub bt_sink_last_device_id: String,
    /// 蓝牙设备类别（CoD）伪装预设标识。
    #[serde(default = "default_bt_cod_preset")]
    pub bt_sink_cod_preset: String,
}

/// 规范化黑名单应用名：剥离路径前缀、去除首尾空白并统一转为小写。
#[must_use]
pub fn normalize_blacklist_entry(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let file_part = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    file_part.to_ascii_lowercase()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            onboarding_completed: false,
            apps_view_mode: default_view_mode(),
            virtual_cable_count: default_cable_count(),
            buffer_profile: default_buffer_profile(),
            denoise_enabled: false,
            denoise_mix: default_denoise_mix(),
            denoise_vad_threshold: 0.0,
            denoise_max_attenuation_db: default_max_attenuation_db(),
            eq_enabled: false,
            preamp_db: 0.0,
            band_gains: default_band_gains(),
            startup_delay_secs: 0,
            hotkey_mic_mute: String::new(),
            hotkey_out_mute: String::new(),
            glass_opacity: default_glass_opacity(),
            debug_logging: false,
            debug_log_level: default_debug_log_level(),
            blacklisted_apps: Vec::new(),
            experimental_bt_sink: false,
            experimental_audio_devices: false,
            bt_sink_enabled: false,
            bt_sink_auto_discover: default_bt_auto_discover(),
            bt_sink_auto_reconnect: default_bt_auto_reconnect(),
            bt_sink_last_device_id: String::new(),
            bt_sink_cod_preset: default_bt_cod_preset(),
        }
    }
}

impl AppSettings {
    /// 对所有字段执行边界钳位与合法化，防止手动改 JSON 导致越界。
    pub fn sanitize(&mut self) {
        if self.apps_view_mode != "grid" {
            self.apps_view_mode = "list".to_string();
        }
        self.virtual_cable_count = self
            .virtual_cable_count
            .clamp(MIN_CABLE_COUNT, MAX_CABLE_COUNT);
        match self.buffer_profile.as_str() {
            "low" | "balanced" | "stable" => {}
            _ => self.buffer_profile = "balanced".to_string(),
        }
        self.denoise_mix = self.denoise_mix.min(100);
        self.denoise_vad_threshold = if self.denoise_vad_threshold.is_nan() {
            0.0
        } else {
            self.denoise_vad_threshold.clamp(0.0, 0.95)
        };
        self.denoise_max_attenuation_db = if self.denoise_max_attenuation_db.is_nan() {
            24.0
        } else {
            self.denoise_max_attenuation_db.clamp(0.0, 40.0)
        };
        self.preamp_db = if self.preamp_db.is_nan() {
            0.0
        } else {
            self.preamp_db.clamp(-20.0, 20.0)
        };
        if self.band_gains.len() != 10 {
            let mut normalized = vec![0.0; 10];
            for (dst, src) in normalized.iter_mut().zip(self.band_gains.iter()) {
                *dst = if src.is_nan() {
                    0.0
                } else {
                    src.clamp(-24.0, 24.0)
                };
            }
            self.band_gains = normalized;
        } else {
            for g in &mut self.band_gains {
                *g = if g.is_nan() {
                    0.0
                } else {
                    g.clamp(-24.0, 24.0)
                };
            }
        }
        self.startup_delay_secs = normalize_delay_secs(self.startup_delay_secs);
        self.hotkey_mic_mute = self.hotkey_mic_mute.trim().to_string();
        self.hotkey_out_mute = self.hotkey_out_mute.trim().to_string();
        self.glass_opacity = if self.glass_opacity.is_nan() || !self.glass_opacity.is_finite() {
            DEFAULT_GLASS_OPACITY
        } else {
            self.glass_opacity
                .clamp(MIN_GLASS_OPACITY, MAX_GLASS_OPACITY)
        };
        self.debug_log_level = normalize_debug_log_level(&self.debug_log_level);

        let mut seen_bl = std::collections::HashSet::with_capacity(self.blacklisted_apps.len());
        let mut clean_bl = Vec::with_capacity(self.blacklisted_apps.len());
        for raw in &self.blacklisted_apps {
            let norm = normalize_blacklist_entry(raw);
            if !norm.is_empty()
                && !crate::platform::process::is_current_app_process(0, Some(&norm))
                && seen_bl.insert(norm.clone())
            {
                clean_bl.push(norm);
                if clean_bl.len() >= MAX_BLACKLIST_APPS {
                    break;
                }
            }
        }
        self.blacklisted_apps = clean_bl;
        self.bt_sink_last_device_id = self.bt_sink_last_device_id.trim().to_string();
        self.bt_sink_cod_preset =
            crate::bluetooth_sink::CodProfilePreset::normalize_setting(&self.bt_sink_cod_preset);
    }

    /// 返回规范化后的黑名单可执行文件名集合（小写），供热路径快速判定。
    #[must_use]
    pub fn blacklist_set(&self) -> std::collections::HashSet<String> {
        self.blacklisted_apps
            .iter()
            .map(|s| normalize_blacklist_entry(s))
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// 把缓冲档位名映射到目标缓冲毫秒数。
    #[must_use]
    pub fn buffer_ms(&self) -> u32 {
        match self.buffer_profile.as_str() {
            "low" => 80,
            "stable" => 250,
            _ => 140,
        }
    }
}

/// 返回配置目录 `%APPDATA%\Submixr`。
#[must_use]
pub fn config_dir() -> PathBuf {
    crate::storage::config_dir()
}

/// 默认设置文件路径。
#[must_use]
pub fn settings_path() -> PathBuf {
    config_dir().join("app_settings.json")
}

/// 从指定路径读取设置；缺失或解析失败时回退安全默认值。
#[must_use]
pub fn load_settings_from(path: &Path) -> AppSettings {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AppSettings::default();
    };
    match serde_json::from_str::<AppSettings>(&text) {
        Ok(mut s) => {
            s.sanitize();
            s
        }
        Err(e) => {
            eprintln!("[settings] 解析 {} 失败（回退默认）：{e}", path.display());
            crate::debug_log::warn(
                "settings",
                format!("解析 {} 失败（已回退默认配置）：{e}", path.display()),
            );
            AppSettings::default()
        }
    }
}

/// 从默认路径加载设置。
#[must_use]
pub fn load_settings() -> AppSettings {
    load_settings_from(&settings_path())
}

/// 将设置原子写入指定路径（写临时文件后 rename，避免崩在半截）。
pub fn save_settings_to(path: &Path, settings: &AppSettings) -> Result<(), String> {
    let mut clean = settings.clone();
    clean.sanitize();
    crate::storage::write_json_atomic(path, &clean, "设置")
}

/// 保存到默认路径（失败仅记日志不崩溃）。
pub fn save_settings(settings: &AppSettings) {
    let p = settings_path();
    if let Err(e) = save_settings_to(&p, settings) {
        eprintln!("[settings] 保存失败：{e}");
        crate::debug_log::error("settings", format!("保存应用配置失败：{e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_clamps_out_of_range_values() {
        let mut s = AppSettings {
            onboarding_completed: true,
            apps_view_mode: "unknown".into(),
            virtual_cable_count: 99,
            buffer_profile: "invalid".into(),
            denoise_enabled: true,
            denoise_mix: 180,
            denoise_vad_threshold: 1.5,
            denoise_max_attenuation_db: 75.0,
            eq_enabled: true,
            preamp_db: -50.0,
            band_gains: vec![30.0, -30.0],
            startup_delay_secs: 18,
            hotkey_mic_mute: " Ctrl+Shift+M ".into(),
            hotkey_out_mute: "".into(),
            glass_opacity: 0.12,
            debug_logging: true,
            debug_log_level: "TRACE".into(),
            blacklisted_apps: vec![
                " C:\\Tools\\NahimicSvc64.EXE ".into(),
                "nahimicsvc64.exe".into(),
                "  ".into(),
                "Submixr-Desktop.exe".into(),
            ],
            bt_sink_cod_preset: " SPEAKER ".into(),
            bt_sink_last_device_id: "  dev-1  ".into(),
            ..AppSettings::default()
        };
        s.sanitize();
        assert_eq!(s.bt_sink_cod_preset, "loudspeaker");
        assert_eq!(s.bt_sink_last_device_id, "dev-1");
        assert_eq!(s.blacklisted_apps, vec!["nahimicsvc64.exe".to_string()]);
        assert_eq!(s.apps_view_mode, "list");
        assert_eq!(s.virtual_cable_count, MAX_CABLE_COUNT);
        assert_eq!(s.buffer_profile, "balanced");
        assert_eq!(s.buffer_ms(), 140);
        assert_eq!(s.denoise_mix, 100);
        assert!((s.denoise_vad_threshold - 0.95).abs() < 1e-6);
        assert!((s.denoise_max_attenuation_db - 40.0).abs() < 1e-6);
        assert!((s.preamp_db + 20.0).abs() < 1e-6);
        assert_eq!(s.band_gains.len(), 10);
        assert!((s.band_gains[0] - 24.0).abs() < 1e-6);
        assert!((s.band_gains[1] + 24.0).abs() < 1e-6);
        assert_eq!(s.startup_delay_secs, 15);
        assert_eq!(s.hotkey_mic_mute, "Ctrl+Shift+M");
        assert!((s.glass_opacity - MIN_GLASS_OPACITY).abs() < 1e-6);
        assert!(s.debug_logging);
        assert_eq!(s.debug_log_level, "trace");

        s.debug_log_level = "nonsense".into();
        s.glass_opacity = f32::NAN;
        s.sanitize();
        assert_eq!(s.debug_log_level, "info");
        assert!((s.glass_opacity - DEFAULT_GLASS_OPACITY).abs() < 1e-6);
    }

    #[test]
    fn roundtrip_save_and_load_preserves_onboarding_flag() {
        let dir = std::env::temp_dir().join(format!("submixr-settings-{}", std::process::id()));
        let path = dir.join("app_settings.json");
        let mut s = AppSettings::default();
        s.onboarding_completed = true;
        s.apps_view_mode = "grid".into();
        s.buffer_profile = "low".into();
        s.denoise_vad_threshold = 0.42;

        save_settings_to(&path, &s).expect("写盘应成功");
        let loaded = load_settings_from(&path);
        assert!(loaded.onboarding_completed);
        assert_eq!(loaded.apps_view_mode, "grid");
        assert_eq!(loaded.buffer_ms(), 80);
        assert!((loaded.denoise_vad_threshold - 0.42).abs() < 1e-5);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_falls_back_to_default() {
        let p = std::env::temp_dir().join("nonexistent-submixr-app-settings.json");
        let loaded = load_settings_from(&p);
        assert_eq!(loaded, AppSettings::default());
        assert!(!loaded.onboarding_completed);
    }

    #[test]
    fn legacy_json_without_bt_fields_defaults_safely() {
        let legacy_json = r#"{"onboarding_completed":true,"apps_view_mode":"grid"}"#;
        let mut parsed: AppSettings = serde_json::from_str(legacy_json).expect("应兼容旧版 JSON");
        parsed.sanitize();
        assert!(parsed.onboarding_completed);
        assert!(!parsed.experimental_bt_sink);
        assert!(!parsed.experimental_audio_devices);
        assert!(!parsed.bt_sink_enabled);
        assert!(parsed.bt_sink_auto_discover);
        assert!(parsed.bt_sink_auto_reconnect);
        assert_eq!(parsed.bt_sink_cod_preset, "default");
    }

    #[test]
    fn legacy_entry_flags_are_independent_of_receiver_preferences() {
        let legacy_json = r#"{
            "experimental_bt_sink": false,
            "experimental_audio_devices": false,
            "bt_sink_enabled": true,
            "bt_sink_auto_discover": false,
            "bt_sink_auto_reconnect": false,
            "bt_sink_last_device_id": "phone-1"
        }"#;
        let mut parsed: AppSettings = serde_json::from_str(legacy_json).expect("应兼容旧版配置");
        parsed.sanitize();
        assert!(parsed.bt_sink_enabled);
        assert!(!parsed.bt_sink_auto_discover);
        assert!(!parsed.bt_sink_auto_reconnect);
        assert_eq!(parsed.bt_sink_last_device_id, "phone-1");
    }

    #[test]
    fn roundtrip_preserves_experimental_bt_sink_flag() {
        let dir = std::env::temp_dir().join(format!("submixr-exp-bt-{}", std::process::id()));
        let path = dir.join("app_settings.json");
        let mut s = AppSettings::default();
        assert!(!s.experimental_bt_sink);
        s.experimental_bt_sink = true;

        save_settings_to(&path, &s).expect("写盘应成功");
        let loaded = load_settings_from(&path);
        assert!(loaded.experimental_bt_sink);
        assert!(!loaded.bt_sink_enabled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_preserves_experimental_audio_devices_flag() {
        let dir = std::env::temp_dir().join(format!("submixr-exp-devices-{}", std::process::id()));
        let path = dir.join("app_settings.json");
        let mut s = AppSettings::default();
        assert!(!s.experimental_audio_devices);
        s.experimental_audio_devices = true;

        save_settings_to(&path, &s).expect("写盘应成功");
        let loaded = load_settings_from(&path);
        assert!(loaded.experimental_audio_devices);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
