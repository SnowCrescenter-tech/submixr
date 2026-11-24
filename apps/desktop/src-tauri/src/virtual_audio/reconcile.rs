//! 动态虚拟线缆槽位池状态与热挂/热卸调和纯函数。

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

pub(super) struct DynamicPoolState {
    pub(super) pool_capacity: usize,
    pub(super) desired_cables: BTreeSet<usize>,
    pub(super) attached_cables: BTreeSet<usize>,
    pub(super) pending_detach: HashMap<usize, Instant>,
    pub(super) port_map: HashMap<String, u32>,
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
