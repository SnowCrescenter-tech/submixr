//! 物理音频端点：WASAPI 共享模式渲染。
//!
//! # 三个必须遵守的实测结论
//!
//! 1. **`Initialize` 后必须调 `GetBufferSize()`**
//!    `GetBuffer()` 的 `NumFramesRequested` 上限就是它，
//!    自己按"10ms = 480 帧"去算会写越界或欠填（PRD §4.1）。
//!
//! 2. **共享模式无法自定帧长**
//!    请求 10ms 实际给 22ms 是常态，所以缓冲容量必须按实测值分配，
//!    不能硬编码。
//!
//! 3. **COM 接口非 `Send`**
//!    `IAudioClient` 等接口指针**不能跨线程移动**。正确做法是在
//!    渲染线程内部重新 `Activate`（M1 之前踩过的坑，见
//!    内部验证原型）。
//!    本模块的 [`PhysicalEndpoint`] 因此**只持有跨线程安全的数据**
//!    （端点 ID 字符串 + 格式），真正的接口在渲染线程里打开。
//!
//! # 实时线程纪律
//!
//! 渲染线程的循环里**只有**：
//! * `rtrb` 消费（无锁）
//! * `GetBuffer` / `ReleaseBuffer` / 内存拷贝
//! * 原子计数
//!
//! 没有分配、没有重采样、没有锁、没有格式化字符串。

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::Media::Audio::{
    eCapture, eRender, EDataFlow, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceCollection,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObject,
};

use crate::fingerprint::{DeviceFingerprint, DeviceId};
use crate::format::{AudioFormat, SampleBits};
use crate::{AudioError, CHANNELS, SAMPLE_RATE};

/// 一个已枚举到的音频端点（纯数据，可跨线程传递）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointInfo {
    /// 稳定标识（端点 ID + 容器 ID + 名字）。
    pub device: DeviceId,
    /// 该端点的混音格式（`GetMixFormat()` 的结果）。
    pub mix_format: AudioFormat,
    /// WASAPI 缓冲帧数（`GetBufferSize()`）。
    ///
    /// 需要 `Initialize` 之后才有值；枚举阶段为 `0`。
    pub buffer_frames: u32,
}

impl EndpointInfo {
    /// 设备名（给用户看）。
    pub fn name(&self) -> &str {
        &self.device.friendly_name
    }
}

/// 一个物理音频端点的渲染句柄。
///
/// # 为什么它不持有 `IAudioClient`
///
/// COM 接口非 `Send`，而 fanout 要把端点交给独立渲染线程。
/// 所以这里只保存**端点 ID 字符串与格式**，渲染线程启动时自己
/// `CoInitializeEx` + `GetDevice` + `Activate`。
///
/// 这个设计让 [`PhysicalEndpoint`] 可以自由跨线程传递，
/// 也从根上避免了"移动 COM 指针"的 UB。
pub struct PhysicalEndpoint {
    /// 端点 ID（渲染线程用它 `GetDevice` 重新打开）。
    endpoint_id: String,
    /// 设备名（日志用）。
    name: String,
    /// 目标格式（`GetMixFormat()` 的结果）。
    format: AudioFormat,
    /// 是否已标记为断开。
    disconnected: Arc<std::sync::atomic::AtomicBool>,
}

impl std::fmt::Debug for PhysicalEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicalEndpoint")
            .field("name", &self.name)
            .field("format", &self.format)
            .field("disconnected", &self.is_disconnected())
            .finish()
    }
}

/// 在调用线程上初始化 COM（幂等）。
///
/// `RPC_E_CHANGED_MODE` 表示本线程已用别的模式初始化过 COM ——
/// 这不是错误，沿用它即可。
pub(crate) fn com_init() -> Result<(), AudioError> {
    // SAFETY: CoInitializeEx 是线程级初始化，重复调用返回 S_FALSE 或
    // RPC_E_CHANGED_MODE，两者都可安全忽略。
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // S_OK / S_FALSE 都是成功；RPC_E_CHANGED_MODE(-2147417850) 也能继续用
    if hr.is_ok() || hr.0 == 0x8001_0106u32 as i32 {
        Ok(())
    } else {
        Err(AudioError::wasapi("CoInitializeEx", hr.0))
    }
}

