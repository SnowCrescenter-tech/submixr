//! 采样格式描述与 PCM 字节级转换。
//!
//! 这个模块**不碰任何 Windows API**，纯字节操作，可在任何平台单测。
//!
//! # 为什么需要它
//!
//! 链路上有三处格式可能不一致：
//!
//! | 位置 | 实际格式 | 来源 |
//! |---|---|---|
//! | 虚拟线缆 `playback_ring` | 48kHz / 2ch / **16-bit** | UAC1 描述符写死（`bBitResolution=16`） |
//! | WASAPI 共享模式混音格式 | 48kHz / 2ch / **f32**（通常是） | `GetMixFormat()` 实测 |
//! | 用户配置的引擎格式 | 48kHz / 2ch / 16-bit | PRD §4.1 |
//!
//! 共享模式下**必须**用 `GetMixFormat()` 返回的格式去 `Initialize`，
//! 所以要有一个地方负责「引擎格式 → 设备混音格式」的转换。
//! 本模块只做**同采样率、同声道数**的位深/类型转换；
//! 采样率不同必须走 [`crate::endpoint`] 的重采样（不在实时线程做）。

use crate::{AudioError, CHANNELS, SAMPLE_RATE};

/// 采样位深。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleBits {
    /// 16-bit 整数 PCM（有符号、小端）。UAC1 线缆的格式。
    Int16,
    /// 24-bit 整数 PCM（有符号、小端，3 字节紧排）。部分声卡的原生格式。
    Int24,
    /// 32-bit 浮点（-1.0..=1.0）。WASAPI 共享模式的常见混音格式。
    Float32,
}

impl SampleBits {
    /// 单个样本占用的字节数。
    pub const fn bytes(self) -> usize {
        match self {
            Self::Int16 => 2,
            Self::Int24 => 3,
            Self::Float32 => 4,
        }
    }

    /// 位深数值（`wBitsPerSample`）。
    pub const fn bits(self) -> u16 {
        self.bytes() as u16 * 8
    }
}

/// 完整采样格式（采样率 + 声道 + 位深）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioFormat {
    /// 采样率（Hz）。
    pub sample_rate: u32,
    /// 声道数。
    pub channels: u16,
    /// 采样位深与类型。
    pub bits: SampleBits,
}

impl AudioFormat {
    /// 构造并校验。
    pub fn new(sample_rate: u32, channels: u16, bits: SampleBits) -> Result<Self, AudioError> {
        if sample_rate == 0 {
            return Err(AudioError::InvalidFormat("采样率不能为 0".into()));
        }
        if channels == 0 {
            return Err(AudioError::InvalidFormat("声道数不能为 0".into()));
        }
        if channels > 32 {
            return Err(AudioError::InvalidFormat(format!("声道数 {channels} 超出 32")));
        }
        // WAVE_FORMAT 的 nBlockAlign 是 u16，帧长不能溢出
        let frame = channels as usize * bits.bytes();
        if frame > u16::MAX as usize {
            return Err(AudioError::InvalidFormat(format!("帧长 {frame} 字节超出 u16")));
        }
        Ok(Self {
            sample_rate,
            channels,
            bits,
        })
    }

    /// CD 音质：48kHz / 立体声 / 16-bit。与虚拟线缆完全一致。
    pub const fn cd_quality() -> Self {
        Self {
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            bits: SampleBits::Int16,
        }
    }

    /// WASAPI 最可能的混音格式：48kHz / 立体声 / float32。
    pub const fn float32_stereo() -> Self {
        Self {
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            bits: SampleBits::Float32,
        }
    }

    /// 一帧（所有声道的样本）占用的字节数，即 `nBlockAlign`。
    pub const fn frame_bytes(&self) -> usize {
        self.channels as usize * self.bits.bytes()
    }

    /// `ms` 毫秒对应多少帧。
    pub const fn frames_for_ms(&self, ms: u32) -> usize {
        ((self.sample_rate as u64 * ms as u64) / 1000) as usize
    }

    /// `ms` 毫秒对应多少字节。
    pub const fn bytes_for_ms(&self, ms: u32) -> usize {
        self.frames_for_ms(ms) * self.frame_bytes()
    }

    /// 这个格式能否被 `Initialize` 的共享模式接受（基本约束检查）。
    ///
    /// 共享模式要求采样率与混音格式一致、声道数一致；
    /// 位深可以不同（会被 WASAPI 内部转换），但为了零额外开销，
    /// 上层应优先用 [`AudioFormat::from_mix`] 拿到的真实混音格式。
    pub fn is_nyquist_ok(&self) -> bool {
        self.sample_rate >= 8_000 && self.sample_rate <= 384_000
    }
}

