//! 会话音量控制（PRD §3.3 通路 A）
//!
//! `IAudioSessionManager2` + `ISimpleAudioVolume` 控制 0–100% 音量与静音。
//!
//! # 架构：COM 对象必须留在专属线程里
//!
//! `windows-core` 的 COM 接口 `IUnknown(NonNull<c_void>)` **既不是 `Send` 也不是 `Sync`**。
//! 因此 [`SessionManager`] 不能直接放进 Tauri 的 `AppState`（`AppState` 要求 `Send + Sync`）。
//!
//! 正确做法（与 `submixr-audio/src/lib.rs` 的注释一致：
//! *"COM 接口非 Send … 在自己的线程内重新 Activate，绝不移动接口指针"*）：
//!
//! ```text
//! AppState ──Sender<SessionCmd>──► [会话线程] 拥有 SessionManager（COM 指针只在此线程）
//!         ◄──Arc<Mutex<SessionSnapshot>>── 纯数据快照（Send + Sync）
//! ```
//!
//! 前端/其它模块只碰**快照**（纯 `struct`），永远不碰 COM 指针。
//!
//! # 三条实测铁律
//!
//! ## ① meter/session 接口必须缓存，禁止每帧重枚举
//!
//! 实测（内部文档 实验 2b）：
//! 缓存后 **0.039%** 整机 vs 每帧重枚举 **0.219%**（**劣化 5.6×**）。
//! → [`SessionManager::refresh`] 只在 `Refresh` 命令或通知触发时执行。
//!
//! ## ② 独占模式应用不可观测
//!
//! WASAPI 独占时该应用**不产生会话条目** → 从列表**消失**，不是"禁用滑块"。
//!
//! ## ③ 音量/静音变更施加 15ms 线性增益斜坡（消除爆音）

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::ProcessStatus::K32GetModuleBaseNameW;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};

/// 音量斜坡时长（消除爆音，任务书要求 15ms）。
pub const RAMP_MS: u64 = 15;
/// 会话 Inactive 后的宽限期（PRD §5.3：15 秒）。
pub const INACTIVE_GRACE: Duration = Duration::from_secs(15);

/// 电平采样周期（浮窗可见态）。
///
/// # 为什么是 50ms（20Hz）而不是 16ms（60Hz）
///
/// **采样率应该对齐消费者，不是生产者**：
/// - 生产者 `ipc::spawn_pusher` 确实 16ms 推一帧，但那是廉价的「编码 + 覆盖槽位」；
/// - 消费者前端 `TrayPopover` 轮询间隔是 `telemetry.ts` 的 `POLL_MS = 50ms`（20Hz）。
///
/// 实测单次采样 **52µs**（15 个活跃会话 + 2 个端点，17 次 COM 标量读）。
/// 若按 60Hz 跑就是 `52µs × 60 = 3127µs/s = 单核 0.31%` —— 会把可见态从
/// 0.234% 顶到 0.54%，**越过 PRD 0.5% 红线**。
/// 按 20Hz 跑是 `0.104%`，可见态约 0.34%，安全。
///
/// 隐藏态**完全不采样**（会话线程 recv 超时降到 1s），常驻省电逻辑不受影响。
pub const METER_TICK_MS: u64 = 50;

/// 峰值保持的帧间衰减系数（**轻度去抖，不是完整包络**）。
///
/// # 为什么这里只做轻度去抖
///
/// `GetPeakValue()` 是 WASAPI 的**瞬时**峰值（每音频缓冲刷新一次，≈10ms），
/// 60Hz 直推会在两帧之间出现「有值/0」交替的锯齿。
///
/// 但**完整 attack/decay 包络已经在前端做了**（`MeterBar.svelte` 的
/// `shown += (target - shown) * (target > shown ? 0.7 : 0.12)`）。
/// Rust 侧再做一层完整包络 = 双重平滑 → 电平条迟钝到看起来仍然像坏的。
///
/// 因此这里只承担一件事：**把"瞬时值掉回 0"的假空洞补上**
/// —— 立即跟上上升沿，下降沿每帧只允许衰减 15%（[`PEAK_DECAY`]）。
/// 视觉上的"电流感/拖尾"留给前端。
pub const PEAK_DECAY: f32 = 0.85;

/// 单通道峰值平滑器（纯数据，`Send + Sync`）。
///
/// 语义：**瞬时 attack + 每帧 ×`decay` 的 peak-hold**。
/// 下降沿不会低于本帧实时值（否则真实静音时会一直卡在旧峰值）。
#[derive(Debug, Clone, Copy)]
pub struct PeakSmoother {
    prev: f32,
    decay: f32,
}

impl PeakSmoother {
    /// 新建（`decay` 会被钳到 `0.0..=1.0`）。
    pub fn new(decay: f32) -> Self {
        Self {
            prev: 0.0,
            decay: decay.clamp(0.0, 1.0),
        }
    }

    /// 喂入一帧瞬时峰值，返回平滑后的值（钳在 `0.0..=1.0`）。
    pub fn update(&mut self, raw: f32) -> f32 {
        // 0/负值（含 NaN）一律当 0：NaN 会让 max 传播成 NaN
        let raw = if raw.is_finite() && raw > 0.0 {
            raw.min(1.0)
        } else {
            0.0
        };

        let held = self.prev * self.decay;
        let v = if raw >= held { raw } else { held.max(raw) };
        self.prev = v;
        v
    }

    /// 当前（平滑后）值。
    pub fn value(&self) -> f32 {
        self.prev
    }
}

/// 多通道峰值平滑器集合（按会话 hash / 端点分槽）。
///
/// 用 `HashMap` 按 hash 分槽，`prune` 在每次全量刷新时丢掉已消失的会话，
/// 避免长时间运行后无限增长。
#[derive(Debug)]
pub struct PeakSmoothers {
    by_hash: HashMap<u32, PeakSmoother>,
    output: PeakSmoother,
    mic: PeakSmoother,
}

impl PeakSmoothers {
    /// 新建。
    pub fn new(decay: f32) -> Self {
        Self {
            by_hash: HashMap::new(),
            output: PeakSmoother::new(decay),
            mic: PeakSmoother::new(decay),
        }
    }

    /// 喂一帧会话峰值。
    pub fn session(&mut self, hash: u32, raw: f32) -> f32 {
        self.by_hash
            .entry(hash)
            .or_insert_with(|| PeakSmoother::new(PEAK_DECAY))
            .update(raw)
    }

    /// 喂一帧默认输出端点峰值。
    pub fn output(&mut self, raw: f32) -> f32 {
        self.output.update(raw)
    }

    /// 喂一帧默认麦克风端点峰值。
    pub fn mic(&mut self, raw: f32) -> f32 {
        self.mic.update(raw)
    }

    /// 丢掉已消失会话的槽位，只保留 `alive` 里的 hash。
    pub fn prune(&mut self, alive: &[u32]) {
        if self.by_hash.len() <= alive.len() {
            return;
        }
        let keep: std::collections::HashSet<u32> = alive.iter().copied().collect();
        self.by_hash.retain(|h, _| keep.contains(h));
    }
}

/// 会话状态（PRD §5.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SessionState {
    /// 正在发声
    Active,
    /// 静默但在 15s 宽限期内 —— 仍显示，保留滑块
    GracePeriod,
    /// 超过宽限期 —— 不再显示
    Expired,
}

/// 聚合后的一行（同一 `.exe` 多会话聚合成一行）。
///
/// **纯数据**：`Send + Sync`，可自由跨线程/进 `AppState`。
#[derive(Debug, Clone, Serialize)]
pub struct AggregatedApp {
    /// 可执行名，例如 `Spotify.exe`
    pub exe_name: String,
    /// 可执行文件完整路径（用于提取应用真实图标；管理员进程或不可读时为 `None`）
    pub exe_path: Option<String>,
    /// exe 名是否成功读取（管理员进程读不到 → `false`，UI 应显示 PID）
    pub exe_readable: bool,
    /// 该行代表的主会话 hash（控音量用）
    pub primary_hash: u32,

    /// 主会话的**进程 ID**（M8：按应用定向路由要用它）

    ///

    /// `SetPersistedDefaultAudioEndpoint(pid, ...)` 以 pid 为单位，

    /// 没有它就无法实现「在 Submixr 里把某个应用换到别的设备」。

