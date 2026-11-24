//! EqualizerAPO 配置解析（用户迁移路径）。
//!
//! # 为什么兼容 EqualizerAPO
//!
//! EqualizerAPO 是这个领域的事实标准，网上有大量现成配置
//! （耳机校正曲线、房间校正、个人调音）。能让用户**直接加载已有配置**
//! 是真实需求，也是相对其他方案的差异点。
//!
//! # 支持的指令
//!
//! ```text
//! Preamp: -6 dB
//! Filter: ON PK Fc 62 Hz Gain 2 dB Q 1.41
//! Filter: ON LS Fc 105 Hz Gain 4.5 dB Q 0.71
//! Filter: ON HS Fc 8000 Hz Gain 1.5 dB Q 0.71
//! Filter: ON LP Fc 20000 Hz Q 0.71
//! Filter: ON HP Fc 20 Hz Q 0.71
//! Filter: ON BP Fc 1000 Hz Q 2
//! Filter: OFF PK Fc 100 Hz Gain 3 dB Q 1
//! Include: subfolder/other.txt
//! ```
//!
//! # 不支持的指令
//!
//! `GraphicEQ`（图形均衡，是一整条曲线而非单段）、`Convolution`、
//! `Copy`、`Delay`、`Channel` 等 —— **返回警告但不中断加载**。
//! 这是刻意的：用户配置里有一条不支持的指令，不应该让他整个配置都失效。
//!
//! # `Include:` 的安全边界
//!
//! **只允许受管目录内的相对路径**。绝对路径、`..` 上跳、符号链接逃逸
//! 一律拒绝 —— 否则恶意配置可以读取任意文件内容（虽然只是解析错误信息，
//! 但仍是信息泄漏面）。

mod lexer;
mod loader;
mod security;
#[cfg(test)]
mod tests;
mod types;

pub use loader::{load_from_config, load_with_includes};
pub use security::sanitize_include_path;
pub use types::{ParseOutcome, Warning, WarningKind};
