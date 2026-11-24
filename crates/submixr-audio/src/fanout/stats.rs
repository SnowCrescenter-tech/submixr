//! Fanout 无锁原子计数器与统计快照。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// 分支的跨线程计数器句柄。
///
/// # 为什么需要对外暴露
///
/// 各分支的**渲染线程由调用方启动**（它要绑定真实 WASAPI 端点），
/// 而渲染线程必须能上报「我这次消费了多少字节 / 我又下溢了」。
/// 这些上报必须是**无锁的原子操作**（实时线程纪律），
/// 所以把计数器句柄交给渲染线程，而不是让渲染线程回传一个需要加锁的统计表。
///
/// 渲染线程侧的使用方式：
///
/// ```no_run
/// # use submixr_audio::fanout::BranchCounters;
/// # fn demo(c: &BranchCounters) {
/// // 消费 N 字节后：
/// c.report_consumed(192);
/// // 缓冲不够、补了静音时：
/// c.report_underflow();
/// # }
/// ```
pub struct BranchCounters {
    /// 已写入该分支的字节数。
    pub(super) written: AtomicU64,
    /// 该分支已消耗的字节数。
    pub(super) consumed: AtomicU64,
    /// 下溢次数（渲染时缓冲不够）。
    pub(super) underflows: AtomicU64,
    /// 上溢次数（puller 写不进去，数据被丢弃）。
    pub(super) overflows: AtomicU64,
    /// 当前水位（**字节**，不是比例）。
    pub(super) fill: AtomicU32,
    /// 缓冲容量（字节）。
    pub(super) capacity: AtomicU32,
    /// 渲染线程是否在跑。
    pub(super) running: AtomicBool,
}

impl BranchCounters {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            written: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
            underflows: AtomicU64::new(0),
            overflows: AtomicU64::new(0),
            fill: AtomicU32::new(0),
            capacity: AtomicU32::new(capacity as u32),
            running: AtomicBool::new(false),
        }
    }

    /// 上报本次消费的字节数（**渲染线程每帧调用**，无锁、无分配）。
    pub fn report_consumed(&self, bytes: usize) {
        self.consumed.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// 上报一次下溢（**渲染线程调用**）。
    pub fn report_underflow(&self) {
        self.underflows.fetch_add(1, Ordering::Relaxed);
    }

    /// 标记渲染线程已启动/已停止。
    pub fn set_running(&self, running: bool) {
        self.running.store(running, Ordering::Release);
    }

    /// 缓冲容量（字节）。
    pub fn capacity(&self) -> usize {
        self.capacity.load(Ordering::Relaxed) as usize
    }
}

impl std::fmt::Debug for BranchCounters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BranchCounters")
            .field("written", &self.written.load(Ordering::Relaxed))
            .field("consumed", &self.consumed.load(Ordering::Relaxed))
            .field("underflows", &self.underflows.load(Ordering::Relaxed))
            .field("overflows", &self.overflows.load(Ordering::Relaxed))
            .field("fill", &self.fill.load(Ordering::Relaxed))
            .field("capacity", &self.capacity.load(Ordering::Relaxed))
            .finish()
    }
}

/// 单个分支的对外统计快照。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BranchStats {
    /// 分支索引。
    pub index: usize,
    /// 已写入字节数。
    pub written_bytes: u64,
    /// 已消耗字节数。
    pub consumed_bytes: u64,
    /// 下溢次数。**理想值为 0**。
    pub underflows: u64,
    /// 上溢（丢弃）次数。
    pub overflows: u64,
    /// 当前水位比例（0.0..=1.0）。
    pub fill_ratio: f32,
    /// 缓冲容量（字节）。
    pub capacity_bytes: usize,
    /// 渲染线程是否在跑。
    pub running: bool,
}

impl BranchStats {
    /// 当前缓冲深度对应的延迟（毫秒，按 `bytes_per_ms` 换算）。
    pub fn latency_ms(&self, bytes_per_ms: usize) -> f64 {
        if bytes_per_ms == 0 {
            return 0.0;
        }
        (self.fill_ratio as f64 * self.capacity_bytes as f64) / bytes_per_ms as f64
    }
}

/// 整个引擎的统计快照。
#[derive(Debug, Clone, PartialEq)]
pub struct FanoutStats {
    /// 各分支统计。
    pub branches: Vec<BranchStats>,
    /// puller 线程的循环次数。
    pub pull_iterations: u64,
    /// 音源累计读出的字节数。
    pub source_bytes_read: u64,
    /// 音源欠载（读到 0 字节）的次数。
    pub source_underruns: u64,
    /// puller 运行时长（秒）。
    pub uptime_secs: f64,
    /// 音源当前积压字节数。
    pub source_buffered: usize,
}

impl FanoutStats {
    /// 所有分支的下溢总数。
    pub fn total_underflows(&self) -> u64 {
        self.branches.iter().map(|b| b.underflows).sum()
    }

    /// 所有分支的下溢最大值（最差分支）。
    pub fn max_underflows(&self) -> u64 {
        self.branches.iter().map(|b| b.underflows).max().unwrap_or(0)
    }

    /// 所有分支的上溢总数。
    pub fn total_overflows(&self) -> u64 {
        self.branches.iter().map(|b| b.overflows).sum()
    }

    /// 分支数量。
    pub fn branch_count(&self) -> usize {
        self.branches.len()
    }

    /// 各分支水位是否都在健康区间（`min..=max`）。
    ///
    /// 用于 demo 的健康检查：长期贴着 0 或 1 说明 PI 参数需要调整。
    pub fn is_healthy(&self, min: f32, max: f32) -> bool {
        !self.branches.is_empty()
            && self
                .branches
                .iter()
                .all(|b| (min..=max).contains(&b.fill_ratio))
    }
}
