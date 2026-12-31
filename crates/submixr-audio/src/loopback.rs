//! 进程级环回（Process Loopback）与物理设备环回（Device Loopback）音频捕获。
//!
//! 为“内部锁死指定物理输出设备、拒绝系统默认端点重定向”的应用提供拷贝镜像通路：
//! - Windows 11 / Server 2022（Build >= 20348）：优先使用 `ActivateAudioInterfaceAsync`
//!   配合 `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` 按进程树精准抓流；
//! - Windows 10（Build < 20348）或进程树激活失败时：自动降级为目标物理渲染端点的
//!   WASAPI `AUDCLNT_STREAMFLAGS_LOOPBACK` 环回抓流。

use std::mem::{size_of, ManuallyDrop};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::core::{implement, Interface, HRESULT, HSTRING};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IAgileObject, IAgileObject_Impl, BLOB, CLSCTX_ALL,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

use crate::endpoint::com::{null_pcwstr, ComGuard, EventGuard, MixFormatGuard};
use crate::endpoint::waveformat::{build_waveformat, waveformat_to_audio_format};
use crate::format::{AudioFormat, SampleBits};
use crate::{AudioError, CHANNELS, SAMPLE_RATE};

/// Windows 10 Server 2022 / Windows 11 起原生支持进程级音频环回（Process Loopback）。
pub const MIN_PROCESS_LOOPBACK_BUILD: u32 = 20_348;

/// 环回捕获输入源描述符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopbackSource {
    /// 按进程 ID 捕获整个目标进程树音频（仅 Win11 Build >= 20348 原生支持）。
    ProcessTree {
        /// 目标进程 PID。
        pid: u32,
    },
    /// 捕获指定物理渲染端点的混合输出（兼容 Win10 1809+）。
    RenderEndpoint {
        /// WASAPI 渲染端点 ID。
        endpoint_id: String,
    },
}

/// 运行时实际激活成功的环回后端类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveLoopbackKind {
    /// 进程级精准环回捕获（`VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`）。
    ProcessLoopback,
    /// 物理设备级环回捕获（`AUDCLNT_STREAMFLAGS_LOOPBACK`）。
    DeviceLoopback,
}

impl ActiveLoopbackKind {
    /// 返回稳定机器可读标识符。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProcessLoopback => "process_loopback",
            Self::DeviceLoopback => "device_loopback",
        }
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct ActivateCompletion {
    signal: Arc<(Mutex<bool>, Condvar)>,
}

impl IAgileObject_Impl for ActivateCompletion_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivateCompletion_Impl {
    fn ActivateCompleted(
        &self,
        _activateoperation: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let mut done = self.signal.0.lock().unwrap_or_else(|p| p.into_inner());
        *done = true;
        self.signal.1.notify_all();
        Ok(())
    }
}

