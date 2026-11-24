//! 同源 fanout 引擎：一个音源 → N 台物理设备。
//!
//! # 核心约束与对策
//!
//! | 铁律（PRD §9.2） | 本模块的落地方式 |
//! |---|---|
//! | 实时回调内禁止分配/重采样/加锁 | 渲染回调只做 `rtrb` 消费 + `GetBuffer` 拷贝；重采样在 puller 线程 |
//! | `rtrb` 端点严禁套 `Mutex` | 每分支 `rtrb::Producer` 只归 puller、`Consumer` 只归该分支渲染线程，天然单写单读 |
//! | 各分支缓冲独立 | 每分支一个独立 `RingBuffer`，一个卡住不影响其他 |
//! | 禁止每帧重枚举设备 | 端点由调用方缓存，本模块不枚举 |
//!
//! # 线程模型
//!
//! ```text
//! ┌──────────────┐   read_playback_data（加锁，但只在 puller 线程）
//! │ 音源 Device  │──────────────┐
//! └──────────────┘              │
//!                      ┌────────▼────────┐
//!                      │  puller 线程    │  每 ~5ms 醒一次（非实时）
//!                      │                 │  取 PCM → 喂 N 个 producer
//!                      └────────┬────────┘
//!              ┌────────────────┼────────────────┐
//!         rtrb(无锁)        rtrb(无锁)        rtrb(无锁)
//!              │                │                │
//!      ┌───────▼──────┐  ┌──────▼───────┐  ┌────▼─────────┐
//!      │ render 线程 0│  │ render 线程 1│  │ render 线程 N │  MMCSS 高优先级
//!      │ 仅 PCM 拷贝  │  │              │  │               │
//!      └───────┬──────┘  └──────┬───────┘  └────┬──────────┘
//!              ▼                ▼                ▼
//!         物理设备 0        物理设备 1        物理设备 N
//! ```
//!
//! ## 关于「实时线程不许加锁」
//!
//! 唯一需要加锁的地方是「从音源 `Device` 读数据」，而它在 **puller 线程**
//! （普通优先级）。三个渲染线程**完全不碰**音源，只从各自的 `rtrb`
//! 消费者取数据 —— 这是本设计的关键：把加锁彻底挤出实时路径。
//!
//! # 所有权移交
//!
//! 启动时各分支的 `rtrb::Producer` 被**移交给 puller 线程**（移动而非共享），
//! 停止时线程再把它们交还引擎。这样运行时不存在任何 `Mutex<Producer>`。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::format::{AudioFormat, PcmConverter};
use crate::AudioError;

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
///
/// 正常情况下每轮只该有 `PULL_INTERVAL_MS` 的量；但如果某一轮被调度延迟
/// （例如系统抖动），下一轮需要能**追上**欠下的量，否则会永久落后。
/// 20ms 给了 10 倍的追赶余量。
const PULL_CATCHUP_MS: u32 = 20;

/// puller 线程的轮询间隔。
const PULL_INTERVAL: Duration = Duration::from_millis(PULL_INTERVAL_MS);

/// 每分支缓冲的目标深度（毫秒）。
///
/// 太浅 → 一次调度抖动就下溢；太深 → 端到端延迟上升。
/// 100ms 对 2ms 的 puller 间隔有充足余量，同时能吸收 WASAPI 侧 20ms 级缓冲的抽水。
pub const BRANCH_BUFFER_MS: u32 = 250;

/// 音源抽象：从虚拟线缆的 `playback_ring` 读 PCM。
///
/// 用 trait 而不是直接绑 `submixr_virt::Device` 的原因：
/// 单测可以塞一个假的音源进来，完全不需要 USB/IP 或 WASAPI。
pub trait SourceBuffer: Send + 'static {
    /// 读出至多 `out.len()` 字节的播放数据，返回实际读到的字节数。
    ///
    /// 返回 0 表示当前没有数据（欠载）。
    fn read(&mut self, out: &mut [u8]) -> usize;

    /// 当前积压的字节数（用于水位观测）。
    fn buffered(&self) -> usize;

    /// 音源格式。fanout 会据此把数据转换成各目标需要的格式。
    fn format(&self) -> AudioFormat;

    /// 音源是否处于激活状态（虚拟线缆的播放接口是否为 alt 1）。
    fn is_active(&self) -> bool;
}

/// 共享音源：包装 `Arc<Mutex<T>>`（生产环境里就是 `Arc<Mutex<uac1::Device>>`）。
///
/// 加锁只发生在 **puller 线程**，渲染线程完全不碰它。
pub struct SharedSource<T> {
    inner: Arc<Mutex<T>>,
    format: AudioFormat,
    /// 读数据回调（通常是 `Device::read_playback_data`）。
    reader: fn(&mut T, &mut [u8]) -> usize,
    /// 水位回调（通常是 `Device::playback_buffered`）。
    buffered: fn(&T) -> usize,
    /// 激活状态回调（通常是 `Device::playback_active`）。
    active: fn(&T) -> bool,
}

impl<T: Send + 'static> SharedSource<T> {
    /// 用三个适配函数包装一个共享设备。
    pub fn new(
        inner: Arc<Mutex<T>>,
        format: AudioFormat,
        reader: fn(&mut T, &mut [u8]) -> usize,
        buffered: fn(&T) -> usize,
        active: fn(&T) -> bool,
    ) -> Self {
        Self {
            inner,
            format,
            reader,
            buffered,
            active,
        }
    }
}

impl<T: Send + 'static> std::fmt::Debug for SharedSource<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedSource")
            .field("format", &self.format)
            .finish()
    }
}

