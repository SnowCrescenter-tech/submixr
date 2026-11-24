//! 配方系统错误定义、版本常量与 Serde 数据模型。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::persist::DeviceFingerprintDto;

/// 当前支持的 schema 版本。
pub const SCHEMA_VERSION: &str = "1.0";

/// 配方文件名后缀。
pub const PROFILE_EXTENSION: &str = "submixr.json";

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

pub(super) fn default_allocation() -> String {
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
    /// 类型：PK / LS / HS / LP / HP / BP / AP。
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

pub(super) fn default_trigger() -> String {
    "audio_session_created".into()
}