/// 反初始化 COM。
pub(crate) fn com_uninit() {
    // SAFETY: 与同线程的 com_init 配对，由调用方保证顺序。
    unsafe { CoUninitialize() };
}

/// 从 `IMMDevice` 读取一个字符串属性。
fn read_property_string(
    device: &IMMDevice,
    key: &PROPERTYKEY,
) -> String {
    // SAFETY: 全部为只读属性查询；OpenPropertyStore 返回的接口在本函数内释放。
    unsafe {
        match device.OpenPropertyStore(STGM_READ) {
            Ok(store) => match store.GetValue(key) {
                Ok(v) => v.to_string(),
                Err(_) => String::new(),
            },
            Err(_) => String::new(),
        }
    }
}

/// 读取设备 ID 字符串。
fn read_device_id(device: &IMMDevice) -> String {
    // SAFETY: GetId 返回的子串由 CoTaskMemAlloc 分配，必须 CoTaskMemFree。
    unsafe {
        match device.GetId() {
            Ok(pwstr) => {
                let s = pwstr.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pwstr.0 as *const _));
                s
            }
            Err(_) => String::new(),
        }
    }
}

/// 把 `WAVEFORMATEX` 转成本 crate 的 [`AudioFormat`]。
///
/// * `wFormatTag == 3`（`WAVE_FORMAT_IEEE_FLOAT`）→ [`SampleBits::Float32`]
/// * `wFormatTag == 0xFFFE`（`WAVE_FORMAT_EXTENSIBLE`）→ 检查 `SubFormat` GUID
///   （区分 `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT` 与 `KSDATAFORMAT_SUBTYPE_PCM`）
/// * 否则按位深映射（16/24 整数）
fn waveformat_to_audio_format(fmt: &WAVEFORMATEX) -> Result<AudioFormat, AudioError> {
    const WAVE_FORMAT_PCM: u16 = 0x0001;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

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
                match bits_per_sample {
                    16 => SampleBits::Int16,
                    24 => SampleBits::Int24,
                    32 => {
                        return Err(AudioError::UnsupportedFormat(
                            "32-bit 整数 PCM 不受支持（只支持 float32）".into(),
                        ));
                    }
                    other => {
                        return Err(AudioError::UnsupportedFormat(format!(
                            "PCM 扩展位深 {other} bit 不受支持"
                        )));
                    }
                }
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
        match bits_per_sample {
            16 => SampleBits::Int16,
            24 => SampleBits::Int24,
            32 => {
                return Err(AudioError::UnsupportedFormat(
                    "32-bit 整数 PCM 不受支持（只支持 float32）".into(),
                ));
            }
            other => {
                return Err(AudioError::UnsupportedFormat(format!(
                    "位深 {other} bit 不受支持（tag={tag}）"
                )));
            }
        }
    } else {
        return Err(AudioError::UnsupportedFormat(format!(
            "压缩或非 PCM 格式 tag=0x{tag:04X} 不受支持"
        )));
    };

    AudioFormat::new(sample_rate, channels, bits)
}

/// 枚举所有活跃的渲染端点。
///
/// # 为什么会话要首次枚举后缓存
///
/// PRD §9.2 铁律 4：实测每帧重枚举会劣化 **5.6×**。
/// 本函数只应在启动/设备变更时调用。
pub fn enumerate_render_endpoints() -> Result<Vec<EndpointInfo>, AudioError> {
    com_init()?;
    let result = enumerate_impl(eRender);
    // 注意：这里**不** CoUninitialize —— 调用方可能还要用 COM。
    // 由调用方在自己的生命周期结束时调用 com_uninit（或干脆不调，
    // 进程退出时系统会清理）。
    result
}

/// 枚举所有活跃的采集端点（M3 降噪链路会用）。
pub fn enumerate_capture_endpoints() -> Result<Vec<EndpointInfo>, AudioError> {
    com_init()?;
    enumerate_impl(eCapture)
}

