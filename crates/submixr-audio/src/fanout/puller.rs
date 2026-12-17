//! Puller 线程运行态、启动预灌（prime）与 wall-clock 追赶分发循环。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rtrb::Producer;

use crate::format::PcmConverter;

use super::branch::{refresh_fill, write_into};
use super::source::SourceBuffer;
use super::stats::BranchCounters;

/// puller 线程的轮询间隔（毫秒）。
///
/// # 为什么是 2ms 而不是 5ms（M2 真机实测教训）
///
/// 5ms 的 `sleep` 在 Windows 上实际会睡约 **15.6ms**（系统默认定时器精度），
/// 导致供给节奏只有约 64 次/秒，而下游以 100 次/秒消耗 —— 水位持续走低，
/// 实测 20 秒下溢 **289** 次。
///
/// 2ms 让实际唤醒频率提到调度精度能支撑的上限，
/// 配合下面「按实际经过时间取量」的追赶逻辑，供给足以填满。
const PULL_INTERVAL_MS: u64 = 2;

/// puller 单轮最多积攒多少毫秒的音频。
pub(super) const PULL_CATCHUP_MS: u32 = 20;

/// puller 线程的轮询间隔。
pub(super) const PULL_INTERVAL: Duration = Duration::from_millis(PULL_INTERVAL_MS);

pub(super) type PullerHandback = Arc<Mutex<Option<(Vec<Producer<u8>>, Box<dyn SourceBuffer>)>>>;

/// 同一批源数据针对每种目标格式只转换一次，分支仍各自持有独立的环形缓冲。
pub(super) struct FormatGroup {
    pub(super) converter: PcmConverter,
    pub(super) branches: Vec<usize>,
}

/// puller 线程运行所需的全部状态（一次移交，避免运行时共享可变状态）。
pub(super) struct PullerState {
    pub(super) producers: Vec<Producer<u8>>,
    pub(super) capacities: Vec<usize>,
    pub(super) counters: Vec<Arc<BranchCounters>>,
    pub(super) groups: Vec<FormatGroup>,
    pub(super) read_buf: Vec<u8>,
    pub(super) scratch: Vec<u8>,
    pub(super) src_frame: usize,
    pub(super) src_rate: u32,
    pub(super) ratios: Vec<Arc<AtomicU64>>,
}

impl PullerState {
    /// 各分支供给比例的平均值。
    fn average_ratio(&self) -> f64 {
        if self.ratios.is_empty() {
            return 1.0;
        }
        let sum: u64 = self.ratios.iter().map(|r| r.load(Ordering::Relaxed)).sum();
        (sum as f64 / self.ratios.len() as f64) / 1_000_000.0
    }

    /// 把各分支缓冲**预灌**到目标水位（启动时调一次，在渲染线程启动之前）。
    pub(super) fn prime(&mut self, source: &mut dyn SourceBuffer, src_bytes: &AtomicU64) {
        let max_frames = self.read_buf.len() / self.src_frame.max(1);

        // 预灌目标 = 容量的 75%，高于 PI 的稳态目标（50%），防止渲染端首帧抽空缓冲
        const PRIME_NUM: usize = 3;
        const PRIME_DEN: usize = 4;
        let target_bytes_per_branch: Vec<usize> = self
            .capacities
            .iter()
            .map(|cap| cap / PRIME_DEN * PRIME_NUM)
            .collect();

        for _ in 0..64 {
            let all_full = (0..self.producers.len()).all(|i| {
                let filled = self.capacities[i].saturating_sub(self.producers[i].slots());
                filled >= target_bytes_per_branch[i]
            });
            if all_full {
                break;
            }

            let want_bytes = max_frames * self.src_frame;
            let got = source.read(&mut self.read_buf[..want_bytes]);
            let got = got - (got % self.src_frame);
            if got == 0 {
                break;
            }
            src_bytes.fetch_add(got as u64, Ordering::Relaxed);
            self.dispatch_to_branches(got);
        }
    }

    /// 将 `read_buf[..got]` 转换并推送到全部输出分支。
    fn dispatch_to_branches(&mut self, got: usize) {
        let source = &self.read_buf[..got];
        for group in &self.groups {
            let pcm = if group.converter.is_identity() {
                source
            } else {
                let frames = group.converter.convert(source, &mut self.scratch);
                &self.scratch[..frames * group.converter.target().frame_bytes()]
            };
            for &idx in &group.branches {
                write_into(
                    &mut self.producers[idx],
                    pcm,
                    self.capacities[idx],
                    &self.counters[idx],
                );
            }
        }
    }
}

pub(super) fn run_puller_loop(
    mut state: PullerState,
    mut source: Box<dyn SourceBuffer>,
    stop: Arc<AtomicBool>,
    iters: Arc<AtomicU64>,
    src_bytes: Arc<AtomicU64>,
    src_underruns: Arc<AtomicU64>,
    interval: Duration,
    handback: PullerHandback,
) {
    let mut last_tick = Instant::now();

    // 亚帧余量累加器：避免 2ms/3ms 轮询向下取整导致的系统性缺口
    let mut frame_remainder: f64 = 0.0;

    while !stop.load(Ordering::Acquire) {
        let elapsed = last_tick.elapsed();
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;

        // PI 抗漂移：用平均供给比例缩放读取量
        let avg_ratio = state.average_ratio();
        let want_ms = (elapsed_ms * avg_ratio).min(PULL_CATCHUP_MS as f64);

        let exact_frames = (want_ms / 1000.0) * state.src_rate as f64 + frame_remainder;
        let want_frames = exact_frames as usize;
        frame_remainder = exact_frames - want_frames as f64;

        let align = state.src_frame;
        let want_bytes = (want_frames * align).min(state.read_buf.len());

        if want_bytes >= align {
            let got = source.read(&mut state.read_buf[..want_bytes]);
            let got = got - (got % align);

            if got == 0 {
                src_underruns.fetch_add(1, Ordering::Relaxed);
                // 断供时如实更新各分支 rtrb 真实水位，绝不强行覆写为 0
                for idx in 0..state.producers.len() {
                    refresh_fill(
                        &state.producers[idx],
                        state.capacities[idx],
                        &state.counters[idx],
                    );
                }
                if elapsed_ms > PULL_CATCHUP_MS as f64 {
                    last_tick = Instant::now() - Duration::from_millis(PULL_CATCHUP_MS as u64);
                }
            } else {
                src_bytes.fetch_add(got as u64, Ordering::Relaxed);
                state.dispatch_to_branches(got);

                // 按实际从上游读出的帧时长推进时间基准，防止部分读取时丢失追赶配额
                let got_frames = got / align;
                let got_ms = (got_frames as f64 / state.src_rate as f64) * 1000.0;
                last_tick += Duration::from_secs_f64(got_ms.min(elapsed_ms) / 1000.0);
            }
        }

        iters.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(interval);
    }

    // 交还 producer 与音源，便于重复 start/stop
    if let Ok(mut slot) = handback.lock() {
        *slot = Some((state.producers, source));
    }
}
