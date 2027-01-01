//! COM 专属会话状态管理：缓存会话集合、按应用聚合、15ms 斜坡调音与热路径电平采集。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eCapture, eRender, ISimpleAudioVolume};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::platform::process::is_current_app_process;

use super::bluetooth::{BluetoothMatcher, Candidate, HostIdentity};
use super::dto::{
    AggregatedApp, MeterDemand, MeterSample, MeterWindow, SessionCmd, SessionState, RAMP_MS,
};
use super::lifecycle::{transition, SessionSubscriptions};
use super::smoother::{PeakSmoothers, PEAK_DECAY};
use super::wasapi_enum::{activate_endpoint_meter, enumerate_sessions};

/// 活动会话实体（仅存在于专属 COM 线程）。
pub(super) struct LiveSession {
    host_display: Option<String>,
    host_identity: Option<HostIdentity>,
    session_id: String,
    pid: u32,
    exe_name: Option<String>,
    exe_path: Option<String>,
    endpoint_id: Option<String>,
    volume: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
    state: SessionState,
    grace_deadline: Option<Instant>,
}

impl LiveSession {
    fn read_volume(&self) -> Option<f32> {
        // SAFETY: 在 COM 所属线程内只读标量查询。
        unsafe { self.volume.GetMasterVolume().ok() }.filter(|v| (0.0..=1.0).contains(v))
    }

    fn current_volume(&self) -> f32 {
        // 展示用默认值不得作为调音斜坡的起点或恢复值写回。
        self.read_volume().unwrap_or(1.0)
    }

    fn current_peak(&self) -> f32 {
        // SAFETY: 仅读取已缓存的 meter 接口瞬时标量，不触发 QueryInterface 或枚举。
        match &self.meter {
            Some(meter) => unsafe { meter.GetPeakValue().unwrap_or(0.0) },
            None => 0.0,
        }
    }

    fn current_mute(&self) -> bool {
        // SAFETY: 只读标量。
        unsafe { self.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false) }
    }

    fn write(&self, action: VolumeWrite) -> bool {
        // SAFETY: 所有分步写入始终留在创建接口的会话线程。
        unsafe {
            let result = match action {
                VolumeWrite::Level(v) => self.volume.SetMasterVolume(v, std::ptr::null()),
                VolumeWrite::Mute(mute) => self.volume.SetMute(mute, std::ptr::null()),
            };
            if let Err(err) = result {
                crate::debug_log::warn("session", format!("写入会话音量或静音状态失败：{err}"));
                return false;
            }
            true
        }
    }

    /// FNV-1a 稳定会话 HashID（供二进制电平帧与控制索引使用）。
    fn hash_id(&self) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        for b in self.session_id.as_bytes() {
            h ^= *b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    }
}

pub(super) const RAMP_INTERVAL: Duration = Duration::from_millis(3);
const LAST_STEP: u64 = RAMP_MS / RAMP_INTERVAL.as_millis() as u64;

#[derive(Debug, PartialEq)]
enum VolumeWrite {
    Level(f32),
    Mute(bool),
}

/// 同一批的各会话共用步号。只在批次结束后才允许刷新，期间索引始终有效。
pub(super) struct VolumeRamp {
    index: usize,
    request_hash: u32,
    from: f32,
    to: f32,
    mute: Option<bool>,
}

impl VolumeRamp {
    fn for_mute(index: usize, request_hash: u32, current: f32, mute: bool) -> Self {
        Self {
            index,
            request_hash,
            from: if mute { current } else { 0.0 },
            to: if mute { 0.0 } else { current },
            mute: Some(mute),
        }
    }

    fn apply(&self, step: u64, mut write: impl FnMut(VolumeWrite) -> bool) -> bool {
        use VolumeWrite::{Level, Mute};
        if step == 0 && self.mute == Some(false) {
            // 先归零再取消静音，静音期间设定的零音量也必须原样保留。
            if self.to != 0.0 && !write(Level(0.0)) {
                return true;
            }
            if !write(Mute(false)) {
                write(Level(self.to));
                return true;
            }
        }
        let (value, done) = self.sample(step);
        if value != self.from || step != 0 {
            write(Level(value));
        }
        if done && self.mute == Some(true) {
            // 只有确认已静音，才能在无声状态下写回原始电平。
            let muted = write(Mute(true));
            if muted && self.from != 0.0 {
                write(Level(self.from));
            }
        }
        done
    }

    fn sample(&self, step: u64) -> (f32, bool) {
        if step >= LAST_STEP || (self.to - self.from).abs() < 0.08 {
            // 最后一步直接取目标，避免累加误差，也保留微调的精度。
            return (self.to, true);
        }
        let ratio = (step + 1) as f32 / (LAST_STEP + 1) as f32;
        (self.from + (self.to - self.from) * ratio, false)
    }
}

/// 两窗的端点和峰值包络独立，避免切换焦点后上个设备的峰值继续衰减。
struct WindowMeters {
    output_id: Option<String>,
    input_id: Option<String>,
    output: Option<IAudioMeterInformation>,
    mic: Option<IAudioMeterInformation>,
    smoothers: PeakSmoothers,
}