fn enumerate_impl(flow: EDataFlow) -> Result<Vec<EndpointInfo>, AudioError> {
    // SAFETY: 全部为对 COM 枚举器的只读调用；集合与设备接口在函数结束时释放。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::wasapi("CoCreateInstance(MMDeviceEnumerator)", e.code().0))?;

        let collection: IMMDeviceCollection = enumerator
            .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
            .map_err(|e| AudioError::wasapi("EnumAudioEndpoints", e.code().0))?;

        let count = collection
            .GetCount()
            .map_err(|e| AudioError::wasapi("GetCount", e.code().0))?;

        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue; // 单个设备取不到不影响其余
            };

            let endpoint_id = read_device_id(&device);
            let container_id = read_property_string(&device, &PKEY_Device_ContainerId);
            let friendly_name = read_property_string(&device, &PKEY_Device_FriendlyName);

            // 拿混音格式；失败则跳过该设备（例如独占模式被占用）
            let mix_format = match device.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                Ok(client) => match client.GetMixFormat() {
                    Ok(pfmt) => {
                        let fmt = *pfmt;
                        let af = waveformat_to_audio_format(&fmt);
                        CoTaskMemFree(Some(pfmt as *const _));
                        match af {
                            Ok(f) => f,
                            Err(_) => continue,
                        }
                    }
                    Err(_) => continue,
                },
                Err(_) => continue,
            };

            out.push(EndpointInfo {
                device: DeviceId::new(endpoint_id, container_id, friendly_name, true),
                mix_format,
                buffer_frames: 0,
            });
        }
        Ok(out)
    }
}

impl PhysicalEndpoint {
    /// 枚举渲染端点（便利别名）。
    pub fn enumerate() -> Result<Vec<EndpointInfo>, AudioError> {
        enumerate_render_endpoints()
    }

