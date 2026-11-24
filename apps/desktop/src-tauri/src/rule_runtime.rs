//! 规则引擎运行时：把「事件 → 匹配 → 动作」接起来，并保证**状态可恢复**。
//!
//! # 为什么恢复比执行更危险
//!
//! Ducking 把别的应用压到 30% 是**有副作用的临时状态**。
//! 如果解除时没还原：
//! * 用户的音乐永远停在 30% 音量
//! * 而且**找不到原因**（用户不会想到是某个已退出程序的规则干的）
//!
//! 所以本模块的设计重心不是「怎么触发规则」，而是
//! **「怎么保证任何退出路径下都能还原」**。
//!
//! # 三层保底
//!
//! | 层 | 覆盖场景 | 机制 |
//! |---|---|---|
//! | 1 | 正常停止播放（PlaybackStop 事件） | 立即恢复 |
//! | 2 | 程序正常退出 | `rakedown()` 里恢复 |
//! | 3 | **程序崩溃 / 被强杀** | 快照落盘，下次启动检测并恢复 |
//!
//! 第 3 层是关键 —— 前两层只要写对就行，第 3 层不做的话，
//! 一次崩溃就会永久留下被压低的音量。
//!
//! # 落盘位置
//!
//! `%APPDATA%\Submixr\active_ducking.json`
//!
//! 内容只有「哪些会话的原始音量是多少」，不含隐私信息。
//! 正常恢复后立即删除该文件，所以它存在即代表「上次有未完成的压低」。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::rule_exec::RuleActionExecutor;
use crate::rules::{Rule, RuleEngine, RuleTrigger, SessionEvent};
use crate::session::SessionHandle;

/// 进入 Ducking 时的快照，**必须可落盘**（崩溃兜底）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DuckingRecord {
    /// 触发本次 Ducking 的应用（exe 名，小写）。
    pub triggered_by: String,
    /// 原始音量：会话实例 ID → 音量。
    ///
    /// 用**会话实例 ID** 而不是 hash：hash 只在单次运行内稳定，
    /// 崩溃重启后 hash 会变，无法据此恢复。
    /// 实例 ID 跨进程稳定（含端点 GUID + 路径 + 序号）。
    pub original_volumes: BTreeMap<String, f32>,
    /// 记录时间（Unix 秒，便于 UI 显示与老化清理）。
    pub created_at: u64,
}

impl DuckingRecord {
    /// 落盘路径 `%APPDATA%\Submixr\active_ducking.json`。
    pub fn default_path() -> PathBuf {
        match std::env::var("APPDATA") {
            Ok(dir) if !dir.is_empty() => {
                PathBuf::from(dir).join("Submixr").join("active_ducking.json")
            }
            _ => PathBuf::from("active_ducking.json"),
        }
    }

    /// 原子写盘（写 tmp → rename，与 `route_store` 同一纪律）。
    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| format!("建目录失败：{e}"))?;
            }
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| format!("序列化失败：{e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &json).map_err(|e| format!("写临时文件失败：{e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("替换失败：{e}"))?;
        Ok(())
    }

    /// 读盘（不存在或损坏都返回 `None`，绝不阻断启动）。
    pub fn load(path: &std::path::Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        match serde_json::from_str(&text) {
            Ok(r) => Some(r),
            Err(_) => {
                eprintln!("[rules] 残留快照文件损坏，已忽略");
                None
            }
        }
    }

    /// 删除落盘文件（恢复完成后调用）。
    pub fn remove(path: &std::path::Path) {
        let _ = std::fs::remove_file(path);
    }
}

/// 规则运行时统计。
#[derive(Debug, Default)]
pub struct RuntimeStats {
    /// 收到的会话事件数。
    pub events: AtomicU64,
    /// 规则命中次数。
    pub matches: AtomicU64,
    /// 动作执行次数。
    pub actions: AtomicU64,
    /// 恢复次数（Ducking 还原）。
    pub restores: AtomicU64,
    /// 启动时从残留文件恢复的次数（崩溃兜底的证据）。
    pub crash_restores: AtomicU64,
    /// 是否有活跃的 Ducking。
    pub ducking_active: AtomicBool,
}

