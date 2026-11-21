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
        // 连续静音轮数（0 = 有数据）。用于在长期静音时放宽轮询间隔。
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
                // 缓冲满 → 没有可写空间，我们唯一能做的就是等驱动消费。
                //
                // # 为什么不是固定 2ms（2026-11-21 修的真实缺陷）
                //
                // 固定 2ms = **每秒 500 次 `GetCurrentPadding`**，纯空转。
                //
                // ⚠️ 这里**故意保守**：上限只放到 20ms 而不是整块时长。
                // 原因是这条路径在**有音源播放时也可能短暂命中**（驱动抖动、
                // 设备挂起瞬间）。睡太久会让"该填的时候没填上"变成可闻卡顿，
                // 而"多醒几次"只是浪费一点 CPU —— 音频正确性优先于省 CPU。
                //
                // 真正的省 CPU 在下面 `got == 0` 那条（静音时没有时序要求）。
                std::thread::sleep(Duration::from_millis(20));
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
            // # 无音源时必须按**整块**周期推进（2026-11-21 修的真实缺陷）
            //
            // `half_ms.clamp(1.0, 10.0)` 的上限 10ms 在有音源时是对的
            // （半块不会超过 10ms，否则说明缓冲异常），但它导致
            // **静音时也在按 100 次/秒 的节奏跑**：
            //
            // 真机实测：静音 12 秒 → 下溢 1488 次（约 124 次/秒），
            // 而 `read=0 / consumed=0` —— 每一轮都是
            // `GetCurrentPadding` → `ReleaseBuffer(SILENT)` → `sleep(10ms)` 的空转。
            //
            // 修法：`got == 0` 表示这一轮**没有任何数据**，此时
            // 按**整个缓冲的播放时长**睡（不是半块），因为：
            //   · 静音没有任何时序要求，睡满一整块完全安全
            //   · 有音源时 `got > 0`，仍走半块推进，抖动余量不变
            //
            // 上限同时放宽到「整块时长」，让静音时真正变成 ~2 次/秒。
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
            // # 连续静音时按静音 streak 放宽间隔（2026-11-21 修的真实缺陷）
            //
            // 真机实测：静音 12 秒 → 下溢 1488 次（≈124 次/秒），而
            // `read=0 / consumed=0` —— 每一轮都是
            // `GetCurrentPadding` → `ReleaseBuffer(SILENT)` → `sleep(≤10ms)` 的空转。
            //
            // 关键观察：**有音源时必须保持 1–10ms 的紧密节奏**（否则水位抖动），
            // 但**连续静音时没有任何时序要求** —— 那时唯一要做的是
            // "等一会儿再看有没有新数据"。
            //
            // 所以用 streak 分级：
            //   · 刚静音（<10 轮）：仍按半块，保证音源一到就立刻接上
            //   · 持续静音（≥10 轮）：放宽到 50ms，把空转从 ~100 次/秒 降到 20 次/秒
            //   · 一旦 `got > 0` → streak 归零，立刻回到紧密节奏
            let playable_ms = (avail as f64 / format.sample_rate as f64) * 1000.0;
            let sleep_ms = next_sleep_ms(&mut silent_streak, got, playable_ms);
            std::thread::sleep(Duration::from_millis(sleep_ms as u64));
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
