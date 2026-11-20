//! 零提权事件驱动规则引擎（PRD §6.1）
//!
//! # 为什么用事件而不是轮询
//!
//! M3 的会话枚举实测 **6641µs / 次**（`--dump-sessions` 实测）。若靠轮询检测
//! "应用开始发声"，2 秒一次就是每秒 3.3ms 的固定开销 —— 常驻红线 0.5% 单核
//! 根本撑不住。而 `IAudioSessionNotification` 是**回调驱动**的：
//! 应用一创建音频会话，系统主动通知，零轮询开销。
//!
//! # 为什么零提权
//!
//! `IAudioSessionManager2::RegisterSessionNotification` 只要求对**当前用户会话**
//! 的音频会话管理器有访问权，不需要管理员。这是 PRD 零提权定位的关键一环。
//!
//! # 铁律遵守
//!
//! - 回调在 **MTA 线程**上被调用（系统线程），不能阻塞：只做「塞进无锁队列」，
//!   真正的规则匹配在规则引擎线程做。
//! - 禁止在回调里调 WASAPI 枚举（6641µs 会把音频线程拖垮）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::{implement, Interface};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateInactive, IAudioSessionControl,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

/// 会话事件（跨线程传递的纯数据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// 应用创建了新音频会话（= 开始发声）
    Created { pid: u32, session_id: String },
    /// 会话变为活跃
    BecameActive { pid: u32, session_id: String },
    /// 会话变为非活跃
    BecameInactive { pid: u32, session_id: String },
    /// 会话过期（进程退出/音频流关闭）
    Expired { pid: u32, session_id: String },
}

impl SessionEvent {
    /// 该事件是否表示"应用开始发声"。
    pub fn is_playback_start(&self) -> bool {
        matches!(self, Self::Created { .. } | Self::BecameActive { .. })
    }

    /// 该事件是否表示"应用停止发声"。
    pub fn is_playback_stop(&self) -> bool {
        matches!(self, Self::BecameInactive { .. } | Self::Expired { .. })
    }

    /// 关联的 pid。
    pub fn pid(&self) -> u32 {
        match self {
            Self::Created { pid, .. }
            | Self::BecameActive { pid, .. }
            | Self::BecameInactive { pid, .. }
            | Self::Expired { pid, .. } => *pid,
        }
    }
}

// ===========================================================================
// COM 回调实现
// ===========================================================================

/// `IAudioSessionNotification` 的实现。
///
/// # 实现要点
///
/// - `#[implement]` 生成 COM 样板（QueryInterface/AddRef/Release）
/// - 内部只有一个 `Sender`（`Send + Sync`），因此整个对象可跨线程
/// - **回调必须极快**：只发一条消息就返回，绝不做枚举/IO
///
/// # 陷阱
///
/// 这个对象必须**保持存活**（不能 drop），否则系统回调时对象已释放 → 崩溃。
/// 调用方应把它存进 `Arc` 或让规则引擎线程持有。
#[implement(IAudioSessionNotification)]
pub struct SessionNotifier {
    tx: Sender<SessionEvent>,
}

impl SessionNotifier {
    /// 创建通知器，返回（通知器, 事件接收端）。
    ///
    /// 调用方必须让返回的通知器**保持存活**直到不再需要通知。
    pub fn new() -> (Self, Receiver<SessionEvent>) {
        let (tx, rx) = channel();
        (Self { tx }, rx)
    }
}

impl IAudioSessionNotification_Impl for SessionNotifier_Impl {
    fn OnSessionCreated(&self, newsession: windows::core::Ref<IAudioSessionControl>) -> windows::core::Result<()> {
        // 只做最小工作：取 pid + session_id，发消息，立刻返回
        if let Some(ctrl) = newsession.as_ref() {
            let session_id = ctrl_session_id(ctrl);

            let mut pid = ctrl
                .cast::<windows::Win32::Media::Audio::IAudioSessionControl2>()
                .ok()
                .and_then(|c| unsafe { c.GetProcessId() }.ok())
                .unwrap_or(0);

            // ★ `GetProcessId()` 在这个回调里**经常返回 0**
            //
            // 实测（M7 端到端演示）：`OnSessionCreated` 被调用时，
            // 会话对象尚未绑定进程，所有事件都是 `pid=0 exe=<读不到>`。
            // 后果：按 exe 名匹配的规则**永远不触发** ——
            // 引擎看着在跑（注册 15/15 端点、事件也收得到），但没有规则命中。
            //
            // 这是「静默失效」的又一例：有事件、无报错、就是不干活。
            // 而且它只在**真实产品路径**下暴露：M6 的验收工具用的是
            // 自己构造的事件（直接给定 pid），绕过了这个回调。
            //
            // 兜底：会话**实例 ID** 末尾带 pid（十六进制），
            // 格式实测为
            // `{0.0.0.00000000}.{guid}|\Device\...\app.exe%b{...}|1%b30816`
            //                                                    ^^^^^^ = 0x30816
            if pid == 0 {
                pid = pid_from_session_id(&session_id).unwrap_or(0);
            }

            // 发送失败（接收端已 drop）不算错误，直接忽略
            let _ = self.tx.send(SessionEvent::Created { pid, session_id });
        }
        Ok(())
    }
}

