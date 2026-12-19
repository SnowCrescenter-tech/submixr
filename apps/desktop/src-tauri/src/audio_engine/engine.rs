//! 音频数据面主控引擎：多设备分支构建、PI 监控闭环、热插拔自动重连与虚拟麦克风链调度。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{
    enumerate_capture_endpoints, enumerate_render_endpoints, run_render_thread, EndpointInfo,
};
use submixr_audio::fanout::{FanoutEngine, SharedSource, TargetSpec, BRANCH_BUFFER_MS};
use submixr_audio::format::AudioFormat;
use submixr_audio::mic_chain::{run_mic_chain, MicChainConfig, MicChainStats};
use submixr_audio::registry::DeviceRegistry;
use submixr_audio::BranchCounters;
use submixr_virt::uac1::Device;
use submixr_virt::usbip::SharedDevice;

use crate::audio_common::{
    explain_audio_error, format_is_supported_for_render, is_target_endpoint, BranchState,
};
use crate::device_events::DeviceEventListener;
use crate::runtime_util::{lock_unpoison, sleep_interruptible};

use super::dsp::{BranchControl, FillState};
use super::dto::{AudioBranchStatusDto, AudioEngineStatusDto};
use super::mic::{pick_microphone, DspParams, MicChainStatusDto, MicRuntime};
use super::monitor::{
    set_state, BranchRuntime, EngineState, LiveEngine, BRANCH_RETRY_DELAYS_MS,
    FAILED_RETRY_INTERVAL, MONITOR_SLICE, MONITOR_TICK,
};
use super::targets::{
    select_default_target, select_targets, BranchTarget, DefaultTargetSource, TargetSelection,
    MAX_BRANCHES, SOURCE_CABLE_INDEX,
};

/// 音频数据面引擎句柄（`Arc<AudioEngine>`，可跨线程共享）。
pub struct AudioEngine {
    inner: Mutex<EngineState>,
    controls: Mutex<BTreeMap<String, Arc<BranchControl>>>,
    monitor: Mutex<Option<std::thread::JoinHandle<()>>>,
    monitor_stop: Arc<AtomicBool>,
    monitor_wake: Arc<(Mutex<()>, std::sync::Condvar)>,
    mic: Mutex<Option<MicRuntime>>,
    mic_reason: Mutex<Option<String>>,
    device_events: Mutex<Option<Arc<DeviceEventListener>>>,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    /// 新建（不启动）。状态为「未启动 + 原因」。
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(EngineState {
                running: false,
                unavailable_reason: Some("音频数据面尚未启动".into()),
                desired: Vec::new(),
                live: None,
                source_label: String::new(),
                source_device: None,
                source_active: false,
                source_buffered: 0,
                started_at: None,
                selection: TargetSelection::default(),
                default_source: DefaultTargetSource::FallbackNoSystemDefault,
                default_derived: Vec::new(),
                last_device_event_seq: 0,
                last_failed_retry: None,
            }),
            controls: Mutex::new(BTreeMap::new()),
            monitor: Mutex::new(None),
            monitor_stop: Arc::new(AtomicBool::new(false)),
            monitor_wake: Arc::new((Mutex::new(()), std::sync::Condvar::new())),
            mic: Mutex::new(None),
            mic_reason: Mutex::new(None),
            device_events: Mutex::new(None),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, EngineState> {
        lock_unpoison(&self.inner)
    }

