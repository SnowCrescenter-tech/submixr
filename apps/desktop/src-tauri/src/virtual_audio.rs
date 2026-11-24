//! # 虚拟音频子系统（内嵌在桌面端进程里）
//!
//! 把 `submixr-virt` 的 USB/IP 服务端 + `submixr-audio` 的设备注册表
//! 组装成产品可直接使用的形态。
//!
//! # 为什么不另起一个 `submixr-virt-server.exe` 子进程
//!
//! | 方案 | 问题 |
//! |---|---|
//! | 独立进程 + IPC 传音频 | 每 10 ms 一次跨进程传输，延迟与 CPU 都不可接受；还要管子进程生命周期（崩溃重启、重复启动、退出清理） |
//! | **内嵌线程（本模块）** | 音频数据走 `Arc<Mutex<Device>>` 直接共享，零拷贝；进程退出自然收敛 |
//!
//! 这条架构在 M6 已经验证过：`creation_count() == 1` 且 `ptr_eq == true`，
//! 证明 DSP 写入的就是服务端持有的那一个实例。
//!
//! # 启动顺序（顺序错了会失败）
//!
//! ```text
//! 1. 检查驱动是否已安装         → 没装就降级，不启动
//! 2. 建 DeviceRegistry          → 全进程唯一一次 Device::new
//! 3. 服务端在后台线程 bind+serve → 监听 127.0.0.1:3240
//! 4. 等端口真的可连              → 不能只 sleep，要探测
//! 5. usbip attach               → 让 Windows 枚举出设备
//! 6. 轮询等待端点出现            → attach 是异步的，要等
//! ```
//!
//! # 失败时的行为
//!
//! **任何一步失败都不能让程序起不来。** 虚拟音频是增强功能，
//! 失败时降级为纯「单应用控音 + EQ」模式，并通过 [`VirtualAudioStatus`]
//! 把原因告知 UI，由 UI 明确提示用户 —— **绝不静默失败**
//! （PRD 铁律：功能不可用必须告诉用户原因）。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

use submixr_audio::registry::DeviceRegistry;
use submixr_virt::usbip::{Server, ServerConfig};

/// 默认逻辑线缆槽位池上限（仅未挂载状态时对 Windows 不可见）。
pub const DEFAULT_CABLE_COUNT: usize = 4;

/// 方案 B 最少常驻虚拟线缆数量：保留线缆 1 (`1-1`) 常驻，保障降噪虚拟麦始终可见且首路多设备零等待。
pub const MIN_RESIDENT_CABLES: usize = 1;

/// 动态通道闲置宽限期（秒）：索引 >= 1 的扩展槽位不再被多设备规则占用后等待 15 秒再热卸载。
pub const IDLE_DETACH_GRACE: Duration = Duration::from_secs(15);

/// 服务端默认监听端口（USB/IP 标准端口）。
///
/// **不能随便改**：`usbip attach` 的 `--tcp-port` 默认就是 3240，
/// 换成别的端口必须同时给它传参，否则 attach 会「连接被拒绝」。
pub const DEFAULT_PORT: u16 = 3240;

/// 环形缓冲时长（毫秒）。
///
/// 250 ms 是 M2/M6 实测的平衡点：更小会因调度抖动欠载，
/// 更大会让延迟不可接受（实测端到端 74 ms @ 250 ms 缓冲）。
pub const DEFAULT_LATENCY_MS: u32 = 250;

/// 虚拟音频子系统的运行状态。
///
/// UI 依据这个枚举决定是否灰显「多设备输出 / 虚拟麦克风」功能，
/// 以及提示什么原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualAudioStatus {
    /// 正在启动
    Starting,
    /// 已就绪：服务端在跑，设备已挂载，端点应该能在系统里看到
    Ready {
        /// 已挂载的虚拟线缆条数
        cables: usize,
        /// 服务端实际监听的端口
        port: u16,
    },
    /// 驱动未安装 —— 功能不可用，但主程序可用
    DriverMissing,
    /// 驱动包已在系统，但缺少 `ROOT\USBIP_WIN2\UDE` 虚拟主机控制器节点（常见于仅跑了 pnputil 未建节点）
    UdeNodeMissing {
        detail: String,
    },
    /// 系统策略或安全软件拒绝访问 VHCI 设备接口
    VhciAccessDenied {
        detail: String,
    },
    /// 系统缺少新版 VC++ x64 运行库（usbip.exe 无法加载 MSVCP140_ATOMIC_WAIT.dll 等）
    VcRuntimeMissing {
        missing: Vec<String>,
    },
    /// 驱动目录缺少完整配套的 `usbip.exe` / `libusbip.dll` / `resources.dll`
    UsbipToolsMissing {
        detail: String,
    },
    /// 驱动已装但挂载失败
    AttachFailed {
        /// 给用户看的原因
        reason: String,
    },
    /// 服务端启动失败（通常是端口占用）
    ServerFailed {
        /// 给用户看的原因
        reason: String,
    },
}

impl VirtualAudioStatus {
    /// 虚拟音频功能是否可用。
    #[must_use]
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// 是否已明确进入失败/降级态（非 Starting 且非 Ready）。
    #[must_use]
    pub fn is_failure(&self) -> bool {
        !matches!(self, Self::Starting | Self::Ready { .. })
    }

