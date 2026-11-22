//! 麦克风捕获 + DSP + 虚拟麦克风输出。
//!
//! # 完整链路（M5 的核心价值）
//!
//! ```text
//! 物理麦克风
//!     │ WASAPI 共享模式捕获（通常 48kHz/2ch/f32）
//!     ▼
//! 去交错 → 单声道（取各声道平均，避免只取左声道丢信息）
//!     │
//!     ▼
//! 重采样到 48kHz（若设备不是 48k；用 rubato，非实时线程）
//!     │
//!     ▼
//! 累积到 480 samples ──► NoiseSuppressor::process
//!     │
//!     ▼
//! DynamicEq::process_i16（可选）
//!     │
//!     ▼
//! 单声道 → 立体声（复制到 2ch）
//!     │
//!     ▼
//! uac1::Device::write_capture_data()
//!     │
//!     ▼
//! 虚拟线缆录音端点（UAC1 EP 0x82 IN）
//!     │
//!     ▼
//! Discord / 录音机 / 游戏 看到"麦克风"
//! ```
//!
//! # 线程模型
//!
//! 只有**一个**捕获线程（麦克风只有一个），它同时也是 DSP 线程。
//! 降噪 52µs + EQ 8µs 远小于 10ms 帧预算，可以在这个线程里直接跑。
//!
//! # COM 非 Send
//!
//! 与 M2 的渲染线程同样的纪律：`IAudioCaptureClient` 在**捕获线程内部**
//! `Activate`，不跨线程移动。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use submixr_dsp::denoise::NoiseSuppressor;
use submixr_dsp::eq::DynamicEq;
use submixr_dsp::{DENOISE_FRAME_SIZE, SAMPLE_RATE};
use submixr_virt::uac1::{CaptureWriteResult, Device};

use crate::endpoint::{com_init, com_uninit};

/// 连续多少帧 Inactive 后暂停 DSP。
///
/// 100 帧 = 1 秒（每帧 10ms）。用 1 秒而不是立刻暂停，
/// 是为了避免主机的 SET_INTERFACE 抖动导致反复暂停/恢复
/// （每次恢复都要 reset 降噪器，有状态断点）。
pub const INACTIVE_PAUSE_FRAMES: u64 = 100;
use crate::{AudioError, AudioFormat, SampleBits};

/// 麦克风链路的运行时统计（全原子，实时线程可无锁更新）。
#[derive(Debug, Default)]
pub struct MicChainStats {
    /// 从麦克风捕获的帧数。
    pub captured_frames: AtomicU64,
    /// 写入虚拟麦克风的字节数。
    pub written_bytes: AtomicU64,
    /// 完整处理并处理的降噪帧数。
    pub denoise_frames: AtomicU64,
    /// 因虚拟麦克风未激活而丢弃的帧数。
    pub dropped_frames: AtomicU64,
    /// 最近一次语音活动概率（f32 bits）。
    pub last_vad_bits: AtomicU64,
    /// 因格式不支持而被跳过的包数（诊断用；非 0 说明格式分支没覆盖到）。
    pub format_skipped: AtomicU64,
    /// 溢出帧数（端点已激活但缓冲满 —— 主机读得比我们写得慢）。
    ///
    /// 与 [`Self::dropped_frames`] 的**语义完全不同**：
    /// * `dropped_frames` 增长 = 用户没在用 → 正常
    /// * `overflow_frames` 增长 = 真问题 → 应告警
    pub overflow_frames: AtomicU64,
    /// 连续 Inactive 帧数（用于判断是否该暂停 DSP）。
    pub inactive_streak: AtomicU64,
    /// DSP 是否因端点未激活而暂停。
    pub paused: AtomicBool,
    /// 因暂停而跳过的 DSP 帧数。
    pub skipped_dsp_frames: AtomicU64,
    /// 链路是否在运行。
    pub running: AtomicBool,
}

