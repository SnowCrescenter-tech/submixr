//! N×M 矩阵直连拉流混音主循环。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::task::{Wake, Waker};

use submixr_audio::registry::DeviceRegistry;
use submixr_audio::rtrb::Producer;
use submixr_audio::TimerResolutionGuard;
use submixr_virt::uac1::Device;
use submixr_virt::usbip::SharedDevice;

use crate::runtime_util::lock_unpoison;

use super::dsp::{mix_cable_feeds_f32, BranchResampler, FeedDelayLine};
use super::dto::{
    cap_samples_for_ms, MatrixPlan, OutStats, PullerCmd, MAX_PULL_BYTES, PCM_FRAME_BYTES,
    PULLER_ACTIVE_SLEEP, STEREO_CH,
};

fn lock_device_read(dev: &SharedDevice, buf: &mut [u8]) -> usize {
    let mut d = lock_unpoison(dev);
    Device::read_playback_data(&mut d, buf)
}

pub(super) fn lock_device_buffered(dev: &SharedDevice) -> usize {
    let d = lock_unpoison(dev);
    Device::playback_buffered(&d)
}

struct PullerBranch {
    producer: Producer<f32>,
    stats: Arc<OutStats>,
    resampler: BranchResampler,
    /// 按 `cable_idx` 索引的本分支专属延迟线（消除热路径 `(usize, String)` 分配与全表 retain）。
    delays: HashMap<usize, FeedDelayLine>,
}

fn push_branch_samples(branch: &mut PullerBranch, samples: &[f32], max_samples: usize) {
    let aligned = (samples.len() / STEREO_CH) * STEREO_CH;
    if aligned == 0 {
        return;
    }

    let free = (branch.producer.slots() / STEREO_CH) * STEREO_CH;
    let to_write = aligned.min(free);
    if to_write > 0 {
        if let Ok(chunk) = branch.producer.write_chunk_uninit(to_write) {
            chunk.fill_from_iter(samples[..to_write].iter().copied());
        }
    }
    if aligned > to_write {
        branch.stats.overflows.fetch_add(1, Ordering::Relaxed);
    }
    let fill = max_samples.saturating_sub(branch.producer.slots());
    branch
        .stats
        .fill_samples
        .store(fill as u32, Ordering::Relaxed);
}

fn apply_puller_cmd(
    cmd: PullerCmd,
    registry: &mut Option<Arc<DeviceRegistry>>,
    plan: &mut MatrixPlan,
    active_cables: &mut Vec<(usize, SharedDevice)>,
    max_samples: &mut usize,
    branches: &mut HashMap<String, PullerBranch>,
) -> bool {
    match cmd {
        PullerCmd::SyncPlan {
            registry: next_reg,
            plan: next_plan,
            max_samples: next_max,
        } => {
            if next_reg.is_some() {
                *registry = next_reg;
            }
            *plan = next_plan;
            // 注册表内设备固定，只需在计划变化时去重和获取句柄。
            active_cables.clear();
            if let Some(reg) = registry.as_ref() {
                for feed in plan.values().flatten() {
                    let idx = feed.cable_idx;
                    if !active_cables.iter().any(|(id, _)| *id == idx) {
                        if let Some(dev) = reg.device(idx) {
                            active_cables.push((idx, dev));
                        }
                    }
                }
            }
            *max_samples = next_max.max(STEREO_CH);
            // 仅在路由拓扑更新时同步清理不再使用的延迟线，不在 2ms 音频热路径反复 retain
            for (ep_id, branch) in branches.iter_mut() {
                if let Some(feeds) = plan.get(ep_id) {
                    branch
                        .delays
                        .retain(|c_idx, _| feeds.iter().any(|f| f.cable_idx == *c_idx));
                } else {
                    branch.delays.clear();
                }
            }
            true
        }
        PullerCmd::AddBranch {
            endpoint_id,
            producer,
            stats,
        } => {
            branches.insert(
                endpoint_id,
                PullerBranch {
                    producer,
                    stats,
                    resampler: BranchResampler::new(),
                    delays: HashMap::new(),
                },
            );
            true
        }
        PullerCmd::RemoveBranch { endpoint_id } => {
            branches.remove(&endpoint_id);
            true
        }
        PullerCmd::PlaybackReady => true,
        PullerCmd::Shutdown => false,
    }
}

struct PlaybackWake(mpsc::Sender<PullerCmd>);

impl Wake for PlaybackWake {
    fn wake(self: Arc<Self>) {
        let _ = self.0.send(PullerCmd::PlaybackReady);
    }
}

