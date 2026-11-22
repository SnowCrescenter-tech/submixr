//! 麦克风 AI 降噪（`nnnoiseless` 封装）。
//!
//! # 它做什么
//!
//! `nnnoiseless` 是 RNNoise 的纯 Rust 移植：一个 GRU 网络，对 10ms 帧
//! （480 samples @ 48kHz）估计每个频带的噪声增益，再据此抑制噪声。
//! 实测单帧耗时 **70.3µs**，占 10ms 预算的 **0.7%** —— 可以在实时路径上跑。
//!
//! # 三个必须注意的契约
//!
//! ## 1. 固定 480 samples
//!
//! 模型按 10ms @48kHz 训练，帧长写死。传错长度会 panic，
//! 所以本模块对外一律校验并返回 [`DspError::InvalidFrameSize`]。
//!
//! ## 2. 样本范围是 **i16 量级**，不是 [-1, 1]
//!
//! 这是最容易踩的坑（`nnnoiseless` 文档明确说明）：
//!
//! ```text
//! 输入输出虽然类型是 f32，但取值范围必须是 [-32768.0, 32767.0]
//! 而不是更常见的 [-1.0, 1.0]
//! ```
//!
//! 传 `[-1, 1]` 的浮点样本进去，网络会把它们当成极安静的信号，
//! 输出接近于零 —— 表现为"降噪后彻底没声音了"，且**没有任何报错**。
//! 本模块的 [`NoiseSuppressor::process`] 接收 `&mut [i16]`，
//! 内部做 i16 ↔ f32 转换，调用方不需要关心这个坑。
//!
//! ## 3. 前几帧有 fade-in 伪影
//!
//! 官方建议丢弃首个输出。本模块用 `warmed_up` 标记：
//! 第一帧输出直接透传原始信号，避免用户按下开关时听到突兀的淡入。
//!
//! # 干湿混合
//!
//! `mix_percent` 控制降噪强度：
//! * `100` = 全降噪（只输出模型结果）
//! * `0` = 原声（完全 bypass）
//! * `50` = 各占一半
//!
//! # 零开销关闭
//!
//! 调用方应持有 `Option<NoiseSuppressor>`：
//! 关闭降噪时置 `None`，**不创建 `DenoiseState`**，从而做到真正的零开销。
//! 只把混度设成 0 仍会跑模型（用于保持状态连续，便于用户来回拖动滑块）。

use crate::{DspError, DENOISE_FRAME_SIZE};

/// i16 的上下界（`nnnoiseless` 要求 f32 样本落在这个区间）。
const INT16_MIN_F: f32 = -32_768.0;
const INT16_MAX_F: f32 = 32_767.0;

/// 模型推理用的共享 `DenoiseState`。
///
/// `nnnoiseless::DenoiseState` 内部持有 GRU 隐藏状态，
/// **必须跨帧复用**才能保证降噪连续；每帧新建会丢失历史、
/// 导致输出在每个 10ms 边界出现不连续（听感是"突突"的低频噪声）。
///
/// 它本身不是 `Sync`（含可变状态），所以由 [`NoiseSuppressor`] 独占持有。
type State = Box<nnnoiseless::DenoiseState<'static>>;

/// 麦克风 AI 降噪器。
pub struct NoiseSuppressor {
    /// 模型状态（生命周期与降噪器一致，保证跨帧连续）。
    state: State,
    /// 干湿混合度（0..=100）。100 = 全降噪。
    mix_percent: u8,
    /// 模型推理的 f32 输入缓冲（预分配，避免每帧分配）。
    input_f32: [f32; DENOISE_FRAME_SIZE],
    /// 模型推理的 f32 输出缓冲。
    output_f32: [f32; DENOISE_FRAME_SIZE],
    /// 原始信号副本（用于干湿混合）。
    dry: [i16; DENOISE_FRAME_SIZE],
    /// 是否已经过第一帧（首帧有 fade-in 伪影，需要特殊处理）。
    warmed_up: bool,
    /// 累计处理的帧数（诊断用）。
    frames_processed: u64,
    /// 最近一帧的 VAD（语音活动概率，0.0..=1.0）。
    last_vad: f32,
    /// 额外 VAD 语音门控阈值（0.0 = 关闭，0.0..=0.95）。
    vad_threshold: f32,
    /// 未达到 VAD 阈值时的最大衰减（dB，0.0..=40.0）。
    max_attenuation_db: f32,
    /// 平滑门控增益系数（防止开合帧瞬变咔哒声）。
    gate_gain: f32,
}

