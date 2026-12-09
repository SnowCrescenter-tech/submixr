//! 音量测试柔和立体声琶音提示音（约 1.5 秒）波形生成与 WASAPI 异步流式播放。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::GUID;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDevice};
use windows::Win32::System::Com::CLSCTX_ALL;

use crate::platform::com::ComGuard;

use super::endpoints::{device_by_id, enumerator};
use super::volume::endpoint_volume;

/// 柔和提示音总时长（1.5 秒）。
pub const PREVIEW_CHIME_DURATION_MS: usize = 1_500;

struct ChimeNote {
    start_sec: f32,
    freq_hz: f32,
    attack_sec: f32,
    decay_rate: f32,
    gain: f32,
    /// 立体声像：`-1.0` 左声道，`0.0` 正中，`+1.0` 右声道。
    pan: f32,
}

/// 生成约 1.5 秒柔和温暖的 Dmaj9 立体声玻璃钟琴琶音（零爆音起止包络）。
///
/// 返回交错式 `(left, right)` 帧序列，单声道设备取均值混合，多声道设备自然分布至前左/前右声道。
#[must_use]
pub fn generate_preview_chime_stereo(sample_rate: u32) -> Vec<[f32; 2]> {
    let sr = sample_rate.clamp(8_000, 192_000) as usize;
    let total = (sr * PREVIEW_CHIME_DURATION_MS) / 1000;
    let sr_f = sr as f32;
    let total_sec = total as f32 / sr_f;
    let tail_fade_sec = 0.22f32;
    let two_pi = std::f32::consts::TAU;

    // 温暖通透的 D 大九和弦上行琶音（D4 -> A4 -> E5 -> F#5），泛音克制且带轻微自然声场宽度
    const NOTES: [ChimeNote; 4] = [
        ChimeNote {
            start_sec: 0.00,
            freq_hz: 293.66, // D4 温润根音衬底
            attack_sec: 0.028,
            decay_rate: 2.35,
            gain: 0.42,
            pan: -0.22,
        },
        ChimeNote {
            start_sec: 0.13,
            freq_hz: 440.00, // A4 纯五度共鸣
            attack_sec: 0.022,
            decay_rate: 2.65,
            gain: 0.34,
            pan: -0.08,
        },
        ChimeNote {
            start_sec: 0.27,
            freq_hz: 659.25, // E5 大九度空气感
            attack_sec: 0.020,
            decay_rate: 2.85,
            gain: 0.28,
            pan: 0.10,
        },
        ChimeNote {
            start_sec: 0.42,
            freq_hz: 739.99, // F#5 明朗柔和收束
            attack_sec: 0.024,
            decay_rate: 2.50,
            gain: 0.30,
            pan: 0.24,
        },
    ];

    let mut out = Vec::with_capacity(total);
    for i in 0..total {
        let t = i as f32 / sr_f;
        let mut l = 0.0f32;
        let mut r = 0.0f32;

        for note in &NOTES {
            if t < note.start_sec {
                continue;
            }
            let local = t - note.start_sec;
            // S 曲线平滑起音（消除机械阶跃感）
            let atk = if local < note.attack_sec {
                let u = (local / note.attack_sec).clamp(0.0, 1.0);
                u * u * (3.0 - 2.0 * u)
            } else {
                1.0
            };
            let env = atk * (-note.decay_rate * local).exp();
            if env < 1e-5 {
                continue;
            }

            // 基频 + 极轻微双声微失谐（丝绸感）+ 柔和二次/三次钟琴泛音
            let p1 = two_pi * note.freq_hz * local;
            let p_detune = two_pi * (note.freq_hz * 1.0018) * local;
            let harmonic2 = (p1 * 2.0).sin() * 0.14 * (-3.8 * local).exp();
            let harmonic3 = (p1 * 3.0).sin() * 0.035 * (-5.5 * local).exp();
            let sample = ((p1.sin() * 0.78 + p_detune.sin() * 0.22) + harmonic2 + harmonic3)
                * env
                * note.gain;

            // 等功率声像分布
            let angle = (note.pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            l += sample * angle.cos();
            r += sample * angle.sin();
        }

        // 全局末尾 220ms 余弦平滑归零 + 柔和限幅，保证听感圆润不刺耳
        let tail = if t > total_sec - tail_fade_sec {
            let u = ((total_sec - t) / tail_fade_sec).clamp(0.0, 1.0);
            0.5 - 0.5 * (std::f32::consts::PI * u).cos()
        } else {
            1.0
        };
        let master = 0.30 * tail;
        out.push([(l * master).tanh(), (r * master).tanh()]);
    }

    if let Some(first) = out.first_mut() {
        *first = [0.0, 0.0];
    }
    if let Some(last) = out.last_mut() {
        *last = [0.0, 0.0];
    }
    out
}

/// 生成单声道混合后的 1.5 秒柔和测试音样本（供测试与单声道设备使用）。
#[must_use]
pub fn generate_preview_chime_samples(sample_rate: u32) -> Vec<f32> {
    generate_preview_chime_stereo(sample_rate)
        .into_iter()
        .map(|[l, r]| (l + r) * 0.5)
        .collect()
}

/// 在后台线程异步向目标输出设备播放约 1.5 秒的柔和立体声测试反馈音。
///
/// * 静音态或音量极低（< 0.5%）时静默跳过
/// * 内置 120ms 防抖并用代次计数器立即中止旧播放线程，支持连续点击无叠音不卡 UI
pub fn play_volume_preview_tone(endpoint_id: Option<&str>) -> Result<bool, String> {
    static PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
    static LAST_TRIGGER: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

    let lock = LAST_TRIGGER.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        let now = Instant::now();
        if let Some(prev) = *g {
            if now.duration_since(prev) < Duration::from_millis(120) {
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

        // 120ms 共享模式流式缓冲（单位：100ns），分块连续写入完整 1.5s 立体声测试音
        let hns_duration = 1_200_000i64;
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, hns_duration, 0, fmt_ptr, None)
            .map_err(|e| format!("IAudioClient::Initialize 失败：{e}"))?;

        let buffer_frames = client
            .GetBufferSize()
            .map_err(|e| format!("GetBufferSize 失败：{e}"))? as usize;
        if buffer_frames == 0 {
            return Ok(());
        }
        let render: IAudioRenderClient = client
            .GetService()
            .map_err(|e| format!("GetService(IAudioRenderClient) 失败：{e}"))?;

        let stereo_frames = generate_preview_chime_stereo(sample_rate);
        let mut cursor = 0usize;
        let mut started = false;

        let write_chunk = |frames: &[[f32; 2]]| -> Result<(), String> {
            let n = frames.len();
            if n == 0 {
                return Ok(());
            }
            let buf_ptr = render
                .GetBuffer(n as u32)
                .map_err(|e| format!("GetBuffer 失败：{e}"))?;
            if is_float {
                let slice = std::slice::from_raw_parts_mut(buf_ptr.cast::<f32>(), n * channels);
                for (i, &[l, r]) in frames.iter().enumerate() {
                    let base = i * channels;
                    if channels == 1 {
                        slice[base] = (l + r) * 0.5;
                    } else {
                        slice[base] = l;
                        slice[base + 1] = r;
                        for ch in 2..channels {
                            slice[base + ch] = 0.0;
                        }
                    }
                }
            } else {
                let slice = std::slice::from_raw_parts_mut(buf_ptr.cast::<i16>(), n * channels);
                for (i, &[l, r]) in frames.iter().enumerate() {
                    let base = i * channels;
                    if channels == 1 {
                        let mono = ((l + r) * 0.5).clamp(-1.0, 1.0);
                        slice[base] = (mono * 32767.0) as i16;
                    } else {
                        slice[base] = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
                        slice[base + 1] = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
                        for ch in 2..channels {
                            slice[base + ch] = 0;
                        }
                    }
                }
            }
            render
                .ReleaseBuffer(n as u32, 0)
                .map_err(|e| format!("ReleaseBuffer 失败：{e}"))
        };

        while cursor < stereo_frames.len() {
            if gen_counter.load(Ordering::Relaxed) != my_gen {
                break;
            }
            let padding = client.GetCurrentPadding().unwrap_or(0) as usize;
            let avail = buffer_frames.saturating_sub(padding);
            if avail > 0 {
                let n = avail.min(stereo_frames.len() - cursor);
                write_chunk(&stereo_frames[cursor..cursor + n])?;
                cursor += n;
                if !started {
                    client
                        .Start()
                        .map_err(|e| format!("IAudioClient::Start 失败：{e}"))?;
                    started = true;
                }
            } else {
                std::thread::sleep(Duration::from_millis(12));
            }
        }

        // 等待剩余尾部柔和余韵完全播完（若期间被新测试音打断则立即停止）
        let drain_deadline = Instant::now() + Duration::from_millis(320);
        while started && Instant::now() < drain_deadline {
            if gen_counter.load(Ordering::Relaxed) != my_gen {
                break;
            }
            if client.GetCurrentPadding().unwrap_or(0) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        let _ = client.Stop();
    }

    Ok(())
}
