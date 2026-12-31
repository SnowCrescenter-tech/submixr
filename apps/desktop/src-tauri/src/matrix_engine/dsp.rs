//! 矩阵域浮点 DSP 处理：每馈送延迟缓冲线、跨设备可调比率线性插值重采样与防爆音饱和混音。

use std::collections::HashMap;

use submixr_audio::SAMPLE_RATE;

use crate::audio_common::DELAY_LIMIT_MS;

use super::dto::{MatrixFeed, STEREO_CH};

/// 单条 `(cable_idx, endpoint_id)` 馈送的延迟缓冲线（48kHz / 立体声归一化 f32）。
pub(crate) struct FeedDelayLine {
    delay_ms: i32,
    /// 历史只保存一个延迟周期，零延迟和负延迟无需分配。
    history: Vec<f32>,
    cursor: usize,
    skip_samples: usize,
}

impl FeedDelayLine {
    pub(crate) fn new(delay_ms: i32) -> Self {
        let mut line = Self {
            delay_ms: 0,
            history: Vec::new(),
            cursor: 0,
            skip_samples: 0,
        };
        line.set_delay_ms(delay_ms);
        line
    }

    pub(crate) fn set_delay_ms(&mut self, delay_ms: i32) {
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        if clamped == self.delay_ms {
            return;
        }
        self.delay_ms = clamped;
        let samples_per_ms = SAMPLE_RATE as usize / 1000 * STEREO_CH;
        self.skip_samples = (-clamped).max(0) as usize * samples_per_ms;
        self.cursor = 0;
        // 切换延迟时丢弃旧信号，但保留容量，避免往返调参反复分配。
        self.history.clear();
        self.history
            .resize(clamped.max(0) as usize * samples_per_ms, 0.0);
    }

    pub(crate) fn accumulate(&mut self, src: &[f32], gain: f32, accum: &mut [f32]) {
        let n = src.len().min(accum.len());
        if n == 0 || gain <= 0.0001 {
            return;
        }
        let delay = self.history.len();
        if delay == 0 {
            let skip = self.skip_samples.min(n);
            self.skip_samples -= skip;
            add_scaled(accum, &src[skip..n], gain);
            return;
        }

        // 先读完本块需要的历史，再覆盖环形缓冲。块长超过延迟时，余下样本直接取自输入。
        let past = n.min(delay);
        let first = past.min(delay - self.cursor);
        let (head, tail) = self.history.split_at_mut(self.cursor);
        add_scaled(accum, &tail[..first], gain);
        add_scaled(&mut accum[first..], &head[..past - first], gain);
        if n >= delay {
            add_scaled(&mut accum[delay..n], &src[..n - delay], gain);
            self.history.copy_from_slice(&src[n - delay..n]);
            self.cursor = 0;
        } else {
            tail[..first].copy_from_slice(&src[..first]);
            head[..n - first].copy_from_slice(&src[first..n]);
            self.cursor = (self.cursor + n) % delay;
        }
    }

    /// 其他线缆仍在推进输出时，缺失的输入等价于静音。最多读出一圈尾音，
    /// 之后历史全为零，无需构造与缺包长度相同的临时缓冲。
    fn accumulate_silence(&mut self, gain: f32, accum: &mut [f32]) {
        let delay = self.history.len();
        if delay == 0 || gain <= 0.0001 {
            return;
        }
        let (head, tail) = self.history.split_at_mut(self.cursor);
        for (dst, past) in accum.iter_mut().zip(tail.iter_mut().chain(head)) {
            *dst += std::mem::take(past) * gain;
        }
        self.cursor = (self.cursor + accum.len()) % delay;
    }
}

