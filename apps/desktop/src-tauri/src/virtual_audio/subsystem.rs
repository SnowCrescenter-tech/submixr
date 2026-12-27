//! 虚拟音频子系统生命周期门面：装配 DeviceRegistry、USB/IP Server 与动态挂载管理器。

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use submixr_audio::registry::DeviceRegistry;
use submixr_virt::usbip::{Server, ServerConfig};

use crate::runtime_util::lock_unpoison;

use super::pool_manager::{dynamic_pool_manager_loop, TopologyCallback};
use super::reconcile::DynamicPoolState;
use super::status::{
    set_status, StartupSignal, VirtualAudioStatus, DEFAULT_LATENCY_MS, MIN_RESIDENT_CABLES,
};
use super::usbip_cli::{
    find_usbip_exe, is_submixr_local_bus_id, query_live_port_map, run_usbip_detach_port,
};

/// 已启动的虚拟音频子系统句柄。
///
/// 持有它就代表子系统在运行；支持按方案 B 对线缆槽位执行运行时热挂载/热卸载，
/// `Drop` 与主动退出时先卸载本机挂载的虚拟设备再通知后台线程收敛。
pub struct VirtualAudioSubsystem {
    /// 当前状态（后台线程会更新）
    status: Arc<StartupSignal>,
    /// 关闭信号
    shutdown: Arc<AtomicBool>,
    /// 设备注册表（fanout / DSP 要用它拿共享实例）。
    ///
    /// `None` 表示驱动缺失、设备未创建 —— 此时虚拟音频不可用，
    /// 调用方必须先查 [`Self::status`]。
    registry: Option<Arc<DeviceRegistry>>,
    /// 动态线缆池状态（受 Mutex + Condvar 驱动）
    pool_state: Arc<(Mutex<DynamicPoolState>, Condvar)>,
    /// 当前实际挂载的虚拟设备条数
    attached_count: Arc<AtomicUsize>,
    /// USB/IP 服务端实例（用于关机时唤醒阻塞中的 accept）
    server: Option<Arc<Server>>,
    /// 服务端端口
    #[allow(dead_code)]
    port: u16,
    /// 服务端线程句柄
    server_thread: Option<std::thread::JoinHandle<()>>,
    /// 挂载与热伸缩管理线程句柄
    attach_thread: Option<std::thread::JoinHandle<()>>,
}

/// 麦克风归录音线程持有。重调 DSP 时新线程先取得使用权，避免每次调参都重挂设备。
pub(crate) struct MicrophoneLease(Arc<(Mutex<DynamicPoolState>, Condvar)>);

impl MicrophoneLease {
    pub(super) fn acquire(pool: &Arc<(Mutex<DynamicPoolState>, Condvar)>) -> Self {
        lock_unpoison(&pool.0).mic_users += 1;
        Self(Arc::clone(pool))
    }

    /// 找到可用的物理输入并成功创建线程后才通知挂载，避免无麦克风时向系统发布静音输入。
    pub(crate) fn publish(&self) {
        let mut guard = lock_unpoison(&self.0 .0);
        let slot = guard.pool_capacity;
        if guard.desired_cables.insert(slot) {
            self.0 .1.notify_all();
        }
    }
}

impl Drop for MicrophoneLease {
    fn drop(&mut self) {
        let mut guard = lock_unpoison(&self.0 .0);
        guard.mic_users -= 1;
        let slot = guard.pool_capacity;
        if guard.mic_users == 0 && guard.desired_cables.remove(&slot) {
            self.0 .1.notify_all();
        }
    }
}

impl VirtualAudioSubsystem {
    pub(crate) fn acquire_microphone(&self) -> Option<(Arc<DeviceRegistry>, MicrophoneLease)> {
        if !self.status().is_available() || self.shutdown.load(Ordering::Acquire) {
            return None;
        }
        Some((self.registry()?, MicrophoneLease::acquire(&self.pool_state)))
    }

    fn dormant(
        status: Arc<StartupSignal>,
        shutdown: Arc<AtomicBool>,
        registry: Option<Arc<DeviceRegistry>>,
        pool_state: Arc<(Mutex<DynamicPoolState>, Condvar)>,
        attached_count: Arc<AtomicUsize>,
        port: u16,
    ) -> Self {
        Self {
            status,
            shutdown,
            registry,
            pool_state,
            attached_count,
            server: None,
            port,
            server_thread: None,
            attach_thread: None,
        }
    }

    /// 当前状态快照。
    #[must_use]
    pub fn status(&self) -> VirtualAudioStatus {
        self.status.snapshot()
    }

    pub(crate) fn startup_signal(&self) -> Arc<StartupSignal> {
        Arc::clone(&self.status)
    }

    /// 设备注册表。fanout / DSP / 路由都要从这里拿设备实例。
    ///
    /// 返回 `None` 表示虚拟音频未就绪（驱动缺失或启动失败），
    /// 调用方应降级而不是 panic。
    #[must_use]
    pub fn registry(&self) -> Option<Arc<DeviceRegistry>> {
        self.registry.as_ref().map(Arc::clone)
    }