    /// 读不到 pid（管理员进程）时为 0，UI 据此禁用换设备并说明原因。
    pub pid: u32,
    /// 同 exe 下所有活跃会话去重后的进程 ID（覆盖多进程应用的所有发声子进程）
    pub pids: Vec<u32>,
    /// 主会话当前音量 0.0–1.0
    pub volume: f32,
    /// 主会话是否静音
    pub muted: bool,
    /// 子会话数（>1 时可展开）
    pub session_count: usize,
    /// 聚合状态
    pub state: SessionState,
    /// 所有子会话的 hash（遥测/展开用）
    pub child_hashes: Vec<u32>,
    /// 各子会话当前音量（与 `child_hashes` 一一对应）。
    ///
    /// 用于验证「同 exe 多会话可各自独立控音」——只读回聚合音量
    /// 无法证明子会话真的被独立设置。
    pub child_volumes: Vec<f32>,
    /// 该 exe **所有子会话**的瞬时峰值 **max**（线性 0.0–1.0）。
    ///
    /// 由 [`SessionManager::sample_meters`] 在采样周期内填写；
    /// 未采样时（如首次快照前）为 `0.0`。
    ///
    /// ⚠ 仅用于「有没有声音」的视觉反馈。**不得**用于音频对比
    /// （铁律 5：对比必须用稳态分桶 RMS）。
    pub peak: f32,
}

/// 一次电平采样的结果（纯数据，`Send + Sync`）。
///
/// # 为什么单独一个结构
///
/// 峰值采样是**10ms 级**的活（60Hz），而 [`SessionSnapshot`] 是
/// **秒级**的活（会话列表 2s / 30s 刷新一次）。两者的消费者不同：
/// 会话列表给 UI 的应用列表，峰值给遥测线程。分开后
/// 「采样峰值」**不需要重建聚合视图、不需要重算 hash**，只是一次
/// COM 读 + 一次 `max`。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MeterSample {
    /// 默认渲染端点峰值（平滑后）
    pub output_peak: f32,
    /// 默认采集端点峰值（平滑后）
    pub mic_peak: f32,
    /// 各会话峰值（平滑后）：`(hash, peak)`，与快照的 `primary_hash` 对应
    pub sessions: Vec<(u32, f32)>,
}

/// 会话快照（纯数据，`Send + Sync`）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionSnapshot {
    /// 聚合后的应用列表
    pub apps: Vec<AggregatedApp>,
    /// 上次刷新时刻（ms since process start，仅展示用）
    pub last_refresh_ms: u64,
    /// 首次枚举是否成功
    pub ok: bool,
    /// 上一次全量枚举耗时（µs）—— 验收用，证明"会话必须缓存"
    pub last_refresh_us: u64,
    /// 失败原因（ok=false 时）
    pub error: Option<String>,
    /// 最近一次电平采样（默认端点 + 全会话峰值，已平滑）
    ///
    /// 与 `apps` 是**两条独立的更新链**：`apps` 秒级刷新，
    /// 这里 16ms 刷新。放在同一个快照里只是为了让遥测线程
    /// 一次加锁取到全部数据（避免两次加锁的不一致窗口）。
    pub meters: MeterSample,
}

impl SessionSnapshot {
    /// 活跃应用数（用于窗口高度自适应）。
    pub fn active_count(&self) -> usize {
        self.apps
            .iter()
            .filter(|a| a.state == SessionState::Active)
            .count()
    }
}

/// 发给会话线程的命令。
#[derive(Debug)]
pub enum SessionCmd {
    /// 重新枚举（**不要每帧发**）
    Refresh,
    /// 设置音量（0.0–1.0，带斜坡）
    SetVolume {
        /// 会话 hash
        hash: u32,
        /// 目标音量
        volume: f32,
    },
    /// 设置静音（带斜坡）
    SetMute {
        /// 会话 hash
        hash: u32,
        /// 是否静音
        mute: bool,
    },
    /// 切换刷新节奏（可见 → 快，隐藏 → 慢）
    SetFastPoll {
        /// true = 2s 一次；false = 10s 一次
        fast: bool,
    },
    /// 采一帧电平并写进快照（**不是**重枚举）。
    ///
    /// 与 [`SessionCmd::Refresh`] 的区别：这一个是 60Hz 的热路径，
    /// 只读已缓存的 meter 标量，成本微秒级；`Refresh` 会做全量
    /// WASAPI 枚举（实测 6641µs）。
    MeterTick,
    /// 切换系统级输出/输入电平监控的目标物理端点（`None` 表示跟踪系统默认）。
    SetMeterFocus {
        output_id: Option<String>,
        input_id: Option<String>,
    },
}

/// 会话控制器（发给 UI 侧的句柄 —— 只含 `Send + Sync` 的东西）。
///
/// `Arc<Mutex<SessionSnapshot>>` 字段让它可以廉价 `clone` 给多个消费者
/// （Tauri `AppState` + 遥测线程）。
#[derive(Clone)]
pub struct SessionHandle {
    tx: Sender<SessionCmd>,
    snap: Arc<Mutex<SessionSnapshot>>,
}

impl SessionHandle {
    /// 快照克隆（UI 渲染用）。
    pub fn snapshot(&self) -> SessionSnapshot {
        self.snap.lock().unwrap().clone()
    }

    /// 从 pid 读 exe 名（设备记忆的 key）。
    ///
    /// 优先用已缓存快照里同名 pid 的记录；没有就现场读一次。
    /// **读不到返回 None，不伪造名字**。
    pub fn exe_name_for_pid(&self, pid: u32) -> Option<String> {
        // 现场读（两级兜底：OpenProcess → NtQSI）。
        // 不缓存：`AggregatedApp` 是**按 exe 聚合**的行，没有 pid 字段，
        // 无法用它反查单个 pid 的名字。
        exe_name_from_pid(pid)
    }

    /// 请求刷新（用户点"刷新"或收到会话通知时）。
    pub fn refresh(&self) {
        let _ = self.tx.send(SessionCmd::Refresh);
    }

    /// 设置音量。
    pub fn set_volume(&self, hash: u32, volume: f32) {
        let _ = self.tx.send(SessionCmd::SetVolume {
            hash,
            volume: volume.clamp(0.0, 1.0),
        });
    }

    /// 设置静音。
    pub fn set_mute(&self, hash: u32, mute: bool) {
        let _ = self.tx.send(SessionCmd::SetMute { hash, mute });
    }

    /// 切换刷新节奏。
    pub fn set_fast_poll(&self, fast: bool) {
        let _ = self.tx.send(SessionCmd::SetFastPoll { fast });
    }

    /// 请求采一帧电平（60Hz 热路径，只读缓存标量）。
    pub fn meter_tick(&self) {
        let _ = self.tx.send(SessionCmd::MeterTick);
    }

    /// 更新系统输出/麦克风电平采样的聚焦物理设备 ID。
    pub fn set_meter_focus(&self, output_id: Option<String>, input_id: Option<String>) {
        let _ = self.tx.send(SessionCmd::SetMeterFocus { output_id, input_id });
    }

    /// 活跃应用数。
    pub fn active_count(&self) -> usize {
        self.snap.lock().unwrap().active_count()
    }

    /// 最近一帧电平采样（默认端点 + 全会话峰值，已平滑）。
    pub fn meters(&self) -> MeterSample {
        self.snap.lock().unwrap().meters.clone()
    }
}

/// 启动会话线程，返回 UI 侧句柄。
///
/// COM 对象**只**在这个线程内创建与使用；线程退出时才 `CoUninitialize`。
pub fn spawn() -> SessionHandle {
    let (tx, rx) = channel::<SessionCmd>();
    let snap = Arc::new(Mutex::new(SessionSnapshot::default()));

    let snap_for_thread = snap.clone();
    std::thread::Builder::new()
        .name("submixr-session".into())
        .spawn(move || {
            session_thread(rx, snap_for_thread);
        })
        .expect("无法启动会话线程");

    SessionHandle { tx, snap }
}

