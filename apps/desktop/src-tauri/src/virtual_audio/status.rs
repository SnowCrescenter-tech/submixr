//! 虚拟音频子系统状态枚举、默认池容量常量与状态辅助方法。

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use crate::driver_status::DriverHealthDto;

/// 默认逻辑线缆槽位池上限（仅未挂载状态时对 Windows 不可见）。
pub const DEFAULT_CABLE_COUNT: usize = 4;

/// 保留首条播放线缆，独立虚拟麦克风由录音线程按需申请。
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
    UdeNodeMissing { detail: String },
    /// 系统策略或安全软件拒绝访问 VHCI 设备接口
    VhciAccessDenied { detail: String },
    /// 系统缺少新版 VC++ x64 运行库（usbip.exe 无法加载 MSVCP140_ATOMIC_WAIT.dll 等）
    VcRuntimeMissing { missing: Vec<String> },
    /// 驱动目录缺少完整配套的 `usbip.exe` / `libusbip.dll` / `resources.dll`
    UsbipToolsMissing { detail: String },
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
    /// 从驱动健康自检报告映射启动期预检阻断状态；健康时返回 `None`。
    #[must_use]
    pub fn from_preflight_health(health: &DriverHealthDto) -> Option<Self> {
        match health.state.as_str() {
            "driver_missing" => Some(Self::DriverMissing),
            "ude_node_missing" => Some(Self::UdeNodeMissing {
                detail: health.detail.clone(),
            }),
            "vhci_access_denied" => Some(Self::VhciAccessDenied {
                detail: health.detail.clone(),
            }),
            "vc_runtime_missing" => Some(Self::VcRuntimeMissing {
                missing: health.missing_vc_dlls.clone(),
            }),
            "usbip_tools_missing" => Some(Self::UsbipToolsMissing {
                detail: health.detail.clone(),
            }),
            _ => None,
        }
    }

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

/// 等待就绪或失败时不持有应用的虚拟子系统锁。
pub(crate) struct StartupSignal {
    status: Mutex<VirtualAudioStatus>,
    changed: Condvar,
}

impl StartupSignal {
    pub(super) fn new() -> Self {
        Self {
            status: Mutex::new(VirtualAudioStatus::Starting),
            changed: Condvar::new(),
        }
    }

    pub(crate) fn wait(&self, timeout: Duration) -> VirtualAudioStatus {
        let status = crate::runtime_util::lock_unpoison(&self.status);
        let (status, _) = self
            .changed
            .wait_timeout_while(status, timeout, |s| matches!(s, VirtualAudioStatus::Starting))
            .unwrap_or_else(|p| p.into_inner());
        status.clone()
    }

    pub(super) fn snapshot(&self) -> VirtualAudioStatus {
        crate::runtime_util::lock_unpoison(&self.status).clone()
    }
}

pub(super) fn set_status(slot: &StartupSignal, s: VirtualAudioStatus) {
    *crate::runtime_util::lock_unpoison(&slot.status) = s;
    slot.changed.notify_all();
}
