//! `WAVEFORMATEX` / `WAVEFORMATEXTENSIBLE` 与 [`AudioFormat`] 双向转换。

use windows::core::GUID;
use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVEFORMATEXTENSIBLE};

use crate::format::{AudioFormat, SampleBits};
use crate::{AudioError, CHANNELS, SAMPLE_RATE};

const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

fn map_pcm_bits(bits_per_sample: u16, ctx: &str) -> Result<SampleBits, AudioError> {
    match bits_per_sample {
        16 => Ok(SampleBits::Int16),
        24 => Ok(SampleBits::Int24),
        32 => Err(AudioError::UnsupportedFormat(
            "32-bit 整数 PCM 不受支持（只支持 float32）".into(),
        )),
        other => Err(AudioError::UnsupportedFormat(format!(
            "{ctx} 位深 {other} bit 不受支持"
        ))),
    }
}

/// 把 `WAVEFORMATEX` 转成本 crate 的 [`AudioFormat`]。
///
/// * `wFormatTag == 3`（`WAVE_FORMAT_IEEE_FLOAT`）→ [`SampleBits::Float32`]
/// * `wFormatTag == 0xFFFE`（`WAVE_FORMAT_EXTENSIBLE`）→ 检查 `SubFormat` GUID
///   （区分 `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT` 与 `KSDATAFORMAT_SUBTYPE_PCM`）
/// * 否则按位深映射（16/24 整数）
pub(crate) fn waveformat_to_audio_format(fmt: &WAVEFORMATEX) -> Result<AudioFormat, AudioError> {
    // WAVEFORMATEX 是 packed 结构，直接取字段会碰到「引用未对齐字段」（E0793）。
    let tag = fmt.wFormatTag;
    let bits_per_sample = fmt.wBitsPerSample;
    let sample_rate = fmt.nSamplesPerSec;
    let channels = fmt.nChannels;
    let cb_size = fmt.cbSize;

    let bits = if tag == WAVE_FORMAT_EXTENSIBLE {
        if cb_size >= 22 {
            // SAFETY: 调用方持有合法扩展结构（GetMixFormat / WAVEFORMATEXTENSIBLE），使用未对齐读取。
            let ext = unsafe {
                std::ptr::read_unaligned((fmt as *const WAVEFORMATEX).cast::<WAVEFORMATEXTENSIBLE>())
            };
            let sub = ext.SubFormat;
            if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                if bits_per_sample == 32 {
                    SampleBits::Float32
                } else {
                    return Err(AudioError::UnsupportedFormat(format!(
                        "IEEE_FLOAT 扩展位深 {bits_per_sample} bit 不受支持"
                    )));
                }
            } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
                map_pcm_bits(bits_per_sample, "PCM 扩展")?
            } else {
                return Err(AudioError::UnsupportedFormat(format!(
                    "未知音频 SubFormat（{sub:?}，bits={bits_per_sample}）"
                )));
            }
        } else {
            // 合成测试或简化头部回退判断
            match bits_per_sample {
                16 => SampleBits::Int16,
                24 => SampleBits::Int24,
                32 => SampleBits::Float32,
                other => {
                    return Err(AudioError::UnsupportedFormat(format!(
                        "位深 {other} bit 不受支持（tag={tag}）"
                    )));
                }
            }
        }
    } else if tag == WAVE_FORMAT_IEEE_FLOAT {
        if bits_per_sample == 32 {
            SampleBits::Float32
        } else {
            return Err(AudioError::UnsupportedFormat(format!(
                "IEEE_FLOAT 位深 {bits_per_sample} bit 不受支持"
            )));
        }
    } else if tag == WAVE_FORMAT_PCM {
        map_pcm_bits(bits_per_sample, &format!("PCM (tag={tag})"))?
    } else {
        return Err(AudioError::UnsupportedFormat(format!(
            "压缩或非 PCM 格式 tag=0x{tag:04X} 不受支持"
        )));
    };

    AudioFormat::new(sample_rate, channels, bits)
}

pub(super) fn build_waveformat(format: AudioFormat) -> WAVEFORMATEX {
    let tag = match format.bits {
        SampleBits::Float32 => WAVE_FORMAT_IEEE_FLOAT,
        SampleBits::Int16 | SampleBits::Int24 => WAVE_FORMAT_PCM,
    };
    let block_align = format.frame_bytes() as u16;
    WAVEFORMATEX {
        wFormatTag: tag,
        nChannels: format.channels,
        nSamplesPerSec: format.sample_rate,
        nAvgBytesPerSec: format.sample_rate * u32::from(block_align),
        nBlockAlign: block_align,
        wBitsPerSample: format.bits.bits(),
        cbSize: 0,
    }
}

/// 把本 crate 的默认格式对齐到 WASAPI 常见混音格式的辅助函数。
pub fn default_mix_format() -> AudioFormat {
    AudioFormat::new(SAMPLE_RATE, CHANNELS, SampleBits::Float32)
        .expect("48kHz/2ch/f32 是合法格式")
}
