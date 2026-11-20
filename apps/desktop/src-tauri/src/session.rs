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
use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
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

    /// 活跃应用数。
    pub fn active_count(&self) -> usize {
        self.snap.lock().unwrap().active_count()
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
        // 带超时的 recv：既能响应命令，又能按节奏自动刷新
        // 隐藏态用 1s 的 recv 超时（减少线程唤醒），可见态 250ms 保证跟手。
        let tick = if fast_poll { 250 } else { 1000 };
        let cmd = rx.recv_timeout(Duration::from_millis(tick));
        match cmd {
            Ok(SessionCmd::Refresh) => {
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr);
                last_auto = Instant::now();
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

// ---------------------------------------------------------------------------
// 会话管理器（COM 指针只存在于此，永不跨线程）
// ---------------------------------------------------------------------------

/// 活动会话（持有 COM 指针）。
struct LiveSession {
    session_id: String,
    pid: u32,
    exe_name: Option<String>,
    volume: ISimpleAudioVolume,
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
    fn current_peak(&self) -> f32 {
        // SAFETY: 只读标量
        unsafe {
            match self.volume.cast::<windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation>() {
                Ok(meter) => meter.GetPeakValue().unwrap_or(0.0),
                Err(_) => 0.0,
            }
        }
    }

    fn current_mute(&self) -> bool {
        // SAFETY: 只读标量
        unsafe { self.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false) }
    }

    /// 带 15ms 线性斜坡地设置音量（消除爆音）。
    fn set_volume_ramped(&self, target: f32) {
        let target = target.clamp(0.0, 1.0);
        let start = self.current_volume();
        if (target - start).abs() < 0.001 {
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
                volume: r.volume,
                state,
                last_active,
            });
        }

        self.live = live;
        self.rebuild_aggregate();
        Ok(())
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
                AggregatedApp {
                    exe_name: exe,
                    exe_readable,
                    primary_hash: primary.hash_id(),

                    pid: primary.pid,                    volume: primary.current_volume(),
                    muted: primary.current_mute(),
                    session_count: group.len(),
                    state,
                    child_hashes: group.iter().map(|s| s.hash_id()).collect(),
            child_volumes: group.iter().map(|s| s.current_volume()).collect(),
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
    volume: ISimpleAudioVolume,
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

    Some(RawSession {
        session_id: sid,
        pid,
        exe_name: exe_name_from_pid(pid),
        volume,
        is_active,
    })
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
