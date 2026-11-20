//! 配方系统（PRD §7.1 `.submixr.json`）。
//!
//! # 配方是本产品唯一能形成社区效应的载体
//!
//! 用户调好一套「游戏开黑 + 双路同步 + 麦克风降噪」，导出成一个 JSON
//! 发给朋友，朋友导入即用 —— 这是单机工具变成生态的关键。
//! 因此导出/导入必须是**单文件、自包含、可人工阅读**的。
//!
//! # 设计要点
//!
//! ## 1. 设备引用用复合指纹，不用裸 ID
//!
//! 用户换 USB 口后 `endpoint_id` 会变，但 `container_id` 不变；
//! 若只存 `endpoint_id`，分享出去的配方在别人机器上必然失效。
//! 存 `endpoint_id + container_id + friendly_alias` 三级，
//! 由 [`submixr_audio::DeviceFingerprint::resolve_scored`] 按 100/80/40/20 分降级匹配。
//!
//! ## 2. `#[serde(deny_unknown_fields)]` 不能加
//!
//! 未来版本会加字段，老版本读到新文件必须**忽略未知字段**而不是报错，
//! 否则用户升级后回滚版本就打不开配方了。
//!
//! ## 3. 未知字段要**保留**
//!
//! 用 `#[serde(flatten)] extra: BTreeMap<String, Value>` 兜住未知字段，
//! 重新导出时原样写回。这样「老版本打开新配方 → 改个音量 → 另存」
//! 不会把新版本的配置项吃掉。
//!
//! ## 4. `schema_version` 检查是硬要求
//!
//! 主版本不同 → 拒绝加载（有破坏性变更）；
//! 次版本更高 → 接受但提示（向前兼容）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 当前支持的 schema 版本。
pub const SCHEMA_VERSION: &str = "1.0";

/// 配方文件名后缀。
pub const PROFILE_EXTENSION: &str = "submixr.json";

// ===========================================================================
// 错误
// ===========================================================================

/// 配方操作错误。
#[derive(Debug)]
pub enum ProfileError {
    /// JSON 语法错误。
    Json(String),
    /// IO 错误。
    Io(String),
    /// schema 版本不兼容。
    SchemaIncompatible {
        /// 文件里的版本
        found: String,
        /// 本程序支持的版本
        supported: String,
    },
    /// schema 版本缺失。
    SchemaMissing,
    /// 内容校验失败。
    Invalid(String),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "配方 JSON 解析失败：{e}"),
            Self::Io(e) => write!(f, "配方文件读写失败：{e}"),
            Self::SchemaIncompatible { found, supported } => write!(
                f,
                "配方版本不兼容：文件为 {found}，本程序支持 {supported}。\
                 主版本不同意味着有破坏性变更，拒绝加载以免产生错误行为。"
            ),
            Self::SchemaMissing => write!(
                f,
                "配方缺少 schema_version 字段。加这个字段是为了将来能安全地改格式，\
                 请用本程序导出的配方，或手动补上 \"schema_version\": \"{SCHEMA_VERSION}\"。"
            ),
            Self::Invalid(e) => write!(f, "配方内容不合法：{e}"),
        }
    }
}

impl std::error::Error for ProfileError {}

// ===========================================================================
// 核心结构（严格镜像 PRD §7.1）
// ===========================================================================