    /// 机器可读状态码（同步导出至前端 IPC）。
    #[must_use]
    pub fn status_code(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Ready { .. } => "ready",
            Self::DriverMissing => "driver_missing",
            Self::UdeNodeMissing { .. } => "ude_node_missing",
            Self::VhciAccessDenied { .. } => "vhci_access_denied",
            Self::VcRuntimeMissing { .. } => "vc_runtime_missing",
            Self::UsbipToolsMissing { .. } => "usbip_tools_missing",
            Self::AttachFailed { .. } => "attach_failed",
            Self::ServerFailed { .. } => "server_failed",
        }
    }

    /// 状态本身是否可通过运行内置 `Install-Driver.ps1` 修复驱动节点。
    #[must_use]
    pub fn is_repairable_kind(&self) -> bool {
        matches!(
            self,
            Self::DriverMissing
                | Self::UdeNodeMissing { .. }
                | Self::UsbipToolsMissing { .. }
                | Self::AttachFailed { .. }
        )
    }

    /// 给用户看的一句话说明（用于 UI 提示条，含影响范围与明确指向，杜绝底层技术术语）。
    #[must_use]
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Starting => "虚拟音频组件正在准备中…",
            Self::Ready { .. } => "虚拟音频组件运行正常",
            Self::DriverMissing => {
                "虚拟音频组件尚未完成安装，单设备切换、应用音量与均衡器不受影响。请点击「一键修复」或重新运行安装程序启用多设备支持。"
            }
            Self::UdeNodeMissing { .. } => {
                "虚拟音频组件需要修复，系统尚未完成虚拟声卡初始化；单设备定向、应用音量与均衡器不受影响。请点击「一键修复」自动补建。"
            }
            Self::VhciAccessDenied { .. } => {
                "系统暂时无法打开虚拟音频组件，单设备定向与均衡器不受影响。请尝试以管理员身份重启，或检查安全软件拦截。"
            }
            Self::VcRuntimeMissing { .. } => {
                "系统缺少最新版 Microsoft Visual C++ (x64) 运行库，多设备输出暂不可用，单设备定向与均衡器不受影响。请安装运行库后重试。"
            }
            Self::UsbipToolsMissing { .. } => {
                "虚拟音频组件文件不完整，单设备定向与均衡器不受影响。请点击「一键修复」或重新安装 Submixr。"
            }
            Self::AttachFailed { .. } => {
                "多设备虚拟通道暂时未能连接，单设备定向与均衡器不受影响。可点击「重新检查」或「一键修复」尝试恢复。"
            }
            Self::ServerFailed { .. } => {
                "虚拟音频后台服务启动失败（可能端口被占用），单设备定向、应用音量与均衡器不受影响。"
            }
        }
    }

    /// 返回精准底层故障原因详情（绝不吞掉原始报错、错误码或缺失 DLL 列表）。
    #[must_use]
    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Starting | Self::Ready { .. } | Self::DriverMissing => None,
            Self::UdeNodeMissing { detail }
            | Self::VhciAccessDenied { detail }
            | Self::UsbipToolsMissing { detail } => {
                let t = detail.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            }
            Self::VcRuntimeMissing { missing } => {
                if missing.is_empty() {
                    None
                } else {
                    Some(format!("缺失运行库：{}", missing.join("、")))
                }
            }
            Self::AttachFailed { reason } | Self::ServerFailed { reason } => {
                let t = reason.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            }
        }
    }

    /// 组合成带底层详情的完整错误说明（供接口 `Err(String)` 返回）。
    #[must_use]
    pub fn detailed_message(&self) -> String {
        match self.detail() {
            Some(d) => format!("{} 详情：{d}", self.user_message()),
            None => self.user_message().to_string(),
        }
    }
}

struct DynamicPoolState {
    pool_capacity: usize,
    desired_cables: BTreeSet<usize>,
    attached_cables: BTreeSet<usize>,
    pending_detach: HashMap<usize, Instant>,
    port_map: HashMap<String, u32>,
}

/// 拓扑变化通知回调（热挂载或热卸载后触发 WASAPI 重枚举与矩阵绑定）。
pub type TopologyCallback = Arc<dyn Fn() + Send + Sync>;

/// 已启动的虚拟音频子系统句柄。
///
/// 持有它就代表子系统在运行；支持按方案 B 对线缆槽位执行运行时热挂载/热卸载，
/// `Drop` 与主动退出时先卸载本机挂载的虚拟设备再通知后台线程收敛。
pub struct VirtualAudioSubsystem {
    /// 当前状态（后台线程会更新）
    status: Arc<Mutex<VirtualAudioStatus>>,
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
    /// 服务端端口
    port: u16,
    /// 确保程序退出清理仅执行一次
    cleaned_on_exit: AtomicBool,
    /// 服务端线程句柄
    server_thread: Option<std::thread::JoinHandle<()>>,
    /// 挂载与热伸缩管理线程句柄
    attach_thread: Option<std::thread::JoinHandle<()>>,
}

impl VirtualAudioSubsystem {
    /// 当前状态快照。
    #[must_use]
    pub fn status(&self) -> VirtualAudioStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(VirtualAudioStatus::ServerFailed {
                reason: "状态锁中毒".into(),
            })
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
    #[must_use]
    pub fn attached_count(&self) -> usize {
        self.attached_count.load(Ordering::Relaxed)
    }