impl Default for WindowMeters {
    fn default() -> Self {
        Self {
            output_id: None,
            input_id: None,
            output: None,
            mic: None,
            smoothers: PeakSmoothers::new(PEAK_DECAY),
        }
    }
}

fn endpoint_peak(meter: &Option<IAudioMeterInformation>) -> f32 {
    // SAFETY: 采样和释放均在缓存此接口的 COM 线程执行。
    meter
        .as_ref()
        .map_or(0.0, |m| unsafe { m.GetPeakValue().unwrap_or(0.0) })
}

/// 同一设备只读一次。仅浮窗订阅共享设备时，接口仍由工作区持有。
fn requested_peaks(
    workspace: bool,
    popover: bool,
    shared: bool,
    read_workspace: impl FnOnce() -> f32,
    read_popover: impl FnOnce() -> f32,
) -> (Option<f32>, Option<f32>) {
    if shared {
        let peak = (workspace || popover).then(read_workspace);
        return (peak.filter(|_| workspace), peak.filter(|_| popover));
    }
    (workspace.then(read_workspace), popover.then(read_popover))
}

/// 会话管理器（COM 指针全部驻留本结构内部，严禁跨线程传递）。
pub struct SessionManager {
    bluetooth_source: Option<(String, String)>,
    bluetooth_matcher: BluetoothMatcher,
    pub(super) live: Vec<LiveSession>,
    aggregated: Vec<AggregatedApp>,
    pid_cache: HashMap<u32, (String, Option<String>)>,
    com_owned: bool,
    subscriptions: Option<SessionSubscriptions>,
    pub(super) next_session_deadline: Option<Instant>,
    pub(super) last_refresh_us: u64,
    workspace: WindowMeters,
    popover: WindowMeters,
    pub(super) endpoint_meters_dirty: bool,
    pub(super) meter_error: Option<String>,
    pub(super) refresh_error: Option<String>,
    smoothers: PeakSmoothers,
    active_meters: Vec<(usize, u32)>,
    // 一个应用可对应多个会话，任一子会话失败都不能确认整个应用修改成功。
    write_results: HashMap<u32, bool>,
    blacklist: std::collections::HashSet<String>,
}

impl SessionManager {
    /// 初始化 COM 单元并执行首次会话与端点枚举。
    pub(super) fn new() -> Self {
        Self::new_with_notifications(None)
    }

    pub(super) fn new_with_notifications(tx: Option<std::sync::mpsc::Sender<SessionCmd>>) -> Self {
        // SAFETY: 专属线程内以 MTA 初始化 COM；返回 S_FALSE 同样配对释放。
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_owned = hr.is_ok();

        let mut mgr = Self::empty();
        mgr.com_owned = com_owned;
        mgr.subscriptions = tx.filter(|_| com_owned).map(SessionSubscriptions::new);
        mgr.refresh();
        mgr
    }

    fn empty() -> Self {
        Self {
            bluetooth_source: None,
            bluetooth_matcher: BluetoothMatcher::default(),
            live: Vec::new(),
            aggregated: Vec::new(),
            pid_cache: HashMap::new(),
            com_owned: false,
            subscriptions: None,
            next_session_deadline: None,
            last_refresh_us: 0,
            workspace: WindowMeters::default(),
            popover: WindowMeters::default(),
            endpoint_meters_dirty: false,
            meter_error: None,
            refresh_error: None,
            smoothers: PeakSmoothers::new(PEAK_DECAY),
            active_meters: Vec::new(),
            write_results: HashMap::new(),
            blacklist: std::collections::HashSet::new(),
        }
    }

    /// 会话变化仍要更新路由与应用列表，端点电平接口等到下次取帧再激活。
    pub(super) fn refresh(&mut self) {
        let t0 = Instant::now();
        // 启动时音频服务或默认设备可能尚未就绪。保留管理器和用户设置，后续刷新可自行恢复。
        if let Some(subs) = &mut self.subscriptions {
            subs.begin();
        }
        let result = enumerate_sessions(&mut self.pid_cache, self.subscriptions.as_mut());
        self.next_session_deadline = self
            .subscriptions
            .as_mut()
            .and_then(|subs| subs.finish(result.is_ok()));
        let raw = match result {
            Ok(raw) => raw,
            Err(err) => {
                if self.refresh_error.as_ref() != Some(&err) {
                    crate::debug_log::error("session", format!("枚举音频会话失败：{err}"));
                }
                self.refresh_error = Some(err);
                return;
            }
        };
        self.refresh_error = None;
        self.last_refresh_us = t0.elapsed().as_micros() as u64;
        let now = Instant::now();

        let previous: HashMap<_, _> = self
            .live
            .iter()
            .map(|s| (s.session_id.as_str(), (s.state, s.grace_deadline)))
            .collect();
        let mut live: Vec<LiveSession> = Vec::with_capacity(raw.len());
        for r in raw {
            let prior = previous.get(r.session_id.as_str()).copied();
            let (state, grace_deadline) = transition(r.raw_state, prior, now);
            if let Some(end) = grace_deadline {
                self.next_session_deadline =
                    Some(self.next_session_deadline.map_or(end, |t| t.min(end)));
            }

            live.push(LiveSession {
                host_display: r.host_display,
                host_identity: r.host_identity,
                session_id: r.session_id,
                pid: r.pid,
                exe_name: r.exe_name,
                exe_path: r.exe_path,
                endpoint_id: r.endpoint_id,
                volume: r.volume,
                meter: r.meter,
                state,
                grace_deadline,
            });
        }

        self.live = live;
        self.rebuild_aggregate();
        self.endpoint_meters_dirty = true;
    }