/// 完整配方。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    /// Schema 版本，如 `"1.0"`。
    pub schema_version: String,
    /// 配方名（用户可见）。
    #[serde(default)]
    pub profile_name: String,

    /// 设备优先级（按 `friendly_alias` 排）。降级时按序尝试。
    #[serde(default)]
    pub device_priority: Vec<String>,
    /// 固定应用（不允许被自动规则移动）。
    #[serde(default)]
    pub pinned_apps: Vec<String>,
    /// 忽略应用（完全不干预）。
    #[serde(default)]
    pub ignored_apps: Vec<String>,
    /// 每应用路由与音量。
    #[serde(default)]
    pub app_routes: Vec<AppRoute>,
    /// 多路输出配置。
    #[serde(default)]
    pub multi_out: MultiOutConfig,
    /// DSP 配置。
    #[serde(default)]
    pub dsp: DspConfig,
    /// 自动化规则。
    #[serde(default)]
    pub automation_rules: Vec<AutomationRule>,

    /// 未知字段（未来版本新增的）。
    ///
    /// 保留它们使「新版配方 → 老版程序改一下 → 另存」不丢信息。
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// 一个应用的路由。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppRoute {
    /// 进程名（小写，含 `.exe`）。
    pub process_name: String,
    /// 目标设备指纹。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_device_fingerprint: Option<DeviceFingerprintDto>,
    /// 音量百分比（0–100）。
    #[serde(default = "default_volume")]
    pub volume_percent: u8,
    /// 是否静音。
    #[serde(default)]
    pub muted: bool,
    /// 未知字段。
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_volume() -> u8 {
    100
}

/// 设备复合指纹（与 `submixr_audio::DeviceFingerprint` 对应）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DeviceFingerprintDto {
    /// 端点 ID（`IMMDevice::GetId()`）。
    #[serde(default)]
    pub endpoint_id: String,
    /// 容器 ID（USB 换口后不变）。
    #[serde(default)]
    pub container_id: String,
    /// 友好名（最终兜底匹配）。
    #[serde(default)]
    pub friendly_alias: String,
}

/// 多路输出配置（PRD §3.3 通路 C）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MultiOutConfig {
    /// 是否启用。
    #[serde(default)]
    pub enabled: bool,
    /// 分配模型。当前只支持 `same_source_fanout`。
    #[serde(default = "default_allocation")]
    pub allocation_model: String,
    /// 各分支。
    #[serde(default)]
    pub branches: Vec<MultiOutBranch>,
}

impl Default for MultiOutConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allocation_model: default_allocation(),
            branches: Vec::new(),
        }
    }
}

fn default_allocation() -> String {
    "same_source_fanout".into()
}

/// 一个输出分支。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MultiOutBranch {
    /// 设备友好名。
    pub device_alias: String,
    /// 增益（0.0–1.0）。
    #[serde(default = "default_gain")]
    pub gain: f32,
    /// 延迟补偿（毫秒）。
    #[serde(default)]
    pub delay_ms: u32,
    /// 未知字段。
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_gain() -> f32 {
    1.0
}

/// DSP 配置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DspConfig {
    /// 麦克风降噪。
    #[serde(default)]
    pub mic_noise_suppression: MicNoiseSuppression,
    /// 各设备的 EQ（key = 设备友好名）。
    #[serde(default)]
    pub device_eq: BTreeMap<String, DeviceEq>,
}

/// 麦克风降噪配置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MicNoiseSuppression {
    /// 是否启用。
    #[serde(default)]
    pub enabled: bool,
    /// 干湿混度 0–100。
    #[serde(default = "default_mix")]
    pub mix_percent: u8,
}

impl Default for MicNoiseSuppression {
    fn default() -> Self {
        Self {
            enabled: false,
            mix_percent: default_mix(),
        }
    }
}

fn default_mix() -> u8 {
    100
}

/// 单设备 EQ。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeviceEq {
    /// 是否启用。
    #[serde(default)]
    pub enabled: bool,
    /// 预放大（dB）。
    #[serde(default)]
    pub preamp_db: f32,
    /// 滤波器列表。
    #[serde(default)]
    pub filters: Vec<EqFilter>,
    /// 未知字段。
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// 一个 EQ 滤波器（与 EqualizerAPO 的 `Filter:` 对应）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EqFilter {
    /// 类型：PK / LS / HS / LP / HP / BP。
    #[serde(rename = "type")]
    pub kind: String,
    /// 中心/拐点频率（Hz）。
    pub freq: f32,
    /// 增益（dB）。LP/HP/BP 忽略。
    #[serde(default)]
    pub gain_db: f32,
    /// Q 值。
    #[serde(default = "default_q")]
    pub q: f32,
    /// 未知字段。
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_q() -> f32 {
    0.71
}

