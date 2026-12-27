//! 物理端点独立的微调重采样。只在分发线程工作，不改变上游拉取速率。

use crate::format::{AudioFormat, SampleBits};

pub(super) const UNITY: u64 = 1_000_000;
pub(super) const MAX_RATIO: u64 = 1_100_000;
pub(super) const MIN_RATIO: u64 = 900_000;

/// 比例以百万分之一帧为单位，跨块、切换比例时均保留不足一帧的余量。
pub(super) struct BranchClock {
    format: AudioFormat,
    remainder: u64,
    previous: Vec<u8>,
}

impl BranchClock {
    pub(super) fn new(format: AudioFormat) -> Self {
        Self {
            format,
            remainder: 0,
            previous: Vec::with_capacity(format.frame_bytes()),
        }
    }

    /// 预留上一块余量最多额外产生的一帧，多个端点串行复用同一块输出空间。
    pub(super) fn output_capacity(frames: usize) -> usize {
        (frames * MAX_RATIO as usize).div_ceil(UNITY as usize)
    }

    pub(super) fn process<'a>(
        &mut self,
        input: &'a [u8],
        ratio: u64,
        output: &'a mut [u8],
    ) -> &'a [u8] {
        let frame = self.format.frame_bytes();
        if input.is_empty() {
            return input;
        }
        let last = &input[input.len() - frame..];
        if ratio == UNITY && self.remainder == 0 {
            self.previous.clear();
            self.previous.extend_from_slice(last);
            return input;
        }

        // 每两个相邻输入帧之间累积 ratio 个单位，越过整帧边界时做线性插值。
        // 初次启动没有前帧，沿用首帧，避免引入静音。所有声道共用插值位置。
        let mut previous = if self.previous.is_empty() {
            &input[..frame]
        } else {
            self.previous.as_slice()
        };
        let mut used = 0;
        let scale = 1.0 / ratio as f32;
        for current in input.chunks_exact(frame) {
            self.remainder += ratio;
            while self.remainder >= UNITY {
                self.remainder -= UNITY;
                let weight = self.remainder as f32 * scale;
                interpolate(
                    self.format.bits,
                    previous,
                    current,
                    weight,
                    &mut output[used..used + frame],
                );
                used += frame;
            }
            previous = current;
        }
        self.previous.clear();
        self.previous.extend_from_slice(last);
        &output[..used]
    }
}

/// 在目标格式的数值范围内直接插值，避免整数 PCM 归一化再量化时损失最低位。
fn interpolate(bits: SampleBits, prev: &[u8], next: &[u8], weight: f32, out: &mut [u8]) {
    let size = bits.bytes();
    let samples = prev.chunks_exact(size).zip(next.chunks_exact(size));
    for ((a, b), dst) in samples.zip(out.chunks_exact_mut(size)) {
        let mix = |a: f32, b: f32| b + (a - b) * weight;
        match bits {
            SampleBits::Float32 => {
                let read = |v: &[u8]| f32::from_le_bytes([v[0], v[1], v[2], v[3]]);
                dst.copy_from_slice(&mix(read(a), read(b)).to_le_bytes());
            }
            SampleBits::Int16 => {
                let read = |v: &[u8]| i16::from_le_bytes([v[0], v[1]]) as f32;
                let value = mix(read(a), read(b)).round() as i16;
                dst.copy_from_slice(&value.to_le_bytes());
            }
            SampleBits::Int24 => {
                let read = |v: &[u8]| (i32::from_le_bytes([0, v[0], v[1], v[2]]) >> 8) as f32;
                let value = mix(read(a), read(b)).round() as i32;
                dst.copy_from_slice(&value.clamp(-8_388_608, 8_388_607).to_le_bytes()[..3]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_ratio_preserves_subframe_phase_and_stereo_history() {
        let mut clock = BranchClock::new(AudioFormat::float32_stereo());
        let mut out = [0u8; 16];
        let mut frames = Vec::new();
        for (n, ratio) in [UNITY, MIN_RATIO, UNITY, MAX_RATIO].into_iter().enumerate() {
            let v = n as f32 * 0.25;
            let input = [v, -v].map(f32::to_le_bytes).concat();
            frames.extend_from_slice(clock.process(&input, ratio, &mut out));
        }
        let expected = [0.0, 0.275, 0.5 + 0.025 / 1.1, 0.75];
        assert_eq!(frames.len(), expected.len() * 8);
        for (frame, target) in frames.chunks_exact(8).zip(expected) {
            let left = f32::from_le_bytes(frame[..4].try_into().unwrap());
            let right = f32::from_le_bytes(frame[4..].try_into().unwrap());
            assert!((left - target).abs() < 1e-6);
            assert_eq!(right, -left);
        }
    }

    #[test]
    fn integer_formats_keep_signed_full_scale_across_blocks() {
        for bits in [SampleBits::Int16, SampleBits::Int24] {
            let format = AudioFormat::new(48_000, 2, bits).unwrap();
            let frame = match bits {
                SampleBits::Int16 => vec![0, 128, 255, 127],
                SampleBits::Int24 => vec![0, 0, 128, 255, 255, 127],
                _ => unreachable!(),
            };
            let mut clock = BranchClock::new(format);
            let mut out = vec![0; BranchClock::output_capacity(9) * frame.len()];
            let mut pcm = Vec::new();
            for n in [1, 9, 0, 3, 7] {
                pcm.extend_from_slice(clock.process(&frame.repeat(n), MAX_RATIO, &mut out));
            }
            assert_eq!(pcm, frame.repeat(22));
        }
    }
}
