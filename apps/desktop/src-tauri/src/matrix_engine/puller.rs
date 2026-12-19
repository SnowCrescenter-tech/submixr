//! N×M 矩阵直连拉流混音主循环。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::task::{Wake, Waker};
use std::time::{Duration, Instant};

use submixr_audio::endpoint::com::MmcssGuard;
use submixr_audio::registry::DeviceRegistry;
use submixr_audio::rtrb::Producer;
use submixr_audio::TimerResolutionGuard;
use submixr_virt::usbip::SharedDevice;
use submixr_virt::MAX_CABLE_COUNT;

use crate::runtime_util::lock_unpoison;

use super::dsp::{mix_cable_feeds_f32, BranchResampler, FeedDelayLine};
use super::dto::{
    MatrixPlan, OutStats, PullerCmd, GATHER_WINDOW, MAX_PULL_BYTES, PCM_FRAME_BYTES, STEREO_CH,
};

fn lock_device_read(dev: &SharedDevice, buf: &mut [u8]) -> usize {
    let mut d = lock_unpoison(dev);
    // 另一条线缆就绪时也不能取走本线缆的半帧，否则后续左右声道会错位。
    let n = d.playback_buffered().min(buf.len()) / PCM_FRAME_BYTES * PCM_FRAME_BYTES;
    d.read_playback_data(&mut buf[..n])
}

pub(super) fn lock_device_buffered(dev: &SharedDevice) -> usize {
    let d = lock_unpoison(dev);
    d.playback_buffered()
}

struct PullerBranch {
    producer: Producer<f32>,
    stats: Arc<OutStats>,
    resampler: BranchResampler,
    /// 按 `cable_idx` 索引的本分支专属延迟线（消除热路径 `(usize, String)` 分配与全表 retain）。
    delays: HashMap<usize, FeedDelayLine>,
}

impl PullerBranch {
    /// 起播保留四分之一余量，稳定播放时按实际空位取数。跨块插值最多另需一帧。
    fn input_budget_bytes(&self) -> usize {
        let reserve = if self.stats.primed.load(Ordering::Acquire) {
            0
        } else {
            self.stats.cap_samples as usize / 4
        };
        let free_frames = self.producer.slots().saturating_sub(reserve) / STEREO_CH;
        // PI 的最大增帧率为 0.5%，即便取数期间监控线程更新比例也不能读过量。
        free_frames.saturating_sub(1) * 1000 / 1005 * PCM_FRAME_BYTES
    }

    fn wait_for_space(&self) {
        // 先登记再复查，消费恰好发生在两者之间时 unpark 的令牌仍可用。
        self.stats.waiting_for_space.swap(true, Ordering::AcqRel);
        if self.input_budget_bytes() == 0 {
            // 驱动启动失败时也要能处理换路和停机命令。
            std::thread::park_timeout(Duration::from_millis(20));
        }
        self.stats.waiting_for_space.store(false, Ordering::Release);
    }
}

