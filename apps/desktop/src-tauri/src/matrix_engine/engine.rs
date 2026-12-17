//! N×M 矩阵混音引擎主控入口：拓扑增量调度、缓冲档位热更新与安全停机。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use submixr_audio::endpoint::EndpointInfo;
use submixr_audio::format::AudioFormat;
use submixr_audio::registry::DeviceRegistry;

use crate::audio_common::{format_is_supported_for_render, is_target_endpoint};
use crate::runtime_util::lock_unpoison;

use super::dto::{cap_samples_for_ms, MatrixPhysicalOutDto, MatrixPlan, MatrixStatusDto, PullerCmd};
use super::monitor::{run_monitor_loop, MatrixInner};
use super::puller::run_puller_loop;
use super::runtime::{read_branch_state, PhysOutRuntime};

/// N×M 矩阵混音引擎句柄。
pub struct MatrixEngine {
    inner: Arc<Mutex<MatrixInner>>,
    stop: Arc<AtomicBool>,
    outputs_active: Arc<AtomicBool>,
    wake: Arc<(Mutex<()>, Condvar)>,
    failure_wake: Arc<crate::runtime_util::RouteWake>,
    puller_tx: Mutex<Option<mpsc::Sender<PullerCmd>>>,
    puller: Mutex<Option<JoinHandle<()>>>,
    monitor: Mutex<Option<JoinHandle<()>>>,
}

impl Default for MatrixEngine {
    fn default() -> Self {
        Self::new(140)
    }
}

impl MatrixEngine {
    /// 创建尚未绑定注册表的矩阵引擎实例。
    #[must_use]
    pub fn new(buffer_ms: u32) -> Self {
        Self {
            inner: Arc::new(Mutex::new(MatrixInner {
                registry: None,
                buffer_ms: buffer_ms.clamp(80, 400),
                plan: MatrixPlan::new(),
                outputs: BTreeMap::new(),
            })),
            stop: Arc::new(AtomicBool::new(false)),
            outputs_active: Arc::new(AtomicBool::new(false)),
            wake: Arc::new((Mutex::new(()), Condvar::new())),
            failure_wake: Arc::default(),
            puller_tx: Mutex::new(None),
            puller: Mutex::new(None),
            monitor: Mutex::new(None),
        }
    }

    /// 绑定物理输出分支失败时的外部唤醒器（供事件驱动监视器进入 5s 兜底自愈周期）。
    pub fn bind_failure_wake(&self, tx: mpsc::SyncSender<()>) {
        self.failure_wake.bind(tx);
    }

    /// 绑定虚拟设备注册表并启动后台 Puller 与 PI 监控线程（幂等）。
    pub fn start_with_registry(&self, registry: Arc<DeviceRegistry>, buffer_ms: u32) {
        let (plan_snap, max_samples) = {
            let mut g = self.lock_inner();
            g.registry = Some(Arc::clone(&registry));
            g.buffer_ms = buffer_ms.clamp(80, 400);
            (g.plan.clone(), cap_samples_for_ms(g.buffer_ms))
        };
        self.stop.store(false, Ordering::Release);
        if let Some(tx) = self.ensure_threads() {
            let _ = tx.send(PullerCmd::SyncPlan {
                registry: Some(registry),
                plan: plan_snap,
                max_samples,
            });
        }
        self.notify_monitor();
    }

    /// 运行期更新目标缓冲延迟（同步重建现存物理分支 `rtrb` 队列与 Puller 容量上限）。
    pub fn set_buffer_ms(&self, buffer_ms: u32) {
        let clamped = buffer_ms.clamp(80, 400);
        let (reg, plan, max_samples, old_outputs) = {
            let mut g = self.lock_inner();
            let changed = g.buffer_ms != clamped;
            g.buffer_ms = clamped;
            let old = if changed && !g.outputs.is_empty() {
                std::mem::take(&mut g.outputs)
            } else {
                BTreeMap::new()
            };
            (
                g.registry.clone(),
                g.plan.clone(),
                cap_samples_for_ms(g.buffer_ms),
                old,
            )
        };

        if !old_outputs.is_empty() {
            let mut rebuilt = Vec::with_capacity(old_outputs.len());
            for (ep_id, mut rt) in old_outputs {
                match rt.rebuild_with_buffer_ms(clamped) {
                    Ok(next_rt) => rebuilt.push((ep_id, next_rt)),
                    Err(e) => {
                        crate::debug_log::warn(
                            "matrix",
                            format!("切换缓冲档位重建分支「{}」失败：{e}", rt.label),
                        );
                    }
                }
            }
            if !rebuilt.is_empty() {
                let mut g = self.lock_inner();
                for (ep_id, mut next_rt) in rebuilt {
                    if let Some(feeds) = g.plan.get(&ep_id) {
                        next_rt.feed_count = feeds.len();
                        g.outputs.entry(ep_id).or_insert(next_rt);
                    } else {
                        next_rt.stop();
                    }
                }
            }
        }

        if let Ok(slot) = self.puller_tx.lock() {
            if let Some(tx) = slot.as_ref() {
                let _ = tx.send(PullerCmd::SyncPlan {
                    registry: reg,
                    plan,
                    max_samples,
                });
            }
        }
    }