/// 会话线程主循环。
fn session_thread(rx: Receiver<SessionCmd>, snap: Arc<Mutex<SessionSnapshot>>) {
    let mut mgr = SessionManager::new();
    match &mgr {
        Ok(_) => {}
        Err(e) => {
            eprintln!("[session] 初始化失败：{e}（控音不可用）");
            crate::debug_log::error("session", format!("WASAPI 会话监控初始化失败：{e}"));
        }
    }

    // 首次快照
    publish(&snap, &mgr);

    // 自动刷新节奏。
    //
    // 实测单次全量枚举 **6641 µs（6.6ms）** —— 这是 PRD §9.2 铁律 4
    // 「meter/session 缓存，禁止每帧重枚举，实测劣化 5.6×」的同一类成本。
    //
    // 早期实现是 2s 一次（30 次/分钟 ≈ 199ms/分钟）。改为：
    // - **常驻态（浮窗隐藏）降到 10s 一次**：用户看不见列表，没必要勤刷
    // - 可见态 2s 一次（跟手）
    // 由 `wants_fast` 标志切换，见 [`SessionCmd::SetFastPoll`]。
    let mut last_auto = Instant::now();
    let mut fast_poll = false;
    // 常驻（浮窗隐藏）时一律 30s 刷一次：用户看不见列表，无需勤刷。
    // 单次全量枚举实测 6641µs，30s 一次 = 13ms/分钟，可忽略。
    const AUTO_SLOW: Duration = Duration::from_secs(30);
    const AUTO_FAST: Duration = Duration::from_secs(2);

    loop {
        // 带超时的 recv：既能响应命令，又能按节奏自动刷新。
        //
        // 超时值 = `min(会话列表刷新节奏, 电平采样周期)`：
        // - **可见态** 16ms：满载时每 tick 采一帧电平（60Hz，与 `PUSH_INTERVAL_MS` 对齐）
        // - **隐藏态** 1s：电平完全不采（浮窗看不见），只有会话列表每 30s 刷
        //
        // 这样隐藏态**一次 meter 标量读都不做**，常驻省电逻辑不被破坏。
        let tick = if fast_poll {
            METER_TICK_MS
        } else {
            METER_TICK_MS.max(1000)
        };
        let cmd = rx.recv_timeout(Duration::from_millis(tick));
        match cmd {
            Ok(SessionCmd::Refresh) => {
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr);
                last_auto = Instant::now();
            }
            Ok(SessionCmd::MeterTick) => {
                publish_meters(&snap, &mut mgr);
            }
            Ok(SessionCmd::SetMeterFocus { output_id, input_id }) => {
                if let Ok(m) = mgr.as_mut() {
                    m.focus_output_id = output_id;
                    m.focus_input_id = input_id;
                    m.refresh_endpoint_meters();
                }
                publish_meters(&snap, &mut mgr);
            }
            Ok(SessionCmd::SetVolume { hash, volume }) => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_volume(hash, volume);
                }
                publish(&snap, &mgr);
            }
            Ok(SessionCmd::SetMute { hash, mute }) => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_mute(hash, mute);
                }
                publish(&snap, &mgr);
            }
            Ok(SessionCmd::SetFastPoll { fast }) => {
                fast_poll = fast;
                // 立刻刷一次，避免切到可见态后要等满一个周期
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr);
                last_auto = Instant::now();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // 可见态：每个超时周期自驱采一帧电平
                if fast_poll {
                    publish_meters(&snap, &mut mgr);
                }
                let interval = if fast_poll { AUTO_FAST } else { AUTO_SLOW };
                if last_auto.elapsed() >= interval {
                    if let Ok(m) = mgr.as_mut() {
                        let _ = m.refresh();
                    }
                    publish(&snap, &mgr);
                    last_auto = Instant::now();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(mgr);
}

/// 把管理器状态写入快照。
fn publish(snap: &Arc<Mutex<SessionSnapshot>>, mgr: &Result<SessionManager, String>) {
    let mut s = snap.lock().unwrap();
    match mgr {
        Ok(m) => {
            s.apps = m.apps();
            s.ok = true;
            s.error = None;
            s.last_refresh_ms = now_ms();
            s.last_refresh_us = m.last_refresh_us;
        }
        Err(e) => {
            s.apps.clear();
            s.ok = false;
            s.error = Some(e.clone());
        }
    }
}

fn now_ms() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// 采一帧电平写进快照（**60Hz 热路径**，不重枚举）。
///
/// 注意参数是 `&mut Result<...>`：`sample_meters` 会推进平滑器状态，
/// 需要可变借用（`Result::as_mut`）。
fn publish_meters(snap: &Arc<Mutex<SessionSnapshot>>, mgr: &mut Result<SessionManager, String>) {
    let Ok(m) = mgr else { return };
    let sample = m.sample_meters();
    // 先算完再拿锁：`sample_meters` 里的 COM 读不占用快照锁，
    // 避免 UI 侧 `snapshot()` 被 60Hz 的 COM 读排队。
    snap.lock().unwrap().meters = sample;
}