impl std::fmt::Debug for NoiseSuppressor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoiseSuppressor")
            .field("mix_percent", &self.mix_percent)
            .field("vad_threshold", &self.vad_threshold)
            .field("max_attenuation_db", &self.max_attenuation_db)
            .field("frames_processed", &self.frames_processed)
            .field("warmed_up", &self.warmed_up)
            .finish()
    }
}

impl NoiseSuppressor {
    /// 创建降噪器。
    ///
    /// `mix_percent` 会被钳到 `0..=100`。
    ///
    /// # 开销
    ///
    /// 构造函数会加载 RNNoise 权重并初始化 GRU 状态（毫秒级一次性成本）。
    /// **不要在实时音频回调里调用**。
    pub fn new(mix_percent: u8) -> Self {
        Self {
            state: nnnoiseless::DenoiseState::new(),
            mix_percent: mix_percent.min(100),
            input_f32: [0.0; DENOISE_FRAME_SIZE],
            output_f32: [0.0; DENOISE_FRAME_SIZE],
            dry: [0; DENOISE_FRAME_SIZE],
            warmed_up: false,
            frames_processed: 0,
            last_vad: 0.0,
            vad_threshold: 0.0,
            max_attenuation_db: 24.0,
            gate_gain: 1.0,
        }
    }

    /// 当前干湿混合度（0..=100）。
    pub fn mix_percent(&self) -> u8 {
        self.mix_percent
    }

    /// 调整干湿混合度。**不重置模型状态**（切换是平滑的）。
    pub fn set_mix_percent(&mut self, mix_percent: u8) {
        self.mix_percent = mix_percent.min(100);
    }

    /// 降噪是否实际改变输出（混度 > 0）。
    ///
    /// 混度为 0 时模型仍在跑以保持状态连续；若要零开销，
    /// 调用方应把整个 `Option<NoiseSuppressor>` 置为 `None`。
    pub fn is_active(&self) -> bool {
        self.mix_percent > 0
    }

    /// 累计处理的帧数。
    pub fn frames_processed(&self) -> u64 {
        self.frames_processed
    }

    /// 最近一帧的语音活动概率（0.0 = 静音/噪声，1.0 = 明确有人声）。
    ///
    /// 可直接驱动 UI 的"正在说话"指示器，无需额外做 VAD。
    pub fn last_vad(&self) -> f32 {
        self.last_vad
    }

    /// 获取 VAD 门控阈值（0.0 表示未启用额外门控）。
    pub fn vad_threshold(&self) -> f32 {
        self.vad_threshold
    }

    /// 设置 VAD 语音门控阈值（钳位到 `0.0..=0.95`；设为 `0.0` 关闭门控）。
    pub fn set_vad_threshold(&mut self, threshold: f32) {
        self.vad_threshold = if threshold.is_nan() {
            0.0
        } else {
            threshold.clamp(0.0, 0.95)
        };
        if self.vad_threshold <= 0.0 {
            self.gate_gain = 1.0;
        }
    }

    /// 获取门控静音最大衰减（dB，0.0..=40.0）。
    pub fn max_attenuation_db(&self) -> f32 {
        self.max_attenuation_db
    }

    /// 设置门控未触发时的最大衰减上限（dB，钳位到 `0.0..=40.0`）。
    pub fn set_max_attenuation_db(&mut self, db: f32) {
        self.max_attenuation_db = if db.is_nan() {
            24.0
        } else {
            db.clamp(0.0, 40.0)
        };
    }

    /// 重置降噪器状态（切换设备/重新开流时调用）。
    ///
    /// `nnnoiseless` 未暴露状态重置接口，这里重建 `DenoiseState`。
    /// 有一次性成本，**不要在每帧调用**。
    pub fn reset(&mut self) {
        self.state = nnnoiseless::DenoiseState::new();
        self.input_f32 = [0.0; DENOISE_FRAME_SIZE];
        self.output_f32 = [0.0; DENOISE_FRAME_SIZE];
        self.dry = [0; DENOISE_FRAME_SIZE];
        self.warmed_up = false;
        self.last_vad = 0.0;
        self.gate_gain = 1.0;
    }