    /// 当前目标缓冲时长（ms）。
    #[allow(dead_code)]
    #[must_use]
    pub fn buffer_ms(&self) -> u32 {
        self.lock_inner().buffer_ms
    }

    /// 增量应用矩阵计划：仅增删变化或重连的物理设备，健康设备不断音。
    pub fn apply_plan(&self, plan: MatrixPlan, endpoints: &[EndpointInfo]) {
        let tx_opt = self.ensure_threads();
        let buffer_ms;
        let reg_opt;
        let to_stop: Vec<PhysOutRuntime>;
        let mut to_start: Vec<(String, String, AudioFormat, usize)> = Vec::new();
        let mut skipped_warnings: Vec<String> = Vec::new();

        {
            let mut g = self.lock_inner();
            buffer_ms = g.buffer_ms;
            reg_opt = g.registry.clone();
            g.plan = plan.clone();

            let remove_ids: Vec<String> = g
                .outputs
                .keys()
                .filter(|id| !plan.contains_key(*id))
                .cloned()
                .collect();
            let mut removed = Vec::with_capacity(remove_ids.len());
            for id in remove_ids {
                if let Some(rt) = g.outputs.remove(&id) {
                    removed.push(rt);
                }
            }

            let mut retry_ids = Vec::new();
            for (ep_id, feeds) in &plan {
                if let Some(rt) = g.outputs.get_mut(ep_id) {
                    rt.feed_count = feeds.len();
                    if read_branch_state(&rt.state).is_failed()
                        && endpoints.iter().any(|e| &e.device.endpoint_id == ep_id)
                    {
                        retry_ids.push(ep_id.clone());
                    }
                }
            }
            for id in retry_ids {
                if let Some(rt) = g.outputs.remove(&id) {
                    removed.push(rt);
                }
            }
            to_stop = removed;

            for (ep_id, feeds) in &plan {
                if g.outputs.contains_key(ep_id) {
                    continue;
                }
                let Some(ep) = endpoints.iter().find(|e| &e.device.endpoint_id == ep_id) else {
                    skipped_warnings.push(format!(
                        "目标物理设备在当前 WASAPI 枚举中未找到，已跳过：endpoint_id={ep_id}"
                    ));
                    continue;
                };
                if !is_target_endpoint(ep.name()) {
                    skipped_warnings.push(format!(
                        "目标设备「{}」被判定为自有虚拟设备并被拒绝（防回环）：{}",
                        ep.device.friendly_name, ep_id
                    ));
                    continue;
                }
                if !format_is_supported_for_render(ep.mix_format) {
                    skipped_warnings.push(format!(
                        "目标设备「{}」原生格式 {} 超出支持范围，已跳过",
                        ep.device.friendly_name, ep.mix_format
                    ));
                    continue;
                }
                to_start.push((
                    ep_id.clone(),
                    ep.device.friendly_name.clone(),
                    ep.mix_format,
                    feeds.len(),
                ));
            }
        }

        for msg in skipped_warnings {
            crate::debug_log::warn("matrix", msg);
        }

        for mut rt in to_stop {
            rt.stop();
        }

        let Some(cmd_tx) = tx_opt else {
            return;
        };
        let mut started = Vec::with_capacity(to_start.len());
        for (ep_id, label, native_fmt, feed_count) in to_start {
            match PhysOutRuntime::start(
                ep_id.clone(),
                label.clone(),
                native_fmt,
                buffer_ms,
                feed_count,
                cmd_tx.clone(),
                Arc::clone(&self.failure_wake),
            ) {
                Ok(rt) => {
                    crate::debug_log::info(
                        "matrix",
                        format!(
                            "已启动物理混音输出「{label}」（{feed_count} 路虚拟输入，原生格式 {native_fmt}，缓冲 {buffer_ms}ms）"
                        ),
                    );
                    started.push((ep_id, rt));
                }
                Err(e) => {
                    eprintln!("[matrix] 启动物理输出「{label}」失败：{e}");
                    crate::debug_log::error("matrix", format!("启动物理输出「{label}」失败：{e}"));
                }
            }
        }

        if !started.is_empty() {
            let mut g = self.lock_inner();
            for (ep_id, mut rt) in started {
                if let Some(feeds) = g.plan.get(&ep_id) {
                    rt.feed_count = feeds.len();
                    g.outputs.entry(ep_id).or_insert(rt);
                } else {
                    rt.stop();
                }
            }
        }

        let active_now = {
            let g = self.lock_inner();
            !g.outputs.is_empty()
        };
        self.outputs_active.store(active_now, Ordering::Release);

        let _ = cmd_tx.send(PullerCmd::SyncPlan {
            registry: reg_opt,
            plan,
            max_samples: cap_samples_for_ms(buffer_ms),
        });
        self.notify_monitor();
    }