    /// 按指纹打开一个端点。
    ///
    /// 内部会重新枚举（首次打开时的必要成本），并用
    /// [`DeviceFingerprint::resolve_scored`] 做匹配，支持 USB 换口重连。
    ///
    /// 注意：`format` 参数是**期望格式**。WASAPI 共享模式只接受混音格式，
    /// 若期望格式与混音格式不同，本方法会返回错误（由调用方决定是否转换）。
    pub fn open(fingerprint: &DeviceFingerprint, format: AudioFormat) -> Result<Self, AudioError> {
        let eps = enumerate_render_endpoints()?;
        let candidates: Vec<DeviceId> = eps.iter().map(|e| e.device.clone()).collect();

        let (matched, score) = fingerprint
            .resolve_scored(&candidates)
            .ok_or_else(|| AudioError::EndpointNotFound(format!("指纹 {fingerprint:?} 未匹配")))?;

        if score < 40 {
            // 只有名字子串命中（20 分）：太低，宁可报错也不开错设备
            return Err(AudioError::EndpointNotFound(format!(
                "指纹匹配度过低（{score} 分），拒绝打开可能错误的设备"
            )));
        }

        let info = eps
            .iter()
            .find(|e| e.device == *matched)
            .expect("刚匹配到的设备必然在列表里");

        // 共享模式下 Initialize 必须用混音格式
        if info.mix_format.sample_rate != format.sample_rate
            || info.mix_format.channels != format.channels
        {
            return Err(AudioError::UnsupportedFormat(format!(
                "期望 {format} 与设备混音格式 {} 的采样率/声道数不一致",
                info.mix_format
            )));
        }

        Ok(Self {
            endpoint_id: matched.endpoint_id.clone(),
            name: matched.friendly_name.clone(),
            format: info.mix_format,
            disconnected: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    /// 直接按端点 ID 打开（跳过指纹匹配，测试/调试用）。
    pub fn open_by_id(endpoint_id: &str, format: AudioFormat) -> Result<Self, AudioError> {
        let eps = enumerate_render_endpoints()?;
        let info = eps
            .iter()
            .find(|e| e.device.endpoint_id == endpoint_id)
            .ok_or_else(|| AudioError::EndpointNotFound(endpoint_id.to_string()))?;

        if info.mix_format.sample_rate != format.sample_rate
            || info.mix_format.channels != format.channels
        {
            return Err(AudioError::UnsupportedFormat(format!(
                "期望 {format} 与设备混音格式 {} 不一致",
                info.mix_format
            )));
        }

        Ok(Self {
            endpoint_id: endpoint_id.to_string(),
            name: info.device.friendly_name.clone(),
            format: info.mix_format,
            disconnected: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    /// 设备名。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 端点 ID。
    pub fn endpoint_id(&self) -> &str {
        &self.endpoint_id
    }

    /// 实际会使用的格式（来自 `GetMixFormat()`）。
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    /// 是否已断开（由渲染线程在设备丢失时置位）。
    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Relaxed)
    }

    /// 供渲染线程共享的断开标志。
    pub fn disconnected_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.disconnected.clone()
    }

    /// 估算该端点的缓冲延迟（毫秒），需要先 `Initialize` 才有 `buffer_frames`。
    pub fn buffer_latency_ms(buffer_frames: u32) -> f64 {
        Self::buffer_latency_ms_at(buffer_frames, SAMPLE_RATE)
    }

    /// 按指定采样率估算端点的缓冲延迟（毫秒）。
    pub fn buffer_latency_ms_at(buffer_frames: u32, sample_rate: u32) -> f64 {
        if sample_rate == 0 {
            return 0.0;
        }
        buffer_frames as f64 / sample_rate as f64 * 1000.0
    }
}

/// Windows 1ms 多媒体定时器精度守卫（离开作用域自动归还）。
///
/// 避免 Windows 10 默认 15.625ms 时钟节拍把 1~2ms 的音频轮询拖慢到 15.6ms。
pub struct TimerResolutionGuard {
    active: bool,
}

impl TimerResolutionGuard {
    /// 请求系统提高定时器精度至 1ms。
    pub fn acquire() -> Self {
        // SAFETY: 成对调用 winmm 多媒体定时器 API，1ms 为系统最小周期。
        let rc = unsafe { timeBeginPeriod(1) };
        Self { active: rc == 0 }
    }
}

impl Drop for TimerResolutionGuard {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: 与 `timeBeginPeriod(1)` 严格配对释放。
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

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

struct MixFormatGuard(*mut WAVEFORMATEX);

impl Drop for MixFormatGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 释放由 `IAudioClient::GetMixFormat` 通过 COM 分配的格式块。
            unsafe { CoTaskMemFree(Some(self.0.cast())) };
        }
    }
}

struct MmcssGuard(Option<HANDLE>);

impl MmcssGuard {
    fn enter_pro_audio() -> Self {
        let mut task_idx: u32 = 0;
        // SAFETY: 线程内注册 MMCSS Pro Audio 实时调度特性，退出通过 `AvRevertMmThreadCharacteristics` 释放。
        let handle = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_idx) };
        Self(handle.ok())
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            // SAFETY: 释放同线程注册的 MMCSS 句柄。
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
        }
    }
}

struct EventGuard(HANDLE);

