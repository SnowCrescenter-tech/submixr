//! 拷贝镜像引擎（Loopback Mirror）：捕获锁死设备或原生直出应用的音频并镜像输出至其余副设备。
//!
//! * Windows 11（Build >= 20348）：优先按目标进程树激活 `Process Loopback`，仅拷贝该应用自身声音；
//! * Windows 10（Build < 20348）或进程环回受限：自动无缝降级为物理主设备的 `Device Loopback`。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{run_render_thread_with_context, EndpointInfo};
use submixr_audio::format::AudioFormat;
use submixr_audio::loopback::{run_loopback_capture_loop, ActiveLoopbackKind, LoopbackSource};
use submixr_audio::rtrb::{Producer, RingBuffer};
use submixr_audio::{DRIFT_OBSERVE_INTERVAL_MS, SAMPLE_RATE};

use crate::app_routing::ResolvedTarget;
use crate::audio_common::{
    explain_audio_error, format_is_supported_for_render, is_target_endpoint, DELAY_LIMIT_MS,
};
use crate::matrix_engine::dsp::{BranchResampler, FeedDelayLine};
use crate::matrix_engine::runtime::{copy_f32_samples_to_wasapi_bytes, evaluate_render_step};
use crate::runtime_util::{lock_unpoison, sleep_interruptible};

const STEREO_CH: usize = 2;
const STREAM_FORMAT: AudioFormat = AudioFormat::float32_stereo();
const MONITOR_SLICE: Duration = Duration::from_millis(20);

/// 单个镜像副设备输出配置。
#[derive(Debug, Clone, PartialEq)]
pub struct MirrorTargetSpec {
    pub endpoint_id: String,
    pub label: String,
    pub gain: f32,
    pub delay_ms: i32,
}

/// 单个应用的拷贝镜像任务计划。
#[derive(Debug, Clone, PartialEq)]
pub struct MirrorTaskSpec {
    pub exe_key: String,
    pub exe_name: String,
    pub target_pid: u32,
    pub source_endpoint_id: Option<String>,
    pub prefer_process_loopback: bool,
    pub targets: Vec<MirrorTargetSpec>,
}

/// 镜像引擎计划：`归一化 exe_key -> 镜像任务`。
pub type MirrorPlan = BTreeMap<String, MirrorTaskSpec>;

/// 单个镜像任务对外状态快照。
#[derive(Debug, Clone, Default)]
pub struct MirrorTaskStatus {
    pub backend: Option<String>,
    pub active: bool,
    pub last_error: Option<String>,
}

/// 从期望目标列表中剔除当前正在原生直出的物理主设备，确保绝不二次渲染产生回声。
#[must_use]
pub fn resolve_mirror_secondary_targets(
    targets: &[ResolvedTarget],
    source_endpoint_id: Option<&str>,
) -> Vec<ResolvedTarget> {
    let Some(src) = source_endpoint_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return targets.to_vec();
    };
    targets
        .iter()
        .filter(|t| !t.endpoint_id.eq_ignore_ascii_case(src))
        .cloned()
        .collect()
}

fn cap_samples_for_ms(buffer_ms: u32) -> usize {
    let clamped = buffer_ms.clamp(80, 400);
    ((SAMPLE_RATE as usize / 1000) * clamped as usize * STEREO_CH)
        .max(STREAM_FORMAT.frames_for_ms(80) * STEREO_CH)
}

struct MirrorRenderBranch {
    endpoint_id: String,
    gain: f32,
    delay_ms: i32,
    cap_samples: usize,
    fill_samples: Arc<AtomicU32>,
    primed: Arc<AtomicBool>,
    drift_reset_needed: Arc<AtomicBool>,
    producer: Producer<f32>,
    delay_line: FeedDelayLine,
    resampler: BranchResampler,
    drift: DriftCompensator,
    last_drift_tick: Instant,
    render_handle: Option<JoinHandle<()>>,
}

struct MirrorTaskRuntime {
    spec: MirrorTaskSpec,
    buffer_ms: u32,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<MirrorTaskStatus>>,
    branches: Arc<Mutex<Vec<MirrorRenderBranch>>>,
    capture_handle: Option<JoinHandle<()>>,
}

