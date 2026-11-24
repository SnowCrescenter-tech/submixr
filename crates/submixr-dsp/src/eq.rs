//! 动态均衡器：biquad（二阶 IIR）级联。
//!
//! # 为什么用 biquad 级联
//!
//! 单个 biquad 只能做一个峰/架/通带，多段 EQ 就是把多个 biquad 串起来。
//! 相比 FFT 重叠相加，biquad 级联的优势是**零延迟、低 CPU**，
//! 代价是相位响应不如线性相位 FIR —— 但对人声/乐器调整完全够用，
//! 且 EqualizerAPO 本身就是这么做的（迁移兼容性天然一致）。
//!
//! # 系数精度
//!
//! 内部全用 **f64**：低频段（如 31Hz）的系数在 f32 下会因相消误差
//! 导致响应偏离设计值，尤其是在 Q 较高时。f64 的额外开销可以忽略
//! （48kHz 立体声下每段每帧只是几次乘加）。
//!
//! # 系数变更必须平滑（这是 EQ 产品化的必过关）
//!
//! 直接换系数会让滤波器状态不连续，产生阶跃 —— 听感是"咔哒"声（爆音）。
//! 本模块的做法是**双滤波器交叉淡化**：
//!
//! ```text
//! 变更时：  old_coeffs 淡出 ─┐
//!                             ├─► 混合输出
//!           new_coeffs 淡入 ─┘
//!           在 COEFF_FADE_FRAMES（20ms）内完成
//! ```
//!
//! 20ms 是权衡：足够让过渡听不出来，又不会让滑块拖动显得迟钝。

mod biquad;
mod dynamic;
mod fade;
#[cfg(test)]
mod tests;

pub use biquad::{BiquadCoeffs, FilterKind};
pub use dynamic::{
    DynamicEq, DEFAULT_BANDS, DEFAULT_FREQUENCIES, GAIN_MAX_DB, GAIN_MIN_DB, MAX_BANDS,
    PREAMP_MAX_DB, PREAMP_MIN_DB,
};
