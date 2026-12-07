//! 矩阵引擎共享内部状态与 200ms PI 漂移闭环监控线程。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use submixr_audio::registry::DeviceRegistry;

use crate::audio_common::BranchState;
use crate::runtime_util::lock_unpoison;

use super::dto::{MatrixPlan, DIAG_LOG_INTERVAL, MONITOR_SLICE, MONITOR_TICK};
use super::puller::lock_device_buffered;
use super::runtime::{read_branch_state, set_branch_state, PhysOutRuntime};

pub(super) struct MatrixInner {
    pub(super) registry: Option<Arc<DeviceRegistry>>,
    pub(super) buffer_ms: u32,
    pub(super) plan: MatrixPlan,
    pub(super) outputs: BTreeMap<String, PhysOutRuntime>,
}

/// 200ms 状态提升、PI 漂移闭环监控与诊断日志采样（无激活物理输出时彻底 0 Hz 阻塞休眠）。
pub(super) fn run_monitor_loop(
    inner: Arc<Mutex<MatrixInner>>,
    stop: Arc<AtomicBool>,
    outputs_active: Arc<AtomicBool>,
    wake: Arc<(Mutex<()>, Condvar)>,
) {
    let mut last_tick = Instant::now();
    let mut last_diag = Instant::now();
    let mut prev_events: HashMap<String, (u64, u64)> = HashMap::new();

    while !stop.load(Ordering::Acquire) {
        if !outputs_active.load(Ordering::Acquire) {
            prev_events.clear();
            let g = wake.0.lock().unwrap_or_else(|p| p.into_inner());
            drop(
                wake.1
                    .wait_while(g, |_| {
                        !stop.load(Ordering::Acquire) && !outputs_active.load(Ordering::Acquire)
                    })
                    .unwrap_or_else(|p| p.into_inner()),
            );
            last_tick = Instant::now();
            continue;
        }

        if let Ok(g) = wake.0.lock() {
            drop(
                wake.1
                    .wait_timeout(g, MONITOR_TICK)
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        if last_tick.elapsed() < MONITOR_SLICE {
            continue;
        }
        last_tick = Instant::now();

        let do_periodic_log = last_diag.elapsed() >= DIAG_LOG_INTERVAL;
        if do_periodic_log {
            last_diag = Instant::now();
        }

        let mut g = lock_unpoison(&inner);

        let mut active_cable_indices: Vec<usize> = Vec::new();
        for feeds in g.plan.values() {
            for f in feeds {
                if !active_cable_indices.contains(&f.cable_idx) {
                    active_cable_indices.push(f.cable_idx);
                }
            }
        }
        let cable_backlog: usize = if let Some(reg) = g.registry.as_ref() {
            active_cable_indices
                .iter()
                .filter_map(|&idx| reg.device(idx))
                .map(|d| lock_device_buffered(&d))
                .sum()
        } else {
            0
        };

        let mut diag_lines = Vec::new();
        let mut spike_alerts = Vec::new();

        for rt in g.outputs.values_mut() {
            if rt.first_fill.load(Ordering::Acquire)
                && matches!(read_branch_state(&rt.state), BranchState::Starting)
            {
                set_branch_state(&rt.state, BranchState::Running);
            }

            if rt.stats.drift_reset_needed.swap(false, Ordering::AcqRel) {
                rt.drift.reset(0);
            }

            let fill = rt.stats.fill_ratio();
            if rt.stats.primed.load(Ordering::Relaxed) {
                rt.drift.observe(0, fill);
                let ratio = rt.drift.target_ratio(0);
                let ppm = (ratio * 1_000_000.0).round().clamp(950_000.0, 1_050_000.0) as u32;
                rt.stats.ratio_ppm.store(ppm, Ordering::Relaxed);
            } else {
                rt.stats.ratio_ppm.store(1_000_000, Ordering::Relaxed);
            }

            let u = rt.stats.underflows.load(Ordering::Relaxed);
            let o = rt.stats.overflows.load(Ordering::Relaxed);
            let (pu, po) = prev_events.get(&rt.endpoint_id).copied().unwrap_or((0, 0));
            let du = u.saturating_sub(pu);
            let do_ = o.saturating_sub(po);
            prev_events.insert(rt.endpoint_id.clone(), (u, o));

            if du > 0 || do_ > 0 {
                spike_alerts.push(format!(
                    "{}(+under={} +over={} fill={:.0}%)",
                    rt.label,
                    du,
                    do_,
                    fill * 100.0
                ));
            }
            if do_periodic_log {
                let ratio = rt.stats.ratio_ppm.load(Ordering::Relaxed) as f64 / 1_000_000.0;
                diag_lines.push(format!(
                    "{}[fill={:.0}%, lat={:.0}ms, ratio={:.4}, u={}, o={}]",
                    rt.label,
                    fill * 100.0,
                    rt.stats.buffer_latency_ms(),
                    ratio,
                    u,
                    o
                ));
            }
        }
        drop(g);

        if !spike_alerts.is_empty() {
            crate::debug_log::warn(
                "matrix",
                format!(
                    "检测到缓冲欠载/上溢波动（cables_backlog={}B）：{}",
                    cable_backlog,
                    spike_alerts.join("; ")
                ),
            );
        }
        if do_periodic_log && !diag_lines.is_empty() {
            crate::debug_log::debug(
                "matrix",
                format!(
                    "周期健康状态（cables_backlog={}B）：{}",
                    cable_backlog,
                    diag_lines.join(" | ")
                ),
            );
        }
    }
}