    pub(super) fn change_meter_focus(
        &mut self,
        window: MeterWindow,
        output_id: Option<String>,
        input_id: Option<String>,
    ) -> bool {
        let target = match window {
            MeterWindow::Workspace => &mut self.workspace,
            MeterWindow::Popover => &mut self.popover,
        };
        if target.output_id == output_id && target.input_id == input_id {
            return false;
        }
        *target = WindowMeters {
            output_id,
            input_id,
            ..WindowMeters::default()
        };
        self.endpoint_meters_dirty = true;
        true
    }

    /// 相同端点共用一次激活和读取。会话峰值同样只采样一次。
    pub(super) fn refresh_endpoint_meters(&mut self) {
        self.endpoint_meters_dirty = false;
        let mut errors: Vec<String> = Vec::new();
        let (ws, pop) = (&mut self.workspace, &mut self.popover);
        ws.output = activate_endpoint_meter(eRender, ws.output_id.as_deref(), &mut errors);
        ws.mic = activate_endpoint_meter(eCapture, ws.input_id.as_deref(), &mut errors);
        pop.output = if pop.output_id != ws.output_id {
            activate_endpoint_meter(eRender, pop.output_id.as_deref(), &mut errors)
        } else {
            None
        };
        pop.mic = if pop.input_id != ws.input_id {
            activate_endpoint_meter(eCapture, pop.input_id.as_deref(), &mut errors)
        } else {
            None
        };
        self.meter_error = if errors.is_empty() {
            None
        } else {
            Some(errors.join("；"))
        };
    }

    /// 平滑器按帧衰减，长时间停采后不能把历史峰值带到恢复首帧。
    pub(super) fn reset_meter_peaks(&mut self) {
        self.smoothers.by_hash.clear();
        self.workspace.smoothers = PeakSmoothers::new(PEAK_DECAY);
        self.popover.smoothers = PeakSmoothers::new(PEAK_DECAY);
    }

    /// 采一帧电平并经过轻量去抖平滑（纯热路径，无新分配或重枚举）。
    pub(super) fn sample_meters(&mut self, sample: &mut MeterSample) {
        self.sample_requested_meters(sample, MeterDemand::ALL);
    }

    pub(super) fn sample_requested_meters(
        &mut self,
        sample: &mut MeterSample,
        demand: MeterDemand,
    ) {
        let (ws, pop) = (&mut self.workspace, &mut self.popover);
        let (output, pop_output) = requested_peaks(
            demand.output,
            demand.popover_output,
            pop.output_id == ws.output_id,
            || endpoint_peak(&ws.output),
            || endpoint_peak(&pop.output),
        );
        let (mic, pop_mic) = requested_peaks(
            demand.mic,
            demand.popover_mic,
            pop.input_id == ws.input_id,
            || endpoint_peak(&ws.mic),
            || endpoint_peak(&pop.mic),
        );
        sample.demand = demand;
        (sample.output_peak, sample.mic_peak) = ws.smoothers.endpoints(output, mic);
        (sample.popover_output_peak, sample.popover_mic_peak) =
            pop.smoothers.endpoints(pop_output, pop_mic);

        sample.sessions.clear();
        if !demand.sessions {
            self.smoothers.by_hash.clear();
            return;
        }
        // 活跃集合只在聚合重建时变化。复用平滑器中的最新值，避免逐帧构建索引。
        for &(idx, hash) in &self.active_meters {
            self.smoothers.session(hash, self.live[idx].current_peak());
        }
        sample.sessions.extend(self.aggregated.iter().map(|row| {
            let peak = self.smoothers.group_peak(&row.child_hashes);
            (row.primary_hash, peak)
        }));
    }

    /// 更新应用黑名单集合并立即重建聚合视图，隐藏被屏蔽应用的会话。
    pub(super) fn set_blacklist(&mut self, blacklist: std::collections::HashSet<String>) {
        self.blacklist = blacklist;
        self.rebuild_aggregate();
    }

    fn is_blacklisted(&self, exe_name: Option<&str>) -> bool {
        if self.blacklist.is_empty() {
            return false;
        }
        let Some(name) = exe_name else {
            return false;
        };
        let key = crate::app_settings::normalize_blacklist_entry(name);
        !key.is_empty() && self.blacklist.contains(&key)
    }

    pub(super) fn set_bluetooth_source(&mut self, source: Option<(String, String)>) -> bool {
        if self.bluetooth_source == source {
            return false;
        }
        self.bluetooth_source = source;
        // 连接与 WASAPI 创建通知可能乱序，立即核对一次，之后仍由原有事件驱动刷新。
        self.refresh();
        if self.refresh_error.is_some() {
            self.rebuild_aggregate();
        }
        true
    }