    /// 当前已向 Windows 挂载的虚拟设备数量。
    #[allow(dead_code)]
    #[must_use]
    pub fn attached_count(&self) -> usize {
        self.attached_count.load(Ordering::Relaxed)
    }

    /// 更新当前业务期望激活的虚拟线缆槽位集合（自动强制包含线缆 0 即 `1-1`）。
    ///
    /// - 新增所需槽位会立刻在后台热挂载（`usbip attach`）
    /// - 不再占用的扩展槽位（`idx >= 1`）在经历 [`super::IDLE_DETACH_GRACE`] 后自动热卸载（`usbip detach`）
    pub fn sync_needed_cables(&self, needed: BTreeSet<usize>) {
        let (ref lock, ref cv) = *self.pool_state;
        let mut guard = lock_unpoison(lock);
        let needed = guard.playback_demand(needed);
        if guard.desired_cables != needed {
            crate::debug_log::info("virt", format!("同步动态虚拟通道需求集合：{needed:?}"));
            guard.desired_cables = needed;
            cv.notify_all();
        }
    }

    /// 程序退出前主动卸载所有由本进程挂载到 127.0.0.1 的虚拟设备，避免遗留幽灵/失联设备。
    fn detach_all_on_exit(&self) {
        let (port_map, attached_snapshot, pool_capacity) = {
            let g = lock_unpoison(&self.pool_state.0);
            (
                g.port_map.clone(),
                g.attached_cables.clone(),
                g.pool_capacity,
            )
        };

        if attached_snapshot.is_empty() && port_map.is_empty() {
            return;
        }
        if let Some(exe) = find_usbip_exe() {
            let live_map = query_live_port_map(&exe);
            let merged = if live_map.is_empty() {
                port_map
            } else {
                live_map
            };
            for (bus_id, port_num) in merged {
                if is_submixr_local_bus_id(&bus_id, pool_capacity + 1) {
                    match run_usbip_detach_port(&exe, port_num) {
                        Ok(()) => crate::debug_log::info(
                            "virt",
                            format!("退出清理：已卸载虚拟通道 {bus_id} (port {port_num})"),
                        ),
                        Err(e) => crate::debug_log::warn(
                            "virt",
                            format!("退出清理：卸载虚拟通道 {bus_id} 失败：{e}"),
                        ),
                    }
                }
            }
            self.attached_count.store(0, Ordering::Relaxed);
        }
    }

    /// 主动停止（幂等）。
    fn stop(&self) {
        if let Some(srv) = &self.server {
            srv.wake_shutdown(&self.shutdown);
        } else {
            self.shutdown.store(true, Ordering::SeqCst);
        }
        let _guard = lock_unpoison(&self.pool_state.0);
        self.pool_state.1.notify_all();
    }
}

impl Drop for VirtualAudioSubsystem {
    fn drop(&mut self) {
        self.stop();
        // 挂载中的命令可能在收到关闭信号后才返回，等其登记端口后再做清理。
        if let Some(h) = self.attach_thread.take() {
            let _ = h.join();
        }
        self.detach_all_on_exit();
        if let Some(h) = self.server_thread.take() {
            let _ = h.join();
        }
    }
}

/// 启动虚拟音频子系统（兼容旧签名：使用动态模式并在初始挂载指定槽位 0..cable_count）。
#[allow(dead_code)]
#[must_use]
pub fn start(cable_count: usize, port: u16) -> VirtualAudioSubsystem {
    start_with_latency(cable_count, port, DEFAULT_LATENCY_MS)
}

/// 启动虚拟音频子系统（兼容旧签名：初始挂载 0..cable_count）。
#[allow(dead_code)]
#[must_use]
pub fn start_with_latency(cable_count: usize, port: u16, latency_ms: u32) -> VirtualAudioSubsystem {
    let initial: BTreeSet<usize> = (0..cable_count).collect();
    start_dynamic(cable_count, initial, port, latency_ms, None)
}