/// 通过 `ActivateAudioInterfaceAsync` 激活目标进程树环回 `IAudioClient`。
unsafe fn activate_process_loopback_client(
    pid: u32,
) -> Result<(IAudioClient, AudioFormat, Option<EventGuard>), AudioError> {
    if pid == 0 {
        return Err(AudioError::InvalidState("目标 PID 为 0，无法激活进程环回"));
    }

    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    // 使用 ManuallyDrop 包装指向栈上 `params` 的 `PROPVARIANT`，防止析构调用 CoTaskMemFree。
    let prop = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&raw mut params).cast::<u8>(),
                    },
                },
            }),
        },
    });

    let signal = Arc::new((Mutex::new(false), Condvar::new()));
    let handler: IActivateAudioInterfaceCompletionHandler = ActivateCompletion {
        signal: Arc::clone(&signal),
    }
    .into();

    // SAFETY: `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` 为静态宽串常量，`prop` 在异步激活完成等待期间持续有效。
    let op = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*prop),
            &handler,
        )
    }
    .map_err(|e| AudioError::wasapi("ActivateAudioInterfaceAsync(ProcessLoopback)", e.code().0))?;

    {
        let guard = signal.0.lock().unwrap_or_else(|p| p.into_inner());
        let (done, _) = signal
            .1
            .wait_timeout_while(guard, Duration::from_secs(3), |ready| !*ready)
            .unwrap_or_else(|p| p.into_inner());
        if !*done {
            return Err(AudioError::InvalidState("进程环回异步激活超时"));
        }
    }

    let mut hr = HRESULT(0);
    let mut iface = None;
    // SAFETY: `op` 已就绪，读取激活结果的 HRESULT 与 IAudioClient 接口。
    unsafe {
        op.GetActivateResult(&mut hr, &mut iface).map_err(|e| {
            AudioError::wasapi("GetActivateResult(ProcessLoopback)", e.code().0)
        })?;
    }
    if hr.is_err() {
        return Err(AudioError::wasapi(
            "ActivateAudioInterfaceAsync result",
            hr.0,
        ));
    }
    let unknown = iface.ok_or(AudioError::InvalidState("进程环回未返回有效接口"))?;
    let client: IAudioClient = unknown
        .cast()
        .map_err(|e| AudioError::wasapi("Cast IAudioClient(ProcessLoopback)", e.code().0))?;

    let stream_fmt = AudioFormat::float32_stereo();
    let wfx = build_waveformat(stream_fmt);
    const CAPTURE_BUFFER_HNS: i64 = 200_000; // 20ms

    // SAFETY: 进程环回要求使用 `AUDCLNT_STREAMFLAGS_LOOPBACK` 并指定目标格式初始化。
    unsafe {
        let mut event_guard = None;
        let ev_try = client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                CAPTURE_BUFFER_HNS,
                0,
                &wfx,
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
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    CAPTURE_BUFFER_HNS,
                    0,
                    &wfx,
                    None,
                )
                .map_err(|e| AudioError::wasapi("IAudioClient::Initialize(ProcessLoopback)", e.code().0))?;
            event_guard = None;
        }
        Ok((client, stream_fmt, event_guard))
    }
}

/// 打开指定物理渲染端点的 WASAPI 环回 `IAudioClient`（兼容 Win10 1809+）。
unsafe fn activate_device_loopback_client(
    endpoint_id: &str,
) -> Result<(IAudioClient, AudioFormat, Option<EventGuard>), AudioError> {
    if endpoint_id.trim().is_empty() {
        return Err(AudioError::EndpointNotFound("环回目标端点为空".into()));
    }

    // SAFETY: 本函数仅在抓流线程内部初始化与访问 COM 接口。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::wasapi("CoCreateInstance(Loopback)", e.code().0))?;
        let device: IMMDevice = enumerator
            .GetDevice(&HSTRING::from(endpoint_id))
            .map_err(|e| AudioError::wasapi("GetDevice(Loopback)", e.code().0))?;

        let mut client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("Activate(Loopback)", e.code().0))?;

        let mix = client
            .GetMixFormat()
            .map_err(|e| AudioError::wasapi("GetMixFormat(Loopback)", e.code().0))?;
        let _mix_guard = MixFormatGuard(mix);
        let native_fmt = waveformat_to_audio_format(mix as *const WAVEFORMATEX)?;

        let desired_fmt = AudioFormat::float32_stereo();
        let need_autoconvert = native_fmt != desired_fmt;
        let requested_wfx = build_waveformat(desired_fmt);
        let base_flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | if need_autoconvert {
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            } else {
                0
            };

        const CAPTURE_BUFFER_HNS: i64 = 200_000;
        let mut event_guard: Option<EventGuard> = None;
        let fmt_ptr: *const WAVEFORMATEX = if need_autoconvert {
            &requested_wfx
        } else {
            mix as *const WAVEFORMATEX
        };

        if client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                base_flags | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                CAPTURE_BUFFER_HNS,
                0,
                fmt_ptr,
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
            })
            .is_ok()
        {
            return Ok((client, desired_fmt, event_guard));
        }

        // 部分驱动在 LOOPBACK 模式下拒绝 EVENTCALLBACK 或 AUTOCONVERTPCM，依次退避重试
        client = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("Re-Activate(Loopback)", e.code().0))?;
        if client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                base_flags,
                CAPTURE_BUFFER_HNS,
                0,
                fmt_ptr,
                None,
            )
            .is_ok()
        {
            return Ok((client, desired_fmt, None));
        }

        client = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("Re-ActivateNative(Loopback)", e.code().0))?;
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                CAPTURE_BUFFER_HNS,
                0,
                mix as *const WAVEFORMATEX,
                None,
            )
            .map_err(|e| AudioError::wasapi("InitializeNative(Loopback)", e.code().0))?;

        Ok((client, native_fmt, None))
    }
}