    /// 在按进程聚合前分离蓝牙会话，否则托盘调音会同时改动其他系统服务。
    fn rebuild_aggregate(&mut self) {
        let hosts: Vec<_> = self.live.iter().filter_map(|s| Some(Candidate {
            id: &s.session_id,
            host: s.host_identity.as_ref(),
            display: s.host_display.as_deref()?,
            active: s.state == SessionState::Active,
        })).collect();
        let selected = self.bluetooth_matcher.select(
            self.bluetooth_source.as_ref().map(|(id, name)| (id.as_str(), name.as_str())),
            &hosts,
            Instant::now(),
        );
        let mut map: HashMap<(String, bool), Vec<&LiveSession>> = HashMap::new();
        self.active_meters.clear();
        for (idx, s) in self.live.iter().enumerate() {
            let is_bluetooth = selected.as_deref() == Some(s.session_id.as_str());
            if s.state == SessionState::Expired
                || is_current_app_process(s.pid, s.exe_name.as_deref())
                || (!is_bluetooth && self.is_blacklisted(s.exe_name.as_deref()))
            {
                continue;
            }
            if s.state == SessionState::Active {
                self.active_meters.push((idx, s.hash_id()));
            }
            let key = s
                .exe_name
                .clone()
                .unwrap_or_else(|| format!("PID {}", s.pid));
            map.entry((key, is_bluetooth)).or_default().push(s);
        }

        self.smoothers
            .prune(self.active_meters.iter().map(|&(_, hash)| hash));

        let mut rows: Vec<AggregatedApp> = map
            .into_iter()
            .map(|((exe, is_bluetooth), group)| {
                let primary = group
                    .iter()
                    .find(|s| s.state == SessionState::Active)
                    .or_else(|| group.iter().find(|s| s.state == SessionState::GracePeriod))
                    .or_else(|| group.iter().find(|s| s.current_mute()))
                    .copied()
                    .unwrap_or(group[0]);
                let state = if group.iter().any(|s| s.state == SessionState::Active) {
                    SessionState::Active
                } else if group.iter().any(|s| s.state == SessionState::GracePeriod) {
                    SessionState::GracePeriod
                } else {
                    SessionState::Inactive
                };
                let exe_readable = !exe.starts_with("PID ");
                let exe_path = group.iter().find_map(|s| s.exe_path.clone());
                let mut pids = Vec::with_capacity(group.len());
                for s in &group {
                    if s.pid > 0 && !pids.contains(&s.pid) {
                        pids.push(s.pid);
                    }
                }
                let render_endpoint_id = primary
                    .endpoint_id
                    .clone()
                    .or_else(|| group.iter().find_map(|s| s.endpoint_id.clone()));
                AggregatedApp {
                    bluetooth_source: if is_bluetooth { self.bluetooth_source.clone() } else { None },
                    exe_name: exe,
                    exe_path,
                    exe_readable,
                    primary_hash: primary.hash_id(),
                    pid: primary.pid,
                    pids,
                    volume: primary.current_volume(),
                    muted: primary.current_mute(),
                    session_count: group.len(),
                    state,
                    child_hashes: group.iter().map(|s| s.hash_id()).collect(),
                    child_volumes: group.iter().map(|s| s.current_volume()).collect(),
                    peak: group
                        .iter()
                        .map(|s| s.current_peak())
                        .fold(0.0f32, f32::max),
                    render_endpoint_id,
                }
            })
            .collect();

        rows.sort_by(|a, b| {
            a.state
                .sort_rank()
                .cmp(&b.state.sort_rank())
                .then_with(|| a.exe_name.to_lowercase().cmp(&b.exe_name.to_lowercase()))
                .then_with(|| b.bluetooth_source.is_some().cmp(&a.bluetooth_source.is_some()))
        });

        self.aggregated = rows;
    }

    pub(super) fn apps(&self) -> Vec<AggregatedApp> {
        self.aggregated.clone()
    }

    /// 计算当前聚合应用及进程 PID 集合的稳定指纹，用于零开销检测会话拓扑是否真正变更。
    pub(super) fn apps_signature(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix = |acc: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *acc ^= b as u64;
                *acc = acc.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for app in &self.aggregated {
            mix(&mut h, app.exe_name.as_bytes());
            mix(&mut h, &app.primary_hash.to_le_bytes());
            if let Some((id, name)) = &app.bluetooth_source {
                mix(&mut h, id.as_bytes());
                mix(&mut h, name.as_bytes());
            }
            // 同一个进程暂停或恢复后仍需唤醒列表消费者。
            mix(&mut h, &[app.state.sort_rank()]);
            mix(&mut h, &[0xff]);
            for &p in &app.pids {
                mix(&mut h, &p.to_le_bytes());
            }
            if let Some(ep) = app.render_endpoint_id.as_deref() {
                mix(&mut h, ep.as_bytes());
            }
            mix(&mut h, &[0xfe]);
        }
        h
    }

    fn target_hashes(&self, hash: u32) -> &[u32] {
        for row in &self.aggregated {
            if let Some(index) = row.child_hashes.iter().position(|&id| id == hash) {
                // 断开前排队的调音命令可能晚于解绑到达，宿主进程禁止跨会话写入。
                if row.exe_name.eq_ignore_ascii_case("svchost.exe") {
                    return &row.child_hashes[index..=index];
                }
                return &row.child_hashes;
            }
        }
        // 过期或已隐藏的会话可能仍在原始列表内，不能再用旧哈希操作。
        &[]
    }