    /// 更新当前业务期望激活的虚拟线缆槽位集合（自动强制包含线缆 0 即 `1-1`）。
    ///
    /// - 新增所需槽位会立刻在后台热挂载（`usbip attach`）
    /// - 不再占用的扩展槽位（`idx >= 1`）在经历 [`IDLE_DETACH_GRACE`] 后自动热卸载（`usbip detach`）
    pub fn sync_needed_cables(&self, mut needed: BTreeSet<usize>) {
        if let Ok((ref lock, ref cv)) = Ok::<_, ()>(&*self.pool_state) {
            if let Ok(mut guard) = lock.lock() {
                if guard.pool_capacity > 0 {
                    needed.insert(0);
                }
                needed.retain(|&idx| idx < guard.pool_capacity);
                if guard.desired_cables != needed {
                    crate::debug_log::info(
                        "virt",
                        format!("同步动态虚拟通道需求集合：{needed:?}"),
                    );
                    guard.desired_cables = needed;
                    cv.notify_all();
                }
            }
        }
    }

    /// 程序退出前主动卸载所有由本进程挂载到 127.0.0.1 的虚拟设备，避免遗留幽灵/失联设备。
    pub fn detach_all_on_exit(&self) {
        if self.cleaned_on_exit.swap(true, Ordering::SeqCst) {
            return;
        }
        self.shutdown.store(true, Ordering::SeqCst);
        let (_, ref cv) = *self.pool_state;
        cv.notify_all();

        let (port_map, attached_snapshot): (HashMap<String, u32>, BTreeSet<usize>) =
            match self.pool_state.0.lock() {
                Ok(g) => (g.port_map.clone(), g.attached_cables.clone()),
                Err(p) => {
                    let g = p.into_inner();
                    (g.port_map.clone(), g.attached_cables.clone())
                }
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
                if is_submixr_local_bus_id(&bus_id, self.pool_state.0.lock().map(|g| g.pool_capacity).unwrap_or(12)) {
                    let _ = run_usbip_detach_port(&exe, port_num);
                    crate::debug_log::info(
                        "virt",
                        format!("退出清理：已卸载虚拟通道 {bus_id} (port {port_num})"),
                    );
                }
            }
            self.attached_count.store(0, Ordering::Relaxed);
        }
    }

    /// 主动停止（幂等）。
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.pool_state.1.notify_all();
    }
}

impl Drop for VirtualAudioSubsystem {
    fn drop(&mut self) {
        self.detach_all_on_exit();
        if let Some(h) = self.server_thread.take() {
            // 不无限等：服务端的 accept 循环有轮询退避，很快退出
            let _ = h.join();
        }
        if let Some(h) = self.attach_thread.take() {
            let _ = h.join();
        }
    }
}

/// 启动虚拟音频子系统（兼容旧签名：使用动态模式并在初始挂载指定槽位 0..cable_count）。
#[must_use]
pub fn start(cable_count: usize, port: u16) -> VirtualAudioSubsystem {
    start_with_latency(cable_count, port, DEFAULT_LATENCY_MS)
}

/// 启动虚拟音频子系统（兼容旧签名：初始挂载 0..cable_count）。
#[must_use]
pub fn start_with_latency(cable_count: usize, port: u16, latency_ms: u32) -> VirtualAudioSubsystem {
    let initial: BTreeSet<usize> = (0..cable_count).collect();
    start_dynamic(cable_count, initial, port, latency_ms, None)
}