/// 将任意支持的 WASAPI 捕获格式（Int16 / Int24 / Float32，任意声道与采样率）解码为 48kHz/2ch/f32。
pub(crate) fn decode_captured_to_stereo_48k(
    raw: &[u8],
    frames: usize,
    src_fmt: AudioFormat,
    stereo_scratch: &mut Vec<f32>,
    out_48k: &mut Vec<f32>,
) {
    out_48k.clear();
    if frames == 0 || src_fmt.channels == 0 {
        return;
    }

    let ch = src_fmt.channels as usize;
    let bps = src_fmt.bits.bytes();
    let needed_bytes = frames.saturating_mul(ch).saturating_mul(bps);
    if raw.len() < needed_bytes {
        return;
    }

    // 进程环回和设备环回均优先请求此格式。保留有限超幅值，限幅仍由下游混音负责。
    if src_fmt == AudioFormat::float32_stereo() {
        let (samples, _) = raw[..needed_bytes].as_chunks::<4>();
        out_48k.extend(samples.iter().map(|&bytes| {
            let sample = f32::from_le_bytes(bytes);
            if sample.is_finite() {
                sample
            } else {
                0.0
            }
        }));
        return;
    }

    // 只有重采样需要同时保留输入和输出，同采样率的其他格式可直接解码到输出。
    let stereo = if src_fmt.sample_rate == SAMPLE_RATE {
        &mut *out_48k
    } else {
        stereo_scratch.clear();
        &mut *stereo_scratch
    };
    stereo.reserve(frames * CHANNELS as usize);

    for f in 0..frames {
        let frame_off = f * ch * bps;
        let read_sample = |c: usize| -> f32 {
            let off = frame_off + c * bps;
            match src_fmt.bits {
                SampleBits::Float32 => f32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]),
                SampleBits::Int16 => i16::from_le_bytes([raw[off], raw[off + 1]]) as f32 / 32_768.0,
                SampleBits::Int24 => {
                    let v = ((raw[off + 2] as i8 as i32) << 16)
                        | ((raw[off + 1] as i32) << 8)
                        | (raw[off] as i32);
                    v as f32 / 8_388_608.0
                }
            }
        };

        let l = read_sample(0);
        let r = if ch >= 2 { read_sample(1) } else { l };
        stereo.push(if l.is_finite() { l } else { 0.0 });
        stereo.push(if r.is_finite() { r } else { 0.0 });
    }

    if src_fmt.sample_rate == SAMPLE_RATE {
        return;
    }

    // 异采样率设备环回降级分支：线性插值重采样至 48kHz
    let ratio = SAMPLE_RATE as f64 / src_fmt.sample_rate as f64;
    let out_frames = ((frames as f64) * ratio).round().max(1.0) as usize;
    out_48k.reserve(out_frames * CHANNELS as usize);
    let max_in = frames.saturating_sub(1);
    for o in 0..out_frames {
        let pos = (o as f64 / ratio).min(max_in as f64);
        let i0 = (pos.floor() as usize).min(max_in);
        let i1 = (i0 + 1).min(max_in);
        let frac = (pos - i0 as f64) as f32;
        let b0 = i0 * 2;
        let b1 = i1 * 2;
        let l = stereo_scratch[b0] + (stereo_scratch[b1] - stereo_scratch[b0]) * frac;
        let r = stereo_scratch[b0 + 1] + (stereo_scratch[b1 + 1] - stereo_scratch[b0 + 1]) * frac;
        out_48k.push(l);
        out_48k.push(r);
    }
}