    pub(super) fn prepare_volumes(&mut self, targets: &[(u32, f32)], ramps: &mut Vec<VolumeRamp>) {
        self.write_results.clear();
        let mut volumes = HashMap::with_capacity(targets.len());
        for &(hash, target) in targets {
            // 同一应用内多个子会话的命令按最后一次写入合并。
            for &child in self.target_hashes(hash) {
                volumes.insert(child, (hash, target));
            }
        }
        for (index, session) in self.live.iter().enumerate() {
            if let Some(&(request_hash, to)) = volumes.get(&session.hash_id()) {
                let success = self.write_results.entry(request_hash).or_insert(true);
                let Some(from) = session.read_volume() else {
                    *success = false;
                    crate::debug_log::warn("session", "读取会话音量失败，跳过本次调音");
                    continue;
                };
                ramps.push(VolumeRamp {
                    index,
                    request_hash,
                    from,
                    to,
                    mute: None,
                });
            }
        }
    }

    pub(super) fn prepare_mute(&mut self, hash: u32, mute: bool, ramps: &mut Vec<VolumeRamp>) {
        self.write_results.clear();
        let hashes = self.target_hashes(hash);
        let mut success = true;
        for (index, session) in self.live.iter().enumerate() {
            let id = session.hash_id();
            if !hashes.contains(&id) {
                continue;
            }
            let current = match session.read_volume() {
                Some(v) => v,
                // 读取失败时仍可只写静音标志，禁止凭空设定恢复音量。
                None if mute => 0.0,
                None => {
                    success = false;
                    crate::debug_log::warn("session", "读取会话音量失败，跳过取消静音");
                    continue;
                }
            };
            ramps.push(VolumeRamp::for_mute(index, hash, current, mute));
        }
        self.write_results.insert(hash, success && !ramps.is_empty());
    }

    pub(super) fn write_succeeded(&self, hash: u32) -> bool {
        self.write_results.get(&hash).copied().unwrap_or(false)
    }