impl MirrorTaskRuntime {
    fn start(spec: MirrorTaskSpec, buffer_ms: u32, endpoints: &[EndpointInfo]) -> Self {
        let clamped_ms = buffer_ms.clamp(80, 400);
        let cap_samples = cap_samples_for_ms(clamped_ms);
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(MirrorTaskStatus::default()));

        let mut branches = Vec::new();
        for target in &spec.targets {
            let Some(ep) = endpoints
                .iter()
                .find(|e| e.device.endpoint_id == target.endpoint_id)
            else {
                crate::debug_log::warn(
                    "mirror",
                    format!(
                        "镜像副设备「{}」当前未在线，已跳过：{}",
                        target.label, target.endpoint_id
                    ),
                );
                continue;
            };
            if !is_target_endpoint(ep.name()) || !format_is_supported_for_render(ep.mix_format) {
                continue;
            }
            if let Some(branch) = Self::spawn_render_branch(target, clamped_ms, cap_samples, &stop) {
                branches.push(branch);
            }
        }

        let branches_arc = Arc::new(Mutex::new(branches));
        let stop_cap = Arc::clone(&stop);
        let status_cap = Arc::clone(&status);
        let branches_cap = Arc::clone(&branches_arc);
        let spec_cap = spec.clone();

        let capture_handle = std::thread::Builder::new()
            .name(format!(
                "submixr-mir-{}",
                spec.exe_name.chars().take(12).collect::<String>()
            ))
            .spawn(move || {
                run_capture_worker(spec_cap, stop_cap, status_cap, branches_cap);
            })
            .ok();

