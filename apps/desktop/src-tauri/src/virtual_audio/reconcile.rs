//! 动态虚拟线缆槽位池状态与热挂/热卸调和纯函数。

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct DynamicPoolState {
    pub(super) pool_capacity: usize,
    pub(super) mic_users: usize,
    pub(super) desired_cables: BTreeSet<usize>,
    pub(super) attached_cables: BTreeSet<usize>,
    pub(super) pending_detach: HashMap<usize, Instant>,
    pub(super) port_map: HashMap<String, u32>,
}

impl DynamicPoolState {
    /// 独立麦克风占用播放池之外的最后一个 USB 设备号，仅由 DSP 生命周期控制。
    pub(super) fn playback_demand(&self, mut needed: BTreeSet<usize>) -> BTreeSet<usize> {
        needed.insert(0);
        needed.retain(|&idx| idx < self.pool_capacity);
        if self.desired_cables.contains(&self.pool_capacity) {
            needed.insert(self.pool_capacity);
        }
        needed
    }

    /// 正常闲置仅等到卸载期限，临时故障退避，致命挂载错误等待需求改变。
    pub(super) fn next_wake(&self, now: Instant, fatal_attach: bool) -> Option<Instant> {
        let detach = self
            .pending_detach
            .values()
            .min()
            .map(|since| *since + super::status::IDLE_DETACH_GRACE);
        let retry_attach = !fatal_attach && !self.desired_cables.is_subset(&self.attached_cables);
        let retry_detach = self
            .attached_cables
            .difference(&self.desired_cables)
            .any(|i| !self.pending_detach.contains_key(i));
        let retry = (retry_attach || retry_detach).then(|| now + Duration::from_secs(5));
        detach.into_iter().chain(retry).min()
    }

    /// 停用 DSP 后不能继续给游戏提供静音输入，录音不适用播放通道的闲置宽限期。
    pub(super) fn detach_idle_mic(&mut self, to_detach: &mut Vec<usize>) {
        if self.pending_detach.remove(&self.pool_capacity).is_some() {
            to_detach.push(self.pool_capacity);
        }
    }
}

/// 纯函数：依据已挂载集合与需求集合算出本轮应立即 `attach` 与宽限满后应 `detach` 的槽位索引。
///
/// 硬约束：索引 `0`（即 `1-1`）作为方案 B 常驻基准通道，永不进入 `to_detach`。
#[must_use]
pub fn compute_cable_reconcile(
    attached: &BTreeSet<usize>,
    needed: &BTreeSet<usize>,
    pending_detach: &mut HashMap<usize, Instant>,
    now: Instant,
    grace: Duration,
) -> (Vec<usize>, Vec<usize>) {
    let mut to_attach = Vec::new();
    let mut to_detach = Vec::new();

    for &idx in needed {
        pending_detach.remove(&idx);
        if !attached.contains(&idx) {
            to_attach.push(idx);
        }
    }

    for &idx in attached {
        if idx == 0 || needed.contains(&idx) {
            pending_detach.remove(&idx);
            continue;
        }
        let started_at = *pending_detach.entry(idx).or_insert(now);
        if now.saturating_duration_since(started_at) >= grace {
            to_detach.push(idx);
        }
    }

    for &idx in &to_detach {
        pending_detach.remove(&idx);
    }
    pending_detach.retain(|idx, _| *idx != 0 && attached.contains(idx) && !needed.contains(idx));

    (to_attach, to_detach)
}