impl Drop for EventGuard {
    fn drop(&mut self) {
        // SAFETY: 关闭 `CreateEventW` 返回的内核事件句柄。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn build_waveformat(format: AudioFormat) -> WAVEFORMATEX {
    const WAVE_FORMAT_PCM: u16 = 0x0001;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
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
    com_init()?;

    // SAFETY: 本函数体内所有 COM 调用都在同一线程（本线程）完成，
    // 接口指针不会跨线程移动。函数返回前释放。
    let result =
        unsafe { render_loop(endpoint_id, format, &stop, &disconnected, Some(on_init), &mut fill) };

    // 断开 vs 正常停止：都不算错误
    let result = match result {
        Err(AudioError::EndpointDisconnected) => Ok(()),
        other => other,
    };
    com_uninit();
    result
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
    F: FnMut(&mut [u8]) -> usize,
    O: FnOnce(&RenderInitInfo),
{
    const RENDER_BUFFER_HNS: i64 = 400_000; // 40ms，足够吸收蓝牙 A2DP 突发抖动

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

        let native_fmt = waveformat_to_audio_format(&*mix)?;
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
                let ev = CreateEventW(None, false, false, PCWSTR::null())?;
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
            let p = match render.GetBuffer(avail) {
                Ok(p) => p,
                Err(_) => {
                    disconnected.store(true, Ordering::Relaxed);
                    break;
                }
            };

            let want_bytes = avail as usize * frame_bytes;
            // SAFETY: GetBuffer 保证 p 指向至少 avail 帧的可写区，大小为 avail * nBlockAlign 字节。
            let slice = std::slice::from_raw_parts_mut(p as *mut u8, want_bytes);

            let got_bytes = fill(slice).min(want_bytes);
            let got_frames = (got_bytes / frame_bytes) as u32;

            let ok = if got_frames > 0 {
                // 只提交实际填满的帧数，严禁把未填充的尾部 0 静音提交给硬件形成咔哒/断续。
                silent_streak = 0;
                render.ReleaseBuffer(got_frames, 0).is_ok()
            } else if padding == 0 {
                // 仅当硬件缓冲彻底见底时才补充一小块（~10ms）数字静音维持流时钟
                silent_streak = silent_streak.saturating_add(1);
                let fill_silence_frames = avail.min(silence_chunk_frames);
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

/// `AUDCLNT_BUFFERFLAGS_SILENT` 的数值。
/// `windows` crate 把它定义成 `AUDCLNT_BUFFERFLAGS` 的位标志，
/// `ReleaseBuffer` 要的是 `u32`，这里直接给出原始值以免多做一次转换。
/// 值来自 `audioclient.h`：`#define AUDCLNT_BUFFERFLAGS_SILENT 0x2`。
const SILENT_FLAG: u32 = 0x2;

/// 把本 crate 的默认格式对齐到 WASAPI 常见混音格式的辅助函数。
pub fn default_mix_format() -> AudioFormat {
    AudioFormat::new(SAMPLE_RATE, CHANNELS, SampleBits::Float32)
        .expect("48kHz/2ch/f32 是合法格式")
}

/// 决定这一轮提交之后睡多久（**纯逻辑，可脱机测试**）。
///
/// # ⚠️ `got == 0` 的准确含义（2026-11-22 注释勘误）
///
/// **`got == 0` = 分支 ring 读空（下游没有数据供给），不是"系统静音"。**
///
/// 这两者很容易混，但行为完全不同：
///
/// | 情形 | ring 里有字节吗 | `got` | 进退避吗 |
/// |---|---|---|---|
/// | 系统静音 / 音量 0 / 设备静音 | **有**（主机仍在推数字静音） | `> 0` | ❌ 不进 |
/// | 关流 / 暂停释放流 / 切歌间隙 | **没有** | `0` | ✅ 进 |
///
/// 也就是说：**只要上游还在持续给字节（哪怕是静音），就永远走 `got > 0`
/// 分支，保持 1–10ms 的紧密节奏。** 退避只作用于"上游真的断供"的场景。
///
/// 这比"静音时退避"安全得多 —— 早先的注释写成了后者，会让人误判风险
/// （以为系统静音时也在睡 50ms）。实测证据：`--tone` 注入 30s
/// 下溢为 0，而 `--auto audio-engine` 空跑 12s 下溢 302。
///
/// # 背景（2026-11-21 真机实测到的浪费）
///
/// 静音 12 秒下溢 **1488 次（≈124 次/秒）**，而 `read=0 / consumed=0` ——
/// 每一轮都是 `GetCurrentPadding` → `ReleaseBuffer(SILENT)` → `sleep(≤10ms)`
/// 的纯空转。下溢计数本身没错（确实没数据），错的是**跑了 124 次/秒**。
///
/// # 判据
///
/// | 情况 | 间隔 | 理由 |
/// |---|---|---|
/// | `got > 0`（有数据，含静音字节） | 半块，夹到 1–10ms | 必须保持紧密节奏，否则水位抖动 |
/// | 断供初期（streak < 10） | 半块，夹到 1–10ms | 上游随时可能恢复，不能放宽 |
/// | 持续断供（streak ≥ 10） | **50ms** | 没有时序要求，只需"过会儿再看" |
///
/// `streak` 由调用方持有（**副作用只有这一个**），实现上就地更新：
/// 有数据 → 归零；无数据 → 递增（饱和，不会溢出）。
///
/// # 为什么上限是 50ms 而不是更长
///
/// 上游从"断供"到"恢复"的那一轮，我们最多晚 50ms 才接上。
/// 安全性来自容量：分支环可缓冲 [`BRANCH_BUFFER_MS`] = 250ms
/// （`fanout.rs`），**250ms ≫ 50ms**，所以这 50ms 延迟不会让环溢出。
/// 数据不丢（该判据由 `fanout::branch_write_discards_when_full_without_blocking`
/// 与真机 `--tone` 测试共同保证）。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wavformat_float32_is_detected() {
        let fmt = WAVEFORMATEX {
            wFormatTag: 0x0003,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            wBitsPerSample: 32,
            ..Default::default()
        };
        let af = waveformat_to_audio_format(&fmt).unwrap();
        assert_eq!(af.bits, SampleBits::Float32);
        assert_eq!(af.sample_rate, 48_000);
        assert_eq!(af.channels, 2);
    }

    #[test]
    fn wavformat_int16_is_detected() {
        let fmt = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            wBitsPerSample: 16,
            ..Default::default()
        };
        let af = waveformat_to_audio_format(&fmt).unwrap();
        assert_eq!(af.bits, SampleBits::Int16);
    }

    #[test]
    fn wavformat_rejects_32bit_integer() {
        // 32-bit 整数 PCM（tag=1, bits=32）必须拒绝：当 f32 解释会变成噪声
        let fmt = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            wBitsPerSample: 32,
            ..Default::default()
        };
        assert!(waveformat_to_audio_format(&fmt).is_err());
    }

