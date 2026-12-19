//! 物理麦克风的输入时钟与固定 10ms 的 DSP 帧之间的适配。

use rubato::{
    calculate_cutoff, Resampler, SincFixedOut, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use submixr_dsp::{DENOISE_FRAME_SIZE, SAMPLE_RATE};

use crate::AudioError;

/// 跨 WASAPI 包保留滤波器历史和未满一帧的输入，避免逐包取整造成长期漂移。
pub(super) struct MicFrames {
    converter: Option<SincFixedOut<f32>>,
    input: Vec<f32>,
    filled: usize,
    needed: usize,
    nominal: usize,
    output: [f32; DENOISE_FRAME_SIZE],
}

impl MicFrames {
    pub(super) fn new(rate: u32) -> Result<Self, AudioError> {
        let converter = if rate == SAMPLE_RATE {
            None
        } else {
            if rate < SAMPLE_RATE / DENOISE_FRAME_SIZE as u32 {
                return Err(AudioError::InvalidFormat(format!(
                    "麦克风采样率过低：{rate} Hz"
                )));
            }
            let window = WindowFunction::Blackman;
            let sinc_len = 128;
            // 降采样时由带限插值器按目标奈奎斯特频率自动收窄通带。
            let params = SincInterpolationParameters {
                sinc_len,
                f_cutoff: calculate_cutoff(sinc_len, window),
                oversampling_factor: 128,
                interpolation: SincInterpolationType::Linear,
                window,
            };
            Some(
                SincFixedOut::new(
                    SAMPLE_RATE as f64 / rate as f64,
                    1.0,
                    params,
                    DENOISE_FRAME_SIZE,
                    1,
                )
                .map_err(|e| {
                    AudioError::UnsupportedFormat(format!("无法重采样麦克风输入 {rate} Hz：{e}"))
                })?,
            )
        };
        let capacity = converter
            .as_ref()
            .map_or(DENOISE_FRAME_SIZE, Resampler::input_frames_max);
        let mut frames = Self {
            converter,
            input: vec![0.0; capacity],
            filled: 0,
            needed: DENOISE_FRAME_SIZE,
            nominal: (rate as usize * DENOISE_FRAME_SIZE).div_ceil(SAMPLE_RATE as usize),
            output: [0.0; DENOISE_FRAME_SIZE],
        };
        frames.reset();
        Ok(frames)
    }

    pub(super) fn reset(&mut self) {
        self.filled = 0;
        if let Some(converter) = self.converter.as_mut() {
            converter.reset();
            self.needed = converter.input_frames_next();
            // 首块额外需要滤波器历史。用静音补齐，避免为这点余量多等一个采集包。
            self.filled = self.needed.saturating_sub(self.nominal);
            self.input[..self.filled].fill(0.0);
        }
    }

    pub(super) fn push(&mut self, mono: f32) -> Result<Option<&[f32]>, AudioError> {
        self.input[self.filled] = mono;
        self.filled += 1;
        if self.filled < self.needed {
            return Ok(None);
        }
        self.filled = 0;
        let Some(converter) = self.converter.as_mut() else {
            return Ok(Some(&self.input));
        };
        let (used, written) = converter
            .process_into_buffer(&[&self.input], &mut [&mut self.output], None)
            .map_err(|e| AudioError::InvalidFormat(format!("麦克风重采样失败：{e}")))?;
        if used != self.needed || written != DENOISE_FRAME_SIZE {
            return Err(AudioError::InvalidState("麦克风重采样帧长异常"));
        }
        self.needed = converter.input_frames_next();
        Ok(Some(&self.output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64) -> Vec<f32> {
        let mut frames = MicFrames::new(rate).unwrap();
        let mut out = Vec::new();
        for i in 0..rate * 3 {
            let phase = std::f64::consts::TAU * hz * i as f64 / rate as f64;
            if let Some(frame) = frames.push(phase.sin() as f32).unwrap() {
                assert_eq!(frame.len(), DENOISE_FRAME_SIZE);
                out.extend_from_slice(frame);
            }
        }
        out
    }

    #[test]
    fn different_rates_match_virtual_clock_and_preserve_pitch() {
        // 22.05 kHz 每 10ms 需交替读取 220 或 221 个样本，逐块取整会出错。
        for rate in [8_000, 22_050, 44_100, 48_000, 96_000, 192_000] {
            let out = tone(rate, 1_000.0);
            assert_eq!(out.len(), SAMPLE_RATE as usize * 3, "采样率 {rate}");
            let steady = &out[SAMPLE_RATE as usize..];
            let crossings = steady
                .windows(2)
                .filter(|p| p[0] <= 0.0 && p[1] > 0.0)
                .count();
            assert!(
                crossings.abs_diff(2_000) <= 1,
                "采样率 {rate}，过零次数 {crossings}"
            );
            let energy = steady.iter().map(|s| s * s).sum::<f32>() / steady.len() as f32;
            assert!((energy - 0.5).abs() < 0.01, "采样率 {rate}，功率 {energy}");
        }
    }

    #[test]
    fn downsampling_rejects_above_nyquist_tone() {
        let out = tone(96_000, 30_000.0);
        assert!(out[DENOISE_FRAME_SIZE..].iter().all(|s| s.abs() < 0.001));
    }

    #[test]
    fn native_rate_passes_through_without_delay() {
        let mut frames = MicFrames::new(SAMPLE_RATE).unwrap();
        for i in 0..DENOISE_FRAME_SIZE * 2 {
            let block = frames.push(i as f32).unwrap();
            if (i + 1) % DENOISE_FRAME_SIZE == 0 {
                let start = i + 1 - DENOISE_FRAME_SIZE;
                assert!(block
                    .unwrap()
                    .iter()
                    .enumerate()
                    .all(|(j, &v)| v == (start + j) as f32));
            } else {
                assert!(block.is_none());
            }
        }
    }

    #[test]
    fn reset_discards_filter_history_and_partial_frame() {
        assert!(MicFrames::new(0).is_err());
        for rate in [44_100, 48_000, 96_000] {
            let mut frames = MicFrames::new(rate).unwrap();
            let packet = rate / 100;
            for _ in 0..packet + 17 {
                frames.push(0.9).unwrap();
            }
            frames.reset();
            for _ in 0..packet - 1 {
                assert!(frames.push(0.0).unwrap().is_none());
            }
            assert!(frames.push(0.0).unwrap().unwrap().iter().all(|&s| s == 0.0));
        }
    }
}