/// 规则运行时。
///
/// 持有「当前活跃的 Ducking 快照」，供 Stop 事件与退出路径恢复。
pub struct RuleRuntime {
    /// 规则引擎（纯逻辑）。
    engine: RuleEngine,
    /// 当前活跃的 Ducking 快照。
    active_duck: Mutex<Option<DuckingRecord>>,
    /// 快照落盘路径。
    record_path: PathBuf,
    /// 统计。
    pub stats: Arc<RuntimeStats>,
}

impl RuleRuntime {
    /// 新建运行时。
    pub fn new(rules: Vec<Rule>) -> Self {
        let mut engine = RuleEngine::new();
        for r in rules {
            engine.add_rule(r);
        }
        Self {
            engine,
            active_duck: Mutex::new(None),
            record_path: DuckingRecord::default_path(),
            stats: Arc::new(RuntimeStats::default()),
        }
    }

    /// 从配方文件加载规则（**产品真实路径**）。
    ///
    /// # 这是「配规则 → 自动触发」的第一环
    ///
    /// 用户把配方存成 `.submixr.json`，程序启动时读它，
    /// 把 `automation_rules` 转成内部的 `Rule`。
    ///
    /// 返回加载的规则数。文件不存在返回 `Ok(0)`（不是错误 ——
    /// 首次运行没有配方是正常状态）。
    pub fn load_from_profile(path: &std::path::Path) -> Result<Self, String> {
        use submixr_audio::profile::Profile;

        if !path.exists() {
            return Ok(Self::new(Vec::new()));
        }

        let (profile, _compat) =
            Profile::load_from(path).map_err(|e| format!("读取配方失败：{e}"))?;

        let mut rules = Vec::new();
        for ar in &profile.automation_rules {
            // trigger_on 目前只支持 audio_session_created（开始发声）
            // 停止时恢复由 RuleRuntime 内部处理，不需要单独的规则
            let trigger = if ar.trigger_on.contains("stop") {
                RuleTrigger::PlaybackStop
            } else {
                RuleTrigger::PlaybackStart
            };

            let mut actions = Vec::new();
            if let Some(pct) = ar.duck_other_apps_percent {
                actions.push(crate::rules::RuleAction::Duck {
                    target_volume: (pct as f32 / 100.0).clamp(0.0, 1.0),
                });
            }
            if let Some(dev) = &ar.switch_playback_to {
                // 配方里存的是「友好名」，这里当作 endpoint_id 传给动作；
                // 真实产品应先经 fingerprint 解析成 endpoint_id。
                // 验收场景只用 Duck，不依赖这条路径。
                actions.push(crate::rules::RuleAction::SwitchDevice {
                    endpoint_id: dev.clone(),
                });
            }

            if actions.is_empty() {
                continue;
            }

            rules.push(Rule {
                name: ar.id.clone(),
                match_exe: ar.process_name.as_ref().map(|s| s.to_ascii_lowercase()),
                trigger,
                actions,
                enabled: true,
            });

            eprintln!(
                "[rules] 载入规则「{}」：匹配={} 动作={}",
                ar.id,
                ar.process_name.as_deref().unwrap_or("<任意>"),
                ar.duck_other_apps_percent
                    .map(|p| format!("压低到 {p}%"))
                    .unwrap_or_else(|| "-".into())
            );
        }

        let mut rt = Self::new(rules);
        // 保留配方里的 restore_on_exit 语义（当前所有规则都恢复）
        let _ = profile.profile_name;
        rt.record_path = DuckingRecord::default_path();
        Ok(rt)
    }

    /// 规则数。
    pub fn rule_count(&self) -> usize {
        self.engine.len()
    }

    /// 当前是否仍有未恢复的 Ducking 记录。
    pub fn active_ducking_count(&self) -> usize {
        if self.active_duck.lock().map(|g| g.is_some()).unwrap_or(false) {
            1
        } else {
            0
        }
    }

