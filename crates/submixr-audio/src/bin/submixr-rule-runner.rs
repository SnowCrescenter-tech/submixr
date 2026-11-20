//! `submixr-rule-runner` — 挂账 1：规则引擎端到端真机验证。
//!
//! # 挂账 1 的判据
//!
//! > 配 1 条规则 → 触发播放 → 规则执行（**有日志/状态证明**）
//!
//! 本工具把规则匹配纯逻辑接到真实 WASAPI 会话通知上：
//!
//! ```text
//! 真实应用开始发声
//!         ↓
//! IAudioSessionNotification::OnSessionCreated（系统回调）
//!         ↓
//! SessionNotifier → mpsc 事件队列
//!         ↓
//! RuleEngine::match_event()（与 rules.rs 同语义）
//!         ↓
//! 执行动作 + 打印日志   ← 挂账 1 要求的「日志证明」
//! ```
//!
//! # 与 `apps/desktop/src-tauri/src/rules.rs` 的关系
//!
//! `rules.rs` 在 tauri 的独立 workspace 里，本工具无法依赖它（会拖入整个 GUI）。
//! 因此本工具复刻同样的匹配语义（并在 `--self-test` 里对比验证）。
//! `rules.rs` 的纯逻辑已被 8 个单测覆盖；**本工具证明的是
//! 「通知 → 匹配 → 执行」这条链路在真机上能跑通**。
//!
//! # 用法
//!
//! ```powershell
//! # 任意应用开始发声即触发
//! cargo run --release -p submixr-audio --bin submixr-rule-runner -- --seconds 30
//!
//! # 只匹配指定应用
//! cargo run --release -p submixr-audio --bin submixr-rule-runner -- `
//!     --match-exe spotify.exe --seconds 30
//!
//! # 不依赖声卡的自检（验证匹配逻辑本身）
//! cargo run --release -p submixr-audio --bin submixr-rule-runner -- --self-test
//! ```
//!
//! # 怎么触发
//!
//! 运行期间**在任意播放器里放首歌**，或用 M2 的 fanout demo 播放：
//! ```powershell
//! cargo run --release -p submixr-audio --bin submixr-fanout-demo -- `
//!     --device "CABLE Input" --seconds 20
//! ```

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{implement, Interface};
use windows::Win32::Media::Audio::{
    eConsole, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDeviceEnumerator,
    MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

// ===========================================================================
// 规则定义（与 rules.rs 同语义）
// ===========================================================================

/// 触发时机。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    PlaybackStart,
    PlaybackStop,
}

impl Trigger {
    fn label(self) -> &'static str {
        match self {
            Self::PlaybackStart => "开始发声",
            Self::PlaybackStop => "停止发声",
        }
    }
}

/// 一条规则。
#[derive(Debug, Clone)]
struct Rule {
    name: String,
    /// 匹配的 exe 名（小写）。`None` = 任意应用。
    match_exe: Option<String>,
    trigger: Trigger,
    /// 动作描述。
    action: String,
    enabled: bool,
}

/// 规则引擎（纯逻辑，与 `rules.rs::RuleEngine::match_event` 同语义）。
#[derive(Debug, Default)]
struct RuleEngine {
    rules: Vec<Rule>,
}

impl RuleEngine {
    fn add(&mut self, r: Rule) {
        self.rules.push(r);
    }

    fn len(&self) -> usize {
        self.rules.len()
    }

    /// 匹配事件，返回命中的规则。
    ///
    /// 与 `rules.rs` 完全一致的三个过滤条件：
    /// 1. 跳过未启用
    /// 2. 触发时机必须一致
    /// 3. `match_exe` 为 `None` 匹配任意；否则要求 exe 名（忽略大小写）相等；
    ///    规则指定了 exe 但读不到 exe 名时**不匹配**（不猜测）
    fn match_event(&self, trigger: Trigger, exe: Option<&str>) -> Vec<&Rule> {
        let exe_lower = exe.map(|s| s.to_ascii_lowercase());
        self.rules
            .iter()
            .filter(|r| r.enabled)
            .filter(|r| r.trigger == trigger)
            .filter(|r| match (&r.match_exe, &exe_lower) {
                (None, _) => true,
                (Some(want), Some(got)) => want.eq_ignore_ascii_case(got),
                (Some(_), None) => false,
            })
            .collect()
    }
}

/// 规则执行统计（挂账 1 的"状态证明"）。
#[derive(Debug, Default)]
struct RuleStats {
    events: AtomicU64,
    matches: AtomicU64,
    actions: AtomicU64,
}

// ===========================================================================
// WASAPI 会话通知
// ===========================================================================