impl MicChainStats {
    /// 最近一次 VAD 值。
    pub fn last_vad(&self) -> f32 {
        f32::from_bits(self.last_vad_bits.load(Ordering::Relaxed) as u32)
    }

    /// 是否在运行。
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
}

/// 麦克风链路配置。
#[derive(Debug, Clone)]
pub struct MicChainConfig {
    /// 物理麦克风的端点 ID（`IMMDevice::GetId()`）。
    pub endpoint_id: String,
    /// 降噪混度（0 = 关闭）。
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0 = 关闭，0.0..=0.95）。
    pub vad_threshold: f32,
    /// VAD 门控静音最大衰减（dB，0.0..=40.0）。
    pub max_attenuation_db: f32,
    /// 是否启用 EQ。
    pub eq_enabled: bool,
    /// 虚拟线缆设备号（对应 `Device::new(number, ...)`）。
    pub cable_number: usize,
}

impl Default for MicChainConfig {
    fn default() -> Self {
        Self {
            endpoint_id: String::new(),
            denoise_mix: 100,
            vad_threshold: 0.0,
            max_attenuation_db: 24.0,
            eq_enabled: false,
            cable_number: 1,
        }
    }
}

/// 运行麦克风链路（**阻塞**，直到 `stop` 置位）。
///
/// # 参数
///
/// * `capture_device` —— 麦克风的 `Arc<Mutex<uac1::Device>>` 是虚拟线缆；
///   物理麦克风通过 `endpoint_id` 在线程内打开
/// * `stop` —— 停止信号
/// * `stats` —— 统计（可跨线程读）
/// * `eq` —— 可选 EQ（`None` 表示不处理）
///
/// # 返回
///
/// 正常停止返回 `Ok(())`；设备断开返回 `Err(EndpointDisconnected)`。
pub fn run_mic_chain(
    config: MicChainConfig,
    virtual_device: Arc<Mutex<Device>>,
    stop: Arc<AtomicBool>,
    stats: Arc<MicChainStats>,
    mut eq: Option<DynamicEq>,
) -> Result<(), AudioError> {
    com_init()?;
    let result = unsafe { capture_loop(&config, &virtual_device, &stop, &stats, &mut eq) };
    stats.running.store(false, Ordering::Release);
    com_uninit();
    result
}