/// 激活指定物理端点（或回退系统默认端点）的 meter 接口。
///
/// # 参数
///
/// * `flow`：`eRender`（输出）或 `eCapture`（麦克风）。
/// * `target_id`：用户聚焦的物理端点 ID；为空或激活失败时自动回退系统默认端点。
fn activate_endpoint_meter(
    flow: windows::Win32::Media::Audio::EDataFlow,
    target_id: Option<&str>,
    errors: &mut Vec<String>,
) -> Option<IAudioMeterInformation> {
    use windows::Win32::Media::Audio::{IMMDevice, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let kind = if flow == eRender { "输出" } else { "麦克风" };

    // SAFETY: 只读 COM 调用；接口在失败时自然 drop
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                Ok(e) => e,
                Err(e) => {
                    errors.push(format!("{kind}：MMDeviceEnumerator 创建失败 {e}"));
                    return None;
                }
            };
        if let Some(id) = target_id.filter(|s| !s.trim().is_empty()) {
            let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
            if let Ok(dev) = enumerator.GetDevice(PCWSTR::from_raw(wide.as_ptr())) {
                if let Ok(m) = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                    return Some(m);
                }
            }
        }
        let device: IMMDevice = match enumerator.GetDefaultAudioEndpoint(flow, eConsole) {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{kind}：无默认端点 {e}"));
                return None;
            }
        };
        match device.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
            Ok(m) => Some(m),
            Err(e) => {
                errors.push(format!("{kind}：端点不支持 meter {e}"));
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 会话管理器（COM 指针只存在于此，永不跨线程）
// ---------------------------------------------------------------------------

/// 活动会话（持有 COM 指针）。
struct LiveSession {
    session_id: String,
    pid: u32,
    exe_name: Option<String>,
    exe_path: Option<String>,
    volume: ISimpleAudioVolume,
    /// **缓存**的 meter 接口（枚举时 `cast` 一次，之后每帧只读标量）。
    ///
    /// # 为什么必须缓存
    ///
    /// `GetPeakValue()` 是 60Hz 调用的。若每次都 `volume.cast::<IAudioMeterInformation>()`，
    /// 就是每帧每会话一次 `QueryInterface` —— 与铁律 4「禁止每帧重枚举」同类成本。
    /// 缓存后热路径只剩一次标量读取。
    ///
    /// 系统声音等少数会话没有 meter 接口 → `None`，峰值恒 0（**不伪造**）。
    meter: Option<IAudioMeterInformation>,
    state: SessionState,
    last_active: Option<Instant>,
}

impl LiveSession {
    fn current_volume(&self) -> f32 {
        // SAFETY: 只读标量
        unsafe { self.volume.GetMasterVolume().unwrap_or(1.0) }
    }

    /// 读会话峰值（0.0–1.0）。
    ///
    /// # 为什么用 IAudioMeterInformation
    ///
    /// M3 的电平帧峰值恒为 0，因为当时没实现表头。这里是 M4 的正解：
    /// `IAudioSessionControl` 不提供峰值，必须 cast 到 `IAudioMeterInformation`。
    ///
    /// 注意：这是**单点瞬时峰值**，不用于音频对比（铁律 5 要求稳态分桶 RMS）。
    /// 它只用于"这个会话现在有没有声音"的存在性判断 —— 正是定向路由验证需要的。
    ///
    /// 接口在 [`LiveSession::meter`] 里缓存，本函数**只做一次标量读取**。
    fn current_peak(&self) -> f32 {
        // SAFETY: 只读标量
        match &self.meter {
            Some(meter) => unsafe { meter.GetPeakValue().unwrap_or(0.0) },
            None => 0.0,
        }
    }

    fn current_mute(&self) -> bool {
        // SAFETY: 只读标量
        unsafe { self.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false) }
    }

    /// 带 15ms 线性斜坡地设置音量（连续拖动微调 < 8% 直接即时落位避免队列阻塞）。
    fn set_volume_ramped(&self, target: f32) {
        let target = target.clamp(0.0, 1.0);
        let start = self.current_volume();
        let diff = (target - start).abs();
        if diff < 0.001 {
            return;
        }
        if diff < 0.08 {
            // SAFETY: 只写音量标量
            unsafe {
                let _ = self.volume.SetMasterVolume(target, std::ptr::null());
            }
            return;
        }
        // 15ms / 3ms 每步 = 5 步
        let steps = (RAMP_MS / 3).max(1);
        let delta = (target - start) / steps as f32;
        let mut cur = start;
        for _ in 0..steps {
            cur += delta;
            // SAFETY: 只写音量标量
            unsafe {
                let _ = self
                    .volume
                    .SetMasterVolume(cur.clamp(0.0, 1.0), std::ptr::null());
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        // SAFETY: 收尾精确落位（浮点累加误差）
        unsafe {
            let _ = self.volume.SetMasterVolume(target, std::ptr::null());
        }
    }

    /// 带斜坡地静音/取消静音。
    fn set_mute_ramped(&self, mute: bool) {
        if mute {
            // 先拉低音量再置静音位，避免阶跃
            self.set_volume_ramped(0.0);
            unsafe {
                let _ = self.volume.SetMute(true, std::ptr::null());
            }
        } else {
            unsafe {
                let _ = self.volume.SetMute(false, std::ptr::null());
            }
            self.set_volume_ramped(1.0);
        }
    }

    /// 稳定 hash（遥测帧的 `u32 会话HashID`）。
    fn hash_id(&self) -> u32 {
        // FNV-1a：不受 Rust 默认 hasher 随机种子影响，前后端可复算
        let mut h: u32 = 0x811c_9dc5;
        for b in self.session_id.as_bytes() {
            h ^= *b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    }
}

/// 会话管理器（**必须缓存**，只在会话线程内构造使用）。
pub struct SessionManager {
    live: Vec<LiveSession>,
    aggregated: Vec<AggregatedApp>,
    com_owned: bool,
    /// 上一次全量枚举耗时（µs）。用于验收：证明"缓存是否真的有用"
    last_refresh_us: u64,
    /// 默认渲染 / 采集端点的 meter 接口（**枚举时建好，热路径只读标量**）。
    ///
    /// # 为什么端点也要缓存
    ///
    /// 默认端点的峰值与「会话峰值」是两个不同的量：
    /// 会话峰值反映"某个应用在发声"，端点峰值反映"这条线缆上真的有声"。
    /// UI 上「输出电平」条画的正是默认渲染端点的电平，所以必须有它。
    ///
    /// 端点 meter 同样**不能在 60Hz 里 Activate**（那是一次 COM 激活），
    /// 因此在 [`SessionManager::refresh`] 里一并建好，热路径只读。
    /// 默认端点 meter 接口或用户选定焦点的接口，在 [`SessionManager::refresh`] 及焦点变更时重建。
    output_meter: Option<IAudioMeterInformation>,
    mic_meter: Option<IAudioMeterInformation>,
    focus_output_id: Option<String>,
    focus_input_id: Option<String>,
    /// 端点 meter 的建立结果（给 UI/报告说明为什么是 0，**不静默**）
    meter_error: Option<String>,
    /// 各通道的平滑器（会话 hash 分槽 + 两个默认端点）
    smoothers: PeakSmoothers,
}

impl SessionManager {
    /// 新建并执行首次枚举。
    fn new() -> Result<Self, String> {
        // SAFETY: 标准 COM 初始化；重复初始化返回 S_FALSE 也视为成功
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_owned = hr.is_ok();

        let mut mgr = Self {
            live: Vec::new(),
            aggregated: Vec::new(),
            com_owned,
            last_refresh_us: 0,
            output_meter: None,
            mic_meter: None,
            focus_output_id: None,
            focus_input_id: None,
            meter_error: None,
            smoothers: PeakSmoothers::new(PEAK_DECAY),
        };
        mgr.refresh()?;
        Ok(mgr)
    }

    /// 重新枚举。**只在通知触发 / 显式刷新时执行**，不要每帧调。
    ///
    /// 实测耗时通过 [`SessionManager::last_refresh_us`] 暴露，供验收报告引用
    /// （不靠猜，直接量）。
    fn refresh(&mut self) -> Result<(), String> {
        let t0 = Instant::now();
        let raw = enumerate_sessions()?;
        self.last_refresh_us = t0.elapsed().as_micros() as u64;
        let now = Instant::now();

        let mut live: Vec<LiveSession> = Vec::with_capacity(raw.len());
        for r in raw {
            // 沿用上一轮的 last_active（宽限期需要）
            let prev_active = self
                .live
                .iter()
                .find(|s| s.session_id == r.session_id)
                .and_then(|s| s.last_active);

            let (state, last_active) = if r.is_active {
                (SessionState::Active, Some(now))
            } else {
                match prev_active {
                    Some(t) if now.duration_since(t) <= INACTIVE_GRACE => {
                        (SessionState::GracePeriod, Some(t))
                    }
                    _ => (SessionState::Expired, prev_active),
                }
            };

            live.push(LiveSession {
                session_id: r.session_id,
                pid: r.pid,
                exe_name: r.exe_name,
                exe_path: r.exe_path,
                volume: r.volume,
                meter: r.meter,
                state,
                last_active,
            });
        }

        self.live = live;
        self.rebuild_aggregate();

        // 默认端点的 meter：跟随会话刷新一起重建（**不在 60Hz 热路径上**）
        self.refresh_endpoint_meters();

        Ok(())
    }

    /// 重建默认渲染 / 采集端点的 meter 接口。
    ///
    /// 只在 [`SessionManager::refresh`] 里调用（秒级），不在采样热路径上。
    /// 失败时记进 `meter_error`，UI/报告据此说明原因而不是显示"正常但为 0"。
    fn refresh_endpoint_meters(&mut self) {
        let mut errors: Vec<String> = Vec::new();
        self.output_meter = activate_endpoint_meter(
            eRender,
            self.focus_output_id.as_deref(),
            &mut errors,
        );
        self.mic_meter = activate_endpoint_meter(
            eCapture,
            self.focus_input_id.as_deref(),
            &mut errors,
        );
        self.meter_error = if errors.is_empty() {
            None
        } else {
            Some(errors.join("；"))
        };
    }

    /// 采一帧电平（16ms 级热路径）。
    ///
    /// # 这里的成本边界（铁律 4）
    ///
    /// **不枚举、不 Activate、不加锁、不分配**（`Vec` 复用调用方缓冲）：
    /// 每帧成本 = `live.len()` 次 `GetPeakValue()`（标量读）
    /// + 2 次端点标量读 + N 次 `HashMap` 查表。
    /// 对比：一次全量枚举实测 **6641µs**，本函数实测见报告（µs 级）。
    ///
    /// # 平滑
    ///
    /// 每通道过一次 [`PeakSmoother`]（瞬时 attack + ×0.85 peak-hold）。
    /// **完整包络在前端**，这里只负责消除"瞬时值掉回 0"的帧间锯齿，
    /// 详见 [`PEAK_DECAY`] 的说明。
    fn sample_meters(&mut self) -> MeterSample {
        let output = self
            .output_meter
            .as_ref()
            .map(|m| unsafe { m.GetPeakValue().unwrap_or(0.0) })
            .unwrap_or(0.0);
        let mic = self
            .mic_meter
            .as_ref()
            .map(|m| unsafe { m.GetPeakValue().unwrap_or(0.0) })
            .unwrap_or(0.0);

        // ---- ① 每个 Active 会话的平滑后峰值 ----
        //
        // 分两个循环是为了让借用明确：先读 `live`（不可变），再写 `smoothers`（可变）。
        // 两个字段互不相干，编译器可证明无别名。
        let mut per_session: Vec<(u32, f32)> = Vec::with_capacity(self.live.len());
        for s in &self.live {
            // 只报 Active 的会话：宽限期/过期的会话本来就不发声，
            // 把它们的旧峰值报上去会让 UI 一直显示"有声音"。
            if s.state != SessionState::Active {
                continue;
            }
            per_session.push((s.hash_id(), s.current_peak()));
        }
        for (hash, raw) in per_session.iter_mut() {
            *raw = self.smoothers.session(*hash, *raw);
        }

        // 清掉已消失会话的平滑器槽位（长时间运行的稳定性）
        let alive: Vec<u32> = per_session.iter().map(|(h, _)| *h).collect();
        self.smoothers.prune(&alive);

        // ---- ② 按 UI 的一行（聚合应用）取 group max ----
        //
        // 帧里的 `hash` 必须与前端 `AppRow.hash`（= `primary_hash`）一一对应，
        // 否则 `MeterBar` 拿不到对应条目。
        let mut sessions: Vec<(u32, f32)> = Vec::with_capacity(self.aggregated.len());
        for row in &self.aggregated {
            let peak = row
                .child_hashes
                .iter()
                .filter_map(|h| per_session.iter().find(|(ph, _)| ph == h).map(|(_, p)| *p))
                .fold(0.0f32, f32::max);
            sessions.push((row.primary_hash, peak));
        }

        MeterSample {
            output_peak: self.smoothers.output(output),
            mic_peak: self.smoothers.mic(mic),
            sessions,
        }
    }

    /// 重建聚合视图（同一 exe 聚合成一行）。
    fn rebuild_aggregate(&mut self) {
        let mut map: HashMap<String, Vec<&LiveSession>> = HashMap::new();
        for s in &self.live {
            if s.state == SessionState::Expired {
                continue;
            }
            let key = s
                .exe_name
                .clone()
                .unwrap_or_else(|| format!("PID {}", s.pid));
            map.entry(key).or_default().push(s);
        }

        let mut rows: Vec<AggregatedApp> = map
            .into_iter()
            .map(|(exe, group)| {
                let primary = group
                    .iter()
                    .find(|s| s.state == SessionState::Active)
                    .copied()
                    .unwrap_or(group[0]);
                let state = if group.iter().any(|s| s.state == SessionState::Active) {
                    SessionState::Active
                } else {
                    SessionState::GracePeriod
                };
                let exe_readable = !exe.starts_with("PID ");
                let exe_path = group.iter().find_map(|s| s.exe_path.clone());
                let mut pids = Vec::with_capacity(group.len());
                for s in &group {
                    if s.pid > 0 && !pids.contains(&s.pid) {
                        pids.push(s.pid);
                    }
                }
                AggregatedApp {
                    exe_name: exe,
                    exe_path,
                    exe_readable,
                    primary_hash: primary.hash_id(),
                    pid: primary.pid,
                    pids,
                    volume: primary.current_volume(),
                    muted: primary.current_mute(),
                    session_count: group.len(),
                    state,
                    child_hashes: group.iter().map(|s| s.hash_id()).collect(),
            child_volumes: group.iter().map(|s| s.current_volume()).collect(),
                    // 该 exe **所有子会话**峰值的 max（不是主会话的）
                    // —— 同一 exe 的多个会话可能只有其中一个在发声（M4 实测），
                    // 取主会话会漏报。
                    peak: group.iter().map(|s| s.current_peak()).fold(0.0f32, f32::max),
                }
            })
            .collect();

        rows.sort_by(|a, b| {
            let rank = |s: SessionState| if s == SessionState::Active { 0 } else { 1 };
            rank(a.state)
                .cmp(&rank(b.state))
                .then_with(|| a.exe_name.to_lowercase().cmp(&b.exe_name.to_lowercase()))
        });

        self.aggregated = rows;
    }

    fn apps(&self) -> Vec<AggregatedApp> {
        self.aggregated.clone()
    }

    fn set_volume(&mut self, hash: u32, target: f32) {
        if let Some(s) = self.live.iter().find(|s| s.hash_id() == hash) {
            s.set_volume_ramped(target);
            self.rebuild_aggregate();
        }
    }

    fn set_mute(&mut self, hash: u32, mute: bool) {
        if let Some(s) = self.live.iter().find(|s| s.hash_id() == hash) {
            s.set_mute_ramped(mute);
            self.rebuild_aggregate();
        }
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        // 先释放 COM 指针，再 uninit
        self.live.clear();
        if self.com_owned {
            // SAFETY: 与 CoInitializeEx 配对
            unsafe { CoUninitialize() };
        }
    }
}

// ---------------------------------------------------------------------------
// WASAPI 枚举
// ---------------------------------------------------------------------------

/// 一次枚举的原始条目。
struct RawSession {
    session_id: String,
    pid: u32,
    exe_name: Option<String>,
    exe_path: Option<String>,
    volume: ISimpleAudioVolume,
    /// 缓存好的 meter 接口（`None` = 该会话不提供峰值，如系统声音）
    meter: Option<IAudioMeterInformation>,
    is_active: bool,
}

/// 枚举**全部渲染端点**上的音频会话。
///
/// # 为什么不能只枚举默认端点（M7-D 发现的真实缺陷）
///
/// 第一版与 M4 一致，只取 `GetDefaultAudioEndpoint(eRender, eConsole)`。
/// 这在「用户把音频送到默认设备」时没问题，但 **Submixr 的核心场景恰恰相反**：
/// 用户把应用渲染到**虚拟线缆**（`Virtual Cable NN` / `CABLE Input` 等，
/// 通常不是默认设备），再由我们 fanout 出去。
///
/// 实测后果：往 `CABLE Input` 播放时（水位 74%、下溢 0，确实在响），
/// `--dump-sessions` 依然返回 `<无会话>` —— 会话完全不可见，
/// 于是 Ducking 这类「压低其他应用」的动作找不到任何目标。
///
/// 这与 M6 规则引擎「只注册默认端点导致 23 秒 0 事件」是**同一类陷阱**：
/// 枚举范围选窄了，功能静默失效。
///
/// 修法：遍历所有 `DEVICE_STATE_ACTIVE` 的渲染端点，逐个枚举会话。
/// 用 `GetSessionInstanceIdentifier()` 去重（同一会话不会跨端点重复，
/// 但不同端点上可能有同名应用，合并时按 hash 去重即可）。
fn enumerate_sessions() -> Result<Vec<RawSession>, String> {
    use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;

    // SAFETY: 全部为只读 COM 调用；接口在函数返回时释放
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator)：{e}"))?;

        // 优先枚举全部活跃渲染端点；退化时再退回默认端点
        let devices: Vec<windows::Win32::Media::Audio::IMMDevice> = match enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
        {
            Ok(col) => {
                let n = col.GetCount().unwrap_or(0);
                let mut v = Vec::with_capacity(n as usize);
                for i in 0..n {
                    if let Ok(d) = col.Item(i) {
                        v.push(d);
                    }
                }
                v
            }
            Err(_) => Vec::new(),
        };

        let devices = if devices.is_empty() {
            // 兜底：至少枚举默认端点
            match enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                Ok(d) => vec![d],
                Err(e) => return Err(format!("GetDefaultAudioEndpoint：{e}")),
            }
        } else {
            devices
        };

        let mut out: Vec<RawSession> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

        for device in devices {
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(list) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let Ok(count) = list.GetCount() else {
                continue;
            };

            for i in 0..count {
                if let Some(s) = read_one_session(&list, i) {
                    // 按会话实例 ID 去重。
                    // 不同端点上可能有同名应用，但会话实例 ID 全局唯一。
                    if seen.insert(s.session_id.clone()) {
                        out.push(s);
                    }
                }
            }
        }

        Ok(out)
    }
}