impl core::fmt::Display for AudioFormat {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{}Hz/{}ch/{:?}({}bit)",
            self.sample_rate,
            self.channels,
            self.bits,
            self.bits.bits()
        )
    }
}

/// PCM 字节级转换器。
///
/// 只做**同采样率、同声道数**的位深/类型转换。所有转换函数都遵循同一个契约：
///
/// * `src` 与 `dst` 的**帧数**可以不同，但都必须是**整帧**（`frame_bytes` 的整数倍）；
/// * 返回实际转换的**帧数**，取 `min(src_frames, dst_frames)`；
/// * 不足的 `dst` 部分**不做任何处理**（调用方自行决定补静音）。
///
/// # 实时安全
///
/// 所有方法都不分配内存、不加锁、不 panic（越界靠 `min` 收窄），
/// 因此可以安全地在实时线程里调用。
#[derive(Debug, Clone, Copy)]
pub struct PcmConverter {
    src: AudioFormat,
    dst: AudioFormat,
}

impl PcmConverter {
    /// 建立 `src → dst` 的转换器。
    ///
    /// 采样率或声道数不同会返回错误 —— 那是重采样的职责，
    /// 不能在实时线程里悄悄做（会引入延迟抖动）。
    pub fn new(src: AudioFormat, dst: AudioFormat) -> Result<Self, AudioError> {
        if src.sample_rate != dst.sample_rate {
            return Err(AudioError::UnsupportedFormat(format!(
                "采样率不一致（{} vs {}）：必须先重采样，不能直接转换",
                src.sample_rate, dst.sample_rate
            )));
        }
        if src.channels != dst.channels {
            return Err(AudioError::UnsupportedFormat(format!(
                "声道数不一致（{} vs {}）：必须先做声道映射",
                src.channels, dst.channels
            )));
        }
        Ok(Self { src, dst })
    }

    /// 源格式。
    pub const fn source(&self) -> AudioFormat {
        self.src
    }

    /// 目标格式。
    pub const fn target(&self) -> AudioFormat {
        self.dst
    }

    /// 是否需要实际转换（格式相同则可以直接 `copy_from_slice`）。
    pub const fn is_identity(&self) -> bool {
        self.src.bits as u8 == self.dst.bits as u8
    }

    /// 把 `src` 转成目标格式写入 `dst`，返回转换的帧数。
    ///
    /// 格式相同时退化为一次 `copy_from_slice`（编译器会走 memcpy）。
    pub fn convert(&self, src: &[u8], dst: &mut [u8]) -> usize {
        let src_frame = self.src.frame_bytes();
        let dst_frame = self.dst.frame_bytes();

        // 都必须是整帧；尾部的半个帧直接忽略（不应出现，但防御性处理）
        let src_frames = src.len() / src_frame;
        let dst_capacity = dst.len() / dst_frame;
        let frames = src_frames.min(dst_capacity);
        if frames == 0 {
            return 0;
        }

        if self.src.bits == self.dst.bits {
            // 同一格式：直接整块拷贝
            let n = frames * src_frame;
            dst[..n].copy_from_slice(&src[..n]);
            return frames;
        }

        // 虚拟线缆到 WASAPI 的常用格式。所有 i16 值归一化后都有限且在范围内，
        // 按连续样本转换可省去逐声道的类型判断和钳位，并便于编译器向量化。
        if self.src.bits == SampleBits::Int16 && self.dst.bits == SampleBits::Float32 {
            let input = src[..frames * src_frame].chunks_exact(2);
            let output = dst[..frames * dst_frame].chunks_exact_mut(4);
            for (sample, out) in input.zip(output) {
                let value = i16::from_le_bytes([sample[0], sample[1]]) as f32 / 32_768.0;
                out.copy_from_slice(&value.to_le_bytes());
            }
            return frames;
        }

        let ch = self.src.channels as usize;
        let src_sample = self.src.bits.bytes();
        let dst_sample = self.dst.bits.bytes();
        for frame in 0..frames {
            // 帧内偏移 = 帧序号 × 帧长；样本在帧内的位置 = 声道号 × 单样本字节数
            let src_base = frame * src_frame;
            let dst_base = frame * dst_frame;
            for c in 0..ch {
                let v = read_sample(&src[src_base + c * src_sample..], self.src.bits);
                write_sample(&mut dst[dst_base + c * dst_sample..], self.dst.bits, v);
            }
        }
        frames
    }