/// 自动化规则（PRD §6.1）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutomationRule {
    /// 规则 ID（唯一）。
    pub id: String,
    /// 触发时机。
    #[serde(default = "default_trigger")]
    pub trigger_on: String,
    /// 匹配的进程名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
    /// 切换到哪台设备（友好名）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_playback_to: Option<String>,
    /// 把其他应用压低到该百分比。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck_other_apps_percent: Option<u8>,
    /// 退出时是否恢复原状态。
    #[serde(default)]
    pub restore_on_exit: bool,
    /// 未知字段。
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_trigger() -> String {
    "audio_session_created".into()
}

// ===========================================================================
// 版本检查
// ===========================================================================

/// 解析 `"1.2"` 为 `(1, 2)`。
fn parse_version(v: &str) -> Option<(u32, u32)> {
    let mut parts = v.split('.');
    let major = parts.next()?.trim().parse().ok()?;
    let minor = parts.next().unwrap_or("0").trim().parse().unwrap_or(0);
    Some((major, minor))
}

/// schema 兼容性判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaCompat {
    /// 完全一致。
    Exact,
    /// 文件次版本更高（本程序能读，但可能忽略新特性）。
    OlderReader {
        /// 文件版本
        file: String,
        /// 本程序版本
        ours: String,
    },
}

/// 检查 schema 版本兼容性。
///
/// # 规则
///
/// | 情况 | 结果 |
/// |---|---|
/// | 主版本不同 | **拒绝**（有破坏性变更） |
/// | 次版本相同 | 接受 |
/// | 次版本更低（文件更老） | 接受（字段都有默认值） |
/// | 次版本更高（文件更新） | 接受 + 警告 |
pub fn check_schema(version: &str) -> Result<SchemaCompat, ProfileError> {
    let Some((file_major, file_minor)) = parse_version(version) else {
        return Err(ProfileError::Invalid(format!(
            "schema_version '{version}' 不是 '主.次' 格式"
        )));
    };
    let Some((our_major, our_minor)) = parse_version(SCHEMA_VERSION) else {
        return Err(ProfileError::Invalid("本程序的 SCHEMA_VERSION 不合法".into()));
    };

    if file_major != our_major {
        return Err(ProfileError::SchemaIncompatible {
            found: version.to_string(),
            supported: SCHEMA_VERSION.to_string(),
        });
    }

    if file_minor > our_minor {
        Ok(SchemaCompat::OlderReader {
            file: version.to_string(),
            ours: SCHEMA_VERSION.to_string(),
        })
    } else {
        Ok(SchemaCompat::Exact)
    }
}

// ===========================================================================
// 序列化 / 反序列化
// ===========================================================================

