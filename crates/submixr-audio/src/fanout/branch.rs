//! 目标端点描述与单分支无锁缓冲封装。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::format::AudioFormat;

use super::stats::{BranchCounters, BranchStats};

/// 每分支缓冲的目标深度（毫秒）。
///
/// 太浅 → 一次调度抖动就下溢；太深 → 端到端延迟上升。
/// 250ms 能充分吸收调度与蓝牙设备缓冲抖动。
pub const BRANCH_BUFFER_MS: u32 = 250;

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
    pub(super) fn resolved_capacity(&self) -> usize {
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
    pub(super) format: AudioFormat,
    /// 缓冲容量（字节，已对齐整帧）。
    pub(super) capacity: usize,
    /// `rtrb` 生产者。运行时被移交给 puller 线程，停止后交还（`Some`）。
    pub(super) producer: Option<Producer<u8>>,
    /// `rtrb` 消费者。启动时移交给调用方的渲染线程。
    consumer: Option<Consumer<u8>>,
    /// 跨线程计数器。
    pub(super) counters: Arc<BranchCounters>,
    /// PI 抗漂移给出的供给比例（定点，×1e6）。
    ///
    /// 1_000_000 = 1.0（不调整）。由 [`super::engine::FanoutEngine::set_branch_ratio`]
    /// 在 200ms 的观测节奏下更新，puller 每轮读取它来缩放投递量。
    pub(super) supply_ratio: Arc<AtomicU64>,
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
        // 生产者移交后使用分发线程最近采集的水位，缺少本地句柄不代表缓冲已满。
        match &self.producer {
            Some(producer) => self.capacity.saturating_sub(producer.slots()),
            None => self.counters.fill.load(Ordering::Relaxed) as usize,
        }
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

/// 无条件根据剩余可写槽位刷新分支真实水位。
///
/// 断供期间也必须刷新，避免 UI 和 PI 控制器读到冻结的旧水位。
#[inline]
pub(super) fn refresh_fill(
    producer: &Producer<u8>,
    capacity: usize,
    counters: &BranchCounters,
) {
    let fill = capacity.saturating_sub(producer.slots());
    counters.fill.store(fill as u32, Ordering::Relaxed);
}

/// 批量把 PCM 写进指定 producer，返回写入字节数（满则截断丢弃并计上溢）。
pub(super) fn write_into(
    producer: &mut Producer<u8>,
    pcm: &[u8],
    capacity: usize,
    counters: &BranchCounters,
) -> usize {
    let free = producer.slots();
    let to_write = pcm.len().min(free);
    let mut written = 0usize;

    if to_write > 0 {
        if let Ok(chunk) = producer.write_chunk_uninit(to_write) {
            chunk.fill_from_iter(pcm[..to_write].iter().copied());
            written = to_write;
            counters.written.fetch_add(written as u64, Ordering::Relaxed);
        }
    }
    if pcm.len() > written {
        counters.overflows.fetch_add(1, Ordering::Relaxed);
    }

    refresh_fill(producer, capacity, counters);
    written
}