    fn notify_monitor(&self) {
        // 与监控线程检查停止和输出标记的临界区同步，避免空闲关机时丢失唤醒。
        let _guard = lock_unpoison(&self.wake.0);
        self.wake.1.notify_all();
    }

    /// 重试判断只需检查分支状态，避免构造完整状态快照。
    pub fn has_failed_outputs(&self) -> bool {
        self.lock_inner()
            .outputs
            .values()
            .any(|rt| lock_unpoison(&rt.state).is_failed())
    }

    /// 快照当前矩阵引擎状态。
    #[must_use]
    pub fn status(&self, cable_limit: usize, active_cables: usize) -> MatrixStatusDto {
        let g = self.lock_inner();
        let running = g.registry.is_some();
        let total_cables = g.registry.as_ref().map(|r| r.len()).unwrap_or(cable_limit);

        let outputs = g
            .outputs
            .values()
            .map(|rt| {
                let st = read_branch_state(&rt.state);
                MatrixPhysicalOutDto {
                    endpoint_id: rt.endpoint_id.clone(),
                    label: rt.label.clone(),
                    state: st.as_str().to_string(),
                    error: st.reason().map(str::to_string),
                    feed_count: rt.feed_count,
                    fill_ratio: rt.stats.fill_ratio(),
                    buffer_latency_ms: rt.stats.buffer_latency_ms(),
                    underflows: rt.stats.underflows.load(Ordering::Relaxed),
                    overflows: rt.stats.overflows.load(Ordering::Relaxed),
                }
            })
            .collect();

        MatrixStatusDto {
            running,
            buffer_ms: g.buffer_ms,
            total_cables,
            active_cables,
            outputs,
        }
    }

    /// 停止全部后台线程与渲染输出。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.outputs_active.store(false, Ordering::Release);
        self.notify_monitor();
        if let Ok(mut tx_slot) = self.puller_tx.lock() {
            if let Some(tx) = tx_slot.take() {
                let _ = tx.send(PullerCmd::Shutdown);
            }
        }
        if let Ok(mut slot) = self.puller.lock() {
            if let Some(h) = slot.take() {
                let _ = h.join();
            }
        }
        if let Ok(mut slot) = self.monitor.lock() {
            if let Some(h) = slot.take() {
                let _ = h.join();
            }
        }
        let mut g = self.lock_inner();
        let mut all: Vec<PhysOutRuntime> = std::mem::take(&mut g.outputs).into_values().collect();
        drop(g);
        for rt in &mut all {
            rt.stop();
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, MatrixInner> {
        lock_unpoison(&self.inner)
    }

    fn ensure_threads(&self) -> Option<mpsc::Sender<PullerCmd>> {
        let tx = {
            let mut tx_slot = lock_unpoison(&self.puller_tx);
            let mut pull_slot = lock_unpoison(&self.puller);
            if pull_slot.is_none() || tx_slot.is_none() {
                let (sender, receiver) = mpsc::channel();
                let stop = Arc::clone(&self.stop);
                let wake_tx = sender.clone();
                *pull_slot = std::thread::Builder::new()
                    .name("submixr-matrix-puller".into())
                    .spawn(move || run_puller_loop(receiver, wake_tx, stop))
                    .ok();
                *tx_slot = Some(sender.clone());
                Some(sender)
            } else {
                tx_slot.clone()
            }
        };

        if let Ok(mut m) = self.monitor.lock() {
            if m.is_none() {
                let inner = Arc::clone(&self.inner);
                let stop = Arc::clone(&self.stop);
                let outputs_active = Arc::clone(&self.outputs_active);
                let wake = Arc::clone(&self.wake);
                *m = std::thread::Builder::new()
                    .name("submixr-matrix-monitor".into())
                    .spawn(move || run_monitor_loop(inner, stop, outputs_active, wake))
                    .ok();
            }
        }

        tx
    }
}

impl Drop for MatrixEngine {
    fn drop(&mut self) {
        self.stop();
    }
}
