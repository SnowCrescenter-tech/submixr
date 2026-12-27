//! 同源 fanout 引擎生命周期编排与 PI 比例控制面。

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::format::PcmConverter;
use crate::AudioError;

use super::branch::{FanoutBranch, TargetSpec};
use super::puller::{
    run_puller_loop, FormatGroup, PullerHandback, PullerState, PULL_CATCHUP_MS, PULL_INTERVAL,
};
use super::resampler::{BranchClock, MAX_RATIO, MIN_RATIO, UNITY};
use super::source::{EmptySource, SourceBuffer};
use super::stats::FanoutStats;

/// 同源 fanout 引擎。
pub struct FanoutEngine {
    /// 音源。运行时被移交给 puller 线程，停止后由 handback 收回。
    source: Box<dyn SourceBuffer>,
    /// 停止时保留未完成帧，再次启动时继续拼接。
    partial: Vec<u8>,
    /// 各分支。
    branches: Vec<FanoutBranch>,
    /// puller 线程句柄。
    puller: Option<std::thread::JoinHandle<()>>,
    /// puller 停止信号。
    stop: Arc<AtomicBool>,
    /// 统计计数器。
    pull_iterations: Arc<AtomicU64>,
    source_bytes_read: Arc<AtomicU64>,
    source_backlog: Arc<AtomicUsize>,
    source_underruns: Arc<AtomicU64>,
    /// 启动时刻。
    started_at: Option<Instant>,
    /// 是否已启动。
    running: bool,
    /// puller 轮询间隔（测试可调小加速）。
    pull_interval: Duration,
    /// puller 线程退出时交还的产物（producer + 音源）。
    handback: PullerHandback,
}

impl std::fmt::Debug for FanoutEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FanoutEngine")
            .field("branches", &self.branches.len())
            .field("running", &self.running)
            .field("pull_interval", &self.pull_interval)
            .finish()
    }
}

impl FanoutEngine {
    /// 用音源与一组目标描述创建引擎（不启动线程）。
    ///
    /// 每个目标分配一个**独立**的 `rtrb` 缓冲。
    pub fn new<S>(source: S, targets: Vec<TargetSpec>) -> Result<Self, AudioError>
    where
        S: SourceBuffer,
    {
        if targets.is_empty() {
            return Err(AudioError::InvalidState("fanout 至少需要一个目标端点"));
        }
        let branches = targets
            .into_iter()
            .map(|t| {
                let cap = t.resolved_capacity();
                FanoutBranch::new(t.name, t.format, cap)
            })
            .collect();

        Ok(Self {
            partial: Vec::with_capacity(source.format().frame_bytes()),
            source: Box::new(source),
            branches,
            puller: None,
            stop: Arc::new(AtomicBool::new(false)),
            pull_iterations: Arc::new(AtomicU64::new(0)),
            source_bytes_read: Arc::new(AtomicU64::new(0)),
            source_backlog: Arc::new(AtomicUsize::new(0)),
            source_underruns: Arc::new(AtomicU64::new(0)),
            started_at: None,
            running: false,
            pull_interval: PULL_INTERVAL,
            handback: Arc::new(Mutex::new(None)),
        })
    }

    /// 覆盖 puller 间隔（单测用来加速）。
    pub fn with_pull_interval(mut self, interval: Duration) -> Self {
        self.pull_interval = interval.max(Duration::from_micros(200));
        self
    }

    /// 分支数量。
    pub fn branch_count(&self) -> usize {
        self.branches.len()
    }

    /// 是否正在运行。
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// 各分支的可变引用（供调用方取 `consumer` 交给自己的渲染线程）。
    pub fn branches_mut(&mut self) -> &mut [FanoutBranch] {
        &mut self.branches
    }

    /// 各分支的只读引用。
    pub fn branches(&self) -> &[FanoutBranch] {
        &self.branches
    }

    /// 启动 puller 线程。
    ///
    /// 各分支的**渲染线程**由调用方自己启动（需要绑定真实 WASAPI 端点），
    /// 本方法只负责把音源数据分发到各分支缓冲。
    pub fn start(&mut self) -> Result<(), AudioError> {
        if self.running {
            return Err(AudioError::InvalidState("引擎已在运行"));
        }

        let mut state = self.prepare_puller()?;
        self.stop.store(false, Ordering::Release);
        self.running = true;
        self.started_at = Some(Instant::now());

        let stop = self.stop.clone();
        let iters = self.pull_iterations.clone();
        let src_bytes = self.source_bytes_read.clone();
        let src_underruns = self.source_underruns.clone();
        let interval = self.pull_interval;
        let mut source = std::mem::replace(&mut self.source, Box::new(EmptySource));
        let handback = self.handback.clone();

        // 预灌各分支缓冲至目标水位后再起线程
        state.prime(&mut *source, &src_bytes);
        self.source_backlog
            .store(source.buffered(), Ordering::Relaxed);

        self.puller = Some(std::thread::spawn(move || {
            run_puller_loop(
                state,
                source,
                stop,
                iters,
                src_bytes,
                src_underruns,
                interval,
                handback,
            );
        }));

        Ok(())
    }