        Self {
            spec,
            buffer_ms: clamped_ms,
            stop,
            status,
            branches: branches_arc,
            capture_handle,
        }
    }

    fn spawn_render_branch(
        target: &MirrorTargetSpec,
        buffer_ms: u32,
        cap_samples: usize,
        stop: &Arc<AtomicBool>,
    ) -> Option<MirrorRenderBranch> {
        let (producer, mut consumer) = RingBuffer::<f32>::new(cap_samples);
        let fill_samples = Arc::new(AtomicU32::new(0));
        let primed = Arc::new(AtomicBool::new(false));
        let drift_reset_needed = Arc::new(AtomicBool::new(false));

        let preroll_frames =
            ((buffer_ms as usize / 2).clamp(30, 70)) * (SAMPLE_RATE as usize / 1000);
        let preroll_samples = (preroll_frames * STEREO_CH).min(cap_samples * 3 / 4);
        let reprime_samples =
            (preroll_samples / 2).max((SAMPLE_RATE as usize / 1000) * 20 * STEREO_CH);

        let ep_id = target.endpoint_id.clone();
        let label = target.label.clone();
        let stop_t = Arc::clone(stop);
        let fill_t = Arc::clone(&fill_samples);
        let primed_t = Arc::clone(&primed);
        let drift_reset_t = Arc::clone(&drift_reset_needed);

        let handle = std::thread::Builder::new()
            .name(format!(
                "submixr-mrout-{}",
                label.chars().take(10).collect::<String>()
            ))
            .spawn(move || {
                let mut is_primed = false;
                let mut active_preroll = preroll_samples;
                let mut dry_streak = 0u32;
                const RECONNECT_DELAYS: &[u64] = &[0, 400, 1_200];

                for delay in RECONNECT_DELAYS {
                    if *delay > 0 {
                        sleep_interruptible(&stop_t, Duration::from_millis(*delay), MONITOR_SLICE);
                    }
                    if stop_t.load(Ordering::Acquire) {
                        return;
                    }
                    let disconnected = Arc::new(AtomicBool::new(false));
                    let res = run_render_thread_with_context(
                        &ep_id,
                        STREAM_FORMAT,
                        Arc::clone(&stop_t),
                        disconnected,
                        |_| {},
                        |out, ctx| {
                            let max_frames = out.len() / 8;
                            if max_frames == 0 {
                                return 0;
                            }
                            let avail_samples = (consumer.slots() / STEREO_CH) * STEREO_CH;
                            let max_samples = max_frames * STEREO_CH;
                            let was_primed = is_primed;

                            let step = evaluate_render_step(
                                &mut is_primed,
                                &mut active_preroll,
                                &mut dry_streak,
                                avail_samples,
                                max_samples,
                                ctx.padding_frames,
                                reprime_samples,
                            );
                            if !was_primed && is_primed {
                                primed_t.store(true, Ordering::Release);
                            }
                            if step.should_read_samples == 0 {
                                fill_t.store(avail_samples as u32, Ordering::Relaxed);
                                if step.reset_to_reprime {
                                    primed_t.store(false, Ordering::Release);
                                    drift_reset_t.store(true, Ordering::Release);
                                }
                                return 0;
                            }

                            let taken = copy_f32_samples_to_wasapi_bytes(
                                &mut consumer,
                                out,
                                step.should_read_samples,
                            );
                            fill_t.store(avail_samples.saturating_sub(taken) as u32, Ordering::Relaxed);
                            taken * 4
                        },
                    );
                    match res {
                        Ok(()) => {
                            if stop_t.load(Ordering::Acquire) {
                                return;
                            }
                            is_primed = false;
                            active_preroll = reprime_samples;
                            dry_streak = 0;
                            primed_t.store(false, Ordering::Release);
                            drift_reset_t.store(true, Ordering::Release);
                        }
                        Err(e) => {
                            crate::debug_log::warn(
                                "mirror",
                                format!("镜像副设备「{label}」渲染异常：{}", explain_audio_error(&e)),
                            );
                        }
                    }
                }
            })
            .ok()?;

        Some(MirrorRenderBranch {
            endpoint_id: target.endpoint_id.clone(),
            gain: target.gain.clamp(0.0, 1.0),
            delay_ms: target.delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS),
            cap_samples,
            fill_samples,
            primed,
            drift_reset_needed,
            producer,
            delay_line: FeedDelayLine::new(target.delay_ms),
            resampler: BranchResampler::new(),
            drift: DriftCompensator::new(1),
            last_drift_tick: Instant::now(),
            render_handle: Some(handle),
        })
    }

    fn update_params_in_place(&mut self, next_spec: &MirrorTaskSpec) {
        self.spec.targets = next_spec.targets.clone();
        let mut guard = lock_unpoison(&self.branches);
        for b in guard.iter_mut() {
            if let Some(t) = next_spec
                .targets
                .iter()
                .find(|t| t.endpoint_id == b.endpoint_id)
            {
                b.gain = t.gain.clamp(0.0, 1.0);
                b.delay_ms = t.delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
                b.delay_line.set_delay_ms(b.delay_ms);
            }
        }
    }

    fn same_topology(&self, other: &MirrorTaskSpec, buffer_ms: u32) -> bool {
        if self.buffer_ms != buffer_ms.clamp(80, 400) {
            return false;
        }
        if self.spec.target_pid != other.target_pid
            || self.spec.source_endpoint_id != other.source_endpoint_id
            || self.spec.prefer_process_loopback != other.prefer_process_loopback
            || self.spec.targets.len() != other.targets.len()
        {
            return false;
        }
        self.spec
            .targets
            .iter()
            .zip(other.targets.iter())
            .all(|(a, b)| a.endpoint_id == b.endpoint_id)
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.capture_handle.take() {
            let _ = h.join();
        }
        let mut guard = lock_unpoison(&self.branches);
        for b in guard.iter_mut() {
            if let Some(h) = b.render_handle.take() {
                let _ = h.join();
            }
        }
        guard.clear();
    }
}