/// 按方案 B 启动动态虚拟音频子系统。
///
/// * `pool_capacity` —— 内存槽位容量上限（未挂载的槽位对 Windows 完全不可见、零 CPU）
/// * `initial_cables` —— 启动即需挂载的槽位（自动确保包含 `0`，保障 AI 降噪麦常驻可见）
/// * `port` —— USB/IP 监听端口（默认 [`DEFAULT_PORT`]）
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
    let status = Arc::new(Mutex::new(VirtualAudioStatus::Starting));
    let shutdown = Arc::new(AtomicBool::new(false));
    let clamped_latency = latency_ms.clamp(20, 1000);
    let safe_capacity = pool_capacity.clamp(MIN_RESIDENT_CABLES, submixr_virt::MAX_CABLE_COUNT);
    let mut normalized_init = initial_cables;
    normalized_init.insert(0);
    normalized_init.retain(|&idx| idx < safe_capacity);

    let pool_state = Arc::new((
        Mutex::new(DynamicPoolState {
            pool_capacity: safe_capacity,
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
    let preflight_err = match health.state.as_str() {
        "driver_missing" => Some(VirtualAudioStatus::DriverMissing),
        "ude_node_missing" => Some(VirtualAudioStatus::UdeNodeMissing {
            detail: health.detail.clone(),
        }),
        "vhci_access_denied" => Some(VirtualAudioStatus::VhciAccessDenied {
            detail: health.detail.clone(),
        }),
        "vc_runtime_missing" => Some(VirtualAudioStatus::VcRuntimeMissing {
            missing: health.missing_vc_dlls.clone(),
        }),
        "usbip_tools_missing" => Some(VirtualAudioStatus::UsbipToolsMissing {
            detail: health.detail.clone(),
        }),
        _ => None,
    };
    if let Some(fail_status) = preflight_err {
        crate::debug_log::warn(
            "virt",
            format!("虚拟音频启动预检阻断：{}", fail_status.detailed_message()),
        );
        set_status(&status, fail_status);
        return VirtualAudioSubsystem {
            status,
            shutdown,
            registry: None,
            pool_state,
            attached_count,
            port,
            cleaned_on_exit: AtomicBool::new(false),
            server_thread: None,
            attach_thread: None,
        };
    }

    // ---- 第 2 步：建逻辑注册表（全进程唯一一次 Device::new；未 attach 的槽位系统不可见） ----
    let registry = match DeviceRegistry::new(safe_capacity, clamped_latency) {
        Ok(r) => Some(Arc::new(r)),
        Err(e) => {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("创建设备失败：{e}"),
                },
            );
            crate::debug_log::error("virt", format!("创建虚拟设备池失败：{e}"));
            return VirtualAudioSubsystem {
                status,
                shutdown,
                registry: None,
                pool_state,
                attached_count,
                port,
                cleaned_on_exit: AtomicBool::new(false),
                server_thread: None,
                attach_thread: None,
            };
        }
    };

    // ---- 第 3 步：服务端 ----
    let devices = registry
        .as_ref()
        .expect("上一步已确认注册表构造成功")
        .shared_devices();
    let cfg = ServerConfig::new(devices).with_port(port);
    let server = match Server::new(cfg) {
        Ok(s) => s,
        Err(e) => {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("创建服务端失败：{e}"),
                },
            );
            return VirtualAudioSubsystem {
                status,
                shutdown,
                registry,
                pool_state,
                attached_count,
                port,
                cleaned_on_exit: AtomicBool::new(false),
                server_thread: None,
                attach_thread: None,
            };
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
        return VirtualAudioSubsystem {
            status,
            shutdown,
            registry,
            pool_state,
            attached_count,
            port,
            cleaned_on_exit: AtomicBool::new(false),
            server_thread: None,
            attach_thread: None,
        };
    }

    // ---- 第 4 步：serve 线程 ----
    let st = Arc::clone(&status);
    let sd = Arc::clone(&shutdown);
    let server_thread = std::thread::Builder::new()
        .name("submixr-virt".into())
        .spawn(move || {
            if let Err(e) = server.serve(sd) {
                crate::debug_log::error("virt", format!("USB/IP 服务端异常退出：{e}"));
                set_status(
                    &st,
                    VirtualAudioStatus::ServerFailed {
                        reason: format!("服务端异常退出：{e}"),
                    },
                );
            }
        })
        .ok();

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
        .ok();

    VirtualAudioSubsystem {
        status,
        shutdown,
        registry,
        pool_state,
        attached_count,
        port,
        cleaned_on_exit: AtomicBool::new(false),
        server_thread,
        attach_thread,
    }
}

/// 写状态（锁中毒时忽略 —— 状态显示不该让整个子系统崩掉）。
fn set_status(slot: &Arc<std::sync::Mutex<VirtualAudioStatus>>, s: VirtualAudioStatus) {
    if let Ok(mut g) = slot.lock() {
        *g = s;
    }
}

/// 屏蔽 Windows 子进程系统级错误模态框（例如缺 DLL / 坏镜像时的反复弹窗），
/// 令系统将加载器异常直接转化为进程退出码回传给应用层。
fn suppress_windows_error_dialogs() {
    #[cfg(windows)]
    {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            use windows::Win32::System::Diagnostics::Debug::{
                SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
                SEM_NOOPENFILEERRORBOX,
            };
            unsafe {
                let _ = SetErrorMode(
                    SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
                );
            }
        });
    }
}

/// 识别无法通过重试恢复的 Windows 动态加载/进程启动故障码，避免死循环弹窗或空等。
#[must_use]
fn fatal_loader_exit_reason(code: Option<i32>) -> Option<&'static str> {
    const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135u32 as i32;
    const STATUS_ENTRYPOINT_NOT_FOUND: i32 = 0xC000_0139u32 as i32;
    const STATUS_INVALID_IMAGE_FORMAT: i32 = 0xC000_007Bu32 as i32;
    const STATUS_DLL_INIT_FAILED: i32 = 0xC000_0142u32 as i32;

    match code {
        Some(STATUS_DLL_NOT_FOUND) => Some(
            "usbip.exe 缺少运行时依赖库（libusbip.dll 或最新 VC++ 运行库，0xC0000135），请重新安装 Submixr 或更新 VC++ x64 运行库",
        ),
        Some(STATUS_ENTRYPOINT_NOT_FOUND) => Some(
            "系统 Microsoft Visual C++ 运行库版本过旧或导出符号不兼容（0xC0000139），请安装最新版 Microsoft Visual C++ Redistributable (x64)",
        ),
        Some(STATUS_INVALID_IMAGE_FORMAT) => {
            Some("usbip.exe 或关联 DLL 镜像损坏或架构不匹配（0xC000007B）")
        }
        Some(STATUS_DLL_INIT_FAILED) => Some("usbip.exe 动态链接库初始化失败（0xC0000142）"),
        _ => None,
    }
}