impl Profile {
    /// 新建一个空配方（带当前 schema 版本）。
    pub fn new(name: &str) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            profile_name: name.to_string(),
            device_priority: Vec::new(),
            pinned_apps: Vec::new(),
            ignored_apps: Vec::new(),
            app_routes: Vec::new(),
            multi_out: MultiOutConfig::default(),
            dsp: DspConfig::default(),
            automation_rules: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// 校验内部一致性。
    ///
    /// # 检查项
    ///
    /// 这些都是「能加载但行为会古怪」的问题，不适合直接拒绝加载，
    /// 但要在导入时告诉用户。
    pub fn validate(&self) -> Vec<String> {
        let mut warnings = Vec::new();

        // 规则 ID 唯一性
        let mut seen = std::collections::HashSet::new();
        for r in &self.automation_rules {
            if !seen.insert(r.id.clone()) {
                warnings.push(format!("规则 ID 重复：{}", r.id));
            }
            if r.id.trim().is_empty() {
                warnings.push("存在空 ID 的规则".into());
            }
        }

        // 分支增益越界
        for b in &self.multi_out.branches {
            if !(0.0..=2.0).contains(&b.gain) {
                warnings.push(format!(
                    "分支「{}」增益 {} 超出建议范围 0.0–2.0",
                    b.device_alias, b.gain
                ));
            }
            if b.delay_ms > 100 {
                warnings.push(format!(
                    "分支「{}」延迟 {}ms 超出 PRD 的 ±100ms 范围",
                    b.device_alias, b.delay_ms
                ));
            }
        }

        // 分配模型
        if self.multi_out.enabled && self.multi_out.allocation_model != "same_source_fanout" {
            warnings.push(format!(
                "不认识的 allocation_model「{}」，将按 same_source_fanout 处理",
                self.multi_out.allocation_model
            ));
        }

        // 路由里的音量
        for r in &self.app_routes {
            if r.volume_percent > 100 {
                warnings.push(format!(
                    "应用「{}」音量 {}% 超过 100%",
                    r.process_name, r.volume_percent
                ));
            }
        }

        // 降噪混度
        if self.dsp.mic_noise_suppression.mix_percent > 100 {
            warnings.push("降噪混度超过 100%".into());
        }

        // EQ 类型
        for (dev, eq) in &self.dsp.device_eq {
            for f in &eq.filters {
                const KNOWN: &[&str] = &["PK", "LS", "HS", "LP", "HP", "BP", "AP"];
                if !KNOWN.iter().any(|k| k.eq_ignore_ascii_case(&f.kind)) {
                    warnings.push(format!(
                        "设备「{dev}」的滤波器类型「{}」不支持（已支持 PK/LS/HS/LP/HP/BP/AP）",
                        f.kind
                    ));
                }
            }
        }

        warnings
    }

    /// 序列化为带缩进的 JSON（人类可读，便于分享和 diff）。
    pub fn to_json(&self) -> Result<String, ProfileError> {
        serde_json::to_string_pretty(self).map_err(|e| ProfileError::Json(e.to_string()))
    }

    /// 从 JSON 解析（含 schema 检查）。
    pub fn from_json(text: &str) -> Result<(Self, SchemaCompat), ProfileError> {
        // 先探一下 schema_version：缺失要给出友好错误，而不是 serde 的一句
        // "missing field schema_version"
        let probe: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ProfileError::Json(e.to_string()))?;
        let Some(version) = probe.get("schema_version").and_then(|v| v.as_str()) else {
            return Err(ProfileError::SchemaMissing);
        };

        let compat = check_schema(version)?;

        let profile: Self =
            serde_json::from_str(text).map_err(|e| ProfileError::Json(e.to_string()))?;

        Ok((profile, compat))
    }

    // ---------------------------------------------------------------------
    // 文件读写（导出/导入 = 配方分享）
    // ---------------------------------------------------------------------

    /// 写到文件（导出）。
    ///
    /// 若路径不以 `.json` 结尾，自动补 `.submixr.json`。
    pub fn save_to(&self, path: impl AsRef<Path>) -> Result<PathBuf, ProfileError> {
        let path = normalize_profile_path(path.as_ref());
        let json = self.to_json()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| ProfileError::Io(format!("创建目录失败：{e}")))?;
            }
        }
        std::fs::write(&path, json).map_err(|e| ProfileError::Io(format!("写入失败：{e}")))?;
        Ok(path)
    }

    /// 从文件读（导入）。
    pub fn load_from(path: impl AsRef<Path>) -> Result<(Self, SchemaCompat), ProfileError> {
        let text = std::fs::read_to_string(path.as_ref())
            .map_err(|e| ProfileError::Io(format!("读取失败：{e}")))?;
        Self::from_json(&text)
    }
}

/// 确保路径带正确后缀。
fn normalize_profile_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s.ends_with(".json") {
        path.to_path_buf()
    } else {
        PathBuf::from(format!("{s}.{PROFILE_EXTENSION}"))
    }
}

// ===========================================================================
// 内置预设
// ===========================================================================