    #[test]
    fn wavformat_rejects_unsupported_bit_depth() {
        let fmt = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 1,
            nSamplesPerSec: 44_100,
            wBitsPerSample: 8,
            ..Default::default()
        };
        assert!(waveformat_to_audio_format(&fmt).is_err());
    }

    #[test]
    fn default_mix_format_is_valid() {
        let f = default_mix_format();
        assert_eq!(f.sample_rate, 48_000);
        assert_eq!(f.channels, 2);
        assert_eq!(f.bits, SampleBits::Float32);
        assert_eq!(f.frame_bytes(), 8);
    }

    #[test]
    fn buffer_latency_calculation() {
        // 960 帧 @48kHz = 20ms
        assert!((PhysicalEndpoint::buffer_latency_ms(960) - 20.0).abs() < 0.01);
        assert!((PhysicalEndpoint::buffer_latency_ms(0) - 0.0).abs() < 0.01);
        // 441 帧 @44.1kHz = 10ms
        assert!((PhysicalEndpoint::buffer_latency_ms_at(441, 44_100) - 10.0).abs() < 0.01);
    }

    #[test]
    fn waveformat_extensible_subformat_is_checked() {
        const KSDATAFORMAT_SUBTYPE_PCM: GUID =
            GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
        const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
            GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

        let mut ext_f32 = WAVEFORMATEXTENSIBLE::default();
        ext_f32.Format.wFormatTag = 0xFFFE;
        ext_f32.Format.nChannels = 2;
        ext_f32.Format.nSamplesPerSec = 44_100;
        ext_f32.Format.wBitsPerSample = 32;
        ext_f32.Format.cbSize = 22;
        ext_f32.SubFormat = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
        let af = waveformat_to_audio_format(&ext_f32.Format).unwrap();
        assert_eq!(af.sample_rate, 44_100);
        assert_eq!(af.bits, SampleBits::Float32);

        let mut ext_int32 = ext_f32;
        ext_int32.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
        assert!(
            waveformat_to_audio_format(&ext_int32.Format).is_err(),
            "32-bit 整数扩展 PCM 必须拒绝，绝不能误当 float32"
        );
    }

    #[test]
    fn timer_resolution_guard_is_safe() {
        let g = TimerResolutionGuard::acquire();
        drop(g);
    }

    #[test]
    fn endpoint_info_accessors() {
        let info = EndpointInfo {
            device: DeviceId::new("ep", "cid", "扬声器", true),
            mix_format: default_mix_format(),
            buffer_frames: 960,
        };
        assert_eq!(info.name(), "扬声器");
        assert_eq!(info.buffer_frames, 960);
    }

    #[test]
    fn com_init_is_idempotent() {
        // 连续初始化不应报错（S_FALSE 也当成功）
        com_init().unwrap();
        com_init().unwrap();
    }

    // ---- 静音时的睡眠间隔（2026-11-21：下溢 1488 → 302 的那个修复）----

    /// 有数据时必须保持紧密节奏（1–10ms），且 streak 归零。
    ///
    /// 这条防的是"为了省 CPU 把有音源的路径也放宽" ——
    /// 那会造成水位抖动/可闻卡顿，是**用正确性换 CPU**，绝对不能做。
    #[test]
    fn data_keeps_tight_cadence_and_resets_streak() {
        let mut streak = 999; // 之前静音很久
        let ms = next_sleep_ms(&mut streak, 512, 100.0);
        assert_eq!(streak, 0, "有数据必须把静音 streak 归零");
        assert!(
            (1.0..=10.0).contains(&ms),
            "有数据时间隔必须夹在 1–10ms（实际 {ms}）"
        );
    }

    /// 刚静音的前几轮也必须保持紧密节奏 —— 音源随时可能回来。
    #[test]
    fn early_silence_still_tight() {
        let mut streak = 0;
        for i in 1..=9u32 {
            let ms = next_sleep_ms(&mut streak, 0, 100.0);
            assert_eq!(streak, i, "streak 应逐轮递增");
            assert!(
                (1.0..=10.0).contains(&ms),
                "第 {i} 轮静音仍须紧密（实际 {ms}ms），否则音源回来时接不上"
            );
        }
    }

    /// 持续静音后放宽到 50ms —— 这就是把 124 次/秒 降到 25 次/秒的那一步。
    #[test]
    fn sustained_silence_backs_off_to_50ms() {
        let mut streak = 0;
        // 先跑满前 9 轮（保持紧密）
        for _ in 0..9 {
            let _ = next_sleep_ms(&mut streak, 0, 100.0);
        }
        assert_eq!(streak, 9);
        // 第 10 轮起放宽
        let ms = next_sleep_ms(&mut streak, 0, 100.0);
        assert_eq!(streak, 10);
        assert_eq!(ms, 50.0, "持续静音应放宽到 50ms");

        // 之后一直是 50ms（不会无限增长）
        for _ in 0..100 {
            assert_eq!(next_sleep_ms(&mut streak, 0, 100.0), 50.0);
        }
    }

    /// 音源回来后必须**立刻**从 50ms 回到紧密节奏（不留滞后）。
    #[test]
    fn audio_return_immediately_restores_tight_cadence() {
        let mut streak = 500; // 已经静音很久
        let ms = next_sleep_ms(&mut streak, 1024, 100.0);
        assert_eq!(streak, 0, "音源回来 streak 必须归零");
        assert!(
            (1.0..=10.0).contains(&ms),
            "必须立刻回到紧密节奏（实际 {ms}ms），不能慢慢衰减"
        );
    }

    /// streak 必须饱和递增，不能在极端长时间静音后溢出。
    #[test]
    fn streak_saturates_without_overflow() {
        let mut streak = u32::MAX - 1;
        let _ = next_sleep_ms(&mut streak, 0, 100.0);
        assert_eq!(streak, u32::MAX, "应饱和到 u32::MAX 而不是溢出回绕");
        // 再调用一次也不能 panic / 回绕成 0（那会让 50ms 退避提前失效）
        let ms = next_sleep_ms(&mut streak, 0, 100.0);
        assert_eq!(streak, u32::MAX, "饱和后保持不动");
        assert_eq!(ms, 50.0, "饱和后仍应是退避间隔");
    }

    /// 间隔永远有下限 1ms（防忙等烧 CPU）——这是原设计的硬约束。
    #[test]
    fn sleep_is_never_below_1ms() {
        let mut streak = 0;
        // playable_ms 极小（缓冲几乎空）也不能退化成忙等
        for _ in 0..20 {
            let ms = next_sleep_ms(&mut streak, 1, 0.001);
            assert!(ms >= 1.0, "间隔不得小于 1ms（实际 {ms}）");
        }
    }
}