impl Drop for MirrorTaskRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_capture_worker(
    spec: MirrorTaskSpec,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<MirrorTaskStatus>>,
    branches: Arc<Mutex<Vec<MirrorRenderBranch>>>,
) {
    let source = if spec.prefer_process_loopback && spec.target_pid > 0 {
        LoopbackSource::ProcessTree {
            pid: spec.target_pid,
        }
    } else if let Some(ep) = spec.source_endpoint_id.as_ref() {
        LoopbackSource::RenderEndpoint {
            endpoint_id: ep.clone(),
        }
    } else {
        let msg = "无法确定拷贝镜像源设备或进程 ID".to_string();
        let mut st = lock_unpoison(&status);
        st.active = false;
        st.last_error = Some(msg);
        return;
    };

    let mut accum: Vec<f32> = Vec::with_capacity(2048);
    let mut resampled: Vec<f32> = Vec::with_capacity(2048);
    let drift_interval = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);

    while !stop.load(Ordering::Acquire) {
        let exe_name = spec.exe_name.clone();
        let status_cb = Arc::clone(&status);
        let branches_cb = Arc::clone(&branches);

        let res = run_loopback_capture_loop(
            &source,
            spec.source_endpoint_id.as_deref(),
            Arc::clone(&stop),
            move |kind: ActiveLoopbackKind, fmt| {
                crate::debug_log::info(
                    "mirror",
                    format!(
                        "已启动应用 {} 的拷贝镜像捕获（模式={}, 格式={}）",
                        exe_name,
                        kind.as_str(),
                        fmt
                    ),
                );
                let mut st = lock_unpoison(&status_cb);
                st.backend = Some(kind.as_str().to_string());
                st.active = true;
                st.last_error = None;
            },
            |pcm_f32: &[f32]| {
                let aligned = (pcm_f32.len() / STEREO_CH) * STEREO_CH;
                if aligned == 0 {
                    return;
                }
                let src = &pcm_f32[..aligned];
                let mut list = lock_unpoison(&branches_cb);
                for b in list.iter_mut() {
                    if b.gain <= 0.0001 {
                        continue;
                    }
                    if b.drift_reset_needed.swap(false, Ordering::AcqRel) {
                        b.drift.reset(0);
                    }
                    if b.last_drift_tick.elapsed() >= drift_interval {
                        b.last_drift_tick = Instant::now();
                        if b.primed.load(Ordering::Acquire) && b.cap_samples > 0 {
                            let fill = b.fill_samples.load(Ordering::Relaxed) as f32
                                / b.cap_samples as f32;
                            b.drift.observe(0, fill);
                        }
                    }

                    accum.clear();
                    accum.resize(aligned, 0.0);
                    b.delay_line.accumulate(src, b.gain, &mut accum);
                    for s in accum.iter_mut() {
                        *s = if s.is_finite() {
                            s.clamp(-1.0, 1.0)
                        } else {
                            0.0
                        };
                    }

                    let ratio = b.drift.target_ratio(0);
                    b.resampler.process(&accum, ratio, &mut resampled);

                    let out_aligned = (resampled.len() / STEREO_CH) * STEREO_CH;
                    if out_aligned == 0 {
                        continue;
                    }
                    let free = (b.producer.slots() / STEREO_CH) * STEREO_CH;
                    let to_write = out_aligned.min(free);
                    if to_write > 0 {
                        if let Ok(chunk) = b.producer.write_chunk_uninit(to_write) {
                            chunk.fill_from_iter(resampled[..to_write].iter().copied());
                        }
                    }
                    let fill = b.cap_samples.saturating_sub(b.producer.slots());
                    b.fill_samples.store(fill as u32, Ordering::Relaxed);
                }
            },
        );

        if stop.load(Ordering::Acquire) {
            break;
        }
        match res {
            Ok(()) => break,
            Err(e) => {
                let msg = explain_audio_error(&e);
                crate::debug_log::warn(
                    "mirror",
                    format!("应用 {} 拷贝镜像捕获中断，600ms 后重连：{msg}", spec.exe_name),
                );
                {
                    let mut st = lock_unpoison(&status);
                    st.active = false;
                    st.last_error = Some(msg);
                }
                sleep_interruptible(&stop, Duration::from_millis(600), MONITOR_SLICE);
            }
        }
    }
}

/// 全局拷贝镜像引擎（线程安全，挂载于 `AppState`）。
pub struct MirrorEngine {
    inner: Mutex<MirrorInner>,
}

struct MirrorInner {
    buffer_ms: u32,
    tasks: HashMap<String, MirrorTaskRuntime>,
}

impl Default for MirrorEngine {
    fn default() -> Self {
        Self::new(140)
    }
}

impl MirrorEngine {
    /// 创建拷贝镜像引擎实例。
    #[must_use]
    pub fn new(buffer_ms: u32) -> Self {
        Self {
            inner: Mutex::new(MirrorInner {
                buffer_ms: buffer_ms.clamp(80, 400),
                tasks: HashMap::new(),
            }),
        }
    }