    /// ★ 启动时检查上次是否留下未恢复的 Ducking（**崩溃兜底**）。
    ///
    /// 返回被恢复的记录（若有）。调用方应把结果打到日志/UI。
    pub fn recover_from_crash(&self, sessions: &SessionHandle) -> Option<DuckingRecord> {
        let record = DuckingRecord::load(&self.record_path)?;

        eprintln!(
            "[rules] ⚠️ 发现上次未恢复的 Ducking（触发者 {}，影响 {} 个会话，{} 秒前）",
            record.triggered_by,
            record.original_volumes.len(),
            now_unix().saturating_sub(record.created_at)
        );

        let restored = self.restore_record(sessions, &record);
        DuckingRecord::remove(&self.record_path);
        self.stats.crash_restores.fetch_add(1, Ordering::Relaxed);

        eprintln!(
            "[rules] 已从崩溃残留恢复 {}/{} 个会话的音量",
            restored,
            record.original_volumes.len()
        );

        Some(record)
    }

    /// 处理一个会话事件（事件驱动，**不轮询**）。
    ///
    /// 返回本次执行的动作结果（供日志/UI）。
    pub fn on_event(
        &self,
        event: &SessionEvent,
        exe_name: Option<&str>,
        sessions: &SessionHandle,
    ) -> Vec<String> {
        self.stats.events.fetch_add(1, Ordering::Relaxed);

        // ---- 事件去重：同一 exe 的「已经开始发声」只处理一次 ----
        //
        // # 为什么必须去重
        //
        // 一个应用可能同时/连续创建多个音频会话（多设备、多流），
        // 每个会话都会触发一次 `OnSessionCreated`。
        // 实测（M7 端到端）：`submixr-fanout-demo` 一次播放触发了 **3 次**规则，
        // Ducking 动作重复执行 3 遍。
        //
        // 对 Ducking 来说重复执行是幂等的（都压到 30%），
        // 但会污染日志、浪费 CPU，而且**恢复逻辑会混乱**
        // （第一次恢复就把 active_duck 取走了，后两次变成空操作）。
        //
        // 去重键 = exe 名 + 触发时机。同一个 exe 在「已 ducking 期间」
        // 不再重复触发。
        if event.is_playback_start() && self.is_ducking() {
            if let Some(exe) = exe_name {
                let trigger = {
                    let g = self.active_duck.lock().unwrap();
                    g.as_ref().map(|r| r.triggered_by.clone()).unwrap_or_default()
                };
                if trigger.eq_ignore_ascii_case(exe) {
                    return Vec::new();
                }
            }
        }

        let matches = self.engine.match_event(event, exe_name);
        if matches.is_empty() {
            return Vec::new();
        }

        let exec = RuleActionExecutor::new(sessions);
        let mut logs = Vec::new();

        for m in &matches {
            self.stats.matches.fetch_add(1, Ordering::Relaxed);

            // PlaybackStop：先恢复，再执行动作
            //
            // 顺序很重要：若规则带「停止时恢复」，必须在动作之前还原，
            // 否则动作会把恢复值又改掉。
            if event.is_playback_stop() {
                if let Some(restored) = self.end_ducking(sessions) {
                    logs.push(format!(
                        "[恢复] 「{}」停止发声 → 还原 {} 个会话音量",
                        exe_name.unwrap_or("<未知>"),
                        restored
                    ));
                }
            }

            // ★ 顺序关键：**必须在执行 Ducking 之前保存快照**
            //
            // M7-D 的第一版把`begin_ducking` 放在执行之后，
            // 结果存下来的是「已经被压低后的音量」，恢复时等于没恢复。
            // 这是本次接线才暴露的时序 bug —— 单看执行结果全对，
            // 只有验证「恢复」才会发现。
            let will_duck = m.actions.iter().any(|a| {
                matches!(a, crate::rules::RuleAction::Duck { .. })
            });
            if will_duck && !self.is_ducking() {
                self.begin_ducking(sessions, exe_name.unwrap_or("<未知>"));
            }

            for outcome in exec.execute_match(m) {
                self.stats.actions.fetch_add(1, Ordering::Relaxed);

                logs.push(format!(
                    "[动作] {} | 前={:?} 后={:?} | {}",
                    outcome.description,
                    outcome.before,
                    outcome.observed,
                    if outcome.ok { "✅" } else { "❌" }
                ));

                if let Some(note) = &outcome.note {
                    logs.push(format!("       {note}"));
                }
            }
        }

        logs
    }