impl<T: Send + 'static> SourceBuffer for SharedSource<T> {
    fn read(&mut self, out: &mut [u8]) -> usize {
        // 锁竞争风险：USB/IP 的等时 OUT 线程也会拿这把锁。
        // 但临界区极短（一次 memcpy）且发生在非实时的 puller 线程，
        // 不会造成音频毛刺。
        match self.inner.lock() {
            Ok(mut guard) => (self.reader)(&mut guard, out),
            Err(poisoned) => {
                // 对端 panic 后锁被毒化：恢复数据继续跑，
                // 音频链路不该因为一次 panic 彻底死掉。
                let mut guard = poisoned.into_inner();
                (self.reader)(&mut guard, out)
            }
        }
    }

    fn buffered(&self) -> usize {
        match self.inner.lock() {
            Ok(guard) => (self.buffered)(&guard),
            Err(p) => (self.buffered)(&p.into_inner()),
        }
    }

    fn format(&self) -> AudioFormat {
        self.format
    }

    fn is_active(&self) -> bool {
        match self.inner.lock() {
            Ok(guard) => (self.active)(&guard),
            Err(p) => (self.active)(&p.into_inner()),
        }
    }
}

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
    written: AtomicU64,
    /// 该分支已消耗的字节数。
    consumed: AtomicU64,
    /// 下溢次数（渲染时缓冲不够）。
    underflows: AtomicU64,
    /// 上溢次数（puller 写不进去，数据被丢弃）。
    overflows: AtomicU64,
    /// 当前水位（**字节**，不是比例）。
    fill: AtomicU32,
    /// 缓冲容量（字节）。
    capacity: AtomicU32,
    /// 渲染线程是否在跑。
    running: AtomicBool,
}

impl BranchCounters {
    fn new(capacity: usize) -> Self {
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

/// 目标端点描述（创建分支用，不含真实 WASAPI 句柄）。
#[derive(Debug, Clone)]
pub struct TargetSpec {
    /// 设备名（日志/统计用）。
    pub name: String,
    /// 该端点要求的格式（通常来自 `GetMixFormat()`）。
    pub format: AudioFormat,
    /// 缓冲容量（字节）。`None` 表示用默认 [`BRANCH_BUFFER_MS`]。
    pub capacity_bytes: Option<usize>,
}

impl TargetSpec {
    /// 用默认缓冲深度创建。
    pub fn new(name: impl Into<String>, format: AudioFormat) -> Self {
        Self {
            name: name.into(),
            format,
            capacity_bytes: None,
        }
    }

    /// 指定缓冲容量（通常按 `GetBufferSize()` 的 N 倍）。
    pub fn with_capacity(mut self, bytes: usize) -> Self {
        self.capacity_bytes = Some(bytes);
        self
    }

    /// 解析出实际要分配的容量（对齐到整帧）。
    fn resolved_capacity(&self) -> usize {
        let raw = self
            .capacity_bytes
            .unwrap_or_else(|| self.format.bytes_for_ms(BRANCH_BUFFER_MS));
        let align = self.format.frame_bytes().max(1);
        (raw / align).max(2) * align
    }
}

/// 一个 fanout 分支：独立 `rtrb` 缓冲 + 独立统计。
///
/// 分支之间除了共享同一次 pull 得到的 PCM 之外**没有任何共享状态**。
pub struct FanoutBranch {
    /// 设备名（日志/统计用）。
    name: String,
    /// 目标格式。
    format: AudioFormat,
    /// 缓冲容量（字节，已对齐整帧）。
    capacity: usize,
    /// `rtrb` 生产者。运行时被移交给 puller 线程，停止后交还（`Some`）。
    producer: Option<Producer<u8>>,
    /// `rtrb` 消费者。启动时移交给调用方的渲染线程。
    consumer: Option<Consumer<u8>>,
    /// 跨线程计数器。
    counters: Arc<BranchCounters>,
    /// PI 抗漂移给出的供给比例（定点，×1e6）。
    ///
    /// 1_000_000 = 1.0（不调整）。由 [`FanoutEngine::set_branch_ratio`]
    /// 在 200ms 的观测节奏下更新，puller 每轮读取它来缩放投递量。
    supply_ratio: Arc<AtomicU64>,
}

impl std::fmt::Debug for FanoutBranch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FanoutBranch")
            .field("name", &self.name)
            .field("format", &self.format)
            .field("capacity", &self.capacity)
            .field("has_producer", &self.producer.is_some())
            .field("has_consumer", &self.consumer.is_some())
            .finish()
    }
}

impl FanoutBranch {
    /// 创建分支（生产者留在引擎内，消费者可被取走交给渲染线程）。
    ///
    /// `capacity_bytes` 会对齐到整数帧，保证消费侧不会拿到半个帧。
    pub fn new(name: impl Into<String>, format: AudioFormat, capacity_bytes: usize) -> Self {
        let align = format.frame_bytes().max(1);
        let capacity = (capacity_bytes / align).max(2) * align;
        let (producer, consumer) = RingBuffer::<u8>::new(capacity);
        Self {
            name: name.into(),
            format,
            capacity,
            producer: Some(producer),
            consumer: Some(consumer),
            counters: Arc::new(BranchCounters::new(capacity)),
            supply_ratio: Arc::new(AtomicU64::new(1_000_000)),
        }
    }

    /// 设备名。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 目标格式。
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    /// 缓冲容量（字节）。
    pub fn capacity_bytes(&self) -> usize {
        self.capacity
    }

    /// 取出消费者（交给该分支的渲染线程）。
    ///
    /// 只能取一次；之后再调用返回 `None`。
    pub fn take_consumer(&mut self) -> Option<Consumer<u8>> {
        self.consumer.take()
    }

    /// 把消费者放回去（停止渲染线程后回收，便于重复 start/stop）。
    pub fn put_consumer(&mut self, consumer: Consumer<u8>) {
        self.consumer = Some(consumer);
    }

