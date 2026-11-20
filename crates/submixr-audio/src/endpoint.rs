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

use windows::core::HSTRING;
use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, eRender, EDataFlow, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceCollection,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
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
/// * 否则按位深映射（16/24/32 整数）
///
/// 扩展格式（`WAVE_FORMAT_EXTENSIBLE`，tag = 0xFFFE）的位深在
/// `wValidBitsPerSample` 里，但 `wBitsPerSample` 通常已经是容器大小，
/// 对渲染格式来说用 `wBitsPerSample` 是对的。
fn waveformat_to_audio_format(fmt: &WAVEFORMATEX) -> Result<AudioFormat, AudioError> {
    // WAVE_FORMAT_IEEE_FLOAT = 0x0003
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
    // WAVE_FORMAT_EXTENSIBLE = 0xFFFE
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

    // WAVEFORMATEX 是 packed 结构，直接取字段会碰到「引用未对齐字段」
    // （E0793）。先拷到局部变量再比较。
    let tag = fmt.wFormatTag;
    let bits_per_sample = fmt.wBitsPerSample;
    let sample_rate = fmt.nSamplesPerSec;
    let channels = fmt.nChannels;

    let bits = if tag == WAVE_FORMAT_IEEE_FLOAT {
        SampleBits::Float32
    } else {
        match bits_per_sample {
            16 => SampleBits::Int16,
            24 => SampleBits::Int24,
            // 32-bit 整数在下面单独拒绝；走到这里先占位避免 unreachable
            32 => SampleBits::Float32,
            other => {
                return Err(AudioError::UnsupportedFormat(format!(
                    "位深 {other} bit 不受支持（tag={tag}）"
                )));
            }
        }
    };

    // 32-bit 整数格式（tag 既非 float 也非 EXTENSIBLE）必须单独拒绝：
    // 把它当 f32 解释会产生极响的噪声而非音频。
    if bits_per_sample == 32 && tag != WAVE_FORMAT_IEEE_FLOAT && tag != WAVE_FORMAT_EXTENSIBLE {
        return Err(AudioError::UnsupportedFormat(
            "32-bit 整数 PCM 不受支持（只支持 float32）".into(),
        ));
    }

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
        buffer_frames as f64 / SAMPLE_RATE as f64 * 1000.0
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
/// 返回本次写入的帧数。
pub fn run_render_thread<F>(
    endpoint_id: &str,
    format: AudioFormat,
    stop: Arc<std::sync::atomic::AtomicBool>,
    disconnected: Arc<std::sync::atomic::AtomicBool>,
    mut fill: F,
) -> Result<(), AudioError>
where
    F: FnMut(&mut [u8]) -> usize,
{
    com_init()?;

    // SAFETY: 本函数体内所有 COM 调用都在同一线程（本线程）完成，
    // 接口指针不会跨线程移动。函数返回前释放。
    let result = unsafe { render_loop(endpoint_id, format, &stop, &disconnected, &mut fill) };

    // 断开 vs 正常停止：都不算错误
    let result = match result {
        Err(AudioError::EndpointDisconnected) => Ok(()),
        other => other,
    };
    com_uninit();
    result
}

unsafe fn render_loop<F>(
    endpoint_id: &str,
    format: AudioFormat,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    disconnected: &Arc<std::sync::atomic::AtomicBool>,
    fill: &mut F,
) -> Result<(), AudioError>
where
    F: FnMut(&mut [u8]) -> usize,
{
    // SAFETY: 见 run_render_thread 的说明。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::wasapi("CoCreateInstance", e.code().0))?;

        let device: IMMDevice = enumerator
            .GetDevice(&HSTRING::from(endpoint_id))
            .map_err(|e| AudioError::wasapi("GetDevice", e.code().0))?;

        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError::wasapi("IAudioClient Activate", e.code().0))?;

        let mix = client
            .GetMixFormat()
            .map_err(|e| AudioError::wasapi("GetMixFormat", e.code().0))?;

        // 共享模式：缓冲时长参数会被驱动取整，所以传 0 让驱动决定，
        // 之后以 GetBufferSize() 为唯一真相。
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, mix, None)
            .map_err(|e| AudioError::wasapi("Initialize", e.code().0))?;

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

        let frame_bytes = format.frame_bytes().max(1);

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
                std::thread::sleep(Duration::from_millis(2));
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
            // SAFETY: GetBuffer 保证 p 指向至少 avail 帧的可写区，
            // 大小是 avail * nBlockAlign 字节。
            let slice = std::slice::from_raw_parts_mut(p as *mut u8, want_bytes);

            // 先整块补静音，再把真实数据覆盖上去：
            // 这样欠载时输出的是合法的数字静音而不是脏数据。
            std::ptr::write_bytes(slice.as_mut_ptr(), 0, want_bytes);
            let got = fill(slice).min(want_bytes);

            // 完全没数据时用 WASAPI 的静音标志：让驱动直接走静音路径，
            // 比让它读我们刚写的 0 更省一点（对大缓冲有实际收益）。
            // 部分欠载仍按正常数据提交 —— 前半是真实音频，后半是静音。
            let silent = got == 0;

            // 提交。
            let ok = render.ReleaseBuffer(avail, if silent { SILENT_FLAG } else { 0 }).is_ok();
            // ---- 实时路径结束 ----

            if !ok {
                disconnected.store(true, Ordering::Relaxed);
                break;
            }

            // 睡到下次需要填充的时刻。
            //
            // # 为什么按 avail 的**一半**推进而不是整块
            //
            // 一开始就填满整个 WASAPI 缓冲会让水位呈锯齿状：
            // 填满 → 睡到耗尽 → 再填满。中间那段"快要耗尽"的窗口里，
            // 分支缓冲必须先于它见底，否则就会出现下溢。
            //
            // 改为按半块推进，填充点落在缓冲的半满位置，
            // 每次只需要分支缓冲供给「半块」的量，抖动余量翻倍。
            //
            // 下限 1ms：再小就等于忙等，白烧 CPU。
            let half_ms = ((avail as f64 / format.sample_rate as f64) * 500.0).max(1.0);
            let sleep_ms = half_ms.clamp(1.0, 10.0) as u64;
            std::thread::sleep(Duration::from_millis(sleep_ms));
        }
        let _ = client.Stop();
        Ok(())
    }
}

/// `AUDCLNT_BUFFERFLAGS_SILENT` 的数值。
///
/// `windows` crate 把它定义成 `AUDCLNT_BUFFERFLAGS` 的位标志，
/// `ReleaseBuffer` 要的是 `u32`，这里直接给出原始值以免多做一次转换。
/// 值来自 `audioclient.h`：`#define AUDCLNT_BUFFERFLAGS_SILENT 0x2`。
const SILENT_FLAG: u32 = 0x2;

/// 把本 crate 的默认格式对齐到 WASAPI 常见混音格式的辅助函数。
pub fn default_mix_format() -> AudioFormat {
    AudioFormat::new(SAMPLE_RATE, CHANNELS, SampleBits::Float32)
        .expect("48kHz/2ch/f32 是合法格式")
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
}