    pub(super) fn prepare_puller(&mut self) -> Result<PullerState, AudioError> {
        // 交出生产者前先校验全部分支，避免后续分支格式不兼容时丢失已取出的生产者。
        let source_format = self.source.format();
        // 格式字段可由调用者直接填写，转换和按帧计算容量前统一校验。
        crate::format::AudioFormat::new(
            source_format.sample_rate,
            source_format.channels,
            source_format.bits,
        )?;
        let mut groups: Vec<FormatGroup> = Vec::new();
        let mut scratch_frame = 0;
        for (idx, branch) in self.branches.iter().enumerate() {
            if branch.producer.is_none() {
                return Err(AudioError::InvalidState("分支 producer 已移交"));
            }
            if let Some(group) = groups
                .iter_mut()
                .find(|g| g.converter.target() == branch.format)
            {
                group.branches.push(idx);
            } else {
                let converter = PcmConverter::new(source_format, branch.format)?;
                if !converter.is_identity() {
                    scratch_frame = scratch_frame.max(branch.format.frame_bytes());
                }
                groups.push(FormatGroup {
                    converter,
                    branches: vec![idx],
                });
            }
        }

        let mut producers = Vec::with_capacity(self.branches.len());
        let mut capacities = Vec::with_capacity(self.branches.len());
        let mut counters = Vec::with_capacity(self.branches.len());
        let mut ratios = Vec::with_capacity(self.branches.len());
        let mut clocks = Vec::with_capacity(self.branches.len());
        for b in &mut self.branches {
            producers.push(b.producer.take().expect("已校验所有分支的生产者"));
            capacities.push(b.capacity);
            counters.push(b.counters.clone());
            ratios.push(b.supply_ratio.clone());
            clocks.push(BranchClock::new(b.format));
        }

        let src_frame = source_format.frame_bytes().max(1);
        let src_rate = source_format.sample_rate.max(1);
        let catchup_frames = source_format.frames_for_ms(200.max(PULL_CATCHUP_MS)).max(1);
        let read_buf = vec![0u8; catchup_frames * src_frame];

        Ok(PullerState {
            producers,
            capacities,
            counters,
            groups,
            read_buf,
            source_backlog: self.source_backlog.clone(),
            partial: std::mem::take(&mut self.partial),
            scratch: vec![0u8; catchup_frames * scratch_frame],
            resampled: vec![
                0u8;
                BranchClock::output_capacity(catchup_frames)
                    * scratch_frame.max(src_frame)
            ],
            clocks,
            src_frame,
            src_rate,
            ratios,
        })
    }

    /// 停止 puller 线程并等待退出。
    ///
    /// 停止后各分支的 producer 与音源被收回，引擎可以再次 `start()`。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.puller.take() {
            let _ = h.join();
        }

        if let Ok(mut slot) = self.handback.lock() {
            if let Some(stopped) = slot.take() {
                for (b, p) in self.branches.iter_mut().zip(stopped.producers) {
                    b.producer = Some(p);
                }
                self.source = stopped.source;
                self.partial = stopped.partial;
            }
        }

        for b in &mut self.branches {
            b.counters.running.store(false, Ordering::Release);
        }
        self.running = false;
    }

    /// 统计快照。
    pub fn stats(&self) -> FanoutStats {
        let branches = self
            .branches
            .iter()
            .enumerate()
            .map(|(i, b)| b.stats(i))
            .collect();

        FanoutStats {
            branches,
            pull_iterations: self.pull_iterations.load(Ordering::Relaxed),
            source_bytes_read: self.source_bytes_read.load(Ordering::Relaxed),
            source_underruns: self.source_underruns.load(Ordering::Relaxed),
            uptime_secs: self
                .started_at
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0),
            source_buffered: self.source_buffered(),
        }
    }

    /// 各分支当前水位比例（供 [`crate::drift::DriftCompensator`] 观测）。
    pub fn fill_ratios(&self) -> Vec<f32> {
        self.branches
            .iter()
            .enumerate()
            .map(|(i, b)| b.stats(i).fill_ratio)
            .collect()
    }

    /// 分发期间返回最近一次观测的积压，停止后直接查询已归还的音源。
    pub fn source_buffered(&self) -> usize {
        if self.running {
            self.source_backlog.load(Ordering::Relaxed)
        } else {
            self.source.buffered()
        }
    }

    /// 把一个 PI 补偿比例应用到某分支的供给节奏上。
    pub fn set_branch_ratio(&mut self, branch: usize, ratio: f64) -> Result<(), AudioError> {
        if branch >= self.branches.len() {
            return Err(AudioError::BranchOutOfRange {
                index: branch,
                count: self.branches.len(),
            });
        }
        if !ratio.is_finite() {
            return Err(AudioError::InvalidState("供给比例必须为有限值"));
        }
        let ppm = ((ratio * UNITY as f64).round() as u64).clamp(MIN_RATIO, MAX_RATIO);
        self.branches[branch]
            .supply_ratio
            .store(ppm, Ordering::Relaxed);
        Ok(())
    }

    /// 读取某分支当前的供给比例（诊断用）。
    pub fn branch_ratio(&self, branch: usize) -> f64 {
        self.branches
            .get(branch)
            .map(|b| b.supply_ratio.load(Ordering::Relaxed) as f64 / UNITY as f64)
            .unwrap_or(1.0)
    }
}

impl Drop for FanoutEngine {
    fn drop(&mut self) {
        self.stop();
    }
}