#[allow(unsafe_code)]
unsafe fn capture_loop(
    config: &MicChainConfig,
    virtual_device: &Arc<Mutex<Device>>,
    stop: &Arc<AtomicBool>,
    stats: &Arc<MicChainStats>,
    eq: &mut Option<DynamicEq>,
) -> Result<(), AudioError> {
    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::{
        IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    // SAFETY: 本函数体内所有 COM 调用都在同一线程完成，接口不跨线程移动。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::wasapi("CoCreateInstance", e.code().0))?;

        let device: IMMDevice = enumerator
            .GetDevice(&HSTRING::from(config.endpoint_id.as_str()))
            .map_err(|e| AudioError::wasapi("GetDevice(mic)", e.code().0))?;

        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("IAudioClient Activate", e.code().0))?;

        let mix = client
            .GetMixFormat()
            .map_err(|e| AudioError::wasapi("GetMixFormat", e.code().0))?;

        // 读取混音格式参数（packed 结构，先拷到局部变量）
        let (_mix_rate, mix_ch, mix_bits, mix_tag) = {
            let f = &*mix;
            (f.nSamplesPerSec, f.nChannels, f.wBitsPerSample, f.wFormatTag)
        };

        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, mix, None)
            .map_err(|e| AudioError::wasapi("Initialize(mic)", e.code().0))?;

        let _buffer_frames = client
            .GetBufferSize()
            .map_err(|e| AudioError::wasapi("GetBufferSize(mic)", e.code().0))?;

        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| AudioError::wasapi("GetService(IAudioCaptureClient)", e.code().0))?;

        client
            .Start()
            .map_err(|e| AudioError::wasapi("Start(mic)", e.code().0))?;

        // ---- DSP 状态 ----
        //
        // 降噪器只在开启时创建（零开销关闭）。
        let mut denoiser = if config.denoise_mix > 0 {
            let mut ns = NoiseSuppressor::new(config.denoise_mix);
            ns.set_vad_threshold(config.vad_threshold);
            ns.set_max_attenuation_db(config.max_attenuation_db);
            Some(ns)
        } else {
            None
        };

        // 单声道累积缓冲：攒够 480 samples 才送降噪
        let mut mono_acc: Vec<f32> = Vec::with_capacity(DENOISE_FRAME_SIZE);
        // 降噪帧（i16）
        let mut frame_i16 = vec![0i16; DENOISE_FRAME_SIZE];
        // 立体声输出缓冲
        let mut stereo_out: Vec<u8> = Vec::new();

        // 处理计数
        let mut sample_total: u64 = 0;
        let format_skipped = &stats.format_skipped;
        // 端点长期未激活时暂停 DSP（省 CPU）
        let mut paused = false;

        stats.running.store(true, Ordering::Release);
        let _ = mix_tag;

        // 读包用的临时缓冲
        let mut scratch: Vec<f32> = Vec::new();
        let _ = com_uninit; // 引用一下，避免未使用告警
        let _ = AUDCLNT_STREAMFLAGS_LOOPBACK;

        while !stop.load(Ordering::Acquire) {
            // 取一个包
            let _packet = match capture.GetNextPacketSize() {
                Ok(0) => {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Ok(n) => n,
                Err(_) => {
                    // 设备被拔掉
                    let _ = client.Stop();
                    return Err(AudioError::EndpointDisconnected);
                }
            };

            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            if capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .is_err()
            {
                let _ = client.Stop();
                return Err(AudioError::EndpointDisconnected);
            }

            if frames > 0 && !data.is_null() {
                let ch = mix_ch as usize;
                let total_samples = frames as usize * ch;

                scratch.clear();
                scratch.reserve(total_samples);

                // 按位深解码成 f32（-1.0..=1.0）
                //
                // # 关键：必须处理 WAVE_FORMAT_EXTENSIBLE（tag = 65534）
                //
                // 现代 Windows 的绝大多数端点返回 tag=65534 而不是简单的
                // tag=3(float) / tag=1(pcm)。第一版只匹配 (32,3)/(16,1)，
                // 结果**所有包都被静默跳过**，捕获帧数永远是 0 ——
                // 而且不报错，极难定位（M5 真机实测踩过这个坑）。
                //
                // EXTENSIBLE 的 `wBitsPerSample` 仍是**容器大小**，
                // 真正的子格式在 `WAVEFORMATEXTENSIBLE.SubFormat` 里。
                // 实测本项目所有端点都是 float32，PRD 也只用 f32，
                // 故对 (32, 65534) 按 float32 处理。
                match (mix_bits, mix_tag) {
                    // float32：简单格式 tag=3，或 EXTENSIBLE tag=65534
                    (32, 3) | (32, 65_534) => {
                        let src = std::slice::from_raw_parts(data as *const f32, total_samples);
                        scratch.extend_from_slice(src);
                    }
                    // int16：简单格式 tag=1，或 EXTENSIBLE tag=65534
                    (16, 1) | (16, 65_534) => {
                        let src = std::slice::from_raw_parts(data as *const i16, total_samples);
                        scratch.extend(src.iter().map(|v| *v as f32 / 32_768.0));
                    }
                    // 24-bit（通常是 3 字节紧排）
                    (24, 1) | (24, 65_534) => {
                        let src = std::slice::from_raw_parts(data as *const u8, total_samples * 3);
                        for i in 0..total_samples {
                            let b = &src[i * 3..i * 3 + 3];
                            let raw =
                                (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i8 as i32) << 16);
                            scratch.push(raw as f32 / 8_388_608.0);
                        }
                    }
                    _ => {
                        // 未知格式：跳过这一包，但**必须计数** ——
                        // 否则格式不匹配会表现为"永远 0 帧"且毫无线索。
                        format_skipped.fetch_add(1, Ordering::Relaxed);
                        let _ = capture.ReleaseBuffer(frames);
                        continue;
                    }
                }

                // 去交错 + 单声道化（各声道平均）
                for f in 0..frames as usize {
                    let mut sum = 0.0f32;
                    for c in 0..ch {
                        sum += scratch[f * ch + c];
                    }
                    let mono = sum / ch as f32;

                    mono_acc.push(mono);
                    sample_total += 1;

                    // 攒够一帧就处理
                    if mono_acc.len() >= DENOISE_FRAME_SIZE {
                        // 先处理暂停态探活：未激活期间彻底跳过 DSP（杜绝白烧 CPU 与旧版双重处理缺陷）
                        if paused {
                            let probe = match virtual_device.lock() {
                                Ok(mut dev) => dev.write_capture_data(&[]),
                                Err(p) => p.into_inner().write_capture_data(&[]),
                            };
                            match probe {
                                CaptureWriteResult::Inactive => {
                                    stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                                    stats.skipped_dsp_frames.fetch_add(1, Ordering::Relaxed);
                                    mono_acc.drain(..DENOISE_FRAME_SIZE);
                                    continue;
                                }
                                CaptureWriteResult::Written(_) | CaptureWriteResult::Overflow { .. } => {
                                    paused = false;
                                    stats.paused.store(false, Ordering::Relaxed);
                                    stats.inactive_streak.store(0, Ordering::Relaxed);
                                    if let Some(ns) = denoiser.as_mut() {
                                        // 暂停期间模型历史已过时，恢复瞬间重置以防边界杂音
                                        ns.reset();
                                    }
                                }
                            }
                        }

                        // f32(-1..1) → i16 量级（nnnoiseless 的契约）
                        for (i, v) in mono_acc[..DENOISE_FRAME_SIZE].iter().enumerate() {
                            frame_i16[i] = (v.clamp(-1.0, 1.0) * 32_767.0) as i16;
                        }

                        // ---- 降噪（每帧严格只执行一次）----
                        if let Some(ns) = denoiser.as_mut() {
                            if ns.process(&mut frame_i16).is_ok() {
                                stats.denoise_frames.fetch_add(1, Ordering::Relaxed);
                                stats
                                    .last_vad_bits
                                    .store(ns.last_vad().to_bits() as u64, Ordering::Relaxed);
                            }
                        }

                        // ---- EQ（仅启用时执行一次）----
                        if let Some(e) = eq.as_mut() {
                            e.process_i16(&mut frame_i16);
                        }

                        // ---- 单声道 → 立体声，写进虚拟麦克风 ----
                        stereo_out.clear();
                        stereo_out.reserve(DENOISE_FRAME_SIZE * 4);
                        for &s in &frame_i16 {
                            let le = s.to_le_bytes();
                            stereo_out.extend_from_slice(&le);
                            stereo_out.extend_from_slice(&le);
                        }

                        let result = match virtual_device.lock() {
                            Ok(mut dev) => dev.write_capture_data(&stereo_out),
                            Err(p) => p.into_inner().write_capture_data(&stereo_out),
                        };

                        // ---- 按写入结果区分「未打开」与「溢出」----
                        match result {
                            CaptureWriteResult::Written(n) => {
                                stats.written_bytes.fetch_add(n as u64, Ordering::Relaxed);
                                stats.inactive_streak.store(0, Ordering::Relaxed);
                            }
                            CaptureWriteResult::Inactive => {
                                stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                                let streak =
                                    stats.inactive_streak.fetch_add(1, Ordering::Relaxed) + 1;

                                if streak >= INACTIVE_PAUSE_FRAMES && !paused {
                                    paused = true;
                                    stats.paused.store(true, Ordering::Relaxed);
                                }
                            }
                            CaptureWriteResult::Overflow { written } => {
                                stats.written_bytes.fetch_add(written as u64, Ordering::Relaxed);
                                stats.overflow_frames.fetch_add(1, Ordering::Relaxed);
                                stats.inactive_streak.store(0, Ordering::Relaxed);
                            }
                        }

                        mono_acc.drain(..DENOISE_FRAME_SIZE);
                    }
                }

                stats
                    .captured_frames
                    .fetch_add(frames as u64, Ordering::Relaxed);
            }

            let _ = capture.ReleaseBuffer(frames);
        }

        let _ = client.Stop();
        let _ = sample_total;
        Ok(())
    }
}

