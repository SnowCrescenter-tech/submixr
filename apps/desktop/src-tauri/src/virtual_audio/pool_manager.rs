//! 动态虚拟线缆池管理器：等待 USB/IP 服务端口就绪、清理残余端口并调度按需热挂载/热卸载。

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

use super::reconcile::{compute_cable_reconcile, DynamicPoolState};
use super::status::{set_status, VirtualAudioStatus, IDLE_DETACH_GRACE};
use super::usbip_cli::{
    attach_single_cable_with_retry, detach_single_cable, find_usbip_exe, is_submixr_local_bus_id,
    query_live_port_map, run_usbip_detach_port, AttachAttemptError,
};

/// 拓扑变化通知回调（热挂载或热卸载后触发 WASAPI 重枚举与矩阵绑定）。
pub type TopologyCallback = Arc<dyn Fn() + Send + Sync>;

/// 轮询等待 TCP 端口可连（可被退出信号及时中断）。
pub(super) fn wait_port_ready_until(port: u16, timeout: Duration, shutdown: &AtomicBool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if shutdown.load(Ordering::Relaxed) {
            return false;
        }
        if std::net::TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}").parse().unwrap_or_else(|_| {
                unreachable!("127.0.0.1:{port} 必须能解析")
            }),
            Duration::from_millis(100),
        )
        .is_ok()
        {
            crate::debug_log::debug("virt", format!("USB/IP 本地监听端口 127.0.0.1:{port} 已就绪"));
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    crate::debug_log::warn("virt", format!("等待 127.0.0.1:{port} 就绪超时（{timeout:?}）"));
    false
}

/// 轮询等待 TCP 端口可连（供测试调用）。
#[cfg(test)]
pub(super) fn wait_port_ready(port: u16, timeout: Duration) -> bool {
    wait_port_ready_until(port, timeout, &AtomicBool::new(false))
}

fn publish_attached_ready(
    attached_cables: &BTreeSet<usize>,
    attached_count: &AtomicUsize,
    status: &Arc<Mutex<VirtualAudioStatus>>,
    port: u16,
) {
    let cables = attached_cables.len();
    attached_count.store(cables, Ordering::Relaxed);
    set_status(status, VirtualAudioStatus::Ready { cables, port });
}

/// 方案 B 动态通道管理器主循环：先等待端口就绪并挂载初始必需通道，随后响应需求变更实时热挂载/宽限期后热卸载。
pub(super) fn dynamic_pool_manager_loop(
    port: u16,
    initial_cables: BTreeSet<usize>,
    status: Arc<Mutex<VirtualAudioStatus>>,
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

    if !wait_port_ready_until(port, Duration::from_secs(8), &shutdown) {
        if !shutdown.load(Ordering::Relaxed) {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("服务端端口 {port} 始终未就绪"),
                },
            );
        }
        return;
    }

    // 清理上一轮异常遗留的死链端口，防止重复占用 bus_id
    for (bus_id, port_num) in query_live_port_map(&exe) {
        if is_submixr_local_bus_id(&bus_id, submixr_virt::MAX_CABLE_COUNT) {
            let _ = run_usbip_detach_port(&exe, port_num);
        }
    }

    // 初始阶段挂载必需通道（最少 1 条 `1-1`）
    let mut attached_init = BTreeSet::new();
    let mut port_map_init = HashMap::new();
    let mut last_err: Option<String> = None;

    for &idx in &initial_cables {
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        match attach_single_cable_with_retry(&exe, port, idx, &shutdown, 12) {
            Ok(p) => {
                attached_init.insert(idx);
                if let Some(pn) = p {
                    port_map_init.insert(format!("1-{}", idx + 1), pn);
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

    let capacity = {
        let mut g = lock_unpoison(&pool_state.0);
        g.attached_cables = attached_init.clone();
        g.port_map.extend(port_map_init);
        g.pool_capacity
    };
    publish_attached_ready(&attached_init, &attached_count, &status, port);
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
    if let Some(cb) = &on_topology_changed {
        let cb_init = Arc::clone(cb);
        let _ = std::thread::Builder::new()
            .name("submixr-virt-init-topo".into())
            .spawn(move || cb_init());
    }

    while !shutdown.load(Ordering::Relaxed) {
        let now = Instant::now();
        let next_detach_wait = {
            let mut g = lock_unpoison(&pool_state.0);
            let desired = g.desired_cables.clone();
            let attached = g.attached_cables.clone();
            let (att, det) = compute_cable_reconcile(
                &attached,
                &desired,
                &mut g.pending_detach,
                now,
                IDLE_DETACH_GRACE,
            );
            let min_wait = g
                .pending_detach
                .values()
                .map(|since| IDLE_DETACH_GRACE.saturating_sub(now.saturating_duration_since(*since)))
                .min()
                .map(|d| d.max(Duration::from_millis(50)));
            (att, det, g.port_map.clone(), min_wait)
        };
        let (to_attach, to_detach, mut local_port_map, next_detach_wait) = next_detach_wait;

        let mut topology_dirty = false;

        for idx in to_attach {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            match attach_single_cable_with_retry(&exe, port, idx, &shutdown, 6) {
                Ok(p) => {
                    let mut g = lock_unpoison(&pool_state.0);
                    g.attached_cables.insert(idx);
                    if let Some(pn) = p {
                        g.port_map.insert(format!("1-{}", idx + 1), pn);
                    }
                    publish_attached_ready(&g.attached_cables, &attached_count, &status, port);
                    topology_dirty = true;
                }
                Err(AttachAttemptError::Fatal(reason)) => {
                    crate::debug_log::error(
                        "virt",
                        format!("动态热挂载 1-{} 致命错误：{reason}", idx + 1),
                    );
                    break;
                }
                Err(AttachAttemptError::Retryable(e)) => {
                    crate::debug_log::warn(
                        "virt",
                        format!("动态热挂载 1-{} 暂失败：{e}", idx + 1),
                    );
                }
            }
        }

        for idx in to_detach {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            if detach_single_cable(&exe, idx, &mut local_port_map) {
                let mut g = lock_unpoison(&pool_state.0);
                g.attached_cables.remove(&idx);
                g.port_map.remove(&format!("1-{}", idx + 1));
                publish_attached_ready(&g.attached_cables, &attached_count, &status, port);
                topology_dirty = true;
            }
        }

        if topology_dirty {
            if let Some(cb) = &on_topology_changed {
                cb();
            }
        }

        let guard = lock_unpoison(&pool_state.0);
        if let Some(wait_dur) = next_detach_wait {
            drop(
                pool_state
                    .1
                    .wait_timeout_while(guard, wait_dur, |g| {
                        !shutdown.load(Ordering::Relaxed)
                            && g.desired_cables.iter().all(|i| g.attached_cables.contains(i))
                            && !g
                                .attached_cables
                                .iter()
                                .any(|i| *i != 0 && !g.desired_cables.contains(i))
                    })
                    .unwrap_or_else(|p| p.into_inner()),
            );
        } else {
            drop(
                pool_state
                    .1
                    .wait_while(guard, |g| {
                        !shutdown.load(Ordering::Relaxed)
                            && g.desired_cables.iter().all(|i| g.attached_cables.contains(i))
                            && !g
                                .attached_cables
                                .iter()
                                .any(|i| *i != 0 && !g.desired_cables.contains(i))
                    })
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
    }
}