/// 从会话实例 ID 解析进程 PID。
///
/// # 格式（实测）
///
/// ```text
/// {0.0.0.00000000}.{3b00b85b-...}|\Device\HarddiskVolume8\...\app.exe%b{...}|1%b30816
///                                                                        ^^^^^^^
///                                                                        0x30816
/// ```
///
/// 规则：取最后一个 `%b` 之后的十六进制数字。
fn pid_from_session_id(session_id: &str) -> Option<u32> {
    let idx = session_id.rfind("%b")?;
    let hex: String = session_id[idx + 2..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if hex.is_empty() {
        return None;
    }
    // pid 4 以下是系统进程，不可能是音频会话的属主
    u32::from_str_radix(&hex, 16).ok().filter(|&p| p > 4)
}

/// 读会话实例 ID（失败返回空串）。
fn ctrl_session_id(ctrl: &IAudioSessionControl) -> String {
    match ctrl.cast::<windows::Win32::Media::Audio::IAudioSessionControl2>() {
        Ok(c2) => match unsafe { c2.GetSessionInstanceIdentifier() } {
            Ok(pw) if !pw.is_null() => {
                let s = unsafe { pw.to_string() }.unwrap_or_default();
                unsafe {
                    windows::Win32::System::Com::CoTaskMemFree(Some(pw.0 as *const _));
                }
                s
            }
            _ => String::new(),
        },
        Err(_) => String::new(),
    }
}

// ===========================================================================
// 逐会话事件回调（活跃/非活跃/过期）
// ===========================================================================

/// 单会话的 `IAudioSessionEvents` 回调。
///
/// # 为什么需要它
///
/// `IAudioSessionNotification` 只在**会话创建**时通知一次。
/// PRD 要求"进程退出后自动恢复原状态快照"，需要知道会话**何时结束** ——
/// 那要靠 `IAudioSessionEvents::OnSessionDisconnected` /
/// `OnStateChanged`。
#[implement(IAudioSessionEvents)]
pub struct SessionEvents {
    tx: Sender<SessionEvent>,
    pid: u32,
}

impl SessionEvents {
    /// 构造（内部用）。
    fn new(tx: Sender<SessionEvent>, pid: u32) -> Self {
        Self { tx, pid }
    }
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnStateChanged(&self, newstate: windows::Win32::Media::Audio::AudioSessionState) -> windows::core::Result<()> {
        let ev = if newstate == AudioSessionStateActive {
            SessionEvent::BecameActive {
                pid: self.pid,
                session_id: String::new(),
            }
        } else if newstate == AudioSessionStateInactive {
            SessionEvent::BecameInactive {
                pid: self.pid,
                session_id: String::new(),
            }
        } else {
            return Ok(());
        };
        let _ = self.tx.send(ev);
        Ok(())
    }

    // 其余回调（音量/静音/图标/显示名）对规则引擎无用，保持默认空实现
    fn OnDisplayNameChanged(&self, _n: &windows::core::PCWSTR, _c: *const windows::core::GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _p: &windows::core::PCWSTR, _c: *const windows::core::GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _v: f32, _m: windows::core::BOOL, _c: *const windows::core::GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _n: u32, _v: *const f32, _c: u32, _g: *const windows::core::GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _g: *const windows::core::GUID, _c: *const windows::core::GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnSessionDisconnected(
        &self,
        _reason: windows::Win32::Media::Audio::AudioSessionDisconnectReason,
    ) -> windows::core::Result<()> {
        let _ = self.tx.send(SessionEvent::Expired {
            pid: self.pid,
            session_id: String::new(),
        });
        Ok(())
    }
}

// ===========================================================================
// 规则定义
// ===========================================================================

/// 规则动作（PRD §6.1）。
#[derive(Debug, Clone, PartialEq)]
pub enum RuleAction {
    /// 切换默认输出设备到指定端点
    SwitchDevice { endpoint_id: String },
    /// 对某应用做定向路由（`IAudioPolicyConfigFactory`）
    RouteApp { pid: u32, endpoint_id: String },
    /// 背景音量闪避：把其他会话压低到指定音量
    Duck { target_volume: f32 },
    /// 加载配方（按 ID）
    LoadProfile { profile_id: String },
}

/// 一条规则。
#[derive(Debug, Clone)]
pub struct Rule {
    /// 规则名（UI 展示）
    pub name: String,
    /// 匹配的 exe 名（小写，含 `.exe`）。`None` = 匹配任意应用。
    pub match_exe: Option<String>,
    /// 触发时机
    pub trigger: RuleTrigger,
    /// 要执行的动作
    pub actions: Vec<RuleAction>,
    /// 是否启用
    pub enabled: bool,
}

/// 触发时机。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleTrigger {
    /// 应用开始发声时
    PlaybackStart,
    /// 应用停止发声时
    PlaybackStop,
}

/// 规则匹配结果。
#[derive(Debug, Clone, PartialEq)]
pub struct RuleMatch {
    /// 命中的规则名
    pub rule_name: String,
    /// 要执行的动作
    pub actions: Vec<RuleAction>,
    /// 触发它的 pid
    pub pid: u32,
}

/// 规则引擎（纯逻辑，无 COM，可单测）。
#[derive(Debug, Default)]
pub struct RuleEngine {
    rules: Vec<Rule>,
}

impl RuleEngine {
    /// 空引擎。
    pub fn new() -> Self {
        Self::default()
    }

    /// 加一条规则。
    pub fn add_rule(&mut self, rule: Rule) {
        self.rules.push(rule);
    }

    /// 规则数量。
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// 根据事件匹配规则。
    ///
    /// # 匹配逻辑
    ///
    /// 1. 跳过未启用的规则
    /// 2. 触发时机必须一致（PlaybackStart / PlaybackStop）
    /// 3. `match_exe` 为 `None` 时匹配任意应用；否则要求 exe 名（忽略大小写）相等
    ///
    /// `exe_name` 由调用方提供（会话事件本身只带 pid，exe 名要另一路查）。
    pub fn match_event(
        &self,
        event: &SessionEvent,
        exe_name: Option<&str>,
    ) -> Vec<RuleMatch> {
        let trigger = if event.is_playback_start() {
            RuleTrigger::PlaybackStart
        } else if event.is_playback_stop() {
            RuleTrigger::PlaybackStop
        } else {
            return Vec::new();
        };

        let pid = event.pid();
        let exe_lower = exe_name.map(|s| s.to_ascii_lowercase());

        self.rules
            .iter()
            .filter(|r| r.enabled)
            .filter(|r| r.trigger == trigger)
            .filter(|r| match (&r.match_exe, &exe_lower) {
                (None, _) => true,
                (Some(want), Some(got)) => want.eq_ignore_ascii_case(got),
                // 规则指定了 exe 但读不到（管理员进程）→ 不匹配，**不猜测**
                (Some(_), None) => false,
            })
            .map(|r| RuleMatch {
                rule_name: r.name.clone(),
                actions: r.actions.clone(),
                pid,
            })
            .collect()
    }
}

// ===========================================================================
// 状态快照（用于"进程退出后恢复"）
// ===========================================================================

/// 进入规则时保存的状态快照。
///
/// PRD §6.1：「进程退出后自动恢复原状态快照」。
#[derive(Debug, Clone)]
pub struct StateSnapshot {
    /// 应用 pid
    pub pid: u32,
    /// 进入前的默认设备 ID
    pub previous_device: Option<String>,
    /// 进入前的各会话音量（hash → volume）
    pub previous_volumes: Vec<(u32, f32)>,
    /// 快照创建时间（用于 15s 宽限等策略）
    pub created: Instant,
}

impl StateSnapshot {
    /// 新快照。
    pub fn new(pid: u32, previous_device: Option<String>, previous_volumes: Vec<(u32, f32)>) -> Self {
        Self {
            pid,
            previous_device,
            previous_volumes,
            created: Instant::now(),
        }
    }

    /// 快照年龄。
    pub fn age(&self) -> Duration {
        self.created.elapsed()
    }
}

/// 快照栈：按 pid 保存，退出时恢复。
#[derive(Debug, Default)]
pub struct SnapshotStore {
    snapshots: Vec<StateSnapshot>,
    /// 累计恢复次数（遥测）
    restores: Arc<AtomicU64>,
}

use std::sync::Arc;

impl SnapshotStore {
    /// 空栈。
    pub fn new() -> Self {
        Self::default()
    }

    /// 压入快照（同一 pid 只保留最新一条）。
    pub fn push(&mut self, snap: StateSnapshot) {
        self.snapshots.retain(|s| s.pid != snap.pid);
        self.snapshots.push(snap);
    }

    /// 取出并移除某 pid 的快照。
    pub fn take(&mut self, pid: u32) -> Option<StateSnapshot> {
        let idx = self.snapshots.iter().position(|s| s.pid == pid)?;
        let s = self.snapshots.remove(idx);
        self.restores.fetch_add(1, Ordering::Relaxed);
        Some(s)
    }

    /// 当前快照数。
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    /// 累计恢复次数。
    pub fn restore_count(&self) -> u64 {
        self.restores.load(Ordering::Relaxed)
    }
}

// ===========================================================================
// 注册（真机 COM 部分）
// ===========================================================================

/// 注册结果。
pub struct Registration {
    /// 事件接收端
    pub rx: Receiver<SessionEvent>,
    /// 通知器（**必须保持存活**，否则回调崩）
    _notifier: windows::core::IUnknown,
    /// 会话管理器（保持引用计数）。**全部渲染端点的**，不止默认那个。
    _managers: Vec<IAudioSessionManager2>,
}

/// 向系统注册会话通知。
///
/// # 必须在**有 COM 的线程**上调用并保持该线程存活
///
/// COM 指针不是 `Send`，本函数返回的对象只能在创建它的线程使用。
/// 设计上由专属线程持有。
///
/// # ★ PRD 铁律 16：必须注册**全部**活跃渲染端点
///
/// `RegisterSessionNotification` 只对**该端点上的会话**触发。
/// 第一版只注册默认设备（`GetDefaultAudioEndpoint`），实测 **23 秒 0 事件** ——
/// 因为用户把音频送到虚拟线缆（非默认设备）时，通知根本不来。
///
/// 这是铁律 16 的**第一次**触发案例（M6）；第二次是会话枚举（M7-D）。
pub fn register_notifications() -> Result<Registration, String> {
    use windows::Win32::Media::Audio::{eRender, IMMDeviceCollection, DEVICE_STATE_ACTIVE};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&windows::Win32::Media::Audio::MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator): 0x{:08X}", e.code().0 as u32))?;

        // 枚举全部活跃渲染端点
        let collection: IMMDeviceCollection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints: 0x{:08X}", e.code().0 as u32))?;
        let count = collection
            .GetCount()
            .map_err(|e| format!("GetCount: 0x{:08X}", e.code().0 as u32))?;

        let (notifier, rx) = SessionNotifier::new();
        // `#[implement]` 宏为 SessionNotifier_Impl 生成 From<SessionNotifier> for IUnknown，
        // 因此先转 IUnknown 再 cast 到目标接口。
        let unknown: windows::core::IUnknown = notifier.into();
        let notify: IAudioSessionNotification = unknown
            .cast()
            .map_err(|e| format!("cast(IAudioSessionNotification): 0x{:08X}", e.code().0 as u32))?;

        let mut managers = Vec::new();
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            if manager.RegisterSessionNotification(&notify).is_err() {
                continue;
            }
            // 枚举一次，强制创建已有会话对象（某些情况下不枚举就不来通知）
            if let Ok(sessions) = manager.GetSessionEnumerator() {
                if let Ok(n) = sessions.GetCount() {
                    for k in 0..n {
                        let _ = sessions.GetSession(k);
                    }
                }
            }
            managers.push(manager);
        }

        if managers.is_empty() {
            return Err("所有渲染端点都注册失败（权限不足或音频服务未运行）".into());
        }

        eprintln!("[rules] 已注册 {}/{} 个渲染端点", managers.len(), count);

        Ok(Registration {
            rx,
            _notifier: unknown,
            _managers: managers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- 从会话实例 ID 解析 pid（M7 端到端演示发现的缺陷）----

    #[test]
    fn pid_from_session_id_real_format() {
        // M6 实测的真实格式
        let sid = "{0.0.0.00000000}.{3b00b85b-8384-4b1b-beeb-edd0d36d453f}|\\
                   \\Device\\HarddiskVolume8\\Submixr\\target\\release\\submixr-fanout-demo.exe%b{00000000-0000-0000-0000-000000000000}|1%b30816";
        let sid = sid.replace("\\\n", "").replace("                   ", "");
        let pid = pid_from_session_id(&sid);
        assert_eq!(pid, Some(0x30816), "应解析出 0x30816，实际 {pid:?}");
    }

    #[test]
    fn pid_from_session_id_handles_absent_pid() {
        assert_eq!(pid_from_session_id("no-pid-marker-here"), None);
        assert_eq!(pid_from_session_id(""), None);
        assert_eq!(pid_from_session_id("trailing%b"), None);
    }

    #[test]
    fn pid_from_session_id_rejects_system_pids() {
        // 0x1 / 0x4 是系统进程，不该被当会话属主
        assert_eq!(pid_from_session_id("x%b1"), None);
        assert_eq!(pid_from_session_id("x%b4"), None);
        assert_eq!(pid_from_session_id("x%b100"), Some(0x100));
    }

    fn rule(name: &str, exe: Option<&str>, trigger: RuleTrigger) -> Rule {
        Rule {
            name: name.into(),
            match_exe: exe.map(|s| s.to_ascii_lowercase()),
            trigger,
            actions: vec![RuleAction::Duck { target_volume: 0.3 }],
            enabled: true,
        }
    }

    #[test]
    fn matches_exe_case_insensitively() {
        let mut e = RuleEngine::new();
        e.add_rule(rule("game", Some("game.exe"), RuleTrigger::PlaybackStart));
        let ev = SessionEvent::Created {
            pid: 100,
            session_id: "s".into(),
        };
        let m = e.match_event(&ev, Some("GAME.EXE"));
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].pid, 100);
    }

    #[test]
    fn wildcard_matches_any() {
        let mut e = RuleEngine::new();
        e.add_rule(rule("all", None, RuleTrigger::PlaybackStart));
        let ev = SessionEvent::Created {
            pid: 7,
            session_id: "s".into(),
        };
        assert_eq!(e.match_event(&ev, Some("anything.exe")).len(), 1);
        // exe 读不到时，通配规则仍应匹配
        assert_eq!(e.match_event(&ev, None).len(), 1);
    }

    #[test]
    fn no_guess_when_exe_unreadable() {
        // 规则限定了 exe，但读不到 exe 名 → **不匹配**（不猜测）
        let mut e = RuleEngine::new();
        e.add_rule(rule("spotify", Some("spotify.exe"), RuleTrigger::PlaybackStart));
        let ev = SessionEvent::Created {
            pid: 9,
            session_id: "s".into(),
        };
        assert!(e.match_event(&ev, None).is_empty(), "读不到 exe 名时不得猜测匹配");
    }

    #[test]
    fn disabled_rule_never_matches() {
        let mut e = RuleEngine::new();
        let mut r = rule("x", None, RuleTrigger::PlaybackStart);
        r.enabled = false;
        e.add_rule(r);
        let ev = SessionEvent::Created {
            pid: 1,
            session_id: "s".into(),
        };
        assert!(e.match_event(&ev, Some("a.exe")).is_empty());
    }

    #[test]
    fn trigger_direction_must_match() {
        let mut e = RuleEngine::new();
        e.add_rule(rule("start", None, RuleTrigger::PlaybackStart));
        let stop = SessionEvent::BecameInactive {
            pid: 5,
            session_id: "s".into(),
        };
        assert!(e.match_event(&stop, Some("a.exe")).is_empty(), "停止事件不应命中开始规则");

        let start = SessionEvent::BecameActive {
            pid: 5,
            session_id: "s".into(),
        };
        assert_eq!(e.match_event(&start, Some("a.exe")).len(), 1);
    }

    #[test]
    fn snapshot_store_replaces_same_pid() {
        let mut s = SnapshotStore::new();
        s.push(StateSnapshot::new(1, Some("A".into()), vec![]));
        s.push(StateSnapshot::new(1, Some("B".into()), vec![]));
        assert_eq!(s.len(), 1, "同一 pid 只保留最新快照");
        let got = s.take(1).unwrap();
        assert_eq!(got.previous_device.as_deref(), Some("B"));
        assert!(s.is_empty());
    }

    #[test]
    fn snapshot_take_missing_pid_returns_none() {
        let mut s = SnapshotStore::new();
        assert!(s.take(999).is_none(), "不存在的 pid 不得伪造快照");
        assert_eq!(s.restore_count(), 0, "未成功恢复不应计数");
    }

    #[test]
    fn event_classification() {
        let created = SessionEvent::Created { pid: 1, session_id: "a".into() };
        let expired = SessionEvent::Expired { pid: 1, session_id: "a".into() };
        assert!(created.is_playback_start());
        assert!(!created.is_playback_stop());
        assert!(expired.is_playback_stop());
        assert!(!expired.is_playback_start());
    }
}