    /// 每轮对所有子会话各写一步，整批完成后仅读回和发布一次。
    pub(super) fn advance_ramps(&mut self, ramps: &mut Vec<VolumeRamp>, step: u64) -> bool {
        ramps.retain(|ramp| {
            !ramp.apply(step, |action| {
                let ok = self.live[ramp.index].write(action);
                if !ok {
                    self.write_results.insert(ramp.request_hash, false);
                }
                ok
            })
        });
        if ramps.is_empty() {
            self.rebuild_aggregate();
            return true;
        }
        false
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        // 先显式释放全部 COM 指针，随后再销毁当前线程 COM 单元
        self.subscriptions = None;
        self.live.clear();
        self.workspace = WindowMeters::default();
        self.popover = WindowMeters::default();
        if self.com_owned {
            // SAFETY: 与 `SessionManager::new` 的 `CoInitializeEx` 严格配对。
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod meter_tests {
    use super::*;
    use windows::core::implement;
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation_Impl;

    // 以不同的固定峰值模拟两台设备，不接触本机已有的会话或默认设备。
    #[implement(IAudioMeterInformation)]
    struct TestMeter(f32);

    impl IAudioMeterInformation_Impl for TestMeter_Impl {
        fn GetPeakValue(&self) -> windows::core::Result<f32> {
            Ok(self.0)
        }
        fn GetMeteringChannelCount(&self) -> windows::core::Result<u32> {
            Ok(1)
        }
        fn GetChannelsPeakValues(&self, _: u32, _: *mut f32) -> windows::core::Result<()> {
            unreachable!()
        }
        fn QueryHardwareSupport(&self) -> windows::core::Result<u32> {
            Ok(0)
        }
    }

    #[test]
    fn only_requested_endpoints_are_read_once_even_when_shared() {
        for shared in [true, false] {
            for workspace in [true, false] {
                for popover in [true, false] {
                    let (mut a, mut b) = (0, 0);
                    let peaks = requested_peaks(
                        workspace,
                        popover,
                        shared,
                        || {
                            a += 1;
                            0.75
                        },
                        || {
                            b += 1;
                            0.25
                        },
                    );
                    assert_eq!(
                        peaks,
                        (
                            workspace.then_some(0.75),
                            popover.then_some(if shared { 0.75 } else { 0.25 })
                        )
                    );
                    assert_eq!(a, i32::from(workspace || (shared && popover)));
                    assert_eq!(b, i32::from(!shared && popover));
                }
            }
        }
    }

    #[test]
    fn switching_meter_sources_clears_stale_envelopes() {
        let mut mgr = SessionManager::empty();
        mgr.workspace.output = Some(TestMeter(0.25).into());
        mgr.workspace.smoothers.output(1.0);
        mgr.smoothers.session(3, 0.5);
        let mut sample = MeterSample::default();
        mgr.sample_requested_meters(
            &mut sample,
            MeterDemand {
                sessions: true,
                ..Default::default()
            },
        );
        assert_eq!(sample.output_peak, 0.0);
        mgr.sample_requested_meters(
            &mut sample,
            MeterDemand {
                output: true,
                ..Default::default()
            },
        );
        assert_eq!(sample.output_peak, 0.25);
        assert_eq!(mgr.smoothers.group_peak(&[3]), 0.0);
        assert!(sample.sessions.is_empty());
    }

    #[test]
    fn changing_focus_defers_endpoint_activation_until_a_reader_arrives() {
        let mut mgr = SessionManager::empty();
        assert!(!mgr.endpoint_meters_dirty);
        assert!(!mgr.change_meter_focus(MeterWindow::Workspace, None, None));
        assert!(!mgr.endpoint_meters_dirty);
        assert!(mgr.change_meter_focus(MeterWindow::Workspace, Some("A".into()), None));
        assert!(mgr.endpoint_meters_dirty);
        assert!(mgr.workspace.output.is_none());
        assert!(mgr.meter_error.is_none());
    }

    #[test]
    fn resuming_after_idle_drops_all_held_peaks_and_keeps_the_endpoints() {
        let mut mgr = SessionManager::empty();
        mgr.workspace.output_id = Some("B".into());
        mgr.workspace.output = Some(TestMeter(0.0).into());
        mgr.smoothers.session(42, 0.9);
        mgr.workspace.smoothers.output(1.0);
        mgr.popover.smoothers.mic(0.8);
        mgr.reset_meter_peaks();
        assert_eq!(mgr.workspace.output_id.as_deref(), Some("B"));
        assert!(mgr.workspace.output.is_some());
        assert_eq!(mgr.smoothers.group_peak(&[42]), 0.0);
        let mut sample = MeterSample::default();
        mgr.sample_meters(&mut sample);
        assert_eq!((sample.output_peak, sample.popover_mic_peak), (0.0, 0.0));
    }

    #[test]
    fn two_windows_keep_independent_endpoint_focus_and_peak_history() {
        let mut mgr = SessionManager::empty();
        let mut sample = MeterSample::default();
        assert!(mgr.change_meter_focus(MeterWindow::Workspace, Some("B".into()), None));
        mgr.workspace.output = Some(TestMeter(0.75).into());
        mgr.workspace.mic = Some(TestMeter(0.5).into());
        assert!(mgr.change_meter_focus(MeterWindow::Popover, Some("A".into()), None));
        mgr.popover.output = Some(TestMeter(0.25).into());
        mgr.sample_meters(&mut sample);
        assert_eq!(mgr.workspace.output_id.as_deref(), Some("B"));
        assert_eq!(mgr.popover.output_id.as_deref(), Some("A"));
        assert_eq!(
            (sample.output_peak, sample.popover_output_peak),
            (0.75, 0.25)
        );
        assert_eq!((sample.mic_peak, sample.popover_mic_peak), (0.5, 0.5));

        assert!(mgr.change_meter_focus(MeterWindow::Popover, Some("B".into()), None));
        mgr.sample_meters(&mut sample);
        assert_eq!(sample.popover_output_peak, 0.75);
        assert!(mgr.change_meter_focus(MeterWindow::Popover, Some("离线".into()), None));
        mgr.sample_meters(&mut sample);
        assert_eq!(
            (sample.output_peak, sample.popover_output_peak),
            (0.75, 0.0)
        );
    }
}

#[cfg(test)]
mod volume_tests {
    use super::*;
    use crate::runtime_util::lock_unpoison;
    use crate::session::dto::SessionSender;
    use std::sync::mpsc::{channel, Receiver};
    use windows::core::{implement, BOOL, GUID};
    use windows::Win32::Media::Audio::ISimpleAudioVolume_Impl;

    // 实现进程内音量接口，离线测试走真实聚合、斜坡和写入路径，不操作本机声音。
    #[implement(ISimpleAudioVolume)]
    struct TestVolume(std::sync::Mutex<(f32, bool)>, bool);

    impl ISimpleAudioVolume_Impl for TestVolume_Impl {
        fn SetMasterVolume(&self, value: f32, _: *const GUID) -> windows::core::Result<()> {
            if self.1 {
                return Err(windows::Win32::Foundation::E_FAIL.into());
            }
            lock_unpoison(&self.0).0 = value;
            Ok(())
        }

        fn GetMasterVolume(&self) -> windows::core::Result<f32> {
            Ok(lock_unpoison(&self.0).0)
        }

        fn SetMute(&self, value: BOOL, _: *const GUID) -> windows::core::Result<()> {
            if self.1 {
                return Err(windows::Win32::Foundation::E_FAIL.into());
            }
            lock_unpoison(&self.0).1 = value.as_bool();
            Ok(())
        }

        fn GetMute(&self) -> windows::core::Result<BOOL> {
            Ok(lock_unpoison(&self.0).1.into())
        }
    }

    fn host(id: &str) -> LiveSession {
        LiveSession {
            session_id: id.into(),
            host_display: Some(String::new()),
            host_identity: None,
            pid: 42,
            exe_name: Some("svchost.exe".into()),
            exe_path: None,
            endpoint_id: Some(format!("输出-{id}")),
            volume: TestVolume(std::sync::Mutex::new((0.8, false)), false).into(),
            meter: None,
            state: SessionState::Active,
            grace_deadline: None,
        }
    }

    #[test]
    fn missing_or_partially_failed_writes_do_not_confirm_success() {
        let mut mgr = SessionManager::empty();
        let mut first = host("主会话");
        first.exe_name = Some("播放器.exe".into());
        let mut broken = host("子会话");
        broken.exe_name = first.exe_name.clone();
        broken.volume = TestVolume(std::sync::Mutex::new((0.8, false)), true).into();
        let mut other = host("另一应用");
        other.exe_name = Some("音乐.exe".into());
        let (hash, ok, missing) = (first.hash_id(), other.hash_id(), host("已退出").hash_id());
        mgr.live.extend([first, broken, other]);
        mgr.rebuild_aggregate();
        let mut ramps = Vec::new();
        mgr.prepare_volumes(&[(hash, 0.25), (ok, 0.3), (missing, 0.4)], &mut ramps);
        assert!(mgr.advance_ramps(&mut ramps, LAST_STEP));
        assert!(!mgr.write_succeeded(hash));
        assert!(mgr.write_succeeded(ok));
        assert!(!mgr.write_succeeded(missing));
        assert_eq!(mgr.live[0].current_volume(), 0.25);
        assert_eq!(mgr.live[1].current_volume(), 0.8);
        mgr.prepare_mute(hash, true, &mut ramps);
        assert!(mgr.advance_ramps(&mut ramps, LAST_STEP));
        assert!(!mgr.write_succeeded(hash));
        mgr.prepare_mute(missing, true, &mut ramps);
        assert!(ramps.is_empty());
        assert!(!mgr.write_succeeded(missing));
        mgr.set_blacklist([crate::app_settings::normalize_blacklist_entry("音乐.exe")].into());
        mgr.prepare_volumes(&[(ok, 0.9)], &mut ramps);
        assert!(ramps.is_empty());
        assert!(!mgr.write_succeeded(ok));
        mgr.prepare_mute(ok, true, &mut ramps);
        assert!(ramps.is_empty());
        assert!(!mgr.write_succeeded(ok));
    }

    #[test]
    fn bluetooth_volume_and_mute_are_isolated_even_after_unbinding() {
        let mut mgr = SessionManager::empty();
        mgr.live.push(host("服务"));
        mgr.rebuild_aggregate();
        mgr.bluetooth_source = Some(("设备一".into(), "测试手机".into()));
        mgr.live.push(host("手机"));
        mgr.rebuild_aggregate();
        assert_eq!(mgr.aggregated.len(), 2);
        let phone = mgr.aggregated.iter().find(|a| a.bluetooth_source.is_some()).unwrap();
        let hash = phone.primary_hash;
        assert_eq!(phone.child_hashes, [hash]);
        assert_eq!(phone.render_endpoint_id.as_deref(), Some("输出-手机"));
        let mut ramps = Vec::new();
        mgr.prepare_volumes(&[(hash, 0.25)], &mut ramps);
        assert!(mgr.advance_ramps(&mut ramps, LAST_STEP));
        assert!(mgr.write_succeeded(hash));
        assert_eq!(mgr.live[1].current_volume(), 0.25);
        assert_eq!(mgr.live[0].current_volume(), 0.8);
        mgr.prepare_mute(hash, true, &mut ramps);
        assert!(mgr.advance_ramps(&mut ramps, LAST_STEP));
        assert!(mgr.write_succeeded(hash));
        assert!(mgr.live[1].current_mute());
        assert!(!mgr.live[0].current_mute());
        // 用户可能在旧版中隐藏过宿主进程，识别出的蓝牙音源仍应支持独立调音。
        mgr.set_blacklist([crate::app_settings::normalize_blacklist_entry("svchost.exe")].into());
        assert_eq!(mgr.aggregated.len(), 1);
        assert_eq!(mgr.aggregated[0].primary_hash, hash);
        mgr.set_blacklist(Default::default());
        mgr.bluetooth_source = None;
        mgr.rebuild_aggregate();
        assert_eq!(mgr.aggregated.len(), 1);
        mgr.prepare_volumes(&[(hash, 0.1)], &mut ramps);
        assert!(mgr.advance_ramps(&mut ramps, LAST_STEP));
        assert_eq!(mgr.live[0].current_volume(), 0.8);
    }

    fn receive_batch(rx: &Receiver<SessionCmd>) -> Vec<(u32, f32)> {
        let SessionCmd::SetVolumes(batch) = rx.try_recv().unwrap() else {
            panic!("预期收到音量批次");
        };
        let targets = std::mem::take(&mut *lock_unpoison(&batch)).targets;
        targets
    }

    #[test]
    fn volume_batch_preserves_last_write_order_and_barriers() {
        let (tx, rx) = channel();
        let sender = SessionSender::new(tx);
        for _ in 0..10_000 {
            sender.set_volume(1, 0.2);
            sender.set_volume(2, 0.3);
        }
        sender.set_volume(1, 1.5);
        sender.set_volume(2, f32::NAN);
        sender.send(SessionCmd::SetMute {
            hash: 1,
            mute: true,
            reply: None,
        });
        sender.set_volume(1, -0.5);
        sender.send(SessionCmd::Refresh);
        sender.set_volume(1, 0.7);
        assert_eq!(receive_batch(&rx), [(2, 0.3), (1, 1.0)]);
        assert!(matches!(
            rx.try_recv(),
            Ok(SessionCmd::SetMute {
                hash: 1,
                mute: true,
                ..
            })
        ));
        assert_eq!(receive_batch(&rx), [(1, 0.0)]);
        assert!(matches!(rx.try_recv(), Ok(SessionCmd::Refresh)));
        assert_eq!(receive_batch(&rx), [(1, 0.7)]);
        sender.set_volume(1, 0.8);
        assert_eq!(receive_batch(&rx), [(1, 0.8)]);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn full_batch_keeps_all_distinct_targets() {
        let (tx, rx) = channel();
        let sender = SessionSender::new(tx);
        for hash in 0..65 {
            sender.set_volume(hash, 0.4);
        }
        assert_eq!(receive_batch(&rx).len(), 64);
        assert_eq!(receive_batch(&rx), [(64, 0.4)]);
    }

    #[test]
    fn mute_and_unmute_preserve_zero_and_write_in_order() {
        use VolumeWrite::{Level, Mute};
        let actions = |volume, muted| {
            let ramp = VolumeRamp::for_mute(0, 1, volume, muted);
            let mut out = Vec::new();
            for step in 0..=LAST_STEP {
                if ramp.apply(step, |action| {
                    out.push(action);
                    true
                }) {
                    break;
                }
            }
            out
        };
        assert_eq!(actions(0.0, true), [Mute(true)]);
        assert_eq!(actions(0.0, false), [Mute(false)]);
        for volume in [0.0001, 0.7] {
            let down = actions(volume, true);
            assert!(down.ends_with(&[Level(0.0), Mute(true), Level(volume)]));
            let up = actions(volume, false);
            assert!(up.starts_with(&[Level(0.0), Mute(false)]));
            assert_eq!(up.last(), Some(&Level(volume)));
        }
        let ramp = VolumeRamp::for_mute(0, 1, 0.9, false);
        let mut writes = Vec::new();
        assert!(ramp.apply(0, |action| {
            writes.push(action);
            false
        }));
        assert_eq!(writes, [Level(0.0)], "归零失败时禁止解除静音");
    }

    #[test]
    fn ramp_is_monotonic_and_lands_on_exact_target() {
        for (from, to) in [(0.0, 1.0), (0.83, 0.0), (0.5, 0.5001)] {
            let ramp = VolumeRamp {
                index: 0,
                request_hash: 1,
                from,
                to,
                mute: None,
            };
            let mut last = from;
            for step in 0..=LAST_STEP {
                let (value, done) = ramp.sample(step);
                assert!((last.min(to)..=last.max(to)).contains(&value));
                if done {
                    assert_eq!(value, to);
                    assert_eq!(step, if to == 0.5001 { 0 } else { LAST_STEP });
                    break;
                }
                last = value;
            }
        }
    }

    /// 虚拟时钟只计算斜坡等待，忽略 COM 和系统调度开销。被覆盖的请求计至所在批次完成。
    #[test]
    fn volume_burst_virtual_latency() {
        for apps in [1u64, 4] {
            let (tx, rx) = channel();
            let sender = SessionSender::new(tx);
            let mut current = vec![0.5; apps as usize];
            let mut queued = Vec::new();
            let mut completed = Vec::new();
            let (mut sent, mut now, mut batches) = (0, 0, 0);
            while sent < 240 {
                now = now.max(sent * 2);
                let first = sent;
                while sent < 240 && sent * 2 <= now {
                    let target = if (sent / apps) % 2 == 0 { 0.9 } else { 0.1 };
                    sender.set_volume((sent % apps) as u32, target);
                    sent += 1;
                }
                let mut duration = 0;
                for (hash, to) in receive_batch(&rx) {
                    let index = hash as usize;
                    let ramp = VolumeRamp {
                        index,
                        request_hash: hash,
                        from: current[index],
                        to,
                        mute: None,
                    };
                    let step = (0..=LAST_STEP).find(|&i| ramp.sample(i).1).unwrap();
                    duration = duration.max(step * RAMP_INTERVAL.as_millis() as u64);
                    current[index] = ramp.sample(step).0;
                }
                for n in first..sent {
                    queued.push(now - n * 2);
                    completed.push(now + duration - n * 2);
                }
                now += duration;
                batches += 1;
            }
            assert!(current.iter().all(|&v| v == 0.1));
            queued.sort_unstable();
            completed.sort_unstable();
            // 旧逻辑中每应用 3 个子会话分别等待 15ms，每 2ms 来一条大幅变化命令。
            let old_queue = 227 * (3 * RAMP_MS - 2);
            println!(
                "{apps} 个应用，{batches} 批，排队 P95 {old_queue} -> {} ms，响应 P95 {} -> {} ms，排空 {now} ms",
                queued[227], old_queue + 3 * RAMP_MS, completed[227]
            );
            assert!(queued[227] <= RAMP_MS);
            assert!(completed[227] <= 2 * RAMP_MS);
        }
    }
}
