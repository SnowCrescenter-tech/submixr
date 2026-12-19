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
//! 重采样到 48kHz（非 48kHz 设备用 rubato，在归还采集包后处理）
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

use crate::endpoint::com::{null_pcwstr, EventGuard};
use crate::endpoint::{waveformat_to_audio_format, ComGuard, MixFormatGuard};
use crate::{lock_unpoison, AudioError, AudioFormat, SampleBits};

mod frames;
use frames::MicFrames;

/// 连续多少帧 Inactive 后暂停 DSP。
///
/// 100 帧 = 1 秒（每帧 10ms）。用 1 秒而不是立刻暂停，
/// 是为了避免主机的 SET_INTERFACE 抖动导致反复暂停/恢复
/// （每次恢复都要 reset 降噪器，有状态断点）。
pub const INACTIVE_PAUSE_FRAMES: u64 = 100;

/// 麦克风链路的运行时统计（全原子，实时线程可无锁更新）。
#[derive(Debug, Default)]
pub struct MicChainStats {
    /// 从物理麦克风捕获的原始帧数，按设备原生采样率统计。
    pub captured_frames: AtomicU64,
    /// 写入虚拟麦克风的字节数。
    pub written_bytes: AtomicU64,
    /// 完整处理并处理的降噪帧数。
    pub denoise_frames: AtomicU64,
    /// 因虚拟麦克风未激活而丢弃的帧数。
    pub dropped_frames: AtomicU64,
    /// 最近一次语音活动概率（f32 bits）。
    pub last_vad_bits: AtomicU64,
    /// 因格式不支持而跳过的包数。保留兼容旧调用方，现于开流前拒绝无效格式，故不再跳包。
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
    let _com = ComGuard::enter()?;
    let result = unsafe { capture_loop(&config, &virtual_device, &stop, &stats, &mut eq) };
    stats.paused.store(false, Ordering::Relaxed);
    stats.running.store(false, Ordering::Release);
    result
}