/// 内置预设配方。
///
/// 这些是 `Profile` 的静态构造，不依赖任何设备 ——
/// 用户首次启动时看到的是「对着已装设备解析过的」实例。
pub fn builtin_presets() -> Vec<Profile> {
    vec![
        game_preset(),
        stream_preset(),
        music_preset(),
        night_preset(),
    ]
}

/// 游戏开黑：头戴耳机优先，语音压低背景音乐。
fn game_preset() -> Profile {
    let mut p = Profile::new("游戏开黑");
    p.device_priority = vec!["头戴式游戏耳机".into(), "桌面有源音箱".into()];
    p.pinned_apps = vec!["discord.exe".into()];
    p.ignored_apps = vec!["obs64.exe".into()];

    p.multi_out = MultiOutConfig {
        enabled: false,
        allocation_model: default_allocation(),
        branches: vec![
            MultiOutBranch {
                device_alias: "头戴式游戏耳机".into(),
                gain: 1.0,
                delay_ms: 0,
                extra: BTreeMap::new(),
            },
            MultiOutBranch {
                device_alias: "桌面有源音箱".into(),
                gain: 0.65,
                delay_ms: 14,
                extra: BTreeMap::new(),
            },
        ],
    };

    p.dsp.mic_noise_suppression = MicNoiseSuppression {
        enabled: true,
        mix_percent: 85,
    };

    p.automation_rules = vec![AutomationRule {
        id: "rule_gaming".into(),
        trigger_on: "audio_session_created".into(),
        process_name: Some("cs2.exe".into()),
        switch_playback_to: Some("头戴式游戏耳机".into()),
        duck_other_apps_percent: Some(50),
        restore_on_exit: true,
        extra: BTreeMap::new(),
    }];

    p
}

/// 直播分轨：游戏声和麦克风分开送。
fn stream_preset() -> Profile {
    let mut p = Profile::new("直播分轨");
    p.device_priority = vec![
        "头戴式游戏耳机".into(),
        submixr_virt::branding::product_name(1).into(),
        submixr_virt::branding::product_name(2).into(),
    ];
    p.pinned_apps = vec!["obs64.exe".into()];
    p.ignored_apps = Vec::new();

    p.multi_out = MultiOutConfig {
        enabled: true,
        allocation_model: default_allocation(),
        branches: vec![
            MultiOutBranch {
                device_alias: "头戴式游戏耳机".into(),
                gain: 1.0,
                delay_ms: 0,
                extra: BTreeMap::new(),
            },
            MultiOutBranch {
                device_alias: submixr_virt::branding::product_name(1).into(),
                gain: 1.0,
                delay_ms: 0,
                extra: BTreeMap::new(),
            },
        ],
    };

    // 直播对麦克风质量要求最高
    p.dsp.mic_noise_suppression = MicNoiseSuppression {
        enabled: true,
        mix_percent: 100,
    };
    p.dsp.device_eq.insert(
        "头戴式游戏耳机".into(),
        DeviceEq {
            enabled: true,
            preamp_db: -2.0,
            filters: vec![
                EqFilter {
                    kind: "PK".into(),
                    freq: 62.0,
                    gain_db: 2.0,
                    q: 1.41,
                    extra: BTreeMap::new(),
                },
                EqFilter {
                    kind: "HS".into(),
                    freq: 8000.0,
                    gain_db: 1.5,
                    q: 0.71,
                    extra: BTreeMap::new(),
                },
            ],
            extra: BTreeMap::new(),
        },
    );

    p
}

/// 纯音乐：接近平直，只做轻微高低频修饰。
fn music_preset() -> Profile {
    let mut p = Profile::new("纯音乐");
    p.device_priority = vec!["桌面有源音箱".into(), "头戴式游戏耳机".into()];
    p.multi_out = MultiOutConfig {
        enabled: false,
        allocation_model: default_allocation(),
        branches: Vec::new(),
    };
    // 纯音乐不降噪（会损伤音乐细节）
    p.dsp.mic_noise_suppression = MicNoiseSuppression {
        enabled: false,
        mix_percent: 0,
    };
    p
}