fn push_branch_samples(branch: &mut PullerBranch, samples: &[f32]) {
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
    let fill = (branch.stats.cap_samples as usize).saturating_sub(branch.producer.slots());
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
    branches: &mut HashMap<String, PullerBranch>,
) -> bool {
    match cmd {
        PullerCmd::SyncPlan {
            registry: next_reg,
            plan: next_plan,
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
            // 仅在路由拓扑更新时清理不再使用的延迟线，避免在音频热路径反复遍历。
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
            let _ = stats.puller.set(std::thread::current());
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

/// 只为同一输出上缺少的已启用线缆留出等待时间。独立输出之间无需对齐。
fn needs_gather(plan: &MatrixPlan, ready: &[bool], missing: &[bool]) -> bool {
    plan.values().any(|feeds| {
        feeds.len() > 1
            && feeds.iter().any(|f| ready.get(f.cable_idx) == Some(&true))
            && feeds
                .iter()
                .any(|f| missing.get(f.cable_idx) == Some(&true))
    })
}

/// 数据和控制命令共享阻塞点，停机、切换计划和任意线缆首包均能立即唤醒。
pub(super) fn run_puller_loop(
    rx: mpsc::Receiver<PullerCmd>,
    wake_tx: mpsc::Sender<PullerCmd>,
    stop: Arc<AtomicBool>,
) {
    let _mmcss = MmcssGuard::enter_pro_audio();
    let waker = Waker::from(Arc::new(PlaybackWake(wake_tx)));
    let mut registry: Option<Arc<DeviceRegistry>> = None;
    let mut plan = MatrixPlan::new();
    let mut branches: HashMap<String, PullerBranch> = HashMap::new();

    let mut read_scratch = vec![0u8; MAX_PULL_BYTES];
    let mut accum_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2);
    let mut resampled_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2 + 64);
    let mut active_cables: Vec<(usize, SharedDevice)> = Vec::with_capacity(8);
    let mut cable_pcm: HashMap<usize, Vec<f32>> = HashMap::new();
    let mut timer_guard: Option<TimerResolutionGuard> = None;
    let mut gather_until: Option<Instant> = None;
    let mut wait_for_event = true;
    while !stop.load(Ordering::Acquire) {
        let first = if let Some(deadline) = gather_until {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else if wait_for_event && timer_guard.is_some() {
            // 活跃期间复用定时器精度请求，静默 20ms 后释放并恢复无限期等待。
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    timer_guard = None;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else if wait_for_event {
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
                &mut branches,
            ) {
                return;
            }
        }

        if active_cables.is_empty() || branches.is_empty() {
            timer_guard = None;
            gather_until = None;
            for branch in branches.values_mut() {
                branch.delays.clear();
            }
            wait_for_event = true;
            continue;
        }

        let mut want_chunk = MAX_PULL_BYTES;
        let mut largest = 0;
        let mut ready = [false; MAX_CABLE_COUNT];
        let mut missing = [false; MAX_CABLE_COUNT];
        for (idx, dev) in &active_cables {
            let mut d = lock_unpoison(dev);
            if d.poll_playback_ready(&waker) {
                ready[*idx] = true;
                let aligned = d.playback_buffered() / PCM_FRAME_BYTES * PCM_FRAME_BYTES;
                // 仅混合已就绪线缆的公共前缀，较快线缆的余量留到下次。
                want_chunk = want_chunk.min(aligned);
                largest = largest.max(aligned);
            } else if d.playback_active() {
                missing[*idx] = true;
            }
        }
        if largest == 0 {
            gather_until = None;
            wait_for_event = true;
            continue;
        }
        // 同一混音块的不同线缆会错峰到达。只等一个固定窗口，静默线缆不能无限推迟输出。
        let gather = active_cables.len() > 1 && needs_gather(&plan, &ready, &missing);
        if gather {
            timer_guard.get_or_insert_with(TimerResolutionGuard::acquire);
            let deadline = gather_until.get_or_insert_with(|| Instant::now() + GATHER_WINDOW);
            if Instant::now() < *deadline {
                continue;
            }
        }
        gather_until = None;

        // 单输出时让未投递的数据留在虚拟线缆，等渲染消费后继续。多输出不能让慢设备拖住其他分支。
        if branches.len() == 1 {
            if let Some(branch) = branches
                .values()
                .next()
                .filter(|b| !b.producer.is_abandoned())
            {
                want_chunk = want_chunk.min(branch.input_budget_bytes());
                if want_chunk == 0 {
                    branch.wait_for_space();
                    continue;
                }
            }
        }

        for buf in cable_pcm.values_mut() {
            buf.clear();
        }
        let mut any_pcm = false;
        for (c_idx, dev) in &active_cables {
            let got = lock_device_read(dev, &mut read_scratch[..want_chunk]);
            if got == 0 {
                continue;
            }
            let samples = cable_pcm
                .entry(*c_idx)
                .or_insert_with(|| Vec::with_capacity(MAX_PULL_BYTES / 2));
            for pair in read_scratch[..got].chunks_exact(2) {
                let s = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32_768.0;
                samples.push(s);
            }
            any_pcm = true;
        }

        if !any_pcm {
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
            push_branch_samples(branch, &resampled_buf);
        }

        // 有余量时立即追赶，否则由下一包或控制命令唤醒，不依赖定时睡眠。
        wait_for_event = active_cables
            .iter()
            .all(|(_, dev)| !lock_unpoison(dev).poll_playback_ready(&waker));
    }
}

#[test]
fn gather_only_waits_for_peers_of_ready_feeds() {
    let feed = |cable_idx| super::dto::MatrixFeed {
        cable_idx,
        gain: 1.0,
        delay_ms: 0,
    };
    let plan = MatrixPlan::from([
        ("混音".into(), vec![feed(0), feed(1)]),
        ("独立".into(), vec![feed(2)]),
    ]);
    let missing = [true, false, false];
    assert!(needs_gather(&plan, &[false, true, false], &missing));
    assert!(!needs_gather(&plan, &[false, false, true], &missing));
    assert!(!needs_gather(&plan, &[false, true, true], &[false; 3]));
}