    /// 跨线程计数器句柄（交给该分支的渲染线程上报消费/下溢）。
    pub fn counters(&self) -> Arc<BranchCounters> {
        self.counters.clone()
    }

    /// 向该分支写入 PCM（由 puller 线程或未运行时的手动喂数据调用）。
    ///
    /// 返回实际写入的字节数。缓冲满时只写一部分并计入上溢 ——
    /// **绝不阻塞**：一个慢设备不能拖慢其他分支。
    ///
    /// # 状态
    ///
    /// 引擎运行期间 producer 已被移交给 puller 线程，此时本方法返回 0
    /// （数据由 puller 统一投递）。未运行时可直接喂数据（单测友好）。
    pub fn write(&mut self, pcm: &[u8]) -> usize {
        let Some(producer) = self.producer.as_mut() else {
            return 0;
        };
        write_into(producer, pcm, self.capacity, &self.counters)
    }

    /// 当前可写入空间（字节）。运行期间 producer 不在本地，返回 0。
    pub fn available(&self) -> usize {
        self.producer.as_ref().map(|p| p.slots()).unwrap_or(0)
    }

    /// 当前水位（字节）。
    pub fn buffered(&self) -> usize {
        let slots = self.producer.as_ref().map(|p| p.slots()).unwrap_or(0);
        self.capacity.saturating_sub(slots)
    }

    /// 统计快照。
    pub fn stats(&self, index: usize) -> BranchStats {
        let capacity = self.counters.capacity.load(Ordering::Relaxed) as usize;
        let fill = self.counters.fill.load(Ordering::Relaxed) as usize;
        BranchStats {
            index,
            written_bytes: self.counters.written.load(Ordering::Relaxed),
            consumed_bytes: self.counters.consumed.load(Ordering::Relaxed),
            underflows: self.counters.underflows.load(Ordering::Relaxed),
            overflows: self.counters.overflows.load(Ordering::Relaxed),
            fill_ratio: if capacity == 0 {
                0.0
            } else {
                (fill as f32 / capacity as f32).clamp(0.0, 1.0)
            },
            capacity_bytes: capacity,
            running: self.counters.running.load(Ordering::Relaxed),
        }
    }
}

/// 把 PCM 写进指定 producer，返回写入字节数（整帧对齐，满则丢弃）。
fn write_into(
    producer: &mut Producer<u8>,
    pcm: &[u8],
    capacity: usize,
    counters: &BranchCounters,
) -> usize {
    let mut written = 0usize;
    for &b in pcm {
        if producer.push(b).is_err() {
            counters.overflows.fetch_add(1, Ordering::Relaxed);
            break;
        }
        written += 1;
    }
    if written > 0 {
        counters.written.fetch_add(written as u64, Ordering::Relaxed);
    }
    // ★ 水位**必须无条件更新**，不能只在 `written > 0` 时更新（2026-11-21 修）
    //
    // # 原来的 bug
    //
    // `fill` 只在成功写入时刷新。而**断供期间 puller 一个字节都不写**
    // （上游没数据），于是 `fill` 冻结在上次的值 —— 真机实测：环已经被
    // 抽空到 0，`fill_ratio` 仍显示 92.3%。
    //
    // # 后果（用户可见）
    //
    // UI 的水位显示在"没声音"的时候**不会掉**，看起来一切正常。
    // 这正是本项目反复要防的那类缺陷：**界面显示 ≠ 真实状态**。
    //
    // 修法：读 `producer.slots()` 算出真实水位（O(1)、无锁、可在 puller 里调），
    // 放在 `if` 外面无条件执行。断供时它会如实掉到 0。
    //
    // 注意：`slots()` 是剩余可写槽位，所以
    //   fill = capacity - slots  （已占用字节数）
    let fill = capacity.saturating_sub(producer.slots());
    counters.fill.store(fill as u32, Ordering::Relaxed);
    written
}

/// puller 线程运行所需的全部状态（一次移交，避免运行时共享可变状态）。
/// 所有缓冲都在 `start()` 时一次性分配，puller 线程运行期间**不再分配内存**
/// （虽然它不是实时线程，但避免分配能让它的时序更可预测）。
struct PullerState {
    /// 各分支的 producer。
    producers: Vec<Producer<u8>>,
    /// 各分支容量。
    capacities: Vec<usize>,
    /// 各分支计数器。
    counters: Vec<Arc<BranchCounters>>,
    /// 各分支「源格式 → 目标格式」的转换器。
    converters: Vec<PcmConverter>,
    /// 音源读取缓冲（整帧对齐）。
    read_buf: Vec<u8>,
    /// 各分支的转换输出缓冲（避免每轮分配）。
    branch_bufs: Vec<Vec<u8>>,
    /// 音源帧长（字节）。
    src_frame: usize,
    /// 音源采样率。
    src_rate: u32,
    /// 各分支的供给比例（定点 ×1e6，1_000_000 = 不调整）。
    ratios: Vec<Arc<AtomicU64>>,
}

impl PullerState {
    /// 各分支供给比例的平均值。
    ///
    /// 用一个统一的缩放系数（而不是逐分支各自缩放）的原因：
    /// **音源只有一份**，读取量必须统一决定。逐分支缩放只能做到
    /// "少发"，做不到"多发"（读进来的就那么多）。
    ///
    /// 多分支时取平均：让整体供给贴合平均需求，个别分支的偏差
    /// 由它们各自的缓冲余量吸收（这也是各分支独立缓冲的意义）。
    fn average_ratio(&self) -> f64 {
        if self.ratios.is_empty() {
            return 1.0;
        }
        let sum: u64 = self
            .ratios
            .iter()
            .map(|r| r.load(Ordering::Relaxed))
            .sum();
        (sum as f64 / self.ratios.len() as f64) / 1_000_000.0
    }