/// 按方案 B 启动动态虚拟音频子系统。
///
/// * `pool_capacity` —— 内存槽位容量上限（未挂载的槽位对 Windows 完全不可见、零 CPU）
/// * `initial_cables` —— 启动即需挂载的播放槽位（自动确保包含 `0`）
/// * `port` —— USB/IP 监听端口（默认 [`super::DEFAULT_PORT`]）
/// * `latency_ms` —— 环形缓冲深度
/// * `on_topology_changed` —— 新增/卸载通道后回调通知主控刷新 WASAPI 与矩阵绑定
#[must_use]
pub fn start_dynamic(
    pool_capacity: usize,
    initial_cables: BTreeSet<usize>,
    port: u16,
    latency_ms: u32,
    on_topology_changed: Option<TopologyCallback>,
) -> VirtualAudioSubsystem {
    let status = Arc::new(StartupSignal::new());
    let shutdown = Arc::new(AtomicBool::new(false));
    let clamped_latency = latency_ms.clamp(20, 1000);
    let safe_capacity = pool_capacity.clamp(MIN_RESIDENT_CABLES, submixr_virt::MAX_CABLE_COUNT - 1);
    let mut normalized_init = initial_cables;
    normalized_init.insert(0);
    normalized_init.retain(|&idx| idx < safe_capacity);

    let pool_state = Arc::new((
        Mutex::new(DynamicPoolState {
            pool_capacity: safe_capacity,
            mic_users: 0,
            desired_cables: normalized_init.clone(),
            attached_cables: BTreeSet::new(),
            pending_detach: HashMap::new(),
            port_map: HashMap::new(),
        }),
        Condvar::new(),
    ));
    let attached_count = Arc::new(AtomicUsize::new(0));

    // ---- 第 1 步：全链路驱动与运行库实时自检（毫秒级 Win32 探针，绝不假报就绪后盲目 retry） ----
    let health = crate::driver_status::probe_driver_health();
    if let Some(fail_status) = VirtualAudioStatus::from_preflight_health(&health) {
        crate::debug_log::warn(
            "virt",
            format!("虚拟音频启动预检阻断：{}", fail_status.detailed_message()),
        );
        set_status(&status, fail_status);
        return VirtualAudioSubsystem::dormant(
            status,
            shutdown,
            None,
            pool_state,
            attached_count,
            port,
        );
    }

    // ---- 第 2 步：建逻辑注册表（全进程唯一一次 Device::new；未 attach 的槽位系统不可见） ----
    let registry = match DeviceRegistry::new_split(safe_capacity, clamped_latency) {
        Ok(r) => Some(Arc::new(r)),
        Err(e) => {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("创建设备失败：{e}"),
                },
            );
            crate::debug_log::error("virt", format!("创建虚拟设备池失败：{e}"));
            return VirtualAudioSubsystem::dormant(
                status,
                shutdown,
                None,
                pool_state,
                attached_count,
                port,
            );
        }
    };

    // ---- 第 3 步：服务端 ----
    let devices = registry
        .as_ref()
        .expect("上一步已确认注册表构造成功")
        .shared_devices();
    let cfg = ServerConfig::new(devices).with_port(port);
    let server = match Server::new(cfg) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("创建服务端失败：{e}"),
                },
            );
            return VirtualAudioSubsystem::dormant(
                status,
                shutdown,
                registry,
                pool_state,
                attached_count,
                port,
            );
        }
    };
    if let Err(e) = server.bind() {
        set_status(
            &status,
            VirtualAudioStatus::ServerFailed {
                reason: format!("绑定 127.0.0.1:{port} 失败：{e}"),
            },
        );
        crate::debug_log::error("virt", format!("绑定 USB/IP 端口 {port} 失败：{e}"));
        return VirtualAudioSubsystem::dormant(
            status,
            shutdown,
            registry,
            pool_state,
            attached_count,
            port,
        );
    }

    // ---- 第 4 步：serve 线程 ----
    let st = Arc::clone(&status);
    let sd = Arc::clone(&shutdown);
    let srv_run = Arc::clone(&server);
    let server_thread = std::thread::Builder::new()
        .name("submixr-virt".into())
        .spawn(move || {
            if let Err(e) = srv_run.serve(sd) {
                crate::debug_log::error("virt", format!("USB/IP 服务端异常退出：{e}"));
                set_status(
                    &st,
                    VirtualAudioStatus::ServerFailed {
                        reason: format!("服务端异常退出：{e}"),
                    },
                );
            }
        })
        .map_err(|e| {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("无法启动 USB/IP 服务线程：{e}"),
                },
            );
        })
        .ok();
    if server_thread.is_none() {
        return VirtualAudioSubsystem::dormant(
            status,
            shutdown,
            registry,
            pool_state,
            attached_count,
            port,
        );
    }

    // ---- 第 5 步：动态挂载/卸载管理线程 ----
    let mgr_status = Arc::clone(&status);
    let mgr_shutdown = Arc::clone(&shutdown);
    let mgr_pool = Arc::clone(&pool_state);
    let mgr_count = Arc::clone(&attached_count);
    let attach_thread = std::thread::Builder::new()
        .name("submixr-virt-mgr".into())
        .spawn(move || {
            dynamic_pool_manager_loop(
                port,
                normalized_init,
                mgr_status,
                mgr_shutdown,
                mgr_pool,
                mgr_count,
                on_topology_changed,
            );
        })
        .map_err(|e| {
            set_status(
                &status,
                VirtualAudioStatus::AttachFailed {
                    reason: format!("无法启动虚拟设备管理线程：{e}"),
                },
            );
        })
        .ok();

    VirtualAudioSubsystem {
        status,
        shutdown,
        registry,
        pool_state,
        attached_count,
        server: Some(server),
        port,
        server_thread,
        attach_thread,
    }
}
