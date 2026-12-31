//! 虚拟麦克风降噪 + EQ 链路运行时类型与物理麦克风挑选逻辑。

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use submixr_audio::endpoint::EndpointInfo;
use submixr_audio::mic_chain::MicChainStats;

use crate::audio_common::is_target_endpoint;
use crate::device_events::DeviceEventSignal;

/// 仅复用设置页显示的默认输入名称和 ID。启动采集仍会独立枚举并验证格式。
pub(super) struct MicPreview {
    signal: Arc<DeviceEventSignal>,
    revision: (u64, u64),
    sampled_at: Instant,
    endpoint: (String, String),
}

impl MicPreview {
    pub(super) fn read(
        cache: &mut Option<Self>,
        signal: Option<Arc<DeviceEventSignal>>,
        now: Instant,
        probe: impl FnOnce() -> Option<(Vec<EndpointInfo>, Option<String>)>,
    ) -> (String, String) {
        // 驱动可能漏发通知。只在设置页有读者时定期复核，不增加后台定时器。
        let source = signal.map(|s| (s.endpoint_revision(), s));
        if let (Some(entry), Some((revision, signal))) = (cache.as_ref(), &source) {
            if Arc::ptr_eq(&entry.signal, signal)
                && entry.revision == *revision
                && now.duration_since(entry.sampled_at) < Duration::from_secs(8)
            {
                return entry.endpoint.clone();
            }
        }
        *cache = None;
        let Some((caps, default)) = probe() else {
            return Default::default();
        };
        let Some(mic) = pick_microphone(&caps, default.as_deref()) else {
            return Default::default();
        };
        let endpoint = (mic.device.endpoint_id, mic.device.friendly_name);
        // 驱动暂时拒绝激活时可能选中备用麦克风，下一次请求仍需重试默认设备。
        if default.as_ref() == Some(&endpoint.0) && !endpoint.0.is_empty() && !endpoint.1.is_empty()
        {
            *cache = source.map(|(revision, signal)| Self {
                signal,
                revision,
                sampled_at: now,
                endpoint: endpoint.clone(),
            });
        }
        endpoint
    }
}

/// 传给麦克风链路的 DSP 参数快照。
#[derive(Debug, Clone)]
pub struct DspParams {
    /// 降噪干湿混度 0..=100（0 = 不处理）。
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0 = 关闭，0.0..=0.95）。
    pub vad_threshold: f32,
    /// 门控静音最大衰减（dB，0.0..=40.0）。
    pub max_attenuation_db: f32,
    /// 是否启用 EQ。
    pub eq_enabled: bool,
    /// 预放大（dB）。
    pub preamp_db: f32,
    /// 各段增益（dB）。
    pub band_gains: Vec<f32>,
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            denoise_mix: 0,
            vad_threshold: 0.0,
            max_attenuation_db: 24.0,
            eq_enabled: false,
            preamp_db: 0.0,
            band_gains: Vec::new(),
        }
    }
}

impl DspParams {
    /// 麦克风均衡可独立使用。降噪混度为零且没有有效均衡时无需录音。
    pub(crate) fn needs_microphone(&self) -> bool {
        self.denoise_mix > 0 || (self.eq_enabled && !self.band_gains.is_empty())
    }

    /// 按当前参数构造 `DynamicEq`；未启用 EQ 时返回 `None`。
    pub(super) fn build_eq(&self) -> Option<submixr_dsp::eq::DynamicEq> {
        if !self.eq_enabled || self.band_gains.is_empty() {
            return None;
        }
        let mut eq = submixr_dsp::eq::DynamicEq::new(self.band_gains.len());
        eq.set_enabled(true);
        eq.set_preamp(self.preamp_db);
        for (i, g) in self.band_gains.iter().enumerate() {
            if let Err(e) = eq.set_band(i, *g, 1.0) {
                eprintln!("[mic] EQ 第 {i} 段设置失败（跳过）：{e}");
            }
        }
        Some(eq)
    }
}

/// 麦克风链路运行期句柄。
pub(super) struct MicRuntime {
    pub(super) stop: Arc<AtomicBool>,
    pub(super) capture_wake: Arc<(std::sync::Mutex<()>, std::sync::Condvar)>,
    pub(super) handle: Option<std::thread::JoinHandle<()>>,
    pub(super) stats: Arc<MicChainStats>,
    pub(super) endpoint_id: String,
    pub(super) endpoint_label: String,
}

/// 麦克风链路的可观测状态（给 UI 用）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MicChainStatusDto {
    /// 是否在跑。
    pub running: bool,
    /// 不可用原因。
    pub reason: Option<String>,
    /// 物理麦克风端点 ID。
    pub endpoint_id: String,
    /// 物理麦克风友好名称（链路未运行时也返回当前默认物理麦，便于 UI 展示生效上下文）。
    pub endpoint_label: String,
    /// 已捕获帧数。
    pub captured_frames: u64,
    /// 写入虚拟麦克风的字节数。
    pub written_bytes: u64,
    /// 已处理降噪帧数。
    pub denoise_frames: u64,
    /// 因主机未读取而丢弃的帧数。
    pub dropped_frames: u64,
    /// 当前降噪开关。
    pub denoise_enabled: bool,
    /// 当前降噪混度 0..=100。
    pub denoise_mix: u8,
    /// 最近一帧语音活动概率（0.0..=1.0）。
    pub last_vad: f32,
}

/// 从候选采集端点里挑一支可用的物理麦克风（严格排除自有虚拟麦）。
#[must_use]
pub(super) fn pick_microphone(
    endpoints: &[EndpointInfo],
    system_default: Option<&str>,
) -> Option<EndpointInfo> {
    let usable = |e: &EndpointInfo| is_target_endpoint(e.name());

    if let Some(def) = system_default {
        if let Some(e) = endpoints
            .iter()
            .find(|e| e.device.endpoint_id == def && usable(e))
        {
            return Some(e.clone());
        }
    }
    endpoints.iter().find(|e| usable(e)).cloned()
}