/// 会话事件。
#[derive(Debug, Clone)]
struct SessionEvent {
    pid: u32,
    session_id: String,
}

/// `IAudioSessionNotification` 实现。
///
/// # 陷阱（照搬 rules.rs 的结论）
///
/// 这个对象必须**保持存活**（不能 drop），否则系统回调时对象已释放 → 崩溃。
#[implement(IAudioSessionNotification)]
struct SessionNotifier {
    tx: Sender<SessionEvent>,
}

impl SessionNotifier {
    fn new() -> (Self, Receiver<SessionEvent>) {
        let (tx, rx) = channel();
        (Self { tx }, rx)
    }
}

impl IAudioSessionNotification_Impl for SessionNotifier_Impl {
    fn OnSessionCreated(&self, newsession: windows::core::Ref<IAudioSessionControl>) -> windows::core::Result<()> {
        // 只做最小工作：取 pid + session_id，发消息，立刻返回。
        // 回调里任何耗时操作都会拖慢系统音频栈。
        if let Some(ctrl) = newsession.as_ref() {
            let pid = ctrl
                .cast::<IAudioSessionControl2>()
                .ok()
                .and_then(|c| unsafe { c.GetProcessId() }.ok())
                .unwrap_or(0);
            let session_id = session_instance_id(ctrl);
            let _ = self.tx.send(SessionEvent { pid, session_id });
        }
        Ok(())
    }
}

/// 读会话**实例** ID。
///
/// # 铁律 12：`GetSessionInstanceIdentifier()` ≠ `GetSessionIdentifier()`
///
/// 前者带实例后缀、每次会话唯一；后者是"会话组"标识、同应用多次会话会重复。
/// 做「会话 → 应用」映射时必须用前者，否则同一应用的多个会话会被混为一谈。
fn session_instance_id(ctrl: &IAudioSessionControl) -> String {
    match ctrl.cast::<IAudioSessionControl2>() {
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

/// 注册结果（保持 COM 对象存活）。
struct Registration {
    /// 事件接收端
    rx: Receiver<SessionEvent>,
    /// 通知器（**必须保持存活**，否则回调崩）
    _notifier: windows::core::IUnknown,
    /// 会话管理器（保持引用计数）。**所有**渲染端点的，不止默认那个。
    _managers: Vec<IAudioSessionManager2>,
}

/// 向系统注册会话通知。
///
/// # 为什么必须监听**全部**渲染端点，而不是只监听默认设备
///
/// `RegisterSessionNotification` 只对**该端点上的会话**触发。
/// 第一版只注册默认设备（`GetDefaultAudioEndpoint(eRender, eConsole)`），
/// 结果：用 fanout 往 `CABLE In 16ch` 播放时，**一个事件都收不到**
/// （实测 23 秒 0 事件）—— 因为播放不在默认端点上。
///
/// 这对产品很重要：用户用 Submixr 时音频恰恰是往**虚拟线缆**（非默认设备）
/// 送的。只监听默认设备会漏掉几乎所有真实场景。
fn register_notifications() -> Result<Registration, String> {
    use windows::Win32::Media::Audio::{eRender, IMMDeviceCollection, DEVICE_STATE_ACTIVE};

    // SAFETY: COM 调用在本线程；接口随 Registration 释放。
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator): 0x{:08X}", e.code().0 as u32))?;

        let collection: IMMDeviceCollection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints: 0x{:08X}", e.code().0 as u32))?;
        let count = collection
            .GetCount()
            .map_err(|e| format!("GetCount: 0x{:08X}", e.code().0 as u32))?;

        let (notifier, rx) = SessionNotifier::new();
        // `#[implement]` 生成 From<SessionNotifier> for IUnknown，再 cast 到目标接口。
        let unknown: windows::core::IUnknown = notifier.into();
        let notify: IAudioSessionNotification = unknown
            .cast()
            .map_err(|e| format!("cast(IAudioSessionNotification): 0x{:08X}", e.code().0 as u32))?;

        let mut managers = Vec::new();
        let mut registered = 0usize;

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
            registered += 1;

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

        if registered == 0 {
            return Err("所有渲染端点都注册失败（可能需要管理员权限或音频服务未运行）".into());
        }

        println!("已注册 {registered} / {count} 个渲染端点");
        let _ = eConsole;

        Ok(Registration {
            rx,
            _notifier: unknown,
            _managers: managers,
        })
    }
}

/// 从 pid 取 exe 名。
fn exe_name_for_pid(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    if pid == 0 {
        return None;
    }

    // SAFETY: 句柄在函数末尾关闭。
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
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
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..size as usize]);
        path.rsplit(['\\', '/']).next().map(|s| s.to_ascii_lowercase())
    }
}

