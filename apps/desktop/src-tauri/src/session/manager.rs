//! COM 专属会话状态管理：缓存会话集合、按应用聚合、15ms 斜坡调音与热路径电平采集。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eCapture, eRender, ISimpleAudioVolume};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::platform::process::is_current_app_process;

use super::dto::{AggregatedApp, MeterSample, SessionState, INACTIVE_GRACE, RAMP_MS};
use super::smoother::{PeakSmoothers, PEAK_DECAY};
use super::wasapi_enum::{activate_endpoint_meter, enumerate_sessions, RawSessionState};

/// 活动会话实体（仅存在于专属 COM 线程）。
pub(super) struct LiveSession {
    session_id: String,
    pid: u32,
    exe_name: Option<String>,
    exe_path: Option<String>,
    endpoint_id: Option<String>,
    volume: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
    state: SessionState,
    last_active: Option<Instant>,
}

impl LiveSession {
    fn current_volume(&self) -> f32 {
        // SAFETY: 在 COM 所属线程内只读标量查询。
        unsafe { self.volume.GetMasterVolume().unwrap_or(1.0) }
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

    /// 带 15ms 线性斜坡设置音量，微小微调直写以免拖动队列阻塞。
    fn set_volume_ramped(&self, target: f32) {
        let target = target.clamp(0.0, 1.0);
        let start = self.current_volume();
        let diff = (target - start).abs();
        if diff < 0.001 {
            return;
        }
        if diff < 0.08 {
            // SAFETY: 单次标量写入。
            unsafe {
                let _ = self.volume.SetMasterVolume(target, std::ptr::null());
            }
            return;
        }
        let steps = (RAMP_MS / 3).max(1);
        let delta = (target - start) / steps as f32;
        let mut cur = start;
        for _ in 0..steps {
            cur += delta;
            // SAFETY: 分步渐变标量写入。
            unsafe {
                let _ = self
                    .volume
                    .SetMasterVolume(cur.clamp(0.0, 1.0), std::ptr::null());
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        // SAFETY: 收尾精确对齐目标浮点值。
        unsafe {
            let _ = self.volume.SetMasterVolume(target, std::ptr::null());
        }
    }

    fn set_mute_ramped(&self, mute: bool) {
        if mute {
            let restore_vol = self.current_volume();
            if restore_vol > 0.001 {
                self.set_volume_ramped(0.0);
            }
            // SAFETY: 渐降静音后写入静音状态标志，并写回原音量以便取消静音时恢复真实响度。
            unsafe {
                let _ = self.volume.SetMute(true, std::ptr::null());
                if restore_vol > 0.001 {
                    let _ = self
                        .volume
                        .SetMasterVolume(restore_vol.clamp(0.0, 1.0), std::ptr::null());
                }
            }
        } else {
            let current = self.current_volume();
            let target_vol = if current <= 0.001 { 1.0 } else { current };
            // SAFETY: 先归零并解除静音标记，随后斜坡恢复原音量。
            unsafe {
                let _ = self.volume.SetMasterVolume(0.0, std::ptr::null());
                let _ = self.volume.SetMute(false, std::ptr::null());
            }
            self.set_volume_ramped(target_vol);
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

/// 会话管理器（COM 指针全部驻留本结构内部，严禁跨线程传递）。
pub struct SessionManager {
    pub(super) live: Vec<LiveSession>,
    aggregated: Vec<AggregatedApp>,
    pid_cache: HashMap<u32, (String, Option<String>)>,
    com_owned: bool,
    pub(super) last_refresh_us: u64,
    output_meter: Option<IAudioMeterInformation>,
    mic_meter: Option<IAudioMeterInformation>,
    pub(super) focus_output_id: Option<String>,
    pub(super) focus_input_id: Option<String>,
    pub(super) meter_error: Option<String>,
    pub(super) refresh_error: Option<String>,
    smoothers: PeakSmoothers,
    active_meters: Vec<(usize, u32)>,
    blacklist: std::collections::HashSet<String>,
}

impl SessionManager {
    /// 初始化 COM 单元并执行首次会话与端点枚举。
    pub(super) fn new() -> Self {
        // SAFETY: 专属线程内以 MTA 初始化 COM；返回 S_FALSE 同样配对释放。
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_owned = hr.is_ok();

        let mut mgr = Self {
            live: Vec::new(),
            aggregated: Vec::new(),
            pid_cache: HashMap::new(),
            com_owned,
            last_refresh_us: 0,
            output_meter: None,
            mic_meter: None,
            focus_output_id: None,
            focus_input_id: None,
            meter_error: None,
            refresh_error: None,
            smoothers: PeakSmoothers::new(PEAK_DECAY),
            active_meters: Vec::new(),
            blacklist: std::collections::HashSet::new(),
        };
        mgr.refresh();
        mgr
    }

    /// 重新执行全量 WASAPI 会话枚举并刷新聚合视图与端点电平表。
    pub(super) fn refresh(&mut self) {
        let t0 = Instant::now();
        // 启动时音频服务或默认设备可能尚未就绪。保留管理器和用户设置，后续刷新可自行恢复。
        let raw = match enumerate_sessions(&mut self.pid_cache) {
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
            .filter_map(|s| s.last_active.map(|t| (s.session_id.as_str(), t)))
            .collect();
        let mut live: Vec<LiveSession> = Vec::with_capacity(raw.len());
        for r in raw {
            let prev_active = previous.get(r.session_id.as_str()).copied();

            let (state, last_active) = match r.raw_state {
                RawSessionState::Active => (SessionState::Active, Some(now)),
                RawSessionState::Inactive => match prev_active {
                    Some(t) if now.duration_since(t) <= INACTIVE_GRACE => {
                        (SessionState::GracePeriod, Some(t))
                    }
                    _ => (SessionState::Inactive, prev_active),
                },
            };

            live.push(LiveSession {
                session_id: r.session_id,
                pid: r.pid,
                exe_name: r.exe_name,
                exe_path: r.exe_path,
                endpoint_id: r.endpoint_id,
                volume: r.volume,
                meter: r.meter,
                state,
                last_active,
            });
        }

        self.live = live;
        self.rebuild_aggregate();
        self.refresh_endpoint_meters();
    }

    /// 重建物理渲染与采集端点的缓存 meter 接口。
    pub(super) fn refresh_endpoint_meters(&mut self) {
        let mut errors: Vec<String> = Vec::new();
        self.output_meter = activate_endpoint_meter(
            eRender,
            self.focus_output_id.as_deref(),
            &mut errors,
        );
        self.mic_meter = activate_endpoint_meter(
            eCapture,
            self.focus_input_id.as_deref(),
            &mut errors,
        );
        self.meter_error = if errors.is_empty() {
            None
        } else {
            Some(errors.join("；"))
        };
    }

    /// 采一帧电平并经过轻量去抖平滑（纯热路径，无新分配或重枚举）。
    pub(super) fn sample_meters(&mut self, sample: &mut MeterSample) {
        let output = self
            .output_meter
            .as_ref()
            .map(|m| unsafe { m.GetPeakValue().unwrap_or(0.0) })
            .unwrap_or(0.0);
        let mic = self
            .mic_meter
            .as_ref()
            .map(|m| unsafe { m.GetPeakValue().unwrap_or(0.0) })
            .unwrap_or(0.0);

        // 活跃集合只在聚合重建时变化。复用平滑器中的最新值，避免逐帧构建索引。
        for &(idx, hash) in &self.active_meters {
            self.smoothers.session(hash, self.live[idx].current_peak());
        }
        sample.sessions.clear();
        sample.sessions.extend(self.aggregated.iter().map(|row| {
            let peak = self.smoothers.group_peak(&row.child_hashes);
            (row.primary_hash, peak)
        }));
        sample.output_peak = self.smoothers.output(output);
        sample.mic_peak = self.smoothers.mic(mic);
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

    /// 按 executable 名把同应用会话聚合成一行展示视图。
    fn rebuild_aggregate(&mut self) {
        let mut map: HashMap<String, Vec<&LiveSession>> = HashMap::new();
        self.active_meters.clear();
        for (idx, s) in self.live.iter().enumerate() {
            if s.state == SessionState::Expired
                || is_current_app_process(s.pid, s.exe_name.as_deref())
                || self.is_blacklisted(s.exe_name.as_deref())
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
            map.entry(key).or_default().push(s);
        }

        self.smoothers.prune(self.active_meters.iter().map(|&(_, hash)| hash));

        let mut rows: Vec<AggregatedApp> = map
            .into_iter()
            .map(|(exe, group)| {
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
                    peak: group.iter().map(|s| s.current_peak()).fold(0.0f32, f32::max),
                    render_endpoint_id,
                }
            })
            .collect();

        rows.sort_by(|a, b| {
            a.state
                .sort_rank()
                .cmp(&b.state.sort_rank())
                .then_with(|| a.exe_name.to_lowercase().cmp(&b.exe_name.to_lowercase()))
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

    fn collect_target_hashes(&self, hash: u32) -> Vec<u32> {
        if let Some(row) = self
            .aggregated
            .iter()
            .find(|a| a.primary_hash == hash || a.child_hashes.contains(&hash))
        {
            if !row.child_hashes.is_empty() {
                return row.child_hashes.clone();
            }
        }
        vec![hash]
    }

    pub(super) fn set_volume(&mut self, hash: u32, target: f32) {
        let hashes = self.collect_target_hashes(hash);
        let mut touched = false;
        for s in &self.live {
            if hashes.contains(&s.hash_id()) {
                s.set_volume_ramped(target);
                touched = true;
            }
        }
        if touched {
            self.rebuild_aggregate();
        }
    }

    pub(super) fn set_mute(&mut self, hash: u32, mute: bool) {
        let hashes = self.collect_target_hashes(hash);
        let mut touched = false;
        for s in &self.live {
            if hashes.contains(&s.hash_id()) {
                s.set_mute_ramped(mute);
                touched = true;
            }
        }
        if touched {
            self.rebuild_aggregate();
        }
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        // 先显式释放全部 COM 指针，随后再销毁当前线程 COM 单元
        self.live.clear();
        self.output_meter = None;
        self.mic_meter = None;
        if self.com_owned {
            // SAFETY: 与 `SessionManager::new` 的 `CoInitializeEx` 严格配对。
            unsafe { CoUninitialize() };
        }
    }
}
