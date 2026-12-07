//! WASAPI 共享模式渲染线程主循环与事件/轮询退避策略。

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::format::AudioFormat;
use crate::AudioError;

use super::com::{null_pcwstr, ComGuard, EventGuard, MixFormatGuard, MmcssGuard};
use super::waveformat::{build_waveformat, waveformat_to_audio_format};

/// `AUDCLNT_BUFFERFLAGS_SILENT` 的数值。
/// `windows` crate 把它定义成 `AUDCLNT_BUFFERFLAGS` 的位标志，
/// `ReleaseBuffer` 要的是 `u32`，这里直接给出原始值以免多做一次转换。
/// 值来自 `audioclient.h`：`#define AUDCLNT_BUFFERFLAGS_SILENT 0x2`。
const SILENT_FLAG: u32 = 0x2;

/// 物理渲染线程初始化结果摘要（供上层记录诊断日志）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderInitInfo {
    /// 物理设备原生混音格式（`GetMixFormat()` 解析结果）。
    pub native_format: AudioFormat,
    /// 本渲染客户端实际打开的流格式。
    pub stream_format: AudioFormat,
    /// 是否由 WASAPI `AUTOCONVERTPCM` 进行采样率/声道/位深自动重采样。
    pub autoconvert: bool,
    /// 是否成功启用了 WASAPI 事件驱动唤醒（`EVENTCALLBACK`）。
    pub event_driven: bool,
    /// 驱动分配的实际缓冲总帧数（`GetBufferSize()`）。
    pub buffer_frames: u32,
}

/// WASAPI 单次渲染填充回调附带的硬件缓冲上下文。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderFillContext {
    /// 当前 WASAPI 硬件缓冲内尚未播完的排队帧数（`GetCurrentPadding()`）。
    pub padding_frames: u32,
    /// WASAPI 驱动缓冲总帧数（`GetBufferSize()`）。
    pub buffer_frames: u32,
    /// 本次 `GetBuffer` 提供的最大可写帧数（已限幅防单次抽干上游 `rtrb`）。
    pub request_frames: u32,
}

/// 纯逻辑计算单次向 WASAPI 请求的最大帧数，防止起播空缓冲时一口抽干上游 `rtrb`。
#[must_use]
pub(crate) fn compute_request_frames(
    buffer_frames: u32,
    avail_frames: u32,
    min_chunk_frames: u32,
) -> u32 {
    if avail_frames == 0 {
        return 0;
    }
    let cap = (buffer_frames / 2).max(min_chunk_frames).max(1);
    avail_frames.min(cap)
}

/// 在**当前线程**打开一个 WASAPI 渲染客户端，并喂数据回调。
///
/// # 为什么不放在 `PhysicalEndpoint` 上
///
/// `IAudioClient` 非 `Send`，只能在它所初始化的线程里使用。
/// 这个函数必须**在渲染线程内部调用**。
///
/// # 实时纪律
///
/// `fill` 回调**必须**快进快出：只做 `rtrb` 消费 + 内存拷贝。
/// 返回本次写入的字节数（必须是整帧字节数）。
pub fn run_render_thread<F>(
    endpoint_id: &str,
    format: AudioFormat,
    stop: Arc<std::sync::atomic::AtomicBool>,
    disconnected: Arc<std::sync::atomic::AtomicBool>,
    fill: F,
) -> Result<(), AudioError>
where
    F: FnMut(&mut [u8]) -> usize,
{
    run_render_thread_with_info(endpoint_id, format, stop, disconnected, |_| {}, fill)
}

/// 打开 WASAPI 渲染客户端并在客户端初始化后上报 [`RenderInitInfo`] 诊断摘要。
pub fn run_render_thread_with_info<F, O>(
    endpoint_id: &str,
    format: AudioFormat,
    stop: Arc<std::sync::atomic::AtomicBool>,
    disconnected: Arc<std::sync::atomic::AtomicBool>,
    on_init: O,
    mut fill: F,
) -> Result<(), AudioError>
where
    F: FnMut(&mut [u8]) -> usize,
    O: FnOnce(&RenderInitInfo),
{
    run_render_thread_with_context(
        endpoint_id,
        format,
        stop,
        disconnected,
        on_init,
        move |out, _| fill(out),
    )
}