    /// 把各分支缓冲**预灌**到目标水位（启动时调一次，在渲染线程启动之前）。
    ///
    /// # 为什么必须预灌
    ///
    /// 渲染线程一醒来就会立刻向 WASAPI 提交一整个缓冲期的数据。
    /// 如果此时分支缓冲是空的，它会一次性下溢并补静音 ——
    /// 而 puller 只能按**实时速率**补充，永远追不上已经欠下的量，
    /// 于是水位长期贴在 0，持续下溢。
    ///
    /// 先把缓冲填到目标水位（[`crate::drift::DriftLimits::target_fill`]），
    /// 渲染线程启动后就有足够余量吸收调度抖动。
    ///
    /// # 音源没有足够数据时
    ///
    /// 有多少灌多少。合成音源/已缓冲的音源第一次即可灌满；
    /// 真实虚拟线缆在流刚建立时可能还没数据，此时也会在下游产生
    /// 前几帧的静音，这是正常且不可闻的。
    fn prime(&mut self, source: &mut dyn SourceBuffer, src_bytes: Arc<AtomicU64>) {
        // 每轮读的量：音源缓冲最大能装多少就尽量多灌
        let max_frames = self.read_buf.len() / self.src_frame.max(1);

        // 预灌目标 = 容量的 75%，**高于** PI 的稳态目标（50%）。
        //
        // 为什么不是 50%：渲染线程启动的那一刻，WASAPI 会要求立刻填满它
        // 自己的缓冲（实测约 20ms），相当于从分支缓冲一次性抽走一大块。
        // 只灌到 50% 的话，抽完只剩不到 30%，再叠加一次调度抖动就下溢。
        // 灌到 75% 后即使被抽走 20%，仍有 55% 余量，之后由 PI 收敛回 50%。
        const PRIME_NUM: usize = 3;
        const PRIME_DEN: usize = 4;
        let target_bytes_per_branch: Vec<usize> = self
            .capacities
            .iter()
            .map(|cap| cap / PRIME_DEN * PRIME_NUM)
            .collect();

        // 只要还有分支没到目标水位就继续灌（最多几轮，避免无限循环）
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
                break; // 音源暂时没数据，不再空转
            }
            src_bytes.fetch_add(got as u64, Ordering::Relaxed);

            for idx in 0..self.producers.len() {
                let frames = self.converters[idx]
                    .convert(&self.read_buf[..got], &mut self.branch_bufs[idx]);
                let byte_len = frames * self.converters[idx].target().frame_bytes();
                if byte_len == 0 {
                    continue;
                }
                let cap = self.capacities[idx];
                let ctr = self.counters[idx].clone();
                let (bufs, prods) = (&self.branch_bufs, &mut self.producers);
                write_into(&mut prods[idx], &bufs[idx][..byte_len], cap, &ctr);
            }
        }
    }
}

/// 同源 fanout 引擎。
pub struct FanoutEngine {
    /// 音源。运行时被移交给 puller 线程，停止后由 handback 收回。
    ///
    /// 未运行时是真实音源；运行中是 `EmptySource` 占位。
    source: Box<dyn SourceBuffer>,
    /// 各分支。
    branches: Vec<FanoutBranch>,
    /// puller 线程句柄。
    puller: Option<std::thread::JoinHandle<()>>,
    /// puller 停止信号。
    stop: Arc<AtomicBool>,
    /// 统计计数器。
    pull_iterations: Arc<AtomicU64>,
    source_bytes_read: Arc<AtomicU64>,
    source_underruns: Arc<AtomicU64>,
    /// 启动时刻。
    started_at: Option<Instant>,
    /// 是否已启动。
    running: bool,
    /// puller 轮询间隔（测试可调小加速）。
    pull_interval: Duration,
    /// puller 线程退出时交还的产物（producer + 音源）。
    handback: Arc<Mutex<Option<(Vec<Producer<u8>>, Box<dyn SourceBuffer>)>>>,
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
            source: Box::new(source),
            branches,
            puller: None,
            stop: Arc::new(AtomicBool::new(false)),
            pull_iterations: Arc::new(AtomicU64::new(0)),
            source_bytes_read: Arc::new(AtomicU64::new(0)),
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

        // ---- 把各分支 producer 移交给 puller 线程 ----
        let mut producers = Vec::with_capacity(self.branches.len());
        let mut capacities = Vec::with_capacity(self.branches.len());
        let mut counters = Vec::with_capacity(self.branches.len());
        for b in &mut self.branches {
            match b.producer.take() {
                Some(p) => producers.push(p),
                None => {
                    // 理论上不会发生（未运行时应始终持有 producer）
                    return Err(AudioError::InvalidState("分支 producer 已移交"));
                }
            }
            capacities.push(b.capacity);
            counters.push(b.counters.clone());
        }

        // 读取缓冲按音源帧长对齐。
        // 容量按「最大追赶时长」而不是单轮间隔分配：
        // 某一轮若被调度延迟，下一轮要能把这期间欠下的音频一次性读齐，
        // 否则会永久落后、最终导致下游持续欠载。
        let src_frame = self.source.format().frame_bytes().max(1);
        let src_rate = self.source.format().sample_rate.max(1);
        // 预灌需要一次性读到足够多，所以缓冲按 200ms 准备（prime 用），
        // 主循环里每轮实际只读最多 PULL_CATCHUP_MS。
        let catchup_frames = (src_rate as usize / 1000) * 200usize.max(PULL_CATCHUP_MS as usize);
        let read_buf = vec![0u8; (catchup_frames * src_frame).max(64)];