    /// 增量应用镜像计划，热更新增益/延迟，仅重建源或目标拓扑变更的任务。
    pub fn apply_plan(&self, plan: MirrorPlan, endpoints: &[EndpointInfo], buffer_ms: u32) {
        let clamped_ms = buffer_ms.clamp(80, 400);
        let mut to_stop = Vec::new();
        let mut to_start = Vec::new();

        {
            let mut g = lock_unpoison(&self.inner);
            g.buffer_ms = clamped_ms;

            let remove_keys: Vec<String> = g
                .tasks
                .keys()
                .filter(|k| !plan.contains_key(*k))
                .cloned()
                .collect();
            for k in remove_keys {
                if let Some(rt) = g.tasks.remove(&k) {
                    to_stop.push(rt);
                }
            }

            for (key, spec) in plan {
                if spec.targets.is_empty() {
                    if let Some(rt) = g.tasks.remove(&key) {
                        to_stop.push(rt);
                    }
                    continue;
                }
                if let Some(existing) = g.tasks.get_mut(&key) {
                    if existing.same_topology(&spec, clamped_ms) {
                        existing.update_params_in_place(&spec);
                        continue;
                    }
                    if let Some(old) = g.tasks.remove(&key) {
                        to_stop.push(old);
                    }
                }
                to_start.push((key, spec));
            }
        }

        for mut rt in to_stop {
            rt.stop();
        }

        if to_start.is_empty() {
            return;
        }

        let started: Vec<(String, MirrorTaskRuntime)> = to_start
            .into_iter()
            .map(|(k, spec)| (k, MirrorTaskRuntime::start(spec, clamped_ms, endpoints)))
            .collect();

        let mut g = lock_unpoison(&self.inner);
        for (k, rt) in started {
            if let Some(mut prev) = g.tasks.insert(k, rt) {
                prev.stop();
            }
        }
    }

    /// 运行期更新缓冲档位（同步重置现存镜像任务）。
    pub fn set_buffer_ms(&self, buffer_ms: u32, endpoints: &[EndpointInfo]) {
        let clamped_ms = buffer_ms.clamp(80, 400);
        let old_tasks: Vec<(String, MirrorTaskSpec)> = {
            let mut g = lock_unpoison(&self.inner);
            if g.buffer_ms == clamped_ms {
                return;
            }
            g.buffer_ms = clamped_ms;
            if g.tasks.is_empty() {
                return;
            }
            let mut old = std::mem::take(&mut g.tasks);
            old.drain()
                .map(|(k, mut rt)| {
                    let spec = rt.spec.clone();
                    rt.stop();
                    (k, spec)
                })
                .collect()
        };

        let rebuilt: Vec<(String, MirrorTaskRuntime)> = old_tasks
            .into_iter()
            .map(|(k, spec)| (k, MirrorTaskRuntime::start(spec, clamped_ms, endpoints)))
            .collect();
        let mut g = lock_unpoison(&self.inner);
        for (k, rt) in rebuilt {
            if let Some(mut prev) = g.tasks.insert(k, rt) {
                prev.stop();
            }
        }
    }

    /// 查询某应用当前的镜像运行状态。
    #[must_use]
    pub fn status_for(&self, exe_key: &str) -> Option<MirrorTaskStatus> {
        let g = lock_unpoison(&self.inner);
        g.tasks
            .get(exe_key)
            .map(|rt| lock_unpoison(&rt.status).clone())
    }

    /// 停止全部镜像捕获与渲染任务。
    pub fn stop(&self) {
        let mut old: Vec<MirrorTaskRuntime> = {
            let mut g = lock_unpoison(&self.inner);
            std::mem::take(&mut g.tasks).into_values().collect()
        };
        for rt in &mut old {
            rt.stop();
        }
    }
}

impl Drop for MirrorEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, label: &str) -> ResolvedTarget {
        ResolvedTarget {
            endpoint_id: id.to_string(),
            label: label.to_string(),
            gain: 0.8,
            muted: false,
            delay_ms: 0,
            is_fallback: false,
            online: true,
        }
    }

    #[test]
    fn resolve_mirror_secondary_targets_excludes_primary_source_case_insensitively() {
        let targets = vec![
            target("{0.0.0.00000000}.{AAA}", "主耳机"),
            target("{0.0.0.00000000}.{BBB}", "副音箱"),
        ];
        let sec = resolve_mirror_secondary_targets(&targets, Some("{0.0.0.00000000}.{aaa}"));
        assert_eq!(sec.len(), 1);
        assert_eq!(sec[0].endpoint_id, "{0.0.0.00000000}.{BBB}");
    }
}