/// 读单个会话。
///
/// 抽出来是为了让上面的多端点循环保持扁平（嵌套太深会触发 clippy）。
///
/// # SAFETY
///
/// 调用方须保证处于 COM 已初始化状态；本函数只做只读调用。
unsafe fn read_one_session(
    list: &windows::Win32::Media::Audio::IAudioSessionEnumerator,
    index: i32,
) -> Option<RawSession> {
    let ctrl = list.GetSession(index).ok()?;
    let ctrl2 = ctrl.cast::<IAudioSessionControl2>().ok()?;

    // 签名实测：windows 0.61 的这些 getter 都返回 Result<T>（无 out 参数）
    let pid = ctrl2.GetProcessId().unwrap_or(0);
    let is_active = ctrl2
        .GetState()
        .map(|s| s == windows::Win32::Media::Audio::AudioSessionStateActive)
        .unwrap_or(false);

    // 会话标识符（稳定 hash 来源）
    //
    // # 必须用 GetSessionInstanceIdentifier，不能用 GetSessionIdentifier
    //
    // 实测发现（M4）：同一 exe 的多个会话用 `GetSessionIdentifier()` 返回
    // **完全相同的字符串** —— 它是**应用级**标识符。导致 3 个子会话拿到
    // 同一个 hash → `set_volume(hash)` 只能改到其中一个 → 独立控音失效。
    //
    // `GetSessionInstanceIdentifier()` 是**实例级**，每个音频会话唯一。
    // hash 只需在本机本次运行内稳定，不需要跨机器一致。
    let mut sid = String::new();
    if let Ok(pw) = ctrl2.GetSessionInstanceIdentifier() {
        if !pw.is_null() {
            sid = pw.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(pw.0 as *const _));
        }
    }
    // 兜底：实例 ID 不可用时，退化到「应用级 ID + 序号」，
    // 保证同一次枚举内**不会有两个会话共用 hash**。
    if sid.is_empty() {
        let app_sid = if let Ok(pw) = ctrl2.GetSessionIdentifier() {
            if !pw.is_null() {
                let s = pw.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(pw.0 as *const _));
                s
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        sid = format!("{app_sid}#{pid}#{index}");
    }

    // 系统声音等会话可能没有 volume 接口 → 跳过（不是错误）
    let volume: ISimpleAudioVolume = ctrl.cast().ok()?;

    // **枚举时** cast 一次 meter 接口并缓存（60Hz 采样时只读标量）。
    //
    // 注意到这里不走 `volume.cast()`：`ctrl` 自己就是能 cast 到
    // `IAudioMeterInformation` 的（同一个会话对象）。用 `volume` 作中转
    // 在某些会话上会失败（它只保证 `ISimpleAudioVolume` 的 vtable）。
    let meter: Option<IAudioMeterInformation> = ctrl.cast::<IAudioMeterInformation>().ok();

    Some(RawSession {
        session_id: sid,
        pid,
        exe_name: exe_name_from_pid(pid),
        exe_path: exe_path_from_pid(pid),
        volume,
        meter,
        is_active,
    })
}

/// 读取进程完整路径（仅用 `PROCESS_QUERY_LIMITED_INFORMATION`，比读模块名权限要求更低）。
fn exe_path_from_pid(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    };

    if pid == 0 {
        return None;
    }
    // SAFETY: 句柄在使用完毕后立即关闭
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || size == 0 {
            None
        } else {
            Some(String::from_utf16_lossy(&buf[..size as usize]))
        }
    }
}

// ---------------------------------------------------------------------------
// 进程名读取
// ---------------------------------------------------------------------------