/// 在当前线程运行环回捕获循环，将音频统一解码为 `48kHz / 2ch / f32` 后回调 `on_pcm_f32`。
///
/// 若 `source` 为 `ProcessTree` 且激活失败，若提供 `fallback_endpoint_id` 则自动降级到设备环回。
pub fn run_loopback_capture_loop<S, F>(
    source: &LoopbackSource,
    fallback_endpoint_id: Option<&str>,
    stop: Arc<AtomicBool>,
    mut on_started: S,
    mut on_pcm_f32: F,
) -> Result<(), AudioError>
where
    S: FnMut(ActiveLoopbackKind, AudioFormat),
    F: FnMut(&[f32]),
{
    let _com = ComGuard::enter()?;

    // SAFETY: 所有 COM 接口在本线程创建、运行并于返回前释放。
    unsafe {
        let (client, active_kind, stream_fmt, event_guard) = match source {
            LoopbackSource::ProcessTree { pid } => match activate_process_loopback_client(*pid) {
                Ok((c, fmt, ev)) => (c, ActiveLoopbackKind::ProcessLoopback, fmt, ev),
                Err(proc_err) => {
                    if let Some(ep) = fallback_endpoint_id.filter(|s| !s.trim().is_empty()) {
                        let (c, fmt, ev) = activate_device_loopback_client(ep)?;
                        (c, ActiveLoopbackKind::DeviceLoopback, fmt, ev)
                    } else {
                        return Err(proc_err);
                    }
                }
            },
            LoopbackSource::RenderEndpoint { endpoint_id } => {
                let (c, fmt, ev) = activate_device_loopback_client(endpoint_id)?;
                (c, ActiveLoopbackKind::DeviceLoopback, fmt, ev)
            }
        };

        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| AudioError::wasapi("GetService(IAudioCaptureClient)", e.code().0))?;

        client
            .Start()
            .map_err(|e| AudioError::wasapi("Start(Loopback)", e.code().0))?;

        on_started(active_kind, stream_fmt);

        let frame_bytes = stream_fmt.frame_bytes().max(1);
        let silence_48k_samples = (SAMPLE_RATE as usize / 100) * CHANNELS as usize;
        let mut stereo_scratch = if stream_fmt.sample_rate == SAMPLE_RATE {
            Vec::new()
        } else {
            Vec::with_capacity(silence_48k_samples * 2)
        };
        let mut out_48k: Vec<f32> = Vec::with_capacity(silence_48k_samples * 2);
        // 连续静默帧计数：排空约 250ms 延迟线尾音后直接短路跳过下游全零 DSP、加锁与重采样
        const SILENT_TAIL_FLUSH_FRAMES: usize = SAMPLE_RATE as usize / 4;
        let mut silent_frames_emitted: usize = 0;

        while !stop.load(Ordering::Acquire) {
            let mut pkt_frames = match capture.GetNextPacketSize() {
                Ok(n) => n,
                Err(_) => {
                    let _ = client.Stop();
                    return Err(AudioError::EndpointDisconnected);
                }
            };

            if pkt_frames == 0 {
                if let Some(ref ev) = event_guard {
                    let wait = WaitForSingleObject(ev.0, 20);
                    if wait != WAIT_OBJECT_0 && stop.load(Ordering::Acquire) {
                        break;
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(3));
                }
                continue;
            }

            while pkt_frames > 0 && !stop.load(Ordering::Acquire) {
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                if capture
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    let _ = client.Stop();
                    return Err(AudioError::EndpointDisconnected);
                }

                // 复用自有缓冲。静默尾音结束或空包时必须清空，避免重复投递上一包。
                out_48k.clear();
                if num_frames > 0 {
                    let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
                    if is_silent || data_ptr.is_null() {
                        let out_frames = if stream_fmt.sample_rate == SAMPLE_RATE {
                            num_frames as usize
                        } else {
                            ((num_frames as f64 * SAMPLE_RATE as f64
                                / stream_fmt.sample_rate as f64)
                                .round() as usize)
                                .max(1)
                        };
                        if silent_frames_emitted < SILENT_TAIL_FLUSH_FRAMES {
                            silent_frames_emitted = silent_frames_emitted.saturating_add(out_frames);
                            out_48k.resize(out_frames * CHANNELS as usize, 0.0);
                        }
                    } else {
                        silent_frames_emitted = 0;
                        let byte_len = num_frames as usize * frame_bytes;
                        let slice = std::slice::from_raw_parts(data_ptr, byte_len);
                        decode_captured_to_stereo_48k(
                            slice,
                            num_frames as usize,
                            stream_fmt,
                            &mut stereo_scratch,
                            &mut out_48k,
                        );
                    }
                }

                if capture.ReleaseBuffer(num_frames).is_err() {
                    let _ = client.Stop();
                    return Err(AudioError::EndpointDisconnected);
                }
                // 下游可能等待分支锁并为多个设备重采样，不能在此期间占用采集包。
                if !out_48k.is_empty() {
                    on_pcm_f32(&out_48k);
                }

                pkt_frames = match capture.GetNextPacketSize() {
                    Ok(n) => n,
                    Err(_) => {
                        let _ = client.Stop();
                        return Err(AudioError::EndpointDisconnected);
                    }
                };
            }
        }

        let _ = client.Stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_process_loopback_build_matches_windows_sdk() {
        assert_eq!(MIN_PROCESS_LOOPBACK_BUILD, 20_348);
        assert_eq!(ActiveLoopbackKind::ProcessLoopback.as_str(), "process_loopback");
        assert_eq!(ActiveLoopbackKind::DeviceLoopback.as_str(), "device_loopback");
    }

    #[test]
    fn decode_stereo_48k_preserves_finite_bits_without_scratch() {
        let fmt = AudioFormat::float32_stereo();
        let mut samples = vec![
            -0.0,
            0.0,
            f32::from_bits(1),
            f32::MAX,
            -2.5,
            1.75,
            f32::NAN,
            f32::from_bits(0xff80_0001),
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        samples.extend((0..4096u32).map(|i| f32::from_bits(i.wrapping_mul(0x9e37_79b9))));
        let raw: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut scratch = Vec::new();
        let mut out = Vec::with_capacity(samples.len());
        for frames in [samples.len() / 2, 480, 1, 7, 0] {
            decode_captured_to_stereo_48k(&raw, frames, fmt, &mut scratch, &mut out);
            assert_eq!(out.len(), frames * 2);
            for (actual, original) in out.iter().zip(&samples) {
                let expected = if original.is_finite() {
                    original.to_bits()
                } else {
                    0
                };
                assert_eq!(actual.to_bits(), expected);
            }
        }
        out.push(1.0);
        decode_captured_to_stereo_48k(&raw[..7], 1, fmt, &mut scratch, &mut out);
        assert!(out.is_empty(), "短包不能重复投递旧样本");
        assert_eq!(scratch.capacity(), 0, "同采样率解码无需中间缓冲");
    }

    #[test]
    fn decode_int16_mono_48k_duplicates_to_stereo_f32() {
        let fmt = AudioFormat::new(48_000, 1, SampleBits::Int16).unwrap();
        let raw_samples = [16_384i16, -16_384i16];
        let raw: Vec<u8> = raw_samples
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let mut scratch = Vec::new();
        let mut out = Vec::new();
        decode_captured_to_stereo_48k(&raw, 2, fmt, &mut scratch, &mut out);
        assert_eq!(scratch.capacity(), 0);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[1] - 0.5).abs() < 1e-4);
        assert!((out[2] + 0.5).abs() < 1e-4);
        assert!((out[3] + 0.5).abs() < 1e-4);
    }

    #[test]
    fn decode_float32_44100_resamples_to_48k_frame_count() {
        let fmt = AudioFormat::new(44_100, 2, SampleBits::Float32).unwrap();
        let frames = 441usize;
        let mut raw = Vec::with_capacity(frames * 8);
        for i in 0..frames {
            let v = (i as f32 / frames as f32).clamp(-1.0, 1.0);
            raw.extend_from_slice(&v.to_le_bytes());
            raw.extend_from_slice(&(-v).to_le_bytes());
        }
        let mut scratch = Vec::new();
        let mut out = Vec::new();
        decode_captured_to_stereo_48k(&raw, frames, fmt, &mut scratch, &mut out);
        assert_eq!(out.len(), 480 * 2);
        assert!((out[0] - 0.0).abs() < 1e-4);
        assert!((out[out.len() - 2] - out[out.len() - 4]).abs() < 0.05);
    }
}
