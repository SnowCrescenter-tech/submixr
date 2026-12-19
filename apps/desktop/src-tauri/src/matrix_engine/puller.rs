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
    waker: &Waker,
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
            let _ = stats.puller.set(waker.clone());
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

/// 共享任意一条线缆的输出必须在同一组读取，避免一份 PCM 被多个输出重复取走。
#[derive(Default)]
struct MixGroup {
    cables: Vec<(usize, SharedDevice)>,
    outputs: Vec<String>,
    clock: MixClock,
    space_deadline: Option<Instant>,
}

fn build_groups(
    registry: &DeviceRegistry,
    plan: &MatrixPlan,
    branches: &HashMap<String, PullerBranch>,
) -> Vec<MixGroup> {
    let mut groups: Vec<MixGroup> = Vec::new();
    for (id, feeds) in plan {
        if !branches.contains_key(id) {
            continue;
        }
        let mut group = MixGroup::default();
        // 一条新输出可以把原来独立的多个组连起来。旧组之间的线缆集合互斥。
        for i in (0..groups.len()).rev() {
            if groups[i]
                .cables
                .iter()
                .any(|(idx, _)| feeds.iter().any(|f| f.cable_idx == *idx))
            {
                let mut peer = groups.swap_remove(i);
                group.cables.append(&mut peer.cables);
                group.outputs.append(&mut peer.outputs);
            }
        }
        for feed in feeds {
            let idx = feed.cable_idx;
            if !group.cables.iter().any(|(c, _)| *c == idx) {
                if let Some(dev) = registry.device(idx) {
                    group.cables.push((idx, dev));
                }
            }
        }
        if !group.cables.is_empty() {
            group.outputs.push(id.clone());
            groups.push(group);
        }
    }
    groups
}

/// 齐包时由最短输入决定公共前缀。缺包时按已输出帧数推进下一次单独投递的时刻，
/// 避免错峰到达的两路各自以完整速率推进同一输出。长时间静默后重新对齐。
#[derive(Default)]
struct MixClock {
    due: Option<Instant>,
}

impl MixClock {
    fn schedule(&mut self, now: Instant, bytes: usize, missing: bool) -> Option<Instant> {
        if !missing {
            self.due = None;
            return None;
        }
        let frames = bytes / PCM_FRAME_BYTES;
        let span =
            Duration::from_nanos(frames as u64 * 1_000_000_000 / submixr_audio::SAMPLE_RATE as u64);
        // 首次只等一包，最长取低延迟档起播水位的一半，避免长期沉默拖慢起播。
        let initial = span.clamp(GATHER_WINDOW, Duration::from_millis(20));
        let due = self.due.get_or_insert(now + initial);
        if now.saturating_duration_since(*due) > Duration::from_millis(20) {
            *due = now + initial;
        }
        if now < *due {
            return Some(*due);
        }
        *due += span;
        None
    }
}

enum Pull {
    Idle,
    Wait(Instant),
    Read {
        chunk: usize,
        selected: [bool; MAX_CABLE_COUNT],
    },
}

impl MixGroup {
    fn poll(
        &mut self,
        branches: &HashMap<String, PullerBranch>,
        plan: &MatrixPlan,
        waker: &Waker,
    ) -> Pull {
        let mut buffered = [0; MAX_CABLE_COUNT];
        let mut missing = [false; MAX_CABLE_COUNT];
        let mut any = false;
        for (idx, dev) in &self.cables {
            let mut d = lock_unpoison(dev);
            if d.poll_playback_ready(waker) {
                any = true;
                buffered[*idx] = d.playback_buffered() / PCM_FRAME_BYTES * PCM_FRAME_BYTES;
            } else {
                missing[*idx] = d.playback_active();
            }
        }
        if !any {
            return Pull::Idle;
        }

        // 同一消费周期内各声卡先后释放空间。优先按共同余量取数，避免先醒的一路
        // 把另一条刚好尚未消费的队列写爆。某路长期停滞时才由健康分支推进。
        let mut common = [usize::MAX; MAX_CABLE_COUNT];
        let mut available = [0; MAX_CABLE_COUNT];
        let mut gather = false;
        for id in &self.outputs {
            let branch = &branches[id];
            let feeds = &plan[id];
            if branch.producer.is_abandoned()
                || !feeds
                    .iter()
                    .any(|f| buffered.get(f.cable_idx).is_some_and(|&n| n != 0))
            {
                continue;
            }
            let mut free = branch.input_budget_bytes();
            if free == 0 {
                // 消费恰好发生在检查与登记之间时，复查也能发现可用空间。
                branch.stats.waiting_for_space.swap(true, Ordering::AcqRel);
                free = branch.input_budget_bytes();
            }
            for feed in feeds {
                let idx = feed.cable_idx;
                if idx < MAX_CABLE_COUNT {
                    common[idx] = common[idx].min(free);
                    available[idx] = available[idx].max(free);
                    gather |= free > 0 && missing[idx];
                }
            }
        }

        let now = Instant::now();
        let lagging = self
            .cables
            .iter()
            .any(|(idx, _)| buffered[*idx] > 0 && common[*idx] == 0 && available[*idx] > 0);
        if lagging {
            let until = self.space_deadline.get_or_insert(now + GATHER_WINDOW);
            if now < *until {
                return Pull::Wait(*until);
            }
        } else {
            self.space_deadline = None;
        }

        let mut selected = [false; MAX_CABLE_COUNT];
        let mut chunk = usize::MAX;
        for (idx, _) in &self.cables {
            let budget = if common[*idx] == 0 || common[*idx] == usize::MAX {
                available[*idx]
            } else {
                common[*idx]
            };
            let bytes = buffered[*idx].min(budget);
            if bytes > 0 {
                selected[*idx] = true;
                chunk = chunk.min(bytes);
            }
        }
        if chunk == usize::MAX {
            return Pull::Idle;
        }
        chunk = chunk.min(MAX_PULL_BYTES);
        if let Some(at) = self.clock.schedule(now, chunk, gather) {
            return Pull::Wait(at);
        }
        Pull::Read { chunk, selected }
    }
}