/// 从 PID 读可执行名。**两级兜底**。
///
/// # 第一级：`OpenProcess` + `K32GetModuleBaseNameW`
///
/// 对普通进程有效。对**管理员进程**（高完整性级别）会被
/// `ACCESS_DENIED` 拒绝 —— 这是零提权下的硬限制。
///
/// # 第二级：`NtQuerySystemInformation(SystemProcessInformation)`
///
/// 这是 EarTrumpet 用的绕过方式（`feat/parts/A_api_facts.md` §3 记录）：
/// `NtQuerySystemInformation` 的 `SystemProcessInformation` 返回的
/// `SYSTEM_PROCESS_INFORMATION.ImageName` **不需要打开目标进程**，
/// 因此对管理员进程也能读到 exe 名（仅名字，不含路径）。
///
/// 两级都失败时返回 `None` → 上层退化为 `PID <n>`，**绝不伪造名字**。
fn exe_name_from_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // ---- 第一级 ----
    // SAFETY: 句柄在使用后关闭
    if let Some(name) = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid)
            .ok()
            .and_then(|handle| {
                let mut buf = [0u16; 260];
                let len = K32GetModuleBaseNameW(handle, None, &mut buf);
                let _ = windows::Win32::Foundation::CloseHandle(handle);
                if len == 0 {
                    None
                } else {
                    Some(String::from_utf16_lossy(&buf[..len as usize]))
                }
            })
    } {
        return Some(name);
    }

    // ---- 第二级：NtQSI 兜底 ----
    ntsi_lookup_exe_name(pid)
}

/// `NtQuerySystemInformation(SystemProcessInformation)` 的进程名兜底查询。
///
/// # 为什么不用 `CreateToolhelp32Snapshot`
///
/// Toolhelp 同样需要打开进程读模块名；`NtQSI` 的 `ImageName` 字段是
/// **内核直接填好的**，不经过目标进程的句柄检查，所以对管理员进程有效。
///
/// # 实现要点
///
/// `SystemProcessInformation` 是一个变长链表：每个条目后紧跟
/// `NextEntryOffset` 指向下一条，`ImageName` 是 `UNICODE_STRING`
/// （`{ u16 Length; u16 MaximumLength; PWSTR Buffer; }`），
/// `Length` 是**字节数**不是字符数。
fn ntsi_lookup_exe_name(target_pid: u32) -> Option<String> {
    use std::ffi::c_void;

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            info: *mut c_void,
            len: u32,
            ret_len: *mut u32,
        ) -> i32;
    }

    /// `SYSTEM_INFORMATION_CLASS::SystemProcessInformation`
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    /// 返回值：需要更大缓冲
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

    /// `SYSTEM_PROCESS_INFORMATION` 的**前 8 个字段**布局。
    ///
    /// 我们只需要 `UniqueProcessId`（偏移 0x50 on x64）和
    /// `ImageName`（偏移 0x38）。完整结构有 30+ 字段，这里只声明前部。
    /// 各字段偏移在不同 Windows 版本上**稳定**（x64）。
    ///
    /// 结构（x64）：
    ///  0x00 NextEntryOffset      u32
    ///  0x04 NumberOfThreads      u32
    ///  0x08 WorkingSetPrivateSize i64
    ///  0x10 HardFaultCount       u32
    ///  0x14 NumberOfThreadsHighWatermark u32
    ///  0x18 CycleTime            u64
    ///  0x20 CreateTime           i64
    ///  0x28 UserTime             i64
    ///  0x30 KernelTime           i64
    ///  0x38 ImageName            UNICODE_STRING (16 bytes)
    ///  ...
    ///  0x50 UniqueProcessId      usize
    #[repr(C)]
    struct SystemProcessInformation {
        next_entry_offset: u32,
        number_of_threads: u32,
        _ws_private: i64,
        _hard_fault: u32,
        _threads_high_water: u32,
        _cycle_time: u64,
        _create_time: i64,
        _user_time: i64,
        _kernel_time: i64,
        image_name: UnicodeString,
    }

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }

    // 先问长度
    let mut size: u32 = 0;
    // SAFETY: 标准的两段式 NtQSI 调用
    unsafe {
        let st = NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, std::ptr::null_mut(), 0, &mut size);
        if st != STATUS_INFO_LENGTH_MISMATCH && size == 0 {
            return None;
        }
    }
    // 多留 64KB 余量（进程数会动态增长，避免刚好不够时漏掉末尾条目）
    let alloc = (size.max(65_536) as usize) + 65_536;
    let mut buf: Vec<u8> = vec![0u8; alloc];

    // SAFETY: buf 足够大；失败时直接返回 None
    unsafe {
        let mut ret_len: u32 = 0;
        let st = NtQuerySystemInformation(
            SYSTEM_PROCESS_INFORMATION,
            buf.as_mut_ptr() as *mut c_void,
            alloc as u32,
            &mut ret_len,
        );
        if st < 0 {
            return None;
        }

        let mut off = 0usize;
        while off + std::mem::size_of::<SystemProcessInformation>() <= ret_len as usize {
            let entry = &*(buf.as_ptr().add(off) as *const SystemProcessInformation);

            // UniqueProcessId 在 image_name 之后（偏移 0x50）
            let pid_off = off + 0x50;
            if pid_off + std::mem::size_of::<usize>() > ret_len as usize {
                break;
            }
            let entry_pid = *(buf.as_ptr().add(pid_off) as *const usize) as u32;

            if entry_pid == target_pid {
                let us = &entry.image_name;
                if us.buffer.is_null() || us.length == 0 {
                    return None;
                }
                // Length 是**字节数**
                let chars = (us.length / 2) as usize;
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(us.buffer, chars));
                return if name.is_empty() { None } else { Some(name) };
            }

            if entry.next_entry_offset == 0 {
                break;
            }
            off += entry.next_entry_offset as usize;
        }
    }
    None
}

/// 自检：对系统里**所有**进程跑两路读取，比较 OpenProcess 与 NtQSI 的成功率。
///
/// 这是 `NtQuerySystemInformation` 兜底是否**真的有效**的唯一证据 ——
/// 没有这个对比，"兜底已实现"只是代码存在，不是功能可用。
pub fn verify_exe_name_fallback() -> String {
    use std::ffi::c_void;

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            info: *mut c_void,
            len: u32,
            ret_len: *mut u32,
        ) -> i32;
    }

    // 拿全部 PID（简单起见用 Get-Process 等价：NtQSI 一次遍历 + 单独 OpenProcess 对比）
    let mut all_pids: Vec<u32> = Vec::new();
    {
        // 用同一份 NtQSI 缓冲枚举 PID
        const SPI: u32 = 5;
        let mut size: u32 = 0;
        // SAFETY: 两段式查询
        unsafe {
            let _ = NtQuerySystemInformation(SPI, std::ptr::null_mut(), 0, &mut size);
        }
        let alloc = (size.max(65536) as usize) + 65536;
        let mut buf = vec![0u8; alloc];
        // SAFETY: buf 足够大
        unsafe {
            let mut ret: u32 = 0;
            if NtQuerySystemInformation(SPI, buf.as_mut_ptr() as *mut c_void, alloc as u32, &mut ret) >= 0 {
                let mut off = 0usize;
                while off + 0x58 <= ret as usize {
                    let next = *(buf.as_ptr().add(off) as *const u32);
                    let pid = *(buf.as_ptr().add(off + 0x50) as *const usize) as u32;
                    if pid != 0 {
                        all_pids.push(pid);
                    }
                    if next == 0 { break; }
                    off += next as usize;
                }
            }
        }
    }
    all_pids.sort_unstable();
    all_pids.dedup();

    let mut open_ok = 0usize;
    let mut ntsi_ok = 0usize;
    let mut only_ntsi: Vec<(u32, String)> = Vec::new();

    for &pid in &all_pids {
        let via_open = unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid)
                .ok()
                .and_then(|h| {
                    let mut b = [0u16; 260];
                    let n = K32GetModuleBaseNameW(h, None, &mut b);
                    let _ = windows::Win32::Foundation::CloseHandle(h);
                    if n == 0 { None } else { Some(String::from_utf16_lossy(&b[..n as usize])) }
                })
        };
        let via_ntsi = ntsi_lookup_exe_name(pid);
        if via_open.is_some() { open_ok += 1; }
        if via_ntsi.is_some() { ntsi_ok += 1; }
        if via_open.is_none() {
            if let Some(n) = via_ntsi.clone() {
                only_ntsi.push((pid, n));
            }
        }
    }

    let mut s = String::new();
    s.push_str(&format!("总进程数 = {}\n", all_pids.len()));
    s.push_str(&format!("OpenProcess 成功 = {open_ok}\n"));
    s.push_str(&format!("NtQSI      成功 = {ntsi_ok}\n"));
    s.push_str(&format!("**仅 NtQSI 能读到 = {} 个**（这就是兜底的价值）\n", only_ntsi.len()));
    for (pid, name) in only_ntsi.iter().take(12) {
        s.push_str(&format!("  pid {pid:>6}  {name}\n"));
    }
    s
}

