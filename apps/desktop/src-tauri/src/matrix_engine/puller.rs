//! N×M 矩阵直连无锁拉流混音主循环（热路径彻底无阻塞互斥锁）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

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
    branch.stats.fill_samples.store(fill as u32, Ordering::Relaxed);
}

fn apply_puller_cmd(
    cmd: PullerCmd,
    registry: &mut Option<Arc<DeviceRegistry>>,
    plan: &mut MatrixPlan,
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
        PullerCmd::Shutdown => false,
    }
}

struct WaiterGuard<'a>(&'a AtomicUsize);

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// N×M 矩阵直连无锁拉流混音主循环（热路径彻底无 `Mutex` 锁、零堆分配、空闲 0 Hz 阻塞）。
pub(super) fn run_puller_loop(rx: mpsc::Receiver<PullerCmd>, stop: Arc<AtomicBool>) {
    let mut registry: Option<Arc<DeviceRegistry>> = None;
    let mut plan = MatrixPlan::new();
    let mut max_samples = cap_samples_for_ms(140);
    let mut branches: HashMap<String, PullerBranch> = HashMap::new();

    let mut read_scratch = vec![0u8; MAX_PULL_BYTES];
    let mut accum_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2);
    let mut resampled_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2 + 64);
    let mut active_cables: Vec<usize> = Vec::with_capacity(8);
    let mut cable_pcm: HashMap<usize, Vec<f32>> = HashMap::new();
    let mut timer_guard: Option<TimerResolutionGuard> = None;
    let mut idle_streak: u32 = 0;

    while !stop.load(Ordering::Acquire) {
        while let Ok(cmd) = rx.try_recv() {
            if !apply_puller_cmd(cmd, &mut registry, &mut plan, &mut max_samples, &mut branches) {
                return;
            }
        }

        let active = registry.is_some() && !plan.is_empty() && !branches.is_empty();
        if !active {
            timer_guard = None;
            idle_streak = 0;
            for branch in branches.values_mut() {
                branch.delays.clear();
            }
            match rx.recv() {
                Ok(cmd) => {
                    if !apply_puller_cmd(
                        cmd,
                        &mut registry,
                        &mut plan,
                        &mut max_samples,
                        &mut branches,
                    ) {
                        return;
                    }
                }
                Err(_) => return,
            }
            continue;
        }

        let Some(reg) = registry.as_ref() else {
            continue;
        };

        active_cables.clear();
        for feeds in plan.values() {
            for f in feeds {
                if !active_cables.contains(&f.cable_idx) {
                    active_cables.push(f.cable_idx);
                }
            }
        }

        let mut want_chunk = 0usize;
        for &c_idx in &active_cables {
            if let Some(dev) = reg.device(c_idx) {
                let avail = lock_device_buffered(&dev);
                let aligned = (avail / PCM_FRAME_BYTES) * PCM_FRAME_BYTES;
                want_chunk = want_chunk.max(aligned.min(MAX_PULL_BYTES));
            }
        }

        if want_chunk == 0 {
            idle_streak = idle_streak.saturating_add(1);
            if idle_streak >= 10 {
                // 静默期立即释放全局 1ms 系统时钟精度，恢复系统节能 C-states，避免影响待机功耗与游戏调度
                timer_guard = None;
                let wait_timeout = if active_cables.len() <= 1 {
                    Duration::from_millis(60)
                } else {
                    // 多条活跃线缆静默期收敛至 25ms（40Hz），而非 4ms（250Hz）空转，同时在任何数据到达时立刻唤醒
                    Duration::from_millis(25)
                };
                if let Some(wake_dev) = active_cables.first().and_then(|&idx| reg.device(idx)) {
                    let (wake, waiters) = lock_unpoison(&wake_dev).playback_wake_handle();
                    waiters.fetch_add(1, Ordering::Relaxed);
                    let _wg = WaiterGuard(&waiters);
                    let g = wake.0.lock().unwrap_or_else(|p| p.into_inner());
                    drop(
                        wake.1
                            .wait_timeout(g, wait_timeout)
                            .unwrap_or_else(|p| p.into_inner()),
                    );
                    continue;
                }
            }
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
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
        for &c_idx in &active_cables {
            let Some(dev) = reg.device(c_idx) else {
                continue;
            };
            let got = lock_device_read(&dev, &mut read_scratch[..want_chunk]);
            let aligned = got - (got % PCM_FRAME_BYTES);
            if aligned == 0 {
                continue;
            }
            let samples = cable_pcm
                .entry(c_idx)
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
            branch.resampler.process(&accum_buf, ratio, &mut resampled_buf);
            push_branch_samples(branch, &resampled_buf, max_samples);
        }

        let mut more_backlog = false;
        for &c_idx in &active_cables {
            if let Some(dev) = reg.device(c_idx) {
                if lock_device_buffered(&dev) >= 1_920 {
                    more_backlog = true;
                    break;
                }
            }
        }
        if !more_backlog {
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
        }
    }
}
