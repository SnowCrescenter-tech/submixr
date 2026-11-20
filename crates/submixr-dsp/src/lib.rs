//! # submixr-dsp — DSP 处理层（降噪 / 均衡器）
//!
//! 本 crate **纯逻辑、不依赖 `windows`**，可在任何平台脱机单测。
//!
//! ## 两块能力
//!
//! | 模块 | 内容 |
//! |---|---|
//! | [`denoise`] | 麦克风 AI 降噪（`nnnoiseless` 封装，固定 480 samples 帧） |
//! | [`eq`] | 动态均衡器（biquad 级联，f64 系数，10 段 31Hz–16kHz） |
//! | [`eq_parser`] | EqualizerAPO 兼容配置解析 |

#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

pub mod denoise;
pub mod eq;
pub mod eq_parser;

/// 工作采样率（Hz）。与虚拟线缆一致。
pub const SAMPLE_RATE: u32 = 48_000;

/// 降噪要求的固定帧长（samples）。
///
/// `nnnoiseless` 的内部模型按 10ms @48kHz 训练，帧长写死。
pub const DENOISE_FRAME_SIZE: usize = 480;

/// EQ 系数变更时的交叉淡化时长（毫秒）。
///
/// 直接替换 biquad 系数会产生状态不连续的阶跃，听感是"咔哒"声（爆音）。
/// 20ms 足够让过渡听不出来，又不会让滑块响应显得迟钝。
pub const COEFF_FADE_MS: u32 = 20;

/// 系数交叉淡化对应的帧数（48kHz 下 20ms = 960 帧）。
pub const COEFF_FADE_FRAMES: usize = (SAMPLE_RATE as usize / 1000) * COEFF_FADE_MS as usize;

/// DSP 层错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DspError {
    /// 降噪帧长不等于 [`DENOISE_FRAME_SIZE`]。
    InvalidFrameSize {
        /// 实际传入的样本数。
        got: usize,
        /// 要求的样本数。
        expected: usize,
    },
    /// 均衡器段索引越界。
    BandOutOfRange {
        /// 请求的段号。
        index: usize,
        /// 实际段数。
        count: usize,
    },
    /// 参数非法（频率/增益/Q 超范围）。
    InvalidParameter(String),
    /// 配置解析失败。
    ParseError {
        /// 出错行号（1 起）。
        line: usize,
        /// 原因。
        message: String,
    },
    /// 段数超出上限。
    TooManyBands {
        /// 请求的段数。
        requested: usize,
        /// 上限。
        max: usize,
    },
}

impl core::fmt::Display for DspError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidFrameSize { got, expected } => {
                write!(f, "降噪帧长必须是 {expected}，实际收到 {got}")
            }
            Self::BandOutOfRange { index, count } => {
                write!(f, "EQ 段索引 {index} 越界（共 {count} 段）")
            }
            Self::InvalidParameter(s) => write!(f, "参数非法：{s}"),
            Self::ParseError { line, message } => write!(f, "第 {line} 行解析失败：{message}"),
            Self::TooManyBands { requested, max } => {
                write!(f, "EQ 段数 {requested} 超过上限 {max}")
            }
        }
    }
}

impl std::error::Error for DspError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_are_consistent() {
        assert_eq!(SAMPLE_RATE, 48_000);
        assert_eq!(DENOISE_FRAME_SIZE, 480);
        // 480 samples @48kHz = 10ms
        assert_eq!(SAMPLE_RATE as usize / 1000 * 10, DENOISE_FRAME_SIZE);
        // 20ms 淡化 = 960 帧
        assert_eq!(COEFF_FADE_FRAMES, 960);
    }

    #[test]
    fn error_display() {
        let e = DspError::InvalidFrameSize {
            got: 512,
            expected: 480,
        };
        assert!(e.to_string().contains("480"));
        assert!(e.to_string().contains("512"));

        let e = DspError::ParseError {
            line: 7,
            message: "未知指令".into(),
        };
        assert!(e.to_string().contains('7'));
        assert!(e.to_string().contains("未知指令"));
    }

    #[test]
    fn error_is_std_error() {
        fn assert_error<T: std::error::Error>() {}
        assert_error::<DspError>();
    }
}