/// 数据和控制命令共享阻塞点，停机、切换计划和任意线缆首包均能立即唤醒。
pub(super) fn run_puller_loop(
    rx: mpsc::Receiver<PullerCmd>,
    wake_tx: mpsc::Sender<PullerCmd>,
    stop: Arc<AtomicBool>,
) {
    let waker = Waker::from(Arc::new(PlaybackWake(wake_tx)));
    let mut registry: Option<Arc<DeviceRegistry>> = None;
    let mut plan = MatrixPlan::new();
    let mut max_samples = cap_samples_for_ms(140);
    let mut branches: HashMap<String, PullerBranch> = HashMap::new();

    let mut read_scratch = vec![0u8; MAX_PULL_BYTES];
    let mut accum_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2);
    let mut resampled_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2 + 64);
    let mut active_cables: Vec<(usize, SharedDevice)> = Vec::with_capacity(8);
    let mut cable_pcm: HashMap<usize, Vec<f32>> = HashMap::new();
    let mut timer_guard: Option<TimerResolutionGuard> = None;
    let mut idle_streak: u32 = 0;

    let mut wait_for_event = true;
    while !stop.load(Ordering::Acquire) {
        let first = if wait_for_event {
            let Ok(cmd) = rx.recv() else { return };
            Some(cmd)
        } else {
            None
        };
        wait_for_event = false;
        for cmd in first.into_iter().chain(rx.try_iter()) {
            if !apply_puller_cmd(
                cmd,
                &mut registry,
                &mut plan,
                &mut active_cables,
                &mut max_samples,
                &mut branches,
            ) {
                return;
            }
        }

        if active_cables.is_empty() || branches.is_empty() {
            timer_guard = None;
            idle_streak = 0;
            for branch in branches.values_mut() {
                branch.delays.clear();
            }
            wait_for_event = true;
            continue;
        }

        let mut want_chunk = 0usize;
        for (_, dev) in &active_cables {
            let avail = lock_device_buffered(dev);
            let aligned = (avail / PCM_FRAME_BYTES) * PCM_FRAME_BYTES;
            want_chunk = want_chunk.max(aligned.min(MAX_PULL_BYTES));
        }

        if want_chunk == 0 {
            idle_streak = idle_streak.saturating_add(1);
            if idle_streak >= 10 {
                timer_guard = None;
                // 登记时再次检查缓冲，覆盖首次检查后、进入等待前到达的数据。
                wait_for_event = active_cables
                    .iter()
                    .all(|(_, dev)| !lock_unpoison(dev).poll_playback_ready(&waker));
            } else {
                std::thread::sleep(PULLER_ACTIVE_SLEEP);
            }
            continue;
        }
        idle_streak = 0;
        // 仅在真正有音频 PCM 数据流经时按需申请 1ms 高精度定时器
        if timer_guard.is_none() {
            timer_guard = Some(TimerResolutionGuard::acquire());
        }

        for buf in cable_pcm.values_mut() {
            buf.clear();
        }
        let mut any_pcm = false;
        for (c_idx, dev) in &active_cables {
            let got = lock_device_read(dev, &mut read_scratch[..want_chunk]);
            let aligned = got - (got % PCM_FRAME_BYTES);
            if aligned == 0 {
                continue;
            }
            let samples = cable_pcm
                .entry(*c_idx)
                .or_insert_with(|| Vec::with_capacity(MAX_PULL_BYTES / 2));
            samples.clear();
            for pair in read_scratch[..aligned].chunks_exact(2) {
                let s = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32_768.0;
                samples.push(s);
            }
            any_pcm = true;
        }

        if !any_pcm {
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
            continue;
        }

        for (ep_id, branch) in branches.iter_mut() {
            let Some(feeds) = plan.get(ep_id) else {
                continue;
            };
            let n = mix_cable_feeds_f32(&cable_pcm, feeds, &mut branch.delays, &mut accum_buf);
            if n == 0 || accum_buf.is_empty() {
                continue;
            }
            let ratio = branch.stats.ratio_ppm.load(Ordering::Relaxed) as f64 / 1_000_000.0;
            branch
                .resampler
                .process(&accum_buf, ratio, &mut resampled_buf);
            push_branch_samples(branch, &resampled_buf, max_samples);
        }

        let more_backlog = active_cables
            .iter()
            .any(|(_, dev)| lock_device_buffered(dev) >= 1_920);
        if !more_backlog {
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
        }
    }
}