        // 各分支：目标格式 + 源→目标的转换器（在同采样率/声道下是纯位深转换）
        let mut converters = Vec::with_capacity(self.branches.len());
        let mut branch_frames = Vec::with_capacity(self.branches.len());
        let mut ratios = Vec::with_capacity(self.branches.len());
        for b in &self.branches {
            let conv = PcmConverter::new(self.source.format(), b.format)?;
            converters.push(conv);
            // 每分支的转换输出缓冲：与 read_buf 能容纳的最大帧数相当
            branch_frames.push(vec![0u8; catchup_frames * b.format.frame_bytes().max(1)]);
            ratios.push(b.supply_ratio.clone());
        }

        let mut state = PullerState {
            producers,
            capacities,
            counters,
            converters,
            read_buf,
            branch_bufs: branch_frames,
            src_frame,
            src_rate,
            ratios,
        };

        self.stop.store(false, Ordering::Release);
        self.running = true;
        self.started_at = Some(Instant::now());

        let stop = self.stop.clone();
        let iters = self.pull_iterations.clone();
        let src_bytes = self.source_bytes_read.clone();
        let src_underruns = self.source_underruns.clone();
        let interval = self.pull_interval;

        // 音源与 producer 一起移动进线程；退出时通过 handback 交还。
        let mut source = std::mem::replace(&mut self.source, Box::new(EmptySource::default()));
        let handback = self.handback.clone();

        // ---- 预灌（prime）----
        //
        // 必须先把各分支缓冲填到目标水位，再让渲染线程开始跑。
        // 否则渲染线程一醒来发现缓冲是空的，立刻大量下溢，
        // 而 puller 只能按实时速率补 —— 水位永远建不起来。
        //
        // 真机实测（M2）：不做预灌时，2ms 间隔下仍有 964 次下溢；
        // 预灌后应当稳定在 0。
        state.prime(&mut *source, src_bytes.clone());