    /// 把源数据转成 f32（-1.0..=1.0），用于测量/drift 观测。
    ///
    /// 实时线程**不应**调用（会写临时缓冲）；这是给非实时分析用的。
    pub fn to_f32(&self, src: &[u8], out: &mut [f32]) -> usize {
        let src_frame = self.src.frame_bytes();
        let src_sample = self.src.bits.bytes();
        let ch = self.src.channels as usize;
        let frames = (src.len() / src_frame).min(out.len() / ch);
        for frame in 0..frames {
            let base = frame * src_frame;
            for c in 0..ch {
                out[frame * ch + c] =
                    read_sample(&src[base + c * src_sample..], self.src.bits).to_f32();
            }
        }
        frames
    }
}

/// 归一化样本值，内部统一用 f32（-1.0..=1.0）中转。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample(f32);

impl Sample {
    fn to_f32(self) -> f32 {
        self.0
    }

    /// 归一化到 -1.0..=1.0，NaN 归 0。
    ///
    /// 具体位深的饱和在写入时由 [`write_sample`] 负责（各格式的
    /// 满量程不同，这里不该过早钳死）。
    fn sanitized(self) -> f32 {
        if self.0.is_nan() {
            0.0
        } else {
            self.0.clamp(-1.0, 1.0)
        }
    }
}

/// 从字节读出一个归一化样本。
fn read_sample(b: &[u8], bits: SampleBits) -> Sample {
    let v = match bits {
        SampleBits::Int16 => {
            if b.len() < 2 {
                return Sample(0.0);
            }
            i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0
        }
        SampleBits::Int24 => {
            if b.len() < 3 {
                return Sample(0.0);
            }
            // 24-bit 小端，最高字节是符号位：把 0x80.. 解释成负数
            let raw = (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i8 as i32) << 16);
            raw as f32 / 8_388_608.0
        }
        SampleBits::Float32 => {
            if b.len() < 4 {
                return Sample(0.0);
            }
            let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            // 防御：混音链路上出现过 NaN/Inf 会把下游全污染
            if v.is_finite() {
                v.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        }
    };
    Sample(v)
}

