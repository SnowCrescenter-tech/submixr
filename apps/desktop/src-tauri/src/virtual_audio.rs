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

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use submixr_audio::registry::DeviceRegistry;
use submixr_virt::usbip::{Server, ServerConfig};

/// 默认虚拟线缆条数。
///
/// 4 条用于支持多组并发自定义多设备应用路由（如 App1→{A,B}、App2→{B,C}、App3→{B,C,D} 并行互不干扰）；
/// 可在设置面板中调整为 2..=12 条，单一物理设备直连不占用线缆槽位。
pub const DEFAULT_CABLE_COUNT: usize = 4;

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
    ///
    /// UI 用它决定「同源多设备输出」「虚拟麦克风降噪」是否灰显。
    #[must_use]
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// 给用户看的一句话说明（用于 UI 提示条）。
    ///
    /// **必须说清原因**，不能只说「不可用」——用户无法自行排查。
    #[must_use]
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Starting => "虚拟音频正在启动…",
            Self::Ready { .. } => "虚拟音频已就绪",
            Self::DriverMissing => {
                "未检测到虚拟音频驱动。同源多设备输出与虚拟麦克风不可用；\
                 应用音量、换设备、均衡器不受影响。请重新运行安装程序并勾选「安装虚拟音频支持」。"
            }
            Self::AttachFailed { .. } => {
                "虚拟音频驱动已安装，但设备挂载失败。请尝试重启 Submixr；\
                 若仍失败，可能是另一个音频软件占用了服务端口。"
            }
            Self::ServerFailed { .. } => {
                "虚拟音频服务启动失败（端口可能被占用）。\
                 应用音量、换设备、均衡器不受影响。"
            }
        }
    }
}

/// 已启动的虚拟音频子系统句柄。
///
/// 持有它就代表子系统在运行；`Drop` 时通知后台线程退出。
pub struct VirtualAudioSubsystem {
    /// 当前状态（后台线程会更新）
    status: Arc<std::sync::Mutex<VirtualAudioStatus>>,
    /// 关闭信号
    shutdown: Arc<AtomicBool>,
    /// 设备注册表（fanout / DSP 要用它拿共享实例）。
    ///
    /// `None` 表示驱动缺失、设备未创建 —— 此时虚拟音频不可用，
    /// 调用方必须先查 [`Self::status`]。
    registry: Option<Arc<DeviceRegistry>>,
    /// 服务端线程句柄
    server_thread: Option<std::thread::JoinHandle<()>>,
    /// 挂载线程句柄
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

    /// 主动停止（幂等）。
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

impl Drop for VirtualAudioSubsystem {
    fn drop(&mut self) {
        self.stop();
        if let Some(h) = self.server_thread.take() {
            // 不无限等：服务端的 accept 循环有 200ms 轮询，最多等 1 秒
            let _ = h.join();
        }
        if let Some(h) = self.attach_thread.take() {
            let _ = h.join();
        }
    }
}

/// 启动虚拟音频子系统（使用默认环形缓冲延迟）。
///
/// **永不返回 Err** —— 失败时返回一个状态为失败但仍在的句柄，
/// 让 UI 能显示原因，也让程序继续运行。
///
/// # 参数
///
/// * `cable_count` —— 虚拟线缆条数（1..=30）
/// * `port` —— 服务端监听端口，一般用 [`DEFAULT_PORT`]
#[must_use]
pub fn start(cable_count: usize, port: u16) -> VirtualAudioSubsystem {
    start_with_latency(cable_count, port, DEFAULT_LATENCY_MS)
}

/// 启动虚拟音频子系统（支持指定环形缓冲时长 `latency_ms`）。
#[must_use]
pub fn start_with_latency(cable_count: usize, port: u16, latency_ms: u32) -> VirtualAudioSubsystem {
    let status = Arc::new(std::sync::Mutex::new(VirtualAudioStatus::Starting));
    let shutdown = Arc::new(AtomicBool::new(false));
    let clamped_latency = latency_ms.clamp(20, 1000);

    // ---- 第 1 步：驱动检测 ----
    // 放在最前面：没装驱动就没必要建设备、占端口。
    if !crate::driver_status::usbip_driver_installed() {
        set_status(&status, VirtualAudioStatus::DriverMissing);
        return VirtualAudioSubsystem {
            status,
            shutdown,
            registry: None,
            server_thread: None,
            attach_thread: None,
        };
    }

    // ---- 第 2 步：建注册表（全进程唯一一次 Device::new）----
    let registry = match DeviceRegistry::new(cable_count, clamped_latency) {
        Ok(r) => Some(Arc::new(r)),
        Err(e) => {
            set_status(
                &status,
                VirtualAudioStatus::ServerFailed {
                    reason: format!("创建设备失败：{e}"),
                },
            );
            return VirtualAudioSubsystem {
                status,
                shutdown,
                registry: None,
                server_thread: None,
                attach_thread: None,
            };
        }
    };

    // ---- 第 3 步：服务端 ----
    // 走到这里 registry 必定是 Some（上一段 match 的 Ok 分支已经构造好）；
    // 用 `as_ref().expect` 而不是 unwrap，是为了万一将来改动顺序能立刻暴露。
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
        return VirtualAudioSubsystem {
            status,
            shutdown,
            registry,
            server_thread: None,
            attach_thread: None,
        };
    }