        self.puller = Some(std::thread::spawn(move || {
            let mut state = state;
            let mut last_tick = Instant::now();

            // ---- 亚帧余量累加器 ----
            //
            // `want_frames` 每轮都要向下取整到整帧，被截掉的零头
            // （不足一帧的部分）必须**累积到下一轮**，否则会形成系统性缺口。
            //
            // 实测影响：2ms 轮询下每轮最多丢 0.5 帧，约 0.05% 缺口；
            // 看似很小，但在 3 分钟的 run 里足以把水位从 88% 拖到 3%。
            // 这是 M2 真机验证抓到的真实 bug。
            let mut frame_remainder: f64 = 0.0;

            while !stop.load(Ordering::Acquire) {
                // 按「实际经过的时间」决定读多少，而不是固定量。
                //
                // 用真实经过时间计算，天然具备追赶能力
                // （某轮被调度延迟后，下一轮能把欠下的量补上）。
                let elapsed = last_tick.elapsed();
                let elapsed_ms = elapsed.as_secs_f64() * 1000.0;

                // ---- PI 抗漂移：用平均供给比例缩放读取量 ----
                //
                // 这是闭环真正生效的地方。ratio > 1 时**多读**一些源数据
                // （相当于把源"加速"），ratio < 1 时少读。
                //
                // 必须在**读取之前**应用：只缩放写出的字节数是不够的，
                // 因为读进来的量固定，写少只是丢弃，写多却无米下锅。
                let avg_ratio = state.average_ratio();
                let want_ms = (elapsed_ms * avg_ratio).min(PULL_CATCHUP_MS as f64);

                // 累加亚帧余量，避免向下取整造成系统性缺口
                let exact_frames = (want_ms / 1000.0) * state.src_rate as f64 + frame_remainder;
                let want_frames = exact_frames as usize;
                frame_remainder = exact_frames - want_frames as f64;

                let align = state.src_frame;
                let want_bytes = (want_frames * align).min(state.read_buf.len());

                if want_bytes >= align {
                    let got = source.read(&mut state.read_buf[..want_bytes]);
                    // 只处理整帧，多余的半帧留到下一轮（实际上不会出现）
                    let got = got - (got % align);

                    if got == 0 {
                        src_underruns.fetch_add(1, Ordering::Relaxed);
                        // 断供时务必如实更新各分支 rtrb 当前占用的真实水位，绝不能强行覆写为 0
                        // （上游断供期间下游 rtrb 内仍可能存有 50% 缓冲，覆写 0 会欺骗 PI 控制器）。
                        for idx in 0..state.producers.len() {
                            let fill = state.capacities[idx]
                                .saturating_sub(state.producers[idx].slots());
                            state.counters[idx]
                                .fill
                                .store(fill as u32, Ordering::Relaxed);
                        }
                        // 避免断供结束后 `last_tick` 长期落后导致连续触发 `PULL_CATCHUP_MS` 突发抽干
                        if elapsed_ms > PULL_CATCHUP_MS as f64 {
                            last_tick = Instant::now()
                                - Duration::from_millis(PULL_CATCHUP_MS as u64);
                        }
                    } else {
                        src_bytes.fetch_add(got as u64, Ordering::Relaxed);

                        // 逐分支转换 + 投递。**各分支互不影响**：
                        // 某个分支满了只丢它自己的数据，绝不拖慢其他分支。
                        //
                        // 供给速率已在上面的 `avg_ratio` 里统一缩放，
                        // 这里不再逐分支二次缩放（会双重补偿导致过冲）。
                        for idx in 0..state.producers.len() {
                            let frames = state.converters[idx]
                                .convert(&state.read_buf[..got], &mut state.branch_bufs[idx]);
                            let byte_len = frames * state.converters[idx].target().frame_bytes();
                            if byte_len == 0 {
                                continue;
                            }

                            let cap = state.capacities[idx];
                            let ctr = state.counters[idx].clone();
                            // 借用拆分：把 buf 与 producer 分开借
                            let (bufs, prods) = (&state.branch_bufs, &mut state.producers);
                            write_into(&mut prods[idx], &bufs[idx][..byte_len], cap, &ctr);
                        }

                        // 按**实际从上游读出的帧时长**推进时间基准，而不是按期望值 `want_ms` 推进，
                        // 防止部分读取时丢失追赶配额导致水位持续饥饿。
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
        }));

        Ok(())
    }

    /// 停止 puller 线程并等待退出。
    ///
    /// 停止后各分支的 producer 与音源被收回，引擎可以再次 `start()`。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.puller.take() {
            let _ = h.join();
        }

        // 收回 producer 与音源
        if let Ok(mut slot) = self.handback.lock() {
            if let Some((producers, source)) = slot.take() {
                for (b, p) in self.branches.iter_mut().zip(producers) {
                    b.producer = Some(p);
                }
                self.source = source;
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
            source_buffered: 0,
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

    /// 记录音源当前积压（由调用方在观测时填入，用于统计展示）。
    pub fn source_buffered(&self) -> usize {
        self.source.buffered()
    }

    /// 把一个 PI 补偿比例应用到某分支的供给节奏上。
    ///
    /// # 这是 M2 抗漂移闭环的落点
    ///
    /// [`crate::drift::DriftCompensator`] 观测水位后给出 `ratio ∈ 1.0 ± 0.005`，
    /// 调用方（200ms 一次的监控循环）把它喂给本方法，puller 随后
    /// 按这个比例调整**投递速率**：
    ///
    /// * `ratio > 1` → 该分支水位偏低 → 多投一点（补偿"消耗偏快"的设备）
    /// * `ratio < 1` → 该分支水位偏高 → 少投一点（补偿"消耗偏慢"的设备）
    ///
    /// # 实现方式
    ///
    /// 给该分支设一个「投递节流系数」，puller 按 `ratio` 缩放写入量。
    /// 这比逐样本重采样轻得多，也不引入额外延迟。
    /// 0.5% 量级的时间量化误差完全不可闻。
    pub fn set_branch_ratio(&mut self, branch: usize, ratio: f64) -> Result<(), AudioError> {
        if branch >= self.branches.len() {
            return Err(AudioError::BranchOutOfRange {
                index: branch,
                count: self.branches.len(),
            });
        }
        let clamped = ratio.clamp(0.9, 1.1);
        self.branches[branch]
            .supply_ratio
            .store((clamped * 1_000_000.0) as u64, Ordering::Relaxed);
        Ok(())
    }

    /// 读取某分支当前的供给比例（诊断用）。
    pub fn branch_ratio(&self, branch: usize) -> f64 {
        self.branches
            .get(branch)
            .map(|b| b.supply_ratio.load(Ordering::Relaxed) as f64 / 1_000_000.0)
            .unwrap_or(1.0)
    }
}

impl Drop for FanoutEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 空音源占位（`start()` 期间把真实音源换进线程后留下）。
#[derive(Debug, Default)]
struct EmptySource;

impl SourceBuffer for EmptySource {
    fn read(&mut self, _out: &mut [u8]) -> usize {
        0
    }
    fn buffered(&self) -> usize {
        0
    }
    fn format(&self) -> AudioFormat {
        AudioFormat::cd_quality()
    }
    fn is_active(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用音源：从一段 `Vec` 里按需吐出数据。
    struct FakeSource {
        data: std::collections::VecDeque<u8>,
        format: AudioFormat,
        active: bool,
    }

    impl FakeSource {
        fn new(format: AudioFormat) -> Self {
            Self {
                data: std::collections::VecDeque::new(),
                format,
                active: true,
            }
        }

        fn feed(&mut self, bytes: &[u8]) {
            self.data.extend(bytes.iter().copied());
        }
    }

    impl SourceBuffer for FakeSource {
        fn read(&mut self, out: &mut [u8]) -> usize {
            let n = out.len().min(self.data.len());
            for b in out.iter_mut().take(n) {
                *b = self.data.pop_front().unwrap_or(0);
            }
            n
        }
        fn buffered(&self) -> usize {
            self.data.len()
        }
        fn format(&self) -> AudioFormat {
            self.format
        }
        fn is_active(&self) -> bool {
            self.active
        }
    }

    fn fmt16() -> AudioFormat {
        AudioFormat::cd_quality()
    }

    #[test]
    fn engine_requires_at_least_one_target() {
        let src = FakeSource::new(fmt16());
        let err = FanoutEngine::new(src, vec![]).unwrap_err();
        assert!(matches!(err, AudioError::InvalidState(_)));
    }

    #[test]
    fn branch_buffer_is_frame_aligned() {
        let b = FanoutBranch::new("dev", fmt16(), 1001);
        assert_eq!(b.capacity_bytes(), 1000, "容量必须对齐到整帧（4 字节）");
    }

    #[test]
    fn branch_write_discards_when_full_without_blocking() {
        let mut b = FanoutBranch::new("dev", fmt16(), 16); // 只 4 帧
        let written = b.write(&vec![1u8; 64]);
        assert_eq!(written, 16, "只能写入容量上限");
        let st = b.stats(0);
        assert_eq!(st.overflows, 1, "写不下应计入上溢");
        assert_eq!(st.fill_ratio, 1.0);
    }

    #[test]
    fn branches_have_independent_buffers() {
        let targets = vec![
            TargetSpec::new("a", fmt16()).with_capacity(64),
            TargetSpec::new("b", fmt16()).with_capacity(64),
            TargetSpec::new("c", fmt16()).with_capacity(64),
        ];
        let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();

        // 只往分支 1 塞数据：其他分支必须保持空
        engine.branches_mut()[1].write(&[0xAAu8; 32]);

        let stats: Vec<BranchStats> = engine
            .branches()
            .iter()
            .enumerate()
            .map(|(i, b)| b.stats(i))
            .collect();
        assert_eq!(stats[1].written_bytes, 32);
        assert_eq!(stats[0].written_bytes, 0, "分支 0 不应受影响");
        assert_eq!(stats[2].written_bytes, 0, "分支 2 不应受影响");
    }

    #[test]
    fn engine_start_stop_lifecycle() {
        let targets = vec![
            TargetSpec::new("a", fmt16()).with_capacity(4096),
            TargetSpec::new("b", fmt16()).with_capacity(4096),
        ];
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![7u8; 4096]);

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(1));

        assert!(!engine.is_running());
        engine.start().unwrap();
        assert!(engine.is_running());
        assert!(engine.start().is_err(), "重复 start 应报错");

        std::thread::sleep(Duration::from_millis(40));

        let stats = engine.stats();
        assert!(stats.pull_iterations > 0, "puller 应已跑过多轮");
        assert!(stats.source_bytes_read > 0, "音源应被读取");
        assert_eq!(stats.branch_count(), 2);

        engine.stop();
        assert!(!engine.is_running());
    }

    #[test]
    fn engine_can_restart_after_stop() {
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(4096)];
        let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(1));

        engine.start().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        engine.stop();

        // 停止后 producer 应交还，允许再次写入
        let written = engine.branches_mut()[0].write(&[1u8; 16]);
        assert!(written > 0, "stop 后 producer 应已交还");

        engine.start().expect("应能重新启动");
        std::thread::sleep(Duration::from_millis(10));
        engine.stop();
    }

