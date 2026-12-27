//! 动态虚拟线缆池管理器：清理残余端口并调度按需热挂载/热卸载。

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use crate::runtime_util::lock_unpoison;

use super::reconcile::{compute_cable_reconcile, DynamicPoolState};
use super::status::{set_status, StartupSignal, VirtualAudioStatus, IDLE_DETACH_GRACE};
use super::usbip_cli::{
    attach_single_cable_with_retry, detach_single_cable, find_usbip_exe, is_submixr_local_bus_id,
    query_live_port_map, run_usbip_detach_port, AttachAttemptError,
};

/// 拓扑变化通知回调（只登记挂载状态，由系统设备事件驱动路由）。
pub type TopologyCallback = Arc<dyn Fn(&BTreeSet<usize>) + Send + Sync>;

fn publish_attached_ready(
    attached_cables: &BTreeSet<usize>,
    playback_capacity: usize,
    attached_count: &AtomicUsize,
    status: &Arc<StartupSignal>,
    port: u16,
) {
    let cables = attached_cables.range(..playback_capacity).count();
    attached_count.store(cables, Ordering::Relaxed);
    set_status(status, VirtualAudioStatus::Ready { cables, port });
}

/// 方案 B 动态通道管理器主循环：挂载初始必需通道，随后响应需求变更实时热挂载/宽限期后热卸载。
pub(super) fn dynamic_pool_manager_loop(
    port: u16,
    initial_cables: BTreeSet<usize>,
    status: Arc<StartupSignal>,
    shutdown: Arc<AtomicBool>,
    pool_state: Arc<(Mutex<DynamicPoolState>, Condvar)>,
    attached_count: Arc<AtomicUsize>,
    on_topology_changed: Option<TopologyCallback>,
) {
    let Some(exe) = find_usbip_exe() else {
        set_status(
            &status,
            VirtualAudioStatus::AttachFailed {
                reason: "找不到 usbip.exe".into(),
            },
        );
        return;
    };

    // 启动管理器前已同步绑定监听端口，避免额外的 TCP 探测连接。
    // 清理上一轮异常遗留的死链端口，防止重复占用 bus_id
    for (bus_id, port_num) in query_live_port_map(&exe) {
        if is_submixr_local_bus_id(&bus_id, submixr_virt::MAX_CABLE_COUNT) {
            let _ = run_usbip_detach_port(&exe, port_num);
        }
    }

    // 初始阶段挂载必需通道（最少 1 条 `1-1`）
    let mut attached_init = BTreeSet::new();
    let mut last_err: Option<String> = None;

    let capacity = lock_unpoison(&pool_state.0).pool_capacity;
    for &idx in &initial_cables {
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        match attach_single_cable_with_retry(&exe, port, idx, &shutdown, 12) {
            Ok(p) => {
                attached_init.insert(idx);
                // 后续通道挂载失败或中途退出也必须能清理已经成功的端口。
                let mut g = lock_unpoison(&pool_state.0);
                g.attached_cables.insert(idx);
                if let Some(pn) = p {
                    g.port_map.insert(format!("1-{}", idx + 1), pn);
                }
            }
            Err(AttachAttemptError::Fatal(reason)) => {
                set_status(
                    &status,
                    VirtualAudioStatus::AttachFailed {
                        reason: reason.clone(),
                    },
                );
                crate::debug_log::error("virt", format!("虚拟通道启动致命故障：{reason}"));
                return;
            }
            Err(AttachAttemptError::Retryable(e)) => {
                last_err = Some(e);
            }
        }
    }

    if attached_init.is_empty() {
        if !shutdown.load(Ordering::Relaxed) {
            let reason = last_err.unwrap_or_else(|| "未能挂载基础虚拟音频通道".into());
            set_status(
                &status,
                VirtualAudioStatus::AttachFailed {
                    reason: reason.clone(),
                },
            );
            crate::debug_log::error("virt", format!("初始挂载失败：{reason}"));
        }
        return;
    }

    if let Some(cb) = &on_topology_changed {
        cb(&attached_init);
    }
    publish_attached_ready(&attached_init, capacity, &attached_count, &status, port);
    eprintln!(
        "[virt] 动态虚拟音频已就绪：已按需挂载 {} 条通道，端口 {port}",
        attached_init.len()
    );
    crate::debug_log::info(
        "virt",
        format!(
            "初始挂载完成：{} 条活跃 {:?}（池上限 {capacity}）",
            attached_init.len(),
            attached_init,
        ),
    );

    while !shutdown.load(Ordering::Relaxed) {
        let now = Instant::now();
        let (to_attach, to_detach, mut local_port_map, desired) = {
            let mut g = lock_unpoison(&pool_state.0);
            let desired = g.desired_cables.clone();
            let attached = g.attached_cables.clone();
            let (att, mut det) = compute_cable_reconcile(
                &attached,
                &desired,
                &mut g.pending_detach,
                now,
                IDLE_DETACH_GRACE,
            );
            g.detach_idle_mic(&mut det);
            (att, det, g.port_map.clone(), desired)
        };

        let mut topology_dirty = false;
        let mut fatal_attach = false;

        for idx in to_attach {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            if !lock_unpoison(&pool_state.0).desired_cables.contains(&idx) {
                continue;
            }
            match attach_single_cable_with_retry(&exe, port, idx, &shutdown, 6) {
                Ok(p) => {
                    let mut g = lock_unpoison(&pool_state.0);
                    g.attached_cables.insert(idx);
                    if let Some(pn) = p {
                        g.port_map.insert(format!("1-{}", idx + 1), pn);
                    }
                    publish_attached_ready(
                        &g.attached_cables,
                        capacity,
                        &attached_count,
                        &status,
                        port,
                    );
                    topology_dirty |= idx < capacity;
                }
                Err(AttachAttemptError::Fatal(reason)) => {
                    crate::debug_log::error(
                        "virt",
                        format!("动态热挂载 1-{} 致命错误：{reason}", idx + 1),
                    );
                    fatal_attach = true;
                    break;
                }
                Err(AttachAttemptError::Retryable(e)) => {
                    crate::debug_log::warn("virt", format!("动态热挂载 1-{} 暂失败：{e}", idx + 1));
                }
            }
        }

        for idx in to_detach {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            if lock_unpoison(&pool_state.0).desired_cables.contains(&idx) {
                continue;
            }
            if detach_single_cable(&exe, idx, &mut local_port_map) {
                let mut g = lock_unpoison(&pool_state.0);
                g.attached_cables.remove(&idx);
                g.port_map.remove(&format!("1-{}", idx + 1));
                publish_attached_ready(
                    &g.attached_cables,
                    capacity,
                    &attached_count,
                    &status,
                    port,
                );
                topology_dirty |= idx < capacity;
            }
        }

        if topology_dirty {
            if let Some(cb) = &on_topology_changed {
                let attached = lock_unpoison(&pool_state.0).attached_cables.clone();
                cb(&attached);
            }
        }

        let guard = lock_unpoison(&pool_state.0);
        // 宽限期内允许有闲置通道。只在需求变化、到期或关闭时唤醒，
        // 否则等待谓词会因尚未卸载的通道一直为假，导致整段宽限期忙等。
        let unchanged = |g: &mut DynamicPoolState| {
            !shutdown.load(Ordering::Acquire) && g.desired_cables == desired
        };
        if let Some(at) = guard.next_wake(Instant::now(), fatal_attach) {
            drop(
                pool_state
                    .1
                    .wait_timeout_while(
                        guard,
                        at.saturating_duration_since(Instant::now()),
                        unchanged,
                    )
                    .unwrap_or_else(|p| p.into_inner()),
            );
        } else {
            drop(
                pool_state
                    .1
                    .wait_while(guard, unchanged)
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
    }
}