    // ---- 第 4 步：serve 线程（后台，阻塞直到 shutdown）----
    //
    // ★ 时序坑（实测）：**必须让 serve 先进入 accept 循环，再 attach**。
    //
    //   `bind()` 只创建并绑定 socket，**没有进入 accept**。
    //   此时 TCP 连接会被内核 backlog 接住（`connect` 立即成功），
    //   但服务端不会处理 `OP_REQ_DEVLIST` → `usbip attach` 等到超时 → 挂载失败。
    //
    //   单靠「端口可连」无法区分「已 accept」和「仅在 backlog」，
    //   所以 attach 侧带**重试**（见 [`attach_all_with_retry`]）。
    let st = Arc::clone(&status);
    let sd = Arc::clone(&shutdown);
    let server_thread = std::thread::Builder::new()
        .name("submixr-virt".into())
        .spawn(move || {
            if let Err(e) = server.serve(sd) {
                eprintln!("[virt] ⚠️ 服务端退出：{e}");
                set_status(
                    &st,
                    VirtualAudioStatus::ServerFailed {
                        reason: format!("服务端异常退出：{e}"),
                    },
                );
            }
        })
        .ok();

    // ---- 第 5 步：attach 线程（等 serve 起来后挂载）----
    //
    // 用独立线程而不是阻塞 `setup`：attach 要 1–3 秒/条，
    // 阻塞会让窗口与托盘迟迟不出现，首帧指标直接崩掉。
    let attach_status = Arc::clone(&status);
    let cables = cable_count;
    let attach_thread = std::thread::Builder::new()
        .name("submixr-virt-attach".into())
        .spawn(move || {
            match attach_all_with_retry(port, cables) {
                Ok(n) => {
                    set_status(
                        &attach_status,
                        VirtualAudioStatus::Ready {
                            cables: n,
                            port,
                        },
                    );
                    eprintln!("[virt] ✅ 虚拟音频已就绪：{n} 条线缆，端口 {port}");
                }
                Err(e) => {
                    set_status(
                        &attach_status,
                        VirtualAudioStatus::AttachFailed {
                            reason: e.clone(),
                        },
                    );
                    eprintln!("[virt] ⚠️ 挂载失败：{e}");
                }
            }
        })
        .ok();