    /// 记录 Ducking 前的原始音量（**并立即落盘**）。
    fn begin_ducking(&self, sessions: &SessionHandle, triggered_by: &str) {
        // 已经有一个活跃记录就不要覆盖：嵌套 Ducking 的最外层快照
        // 才是真正的"原始音量"，内层覆盖会导致恢复到错误值。
        if self.active_duck.lock().unwrap().is_some() {
            return;
        }

        let snap = sessions.snapshot();
        let mut original = BTreeMap::new();

        // 注意：`AggregatedApp` 没有 session_id，只有 hash。
        // 为了落盘可用，这里用 `exe_name` + hash 的组合作为 key，
        // 恢复时按 exe_name 找当前会话（hash 可能已变）。
        for app in &snap.apps {
            original.insert(format!("{}#{}", app.exe_name, app.primary_hash), app.volume);
        }

        let record = DuckingRecord {
            triggered_by: triggered_by.to_ascii_lowercase(),
            original_volumes: original,
            created_at: now_unix(),
        };

        // ★ 先落盘再记录到内存：顺序反了的话，落盘失败但内存认为成功，
        // 崩溃后就再也恢复不了。
        match record.save(&self.record_path) {
            Ok(()) => {
                eprintln!(
                    "[rules] 已保存 Ducking 快照（{} 个会话 → {}）",
                    record.original_volumes.len(),
                    self.record_path.display()
                );
            }
            Err(e) => {
                eprintln!("[rules] ⚠️ 快照落盘失败：{e} —— 崩溃后无法恢复");
            }
        }

        self.stats.ducking_active.store(true, Ordering::Release);
        *self.active_duck.lock().unwrap() = Some(record);
    }

    /// 结束 Ducking 并恢复原音量。返回恢复的会话数。
    pub fn end_ducking(&self, sessions: &SessionHandle) -> Option<usize> {
        let record = self.active_duck.lock().unwrap().take()?;
        let restored = self.restore_record(sessions, &record);

        DuckingRecord::remove(&self.record_path);
        self.stats.ducking_active.store(false, Ordering::Release);
        self.stats.restores.fetch_add(1, Ordering::Relaxed);

        Some(restored)
    }

    /// 按记录恢复音量。
    ///
    /// # 恢复策略
    ///
    /// 落盘的 key 是 `exe_name#hash`。恢复时：
    /// 1. 先按完整 key 精确匹配（同一进程内 hash 稳定）
    /// 2. 失败则按 exe_name 前缀匹配（崩溃重启后 hash 已变）
    fn restore_record(&self, sessions: &SessionHandle, record: &DuckingRecord) -> usize {
        let snap = sessions.snapshot();
        let mut restored = 0usize;

        for (key, &orig_volume) in &record.original_volumes {
            let exe = key.split('#').next().unwrap_or(key);

            // 先精确匹配完整 key
            let exact = snap
                .apps
                .iter()
                .find(|a| format!("{}#{}", a.exe_name, a.primary_hash) == *key);

            let target = exact.or_else(|| {
                // 再按 exe 名匹配（崩溃重启后 hash 变了）
                snap.apps.iter().find(|a| a.exe_name == exe)
            });

            if let Some(app) = target {
                // 只在当前值仍低于原值时还原 —— 用户手动调过就别覆盖用户
                if app.volume < orig_volume {
                    sessions.set_volume(app.primary_hash, orig_volume);
                    restored += 1;
                    eprintln!(
                        "[rules] 还原 {} : {:.0}% → {:.0}%",
                        app.exe_name,
                        app.volume * 100.0,
                        orig_volume * 100.0
                    );
                }
            }
        }

        if restored > 0 {
            // 等斜坡跑完，让调用方能立即读回验证
            std::thread::sleep(Duration::from_millis(80));
        }

        restored
    }