    pub(super) fn lock_controls(&self) -> MutexGuard<'_, BTreeMap<String, Arc<BranchControl>>> {
        lock_unpoison(&self.controls)
    }

    fn control_for(&self, endpoint_id: &str) -> Arc<BranchControl> {
        let mut map = self.lock_controls();
        map.entry(endpoint_id.to_string())
            .or_insert_with(|| Arc::new(BranchControl::default()))
            .clone()
    }

    fn select_startup_targets(
        &self,
        endpoints: &[EndpointInfo],
        preset: &[BranchTarget],
    ) -> Result<(Vec<BranchTarget>, TargetSelection, DefaultTargetSource, Vec<String>), String>
    {
        if !preset.is_empty() {
            let alive: Vec<BranchTarget> = preset
                .iter()
                .filter(|t| endpoints.iter().any(|e| e.device.endpoint_id == t.endpoint_id))
                .cloned()
                .collect();
            if !alive.is_empty() {
                let n = alive.len();
                let sel = select_targets(endpoints, MAX_BRANCHES);
                eprintln!("[audio] 使用用户勾选的 {n} 条目标（不套用默认策略）");
                return Ok((alive, sel, DefaultTargetSource::UserSelected, Vec::new()));
            }
            eprintln!("[audio] 勾选的设备当前全都不在线，退回默认策略");
            crate::debug_log::warn("audio", "持久化的输出设备当前均离线，退回默认输出策略");
        }

        let system_default = crate::system_audio::get_default_render();
        let default_sel = select_default_target(endpoints, system_default.as_deref());
        let Some(target) = default_sel.target.clone() else {
            let sel = select_targets(endpoints, MAX_BRANCHES);
            let reason = format!(
                "没有可用的物理输出设备（枚举 {} 个端点：排除自有虚拟设备 {}、\
                 采样率/声道不匹配 {}）",
                endpoints.len(),
                sel.excluded_own,
                sel.unsupported_format
            );
            self.mark_unavailable_with(reason.clone(), sel);
            return Err(reason);
        };
        Ok((
            vec![target.clone()],
            select_targets(endpoints, MAX_BRANCHES),
            default_sel.source,
            vec![target.endpoint_id],
        ))
    }

    /// 启动数据面（幂等，永不 panic）。
    #[allow(dead_code)]
    pub fn start(self: &Arc<Self>, registry: &Arc<DeviceRegistry>) -> Result<(), String> {
        if self.lock().running {
            return Ok(());
        }

        let Some(device) = registry.device(SOURCE_CABLE_INDEX) else {
            let reason = format!("设备注册表里没有第 {} 条虚拟线缆", SOURCE_CABLE_INDEX + 1);
            self.mark_unavailable(reason.clone());
            return Err(reason);
        };
        let source_label = registry
            .entries()
            .get(SOURCE_CABLE_INDEX)
            .map(|e| e.product.clone())
            .unwrap_or_else(|| format!("线缆 {}", SOURCE_CABLE_INDEX + 1));

        let endpoints = match enumerate_render_endpoints() {
            Ok(e) => e,
            Err(e) => {
                let reason = format!("枚举物理渲染端点失败：{e}");
                self.mark_unavailable(reason.clone());
                return Err(reason);
            }
        };

        let preset = self.lock().desired.clone();
        let (targets, selection, default_source_label, default_derived_ids) =
            self.select_startup_targets(&endpoints, &preset)?;

        let live = match self.build_live(&device, &targets) {
            Ok(l) => l,
            Err(e) => {
                self.mark_unavailable_with(e.clone(), selection);
                return Err(e);
            }
        };

        {
            let mut g = self.lock();
            g.live = Some(live);
            g.running = true;
            g.unavailable_reason = None;
            g.desired = targets;
            g.default_derived = default_derived_ids;
            g.default_source = default_source_label;
            g.source_label = source_label;
            g.source_device = Some(device);
            g.started_at = Some(Instant::now());
            g.selection = selection;
        }
        self.spawn_monitor();
        Ok(())
    }

    #[allow(dead_code)]
    fn mark_unavailable(&self, reason: String) {
        let mut g = self.lock();
        g.stop_live();
        g.live = None;
        g.unavailable_reason = Some(reason);
    }

    #[allow(dead_code)]
    fn mark_unavailable_with(&self, reason: String, selection: TargetSelection) {
        let mut g = self.lock();
        g.stop_live();
        g.live = None;
        g.unavailable_reason = Some(reason);
        g.selection = selection;
    }

    /// 停止数据面（幂等）并停监控线程。
    pub fn stop(&self) {
        self.monitor_stop.store(true, Ordering::Release);
        self.monitor_wake.1.notify_all();
        let handle = lock_unpoison(&self.monitor).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
        let mut g = self.lock();
        g.stop_live();
        g.unavailable_reason = Some("音频数据面已停止".into());
    }

    /// 运行时重建目标集合。
    pub fn set_targets(&self, targets: Vec<BranchTarget>) -> Result<(), String> {
        let mut g = self.lock();
        g.stop_live();
        g.desired = targets.clone();
        g.default_derived.clear();
        g.default_source = DefaultTargetSource::SystemDefault;
        if targets.is_empty() {
            let reason = "没有任何目标设备（已全部取消勾选）".to_string();
            g.unavailable_reason = Some(reason);
            return Ok(());
        }
        let Some(device) = g.source_device.clone() else {
            let reason = "音源未就绪，无法重建分支".to_string();
            g.unavailable_reason = Some(reason.clone());
            return Err(reason);
        };
        let live = self.build_live(&device, &targets)?;
        g.live = Some(live);
        g.running = true;
        g.unavailable_reason = None;
        g.started_at = Some(Instant::now());
        Ok(())
    }

    /// 重试所有处于 `Failed` 的分支，返回重建后仍失败的分支数。
    #[allow(dead_code)]
    pub fn retry_failed_branches(&self) -> Result<usize, String> {
        let targets = {
            let g = self.lock();
            if !g.running && g.source_device.is_none() {
                return Err("数据面尚未启动，没有可重试的分支".into());
            }
            g.desired.clone()
        };
        if targets.is_empty() {
            return Err("当前没有任何目标分支".into());
        }
        self.set_targets(targets)?;
        std::thread::sleep(Duration::from_millis(120));
        Ok(self.status().failed_branches)
    }

    /// 启动麦克风链路（虚拟麦克风降噪 + EQ）。
    pub(crate) fn start_mic(
        self: &Arc<Self>,
        registry: &Arc<DeviceRegistry>,
        dsp: DspParams,
        lease: crate::virtual_audio::MicrophoneLease,
    ) -> Result<(), String> {
        self.stop_mic();

        let Some(device) = registry.microphone() else {
            let reason = "设备注册表缺少独立麦克风".to_owned();
            self.set_mic_reason(&reason);
            return Err(reason);
        };

        let caps = enumerate_capture_endpoints().unwrap_or_default();
        let system_default = crate::system_audio::get_default_capture();
        let Some(mic) = pick_microphone(&caps, system_default.as_deref()) else {
            let reason = format!(
                "没有找到可用的物理麦克风（枚举 {} 个采集端点，其中自有虚拟设备已被排除）。\
                 多设备输出不受此影响。",
                caps.len()
            );
            self.set_mic_reason(&reason);
            return Err(reason);
        };

        let config = MicChainConfig {
            endpoint_id: mic.device.endpoint_id.clone(),
            denoise_mix: dsp.denoise_mix,
            vad_threshold: dsp.vad_threshold,
            max_attenuation_db: dsp.max_attenuation_db,
            eq_enabled: dsp.eq_enabled,
            cable_number: lock_unpoison(&device).number(),
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(MicChainStats::default());
        let stop_thread = Arc::clone(&stop);
        let stats_thread = Arc::clone(&stats);
        let device_thread = Arc::clone(&device);
        let eq = dsp.build_eq();

        let handle = std::thread::Builder::new()
            .name("submixr-mic-chain".into())
            .spawn(move || {
                // 采集失败或线程正常停止都要卸载虚拟输入，避免游戏继续读取静音数据。
                lease.publish();
                if let Err(e) = run_mic_chain(config, device_thread, stop_thread, stats_thread, eq) {
                    eprintln!("[mic] 麦克风链路退出：{e}");
                    crate::debug_log::warn("mic", format!("麦克风链路异常退出：{e}"));
                }
            })
            .map_err(|e| format!("启动麦克风线程失败：{e}"))?;

        let endpoint_label = mic.device.friendly_name.clone();
        let capture_wake = lock_unpoison(&device).capture_wake_handle();
        *lock_unpoison(&self.mic) = Some(MicRuntime {
            stop,
            capture_wake,
            handle: Some(handle),
            stats,
            endpoint_id: mic.device.endpoint_id,
            endpoint_label: endpoint_label.clone(),
        });
        *lock_unpoison(&self.mic_reason) = None;
        eprintln!(
            "[mic] [OK] 麦克风链路已启动：{endpoint_label} -> 虚拟麦克风（降噪 {}%，EQ {}）",
            dsp.denoise_mix,
            if dsp.eq_enabled { "开" } else { "关" }
        );
        crate::debug_log::info(
            "mic",
            format!(
                "麦克风链路已启动：{endpoint_label} -> 虚拟麦克风（降噪 {}%，EQ {}）",
                dsp.denoise_mix,
                if dsp.eq_enabled { "开" } else { "关" }
            ),
        );
        Ok(())
    }

    /// 停止麦克风链路（幂等）。
    pub fn stop_mic(&self) {
        let rt = lock_unpoison(&self.mic).take();
        if let Some(mut rt) = rt {
            {
                // 与休眠线程共用条件变量锁，避免检查停止标志后、真正入睡前丢失通知。
                let _guard = lock_unpoison(&rt.capture_wake.0);
                rt.stop.store(true, Ordering::Release);
                rt.capture_wake.1.notify_all();
            }
            if let Some(h) = rt.handle.take() {
                let _ = h.join();
            }
            eprintln!("[mic] 麦克风链路已停止");
            crate::debug_log::info("mic", "麦克风链路已停止");
        }
    }

    /// 麦克风链路状态（给 UI）。
    #[must_use]
    pub fn mic_status(&self) -> MicChainStatusDto {
        let reason = lock_unpoison(&self.mic_reason).clone();
        let guard = lock_unpoison(&self.mic);
        match guard.as_ref() {
            Some(rt) => MicChainStatusDto {
                running: true,
                reason: None,
                endpoint_id: rt.endpoint_id.clone(),
                endpoint_label: rt.endpoint_label.clone(),
                captured_frames: rt.stats.captured_frames.load(Ordering::Relaxed),
                written_bytes: rt.stats.written_bytes.load(Ordering::Relaxed),
                denoise_frames: rt.stats.denoise_frames.load(Ordering::Relaxed),
                dropped_frames: rt.stats.dropped_frames.load(Ordering::Relaxed),
                denoise_enabled: true,
                denoise_mix: 0,
                last_vad: rt.stats.last_vad(),
            },
            None => {
                // 链路未启动时仍探测当前默认物理麦克风友好名，便于设置页明确标注 DSP 生效目标
                let (endpoint_id, endpoint_label) = enumerate_capture_endpoints()
                    .ok()
                    .and_then(|caps| {
                        let sys_def = crate::system_audio::get_default_capture();
                        pick_microphone(&caps, sys_def.as_deref())
                    })
                    .map(|m| (m.device.endpoint_id, m.device.friendly_name))
                    .unwrap_or_default();
                MicChainStatusDto {
                    running: false,
                    reason,
                    endpoint_id,
                    endpoint_label,
                    ..Default::default()
                }
            }
        }
    }

    fn set_mic_reason(&self, reason: &str) {
        *lock_unpoison(&self.mic_reason) = Some(reason.to_string());
        eprintln!("[mic] [WARN] {reason}");
        crate::debug_log::warn("mic", reason);
    }

    /// 启动设备事件监听（幂等）。
    #[allow(dead_code)]
    pub fn start_device_events(&self) -> bool {
        let mut slot = lock_unpoison(&self.device_events);
        if slot.is_some() {
            return false;
        }
        match DeviceEventListener::spawn() {
            Ok(l) => {
                let seq = l.signal().seq();
                eprintln!(
                    "[events] [OK] 设备事件监听已注册（序号 {seq}）—— 热插拔走系统回调，不再轮询"
                );
                crate::debug_log::info(
                    "events",
                    format!("WASAPI 设备热插拔事件监听已注册（初始序号 {seq}）"),
                );
                *slot = Some(Arc::new(l));
                true
            }
            Err(e) => {
                eprintln!(
                    "[events] [WARN] 设备事件监听注册失败：{e}\n\
                     [events]    影响：拔插设备不会自动重连（多设备输出本身不受影响）。\n\
                     [events]    可用 UI 上的「重试」或重启程序恢复。"
                );
                crate::debug_log::error("events", format!("WASAPI 设备事件监听注册失败：{e}"));
                false
            }
        }
    }

    /// 停掉设备事件监听（幂等）。
    #[allow(dead_code)]
    pub fn stop_device_events(&self) {
        let taken = lock_unpoison(&self.device_events).take();
        if let Some(arc) = taken {
            match Arc::try_unwrap(arc) {
                Ok(mut l) => {
                    l.stop();
                    eprintln!("[events] 设备事件监听已停止");
                }
                Err(_) => eprintln!("[events] 设备事件监听仍有引用，交由 Drop 回收"),
            }
        }
    }

    /// 设备事件信号序号（诊断/验收用）。
    #[allow(dead_code)]
    #[must_use]
    pub fn device_event_seq(&self) -> Option<u64> {
        lock_unpoison(&self.device_events)
            .as_ref()
            .map(|l| l.signal().seq())
    }

    /// 获取设备事件信号句柄（供事件驱动监听阻塞等待）。
    #[must_use]
    pub fn device_event_signal(&self) -> Option<Arc<crate::device_events::DeviceEventSignal>> {
        lock_unpoison(&self.device_events)
            .as_ref()
            .map(|l| Arc::clone(l.signal()))
    }

    /// 设备事件细分计数 `(added, state_changed, removed, default_changed)`。
    #[allow(dead_code)]
    #[must_use]
    pub fn device_event_counters(&self) -> Option<(u64, u64, u64, u64)> {
        lock_unpoison(&self.device_events)
            .as_ref()
            .map(|l| l.signal().counters())
    }

    /// 音源设备的共享句柄。
    #[allow(dead_code)]
    #[must_use]
    pub fn source_device(&self) -> Option<SharedDevice> {
        self.lock().source_device.clone()
    }

    /// 从一次枚举结果里按索引挑目标并下发。
    #[allow(dead_code)]
    pub fn set_targets_by_indices(
        &self,
        endpoints: &[EndpointInfo],
        indices: &[usize],
    ) -> Result<(), String> {
        let mut targets = Vec::new();
        let mut excluded = 0usize;
        for &i in indices {
            let Some(ep) = endpoints.get(i) else {
                continue;
            };
            if !is_target_endpoint(ep.name()) {
                excluded += 1;
                continue;
            }
            if !format_is_supported_for_render(ep.mix_format) {
                continue;
            }
            targets.push(BranchTarget {
                endpoint_id: ep.device.endpoint_id.clone(),
                label: ep.device.friendly_name.clone(),
                format: ep.mix_format,
            });
            if targets.len() >= MAX_BRANCHES {
                break;
            }
        }
        if excluded > 0 {
            eprintln!(
                "[audio] 已排除 {excluded} 个自有虚拟设备（虚拟线缆->虚拟线缆会自激振荡）"
            );
        }
        if targets.is_empty() {
            return Err("所选设备里没有可用的物理输出（自有虚拟设备已排除）".into());
        }
        self.set_targets(targets)
    }

    /// 设置某分路的用户增益（0.0–1.0）。返回该端点是否在当前分支里。
    pub fn set_branch_gain(&self, endpoint_id: &str, gain: f64) -> bool {
        self.control_for(endpoint_id).set_gain(gain);
        self.lock()
            .desired
            .iter()
            .any(|t| t.endpoint_id == endpoint_id)
    }

    /// 设置某分路的延迟补偿（-150..+150 ms）。返回该端点是否在当前分支里。
    pub fn set_branch_delay(&self, endpoint_id: &str, ms: i32) -> bool {
        self.control_for(endpoint_id).set_delay_ms(ms);
        self.lock()
            .desired
            .iter()
            .any(|t| t.endpoint_id == endpoint_id)
    }

    /// 当前状态快照。
    #[must_use]
    pub fn status(&self) -> AudioEngineStatusDto {
        let g = self.lock();
        let mut branches = Vec::with_capacity(g.desired.len());
        let mut drift_ratios = Vec::with_capacity(g.desired.len());
        let live_stats = g.live.as_ref().map(|l| l.fanout.stats());
        let (source_bytes_read, source_underruns, uptime_secs) = live_stats
            .as_ref()
            .map(|st| (st.source_bytes_read, st.source_underruns, st.uptime_secs))
            .unwrap_or_default();
        let live_states = g.live.as_ref().map(|l| l.states());

        let bytes_per_ms = AudioFormat::float32_stereo().bytes_for_ms(1).max(1);
        for (i, target) in g.desired.iter().enumerate() {
            let control = self.control_for(&target.endpoint_id);
            let stat = live_stats.as_ref().and_then(|s| s.branches.get(i));
            let state = live_states
                .as_ref()
                .and_then(|v| v.get(i).cloned())
                .unwrap_or(BranchState::Stopped);
            drift_ratios.push(match g.live.as_ref() {
                Some(l) => l.drift.target_ratio(i),
                None => 1.0,
            });
            branches.push(AudioBranchStatusDto {
                index: i,
                label: target.label.clone(),
                endpoint_id: target.endpoint_id.clone(),
                state: state.as_str().to_string(),
                error: state.reason().map(|s| s.to_string()),
                attempts: g
                    .live
                    .as_ref()
                    .and_then(|l| l.branches.get(i))
                    .map(|b| b.attempts.load(Ordering::Relaxed))
                    .unwrap_or(0),
                is_default_derived: g.default_derived.iter().any(|e| e == &target.endpoint_id),
                format: target.format.to_string(),
                fill_ratio: stat.map(|s| s.fill_ratio).unwrap_or(0.0),
                underflows: stat.map(|s| s.underflows).unwrap_or(0),
                overflows: stat.map(|s| s.overflows).unwrap_or(0),
                written_bytes: stat.map(|s| s.written_bytes).unwrap_or(0),
                consumed_bytes: stat.map(|s| s.consumed_bytes).unwrap_or(0),
                gain: control.gain(),
                delay_ms: control.delay_ms(),
                capacity_bytes: stat.map(|s| s.capacity_bytes).unwrap_or(0),
                buffer_latency_ms: stat.map(|s| s.latency_ms(bytes_per_ms)).unwrap_or(0.0),
                running: state.is_ready(),
            });
        }

        let ready_branches = branches.iter().filter(|b| b.running).count();
        let failed_branches = branches
            .iter()
            .filter(|b| b.state == "failed")
            .count();

        AudioEngineStatusDto {
            running: g.running,
            available: g.running,
            reason: g.unavailable_reason.clone(),
            source_label: g.source_label.clone(),
            source_active: g.source_active,
            source_buffered: g.source_buffered,
            source_bytes_read,
            source_underruns,
            uptime_secs,
            branches,
            drift_ratios,
            excluded_own: g.selection.excluded_own,
            unsupported_format: g.selection.unsupported_format,
            over_capacity: g.selection.over_capacity,
            ready_branches,
            failed_branches,
            default_source: match &g.default_source {
                DefaultTargetSource::SystemDefault => "system_default",
                DefaultTargetSource::UserSelected => "user_selected",
                DefaultTargetSource::FallbackFromOwnDevice { .. } => "fallback_own_device",
                DefaultTargetSource::FallbackNoSystemDefault => "fallback_no_default",
            }
            .into(),
            notice: g.default_source.note(),
        }
    }

    fn build_live(
        &self,
        device: &SharedDevice,
        targets: &[BranchTarget],
    ) -> Result<LiveEngine, String> {
        let source_format = AudioFormat::cd_quality();
        let stream_format = AudioFormat::float32_stereo();
        let source = SharedSource::new(
            Arc::clone(device),
            source_format,
            Device::read_playback_data,
            Device::playback_buffered,
            Device::playback_active,
        );
        let specs: Vec<TargetSpec> = targets
            .iter()
            .map(|t| {
                TargetSpec::new(t.label.clone(), stream_format)
                    .with_capacity(stream_format.bytes_for_ms(BRANCH_BUFFER_MS))
            })
            .collect();
        let mut fanout =
            FanoutEngine::new(source, specs).map_err(|e| format!("创建 fanout 引擎失败：{e}"))?;
        fanout
            .start()
            .map_err(|e| format!("启动 fanout 失败：{e}"))?;

        let mut runtimes: Vec<BranchRuntime> = Vec::with_capacity(targets.len());
        for (idx, target) in targets.iter().enumerate() {
            let consumer = fanout
                .branches_mut()
                .get_mut(idx)
                .and_then(|b| b.take_consumer());
            let Some(consumer) = consumer else {
                cleanup_partial_branches(&mut fanout, &mut runtimes);
                return Err(format!("分支 {idx} 取不到 rtrb 消费者"));
            };
            let counters = fanout
                .branches()
                .get(idx)
                .map(|b| b.counters())
                .ok_or_else(|| format!("分支 {idx} 不存在"))?;
            counters.set_running(true);
            let control = self.control_for(&target.endpoint_id);

            match spawn_render_branch(idx, target, stream_format, counters, consumer, control) {
                Ok(rt) => runtimes.push(rt),
                Err(e) => {
                    cleanup_partial_branches(&mut fanout, &mut runtimes);
                    return Err(e);
                }
            }
        }

        Ok(LiveEngine {
            fanout,
            branches: runtimes,
            drift: DriftCompensator::new(targets.len()),
        })
    }

    #[allow(dead_code)]
    fn spawn_monitor(self: &Arc<Self>) {
        {
            let slot = self.monitor.lock();
            if matches!(slot, Ok(ref g) if g.is_some()) {
                return;
            }
        }
        self.monitor_stop.store(false, Ordering::Release);
        let weak = Arc::downgrade(self);
        let stop = Arc::clone(&self.monitor_stop);
        let wake = Arc::clone(&self.monitor_wake);
        let handle = std::thread::Builder::new()
            .name("submixr-audio-monitor".into())
            .spawn(move || loop {
                {
                    let guard = lock_unpoison(&wake.0);
                    let (_guard, _timed_out) = wake
                        .1
                        .wait_timeout_while(guard, MONITOR_TICK, |_| {
                            !stop.load(Ordering::Acquire)
                        })
                        .unwrap_or_else(|p| p.into_inner());
                }

                if stop.load(Ordering::Acquire) {
                    return;
                }
                let Some(engine) = weak.upgrade() else {
                    return;
                };
                engine.monitor_tick();
            })
            .ok();
        if let Ok(mut slot) = self.monitor.lock() {
            *slot = handle;
        }
    }

    #[allow(dead_code)]
    fn monitor_tick(&self) {
        {
            let mut g = self.lock();
            if let Some(live) = g.live.as_mut() {
                for (i, branch) in live.fanout.branches().iter().enumerate() {
                    live.drift.observe(i, branch.stats(i).fill_ratio);
                }
                for i in 0..live.fanout.branch_count() {
                    let _ = live.fanout.set_branch_ratio(i, live.drift.target_ratio(i));
                }

                for b in &live.branches {
                    if b.first_fill.load(Ordering::Acquire) {
                        set_state(&b.state, |s| {
                            if matches!(s, BranchState::Starting) {
                                *s = BranchState::Running;
                            }
                        });
                    }
                }
            }

            if let Some(dev) = g.source_device.clone() {
                let (buffered, active) = {
                    let d = lock_unpoison(&dev);
                    (d.playback_buffered(), d.playback_active())
                };
                g.source_buffered = buffered;
                g.source_active = active;
            }
        }

        self.maybe_reconnect_on_device_change();
    }

    #[allow(dead_code)]
    fn maybe_reconnect_on_device_change(&self) {
        let listener = lock_unpoison(&self.device_events).clone();
        let Some(listener) = listener else {
            return;
        };

        let current = listener.signal().seq();
        let (last, has_failed, targets, last_retry) = {
            let g = self.lock();
            let failed = g.live.as_ref().is_some_and(|live| {
                live.branches.iter().any(|b| {
                    matches!(*lock_unpoison(&b.state), BranchState::Failed { .. })
                })
            });
            (
                g.last_device_event_seq,
                failed,
                g.desired.clone(),
                g.last_failed_retry,
            )
        };

        if !has_failed || targets.is_empty() {
            if current != last {
                self.lock().last_device_event_seq = current;
            }
            return;
        }

        let by_event = current != last;
        let by_fallback = match last_retry {
            None => true,
            Some(prev) => prev.elapsed() >= FAILED_RETRY_INTERVAL,
        };
        if !by_event && !by_fallback {
            return;
        }

        {
            let mut g = self.lock();
            g.last_device_event_seq = current;
            g.last_failed_retry = Some(Instant::now());
        }

        eprintln!(
            "[audio] 尝试重连失败分支（触发源：{}，seq {last}->{current}）…",
            if by_event { "设备事件" } else { "失败兜底" }
        );
        match self.set_targets(targets) {
            Ok(()) => {
                std::thread::sleep(Duration::from_millis(150));
                let s = self.status();
                eprintln!(
                    "[audio] 重连结果：{}/{} 条就绪（失败 {}）",
                    s.ready_branches,
                    s.branches.len(),
                    s.failed_branches
                );
                crate::debug_log::info(
                    "audio",
                    format!(
                        "失败分支自动重连结果：{}/{} 条就绪（失败 {}）",
                        s.ready_branches,
                        s.branches.len(),
                        s.failed_branches
                    ),
                );
            }
            Err(e) => {
                eprintln!("[audio] 重连失败：{e}");
                crate::debug_log::error("audio", format!("失败分支自动重连失败：{e}"));
            }
        }
    }
}