/// 数据、队列余量和控制命令共享阻塞点。组间只共享工作内存，互不等待。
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
    let mut groups = Vec::<MixGroup>::new();
    let mut read_scratch = vec![0u8; MAX_PULL_BYTES];
    let mut accum_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2);
    let mut resampled_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2 + 64);
    let mut cable_pcm: HashMap<usize, Vec<f32>> = HashMap::new();
    let mut timer_guard: Option<TimerResolutionGuard> = None;
    let mut first = None;
    while !stop.load(Ordering::Acquire) {
        let mut rebuild = false;
        for cmd in first.take().into_iter().chain(rx.try_iter()) {
            rebuild |= !matches!(cmd, PullerCmd::PlaybackReady);
            if !apply_puller_cmd(cmd, &mut registry, &mut plan, &waker, &mut branches) {
                return;
            }
        }
        if rebuild {
            if let Some(reg) = &registry {
                groups = build_groups(reg, &plan, &branches);
                cable_pcm.retain(|idx, _| *idx < reg.len());
            }
        }

        let mut deadline: Option<Instant> = None;
        let mut progressed = false;
        for group in &mut groups {
            let (chunk, selected) = match group.poll(&branches, &plan, &waker) {
                Pull::Idle => continue,
                Pull::Wait(at) => {
                    deadline = Some(deadline.map_or(at, |old| old.min(at)));
                    continue;
                }
                Pull::Read { chunk, selected } => (chunk, selected),
            };
            progressed = true;
            for (idx, dev) in &group.cables {
                if !selected[*idx] {
                    if let Some(samples) = cable_pcm.get_mut(idx) {
                        samples.clear();
                    }
                    continue;
                }
                let got = lock_device_read(dev, &mut read_scratch[..chunk]);
                let samples = cable_pcm
                    .entry(*idx)
                    .or_insert_with(|| Vec::with_capacity(MAX_PULL_BYTES / 2));
                samples.clear();
                samples.extend(
                    read_scratch[..got]
                        .chunks_exact(2)
                        .map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32_768.0),
                );
            }
            for id in &group.outputs {
                let Some(branch) = branches.get_mut(id) else {
                    continue;
                };
                let n =
                    mix_cable_feeds_f32(&cable_pcm, &plan[id], &mut branch.delays, &mut accum_buf);
                if n == 0 {
                    continue;
                }
                let ratio = branch.stats.ratio_ppm.load(Ordering::Relaxed) as f64 / 1_000_000.0;
                branch
                    .resampler
                    .process(&accum_buf, ratio, &mut resampled_buf);
                push_branch_samples(branch, &resampled_buf);
            }
        }

        // 读完后再检查全部组并登记下一次写入，无需活跃期定时轮询。
        if progressed {
            continue;
        }
        if deadline.is_some() {
            timer_guard.get_or_insert_with(TimerResolutionGuard::acquire);
        }
        if let Some(wait) = deadline
            .map(|t| t.saturating_duration_since(Instant::now()))
            .or_else(|| timer_guard.as_ref().map(|_| Duration::from_millis(20)))
        {
            match rx.recv_timeout(wait) {
                Ok(cmd) => first = Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) if deadline.is_none() => timer_guard = None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            let Ok(cmd) = rx.recv() else { return };
            first = Some(cmd);
        }
    }
}

#[test]
fn incomplete_mix_uses_frame_clock_and_resets_after_silence() {
    let mut clock = MixClock::default();
    let start = Instant::now();
    let packet = submixr_audio::FRAMES_PER_MS * 10 * PCM_FRAME_BYTES;
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(clock.schedule(start, packet, true), Some(at(10)));
    // 同组其他通知不能延长已有窗口。迟到的唤醒也不能把误差带到下一包。
    assert_eq!(clock.schedule(at(5), packet, true), Some(at(10)));
    assert_eq!(clock.schedule(at(12), packet, true), None);
    assert_eq!(clock.schedule(at(13), packet, true), Some(at(20)));
    assert_eq!(clock.schedule(at(15), packet, false), None);
    assert_eq!(clock.schedule(at(16), packet, true), Some(at(26)));
    assert_eq!(clock.schedule(at(26), packet, true), None);
    assert_eq!(clock.schedule(at(100), packet, true), Some(at(110)));
}