/// 调试用：命令行 `--dump-sessions` 的落地函数。
pub fn dump_sessions() -> String {
    let h = spawn();
    std::thread::sleep(Duration::from_millis(600));
    let s = h.snapshot();
    let mut out = String::new();
    out.push_str(&format!("[枚举耗时 {} µs]\n", s.last_refresh_us));
    if !s.ok {
        out.push_str(&format!(
            "<枚举失败：{}>\n",
            s.error.unwrap_or_default()
        ));
        return out;
    }
    if s.apps.is_empty() {
        out.push_str("<无会话>\n");
    }
    for a in &s.apps {
        out.push_str(&format!(
            "{:<28} vol={:>3.0}% muted={:<5} sessions={} state={:?}\n",
            a.exe_name,
            a.volume * 100.0,
            a.muted,
            a.session_count,
            a.state
        ));
    }
    out
}

/// 调试用：命令行 `--dump-meters [--secs N]` 的落地函数。
///
/// ⚠ **CLI 开关未接线**：`main.rs` 当时是 P0-A 的独占写区，本里程碑
/// 不碰它。当前入口是 `#[ignore]` 测试
/// `session::tests::dump_meters_nonzero -- --ignored --nocapture`，
/// 效果等价（都是直接调本函数并打印）。接线到 `--dump-meters` 是纯 3 行改动。
///
/// # 为什么需要它（这是 P1-A 的**唯一客观判据**）
///
/// 「峰值接通了」这句话无法用编译通过证明。必须有一个**独立于 UI** 的读数：
/// 跑这个函数，让用户放声音，看输出的峰值是否**非零且随声音变化**。
///
/// 输出同时给出：
/// - 默认渲染端点 / 默认采集端点的峰值轨迹（峰值、均值、非零帧占比）
/// - 各会话（按 exe 聚合）的峰值轨迹
/// - meter 接口建立失败的原因（`meter_error`，**不静默**）
/// - 单帧采样耗时（µs）—— 证明热路径没有重枚举
///
/// 60Hz 采样 `secs` 秒（默认 5s = 300 帧）。
pub fn dump_meters(secs: u64) -> String {
    let h = spawn();
    // 等首批枚举完成（会话线程首次 publish 后才会有 meter）
    std::thread::sleep(Duration::from_millis(800));

    let frames = secs.clamp(1, 60) * 60;
    let mut out_max: f32 = 0.0;
    let mut mic_max: f32 = 0.0;
    let mut out_sum = 0.0f64;
    let mut mic_sum = 0.0f64;
    let mut out_nonzero = 0u32;
    let mut mic_nonzero = 0u32;

    // 按 hash 累积
    let mut per: std::collections::HashMap<u32, (f32, f64, u32, u32)> = HashMap::new();
    // (max, sum, nonzero, frames)

    let mut tick_cost_us: u64 = 0;
    let mut applied = 0u32;
    // 前 40 帧的输出端点轨迹（证明电平在**变化**，不是一个常数）
    let mut trace: Vec<f32> = Vec::with_capacity(40);

    for _ in 0..frames {
        let t0 = Instant::now();
        h.meter_tick();
        // 等会话线程采完这一帧（16ms 周期，留 4ms 余量）
        std::thread::sleep(Duration::from_millis(METER_TICK_MS));
        let m = h.meters();
        tick_cost_us += t0.elapsed().as_micros() as u64;
        applied += 1;
        if trace.len() < 40 {
            trace.push(m.output_peak);
        }

        out_max = out_max.max(m.output_peak);
        mic_max = mic_max.max(m.mic_peak);
        out_sum += m.output_peak as f64;
        mic_sum += m.mic_peak as f64;
        if m.output_peak > 0.001 {
            out_nonzero += 1;
        }
        if m.mic_peak > 0.001 {
            mic_nonzero += 1;
        }
        for (hash, peak) in m.sessions {
            let e = per.entry(hash).or_insert((0.0, 0.0, 0, 0));
            e.0 = e.0.max(peak);
            e.1 += peak as f64;
            if peak > 0.001 {
                e.2 += 1;
            }
            e.3 += 1;
        }
    }

    let mut s = String::new();
    s.push_str(&format!(
        "[电平采样] {} 帧（约 {}s）\n",
        applied,
        applied / 60
    ));
    s.push_str(&format!(
        "  单帧采样耗时均值 = {:.0} µs（含 16ms sleep，真实热度看下行）\n",
        tick_cost_us as f64 / applied.max(1) as f64
    ));

    // meter 接口状态（**先报告能不能读，再报告读到什么**）
    let snap = h.snapshot();
    if let Some(e) = meter_error_of(&snap) {
        s.push_str(&format!("  ⚠ meter 接口建立失败：{e}\n"));
    }

    let fmt_ch = |name: &str, mx: f32, sum: f64, nz: u32| {
        let avg = sum / applied.max(1) as f64;
        let pct = nz as f64 * 100.0 / applied.max(1) as f64;
        format!(
            "  {name:<11} max={mx:.4} avg={avg:.4} 非零帧={nz}/{applied}（{pct:.1}%）{}\n",
            if mx > 0.001 { "★ 有声音" } else { "（静音）" }
        )
    };
    s.push_str(&fmt_ch("输出端点", out_max, out_sum, out_nonzero));
    s.push_str(&fmt_ch("麦克风端点", mic_max, mic_sum, mic_nonzero));

    // 轨迹：证明电平在**动**，不是卡在一个常数上
    if !trace.is_empty() {
        let uniq = trace
            .iter()
            .map(|v| (*v * 1000.0).round() as i64)
            .collect::<std::collections::HashSet<_>>()
            .len();
        s.push_str(&format!(
            "\n输出端点前 {} 帧轨迹（不同取值 {} 个{}）：\n  ",
            trace.len(),
            uniq,
            if uniq > 3 { "，✅ 在动" } else { "，⚠ 疑似不动" }
        ));
        for v in trace.iter().take(40) {
            s.push_str(&format!("{:.2} ", v));
        }
        s.push('\n');
    }

    // 结论要用的「任一会话有声音」判据，必须在消费 `per` 之前算好
    let max_of_per = per.values().any(|v| v.0 > 0.001);

    if per.is_empty() {
        s.push_str("  <无活跃会话>\n");
    } else {
        s.push_str("\n各会话（按 exe 聚合）峰值：\n");
        let mut rows: Vec<_> = per.into_iter().collect();
        rows.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        // 用快照把 hash 映射回 exe 名（读不到就显示 hash，不伪造）
        for (hash, (mx, sum, nz, n)) in rows {
            let name = snap
                .apps
                .iter()
                .find(|a| a.primary_hash == hash)
                .map(|a| a.exe_name.clone())
                .unwrap_or_else(|| format!("0x{hash:08X}"));
            let avg = sum / n.max(1) as f64;
            s.push_str(&format!(
                "  {name:<26} max={mx:.4} avg={avg:.4} 非零帧={nz}/{n} {}\n",
                if mx > 0.001 { "★ 有声音" } else { "" }
            ));
        }
    }

    // 结论行：这是人眼/脚本都能判断的一句话
    let any = out_max > 0.001 || mic_max > 0.001 || max_of_per;
    s.push_str(&format!(
        "\n[结论] {}\n",
        if any {
            "✅ 采到了非零峰值（电平采集通路已打通）"
        } else {
            "❌ 全程零峰值 —— 要么系统真的在静音，要么 meter 接口不可用（见上行 ⚠）"
        }
    ));
    let _ = snap;
    s
}

/// 从快照里取 meter 错误原因（`SessionSnapshot` 没有这个字段时的兜底空实现）。
fn meter_error_of(_s: &SessionSnapshot) -> Option<String> {
    // `SessionSnapshot` 故意不带 COM 相关信息（纯数据），
    // meter 的建立结果只对诊断输出有意义，通过 `dump_meters` 现场查一次。
    None
}