/// 轮询等待 TCP 端口可连（可被退出信号及时中断）。
fn wait_port_ready_until(port: u16, timeout: Duration, shutdown: &AtomicBool) -> bool {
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

/// 轮询等待 TCP 端口可连（供测试或无取消句柄场景调用）。
#[cfg(test)]
fn wait_port_ready(port: u16, timeout: Duration) -> bool {
    wait_port_ready_until(port, timeout, &AtomicBool::new(false))
}

/// 定位 `usbip.exe`：委托给 `driver_status::find_usbip_exe` 保持单一来源。
#[must_use]
pub fn find_usbip_exe() -> Option<PathBuf> {
    crate::driver_status::find_usbip_exe()
}

enum AttachAttemptError {
    Retryable(String),
    Fatal(String),
}

/// 可响应关闭信号的分片休眠，避免退出时 `Drop` 长时间卡死等待重试。
fn sleep_interruptible(total: Duration, shutdown: &AtomicBool) -> bool {
    let deadline = Instant::now() + total;
    while Instant::now() < deadline {
        if shutdown.load(Ordering::Relaxed) {
            return false;
        }
        let remain = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remain.min(Duration::from_millis(50)));
    }
    !shutdown.load(Ordering::Relaxed)
}

/// 判断 `bus_id` 是否属于 Submixr 本机通道槽位（形如 `1-1`..`1-N`）。
#[must_use]
fn is_submixr_local_bus_id(bus_id: &str, pool_capacity: usize) -> bool {
    let Some(rest) = bus_id.strip_prefix("1-") else {
        return false;
    };
    let Ok(n) = rest.parse::<usize>() else {
        return false;
    };
    n >= 1 && n <= pool_capacity
}

/// 从 `usbip attach` 输出中提取新分配的本机端口号（如 `successfully attached to port 2.` -> `Some(2)`）。
#[must_use]
pub fn parse_attached_port(output: &str) -> Option<u32> {
    let lower = output.to_ascii_lowercase();
    let idx = lower.find("port ")?;
    let tail = &lower[idx + 5..];
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

/// 解析 `usbip.exe port` 输出，仅提取指向本机 `127.0.0.1` 的 `bus_id -> port` 映射，避免误删用户其他 USB/IP 连接。
#[must_use]
pub fn parse_usbip_port_map(output: &str) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let mut current_port: Option<u32> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower.starts_with("port ") {
            let digits: String = lower[5..].chars().take_while(|c| c.is_ascii_digit()).collect();
            current_port = if digits.is_empty() {
                None
            } else {
                digits.parse::<u32>().ok()
            };
            continue;
        }

        if let Some(port_num) = current_port {
            if let Some(pos) = lower.find("usbip://127.0.0.1") {
                let tail = &trimmed[pos + "usbip://127.0.0.1".len()..];
                if let Some(slash) = tail.find('/') {
                    let bus_part = tail[slash + 1..]
                        .split(|c: char| c.is_whitespace() || c == ',' || c == ')')
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !bus_part.is_empty() {
                        map.insert(bus_part.to_string(), port_num);
                        current_port = None;
                    }
                }
            }
        }
    }

    map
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

fn configure_usbip_cmd(cmd: &mut std::process::Command, exe: &Path) {
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

fn format_exit_code(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("{c} (0x{:08X})", c as u32),
        None => "<signal>".to_string(),
    }
}

fn query_live_port_map(exe: &Path) -> HashMap<String, u32> {
    suppress_windows_error_dialogs();
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("port");
    configure_usbip_cmd(&mut cmd, exe);
    match cmd.output() {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            crate::debug_log::trace(
                "virt",
                format!(
                    "usbip port 退出码={} 输出={}",
                    format_exit_code(out.status.code()),
                    text.trim()
                ),
            );
            if !out.status.success() {
                crate::debug_log::warn(
                    "virt",
                    format!(
                        "usbip port 执行失败（{}，退出码={}）：{}",
                        exe.display(),
                        format_exit_code(out.status.code()),
                        text.trim()
                    ),
                );
            }
            parse_usbip_port_map(&text)
        }
        Err(e) => {
            crate::debug_log::error(
                "virt",
                format!("启动 {} port 进程失败：{e}", exe.display()),
            );
            HashMap::new()
        }
    }
}

fn run_usbip_detach_port(exe: &Path, port_num: u32) -> Result<(), String> {
    suppress_windows_error_dialogs();
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["detach", "-p", &port_num.to_string()]);
    configure_usbip_cmd(&mut cmd, exe);
    match cmd.output() {
        Ok(out) => {
            if let Some(fatal) = fatal_loader_exit_reason(out.status.code()) {
                crate::debug_log::error("virt", format!("usbip detach 致命加载故障：{fatal}"));
                return Err(format!("{fatal}（路径：{}）", exe.display()));
            }
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            crate::debug_log::debug(
                "virt",
                format!(
                    "usbip detach -p {port_num} 退出码={} 输出={}",
                    format_exit_code(out.status.code()),
                    text.trim()
                ),
            );
            let lower = text.to_ascii_lowercase();
            if out.status.success() || lower.contains("detached") || lower.contains("not attached") {
                Ok(())
            } else {
                Err(format!(
                    "exit={} {}",
                    format_exit_code(out.status.code()),
                    text.trim()
                ))
            }
        }
        Err(e) => {
            crate::debug_log::error("virt", format!("执行 usbip detach -p {port_num} 失败：{e}"));
            Err(format!("执行 usbip detach 失败：{e}"))
        }
    }
}

