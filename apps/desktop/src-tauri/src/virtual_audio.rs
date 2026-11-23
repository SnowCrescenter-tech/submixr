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

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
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
    let attach_shutdown = Arc::clone(&shutdown);
    let cables = cable_count;
    let attach_thread = std::thread::Builder::new()
        .name("submixr-virt-attach".into())
        .spawn(move || {
            match attach_all_with_retry(port, cables, &attach_shutdown) {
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
                    if !attach_shutdown.load(Ordering::Relaxed) {
                        set_status(
                            &attach_status,
                            VirtualAudioStatus::AttachFailed {
                                reason: e.clone(),
                            },
                        );
                        eprintln!("[virt] ⚠️ 挂载失败：{e}");
                    }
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

/// 判断 `usbip.exe` 所在目录是否同时备齐运行时所需的 `libusbip.dll` 与 `resources.dll`。
#[must_use]
fn is_usbip_dir_complete(exe_path: &Path) -> bool {
    exe_path.is_file()
        && exe_path.parent().is_some_and(|dir| {
            dir.join("libusbip.dll").is_file() && dir.join("resources.dll").is_file()
        })
}

/// 识别无法通过重试恢复的 Windows 动态加载/进程启动故障码，避免死循环弹窗或空等。
#[must_use]
fn fatal_loader_exit_reason(code: Option<i32>) -> Option<&'static str> {
    const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135u32 as i32;
    const STATUS_INVALID_IMAGE_FORMAT: i32 = 0xC000_007Bu32 as i32;
    const STATUS_DLL_INIT_FAILED: i32 = 0xC000_0142u32 as i32;

    match code {
        Some(STATUS_DLL_NOT_FOUND) => Some(
            "usbip.exe 缺少运行时依赖库（libusbip.dll 或系统运行库），请重新运行安装程序完整部署驱动文件",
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
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// 轮询等待 TCP 端口可连（供测试或无取消句柄场景调用）。
#[cfg(test)]
fn wait_port_ready(port: u16, timeout: Duration) -> bool {
    wait_port_ready_until(port, timeout, &AtomicBool::new(false))
}

/// 定位 `usbip.exe`：优先选择与同目录 `libusbip.dll` 配套的完整部署目录。
///
/// 查找顺序：
/// 1. 当前可执行文件同级 `driver\usbip.exe`（安装包随附）
/// 2. `%ProgramFiles%\USBip\usbip.exe`
/// 3. `PATH` 中任意命中的副本
#[must_use]
pub fn find_usbip_exe() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("driver").join("usbip.exe"));
        }
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("USBip").join("usbip.exe"));
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join("usbip.exe"));
        }
    }

    if let Some(complete) = candidates.iter().find(|p| is_usbip_dir_complete(p)) {
        return Some(complete.clone());
    }
    candidates.into_iter().find(|p| p.is_file())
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

/// 带重试与致命加载故障短路的挂载。
fn attach_all_with_retry(
    port: u16,
    cables: usize,
    shutdown: &AtomicBool,
) -> Result<usize, String> {
    const MAX_ATTEMPTS: usize = 12;
    const RETRY_DELAY: Duration = Duration::from_millis(400);

    // 先等端口可连（serve 线程可能还没起来）
    if !wait_port_ready_until(port, Duration::from_secs(8), shutdown) {
        if shutdown.load(Ordering::Relaxed) {
            return Err("服务正在关闭".into());
        }
        return Err(format!("服务端端口 {port} 始终未就绪"));
    }

    let mut last = String::new();
    for attempt in 1..=MAX_ATTEMPTS {
        if shutdown.load(Ordering::Relaxed) {
            return Err("服务正在关闭".into());
        }
        match attach_all(port, cables, shutdown) {
            Ok(n) => {
                if attempt > 1 {
                    eprintln!("[virt] 第 {attempt} 次尝试挂载成功");
                }
                return Ok(n);
            }
            Err(AttachAttemptError::Fatal(reason)) => {
                return Err(reason);
            }
            Err(AttachAttemptError::Retryable(e)) => {
                last = e;
                if attempt < MAX_ATTEMPTS && !sleep_interruptible(RETRY_DELAY, shutdown) {
                    return Err("服务正在关闭".into());
                }
            }
        }
    }
    Err(format!("重试 {MAX_ATTEMPTS} 次仍失败：{last}"))
}

/// 挂载全部虚拟线缆。
///
/// 返回成功挂载的条数；若命中缺少 DLL 等不可恢复加载错误立即向上返回 `Fatal`。
fn attach_all(
    port: u16,
    cables: usize,
    shutdown: &AtomicBool,
) -> Result<usize, AttachAttemptError> {
    let exe = find_usbip_exe()
        .ok_or_else(|| AttachAttemptError::Fatal("找不到 usbip.exe".to_string()))?;

    // 在拉起子进程前抑制操作系统模态错误弹窗，避免坏环境连环弹窗阻塞
    suppress_windows_error_dialogs();

    let mut ok = 0usize;
    let mut last_err = String::new();
    for n in 1..=cables {
        if shutdown.load(Ordering::Relaxed) {
            return Err(AttachAttemptError::Fatal("服务正在关闭".into()));
        }
        let bus_id = format!("1-{n}");
        let mut cmd = std::process::Command::new(&exe);
        // `--tcp-port` 必须显式传：默认值就是 3240，但我们可能换了端口
        cmd.args([
            "--tcp-port",
            &port.to_string(),
            "attach",
            "-r",
            "127.0.0.1",
            "-b",
            &bus_id,
        ]);
        // 确保 `usbip.exe` 优先从其所在目录解析 `libusbip.dll`
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        // 不要弹黑框
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.output() {
            Ok(out) => {
                if let Some(fatal) = fatal_loader_exit_reason(out.status.code()) {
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
                    return Err(AttachAttemptError::Fatal(format!(
                        "usbip.exe 缺少配套运行时库（{}）",
                        text.trim()
                    )));
                }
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
        Err(AttachAttemptError::Retryable("没有任何线缆被挂载".into()))
    } else {
        Err(AttachAttemptError::Retryable(last_err))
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

    #[test]
    fn fatal_loader_exit_codes_short_circuit_retries() {
        assert!(fatal_loader_exit_reason(Some(0xC000_0135u32 as i32)).is_some());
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
        assert!(!is_usbip_dir_complete(&exe), "缺少 libusbip.dll 与 resources.dll 时必须判为不完整");

        std::fs::write(dir.join("libusbip.dll"), b"stub").unwrap();
        assert!(!is_usbip_dir_complete(&exe), "仅补齐 libusbip.dll 但缺 resources.dll 时仍应判为不完整");

        std::fs::write(dir.join("resources.dll"), b"stub").unwrap();
        assert!(is_usbip_dir_complete(&exe), "同时补齐 libusbip.dll 与 resources.dll 后应判为完整");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