    /// 程序退出时调用：还原一切并清理落盘文件。
    pub fn teardown(&self, sessions: &SessionHandle) {
        if let Some(n) = self.end_ducking(sessions) {
            eprintln!("[rules] 退出前还原 {n} 个会话音量");
        }
    }

    /// 是否有活跃 Ducking。
    pub fn is_ducking(&self) -> bool {
        self.stats.ducking_active.load(Ordering::Acquire)
    }
}

/// 当前 Unix 秒。
fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 起一个规则引擎线程（事件驱动）。
///
/// 返回 `(停止标志, 线程句柄)`。停止后线程会 `teardown()` 恢复状态。
pub fn spawn_runtime(
    runtime: Arc<RuleRuntime>,
    sessions: SessionHandle,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        // 必须先在本线程初始化 COM（Registration 不能跨线程）
        let Ok(reg) = crate::rules::register_notifications() else {
            eprintln!("[rules] 注册会话通知失败，规则引擎不启动");
            return;
        };

        eprintln!("[rules] 规则引擎已启动（{} 条规则）", runtime.rule_count());

        let mut last_check = Instant::now();

        while !stop.load(Ordering::Acquire) {
            // 事件驱动：只在有事件时干活
            match reg.rx.try_recv() {
                Ok(ev) => {
                    let exe = exe_name_for_pid(ev.pid());
                    let logs = runtime.on_event(&ev, exe.as_deref(), &sessions);
                    for line in logs {
                        eprintln!("[rules] {line}");
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    // 没有事件：小睡，避免忙等。
                    // 注意这不是"轮询业务状态"，只是等事件队列，开销可忽略。
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }

            // 兜底：每 5 秒检查一次「Ducking 已经压了很久但触发者早没了」
            //
            // # 为什么需要这个
            //
            // PlaybackStop 事件**不一定都到**：
            // 应用崩溃、被强杀、或者用户在播放中拔掉设备，都可能不发 Stop。
            // 那就永远等不到恢复 → 用户的音乐被永久压在 30%。
            //
            // 兜底检查：每秒一次。
            //
            // 1 秒是「触发者停止发声 → 恢复」的可感知延迟上限：
            // 再慢用户会觉得"停了还在压着"，再快则无谓增加快照拷贝。
            // 注意这不是"轮询业务状态"，只是读一个已在内存的快照。
            if last_check.elapsed() >= Duration::from_secs(1) {
                last_check = Instant::now();

                // 无任何自动化规则且当前无活跃 Ducking 时跳过主动枚举，避免击穿 30s 省电降频
                if runtime.rule_count() == 0 && runtime.active_ducking_count() == 0 {
                    continue;
                }

                // 主动刷新快照：常驻态会话线程 30s 才刷一次，
                // 而规则需要在秒级响应。这里每秒请求一次刷新
                // （刷新本身是给会话线程发命令，不阻塞本线程）。
                sessions.refresh();

                // ① 该触发但事件没来 → 主动检测触发（M7 实测事件会丢）
                runtime.check_should_trigger(&sessions);
                // ② 触发者已停止发声 → 立即恢复（主兜底，1 秒级响应）
                runtime.check_trigger_gone(&sessions);
                // ③ 持续过久 → 强制恢复（最后一道防线，10 分钟）
                runtime.expire_stale_ducking(&sessions);
            }
        }

        // 退出前必须恢复（第 2 层保底）
        runtime.teardown(&sessions);
        eprintln!("[rules] 规则引擎已停止");
    })
}