fn encode_stereo(mono: &[i16], stereo: &mut [u8]) {
    for (&sample, pair) in mono.iter().zip(stereo.chunks_exact_mut(4)) {
        let [lo, hi] = sample.to_le_bytes();
        pair.copy_from_slice(&[lo, hi, lo, hi]);
    }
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
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Media::Audio::{
        IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    // SAFETY: 本函数体内所有 COM 调用都在同一线程完成，接口不跨线程移动。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::wasapi("CoCreateInstance", e.code().0))?;

        let device: IMMDevice = enumerator
            .GetDevice(&HSTRING::from(config.endpoint_id.as_str()))
            .map_err(|e| AudioError::wasapi("GetDevice(mic)", e.code().0))?;

        let mut client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("IAudioClient Activate", e.code().0))?;

        // 获取并校验原生混音格式，使用完立即释放 GetMixFormat 分配的 COM 内存；
        // 优先启用 EVENTCALLBACK 事件驱动唤醒，驱动不支持时重激活回退普通共享模式。
        let mut event_guard: Option<EventGuard> = None;
        let (native, mix_container_bits) = {
            let mix = client
                .GetMixFormat()
                .map_err(|e| AudioError::wasapi("GetMixFormat", e.code().0))?;
            let _mix_guard = MixFormatGuard(mix);
            let parsed = waveformat_to_audio_format(mix.cast_const())?;
            let container_bits = (*mix).wBitsPerSample;
            if usize::from((*mix).nBlockAlign)
                != usize::from(parsed.channels) * usize::from(container_bits / 8)
            {
                return Err(AudioError::InvalidFormat("麦克风混音格式帧长不匹配".into()));
            }

            let ev_try = client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    0,
                    0,
                    mix,
                    None,
                )
                .and_then(|()| {
                    let ev = CreateEventW(None, false, false, null_pcwstr())?;
                    if let Err(e) = client.SetEventHandle(ev) {
                        let _ = CloseHandle(ev);
                        return Err(e);
                    }
                    event_guard = Some(EventGuard(ev));
                    Ok(())
                });

            if ev_try.is_err() {
                client = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| AudioError::wasapi("IAudioClient Re-Activate(mic)", e.code().0))?;
                client
                    .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, mix, None)
                    .map_err(|e| AudioError::wasapi("Initialize(mic)", e.code().0))?;
            }
            (parsed, container_bits)
        };

        let buffer_frames = client
            .GetBufferSize()
            .map_err(|e| AudioError::wasapi("GetBufferSize(mic)", e.code().0))?;

        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| AudioError::wasapi("GetService(IAudioCaptureClient)", e.code().0))?;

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

        let ch = usize::from(native.channels);
        let mut mic_frames = MicFrames::new(native.sample_rate)?;
        let mut scratch: Vec<f32> = Vec::with_capacity(buffer_frames as usize * ch);
        // 降噪帧（i16）
        let mut frame_i16 = vec![0i16; DENOISE_FRAME_SIZE];
        // 立体声输出缓冲
        let mut stereo_out = [0u8; DENOISE_FRAME_SIZE * 4];

        // 端点长期未激活时暂停物理麦捕获与 DSP（省 CPU）
        let mut paused = false;
        let capture_wake = lock_unpoison(virtual_device).capture_wake_handle();

        // 初始化滤波器和缓冲可能耗时，完成后再启动采集时钟。
        client
            .Start()
            .map_err(|e| AudioError::wasapi("Start(mic)", e.code().0))?;
        stats.running.store(true, Ordering::Release);

        while !stop.load(Ordering::Acquire) {
            if paused {
                // 与 SET_INTERFACE 按相同顺序取锁，避免检查后、等待前丢失首次激活通知。
                let device_guard = lock_unpoison(virtual_device);
                if device_guard.capture_active() {
                    drop(device_guard);
                    if client.Start().is_err() {
                        return Err(AudioError::EndpointDisconnected);
                    }
                    paused = false;
                    stats.paused.store(false, Ordering::Relaxed);
                    stats.inactive_streak.store(0, Ordering::Relaxed);
                    if let Some(ns) = denoiser.as_mut() {
                        // 暂停期间模型历史已过时，恢复瞬间重置以防边界杂音
                        ns.reset();
                    }
                    if let Some(e) = eq.as_mut() {
                        e.reset();
                    }
                } else {
                    stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                    stats.skipped_dsp_frames.fetch_add(1, Ordering::Relaxed);
                    // 真正 0 Hz 零轮询阻塞：仅在主机开启虚拟麦采集或 stop_mic 唤醒时退出等待
                    let g = lock_unpoison(&capture_wake.0);
                    drop(device_guard);
                    if !stop.load(Ordering::Acquire) {
                        drop(capture_wake.1.wait(g).unwrap_or_else(|p| p.into_inner()));
                    }
                    continue;
                }
            }

            // 取一个包
            let _packet = match capture.GetNextPacketSize() {
                Ok(0) => {
                    if let Some(ev) = event_guard.as_ref() {
                        let _ = WaitForSingleObject(ev.0, 50);
                    } else {
                        std::thread::sleep(Duration::from_millis(4));
                    }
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

            if frames == 0 {
                // AUDCLNT_S_BUFFER_EMPTY 没有取得采集包，允许直接等待下一包。
                continue;
            }
            let total_samples = frames as usize * ch;
            scratch.clear();
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                // 静音仍占用输入时钟，丢掉整包会让虚拟麦克风断供。
                scratch.resize(total_samples, 0.0);
            } else {
                // 通过 `waveformat_to_audio_format` 精确检查 EXTENSIBLE SubFormat，
                // 防止将 32-bit 整数 PCM 误当作 float32 产生爆音。
                match native.bits {
                    SampleBits::Float32 => {
                        let src = std::slice::from_raw_parts(data as *const f32, total_samples);
                        scratch.extend(src.iter().map(|&v| if v.is_finite() { v } else { 0.0 }));
                    }
                    SampleBits::Int16 => {
                        let src = std::slice::from_raw_parts(data as *const i16, total_samples);
                        scratch.extend(src.iter().map(|v| *v as f32 / 32_768.0));
                    }
                    SampleBits::Int24 if mix_container_bits == 32 => {
                        let src = std::slice::from_raw_parts(data as *const i32, total_samples);
                        scratch.extend(src.iter().map(|&v| v as f32 / 2_147_483_648.0));
                    }
                    SampleBits::Int24 => {
                        let src = std::slice::from_raw_parts(data as *const u8, total_samples * 3);
                        for i in 0..total_samples {
                            let b = &src[i * 3..i * 3 + 3];
                            let raw =
                                (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i8 as i32) << 16);
                            scratch.push(raw as f32 / 8_388_608.0);
                        }
                    }
                }
            }
            // 不让重采样、降噪及虚拟设备锁延长持包时间，暂停时也必须先归还再重置。
            capture
                .ReleaseBuffer(frames)
                .map_err(|e| AudioError::wasapi("ReleaseBuffer(mic)", e.code().0))?;
            stats
                .captured_frames
                .fetch_add(frames as u64, Ordering::Relaxed);

            for samples in scratch.chunks_exact(ch) {
                let mono = samples.iter().sum::<f32>() / ch as f32;
                if let Some(frame) = mic_frames.push(mono)? {
                    // f32(-1..1) → i16 量级（nnnoiseless 的契约）
                    for (i, v) in frame.iter().enumerate() {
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
                    encode_stereo(&frame_i16, &mut stereo_out);

                    let result = lock_unpoison(virtual_device).write_capture_data(&stereo_out);

                    // ---- 按写入结果区分「未打开」与「溢出」----
                    match result {
                        CaptureWriteResult::Written(n) => {
                            stats.written_bytes.fetch_add(n as u64, Ordering::Relaxed);
                            stats.inactive_streak.store(0, Ordering::Relaxed);
                        }
                        CaptureWriteResult::Inactive => {
                            stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                            let streak = stats.inactive_streak.fetch_add(1, Ordering::Relaxed) + 1;

                            if streak >= INACTIVE_PAUSE_FRAMES && !paused {
                                paused = true;
                                stats.paused.store(true, Ordering::Relaxed);
                                client
                                    .Stop()
                                    .map_err(|e| AudioError::wasapi("Stop(mic)", e.code().0))?;
                                client
                                    .Reset()
                                    .map_err(|e| AudioError::wasapi("Reset(mic)", e.code().0))?;
                                mic_frames.reset();
                                break;
                            }
                        }
                        CaptureWriteResult::Overflow { written } => {
                            stats
                                .written_bytes
                                .fetch_add(written as u64, Ordering::Relaxed);
                            stats.overflow_frames.fetch_add(1, Ordering::Relaxed);
                            stats.inactive_streak.store(0, Ordering::Relaxed);
                        }
                    }
                }
            }
        }

        let _ = client.Stop();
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
    fn one_minute_of_mic_packets_matches_virtual_capture_without_fill_or_overflow() {
        use submixr_virt::uac1::{AudioDirection, SetupPacket};

        for rate in [44_100, 48_000, 96_000] {
            let mut frames = MicFrames::new(rate).unwrap();
            let mut mic = Device::with_direction(1, 80, AudioDirection::Capture).unwrap();
            // 独立麦克风只有录音接口 1，依照主机枚举流程配置并激活。
            for (request_type, request, index) in [(0, 9, 0), (1, 11, 1)] {
                let setup = SetupPacket {
                    request_type,
                    request,
                    value: 1,
                    index,
                    length: 0,
                };
                assert_eq!(mic.handle_control(setup, &[]).1, 0);
            }
            assert!(mic.capture_active());
            let mut mono = [0i16; DENOISE_FRAME_SIZE];
            let mut stereo = [0u8; DENOISE_FRAME_SIZE * 4];
            let mut read = [0u8; DENOISE_FRAME_SIZE * 4];
            // 用模拟时钟推进，逐块比较读回的内容，不能只看会自动补零的 read_capture 返回值。
            for tick in 0..6_000 {
                let level = if tick % 2 == 0 { 0.3 } else { -0.6 };
                for _ in 0..rate / 100 {
                    if let Some(frame) = frames.push(level).unwrap() {
                        for (sample, &value) in mono.iter_mut().zip(frame) {
                            *sample = (value.clamp(-1.0, 1.0) * 32_767.0) as i16;
                        }
                        encode_stereo(&mono, &mut stereo);
                        assert_eq!(
                            mic.write_capture_data(&stereo),
                            CaptureWriteResult::Written(stereo.len())
                        );
                    }
                }
                assert_eq!(
                    mic.capture_buffered(),
                    read.len(),
                    "采样率 {rate}，第 {tick} 块"
                );
                assert_eq!(mic.read_capture(&mut read), read.len());
                assert_eq!(read, stereo);
                assert_eq!(mic.capture_buffered(), 0);
            }
        }
    }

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