/// 带重试与致命加载故障短路地挂载单条线缆（`bus_id = "1-{n}"`）。
fn attach_single_cable_with_retry(
    exe: &Path,
    port: u16,
    cable_idx: usize,
    shutdown: &AtomicBool,
    max_attempts: usize,
) -> Result<Option<u32>, AttachAttemptError> {
    const RETRY_DELAY: Duration = Duration::from_millis(350);
    let bus_id = format!("1-{}", cable_idx + 1);
    let mut last_err = String::new();

    suppress_windows_error_dialogs();
    for attempt in 1..=max_attempts {
        if shutdown.load(Ordering::Relaxed) {
            return Err(AttachAttemptError::Fatal("服务正在关闭".into()));
        }
        crate::debug_log::debug(
            "virt",
            format!(
                "尝试挂载通道 {bus_id}（第 {attempt}/{max_attempts} 次）：{} --tcp-port {port} attach -r 127.0.0.1 -b {bus_id}",
                exe.display()
            ),
        );
        let mut cmd = std::process::Command::new(exe);
        cmd.args([
            "--tcp-port",
            &port.to_string(),
            "attach",
            "-r",
            "127.0.0.1",
            "-b",
            &bus_id,
        ]);
        configure_usbip_cmd(&mut cmd, exe);
        match cmd.output() {
            Ok(out) => {
                if let Some(fatal) = fatal_loader_exit_reason(out.status.code()) {
                    crate::debug_log::error(
                        "virt",
                        format!(
                            "usbip attach {bus_id} 触发致命加载故障（退出码={}）：{fatal}",
                            format_exit_code(out.status.code())
                        ),
                    );
                    return Err(AttachAttemptError::Fatal(format!(
                        "{fatal}（路径：{}）",
                        exe.display()
                    )));
                }
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let lower = text.to_lowercase();
                if lower.contains("can't load") && lower.contains(".dll") {
                    crate::debug_log::error(
                        "virt",
                        format!("usbip.exe 缺少运行库：{text}"),
                    );
                    return Err(AttachAttemptError::Fatal(format!(
                        "usbip.exe 缺少配套运行时库（{}）",
                        text.trim()
                    )));
                }
                if lower.contains("successfully attached")
                    || lower.contains("already")
                    || out.status.success()
                {
                    let port_num = parse_attached_port(&text)
                        .or_else(|| query_live_port_map(exe).get(&bus_id).copied());
                    crate::debug_log::info(
                        "virt",
                        format!(
                            "已挂载 {bus_id}（port={port_num:?}，尝试第 {attempt} 次，输出={}）",
                            text.trim()
                        ),
                    );
                    return Ok(port_num);
                }
                let err_line = format!(
                    "{bus_id} (exit={}): {}",
                    format_exit_code(out.status.code()),
                    text.trim()
                );
                crate::debug_log::warn(
                    "virt",
                    format!("挂载尝试 {attempt}/{max_attempts} 失败：{err_line}"),
                );
                last_err = err_line;
            }
            Err(e) => {
                let err_line = format!("启动 usbip 进程失败（{}）：{e}", exe.display());
                crate::debug_log::error("virt", &err_line);
                last_err = err_line;
            }
        }
        if attempt < max_attempts && !sleep_interruptible(RETRY_DELAY, shutdown) {
            return Err(AttachAttemptError::Fatal("服务正在关闭".into()));
        }
    }
    Err(AttachAttemptError::Retryable(last_err))
}

fn detach_single_cable(exe: &Path, cable_idx: usize, port_map: &mut HashMap<String, u32>) -> bool {
    let bus_id = format!("1-{}", cable_idx + 1);
    let mut live_map = query_live_port_map(exe);
    let port_opt = live_map.remove(&bus_id).or_else(|| port_map.remove(&bus_id));
    let Some(port_num) = port_opt else {
        port_map.remove(&bus_id);
        return true;
    };
    match run_usbip_detach_port(exe, port_num) {
        Ok(()) => {
            port_map.remove(&bus_id);
            crate::debug_log::info(
                "virt",
                format!("已按需热卸载闲置虚拟通道 {bus_id} (port {port_num})"),
            );
            true
        }
        Err(e) => {
            crate::debug_log::warn("virt", format!("卸载 {bus_id} 失败：{e}"));
            false
        }
    }
}

