//! 音量测试双音调反馈提示音波形生成与异步共享模式播放。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::GUID;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDevice};
use windows::Win32::System::Com::CLSCTX_ALL;

use crate::platform::com::ComGuard;

use super::endpoints::{device_by_id, enumerator};
use super::volume::endpoint_volume;

/// 生成柔和的 Windows 风格双音调反馈提示音波形（约 95 ms，带防爆音淡入淡出包络）。
#[must_use]
pub fn generate_preview_chime_samples(sample_rate: u32) -> Vec<f32> {
    let sr = sample_rate.clamp(8_000, 192_000) as usize;
    let total = (sr * 95) / 1000;
    let split = (sr * 38) / 1000;
    let fade_in = (sr * 5).max(1) / 1000;
    let fade_out = (sr * 18).max(1) / 1000;

    let mut out = Vec::with_capacity(total);
    let mut phase = 0.0f32;
    let two_pi = std::f32::consts::TAU;

    for i in 0..total {
        let freq = if i < split { 587.33 } else { 880.0 };
        phase = (phase + two_pi * freq / (sr as f32)) % two_pi;
        let harmonic = (phase * 2.0).sin() * 0.14;
        let tone = phase.sin() + harmonic;

        let atk = if i < fade_in {
            (i as f32) / (fade_in as f32)
        } else {
            1.0
        };
        let dec = if i >= total.saturating_sub(fade_out) {
            ((total - 1 - i) as f32) / (fade_out as f32)
        } else {
            1.0
        };
        let env = atk * dec * (-2.6 * (i as f32) / (total.max(1) as f32)).exp();
        out.push(tone * env * 0.22);
    }
    out
}

/// 在后台线程异步向目标输出设备播放约 95 ms 的音量测试反馈音。
///
/// * 静音态或音量极低（< 0.5%）时静默跳过
/// * 内置 90ms 触发节流并用代次计数器淘汰旧播放线程，绝不卡死 UI
pub fn play_volume_preview_tone(endpoint_id: Option<&str>) -> Result<bool, String> {
    static PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
    static LAST_TRIGGER: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

    let lock = LAST_TRIGGER.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        let now = Instant::now();
        if let Some(prev) = *g {
            if now.duration_since(prev) < Duration::from_millis(90) {
                return Ok(false);
            }
        }
        *g = Some(now);
    }

    let my_gen = PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let target_id = endpoint_id.map(str::to_string);

    std::thread::Builder::new()
        .name("submixr-preview-tone".into())
        .spawn(move || {
            let _com = ComGuard::new_mta();
            let Ok(ep) = enumerator() else {
                return;
            };
            let dev = match target_id.as_deref() {
                Some(id) if !id.is_empty() => device_by_id(&ep, id),
                _ => unsafe { ep.GetDefaultAudioEndpoint(eRender, eConsole) }
                    .map_err(|e| format!("找不到默认输出设备：{e}")),
            };
            let Ok(dev) = dev else {
                return;
            };

            if let Ok(vol) = endpoint_volume(&dev) {
                if vol.get_mute().unwrap_or(false) {
                    return;
                }
                if vol.get_scalar().unwrap_or(1.0) <= 0.005 {
                    return;
                }
            }

            if let Err(e) = render_tone_to_device(&dev, &PREVIEW_GEN, my_gen) {
                crate::debug_log::warn("audio", format!("音量测试音播放失败：{e}"));
            }
        })
        .map_err(|e| format!("创建测试音播放线程失败：{e}"))?;

    Ok(true)
}

fn render_tone_to_device(
    dev: &IMMDevice,
    gen_counter: &AtomicU64,
    my_gen: u64,
) -> Result<(), String> {
    use windows::Win32::Media::Audio::{
        IAudioClient, IAudioRenderClient, AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::CoTaskMemFree;

    const WAVE_FORMAT_PCM_TAG: u16 = 0x0001;
    const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 0x0003;
    const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_PCM: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    unsafe {
        let client: IAudioClient = dev
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("激活 IAudioClient 失败：{e}"))?;

        let fmt_ptr = client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat 失败：{e}"))?;
        if fmt_ptr.is_null() {
            return Err("GetMixFormat 返回空指针".into());
        }

        struct MixFmtGuard(*mut WAVEFORMATEX);
        impl Drop for MixFmtGuard {
            fn drop(&mut self) {
                unsafe { CoTaskMemFree(Some(self.0.cast())) };
            }
        }
        let _fmt_guard = MixFmtGuard(fmt_ptr);

        let wf = &*fmt_ptr;
        let channels = (wf.nChannels as usize).max(1);
        let sample_rate = wf.nSamplesPerSec.max(8_000);
        let bits = wf.wBitsPerSample;
        let format_tag = wf.wFormatTag;
        let cb_size = wf.cbSize;

        let is_float = if format_tag == WAVE_FORMAT_IEEE_FLOAT_TAG && bits == 32 {
            true
        } else if format_tag == WAVE_FORMAT_PCM_TAG && bits == 16 {
            false
        } else if format_tag == WAVE_FORMAT_EXTENSIBLE_TAG && (cb_size as usize) >= 22 {
            let ext = &*(fmt_ptr.cast::<WAVEFORMATEXTENSIBLE>());
            let sub_guid = std::ptr::read_unaligned(std::ptr::addr_of!(ext.SubFormat));
            if sub_guid == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                true
            } else if sub_guid == KSDATAFORMAT_SUBTYPE_PCM && bits == 16 {
                false
            } else {
                return Err(format!("不支持的音频混音格式：tag={format_tag} bits={bits}"));
            }
        } else {
            return Err(format!("不支持的音频混音格式：tag={format_tag} bits={bits}"));
        };

        // 150ms 共享模式缓冲（单位：100ns）
        let hns_duration = 1_500_000i64;
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, hns_duration, 0, fmt_ptr, None)
            .map_err(|e| format!("IAudioClient::Initialize 失败：{e}"))?;

        let buffer_frames = client
            .GetBufferSize()
            .map_err(|e| format!("GetBufferSize 失败：{e}"))? as usize;
        let render: IAudioRenderClient = client
            .GetService()
            .map_err(|e| format!("GetService(IAudioRenderClient) 失败：{e}"))?;

        let samples = generate_preview_chime_samples(sample_rate);
        let write_frames = samples.len().min(buffer_frames);
        if write_frames == 0 {
            return Ok(());
        }

        let buf_ptr = render
            .GetBuffer(write_frames as u32)
            .map_err(|e| format!("GetBuffer 失败：{e}"))?;

        if is_float {
            let slice =
                std::slice::from_raw_parts_mut(buf_ptr.cast::<f32>(), write_frames * channels);
            for (i, &s) in samples[..write_frames].iter().enumerate() {
                for ch in 0..channels {
                    slice[i * channels + ch] = s;
                }
            }
        } else {
            let slice =
                std::slice::from_raw_parts_mut(buf_ptr.cast::<i16>(), write_frames * channels);
            for (i, &s) in samples[..write_frames].iter().enumerate() {
                let pcm = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                for ch in 0..channels {
                    slice[i * channels + ch] = pcm;
                }
            }
        }

        render
            .ReleaseBuffer(write_frames as u32, 0)
            .map_err(|e| format!("ReleaseBuffer 失败：{e}"))?;
        client
            .Start()
            .map_err(|e| format!("IAudioClient::Start 失败：{e}"))?;

        for _ in 0..16 {
            if gen_counter.load(Ordering::Relaxed) != my_gen {
                break;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        let _ = client.Stop();
    }

    Ok(())
}