/// 深夜不扰民：压低低频（穿透力最强），多设备只留耳机。
fn night_preset() -> Profile {
    let mut p = Profile::new("深夜不扰民");
    p.device_priority = vec!["头戴式游戏耳机".into()];
    p.multi_out = MultiOutConfig {
        enabled: false,
        allocation_model: default_allocation(),
        branches: Vec::new(),
    };
    // 削掉 80Hz 以下：低频最容易穿墙
    p.dsp.device_eq.insert(
        "头戴式游戏耳机".into(),
        DeviceEq {
            enabled: true,
            preamp_db: 0.0,
            filters: vec![
                EqFilter {
                    kind: "HP".into(),
                    freq: 80.0,
                    gain_db: 0.0,
                    q: 0.71,
                    extra: BTreeMap::new(),
                },
                EqFilter {
                    kind: "PK".into(),
                    freq: 200.0,
                    gain_db: -3.0,
                    q: 1.0,
                    extra: BTreeMap::new(),
                },
            ],
            extra: BTreeMap::new(),
        },
    );
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_profile_has_current_schema() {
        let p = Profile::new("测试");
        assert_eq!(p.schema_version, SCHEMA_VERSION);
        assert_eq!(p.profile_name, "测试");
    }

    #[test]
    fn roundtrip_preserves_everything() {
        let p = game_preset();
        let json = p.to_json().unwrap();
        let (back, compat) = Profile::from_json(&json).unwrap();
        assert_eq!(compat, SchemaCompat::Exact);
        assert_eq!(back, p, "序列化往返必须完全一致");
    }

    #[test]
    fn all_presets_roundtrip_and_validate() {
        for p in builtin_presets() {
            let json = p.to_json().unwrap();
            let (back, _) = Profile::from_json(&json).unwrap();
            assert_eq!(back, p, "预设「{}」往返失败", p.profile_name);

            // 预设本身不该有警告
            let warnings = p.validate();
            assert!(
                warnings.is_empty(),
                "预设「{}」应无警告，实际：{warnings:?}",
                p.profile_name
            );
        }
    }

    #[test]
    fn prd_example_parses() {
        // 用 PRD §7.1 的原始 JSON（去掉注释）验证真能解析
        let json = r#"{
          "schema_version": "1.0",
          "profile_name": "游戏开黑与双路同步",
          "device_priority": ["头戴式游戏耳机", "桌面有源音箱", "显示器内置扬声器"],
          "pinned_apps": ["Spotify.exe", "Discord.exe"],
          "ignored_apps": ["Cubase13.exe"],
          "app_routes": [
            {
              "process_name": "chrome.exe",
              "target_device_fingerprint": {
                "endpoint_id": "{0.0.0.00000000}.{abc}",
                "container_id": "{def}",
                "friendly_alias": "桌面有源音箱"
              },
              "volume_percent": 70,
              "muted": false
            }
          ],
          "multi_out": {
            "enabled": true,
            "allocation_model": "same_source_fanout",
            "branches": [
              { "device_alias": "头戴式游戏耳机", "gain": 1.0, "delay_ms": 0 },
              { "device_alias": "桌面有源音箱", "gain": 0.65, "delay_ms": 14 }
            ]
          },
          "dsp": {
            "mic_noise_suppression": { "enabled": true, "mix_percent": 85 },
            "device_eq": {
              "头戴式游戏耳机": {
                "enabled": true, "preamp_db": -2.0,
                "filters": [
                  { "type": "PK", "freq": 62.0, "gain_db": 2.0, "q": 1.41 },
                  { "type": "HS", "freq": 8000.0, "gain_db": 1.5, "q": 0.71 }
                ]
              }
            }
          },
          "automation_rules": [
            {
              "id": "rule_gaming",
              "trigger_on": "audio_session_created",
              "process_name": "cs2.exe",
              "switch_playback_to": "头戴式游戏耳机",
              "duck_other_apps_percent": 50,
              "restore_on_exit": true
            }
          ]
        }"#;

        let (p, compat) = Profile::from_json(json).unwrap();
        assert_eq!(compat, SchemaCompat::Exact);
        assert_eq!(p.profile_name, "游戏开黑与双路同步");
        assert_eq!(p.device_priority.len(), 3);
        assert_eq!(p.app_routes.len(), 1);
        assert_eq!(p.app_routes[0].volume_percent, 70);
        assert!(!p.app_routes[0].muted);
        assert_eq!(p.multi_out.branches.len(), 2);
        assert_eq!(p.multi_out.branches[1].delay_ms, 14);
        assert_eq!(p.dsp.mic_noise_suppression.mix_percent, 85);
        assert_eq!(p.automation_rules[0].duck_other_apps_percent, Some(50));
        assert!(p.validate().is_empty(), "PRD 示例应无警告");
    }

    #[test]
    fn missing_schema_version_gives_friendly_error() {
        let json = r#"{"profile_name": "x"}"#;
        match Profile::from_json(json) {
            Err(ProfileError::SchemaMissing) => {}
            other => panic!("应报 SchemaMissing，实际 {other:?}"),
        }
    }

    #[test]
    fn incompatible_major_version_rejected() {
        let json = r#"{"schema_version": "2.0", "profile_name": "未来配方"}"#;
        match Profile::from_json(json) {
            Err(ProfileError::SchemaIncompatible { found, supported }) => {
                assert_eq!(found, "2.0");
                assert_eq!(supported, SCHEMA_VERSION);
            }
            other => panic!("主版本不同应拒绝，实际 {other:?}"),
        }
    }

    #[test]
    fn newer_minor_version_accepted_with_notice() {
        // "1.9" 比当前 "1.0" 次版本高：能读，但要提示
        let json = r#"{"schema_version": "1.9", "profile_name": "较新"}"#;
        let (p, compat) = Profile::from_json(json).unwrap();
        assert_eq!(p.profile_name, "较新");
        match compat {
            SchemaCompat::OlderReader { file, ours } => {
                assert_eq!(file, "1.9");
                assert_eq!(ours, SCHEMA_VERSION);
            }
            other => panic!("次版本更高应给 OlderReader，实际 {other:?}"),
        }
    }

    #[test]
    fn older_minor_version_is_exact() {
        let json = r#"{"schema_version": "1.0", "profile_name": "x"}"#;
        let (_, compat) = Profile::from_json(json).unwrap();
        assert_eq!(compat, SchemaCompat::Exact);
    }

    #[test]
    fn unknown_fields_are_preserved() {
        // 未来版本加了字段，老版本改一下再另存不能丢
        let json = r#"{
            "schema_version": "1.0",
            "profile_name": "带新字段",
            "future_feature": { "nested": [1, 2, 3] },
            "app_routes": [{
                "process_name": "a.exe",
                "volume_percent": 50,
                "future_route_flag": true
            }]
        }"#;
        let (p, _) = Profile::from_json(json).unwrap();
        assert!(p.extra.contains_key("future_feature"), "顶层未知字段应保留");
        assert!(
            p.app_routes[0].extra.contains_key("future_route_flag"),
            "嵌套未知字段也应保留"
        );

        // 重新导出后，未知字段还在
        let out = p.to_json().unwrap();
        assert!(out.contains("future_feature"));
        assert!(out.contains("nested"));
        assert!(out.contains("future_route_flag"));
    }

    #[test]
    fn minimal_json_uses_defaults() {
        // 只给 schema_version：其余全部走默认值，不报错
        let json = r#"{"schema_version": "1.0"}"#;
        let (p, _) = Profile::from_json(json).unwrap();
        assert_eq!(p.profile_name, "");
        assert!(p.device_priority.is_empty());
        assert!(!p.multi_out.enabled);
        assert_eq!(p.multi_out.allocation_model, "same_source_fanout");
        assert!(!p.dsp.mic_noise_suppression.enabled);
    }

    #[test]
    fn validate_catches_duplicate_rule_ids() {
        let mut p = Profile::new("x");
        p.automation_rules = vec![
            AutomationRule {
                id: "same".into(),
                ..make_rule("same")
            },
            AutomationRule {
                id: "same".into(),
                ..make_rule("same")
            },
        ];
        let w = p.validate();
        assert!(w.iter().any(|s| s.contains("重复")), "应检出重复 ID：{w:?}");
    }

    fn make_rule(id: &str) -> AutomationRule {
        AutomationRule {
            id: id.into(),
            trigger_on: default_trigger(),
            process_name: None,
            switch_playback_to: None,
            duck_other_apps_percent: None,
            restore_on_exit: false,
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn validate_catches_bad_gain_and_delay() {
        let mut p = Profile::new("x");
        p.multi_out.enabled = true;
        p.multi_out.branches = vec![MultiOutBranch {
            device_alias: "音箱".into(),
            gain: 5.0,
            delay_ms: 500,
            extra: BTreeMap::new(),
        }];
        let w = p.validate();
        assert!(w.iter().any(|s| s.contains("增益")), "{w:?}");
        assert!(w.iter().any(|s| s.contains("延迟")), "{w:?}");
    }

    #[test]
    fn validate_catches_unknown_filter_type() {
        let mut p = Profile::new("x");
        p.dsp.device_eq.insert(
            "x".into(),
            DeviceEq {
                enabled: true,
                preamp_db: 0.0,
                filters: vec![EqFilter {
                    kind: "NOT_A_TYPE".into(),
                    freq: 100.0,
                    gain_db: 0.0,
                    q: 1.0,
                    extra: BTreeMap::new(),
                }],
                extra: BTreeMap::new(),
            },
        );
        let w = p.validate();
        assert!(w.iter().any(|s| s.contains("不支持")), "{w:?}");
    }

    #[test]
    fn save_and_load_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "submixr-profile-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let p = stream_preset();
        let path = p.save_to(dir.join("mystream")).unwrap();
        assert!(path.exists(), "文件应已创建");
        assert!(
            path.to_string_lossy().ends_with(".submixr.json"),
            "应自动补后缀，实际 {path:?}"
        );

        let (back, compat) = Profile::load_from(&path).unwrap();
        assert_eq!(compat, SchemaCompat::Exact);
        assert_eq!(back, p);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_keeps_existing_json_extension() {
        let dir = std::env::temp_dir().join(format!(
            "submixr-profile-test2-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let p = Profile::new("x");
        let path = p.save_to(dir.join("explicit.json")).unwrap();
        assert!(path.to_string_lossy().ends_with("explicit.json"));
        assert!(!path.to_string_lossy().ends_with(".submixr.json"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_names_are_distinct_and_nonempty() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 4, "PRD 要求 3-5 个预设");
        let mut seen = std::collections::HashSet::new();
        for p in &presets {
            assert!(!p.profile_name.is_empty());
            assert!(seen.insert(p.profile_name.clone()), "预设名重复");
        }
    }

    #[test]
    fn parse_version_handles_variants() {
        assert_eq!(parse_version("1.0"), Some((1, 0)));
        assert_eq!(parse_version("2.15"), Some((2, 15)));
        assert_eq!(parse_version("3"), Some((3, 0)));
        assert_eq!(parse_version("abc"), None);
    }

    #[test]
    fn check_schema_rejects_garbage_version() {
        assert!(check_schema("not-a-version").is_err());
        assert!(check_schema("").is_err());
    }

    #[test]
    fn json_is_human_readable() {
        let json = game_preset().to_json().unwrap();
        assert!(json.contains('\n'), "应带缩进（便于分享和 diff）");
        assert!(json.contains("\"schema_version\""));
        // 不应有转义的中文（serde_json 默认输出 UTF-8 原文）
        assert!(json.contains("游戏开黑"));
    }
}