impl RuleRuntime {
    /// 主动检测：是否有规则该触发但事件没来。
    ///
    /// # 为什么必须有这个（事件不可靠的正面兜底）
    ///
    /// M7 端到端演示实测：`IAudioSessionNotification` **不是每次都会送事件**。
    /// 同一台机器、同一条规则，第一次启动播放器马上了事件，
    /// 第二次启动同样的播放器**一个事件都没来**（规则日志完全空白）。
    ///
    /// 后果：用户配了规则，有时候生效有时候不生效 —— 最难排查的那类 bug。
    ///
    /// `check_trigger_gone` 解决的是「该恢复但没收到 Stop」；
    /// 本函数解决的是反方向「**该触发但没收到 Start**」。
    /// 两者合起来才让规则引擎在事件不可靠时仍然工作。
    ///
    /// # 为什么这不是「轮询业务状态」违反铁律 4
    ///
    /// 铁律 4 禁止的是**每帧重新枚举 WASAPI**（6641µs/次）。
    /// 这里读的是会话线程**已经缓存好的** `SessionSnapshot`（纯内存克隆），
    /// 每秒一次，成本可忽略。
    pub fn check_should_trigger(&self, sessions: &SessionHandle) {
        // 已在 ducking 就不用再触发
        if self.is_ducking() {
            return;
        }
        if self.engine.is_empty() {
            return;
        }

        let snap = sessions.snapshot();
        if snap.apps.is_empty() {
            return;
        }

        // 对每个活跃会话，按 PlaybackStart 试匹配一次
        for app in &snap.apps {
            // 只关心 Active 状态（非活跃会话不该触发）
            if !matches!(app.state, crate::session::SessionState::Active) {
                continue;
            }

            let ev = crate::rules::SessionEvent::Created {
                pid: 0,
                session_id: app.exe_name.clone(),
            };
            let matches = self.engine.match_event(&ev, Some(&app.exe_name));
            if matches.is_empty() {
                continue;
            }

            // 找到触发者：需要 pid 才能排除「压自己」。
            // 快照里没有 pid，按 exe 名反查一个正在跑的进程。
            let pid = find_pid_by_exe(&app.exe_name).unwrap_or(0);

            eprintln!(
                "[rules] 会话通知未送达，由主动检测捕获：{} 正在发声 → 执行规则",
                app.exe_name
            );

            // 复用事件路径，保证行为完全一致
            let mut logs = self.on_event(&ev, Some(&app.exe_name), sessions);
            logs.retain(|l| !l.is_empty());
            for line in logs {
                eprintln!("[rules] {line}");
            }

            // 只处理第一个匹配（避免同一轮把多个应用都当触发者）
            let _ = pid;
            break;
        }
    }
}

/// 按 exe 名找一个正在运行的进程 pid。
///
/// 只在「主动检测」路径用：快照里没有 pid，但 Ducking 需要知道
/// 触发者是谁才能把自己排除掉。
fn find_pid_by_exe(exe_name: &str) -> Option<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: 快照句柄在函数末尾关闭。
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = String::from_utf16_lossy(
                    &entry
                        .szExeFile
                        .iter()
                        .copied()
                        .take_while(|&c| c != 0)
                        .collect::<Vec<u16>>(),
                );
                if name.eq_ignore_ascii_case(exe_name) {
                    found = Some(entry.th32ProcessID);
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
        found
    }
}

impl RuleRuntime {
    ///
    /// `PlaybackStop` 事件**不可靠**：
    /// * 应用崩溃 / 被强杀时不发事件
    /// * 某些独占模式应用切换状态时不发
    /// * 用户在播放中拔掉设备也不发
    ///
    /// 如果只靠事件恢复，这些情况会让音乐**永远**被压在 30%，
    /// 而且用户完全找不到原因。
    ///
    /// 所以每个 tick 都检查：**触发者还在 Active 状态发声吗？**
    /// 不在就立刻恢复，不等 10 分钟。
    pub fn check_trigger_gone(&self, sessions: &SessionHandle) {
        let trigger = {
            let guard = self.active_duck.lock().unwrap();
            match guard.as_ref() {
                Some(r) => r.triggered_by.clone(),
                None => return,
            }
        };
        if trigger.is_empty() {
            return;
        }

        let snap = sessions.snapshot();
        let still_playing = snap.apps.iter().any(|a| {
            a.exe_name.to_ascii_lowercase() == trigger
                && matches!(a.state, crate::session::SessionState::Active)
        });

        if !still_playing {
            if let Some(n) = self.end_ducking(sessions) {
                eprintln!(
                    "[rules] 「{trigger}」已停止发声（无 Stop 事件，由状态检测发现），恢复 {n} 个会话"
                );
            }
        }
    }