fn cleanup_partial_branches(fanout: &mut FanoutEngine, runtimes: &mut [BranchRuntime]) {
    for b in runtimes.iter() {
        b.stop.store(true, Ordering::Release);
    }
    fanout.stop();
    for b in runtimes.iter_mut() {
        if let Some(h) = b.handle.take() {
            let _ = h.join();
        }
    }
}

fn spawn_render_branch(
    idx: usize,
    target: &BranchTarget,
    stream_format: AudioFormat,
    counters: Arc<BranchCounters>,
    mut consumer: submixr_audio::rtrb::Consumer<u8>,
    control: Arc<BranchControl>,
) -> Result<BranchRuntime, String> {
    let frame_bytes = stream_format.frame_bytes().max(1);
    let mut fill = FillState::new(stream_format, control);

    let thread_stop = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&thread_stop);
    let state = Arc::new(Mutex::new(BranchState::Starting));
    let attempts = Arc::new(AtomicU32::new(0));
    let first_fill = Arc::new(AtomicBool::new(false));
    let st_thread = Arc::clone(&state);
    let at_thread = Arc::clone(&attempts);
    let ff_thread = Arc::clone(&first_fill);
    let endpoint_id = target.endpoint_id.clone();
    let label = target.label.clone();

    let handle = std::thread::Builder::new()
        .name(format!("submixr-render-{idx}"))
        .spawn(move || {
            let mut last_reason = String::new();
            for (attempt, delay) in BRANCH_RETRY_DELAYS_MS.iter().enumerate() {
                sleep_interruptible(&stop_for_thread, Duration::from_millis(*delay), MONITOR_SLICE);
                if stop_for_thread.load(Ordering::Acquire) {
                    set_state(&st_thread, |s| *s = BranchState::Stopped);
                    return;
                }
                at_thread.store(attempt as u32 + 1, Ordering::Release);

                let disconnected = Arc::new(AtomicBool::new(false));
                let ff = Arc::clone(&ff_thread);
                let ctr = Arc::clone(&counters);

                let result = run_render_thread(
                    &endpoint_id,
                    stream_format,
                    Arc::clone(&stop_for_thread),
                    disconnected,
                    |out: &mut [u8]| {
                        let max_bytes = (out.len() / frame_bytes) * frame_bytes;
                        if max_bytes == 0 {
                            return 0;
                        }
                        ff.store(true, Ordering::Release);
                        let available = consumer.slots();
                        let want = (max_bytes.min(available) / frame_bytes) * frame_bytes;

                        let mut got = 0usize;
                        while got < want {
                            match consumer.pop() {
                                Ok(v) => {
                                    out[got] = v;
                                    got += 1;
                                }
                                Err(_) => break,
                            }
                        }
                        if got > 0 {
                            ctr.report_consumed(got);
                        }
                        if got < max_bytes {
                            ctr.report_underflow();
                        }
                        fill.post_process(out, got)
                    },
                );

                match result {
                    Ok(()) => {
                        counters.set_running(false);
                        if stop_for_thread.load(Ordering::Acquire) {
                            set_state(&st_thread, |s| *s = BranchState::Stopped);
                        } else {
                            set_state(&st_thread, |s| {
                                *s = BranchState::Failed {
                                    reason: "设备已断开或渲染被系统中断".into(),
                                    attempts: at_thread.load(Ordering::Relaxed),
                                }
                            });
                        }
                        return;
                    }
                    Err(e) => {
                        last_reason = explain_audio_error(&e);
                        if attempt + 1 < BRANCH_RETRY_DELAYS_MS.len() {
                            eprintln!(
                                "[audio] 分支「{label}」第 {} 次启动失败：{last_reason}（{}ms 后重试）",
                                attempt + 1,
                                BRANCH_RETRY_DELAYS_MS[attempt + 1]
                            );
                        }
                    }
                }
            }

            counters.set_running(false);
            let used = at_thread.load(Ordering::Relaxed);
            set_state(&st_thread, |s| {
                *s = BranchState::Failed {
                    reason: last_reason.clone(),
                    attempts: used,
                }
            });
            eprintln!("[audio] [FAIL] 分支「{label}」{used} 次尝试后仍失败，已停止重试：{last_reason}");
            crate::debug_log::error(
                "audio",
                format!("分支「{label}」{used} 次尝试后仍失败，已停止重试：{last_reason}"),
            );
        })
        .map_err(|e| format!("起渲染线程失败：{e}"))?;

    Ok(BranchRuntime {
        stop: thread_stop,
        state,
        attempts,
        first_fill,
        handle: Some(handle),
    })
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop_mic();
        self.monitor_stop.store(true, Ordering::Release);
        self.monitor_wake.1.notify_all();
        if let Ok(mut slot) = self.monitor.lock() {
            if let Some(h) = slot.take() {
                let _ = h.join();
            }
        }
        self.lock().stop_live();
    }
}