/// 打开 WASAPI 渲染客户端，上报 [`RenderInitInfo`] 并向实时填充回调传递 [`RenderFillContext`]。
pub fn run_render_thread_with_context<F, O>(
    endpoint_id: &str,
    format: AudioFormat,
    stop: Arc<std::sync::atomic::AtomicBool>,
    disconnected: Arc<std::sync::atomic::AtomicBool>,
    on_init: O,
    mut fill: F,
) -> Result<(), AudioError>
where
    F: FnMut(&mut [u8], RenderFillContext) -> usize,
    O: FnOnce(&RenderInitInfo),
{
    let _com = ComGuard::enter()?;

    // SAFETY: 本函数体内所有 COM 调用都在同一线程（本线程）完成，
    // 接口指针不会跨线程移动。函数返回前释放。
    let result =
        unsafe { render_loop(endpoint_id, format, &stop, &disconnected, Some(on_init), &mut fill) };

    // 断开 vs 正常停止：都不算错误
    match result {
        Err(AudioError::EndpointDisconnected) => Ok(()),
        other => other,
    }
}

unsafe fn render_loop<F, O>(
    endpoint_id: &str,
    format: AudioFormat,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    disconnected: &Arc<std::sync::atomic::AtomicBool>,
    on_init: Option<O>,
    fill: &mut F,
) -> Result<(), AudioError>
where
    F: FnMut(&mut [u8], RenderFillContext) -> usize,
    O: FnOnce(&RenderInitInfo),
{
    const RENDER_BUFFER_HNS: i64 = 240_000; // 24ms，既吸收蓝牙 A2DP 抖动又小于 40ms Pre-roll 防止起播抽干

    // SAFETY: 见 `run_render_thread` 说明，所有 COM / Win32 句柄均在同一渲染线程内创建和释放。
    unsafe {
        let _mmcss = MmcssGuard::enter_pro_audio();

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::wasapi("CoCreateInstance", e.code().0))?;

        let device: IMMDevice = enumerator
            .GetDevice(&HSTRING::from(endpoint_id))
            .map_err(|e| AudioError::wasapi("GetDevice", e.code().0))?;

        let mut client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("IAudioClient Activate", e.code().0))?;

        let mix = client
            .GetMixFormat()
            .map_err(|e| AudioError::wasapi("GetMixFormat", e.code().0))?;
        let _mix_guard = MixFormatGuard(mix);

        let native_fmt = waveformat_to_audio_format(mix as *const WAVEFORMATEX)?;
        let autoconvert = native_fmt != format;
        let requested_wfx = build_waveformat(format);
        let fmt_ptr: *const WAVEFORMATEX = if autoconvert {
            &requested_wfx
        } else {
            mix as *const WAVEFORMATEX
        };

        let base_flags = if autoconvert {
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
        } else {
            0
        };

        // 优先启用 EVENTCALLBACK 事件驱动唤醒；若特定老驱动拒绝则重激活 IAudioClient 并回退轮询模式。
        let mut event_guard: Option<EventGuard> = None;
        let event_try = client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                base_flags | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                RENDER_BUFFER_HNS,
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
            });

        if event_try.is_err() {
            client = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| AudioError::wasapi("IAudioClient Re-Activate", e.code().0))?;
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    base_flags,
                    RENDER_BUFFER_HNS,
                    0,
                    fmt_ptr,
                    None,
                )
                .map_err(|e| AudioError::wasapi("Initialize", e.code().0))?;
        }

        // 铁律：必须以 GetBufferSize 为准
        let buffer_frames = client
            .GetBufferSize()
            .map_err(|e| AudioError::wasapi("GetBufferSize", e.code().0))?;

        let render: IAudioRenderClient = client
            .GetService()
            .map_err(|e| AudioError::wasapi("GetService(IAudioRenderClient)", e.code().0))?;

        client
            .Start()
            .map_err(|e| AudioError::wasapi("Start", e.code().0))?;

        if let Some(cb) = on_init {
            cb(&RenderInitInfo {
                native_format: native_fmt,
                stream_format: format,
                autoconvert,
                event_driven: event_guard.is_some(),
                buffer_frames,
            });
        }

        let frame_bytes = format.frame_bytes().max(1);
        let silence_chunk_frames = (format.sample_rate / 100).max(1); // ~10ms 静音兜底块
        // 连续断供/静音轮数（0 = 有真实数据）
        let mut silent_streak: u32 = 0;

        while !stop.load(Ordering::Acquire) {
            // 当前可写的帧数 = 缓冲总帧数 - 已排队帧数
            let padding = match client.GetCurrentPadding() {
                Ok(p) => p,
                Err(_) => {
                    disconnected.store(true, Ordering::Relaxed);
                    let _ = client.Stop();
                    return Err(AudioError::EndpointDisconnected);
                }
            };
            let avail = buffer_frames.saturating_sub(padding);
            if avail == 0 {
                if let Some(ref ev) = event_guard {
                    let _ = WaitForSingleObject(ev.0, 20);
                } else {
                    std::thread::sleep(Duration::from_millis(3));
                }
                continue;
            }

            // ---- 实时路径开始 ----
            let req_frames = compute_request_frames(buffer_frames, avail, silence_chunk_frames);
            let p = match render.GetBuffer(req_frames) {
                Ok(p) => p,
                Err(_) => {
                    disconnected.store(true, Ordering::Relaxed);
                    break;
                }
            };

            let want_bytes = req_frames as usize * frame_bytes;
            // SAFETY: GetBuffer 保证 p 指向至少 req_frames 帧的可写区，大小为 req_frames * nBlockAlign 字节。
            let slice = std::slice::from_raw_parts_mut(p as *mut u8, want_bytes);

            let ctx = RenderFillContext {
                padding_frames: padding,
                buffer_frames,
                request_frames: req_frames,
            };
            let got_bytes = fill(slice, ctx).min(want_bytes);
            let got_frames = (got_bytes / frame_bytes) as u32;

            let ok = if got_frames > 0 {
                // 只提交实际填满的帧数，严禁把未填充的尾部 0 静音提交给硬件形成咔哒/断续。
                silent_streak = 0;
                render.ReleaseBuffer(got_frames, 0).is_ok()
            } else if padding == 0 {
                // 仅当硬件缓冲彻底见底时才补充一小块（~10ms）数字静音维持流时钟
                silent_streak = silent_streak.saturating_add(1);
                let fill_silence_frames = req_frames.min(silence_chunk_frames);
                render.ReleaseBuffer(fill_silence_frames, SILENT_FLAG).is_ok()
            } else {
                // 硬件尚有排队帧待播，零提交交还缓冲区等待上游补齐
                silent_streak = silent_streak.saturating_add(1);
                render.ReleaseBuffer(0, 0).is_ok()
            };
            // ---- 实时路径结束 ----

            if !ok {
                disconnected.store(true, Ordering::Relaxed);
                break;
            }

            if let Some(ref ev) = event_guard {
                let wait_ms = if silent_streak >= 10 { 40 } else { 15 };
                let wait_res = WaitForSingleObject(ev.0, wait_ms);
                if wait_res != WAIT_OBJECT_0 && silent_streak == 0 {
                    // 超时兜底醒来继续检查可用缓冲，无需特殊动作
                }
            } else {
                let playable_ms = (avail as f64 / format.sample_rate as f64) * 1000.0;
                let mut tmp_streak = silent_streak.saturating_sub(if got_frames == 0 { 1 } else { 0 });
                let sleep_ms = next_sleep_ms(
                    &mut tmp_streak,
                    got_frames as usize * frame_bytes,
                    playable_ms,
                );
                let bounded_ms = if got_frames > 0 || silent_streak < 10 {
                    sleep_ms.min(4.0)
                } else {
                    sleep_ms
                };
                std::thread::sleep(Duration::from_millis(bounded_ms as u64));
            }
        }
        let _ = client.Stop();
        Ok(())
    }
}

/// 决定这一轮提交之后睡多久（**纯逻辑，可脱机测试**）。
///
/// # `got == 0` 的准确含义
///
/// **`got == 0` = 分支 ring 读空（下游没有数据供给），不是"系统静音"。**
/// 只要上游还在持续给字节（哪怕是静音），就永远走 `got > 0` 分支，保持 1–10ms 的紧密节奏；
/// 退避只作用于"上游真的断供"的场景。
pub(crate) fn next_sleep_ms(silent_streak: &mut u32, got: usize, playable_ms: f64) -> f64 {
    if got == 0 {
        *silent_streak = silent_streak.saturating_add(1);
        if *silent_streak >= 10 {
            // 持续静音：不再关心毫秒级水位
            50.0
        } else {
            // 刚静音：保持紧密节奏，音源一到立刻接上
            (playable_ms / 2.0).clamp(1.0, 10.0)
        }
    } else {
        *silent_streak = 0;
        (playable_ms / 2.0).clamp(1.0, 10.0)
    }
}
