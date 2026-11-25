//! WASAPI 端点枚举与跨线程安全端点描述符 [`PhysicalEndpoint`]。

use std::sync::atomic::Ordering;
use std::sync::Arc;

use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_Device_FriendlyName};
use windows::Win32::Media::Audio::{
    eCapture, eRender, EDataFlow, IAudioClient, IMMDeviceCollection, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::fingerprint::{DeviceFingerprint, DeviceId};
use crate::format::AudioFormat;
use crate::{AudioError, SAMPLE_RATE};

use super::com::{read_device_id, read_property_string, ComGuard, MixFormatGuard};
use super::waveformat::waveformat_to_audio_format;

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

/// 枚举所有活跃的渲染端点。
///
/// # 为什么会话要首次枚举后缓存
///
/// PRD §9.2 铁律 4：实测每帧重枚举会劣化 **5.6×**。
/// 本函数只应在启动/设备变更时调用。
pub fn enumerate_render_endpoints() -> Result<Vec<EndpointInfo>, AudioError> {
    let _com = ComGuard::enter()?;
    enumerate_impl(eRender)
}

/// 枚举所有活跃的采集端点（M3 降噪链路会用）。
pub fn enumerate_capture_endpoints() -> Result<Vec<EndpointInfo>, AudioError> {
    let _com = ComGuard::enter()?;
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

            // 拿混音格式；直接把完整 GetMixFormat 指针交给 waveformat_to_audio_format 避免截断拷贝。
            let mix_format = match device.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                Ok(client) => match client.GetMixFormat() {
                    Ok(pfmt) => {
                        let _guard = MixFormatGuard(pfmt);
                        match waveformat_to_audio_format(pfmt as *const WAVEFORMATEX) {
                            Ok(f) => f,
                            Err(e) => {
                                eprintln!(
                                    "[audio:enum] 跳过端点 '{}' (id={}): 格式解析失败: {e}",
                                    friendly_name, endpoint_id
                                );
                                continue;
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!(
                            "[audio:enum] 跳过端点 '{}' (id={}): GetMixFormat 失败: {e}",
                            friendly_name, endpoint_id
                        );
                        continue;
                    }
                },
                Err(e) => {
                    eprintln!(
                        "[audio:enum] 跳过端点 '{}' (id={}): Activate(IAudioClient) 失败: {e}",
                        friendly_name, endpoint_id
                    );
                    continue;
                }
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

        Self::validate_and_build(
            matched.endpoint_id.clone(),
            matched.friendly_name.clone(),
            info.mix_format,
            format,
        )
    }

    /// 直接按端点 ID 打开（跳过指纹匹配，测试/调试用）。
    pub fn open_by_id(endpoint_id: &str, format: AudioFormat) -> Result<Self, AudioError> {
        let eps = enumerate_render_endpoints()?;
        let info = eps
            .iter()
            .find(|e| e.device.endpoint_id == endpoint_id)
            .ok_or_else(|| AudioError::EndpointNotFound(endpoint_id.to_string()))?;

        Self::validate_and_build(
            endpoint_id.to_string(),
            info.device.friendly_name.clone(),
            info.mix_format,
            format,
        )
    }

    fn validate_and_build(
        endpoint_id: String,
        name: String,
        mix_format: AudioFormat,
        expected: AudioFormat,
    ) -> Result<Self, AudioError> {
        // 共享模式下 Initialize 必须用混音格式
        if mix_format.sample_rate != expected.sample_rate
            || mix_format.channels != expected.channels
        {
            return Err(AudioError::UnsupportedFormat(format!(
                "期望 {expected} 与设备混音格式 {mix_format} 的采样率/声道数不一致"
            )));
        }

        Ok(Self {
            endpoint_id,
            name,
            format: mix_format,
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