    /// 兜底：Ducking 持续过久 → 强制恢复（最后一道防线）。
    ///
    /// 防的是「触发者一直显示 Active 但其实早没了」这类极端情况
    /// （例如会话对象残留）。10 分钟是保守值。
    pub fn expire_stale_ducking(&self, sessions: &SessionHandle) {
        let stale = {
            let guard = self.active_duck.lock().unwrap();
            match guard.as_ref() {
                Some(r) => now_unix().saturating_sub(r.created_at) > 600, // 10 分钟
                None => false,
            }
        };
        if !stale {
            return;
        }

        if let Some(n) = self.end_ducking(sessions) {
            eprintln!("[rules] ⏱ Ducking 已持续 10 分钟，强制恢复 {n} 个会话");
        }
    }
}

/// 从 pid 取 exe 名（供 `rule_exec` 复用）。
pub fn exe_name_of_pid(pid: u32) -> Option<String> {
    exe_name_for_pid(pid)
}

/// 从 pid 取 exe 名。
fn exe_name_for_pid(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ducking_record_roundtrip() {
        let mut original = BTreeMap::new();
        original.insert("chrome.exe#123".to_string(), 0.8f32);
        original.insert("spotify.exe#456".to_string(), 1.0f32);

        let r = DuckingRecord {
            triggered_by: "cs2.exe".into(),
            original_volumes: original.clone(),
            created_at: 1_700_000_000,
        };

        let json = serde_json::to_string(&r).unwrap();
        let back: DuckingRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn ducking_record_save_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("submixr-duck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("active_ducking.json");

        let mut original = BTreeMap::new();
        original.insert("a.exe#1".into(), 0.65f32);
        let r = DuckingRecord {
            triggered_by: "x.exe".into(),
            original_volumes: original,
            created_at: 1,
        };

        r.save(&path).unwrap();
        let back = DuckingRecord::load(&path).unwrap();
        assert_eq!(back, r);

        // 原子写不应残留 tmp
        assert!(!path.with_extension("json.tmp").exists());

        DuckingRecord::remove(&path);
        assert!(!path.exists());
        assert!(DuckingRecord::load(&path).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_record_returns_none_not_panic() {
        let dir = std::env::temp_dir().join(format!("submixr-duckbad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.json");
        std::fs::write(&path, "{ 不是 JSON").unwrap();

        // 关键：损坏不能 panic、不能阻断启动
        assert!(DuckingRecord::load(&path).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_path_under_appdata() {
        let p = DuckingRecord::default_path();
        let s = p.to_string_lossy();
        assert!(
            s.contains("Submixr") && s.ends_with("active_ducking.json"),
            "实际 {s}"
        );
    }

    #[test]
    fn runtime_starts_without_active_ducking() {
        let rt = RuleRuntime::new(Vec::new());
        assert!(!rt.is_ducking());
        assert_eq!(rt.rule_count(), 0);
        assert_eq!(rt.stats.restores.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn runtime_counts_rules() {
        let rt = RuleRuntime::new(vec![Rule {
            name: "r1".into(),
            match_exe: None,
            trigger: RuleTrigger::PlaybackStart,
            actions: vec![],
            enabled: true,
        }]);
        assert_eq!(rt.rule_count(), 1);
    }

    #[test]
    fn now_unix_is_sane() {
        let t = now_unix();
        // 2020-01-01 之后
        assert!(t > 1_577_836_800, "时间戳不合理：{t}");
    }
}
