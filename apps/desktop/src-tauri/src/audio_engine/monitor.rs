//! 数据面内部状态、分支运行期句柄与 200ms PI 抗漂移监控周期常量。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use submixr_audio::drift::DriftCompensator;
use submixr_audio::fanout::FanoutEngine;
use submixr_audio::DRIFT_OBSERVE_INTERVAL_MS;
use submixr_virt::usbip::SharedDevice;

use crate::audio_common::BranchState;
use crate::runtime_util::lock_unpoison;

use super::targets::{BranchTarget, DefaultTargetSource, TargetSelection};

/// 监控线程的观测节奏（PRD §3.4：200ms）。
pub(super) const MONITOR_TICK: Duration = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);
/// 监控线程与重试等待的打断检查粒度。
pub(super) const MONITOR_SLICE: Duration = Duration::from_millis(20);
/// 失败分支的兜底重试间隔（事件驱动之外的保险丝）。
pub(super) const FAILED_RETRY_INTERVAL: Duration = Duration::from_secs(5);
/// 分支启动失败后的退避重试计划（毫秒）。
pub(super) const BRANCH_RETRY_DELAYS_MS: &[u64] = &[0, 1_000, 2_000, 4_000];

pub(super) struct BranchRuntime {
    pub(super) stop: Arc<AtomicBool>,
    pub(super) state: Arc<Mutex<BranchState>>,
    pub(super) attempts: Arc<AtomicU32>,
    pub(super) first_fill: Arc<AtomicBool>,
    pub(super) handle: Option<std::thread::JoinHandle<()>>,
}

pub(super) struct LiveEngine {
    pub(super) fanout: FanoutEngine,
    pub(super) branches: Vec<BranchRuntime>,
    pub(super) drift: DriftCompensator,
}

impl LiveEngine {
    pub(super) fn stop(&mut self) {
        for b in &self.branches {
            b.stop.store(true, Ordering::Release);
        }
        self.fanout.stop();
        for b in &mut self.branches {
            if let Some(h) = b.handle.take() {
                let _ = h.join();
            }
            set_state(&b.state, |s| {
                if !s.is_failed() {
                    *s = BranchState::Stopped;
                }
            });
        }
    }

    pub(super) fn states(&self) -> Vec<BranchState> {
        self.branches
            .iter()
            .map(|b| lock_state(&b.state))
            .collect()
    }
}

impl Drop for LiveEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(super) struct EngineState {
    pub(super) running: bool,
    pub(super) unavailable_reason: Option<String>,
    pub(super) desired: Vec<BranchTarget>,
    pub(super) live: Option<LiveEngine>,
    pub(super) source_label: String,
    pub(super) source_device: Option<SharedDevice>,
    pub(super) source_active: bool,
    pub(super) source_buffered: usize,
    pub(super) started_at: Option<Instant>,
    pub(super) selection: TargetSelection,
    pub(super) default_source: DefaultTargetSource,
    pub(super) default_derived: Vec<String>,
    pub(super) last_device_event_seq: u64,
    pub(super) last_failed_retry: Option<Instant>,
}

impl EngineState {
    pub(super) fn stop_live(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.stop();
        }
        self.running = false;
    }
}

pub(super) fn lock_state(slot: &Arc<Mutex<BranchState>>) -> BranchState {
    lock_unpoison(slot).clone()
}

pub(super) fn set_state(slot: &Arc<Mutex<BranchState>>, f: impl FnOnce(&mut BranchState)) {
    let mut guard = lock_unpoison(slot);
    f(&mut guard);
}