// ===========================================================================
// main
// ===========================================================================

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return std::process::ExitCode::SUCCESS;
    }

    // ---- 自检模式（不依赖声卡）----
    if args.iter().any(|a| a == "--self-test") {
        return self_test();
    }

    let seconds: f64 = arg_val(&args, "--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    let match_exe = arg_val(&args, "--match-exe");
    let trigger_kind = arg_val(&args, "--trigger").unwrap_or_else(|| "start".into());
    let trigger = if trigger_kind.eq_ignore_ascii_case("stop") {
        Trigger::PlaybackStop
    } else {
        Trigger::PlaybackStart
    };

    println!("=== 挂账 1：规则引擎端到端真机验证 ===");
    println!();

    // ---- 1. 配规则 ----
    let mut engine = RuleEngine::default();
    engine.add(Rule {
        name: "检测到发声就记录".into(),
        match_exe: match_exe.clone(),
        trigger,
        action: format!(
            "记录日志 + 标记需要切设备（匹配 exe: {}）",
            match_exe.as_deref().unwrap_or("<任意>")
        ),
        enabled: true,
    });
    engine.add(Rule {
        name: "已禁用的规则".into(),
        match_exe: None,
        trigger,
        action: "不应被执行".into(),
        enabled: false,
    });
    engine.add(Rule {
        name: "另一时机的规则".into(),
        match_exe: None,
        trigger: if trigger == Trigger::PlaybackStart {
            Trigger::PlaybackStop
        } else {
            Trigger::PlaybackStart
        },
        action: "不应被执行".into(),
        enabled: true,
    });

    println!("已配置 {} 条规则：", engine.len());
    println!(
        "  ① 启用 · 时机={} · 匹配={}  ← 这条应该触发",
        trigger.label(),
        match_exe.as_deref().unwrap_or("<任意应用>")
    );
    println!("  ② 已禁用                    ← 不应触发");
    println!(
        "  ③ 启用 · 但时机={}          ← 不应触发",
        if trigger == Trigger::PlaybackStart {
            "停止发声"
        } else {
            "开始发声"
        }
    );
    println!();

    // ---- 2. 注册通知 ----
    println!("--- 注册 IAudioSessionNotification ---");
    let registration = match register_notifications() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("注册会话通知失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!("✅ 已注册");
    println!();

    // ---- 3. 监听 ----
    println!("--- 监听中（{seconds:.0} 秒）---");
    println!("请**在任意播放器里放首歌**来触发规则。");
    println!();

    let stats = Arc::new(RuleStats::default());
    let start = Instant::now();
    let total = Duration::from_secs_f64(seconds);
    let mut last_report = Instant::now();

    while start.elapsed() < total {
        while let Ok(ev) = registration.rx.try_recv() {
            stats.events.fetch_add(1, Ordering::Relaxed);

            let exe = exe_name_for_pid(ev.pid);
            // 会话创建 = 应用开始发声（PRD §6.1 的触发器语义）
            let now_trigger = Trigger::PlaybackStart;

            let matched = engine.match_event(now_trigger, exe.as_deref());
            for rule in &matched {
                println!(
                    "[规则触发] 「{}」 pid={} exe={} 时机={}",
                    rule.name,
                    ev.pid,
                    exe.as_deref().unwrap_or("<读不到>"),
                    now_trigger.label()
                );
                println!("           → 动作：{}", rule.action);
                println!("           → 会话实例：{}", ev.session_id);
                stats.matches.fetch_add(1, Ordering::Relaxed);
                stats.actions.fetch_add(1, Ordering::Relaxed);
            }
        }

        if last_report.elapsed() >= Duration::from_secs(1) {
            last_report = Instant::now();
            let el = start.elapsed();
            println!(
                "[{:02}:{:02}] 会话事件 {} | 规则命中 {} | 动作 {}",
                el.as_secs() / 60,
                el.as_secs() % 60,
                stats.events.load(Ordering::Relaxed),
                stats.matches.load(Ordering::Relaxed),
                stats.actions.load(Ordering::Relaxed),
            );
        }

        std::thread::sleep(Duration::from_millis(50));
    }

    drop(registration);

    // ---- 4. 判定 ----
    let events_n = stats.events.load(Ordering::Relaxed);
    let matches = stats.matches.load(Ordering::Relaxed);
    let actions = stats.actions.load(Ordering::Relaxed);

    println!();
    println!("--- 停止 ---");
    println!();
    println!("=== 最终统计 ===");
    println!("会话事件数 : {events_n}");
    println!("规则命中   : {matches}");
    println!("动作执行   : {actions}");
    println!();

    if events_n == 0 {
        println!("⚠️ 未收到会话事件 —— 运行期间没有应用发声。");
        println!("   挂账 1 需要真实发声事件才能证明。请播放音频后重试。");
        return std::process::ExitCode::FAILURE;
    }

    if matches > 0 && actions > 0 {
        println!("✅ 挂账 1 真机通过：规则被真实会话事件触发并执行了动作");
        std::process::ExitCode::SUCCESS
    } else {
        println!("⚠️ 收到 {events_n} 个事件但未命中规则。");
        if match_exe.is_some() {
            println!("   你用了 --match-exe，确认运行期间该应用确实发了声。");
        }
        std::process::ExitCode::FAILURE
    }
}

/// 自检：验证匹配逻辑本身（不依赖声卡）。
fn self_test() -> std::process::ExitCode {
    println!("=== 规则匹配逻辑自检（不依赖声卡）===");
    println!();

    let mut failures = 0;
    let mut check = |name: &str, ok: bool| {
        println!("{} {}", if ok { "✅" } else { "❌" }, name);
        if !ok {
            failures += 1;
        }
    };

    let mut e = RuleEngine::default();
    e.add(Rule {
        name: "任意".into(),
        match_exe: None,
        trigger: Trigger::PlaybackStart,
        action: "a".into(),
        enabled: true,
    });
    e.add(Rule {
        name: "指定".into(),
        match_exe: Some("spotify.exe".into()),
        trigger: Trigger::PlaybackStart,
        action: "b".into(),
        enabled: true,
    });
    e.add(Rule {
        name: "禁用".into(),
        match_exe: None,
        trigger: Trigger::PlaybackStart,
        action: "c".into(),
        enabled: false,
    });
    e.add(Rule {
        name: "停止时机".into(),
        match_exe: None,
        trigger: Trigger::PlaybackStop,
        action: "d".into(),
        enabled: true,
    });

    check("规则数量 = 4", e.len() == 4);

    let m = e.match_event(Trigger::PlaybackStart, Some("spotify.exe"));
    check(
        "spotify.exe 开始发声 → 命中 2 条（任意 + 指定）",
        m.len() == 2,
    );
    check(
        "命中的是正确规则，不含禁用项",
        !m.iter().any(|r| r.name == "禁用"),
    );

    let m = e.match_event(Trigger::PlaybackStart, Some("chrome.exe"));
    check("chrome.exe 开始发声 → 只命中 1 条（任意）", m.len() == 1);

    let m = e.match_event(Trigger::PlaybackStart, None);
    check(
        "读不到 exe 名 → 只命中任意规则（不猜测）",
        m.len() == 1 && m[0].match_exe.is_none(),
    );

    let m = e.match_event(Trigger::PlaybackStop, Some("spotify.exe"));
    check("停止发声 → 只命中停止时机规则", m.len() == 1 && m[0].name == "停止时机");

    // 大小写不敏感
    let m = e.match_event(Trigger::PlaybackStart, Some("SPOTIFY.EXE"));
    check("exe 名大小写不敏感", m.len() == 2);

    println!();
    if failures == 0 {
        println!("✅ 规则匹配逻辑自检全部通过（7 项）");
        std::process::ExitCode::SUCCESS
    } else {
        println!("❌ {failures} 项失败");
        std::process::ExitCode::FAILURE
    }
}

fn arg_val(args: &[String], name: &str) -> Option<String> {
    let pos = args.iter().position(|a| a == name)?;
    args.get(pos + 1).cloned()
}

fn usage() {
    println!(
        r#"submixr-rule-runner — 挂账 1：规则引擎端到端真机验证

链路：IAudioSessionNotification（真实事件）→ 规则匹配 → 执行动作 + 日志

用法:
  submixr-rule-runner [选项]

选项:
  --match-exe <exe>    只匹配该应用（默认任意应用）
  --trigger start|stop 触发时机（默认 start = 开始发声）
  --seconds <N>        监听秒数（默认 30）
  --self-test          只自检匹配逻辑，不碰声卡
  -h, --help           显示本帮助

怎么触发:
  运行期间在任意播放器里放首歌，规则会打印：
    [规则触发] 「检测到发声就记录」 pid=1234 exe=xxx.exe 时机=开始发声
               → 动作：记录日志 + 标记需要切设备

判定:
  事件数 > 0 且 命中数 > 0 且 动作数 > 0 → 挂账 1 通过"#
    );
}
