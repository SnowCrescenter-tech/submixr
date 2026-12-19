//! 逐端点的等时 URB 完成时刻时间轴。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::config::MAX_ISO_RESERVATION;

/// 逐端点的等时完成时刻时间轴。
///
/// Windows 会一次性排队多个 10ms 等时 URB。若工作线程各自独立 `sleep(10ms)`，
/// 整批 URB 会几乎同时完成，导致主机认为采集/播放速率数倍于实时速率。
/// 本时间轴为每个端点按 1 包 = 1 ms 串行累加下一完成时刻。
#[derive(Debug, Clone)]
pub struct IsoTimeline {
    next: HashMap<u32, Instant>,
    max_reservation: Duration,
}

impl Default for IsoTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl IsoTimeline {
    /// 新建空时间轴。
    pub fn new() -> Self {
        Self {
            next: HashMap::new(),
            max_reservation: MAX_ISO_RESERVATION,
        }
    }

    /// 为一个等时 URB 预留完成时刻，返回应当等待到的绝对时刻。
    ///
    /// * 每包按 1 ms 计，单次上限为 250 ms；
    /// * 起点取 `max(now, 该端点上一次预留终点)`，避免空闲后突发补账。
    pub fn reserve(&mut self, endpoint: u32, packets: u32, now: Instant) -> Instant {
        let mut duration = Duration::from_millis(u64::from(packets));
        if duration > self.max_reservation {
            duration = self.max_reservation;
        }
        let previous = self.next.get(&endpoint).copied();
        let base = match previous {
            Some(previous) if previous > now => previous,
            _ => now,
        };
        let deadline = base + duration;
        self.next.insert(endpoint, deadline);
        deadline
    }

    /// 该端点当前的时间轴终点（未预留过时返回 `None`）。
    pub fn next_deadline(&self, endpoint: u32) -> Option<Instant> {
        self.next.get(&endpoint).copied()
    }

    /// 撤销队尾预约时，仅回收该端点最后一个有效请求之后的时间。
    pub(super) fn trim_endpoint(&mut self, endpoint: u32, last: Option<Instant>) {
        if let Some(deadline) = last {
            self.next.insert(endpoint, deadline);
        } else {
            self.next.remove(&endpoint);
        }
    }

    /// 清空时间轴（连接重建时使用）。
    pub fn reset(&mut self) {
        self.next.clear();
    }
}