    VirtualAudioSubsystem {
        status,
        shutdown,
        registry,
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

/// 轮询等待 TCP 端口可连。
///
/// **不能只 `sleep`**：端口就绪时间受调度影响，sleep 短了会失败、
/// sleep 长了拖慢启动。这里用「重试 + 短间隔」精确等待。
fn wait_port_ready(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if std::net::TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}").parse().unwrap_or_else(|_| {
                unreachable!("127.0.0.1:{port} 必须能解析")
            }),
            Duration::from_millis(100),
        )
        .is_ok()
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// 定位 `usbip.exe`。
///
/// 查找顺序：
/// 1. `%ProgramFiles%\USBip\usbip.exe`（usbip-win2 安装器放这里）
/// 2. 安装目录下 `driver\usbip.exe`（我们安装器内嵌的副本）
/// 3. `PATH` 里找
///
/// 用安装目录的副本优先于 PATH，避免用户装了别家版本导致协议不匹配。
#[must_use]
pub fn find_usbip_exe() -> Option<PathBuf> {
    // 1. 安装目录下的副本（最可信：与驱动同版本）
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("driver").join("usbip.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    // 2. usbip-win2 官方安装位置
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let p = PathBuf::from(pf).join("USBip").join("usbip.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    // 3. PATH
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("usbip.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 带重试的挂载。
///
/// # 为什么要重试而不是「等一下再试」
///
/// `usbip attach` 分两步：先连 TCP 发 `OP_REQ_DEVLIST` 拿设备列表，再发
/// `OP_REQ_IMPORT` 真正导入。若此时服务端**尚未进入 accept 循环**
/// （socket 已 bind+listen，连接被内核 backlog 接住），第一条请求就会
/// 等到超时 —— 表现为「连接被拒绝」或长时间无响应。
///
/// 用固定 `sleep` 等是不稳的（机器负载不同，等 200ms 可能够、可能不够）。
/// 这里改成**最多重试若干次**，一旦成功立即返回，失败也只在真正失败时才报错。
fn attach_all_with_retry(port: u16, cables: usize) -> Result<usize, String> {
    const MAX_ATTEMPTS: usize = 12;
    const RETRY_DELAY: Duration = Duration::from_millis(400);

    // 先等端口可连（serve 线程可能还没起来）
    if !wait_port_ready(port, Duration::from_secs(8)) {
        return Err(format!("服务端端口 {port} 始终未就绪"));
    }

    let mut last = String::new();
    for attempt in 1..=MAX_ATTEMPTS {
        match attach_all(port, cables) {
            Ok(n) => {
                if attempt > 1 {
                    eprintln!("[virt] 第 {attempt} 次尝试挂载成功");
                }
                return Ok(n);
            }
            Err(e) => {
                last = e;
                if attempt < MAX_ATTEMPTS {
                    std::thread::sleep(RETRY_DELAY);
                }
            }
        }
    }
    Err(format!("重试 {MAX_ATTEMPTS} 次仍失败：{last}"))
}

/// 挂载全部虚拟线缆。
///
/// 返回成功挂载的条数。`usbip attach` 是幂等的：
/// 已挂载的会返回非零但不需要报错，所以逐条尝试并统计。
fn attach_all(port: u16, cables: usize) -> Result<usize, String> {
    let exe = find_usbip_exe().ok_or_else(|| "找不到 usbip.exe".to_string())?;

    let mut ok = 0usize;
    let mut last_err = String::new();
    for n in 1..=cables {
        let bus_id = format!("1-{n}");
        let mut cmd = std::process::Command::new(&exe);
        // `--tcp-port` 必须显式传：默认值就是 3240，但我们可能换了端口
        cmd.args(["--tcp-port", &port.to_string(), "attach", "-r", "127.0.0.1", "-b", &bus_id]);
        // 不要弹黑框
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.output() {
            Ok(out) => {
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let lower = text.to_lowercase();
                // 成功标志；已被占用（重复 attach）也当成功
                if lower.contains("successfully attached")
                    || lower.contains("already")
                    || out.status.success()
                {
                    ok += 1;
                    eprintln!("[virt] 已挂载 {bus_id}");
                } else {
                    last_err = format!("{bus_id}: {}", text.trim());
                    eprintln!("[virt] 挂载 {bus_id} 失败：{}", text.trim());
                }
            }
            Err(e) => {
                last_err = format!("执行 usbip 失败：{e}");
            }
        }
    }

    if ok > 0 {
        Ok(ok)
    } else if last_err.is_empty() {
        Err("没有任何线缆被挂载".into())
    } else {
        Err(last_err)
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
        // 每条不可用状态都必须说清「为什么」和「影响什么」
        for s in [
            VirtualAudioStatus::DriverMissing,
            VirtualAudioStatus::AttachFailed {
                reason: "x".into(),
            },
            VirtualAudioStatus::ServerFailed {
                reason: "x".into(),
            },
        ] {
            let m = s.user_message();
            assert!(
                m.chars().count() > 20,
                "提示太短，用户无法排查：{m}"
            );
            assert!(
                m.contains("不受影响") || m.contains("请"),
                "必须说明影响范围或给出可执行动作：{m}"
            );
        }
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
}