fn add_scaled(dst: &mut [f32], src: &[f32], gain: f32) {
    for (dst, sample) in dst.iter_mut().zip(src) {
        *dst += sample * gain;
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

    /// 仅需插值时才写工作区，等比且无相位偏移时直接借用输入的完整立体声帧。
    #[must_use]
    pub(crate) fn process<'a>(
        &mut self,
        input: &'a [f32],
        ratio: f64,
        out: &'a mut Vec<f32>,
    ) -> &'a [f32] {
        out.clear();
        let in_frames = input.len() / STEREO_CH;
        if in_frames == 0 {
            return &[];
        }

        let ratio = if ratio.is_finite() {
            ratio.clamp(0.95, 1.05)
        } else {
            1.0
        };

        // 比例以整数 ppm 下发。用容差判等会吞掉 +1 ppm，让亚帧偏移无法累积。
        if ratio == 1.0 && self.phase == 0.0 {
            let len = in_frames * STEREO_CH;
            self.last_l = input[len - 2];
            self.last_r = input[len - 1];
            self.has_prev = true;
            return &input[..len];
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
                // 此处 0 <= pos < in_frames - 1，向零截断即向下取整，两帧均在块内。
                let idx0 = pos as usize;
                let idx1 = idx0 + 1;
                let frac = (pos - idx0 as f64) as f32;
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
        out
    }
}

#[test]
fn one_ppm_adjustments_accumulate_across_packets_in_both_directions() {
    // 50 秒共 240 万帧，±1 ppm 对应 ±2.4 帧。最后一个插值点可留到下一包。
    let input = [0.25; 480 * STEREO_CH];
    let mut out = Vec::new();
    for (ppm, expected) in [(1_000_001, 2_400_002), (999_999, 2_399_997)] {
        let mut resampler = BranchResampler::new();
        let mut frames = 0;
        for _ in 0..5000 {
            let samples = resampler.process(&input, ppm as f64 / 1_000_000.0, &mut out);
            frames += samples.len() / STEREO_CH;
        }
        assert_eq!(frames, expected, "比例 {ppm} ppm");
    }
}

/// 仅供线缆的 i16 / 32768 输入使用。单路原增益时样本已有限且在范围内，
/// 可直接交给有状态的重采样器。环回浮点输入可能超幅，仍需单独限幅。
pub(super) fn mix_pcm16_feeds<'a>(
    cable_pcm: &'a HashMap<usize, Vec<f32>>,
    feeds: &[MatrixFeed],
    delays: &mut HashMap<usize, FeedDelayLine>,
    scratch: &'a mut Vec<f32>,
) -> &'a [f32] {
    if let [feed] = feeds {
        if feed.gain == 1.0 && feed.delay_ms == 0 {
            let src = cable_pcm.get(&feed.cable_idx).map_or(&[][..], Vec::as_slice);
            // 缺包时不推进状态。收到直通数据后清理旧延迟，防止切回时重放尾音。
            if !src.is_empty() {
                if let Some(line) = delays.get_mut(&feed.cable_idx) {
                    line.set_delay_ms(0);
                }
            }
            return src;
        }
    }
    mix_cable_feeds_f32(cable_pcm, feeds, delays, scratch);
    scratch
}

/// 将多条虚拟线缆的归一化 48kHz/2ch `f32` 样本混音并限幅至 `[-1.0, 1.0]`。
///
/// 延迟线直接归属当前分支按 `cable_idx: usize` 索引，热路径零 `String` 堆分配。
pub(super) fn mix_cable_feeds_f32(
    cable_pcm: &HashMap<usize, Vec<f32>>,
    feeds: &[MatrixFeed],
    delays: &mut HashMap<usize, FeedDelayLine>,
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
        let src = cable_pcm.get(&f.cable_idx).map_or(&[][..], Vec::as_slice);
        let gain = f.gain.clamp(0.0, 1.0);
        let line = if src.is_empty() {
            // 从未收到输入时没有尾音，缺包期间也不为新延迟分配空间。
            let Some(line) = delays.get_mut(&f.cable_idx) else {
                continue;
            };
            if line.delay_ms != f.delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS) {
                line.set_delay_ms(0);
                continue;
            }
            line
        } else {
            let line = delays
                .entry(f.cable_idx)
                .or_insert_with(|| FeedDelayLine::new(f.delay_ms));
            line.set_delay_ms(f.delay_ms);
            line.accumulate(src, gain, accum_buf);
            line
        };
        if src.len() < max_samples {
            line.accumulate_silence(gain, &mut accum_buf[src.len()..]);
        }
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
