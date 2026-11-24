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

mod codec;
mod presets;
#[cfg(test)]
mod tests;
mod types;

pub use codec::{check_schema, SchemaCompat};
pub use presets::builtin_presets;
pub use types::{
    AppRoute, AutomationRule, DeviceEq, DeviceFingerprintDto, DspConfig, EqFilter,
    MicNoiseSuppression, MultiOutBranch, MultiOutConfig, Profile, ProfileError, PROFILE_EXTENSION,
    SCHEMA_VERSION,
};