/// 把归一化样本写进字节缓冲。
///
/// 饱和钳位在这里做（各格式满量程不同）：回绕会把一个响亮的正峰
/// 变成刺耳的负峰，听起来就是爆音。
fn write_sample(b: &mut [u8], bits: SampleBits, v: Sample) {
    let s = v.sanitized();
    match bits {
        SampleBits::Int16 => {
            if b.len() < 2 {
                return;
            }
            // 乘 32767 而不是 32768，避免 +1.0 溢出成负值
            let q = (s * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
            b[..2].copy_from_slice(&q.to_le_bytes());
        }
        SampleBits::Int24 => {
            if b.len() < 3 {
                return;
            }
            let q = (s * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
            b[0] = (q & 0xFF) as u8;
            b[1] = ((q >> 8) & 0xFF) as u8;
            b[2] = ((q >> 16) & 0xFF) as u8;
        }
        SampleBits::Float32 => {
            if b.len() < 4 {
                return;
            }
            b[..4].copy_from_slice(&s.to_le_bytes());
        }
    }
}

/// 把一段 PCM 写满静音（全 0 字节在三种格式下都表示 0.0）。
///
/// 实时安全：只是一次 `fill`。
pub fn fill_silence(buf: &mut [u8]) {
    buf.fill(0);
}

/// 计算一段 PCM 的稳态分桶 RMS（归一化到 0.0..=1.0）。
///
/// # 为什么不用单点 peak
///
/// PRD §9.2 铁律 5：**音频对比用稳态分桶 RMS，禁用单点 peak**。
/// 单个尖峰（例如重采样器边缘的瞬态）会污染 peak 判据，
/// 而 RMS 反映的是可持续的能量水平，才对应"听起来多响"。
///
/// `buckets` 把缓冲切成若干段分别求 RMS，返回其中的中位数 ——
/// 中位数天然抗单点异常，比平均值稳。
pub fn bucket_rms(pcm: &[u8], format: AudioFormat, buckets: usize) -> f32 {
    let frame_bytes = format.frame_bytes();
    let frames = pcm.len() / frame_bytes;
    if frames == 0 || buckets == 0 {
        return 0.0;
    }
    let per_bucket = frames / buckets;
    if per_bucket == 0 {
        return 0.0;
    }

    let mut vals: Vec<f32> = Vec::with_capacity(buckets);
    for b in 0..buckets {
        let start = b * per_bucket;
        let mut sum = 0.0f64;
        let mut count = 0usize;
        for f in start..start + per_bucket {
            let off = f * frame_bytes;
            let s = read_sample(&pcm[off..], format.bits).to_f32();
            sum += (s as f64) * (s as f64);
            count += 1;
        }
        if count > 0 {
            vals.push(((sum / count as f64).sqrt()) as f32);
        }
    }
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    vals[vals.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_fmt() -> AudioFormat {
        AudioFormat::float32_stereo()
    }

    #[test]
    fn format_validation() {
        assert!(AudioFormat::new(48_000, 2, SampleBits::Int16).is_ok());
        assert!(AudioFormat::new(0, 2, SampleBits::Int16).is_err());
        assert!(AudioFormat::new(48_000, 0, SampleBits::Int16).is_err());
        assert!(AudioFormat::new(48_000, 33, SampleBits::Int16).is_err());
    }

    #[test]
    fn frame_bytes_and_ms_conversion() {
        let f = AudioFormat::cd_quality();
        assert_eq!(f.frame_bytes(), 4, "2ch × 16bit(2B) = 4 字节/帧");
        assert_eq!(f.frames_for_ms(10), 480);
        assert_eq!(f.bytes_for_ms(10), 1920, "10ms = 1920 字节，与 UAC1 包一致");
        assert_eq!(f.bytes_for_ms(1), 192, "1ms = 192 字节，与 wMaxPacketSize 一致");

        let f = f32_fmt();
        assert_eq!(f.frame_bytes(), 8, "2ch × f32(4B) = 8 字节/帧");
        assert_eq!(f.bytes_for_ms(10), 3840);
    }

    #[test]
    fn sample_bits_bytes() {
        assert_eq!(SampleBits::Int16.bytes(), 2);
        assert_eq!(SampleBits::Int24.bytes(), 3);
        assert_eq!(SampleBits::Float32.bytes(), 4);
        assert_eq!(SampleBits::Int16.bits(), 16);
        assert_eq!(SampleBits::Float32.bits(), 32);
    }

    #[test]
    fn converter_rejects_mismatched_rate_or_channels() {
        let a = AudioFormat::cd_quality();
        let b = AudioFormat::new(44_100, 2, SampleBits::Int16).unwrap();
        assert!(PcmConverter::new(a, b).is_err(), "采样率不同必须报错");

        let c = AudioFormat::new(48_000, 1, SampleBits::Int16).unwrap();
        assert!(PcmConverter::new(a, c).is_err(), "声道数不同必须报错");
    }

    #[test]
    fn identity_conversion_is_exact() {
        let f = AudioFormat::cd_quality();
        let conv = PcmConverter::new(f, f).unwrap();
        assert!(conv.is_identity());

        let src: Vec<u8> = (0..480).map(|i| (i % 256) as u8).collect();
        let mut dst = vec![0u8; src.len()];
        assert_eq!(conv.convert(&src, &mut dst), 120, "480 字节 = 120 帧");
        assert_eq!(dst, src, "同格式必须逐字节相同");
    }

    #[test]
    fn int16_to_float_matches_all_sample_values_and_ignores_partial_frame() {
        let converter = PcmConverter::new(AudioFormat::cd_quality(), f32_fmt()).unwrap();
        let mut src: Vec<_> = (i16::MIN..=i16::MAX).flat_map(i16::to_le_bytes).collect();
        src.extend_from_slice(&[1, 2]);
        let mut dst = vec![0xAA; src.len() * 2];
        let frames = converter.convert(&src, &mut dst);
        assert_eq!(frames, 32_768);
        for (sample, actual) in src
            .chunks_exact(2)
            .zip(dst.chunks_exact(4))
            .take(frames * 2)
        {
            let expected = read_sample(sample, SampleBits::Int16).to_f32();
            assert_eq!(actual, expected.to_le_bytes());
        }
        assert_eq!(&dst[frames * 8..], &[0xAA; 4]);
    }

    #[test]
    fn int16_to_f32_roundtrip_preserves_signal() {
        let src_fmt = AudioFormat::cd_quality();
        let dst_fmt = f32_fmt();
        let conv = PcmConverter::new(src_fmt, dst_fmt).unwrap();

        // 造 100 帧已知方波
        let frames = 100usize;
        let mut src = Vec::with_capacity(frames * 4);
        for f in 0..frames {
            let v: i16 = if f % 2 == 0 { 16_384 } else { -16_384 };
            for _ in 0..2 {
                src.extend_from_slice(&v.to_le_bytes());
            }
        }

        let mut dst = vec![0u8; frames * 8];
        assert_eq!(conv.convert(&src, &mut dst), frames);

        // 检查第一帧两个声道都约等于 0.5
        let s0 = f32::from_le_bytes([dst[0], dst[1], dst[2], dst[3]]);
        assert!((s0 - 0.5).abs() < 0.001, "16384/32768 应约为 0.5，实际 {s0}");

        // 再转回 int16，误差应在 1 LSB 内
        let back = PcmConverter::new(dst_fmt, src_fmt).unwrap();
        let mut round = vec![0u8; frames * 4];
        assert_eq!(back.convert(&dst, &mut round), frames);
        let orig = i16::from_le_bytes([src[0], src[1]]);
        let got = i16::from_le_bytes([round[0], round[1]]);
        assert!(
            (orig as i32 - got as i32).abs() <= 1,
            "往返误差应 ≤1 LSB：{orig} vs {got}"
        );
    }

    #[test]
    fn clipping_does_not_wrap() {
        let dst_fmt = AudioFormat::cd_quality();
        let src_fmt = f32_fmt();
        let conv = PcmConverter::new(src_fmt, dst_fmt).unwrap();

        // 超过满量程的 f32（+2.0 / -2.0）必须钳位，不能回绕成反相
        let mut src = Vec::new();
        for v in [2.0f32, -2.0, 1.0, -1.0] {
            for _ in 0..2 {
                src.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut dst = vec![0u8; src.len() / 2];
        assert_eq!(conv.convert(&src, &mut dst), 4);

        assert_eq!(i16::from_le_bytes([dst[0], dst[1]]), 32_767, "+2.0 应钳到 +max");
        // 对称钳位：±1.0 都映射到 ±32767。
        // 这样写是为了避免 +1.0 → 32768 → 溢出成 -32768 的反相爆音。
        assert_eq!(
            i16::from_le_bytes([dst[4], dst[5]]),
            -32_767,
            "-2.0 应钳到对称的下界 -32767"
        );
    }

    #[test]
    fn nan_and_inf_are_sanitized() {
        let src_fmt = f32_fmt();
        let dst_fmt = AudioFormat::cd_quality();
        let conv = PcmConverter::new(src_fmt, dst_fmt).unwrap();

        let mut src = Vec::new();
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for _ in 0..2 {
                src.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut dst = vec![0u8; src.len() / 2];
        conv.convert(&src, &mut dst);

        // NaN/Inf 一律当 0 处理，绝不能污染下游
        for f in 0..3 {
            let got = i16::from_le_bytes([dst[f * 4], dst[f * 4 + 1]]);
            assert_eq!(got, 0, "NaN/Inf 必须被清理为 0，实际 {got}");
        }
    }

    #[test]
    fn int24_sign_extension() {
        // -1 的 24-bit 补码 = 0xFFFFFF
        let s = read_sample(&[0xFF, 0xFF, 0xFF], SampleBits::Int24);
        assert!((s.to_f32() - (-1.0 / 8_388_608.0)).abs() < 1e-9);

        // +1 = 0x000001
        let s = read_sample(&[0x01, 0x00, 0x00], SampleBits::Int24);
        assert!((s.to_f32() - (1.0 / 8_388_608.0)).abs() < 1e-9);

        // 最大值 0x7FFFFF 应接近 +1.0
        let s = read_sample(&[0xFF, 0xFF, 0x7F], SampleBits::Int24);
        assert!(s.to_f32() > 0.9999);
        assert!(s.to_f32() <= 1.0);

        // 最小值 0x800000 应等于 -1.0
        let s = read_sample(&[0x00, 0x00, 0x80], SampleBits::Int24);
        assert!((s.to_f32() + 1.0).abs() < 1e-6);
    }

    #[test]
    fn int24_write_read_roundtrip() {
        let vals = [-1.0f32, -0.5, 0.0, 0.25, 0.5, 1.0];
        for v in vals {
            let mut b = [0u8; 3];
            write_sample(&mut b, SampleBits::Int24, Sample(v));
            let back = read_sample(&b, SampleBits::Int24).to_f32();
            assert!(
                (back - v).abs() < 1e-6,
                "24-bit 往返误差过大：{v} → {back}"
            );
        }
    }

    #[test]
    fn convert_respects_buffer_capacity() {
        let src_fmt = AudioFormat::cd_quality();
        let dst_fmt = f32_fmt();
        let conv = PcmConverter::new(src_fmt, dst_fmt).unwrap();

        let src = vec![0u8; 480 * 4]; // 480 帧
        let mut dst = vec![0u8; 10 * 8]; // 只够 10 帧
        assert_eq!(conv.convert(&src, &mut dst), 10, "必须按目标容量收窄");
    }

    #[test]
    fn convert_handles_partial_frame_gracefully() {
        let f = AudioFormat::cd_quality();
        let conv = PcmConverter::new(f, f).unwrap();
        // 6 字节 = 1.5 帧 → 只转 1 帧，不 panic
        let src = vec![7u8; 6];
        let mut dst = vec![0u8; 6];
        assert_eq!(conv.convert(&src, &mut dst), 1);
        assert_eq!(&dst[..4], &[7, 7, 7, 7]);
    }

    #[test]
    fn silence_is_all_zero_bytes() {
        let mut buf = vec![0xAAu8; 64];
        fill_silence(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));

        // 三种格式下全 0 字节都应解出 0.0
        for bits in [SampleBits::Int16, SampleBits::Int24, SampleBits::Float32] {
            let s = read_sample(&[0u8; 4], bits);
            assert_eq!(s.to_f32(), 0.0, "{bits:?} 的全 0 必须解为静音");
        }
    }

    #[test]
    fn bucket_rms_is_insensitive_to_single_spike() {
        let f = AudioFormat::cd_quality();
        let frames = 4800; // 100ms

        // 稳态：所有样本都是 0.5 满量程
        let mut steady = Vec::with_capacity(frames * 4);
        for _ in 0..frames {
            for _ in 0..2 {
                steady.extend_from_slice(&16_384i16.to_le_bytes());
            }
        }
        let rms_steady = bucket_rms(&steady, f, 10);
        assert!(
            (rms_steady - 0.5).abs() < 0.01,
            "稳态 RMS 应约 0.5，实际 {rms_steady}"
        );

        // 同一段里塞一个满量程尖峰：peak 会变成 1.0，但分桶 RMS 中位数不受影响
        let mut spiked = steady.clone();
        let spike_off = 2400 * 4; // 中间某帧
        spiked[spike_off..spike_off + 2].copy_from_slice(&32_767i16.to_le_bytes());
        let rms_spiked = bucket_rms(&spiked, f, 10);
        assert!(
            (rms_spiked - rms_steady).abs() < 0.01,
            "单个尖峰不应显著改变分桶 RMS（{rms_steady} vs {rms_spiked}）"
        );
    }

    #[test]
    fn bucket_rms_of_silence_is_zero() {
        let f = AudioFormat::cd_quality();
        let silence = vec![0u8; 4800 * 4];
        assert_eq!(bucket_rms(&silence, f, 10), 0.0);
        assert_eq!(bucket_rms(&[], f, 10), 0.0, "空输入应为 0，不能 panic");
        assert_eq!(bucket_rms(&silence, f, 0), 0.0, "0 桶应为 0，不能 panic");
    }

    #[test]
    fn to_f32_decodes_channels() {
        let f = AudioFormat::cd_quality();
        let conv = PcmConverter::new(f, f32_fmt()).unwrap();

        // 一帧：左 0.5，右 -0.5
        let mut src = Vec::new();
        src.extend_from_slice(&16_384i16.to_le_bytes());
        src.extend_from_slice(&(-16_384i16).to_le_bytes());

        let mut out = [0f32; 2];
        assert_eq!(conv.to_f32(&src, &mut out), 1);
        assert!((out[0] - 0.5).abs() < 0.001);
        assert!((out[1] + 0.5).abs() < 0.001);
    }

    #[test]
    fn frames_for_ms_does_not_truncate_44100hz() {
        let f = AudioFormat::new(44_100, 2, SampleBits::Float32).unwrap();
        assert_eq!(f.frames_for_ms(10), 441);
        assert_eq!(f.frames_for_ms(100), 4_410);
        assert_eq!(f.frames_for_ms(1000), 44_100);
    }
}
