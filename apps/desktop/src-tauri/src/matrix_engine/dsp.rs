//! 矩阵域浮点 DSP 处理：每馈送延迟缓冲线、跨设备可调比率线性插值重采样与防爆音饱和混音。

use std::collections::{HashMap, VecDeque};

use submixr_audio::SAMPLE_RATE;

use crate::audio_common::DELAY_LIMIT_MS;

use super::dto::{MatrixFeed, STEREO_CH};

/// 单条 `(cable_idx, endpoint_id)` 馈送的延迟缓冲线（48kHz / 立体声归一化 f32）。
pub(crate) struct FeedDelayLine {
    delay_ms: i32,
    /// 正延迟环形队列（保存交错后的左右声道 f32 样本）。
    fifo: VecDeque<f32>,
    delay_samples: usize,
    /// 负延迟开流跳过的剩余样本数。
    skip_samples: usize,
}

impl FeedDelayLine {
    pub(crate) fn new(delay_ms: i32) -> Self {
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        let delay_samples = if clamped > 0 {
            (SAMPLE_RATE as usize / 1000) * (clamped as usize) * STEREO_CH
        } else {
            0
        };
        let skip_samples = if clamped < 0 {
            (SAMPLE_RATE as usize / 1000) * ((-clamped) as usize) * STEREO_CH
        } else {
            0
        };
        let mut fifo = VecDeque::with_capacity(delay_samples + 1024);
        if delay_samples > 0 {
            fifo.resize(delay_samples, 0.0);
        }
        Self {
            delay_ms: clamped,
            fifo,
            delay_samples,
            skip_samples,
        }
    }

    pub(crate) fn set_delay_ms(&mut self, delay_ms: i32) {
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        if clamped != self.delay_ms {
            *self = Self::new(clamped);
        }
    }

    /// 处理一段连续归一化样本并按 `gain` 直接累加进浮点混音缓冲 `accum`。
    pub(crate) fn accumulate(&mut self, src: &[f32], gain: f32, accum: &mut [f32]) {
        if src.is_empty() || gain <= 0.0001 {
            return;
        }
        let n = src.len().min(accum.len());
        if self.delay_ms > 0 && self.delay_samples > 0 {
            for i in 0..n {
                self.fifo.push_back(src[i]);
                let delayed = self.fifo.pop_front().unwrap_or(0.0);
                accum[i] += delayed * gain;
            }
        } else if self.skip_samples > 0 {
            let skip = self.skip_samples.min(n);
            self.skip_samples -= skip;
            for i in skip..n {
                accum[i - skip] += src[i] * gain;
            }
        } else {
            for i in 0..n {
                accum[i] += src[i] * gain;
            }
        }
    }
}

/// 逐设备轻量可调比率线性插值重采样器（48kHz 立体声交错 `f32`）。
pub(crate) struct BranchResampler {
    last_l: f32,
    last_r: f32,
    has_prev: bool,
    /// 当前输出光标相对本块第 0 帧的相位偏移（可落入 `[-1.0, 0.0)` 跨越块边界）。
    phase: f64,
}

impl BranchResampler {
    pub(crate) fn new() -> Self {
        Self {
            last_l: 0.0,
            last_r: 0.0,
            has_prev: false,
            phase: 0.0,
        }
    }

    /// 将输入立体声浮点样本 `input` 按 `ratio`（输出帧数/输入帧数）写入 `out`。
    pub(crate) fn process(&mut self, input: &[f32], ratio: f64, out: &mut Vec<f32>) {
        out.clear();
        let in_frames = input.len() / STEREO_CH;
        if in_frames == 0 {
            return;
        }

        let ratio = if ratio.is_finite() {
            ratio.clamp(0.95, 1.05)
        } else {
            1.0
        };

        // 零微调且相位归零时直接透传，保留 bit-exact 音质且几乎零 CPU 损耗
        if (ratio - 1.0).abs() < 1e-6 && self.phase.abs() < 1e-6 {
            let len = in_frames * STEREO_CH;
            out.extend_from_slice(&input[..len]);
            self.last_l = input[len - 2];
            self.last_r = input[len - 1];
            self.has_prev = true;
            self.phase = 0.0;
            return;
        }

        if !self.has_prev {
            self.last_l = input[0];
            self.last_r = input[1];
            self.has_prev = true;
        }

        let step = 1.0 / ratio;
        let max_pos = in_frames as f64 - 1.0;
        let mut pos = self.phase;
        out.reserve(((in_frames as f64 * ratio) as usize + 8) * STEREO_CH);

        while pos < max_pos {
            let (l0, r0, l1, r1, frac) = if pos < 0.0 {
                let frac = (pos + 1.0).clamp(0.0, 1.0) as f32;
                (self.last_l, self.last_r, input[0], input[1], frac)
            } else {
                let idx0 = (pos.floor() as usize).min(in_frames.saturating_sub(2));
                let idx1 = idx0 + 1;
                let frac = (pos - idx0 as f64).clamp(0.0, 1.0) as f32;
                let b0 = idx0 * STEREO_CH;
                let b1 = idx1 * STEREO_CH;
                (input[b0], input[b0 + 1], input[b1], input[b1 + 1], frac)
            };

            let ol = l0 + (l1 - l0) * frac;
            let or = r0 + (r1 - r0) * frac;
            out.push(ol);
            out.push(or);
            pos += step;
        }

        let end = in_frames * STEREO_CH;
        self.last_l = input[end - 2];
        self.last_r = input[end - 1];
        self.phase = pos - in_frames as f64;
    }
}

/// 纯函数：将多条虚拟线缆的归一化 48kHz/2ch `f32` 样本混音并限幅至 `[-1.0, 1.0]`。
pub(super) fn mix_cable_feeds_f32(
    cable_pcm: &HashMap<usize, Vec<f32>>,
    feeds: &[MatrixFeed],
    delays: &mut HashMap<(usize, String), FeedDelayLine>,
    endpoint_id: &str,
    accum_buf: &mut Vec<f32>,
) -> usize {
    let mut max_samples = 0usize;
    for f in feeds {
        if let Some(buf) = cable_pcm.get(&f.cable_idx) {
            if buf.len() > max_samples {
                max_samples = buf.len();
            }
        }
    }
    if max_samples == 0 {
        accum_buf.clear();
        return 0;
    }

    accum_buf.clear();
    accum_buf.resize(max_samples, 0.0);

    for f in feeds {
        let Some(src) = cable_pcm.get(&f.cable_idx) else {
            continue;
        };
        let key = (f.cable_idx, endpoint_id.to_string());
        let line = delays
            .entry(key)
            .or_insert_with(|| FeedDelayLine::new(f.delay_ms));
        line.set_delay_ms(f.delay_ms);
        line.accumulate(src, f.gain.clamp(0.0, 1.0), accum_buf);
    }

    for s in accum_buf.iter_mut() {
        *s = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    max_samples
}