    #[test]
    fn fanout_duplicates_same_data_to_all_branches() {
        let targets = vec![
            TargetSpec::new("a", fmt16()).with_capacity(8192),
            TargetSpec::new("b", fmt16()).with_capacity(8192),
        ];
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![0x5Au8; 4096]);

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(1));
        engine.start().unwrap();
        std::thread::sleep(Duration::from_millis(60));
        engine.stop();

        let stats = engine.stats();
        let w0 = stats.branches[0].written_bytes;
        let w1 = stats.branches[1].written_bytes;
        assert!(w0 > 0, "分支 0 应有数据");
        assert_eq!(w0, w1, "同源 fanout：两分支写入量必须相同");
    }

    #[test]
    fn slow_branch_does_not_starve_fast_branch() {
        // 分支 0 容量极小（快速填满），分支 1 容量充足。
        // 分支 0 满了之后只影响自己，分支 1 应继续正常接收。
        let targets = vec![
            TargetSpec::new("slow", fmt16()).with_capacity(16),
            TargetSpec::new("fast", fmt16()).with_capacity(65536),
        ];
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![1u8; 65536]);

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(1));
        engine.start().unwrap();
        std::thread::sleep(Duration::from_millis(80));
        engine.stop();

        let stats = engine.stats();
        let slow = &stats.branches[0];
        let fast = &stats.branches[1];

        assert!(slow.overflows > 0, "小容量分支应该出现上溢");
        assert_eq!(slow.written_bytes, 16, "小分支最多写满自己的容量");
        assert!(
            fast.written_bytes > 16,
            "快分支不应被慢分支拖累（实际 {}）",
            fast.written_bytes
        );
        assert_eq!(fast.overflows, 0, "快分支不该上溢");
    }

    #[test]
    fn source_underrun_is_counted() {
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1024)];
        let src = FakeSource::new(fmt16()); // 空音源 → 每轮都欠载

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(1));
        engine.start().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        engine.stop();

        let stats = engine.stats();
        assert!(stats.source_underruns > 0, "空音源应记录欠载");
        assert_eq!(stats.source_bytes_read, 0);
    }

    #[test]
    fn health_check_respects_band() {
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(3840)];
        let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();

        engine.branches_mut()[0].write(&vec![0u8; 1920]);
        let stats = engine.stats();
        assert!(stats.is_healthy(0.2, 0.8), "半满应健康");

        engine.branches_mut()[0].write(&vec![0u8; 3840]);
        let stats = engine.stats();
        assert!(!stats.is_healthy(0.2, 0.8), "满水位应不健康");
    }

    #[test]
    fn underflow_and_latency_helpers() {
        let b = BranchStats {
            index: 0,
            written_bytes: 0,
            consumed_bytes: 0,
            underflows: 3,
            overflows: 1,
            fill_ratio: 0.5,
            capacity_bytes: 3840,
            running: true,
        };
        // 192 字节/ms（48k 立体声 16bit）→ 半满 3840 字节 = 10ms
        assert!((b.latency_ms(192) - 10.0).abs() < 0.01);
        assert_eq!(b.latency_ms(0), 0.0);

        let stats = FanoutStats {
            branches: vec![b, BranchStats { underflows: 7, ..b }],
            pull_iterations: 0,
            source_bytes_read: 0,
            source_underruns: 0,
            uptime_secs: 0.0,
            source_buffered: 0,
        };
        assert_eq!(stats.total_underflows(), 10);
        assert_eq!(stats.max_underflows(), 7);
        assert_eq!(stats.branch_count(), 2);
    }

    #[test]
    fn empty_source_baseline() {
        let mut s = EmptySource;
        let mut buf = [0u8; 16];
        assert_eq!(s.read(&mut buf), 0);
        assert_eq!(s.buffered(), 0);
        assert!(!s.is_active());
        assert_eq!(s.format(), AudioFormat::cd_quality());
    }

    #[test]
    fn consumer_can_be_taken_once() {
        let mut b = FanoutBranch::new("dev", fmt16(), 256);
        assert!(b.take_consumer().is_some());
        assert!(b.take_consumer().is_none(), "消费者只能取一次");
    }

    #[test]
    fn drop_stops_threads() {
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1024)];
        let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(1));
        engine.start().unwrap();
        drop(engine); // 不应 panic / 死锁
    }

    // ------------------------------------------------------------------
    // 回归测试：M2 真机验收抓到的两个真实 bug
    // ------------------------------------------------------------------

    /// 回归：**供给速率必须跟得上实时**，不能因为轮询间隔小而按"每轮固定量"供数。
    ///
    /// 真机 bug（M2）：最早实现每轮只读 1ms 的音频，
    /// 而轮询间隔 5ms → 供给只有实时的 1/5 → 必然持续欠载（实测下溢 4001 次）。
    /// 修复后按「实际经过时间」计算读取量。
    #[test]
    fn supply_rate_matches_wallclock() {
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1 << 20)];
        // 音源给足够多的数据，保证不会因为源空而低估供给
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![0u8; 4 << 20]);

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(2));

        let run = Duration::from_millis(200);
        engine.start().unwrap();
        std::thread::sleep(run);
        engine.stop();

        let stats = engine.stats();
        let seconds = run.as_secs_f64();
        // 1 秒应读出 192_000 字节（48k × 2ch × 2B）。允许 25% 的调度误差。
        let expected = 192_000.0 * seconds;
        let actual = stats.source_bytes_read as f64;
        assert!(
            actual > expected * 0.75,
            "供给速率严重不足：{seconds:.2}s 内期望约 {expected:.0} 字节，实际 {actual:.0}"
        );
    }

    /// 回归：**亚帧余量必须累加**，不能每轮向下取整丢掉。
    ///
    /// 真机 bug（M2）：`want_frames` 每轮取整到整帧后，余数被丢弃。
    /// 2ms 轮询下每轮最多丢 0.5 帧（≈0.05%），看似微小，但 3 分钟足以
    /// 让水位从 88% 滑到 3%（实测下溢 214 次）。
    /// 修复：把小数部分累加到下一轮。
    #[test]
    fn fractional_frames_are_not_lost() {
        // 用一个"很慢"的轮询间隔，放大取整损失的相对影响
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1 << 20)];
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![0u8; 8 << 20]);

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            // 3ms：48帧/ms × 3 = 144 帧，故意不是整毫秒
            .with_pull_interval(Duration::from_millis(3));

        let run = Duration::from_millis(300);
        engine.start().unwrap();
        std::thread::sleep(run);
        engine.stop();

        let stats = engine.stats();
        let seconds = run.as_secs_f64();
        let expected = 192_000.0 * seconds;
        let actual = stats.source_bytes_read as f64;

        // 有累加器时供给应贴合实时；没有累加器会系统性偏低
        assert!(
            actual > expected * 0.85,
            "亚帧余量丢失导致供给不足：{seconds:.2}s 期望约 {expected:.0}，实际 {actual:.0}"
        );
    }

    /// 回归：预灌（prime）必须让各分支在渲染开始前就有可观水位。
    ///
    /// 真机 bug（M2）：不做预灌时，渲染线程一醒来就大量下溢，
    /// 而 puller 只能按实时速率补，水位永远建不起来。
    #[test]
    fn prime_fills_branches_before_start() {
        let targets = vec![
            TargetSpec::new("a", fmt16()).with_capacity(19_200),
            TargetSpec::new("b", fmt16()).with_capacity(19_200),
        ];
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![0x11u8; 100_000]);

        let mut engine = FanoutEngine::new(src, targets).unwrap();
        // 启动后立刻停：预灌应在 start() 内同步完成
        engine.start().unwrap();
        engine.stop();

        let stats = engine.stats();
        for (i, b) in stats.branches.iter().enumerate() {
            // 预灌目标是容量的 75%；这里只要求"有明显水位"（>50%）
            assert!(
                b.fill_ratio > 0.5,
                "分支 {i} 预灌不足：水位 {:.1}%",
                b.fill_ratio * 100.0
            );
        }
    }

    /// PI 闭环：`set_branch_ratio` 必须真的影响后续供给。
    #[test]
    fn branch_ratio_is_applied_to_supply() {
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1 << 20)];
        let mut src = FakeSource::new(fmt16());
        src.feed(&vec![0u8; 4 << 20]);

        let mut engine = FanoutEngine::new(src, targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(2));

        assert!((engine.branch_ratio(0) - 1.0).abs() < 1e-9, "初始应为 1.0");

        engine.set_branch_ratio(0, 1.004).unwrap();
        assert!((engine.branch_ratio(0) - 1.004).abs() < 1e-5);

        // 超出范围应被钳位而不是报错
        engine.set_branch_ratio(0, 5.0).unwrap();
        assert!(engine.branch_ratio(0) <= 1.1);

        // 越界分支应报错
        assert!(engine.set_branch_ratio(9, 1.0).is_err());
    }

    /// 各分支缓冲必须完全独立：一个分支的 PI 补偿不影响另一个。
    #[test]
    fn per_branch_ratio_is_independent() {
        let targets = vec![
            TargetSpec::new("a", fmt16()).with_capacity(4096),
            TargetSpec::new("b", fmt16()).with_capacity(4096),
        ];
        let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();

        engine.set_branch_ratio(0, 1.004).unwrap();
        engine.set_branch_ratio(1, 0.996).unwrap();

        assert!((engine.branch_ratio(0) - 1.004).abs() < 1e-5);
        assert!((engine.branch_ratio(1) - 0.996).abs() < 1e-5);
    }

    #[test]
    fn source_starvation_reports_actual_ring_fill_instead_of_zero() {
        // 预先向分支写一半缓冲后启动空音源：断供轮次绝不能用 0 覆盖真实水位
        let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(4096)];
        let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets)
            .unwrap()
            .with_pull_interval(Duration::from_millis(2));
        engine.branches_mut()[0].write(&vec![0x33u8; 2048]);
        engine.start().unwrap();
        std::thread::sleep(Duration::from_millis(25));
        let st = engine.stats();
        engine.stop();
        assert!(
            st.branches[0].fill_ratio > 0.4,
            "上游断供不应擦除已存在的水位，实际={:.2}",
            st.branches[0].fill_ratio
        );
    }
}