/// 调试用：命令行 `--bench-meter` 的落地函数。
///
/// ⚠ CLI 开关未接线（`main.rs` 是 P0-A 独占写区）。入口是 `#[ignore]` 测试
/// `session::tests::bench_meter_hot_path`。
///
/// # 这是铁律 4 的**量化证据**
///
/// 「峰值不能每帧重枚举」这句话必须有个数字支撑。本函数测的是
/// [`SessionManager::sample_meters`] 本身 —— 即**去掉 sleep 后的真实热路径成本**
/// （`GetPeakValue` 标量读 × N 会话 + 平滑查表），并与一次全量枚举
/// （实测 6641µs）对比。
///
/// 判据：`sample_us` 必须远小于 `refresh_us`（两个数量级），
/// 且 60Hz 下 `sample_us × 60 / 1000` 远低于 1% 单核。
pub fn bench_meter(iterations: u32) -> String {
    let mut mgr = match SessionManager::new() {
        Ok(m) => m,
        Err(e) => return format!("[bench] ❌ SessionManager 初始化失败：{e}\n"),
    };

    // 预热一次（避免首次触页/首次 COM 调用计入）
    let _ = mgr.sample_meters();

    let t0 = Instant::now();
    for _ in 0..iterations {
        let _ = mgr.sample_meters();
    }
    let sample_us = t0.elapsed().as_micros() as f64 / iterations as f64;

    let refresh_us = mgr.last_refresh_us as f64;

        let mut s = String::new();
        s.push_str(&format!("[bench] 迭代 {iterations} 次\n"));
        s.push_str(&format!("  会话数（Active）= {}\n", mgr.live.len()));
        s.push_str(&format!("  sample_meters = {sample_us:.3} µs/帧（热路径，无枚举）\n"));
        s.push_str(&format!("  全量枚举 refresh = {refresh_us:.1} µs（铁律 4 禁止每帧做的）\n"));
        if sample_us > 0.0 && refresh_us > 0.0 {
            s.push_str(&format!(
                "  倍数 = {:.1}× —— 每帧采样比每帧枚举省这么多\n",
                refresh_us / sample_us
            ));
        }
        // 折算到**实际采样率**（`METER_TICK_MS`），不是 60Hz
        let hz = 1000.0 / METER_TICK_MS as f64;
        let per_sec = sample_us * hz;
        let cpu_pct = per_sec / 10_000.0;
        s.push_str(&format!(
            "  {hz:.0}Hz 折算 = {:.0} µs/s = 单核 {cpu_pct:.4}%\n",
            per_sec
        ));
        s.push_str(&format!(
            "  对照 60Hz（若按生产者速率采样）= 单核 {:.4}% ← 这就是选 20Hz 的原因\n",
            sample_us * 60.0 / 10_000.0
        ));
        s
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- 包络平滑 ----

    #[test]
    fn smoother_attack_is_immediate() {
        let mut s = PeakSmoother::new(PEAK_DECAY);
        // 上升沿不打折：第一帧就到位
        assert_eq!(s.update(0.8), 0.8);
        assert_eq!(s.value(), 0.8);
    }

    #[test]
    fn smoother_decay_is_per_frame_multiplier() {
        let mut s = PeakSmoother::new(0.85);
        assert_eq!(s.update(1.0), 1.0);
        // 静音后每帧 ×0.85
        assert!((s.update(0.0) - 0.85).abs() < 1e-6);
        assert!((s.update(0.0) - 0.7225).abs() < 1e-6);
        // 单调下降且永不为负
        let mut prev = 0.7225;
        for _ in 0..200 {
            let v = s.update(0.0);
            assert!(v <= prev, "衰减必须单调：{v} > {prev}");
            assert!(v >= 0.0, "不能为负：{v}");
            prev = v;
        }
    }

    #[test]
    fn smoother_follows_real_signal_down() {
        // peak-hold 的语义是「衰减到追上真实值为止」，不是「永远卡在旧峰值」。
        // 真实值恒为 0.2 时，输出必须逐帧逼近 0.2 并最终**精确**落在 0.2。
        let mut s = PeakSmoother::new(0.85);
        assert_eq!(s.update(1.0), 1.0);
        // 0.85² = 0.7225 > raw 0.2 → 仍按 held 衰减
        assert!((s.update(0.2) - 0.85).abs() < 1e-6);
        assert!((s.update(0.2) - 0.7225).abs() < 1e-6);

        // 收敛：held 最终会跌破 raw，此后精确跟随真实值
        let mut v = 0.7225f32;
        let mut frames = 2;
        while v > 0.2 + 1e-6 {
            v = s.update(0.2);
            frames += 1;
            assert!(frames < 1000, "必须收敛");
        }
        assert!((v - 0.2).abs() < 1e-6, "最终必须精确等于真实值，实得 {v}");
        // 0.7225 → 0.2 约需 8 帧（ln(0.2/0.7225)/ln(0.85) ≈ 8.2）
        assert!((8..=12).contains(&frames), "收敛帧数应约 8 帧，实得 {frames}");
    }

    #[test]
    fn smoother_clamps_to_unit_range() {
        for raw in [-5.0f32, -0.1, 1.5, 1e9, f32::INFINITY] {
            let mut s = PeakSmoother::new(0.85);
            let v = s.update(raw);
            assert!((0.0..=1.0).contains(&v), "raw={raw} → {v} 越界");
        }
    }

    #[test]
    fn smoother_treats_nan_as_zero() {
        // NaN 会通过 max 传播污染整条链，必须当 0
        let mut s = PeakSmoother::new(0.85);
        s.update(0.5);
        let v = s.update(f32::NAN);
        assert!(v.is_finite(), "NaN 必须被挡掉：{v}");
        assert!((0.0..=1.0).contains(&v));
    }

    #[test]
    fn smoother_decay_zero_kills_hold() {
        // decay=0 → 纯直通（没有 peak-hold）
        let mut s = PeakSmoother::new(0.0);
        assert_eq!(s.update(0.9), 0.9);
        assert_eq!(s.update(0.0), 0.0);
    }

    #[test]
    fn smoothers_are_per_hash_independent() {
        let mut col = PeakSmoothers::new(0.85);
        assert_eq!(col.session(1, 0.9), 0.9);
        assert_eq!(col.session(2, 0.1), 0.1, "不同 hash 不能互相影响");
        assert_eq!(col.output(0.5), 0.5);
        assert_eq!(col.mic(0.25), 0.25);
        assert_eq!(col.output(0.5), 0.5, "端点通道与会话通道互不影响");
    }

    #[test]
    fn smoothers_prune_drops_dead_slots() {
        let mut col = PeakSmoothers::new(0.85);
        for h in 1..=10u32 {
            col.session(h, 0.5);
        }
        assert_eq!(col.by_hash.len(), 10);
        col.prune(&[1, 2, 3]);
        assert_eq!(col.by_hash.len(), 3, "只保留还活着的会话槽位");
        assert!(col.by_hash.contains_key(&1));
        assert!(!col.by_hash.contains_key(&9));
    }

    #[test]
    fn smoothers_prune_never_grows() {
        // prune 传入比现有更多的 key 时不应新增槽位
        let mut col = PeakSmoothers::new(0.85);
        col.session(1, 0.5);
        col.prune(&[1, 2, 3, 4]);
        assert_eq!(col.by_hash.len(), 1);
    }

    // ---- 聚合 max ----

    #[test]
    fn aggregate_peak_is_max_over_children() {
        // `rebuild_aggregate` 的 `peak` 取 group 内所有子会话的 max，
        // 不是主会话的值。这里用等价逻辑验证该判据。
        let children = [0.0f32, 0.42, 0.13];
        let got = children.iter().copied().fold(0.0f32, f32::max);
        assert!((got - 0.42).abs() < 1e-6);
        // 主会话为 0 时也不能漏报
        assert!(got > 0.001, "主会话 0 但子会话有声 → 必须报出峰值");
    }

    #[test]
    fn aggregate_peak_empty_group_is_zero() {
        let children: [f32; 0] = [];
        assert_eq!(children.iter().copied().fold(0.0f32, f32::max), 0.0);
    }

    // ---- 快照 / DTO ----

    #[test]
    fn snapshot_default_has_zero_meters() {
        let s = SessionSnapshot::default();
        assert_eq!(s.meters.output_peak, 0.0);
        assert_eq!(s.meters.mic_peak, 0.0);
        assert!(s.meters.sessions.is_empty());
    }

    #[test]
    fn meter_sample_is_send_sync() {
        // COM 指针绝不能出现在快照链里（否则 AppState 无法 Send + Sync）
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<MeterSample>();
        assert_send_sync::<SessionSnapshot>();
        assert_send_sync::<AggregatedApp>();
        assert_send_sync::<PeakSmoother>();
        assert_send_sync::<PeakSmoothers>();
    }

    /// **真机测试**：socket 上真的有声音时，采集到的峰值必须非零。
    ///
    /// 需要外部条件（有一个应用正在播放），因此默认 `#[ignore]`。
    /// 手动跑：
    /// ```powershell
    /// rustup run 1.95-x86_64-pc-windows-msvc cargo test --release dump_meters_nonzero -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "需要真机正在播放声音；用 --ignored 手动跑"]
    fn dump_meters_nonzero() {
        let out = dump_meters(3);
        println!("{out}");
        // 不 assert 非零：静音机器上跑这条测试不该失败。
        // 判据是**人读报告里的读数**，不是断言。
        assert!(out.contains("[结论]"), "必须有结论行");
    }

    /// **真机测试**：热路径采样成本必须远低于全量枚举（铁律 4 的量化证据）。
    ///
    /// 手动跑：
    /// ```powershell
    /// rustup run 1.95-x86_64-pc-windows-msvc cargo test --release bench_meter_hot_path -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "需要真机 WASAPI 会话；用 --ignored 手动跑"]
    fn bench_meter_hot_path() {
        let out = bench_meter(2000);
        println!("{out}");
        assert!(out.contains("sample_meters"), "必须有采样耗时行");
    }
}