    /// 处理一帧（480 samples，i16，原地修改）。
    ///
    /// # 错误
    ///
    /// `frame.len() != 480` 时返回 [`DspError::InvalidFrameSize`]。
    ///
    /// # 实时安全
    ///
    /// 不分配内存、不加锁、不 panic。
    pub fn process(&mut self, frame: &mut [i16]) -> Result<(), DspError> {
        if frame.len() != DENOISE_FRAME_SIZE {
            return Err(DspError::InvalidFrameSize {
                got: frame.len(),
                expected: DENOISE_FRAME_SIZE,
            });
        }

        // 保存原始信号（干信号）
        self.dry.copy_from_slice(frame);

        // i16 → f32：**保持 i16 量级**（nnnoiseless 的契约，见模块文档）
        for (dst, src) in self.input_f32.iter_mut().zip(frame.iter()) {
            *dst = *src as f32;
        }

        // 模型推理（复用 state，保证跨帧连续）
        let vad = self.state.process_frame(&mut self.output_f32, &self.input_f32);
        self.last_vad = vad;
        self.frames_processed += 1;

        // 首帧：直接透传干信号。
        //
        // 官方文档说首个输出含 fade-in 伪影；与其让用户听到突兀的淡入，
        // 不如第一帧原样输出（只有 10ms，听不出差别）。
        if !self.warmed_up {
            self.warmed_up = true;
            return Ok(());
        }

        // 干湿混合
        let wet = self.mix_percent as f32 / 100.0;
        let dry_gain = 1.0 - wet;

        // 可选 VAD 门控平滑包络（threshold == 0 时保持 1.0，完全兼容原有干湿输出）
        let gate = if self.vad_threshold > 0.0 {
            let target = if self.last_vad >= self.vad_threshold {
                1.0
            } else {
                10_f32.powf(-self.max_attenuation_db / 20.0)
            };
            let alpha = if target > self.gate_gain { 0.55 } else { 0.15 };
            self.gate_gain += (target - self.gate_gain) * alpha;
            self.gate_gain
        } else {
            self.gate_gain = 1.0;
            1.0
        };

        for (out, (d, w)) in frame
            .iter_mut()
            .zip(self.dry.iter().zip(self.output_f32.iter()))
        {
            let mixed = (*d as f32 * dry_gain + *w * wet) * gate;
            *out = to_i16_saturating(mixed);
        }

        Ok(())
    }
}