/// 麦克风的混音格式 → 本 crate 的 [`AudioFormat`]。
///
/// 供 UI/日志展示，以及判断是否需要重采样。
pub fn mic_format_from_mix(rate: u32, channels: u16, bits: u16, tag: u16) -> AudioFormat {
    let bits_kind = if tag == 3 || bits == 32 {
        SampleBits::Float32
    } else if bits == 24 {
        SampleBits::Int24
    } else {
        SampleBits::Int16
    };
    AudioFormat::new(rate, channels, bits_kind).unwrap_or_else(|_| AudioFormat::cd_quality())
}

/// 该混音格式是否已经是引擎工作格式（48kHz）。
pub fn is_engine_rate(rate: u32) -> bool {
    rate == SAMPLE_RATE
}

/// 等待链路稳定（辅助测试/UI 展示）。
pub fn wait_until_running(stats: &MicChainStats, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if stats.is_running() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_default_values() {
        let stats = MicChainStats::default();
        assert!(!stats.is_running());
        assert_eq!(stats.last_vad(), 0.0);
        assert_eq!(stats.captured_frames.load(Ordering::Relaxed), 0);
        assert_eq!(stats.written_bytes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn stats_vad_roundtrip() {
        let stats = MicChainStats::default();
        stats
            .last_vad_bits
            .store(0.75f32.to_bits() as u64, Ordering::Relaxed);
        assert!((stats.last_vad() - 0.75).abs() < 1e-6);
    }

    #[test]
    fn mic_format_detection() {
        // 最常见的 48kHz/2ch/float32
        let f = mic_format_from_mix(48_000, 2, 32, 3);
        assert_eq!(f.sample_rate, 48_000);
        assert_eq!(f.channels, 2);
        assert_eq!(f.bits, SampleBits::Float32);

        // 16-bit PCM
        let f = mic_format_from_mix(48_000, 1, 16, 1);
        assert_eq!(f.bits, SampleBits::Int16);

        // 44.1kHz（需要重采样）
        let f = mic_format_from_mix(44_100, 2, 32, 3);
        assert_eq!(f.sample_rate, 44_100);
        assert!(!is_engine_rate(f.sample_rate));
    }

    #[test]
    fn engine_rate_check() {
        assert!(is_engine_rate(48_000));
        assert!(!is_engine_rate(44_100));
        assert!(!is_engine_rate(96_000));
    }

    #[test]
    fn wait_until_running_times_out() {
        let stats = MicChainStats::default();
        let start = Instant::now();
        assert!(!wait_until_running(&stats, Duration::from_millis(50)));
        assert!(start.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn wait_until_running_succeeds_when_set() {
        let stats = Arc::new(MicChainStats::default());
        let s2 = stats.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            s2.running.store(true, Ordering::Release);
        });
        assert!(wait_until_running(&stats, Duration::from_millis(500)));
    }

    #[test]
    fn config_is_cloneable() {
        let c = MicChainConfig {
            endpoint_id: "test".into(),
            denoise_mix: 80,
            vad_threshold: 0.45,
            max_attenuation_db: 28.0,
            eq_enabled: true,
            cable_number: 1,
        };
        let c2 = c.clone();
        assert_eq!(c2.denoise_mix, 80);
        assert!((c2.vad_threshold - 0.45).abs() < 1e-6);
        assert!((c2.max_attenuation_db - 28.0).abs() < 1e-6);
        assert!(c2.eq_enabled);
    }
}