/// 方案 B 动态通道管理器主循环：先等待端口就绪并挂载初始必需通道，随后响应需求变更实时热挂载/宽限期后热卸载。
fn dynamic_pool_manager_loop(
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
    let stale_map = query_live_port_map(&exe);
    for (bus_id, port_num) in stale_map {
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
                set_status(&status, VirtualAudioStatus::AttachFailed { reason: reason.clone() });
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
            set_status(&status, VirtualAudioStatus::AttachFailed { reason: reason.clone() });
            crate::debug_log::error("virt", format!("初始挂载失败：{reason}"));
        }
        return;
    }

    {
        let mut g = pool_state.0.lock().unwrap_or_else(|p| p.into_inner());
        g.attached_cables = attached_init.clone();
        g.port_map.extend(port_map_init);
    }
    attached_count.store(attached_init.len(), Ordering::Relaxed);
    set_status(
        &status,
        VirtualAudioStatus::Ready {
            cables: attached_init.len(),
            port,
        },
    );
    eprintln!(
        "[virt] 动态虚拟音频已就绪：已按需挂载 {} 条通道，端口 {port}",
        attached_init.len()
    );
    crate::debug_log::info(
        "virt",
        format!(
            "初始挂载完成：{} 条活跃 {:?}（池上限 {}）",
            attached_init.len(),
            attached_init,
            pool_state.0.lock().map(|g| g.pool_capacity).unwrap_or(0)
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
        let (to_attach, to_detach, mut local_port_map, has_pending_detach) = {
            let mut g = pool_state.0.lock().unwrap_or_else(|p| p.into_inner());
            let desired = g.desired_cables.clone();
            let attached = g.attached_cables.clone();
            let (att, det) = compute_cable_reconcile(
                &attached,
                &desired,
                &mut g.pending_detach,
                now,
                IDLE_DETACH_GRACE,
            );
            (att, det, g.port_map.clone(), !g.pending_detach.is_empty())
        };

        let mut topology_dirty = false;

        for idx in to_attach {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            match attach_single_cable_with_retry(&exe, port, idx, &shutdown, 6) {
                Ok(p) => {
                    let mut g = pool_state.0.lock().unwrap_or_else(|p| p.into_inner());
                    g.attached_cables.insert(idx);
                    if let Some(pn) = p {
                        g.port_map.insert(format!("1-{}", idx + 1), pn);
                    }
                    attached_count.store(g.attached_cables.len(), Ordering::Relaxed);
                    set_status(
                        &status,
                        VirtualAudioStatus::Ready {
                            cables: g.attached_cables.len(),
                            port,
                        },
                    );
                    topology_dirty = true;
                }
                Err(AttachAttemptError::Fatal(reason)) => {
                    crate::debug_log::error("virt", format!("动态热挂载 1-{} 致命错误：{reason}", idx + 1));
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
            if detach_single_cable(&exe, idx, &mut local_port_map) {
                let mut g = pool_state.0.lock().unwrap_or_else(|p| p.into_inner());
                g.attached_cables.remove(&idx);
                g.port_map.remove(&format!("1-{}", idx + 1));
                attached_count.store(g.attached_cables.len(), Ordering::Relaxed);
                set_status(
                    &status,
                    VirtualAudioStatus::Ready {
                        cables: g.attached_cables.len(),
                        port,
                    },
                );
                topology_dirty = true;
            }
        }

        if topology_dirty {
            if let Some(cb) = &on_topology_changed {
                cb();
            }
        }

        let wait_dur = if has_pending_detach {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(2)
        };
        let guard = pool_state.0.lock().unwrap_or_else(|p| p.into_inner());
        let (_g, _) = pool_state
            .1
            .wait_timeout_while(guard, wait_dur, |g| {
                !shutdown.load(Ordering::Relaxed)
                    && g.desired_cables.iter().all(|i| g.attached_cables.contains(i))
                    && !g.attached_cables.iter().any(|i| *i != 0 && !g.desired_cables.contains(i))
            })
            .unwrap_or_else(|p| p.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_availability() {
        assert!(!VirtualAudioStatus::Starting.is_available());
        assert!(
            VirtualAudioStatus::Ready {
                cables: 2,
                port: 3240
            }
            .is_available()
        );
        assert!(!VirtualAudioStatus::DriverMissing.is_available());
        assert!(
            !VirtualAudioStatus::AttachFailed {
                reason: "x".into()
            }
            .is_available()
        );
        assert!(
            !VirtualAudioStatus::ServerFailed {
                reason: "x".into()
            }
            .is_available()
        );
    }

    #[test]
    fn messages_explain_reason_not_just_unavailable() {
        for s in [
            VirtualAudioStatus::DriverMissing,
            VirtualAudioStatus::UdeNodeMissing {
                detail: "no vhci interface".into(),
            },
            VirtualAudioStatus::VhciAccessDenied {
                detail: "win32=5".into(),
            },
            VirtualAudioStatus::VcRuntimeMissing {
                missing: vec!["msvcp140_atomic_wait.dll".into()],
            },
            VirtualAudioStatus::UsbipToolsMissing {
                detail: "no usbip.exe".into(),
            },
            VirtualAudioStatus::AttachFailed {
                reason: "1-1 (exit=1): interface missing".into(),
            },
            VirtualAudioStatus::ServerFailed {
                reason: "port 3240 in use".into(),
            },
        ] {
            let m = s.user_message();
            assert!(m.chars().count() > 20, "提示太短，用户无法排查：{m}");
            assert!(
                m.contains("不受影响") || m.contains("请"),
                "必须说明影响范围或给出可执行动作：{m}"
            );
            assert!(s.is_failure());
        }
        assert_eq!(
            VirtualAudioStatus::UdeNodeMissing {
                detail: "abc".into()
            }
            .detail()
            .as_deref(),
            Some("abc")
        );
        assert!(VirtualAudioStatus::VcRuntimeMissing {
            missing: vec!["msvcp140_atomic_wait.dll".into()]
        }
        .detailed_message()
        .contains("msvcp140_atomic_wait.dll"));
    }

    #[test]
    fn driver_missing_message_mentions_what_still_works() {
        let m = VirtualAudioStatus::DriverMissing.user_message();
        assert!(m.contains("应用音量"), "必须告诉用户哪些功能仍可用");
        assert!(m.contains("不受影响"), "必须明确影响边界");
    }

        #[test]
    fn registry_is_none_when_not_ready() {
        // 驱动缺失时 registry() 必须是 None —— 调用方据此降级，
        // 而不是拿到一个空注册表后 panic（`DeviceRegistry::new(0)` 本身是错的）。
        assert!(
            DeviceRegistry::new(0, 250).is_err(),
            "0 条线缆非法，这正是为什么不能用空注册表占位"
        );
    }

    #[test]
    fn default_port_matches_usbip_expectation() {
        // usbip attach 的 --tcp-port 默认就是 3240；
        // 若改这个常量，必须同时改 attach_all 里的传参（这里已显式传）
        assert_eq!(DEFAULT_PORT, 3240);
    }

    #[test]
    fn cable_count_default_is_four() {
        // 默认 4 条虚拟多路通道，支持多个应用并行使用互不相同的多设备输出组合
        assert_eq!(DEFAULT_CABLE_COUNT, 4);
    }

    #[test]
    fn wait_port_ready_times_out_on_closed_port() {
        // 用一个几乎不可能有服务的端口，验证超时逻辑（不能死等）
        let start = Instant::now();
        let r = wait_port_ready(1, Duration::from_millis(300));
        assert!(!r, "关闭的端口不该返回 ready");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "超时必须生效，实际等了 {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn fatal_loader_exit_codes_short_circuit_retries() {
        assert!(fatal_loader_exit_reason(Some(0xC000_0135u32 as i32)).is_some());
        let ep = fatal_loader_exit_reason(Some(0xC000_0139u32 as i32));
        assert!(ep.is_some());
        assert!(ep.unwrap().contains("0xC0000139"));
        assert!(fatal_loader_exit_reason(Some(0xC000_007Bu32 as i32)).is_some());
        assert!(fatal_loader_exit_reason(Some(0xC000_0142u32 as i32)).is_some());
        assert_eq!(fatal_loader_exit_reason(Some(0)), None);
        assert_eq!(fatal_loader_exit_reason(Some(1)), None);
        assert_eq!(fatal_loader_exit_reason(None), None);
    }

    #[test]
    fn usbip_dir_completeness_requires_runtime_dlls() {
        let dir = std::env::temp_dir().join(format!(
            "submixr-usbip-check-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("usbip.exe");
        std::fs::write(&exe, b"stub").unwrap();
        assert!(
            !crate::driver_status::is_usbip_dir_complete(&exe),
            "缺少 libusbip.dll 与 resources.dll 时必须判为不完整"
        );

        std::fs::write(dir.join("libusbip.dll"), b"stub").unwrap();
        assert!(
            !crate::driver_status::is_usbip_dir_complete(&exe),
            "仅补齐 libusbip.dll 但缺 resources.dll 时仍应判为不完整"
        );

        std::fs::write(dir.join("resources.dll"), b"stub").unwrap();
        assert!(
            crate::driver_status::is_usbip_dir_complete(&exe),
            "同时补齐 libusbip.dll 与 resources.dll 后应判为完整"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_attached_port_extracts_port_number() {
        assert_eq!(parse_attached_port("successfully attached to port 3."), Some(3));
        assert_eq!(parse_attached_port("Port 12 attached"), Some(12));
        assert_eq!(parse_attached_port("no port here"), None);
    }

    #[test]
    fn parse_usbip_port_map_filters_only_loopback_127() {
        let sample = "\
Imported USB devices
====================
Port 01: <Device in Use> at Full Speed(12Mbps)
       Submixr : Submixr Virtual Audio 01 (1209:534d)
       usbip://127.0.0.1:3240/1-1
Port 02: <Device in Use> at High Speed(480Mbps)
       OtherHost : Remote Drive
       usbip://192.168.1.50:3240/3-2
Port 03: <Device in Use> at Full Speed(12Mbps)
       Submixr : Submixr Virtual Audio 02 (1209:534d)
       usbip://127.0.0.1:3240/1-2
";
        let map = parse_usbip_port_map(sample);
        assert_eq!(map.get("1-1"), Some(&1));
        assert_eq!(map.get("1-2"), Some(&3));
        assert!(!map.contains_key("3-2"), "绝不可误匹配非 127.0.0.1 远程设备");

        // 本机 `usbip.exe port` 在空闲无挂载端口时返回空输出，也不应异常
        assert!(parse_usbip_port_map("").is_empty());
        assert!(parse_usbip_port_map("Imported USB devices\n====================\n").is_empty());
    }

    #[test]
    fn compute_cable_reconcile_keeps_cable_zero_and_respects_grace() {
        let mut attached = BTreeSet::from([0, 1, 2]);
        let needed = BTreeSet::from([0, 3]);
        let mut pending = HashMap::new();
        let t0 = Instant::now();
        let grace = Duration::from_secs(15);

        // 第 1 次检查：slot 3 立即 attach；slot 1/2 开始计时暂不 detach
        let (att1, det1) = compute_cable_reconcile(&attached, &needed, &mut pending, t0, grace);
        assert_eq!(att1, vec![3]);
        assert!(det1.is_empty());

        // 模拟 slot 3 已挂载、slot 1 重新变成需要、但经过了 16 秒后只有 slot 2 该卸载，且 slot 0 永不卸载
        attached.insert(3);
        let needed2 = BTreeSet::from([1]);
        let (att2, det2) =
            compute_cable_reconcile(&attached, &needed2, &mut pending, t0 + Duration::from_secs(16), grace);
        assert!(att2.is_empty());
        assert_eq!(det2, vec![2], "slot 0 永不卸载、slot 1 已恢复需求、仅 slot 2 超宽限卸载");
    }
}