/// f32（i16 量级）→ i16，带饱和钳位。
///
/// 饱和而非回绕：回绕会把一个响亮的正峰变成刺耳的负峰（爆音）。
fn to_i16_saturating(v: f32) -> i16 {
    if v.is_nan() {
        return 0;
    }
    v.clamp(INT16_MIN_F, INT16_MAX_F) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;

    const SR: f32 = SAMPLE_RATE as f32;

    /// 造一段确定性测试信号（正弦）。
    fn tone(freq: f32, amp: i16) -> Vec<i16> {
        (0..DENOISE_FRAME_SIZE)
            .map(|i| {
                let t = i as f32 / SR;
                ((t * std::f32::consts::TAU * freq).sin() * amp as f32) as i16
            })
            .collect()
    }

    /// 造"正弦 + 白噪声"信号（降噪的典型输入）。
    fn noisy_tone(freq: f32, tone_amp: f32, noise_amp: f32) -> Vec<i16> {
        (0..DENOISE_FRAME_SIZE)
            .map(|i| {
                let t = i as f32 / SR;
                let s = (t * std::f32::consts::TAU * freq).sin() * tone_amp;
                // 确定性伪随机噪声（LCG）
                let n = (((i as u32).wrapping_mul(1_103_515_245).wrapping_add(12_345)
                    >> 8) as f32
                    / 16_777_216.0)
                    * 2.0
                    - 1.0;
                (s + n * noise_amp) as i16
            })
            .collect()
    }

    #[test]
    fn new_clamps_mix() {
        assert_eq!(NoiseSuppressor::new(0).mix_percent(), 0);
        assert_eq!(NoiseSuppressor::new(100).mix_percent(), 100);
        assert_eq!(NoiseSuppressor::new(200).mix_percent(), 100, "超范围应钳位");
    }

    #[test]
    fn process_rejects_wrong_frame_size() {
        let mut ns = NoiseSuppressor::new(100);

        let mut short = vec![0i16; 256];
        assert!(matches!(
            ns.process(&mut short).unwrap_err(),
            DspError::InvalidFrameSize {
                got: 256,
                expected: 480
            }
        ));

        let mut long = vec![0i16; 960];
        assert!(matches!(
            ns.process(&mut long).unwrap_err(),
            DspError::InvalidFrameSize { got: 960, .. }
        ));

        // 正确长度应当通过
        let mut ok = vec![0i16; DENOISE_FRAME_SIZE];
        assert!(ns.process(&mut ok).is_ok());
    }

    #[test]
    fn first_frame_passes_through_dry_signal() {
        let mut ns = NoiseSuppressor::new(100);
        let original = tone(440.0, 8000);
        let mut frame = original.clone();
        ns.process(&mut frame).unwrap();

        assert_eq!(frame, original, "首帧必须透传原始信号（避免 fade-in 伪影）");
        assert_eq!(ns.frames_processed(), 1);
    }

    #[test]
    fn mix_zero_preserves_signal_after_warmup() {
        let mut ns = NoiseSuppressor::new(0);
        let original = tone(440.0, 8000);

        // warmup 帧
        let mut frame = original.clone();
        ns.process(&mut frame).unwrap();

        // 之后混度 0 应完全保留干信号
        let mut frame = original.clone();
        ns.process(&mut frame).unwrap();
        assert_eq!(frame, original, "混度 0 时输出必须逐样本等于输入");

        assert!(!ns.is_active());
    }

    #[test]
    fn mix_full_actually_changes_noisy_signal() {
        let mut ns = NoiseSuppressor::new(100);
        let noisy = noisy_tone(440.0, 6000.0, 2000.0);

        // warmup
        let mut warm = noisy.clone();
        ns.process(&mut warm).unwrap();

        // 正式降噪
        let before = noisy.clone();
        let mut after = noisy;
        ns.process(&mut after).unwrap();

        let changed = after
            .iter()
            .zip(before.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed > DENOISE_FRAME_SIZE / 10,
            "全降噪应改变大部分样本，实际只改了 {changed}/480"
        );
    }

    #[test]
    fn denoise_reduces_noise_energy() {
        // 降噪的定义：总能量（尤其是噪声部分）应当下降
        let noise_only: Vec<i16> = (0..DENOISE_FRAME_SIZE * 10)
            .map(|i| {
                let n = (((i as u32).wrapping_mul(1_103_515_245).wrapping_add(12_345) >> 8) as f32
                    / 16_777_216.0)
                    * 2.0
                    - 1.0;
                (n * 3000.0) as i16
            })
            .collect();

        let mut ns = NoiseSuppressor::new(100);

        // 预热若干帧（模型需要时间收敛噪声估计）
        let mut warm = noise_only[..DENOISE_FRAME_SIZE].to_vec();
        for _ in 0..8 {
            ns.process(&mut warm).unwrap();
        }

        // 测量第 9 帧的输入/输出能量
        let mut frame = noise_only[8 * DENOISE_FRAME_SIZE..9 * DENOISE_FRAME_SIZE].to_vec();
        let energy_in: f64 = frame.iter().map(|v| (*v as f64).powi(2)).sum();
        ns.process(&mut frame).unwrap();
        let energy_out: f64 = frame.iter().map(|v| (*v as f64).powi(2)).sum();

        assert!(
            energy_out < energy_in * 0.7,
            "纯噪声输入的能量应明显下降：in={energy_in:.0}, out={energy_out:.0}"
        );
    }

    #[test]
    fn reset_restores_warmup_state() {
        let mut ns = NoiseSuppressor::new(100);
        let mut frame = tone(440.0, 8000);
        ns.process(&mut frame).unwrap();
        ns.process(&mut frame).unwrap();
        assert_eq!(ns.frames_processed(), 2);

        ns.reset();
        assert_eq!(ns.last_vad(), 0.0);

        // reset 后第一帧又应该是透传
        let original = tone(440.0, 8000);
        let mut after = original.clone();
        ns.process(&mut after).unwrap();
        assert_eq!(after, original, "reset 后的首帧仍应透传");
    }

    #[test]
    fn silence_stays_quiet() {
        let mut ns = NoiseSuppressor::new(100);
        for _ in 0..5 {
            let mut frame = vec![0i16; DENOISE_FRAME_SIZE];
            ns.process(&mut frame).unwrap();
            let peak = frame.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
            assert!(peak < 1000, "静音输入不应被放大，实际峰值 {peak}");
        }
    }

    #[test]
    fn extreme_input_does_not_panic() {
        // 满量程方波：验证不 panic、输出长度不变
        let mut ns = NoiseSuppressor::new(100);
        let mut frame: Vec<i16> = (0..DENOISE_FRAME_SIZE)
            .map(|i| if i % 2 == 0 { i16::MAX } else { i16::MIN })
            .collect();
        ns.process(&mut frame).unwrap();
        ns.process(&mut frame).unwrap();
        assert_eq!(frame.len(), DENOISE_FRAME_SIZE);
    }

    #[test]
    fn vad_is_within_unit_range() {
        let mut ns = NoiseSuppressor::new(100);
        let mut frame = noisy_tone(300.0, 8000.0, 500.0);
        ns.process(&mut frame).unwrap();
        let vad = ns.last_vad();
        assert!((0.0..=1.0).contains(&vad), "VAD 应在 0..=1，实际 {vad}");
    }

    #[test]
    fn set_mix_percent_keeps_state() {
        let mut ns = NoiseSuppressor::new(100);
        let mut frame = tone(440.0, 8000);
        ns.process(&mut frame).unwrap();
        let before = ns.frames_processed();

        ns.set_mix_percent(30);
        assert_eq!(ns.mix_percent(), 30);
        assert_eq!(ns.frames_processed(), before, "改混度不应重置帧计数");
    }

    #[test]
    fn to_i16_saturating_handles_extremes() {
        assert_eq!(to_i16_saturating(0.0), 0);
        assert_eq!(to_i16_saturating(32_767.0), 32_767);
        assert_eq!(to_i16_saturating(1e9), 32_767, "超上界应饱和");
        assert_eq!(to_i16_saturating(-1e9), -32_768, "超下界应饱和");
        assert_eq!(to_i16_saturating(f32::NAN), 0, "NaN 应归零");
        assert_eq!(to_i16_saturating(f32::INFINITY), 32_767);
    }

    #[test]
    fn vad_gate_clamps_and_attenuates_low_vad_frames() {
        let mut ns = NoiseSuppressor::new(0);
        assert_eq!(ns.vad_threshold(), 0.0);
        assert_eq!(ns.max_attenuation_db(), 24.0);

        ns.set_vad_threshold(2.0);
        assert!((ns.vad_threshold() - 0.95).abs() < 1e-6);
        ns.set_max_attenuation_db(60.0);
        assert!((ns.max_attenuation_db() - 40.0).abs() < 1e-6);

        // 对跨帧连续的随机低底噪/静音（无 10ms 周期谐波），RNNoise VAD 概率极低；开启高门限后门控应平滑衰减
        ns.set_vad_threshold(0.85);
        ns.set_max_attenuation_db(24.0);

        let mut rng: u32 = 0x1234_5678;
        let mut frame = vec![0i16; DENOISE_FRAME_SIZE];
        let mut last_in_energy = 0.0f64;
        for _ in 0..40 {
            for s in &mut frame {
                rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let n = ((rng >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0;
                *s = (n * 180.0) as i16;
            }
            last_in_energy = frame.iter().map(|v| (*v as f64).powi(2)).sum();
            ns.process(&mut frame).unwrap();
        }
        let gated_energy: f64 = frame.iter().map(|v| (*v as f64).powi(2)).sum();
        assert!(
            ns.last_vad() < 0.85 && gated_energy < last_in_energy * 0.2,
            "高 VAD 门限开启后低人声概率噪声帧应平滑衰减：vad={}, in={last_in_energy:.0}, out={gated_energy:.0}",
            ns.last_vad()
        );
    }
}
