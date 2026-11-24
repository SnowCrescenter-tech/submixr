//! 实时安全分路控制、Q16 定点增益缩放与预分配字节级延迟补偿线。

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::Arc;

use submixr_audio::format::{AudioFormat, SampleBits};

use crate::audio_common::DELAY_LIMIT_MS;

/// Q16 定点增益的 1.0。
pub(super) const GAIN_UNITY_Q16: u32 = 65_536;

/// 单分支的原子用户控制量（UI/IPC 写、渲染线程无锁读）。
#[derive(Debug)]
pub struct BranchControl {
    gain_q16: AtomicU32,
    delay_ms: AtomicI32,
}

impl Default for BranchControl {
    fn default() -> Self {
        Self {
            gain_q16: AtomicU32::new(GAIN_UNITY_Q16),
            delay_ms: AtomicI32::new(0),
        }
    }
}

impl BranchControl {
    /// 当前增益（0.0–1.0）。
    #[must_use]
    pub fn gain(&self) -> f64 {
        self.gain_q16.load(Ordering::Relaxed) as f64 / GAIN_UNITY_Q16 as f64
    }

    /// 设置增益（钳到 0.0–1.0，写 Q16）。
    pub fn set_gain(&self, gain: f64) {
        let g = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.gain_q16
            .store((g * GAIN_UNITY_Q16 as f64).round() as u32, Ordering::Relaxed);
    }

    /// 当前延迟补偿（毫秒）。
    #[must_use]
    pub fn delay_ms(&self) -> i32 {
        self.delay_ms.load(Ordering::Relaxed)
    }

    /// 设置延迟补偿（钳到 ±[`DELAY_LIMIT_MS`]）。
    pub fn set_delay_ms(&self, ms: i32) {
        self.delay_ms
            .store(ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS), Ordering::Relaxed);
    }
}

/// 对一段整帧对齐的 PCM 就地施加增益（实时安全，无分配无锁）。
pub fn apply_gain(pcm: &mut [u8], format: AudioFormat, gain_q16: u32) {
    if gain_q16 == GAIN_UNITY_Q16 || pcm.is_empty() {
        return;
    }
    let g = gain_q16 as f64 / GAIN_UNITY_Q16 as f64;
    match format.bits {
        SampleBits::Float32 => {
            for chunk in pcm.chunks_exact_mut(4) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let scaled = (v as f64 * g) as f32;
                chunk.copy_from_slice(&scaled.to_le_bytes());
            }
        }
        SampleBits::Int16 => {
            for chunk in pcm.chunks_exact_mut(2) {
                let v = i16::from_le_bytes([chunk[0], chunk[1]]);
                let scaled = (v as f64 * g).round().clamp(-32_768.0, 32_767.0) as i16;
                chunk.copy_from_slice(&scaled.to_le_bytes());
            }
        }
        SampleBits::Int24 => {
            for chunk in pcm.chunks_exact_mut(3) {
                let raw = (chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i32) << 16);
                let v = if raw & 0x0080_0000 != 0 {
                    raw - 0x0100_0000
                } else {
                    raw
                };
                let scaled = (v as f64 * g)
                    .round()
                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                chunk.copy_from_slice(&[
                    (scaled & 0xFF) as u8,
                    ((scaled >> 8) & 0xFF) as u8,
                    ((scaled >> 16) & 0xFF) as u8,
                ]);
            }
        }
    }
}

/// 单分支预分配字节级延迟补偿线（超限先丢最旧数据以防止实时回调堆分配）。
pub(super) struct DelayLine {
    pub(super) buf: Vec<u8>,
    pub(super) delay_bytes: usize,
    capacity: usize,
    frame_bytes: usize,
}

impl DelayLine {
    pub(super) fn new(max_delay_bytes: usize, headroom_bytes: usize, frame_bytes: usize) -> Self {
        let fb = frame_bytes.max(1);
        let capacity = ((max_delay_bytes + headroom_bytes) / fb + 2) * fb;
        Self {
            buf: Vec::with_capacity(capacity),
            delay_bytes: 0,
            capacity,
            frame_bytes: fb,
        }
    }

    pub(super) fn set_delay(&mut self, delay_bytes: usize) {
        let aligned = (delay_bytes / self.frame_bytes) * self.frame_bytes;
        if aligned != self.delay_bytes {
            self.buf.clear();
            self.delay_bytes = aligned.min(self.capacity);
        }
    }

    pub(super) fn process(&mut self, out: &mut [u8], incoming_len: usize) -> usize {
        if incoming_len == 0 {
            let avail = self
                .buf
                .len()
                .saturating_sub(self.delay_bytes)
                .min(out.len());
            if avail > 0 {
                out[..avail].copy_from_slice(&self.buf[..avail]);
                self.buf.drain(..avail);
            }
            return avail;
        }

        if self.buf.len() + incoming_len > self.capacity {
            let excess = (self.buf.len() + incoming_len - self.capacity) / self.frame_bytes
                * self.frame_bytes;
            let drop = excess.min(self.buf.len());
            self.buf.drain(..drop);
        }
        let append = incoming_len.min(self.capacity.saturating_sub(self.buf.len()));
        let append = (append / self.frame_bytes) * self.frame_bytes;
        self.buf.extend_from_slice(&out[..append]);

        let avail = self
            .buf
            .len()
            .saturating_sub(self.delay_bytes)
            .min(out.len());
        if avail > 0 {
            out[..avail].copy_from_slice(&self.buf[..avail]);
            self.buf.drain(..avail);
        }

        if incoming_len > avail {
            out[avail..incoming_len].fill(0);
        }
        avail
    }
}

/// 分支渲染回调中预分配的无锁后处理上下文（增益 -> 延迟补偿）。
pub(super) struct FillState {
    format: AudioFormat,
    control: Arc<BranchControl>,
    delay: DelayLine,
    last_delay_ms: i32,
}

impl FillState {
    pub(super) fn new(format: AudioFormat, control: Arc<BranchControl>) -> Self {
        let frame_bytes = format.frame_bytes().max(1);
        let max_delay = format.bytes_for_ms(DELAY_LIMIT_MS as u32);
        let headroom = format.bytes_for_ms(300);
        Self {
            format,
            control,
            delay: DelayLine::new(max_delay, headroom, frame_bytes),
            last_delay_ms: 0,
        }
    }

    pub(super) fn post_process(&mut self, out: &mut [u8], got: usize) -> usize {
        let fb = self.format.frame_bytes().max(1);
        let got = got - got % fb;

        let q = self.control.gain_q16.load(Ordering::Relaxed);
        apply_gain(&mut out[..got], self.format, q);

        let delay_ms = self.control.delay_ms();
        if delay_ms != self.last_delay_ms {
            self.last_delay_ms = delay_ms;
            let bytes = if delay_ms > 0 {
                self.format.bytes_for_ms(delay_ms as u32)
            } else {
                0
            };
            self.delay.set_delay(bytes);
        }

        if delay_ms < 0 {
            let drop = ((self.format.bytes_for_ms((-delay_ms) as u32)) / fb * fb).min(got);
            out.copy_within(drop..got, 0);
            out[got - drop..got].fill(0);
            return got - drop;
        }
        if delay_ms == 0 {
            return got;
        }
        self.delay.process(out, got)
    }
}
