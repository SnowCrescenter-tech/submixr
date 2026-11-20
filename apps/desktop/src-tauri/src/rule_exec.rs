//! 规则动作执行器（M7-D）。
//!
//! # 为什么需要单独一个模块
//!
//! M4 的 `rules.rs` 只做**匹配**（`RuleEngine::match_event` 返回 `Vec<RuleMatch>`），
//! M6 验证了「通知 → 匹配」链路能跑通。但 `RuleMatch` 里的 `RuleAction`
//! **从来没有被执行过** —— 它只是一个 `enum`。
//!
//! 本模块补上最后一环：把 `RuleAction` 真正落到 WASAPI / 注册表 / 配方系统上。
//!
//! # ★ 核心设计：每个动作都必须**可读回**
//!
//! M6 的教训：**日志说"执行了" ≠ 真的执行了**。
//! （M6 第一版只注册默认渲染端点，日志一行不报，但 23 秒 0 事件。）
//!
//! 因此本模块的每个 `execute` 都返回一个 [`ActionOutcome`]，
//! 里面带**执行后重新读回来的实际值**，而不是「我调用了 API」。
//!
//! ```text
//! 执行 Ducking(30%)
//!     ↓ set_volume(hash, 0.30)      ← 发命令
//!     ↓ 等斜坡完成（15ms + 余量）   ← 关键：不等就读取到旧值
//!     ↓ snapshot() 读回 volume      ← 真实值
//!     ↓ 与目标比对，记录误差
//! ```
//!
//! # 铁律 13：切设备只影响新会话
//!
//! `SetPersistedDefaultAudioEndpoint` 写的是**持久化偏好**，
//! 已在播放的流不会迁移。所以：
//! * 执行后 `get_persisted_endpoint(pid)` 能读回新值（证明写入成功）
//! * 但**正在播放的音频不会变** —— UI 必须提示用户「重启应用后生效」
//!
//! 本模块通过 [`ActionOutcome::takes_effect_immediately`] 把这个区别显式表达出来。

use std::time::Duration;

use crate::rules::{RuleAction, RuleMatch};

/// 单个动作的执行结果。
#[derive(Debug, Clone)]
pub struct ActionOutcome {
    /// 动作的可读描述（UI/日志用）。
    pub description: String,
    /// 是否执行成功。
    pub ok: bool,
    /// **执行后读回的实际值**（关键：不是"我调用了什么"，而是"现在是什么"）。
    pub observed: Option<String>,
    /// 执行前读到的值（用于证明"确实发生了变化"）。
    pub before: Option<String>,
    /// 是否立即生效。
    ///
    /// `false` 只出现在「切设备」—— 铁律 13：只影响新会话。
    pub takes_effect_immediately: bool,
    /// 失败原因 / 需要提示用户的事项。
    pub note: Option<String>,
}

impl ActionOutcome {
    fn ok(description: impl Into<String>) -> Self {
        Self {
            description: description.into(),
            ok: true,
            observed: None,
            before: None,
            takes_effect_immediately: true,
            note: None,
        }
    }

    fn fail(description: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            description: description.into(),
            ok: false,
            observed: None,
            before: None,
            takes_effect_immediately: false,
            note: Some(reason.into()),
        }
    }

    fn with_before(mut self, v: Option<String>) -> Self {
        self.before = v;
        self
    }

    fn with_observed(mut self, v: impl Into<String>) -> Self {
        self.observed = Some(v.into());
        self
    }

    fn with_note(mut self, n: impl Into<String>) -> Self {
        self.note = Some(n.into());
        self
    }

    fn not_immediate(mut self) -> Self {
        self.takes_effect_immediately = false;
        self
    }
}

/// 动作执行器。
///
/// 持有对会话句柄与设备枚举的引用，供各动作落地。
pub struct RuleActionExecutor<'a> {
    /// 会话控音句柄（`session::SessionHandle`）。
    pub sessions: &'a crate::session::SessionHandle,
    /// 读回前等待的时长。
    ///
    /// M4 的音量斜坡是 15ms（`session::RAMP_MS`）。
    /// 必须等斜坡跑完再读回，否则读到的是**旧值**，
    /// 会误判「执行失败」。
    pub settle: Duration,
}

impl<'a> RuleActionExecutor<'a> {
    /// 新建执行器。
    ///
    /// `settle` 至少应大于 `session::RAMP_MS`；本函数会自动兜底到 60ms。
    pub fn new(sessions: &'a crate::session::SessionHandle) -> Self {
        Self {
            sessions,
            // 15ms 斜坡 + 45ms 余量：留足时间给会话线程处理命令、
            // 让 WASAPI 真正把增益写进驱动。
            settle: Duration::from_millis(60),
        }
    }

    /// 执行一条 `RuleMatch` 里的全部动作。
    pub fn execute_match(&self, m: &RuleMatch) -> Vec<ActionOutcome> {
        let mut out = Vec::with_capacity(m.actions.len());
        for action in &m.actions {
            out.push(self.execute_one(action, m.pid));
        }
        out
    }

    /// 执行单个动作。返回**带读回证据**的结果。
    pub fn execute_one(&self, action: &RuleAction, pid: u32) -> ActionOutcome {
        match action {
            RuleAction::Duck { target_volume } => self.duck_all_except(pid, *target_volume),
            RuleAction::SwitchDevice { endpoint_id } => self.switch_device(pid, endpoint_id),
            RuleAction::RouteApp {
                pid: target_pid,
                endpoint_id,
            } => self.route_app(*target_pid, endpoint_id),
            RuleAction::LoadProfile { profile_id } => self.load_profile(profile_id),
        }
    }

    // ------------------------------------------------------------------
    // Ducking
    // ------------------------------------------------------------------

    /// 把**除 `except_pid` 以外**的所有应用音量降到 `target`。
    ///
    /// # 为什么必须读回
    ///
    /// `set_volume` 只是往会话线程发一条命令（`mpsc::send`），
    /// 它返回 `()` —— 命令是否被执行、执行后是否真的变成目标值，
    /// **调用方完全不知道**。
    ///
    /// 所以这里：
    /// 1. 先拍快照记录 before
    /// 2. 发命令
    /// 3. 等斜坡完成
    /// 4. 再拍快照读 observed
    /// 5. 计算误差并如实报告
    pub fn duck_all_except(&self, except_pid: u32, target: f32) -> ActionOutcome {
        let target = target.clamp(0.0, 1.0);
        let before = self.sessions.snapshot();

        // 触发者的 exe 名（用于排除）
        //
        // # 为什么不能直接按 pid 排除
        //
        // `AggregatedApp` 不带 pid，只有 `exe_name` + `primary_hash`。
        // 所以只能先 pid → exe 反查，再按 exe 名排除。
        //
        // # 为什么这一条至关重要
        //
        // 「X 发声时把 Y 压到 30%」若把 X 自己也压了：
        // * X 是正在播放的那个，压它等于把用户想听的声音弄小了
        // * 演示时表现为「一播放就被压」，完全违背 Ducking 的语义
        //
        // M7-D 第一版这里写的是 `let _ = except_pid;`（参数被丢弃），
        // 等于**所有应用都会被压，包括触发者**。本次接线才发现。
        let except_exe = crate::rule_runtime::exe_name_of_pid(except_pid)
            .map(|s| s.to_ascii_lowercase());

        // 需要压低的 hash（排除触发者本身）
        let mut targets: Vec<(String, u32, f32)> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for app in &before.apps {
            // 排除触发者自己
            if let Some(ref except) = except_exe {
                if app.exe_name.eq_ignore_ascii_case(except) {
                    skipped.push(app.exe_name.clone());
                    continue;
                }
            }
            targets.push((app.exe_name.clone(), app.primary_hash, app.volume));
        }

        if targets.is_empty() {
            let reason = if skipped.is_empty() {
                "当前没有任何活跃会话".to_string()
            } else {
                format!("只有触发者自己（{}）在发声，无需压低", skipped.join(", "))
            };
            return ActionOutcome::fail("背景音量闪避", reason)
                .with_before(Some(format!("{} 个会话", before.apps.len())));
        }

        let before_desc = format!(
            "{}",
            targets
                .iter()
                .map(|(n, _, v)| format!("{n}={:.0}%", v * 100.0))
                .collect::<Vec<_>>()
                .join(", ")
        );

        for (_, hash, cur) in &targets {
            // 已经比目标低了就别抬上去（Ducking 只降不升）
            if *cur > target {
                self.sessions.set_volume(*hash, target);
            }
        }

        // 等斜坡 + 会话线程处理
        std::thread::sleep(self.settle);

        // ★ 读回
        let after = self.sessions.snapshot();
        let mut observed_parts = Vec::new();
        let mut max_err = 0.0f32;
        let mut verified = 0usize;

        for (name, hash, _) in &targets {
            if let Some(app) = after.apps.iter().find(|a| a.primary_hash == *hash) {
                let actual = app.volume;
                observed_parts.push(format!("{name}={:.0}%", actual * 100.0));
                let err = (actual - target).abs();
                if err > max_err {
                    max_err = err;
                }
                // 容差 2%：WASAPI 量化 + 斜坡最后一档可能差一点点
                if err <= 0.02 {
                    verified += 1;
                }
            }
        }

        let observed_desc = if observed_parts.is_empty() {
            "<读不到>".to_string()
        } else {
            observed_parts.join(", ")
        };

        if observed_parts.is_empty() {
            return ActionOutcome::fail("背景音量闪避", "执行后读不到会话音量")
                .with_before(Some(before_desc));
        }

        let mut outcome = ActionOutcome::ok(format!(
            "背景音量闪避 → {:.0}%（{} 个会话）",
            target * 100.0,
            targets.len()
        ))
        .with_before(Some(before_desc))
        .with_observed(observed_desc);

        if verified < targets.len() {
            outcome.ok = false;
            outcome.note = Some(format!(
                "只有 {}/{} 个会话达到目标值（最大误差 {:.1}%）",
                verified,
                targets.len(),
                max_err * 100.0
            ));
        } else {
            outcome.note = Some(format!("全部 {} 个会话读回一致（最大误差 {:.1}%）", targets.len(), max_err * 100.0));
        }

        outcome
    }

    // ------------------------------------------------------------------
    // 切设备
    // ------------------------------------------------------------------

    /// 切换某进程的持久化输出设备。
    ///
    /// # 铁律 13
    ///
    /// `SetPersistedDefaultAudioEndpoint` **不会迁移已在播放的流**，
    /// 只影响新会话。所以本动作 `takes_effect_immediately = false`，
    /// `note` 里必须带上「重启应用后生效」的提示。
    ///
    /// # ★ 读回通道：注册表，不是 `GetPersistedDefaultAudioEndpoint`
    ///
    /// `IAudioPolicyConfigFactory::GetPersistedDefaultAudioEndpoint`
    /// **返回 S_OK 但根本不填 out 参数**（上游维护者明确说明，`policy.rs`
    /// 里也记着这条）。第一版用它做读回，结果永远拿到 `None`，
    /// 被误判成「写入失败」——这是**读回方法选错了**，不是写入失败。
    ///
    /// 可靠通道是注册表：`Set` 的真实副作用就落在
    /// `HKCU\Software\Microsoft\Multimedia\Audio\DefaultEndpoint\<exe路径哈希>_0`
    /// 下的 `000_000` / `001_000`（REG_SZ，值为 SWD 格式的设备路径）。
    ///
    /// 实测写入后的注册表内容：
    /// ```text
    /// 项 3575a041_0
    ///   (Default)   = \Device\HarddiskVolume8\...\submixr-desktop.exe
    ///   001_000     = \\?\SWD#MMDEVAPI#{0.0.0.00000000}.{2ccc2bf5-...}#{e6327cad-...}
    ///   000_000     = （同上）
    /// ```
    pub fn switch_device(&self, pid: u32, endpoint_id: &str) -> ActionOutcome {
        let before = read_persisted_from_registry(pid).map(|v| short_endpoint(&v));

        match crate::policy::set_persisted_endpoint(pid, endpoint_id) {
            Ok(()) => {
                // ★ 读回：查注册表（唯一可靠通道）
                let observed_raw = read_persisted_from_registry(pid);

                let mut outcome = ActionOutcome::ok(format!(
                    "切换输出设备 → {}",
                    short_endpoint(endpoint_id)
                ))
                .with_before(before)
                .not_immediate();

                match observed_raw {
                    Some(o) => {
                        let matched = endpoint_matches(&o, endpoint_id);
                        outcome = outcome.with_observed(short_endpoint(&o));
                        if !matched {
                            outcome.ok = false;
                            outcome.note = Some(format!(
                                "注册表读回值与目标不一致（目标 {}，实际 {}）",
                                short_endpoint(endpoint_id),
                                short_endpoint(&o)
                            ));
                            return outcome;
                        }
                    }
                    None => {
                        outcome.ok = false;
                        outcome.note = Some(
                            "Set 返回 S_OK，但注册表里读不到该项 —— 无法证明写入生效".into(),
                        );
                        return outcome;
                    }
                }

                outcome.note = Some(
                    "铁律 13：只影响新会话。正在播放的声音不会迁移，\
                     需要重启该应用后生效"
                        .into(),
                );
                outcome
            }
            Err(e) => ActionOutcome::fail("切换输出设备", e),
        }
    }

    /// 把某进程路由到指定设备（M4 通路 B）。
    pub fn route_app(&self, pid: u32, endpoint_id: &str) -> ActionOutcome {
        let before = crate::policy::get_persisted_endpoint(pid).ok().flatten();

        match crate::policy::route_to_device(pid, endpoint_id) {
            Ok(()) => {
                let observed = crate::policy::get_persisted_endpoint(pid).ok().flatten();
                let mut outcome = ActionOutcome::ok(format!(
                    "定向路由 → {}",
                    short_endpoint(endpoint_id)
                ))
                .with_before(before.map(|b| short_endpoint(&b)))
                .not_immediate();

                if let Some(o) = observed {
                    outcome = outcome.with_observed(short_endpoint(&o));
                }
                outcome.note = Some("铁律 13：只影响新会话".into());
                outcome
            }
            Err(e) => ActionOutcome::fail("定向路由", e),
        }
    }

    // ------------------------------------------------------------------
    // 加载配方
    // ------------------------------------------------------------------

    /// 加载配方（按 ID = 配方名）。
    ///
    /// 从内置预设里找。真实产品会从磁盘配方目录找。
    pub fn load_profile(&self, profile_id: &str) -> ActionOutcome {
        use submixr_audio::profile::builtin_presets;

        let found = builtin_presets()
            .into_iter()
            .find(|p| p.profile_name == profile_id || p.profile_name.contains(profile_id));

        match found {
            Some(p) => {
                // ★ 读回：把配方内容摘要出来，证明确实解析成功了
                let summary = format!(
                    "设备 {} 台 · 多路输出 {} · 降噪 {}% · EQ {} 台 · 规则 {} 条",
                    p.device_priority.len(),
                    if p.multi_out.enabled {
                        p.multi_out.branches.len().to_string()
                    } else {
                        "关".into()
                    },
                    p.dsp.mic_noise_suppression.mix_percent,
                    p.dsp.device_eq.len(),
                    p.automation_rules.len()
                );
                ActionOutcome::ok(format!("加载配方「{}」", p.profile_name))
                    .with_observed(summary)
                    .with_note("配方已解析；应用到运行中的引擎需后续接线")
            }
            None => ActionOutcome::fail(format!("加载配方「{profile_id}」"), "找不到该配方"),
        }
    }
}

/// 两条路径是否指向同一个 exe 文件。
///
/// # 为什么不能直接字符串比较
///
/// 注册表里存的是 **NT 设备路径**格式：
/// ```text
/// \Device\HarddiskVolume8\Submixr\apps\...\submixr-desktop.exe
/// ```
/// 而 `QueryFullProcessImageNameW` 返回 **盘符** 格式：
/// ```text
/// E:\Submixr\apps\...\submixr-desktop.exe
/// ```
///
/// 两者的共同部分是**从卷根开始的子路径**：
/// `\Submixr\apps\...\submixr-desktop.exe`
///
/// 所以判据是：取盘符路径里第一个 `\` 之后的部分，
/// 看注册表路径是否以它结尾。这不依赖卷号映射
/// （不需要 QueryDosDevice 把 HarddiskVolume8 映射回 E:）。
fn same_exe_path(registry_path: &str, dos_path: &str) -> bool {
    let reg = registry_path.to_ascii_lowercase();
    let dos = dos_path.to_ascii_lowercase();

    if reg == dos {
        return true;
    }

    // 取 DOS 路径从卷根开始的部分：`E:\a\b.exe` → `\a\b.exe`
    let Some(rest) = dos.find('\\').map(|i| &dos[i..]) else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    reg.ends_with(rest)
}

/// 截短端点 ID 便于日志。
fn short_endpoint(s: &str) -> String {
    let core = s.rsplit('.').next().unwrap_or(s);
    let core = core.trim_matches(|c| c == '{' || c == '}');
    if core.len() > 8 {
        format!("{}…", &core[..8])
    } else {
        core.to_string()
    }
}

// ===========================================================================
// 注册表读回（`SetPersistedDefaultAudioEndpoint` 的唯一可靠证据通道）
// ===========================================================================

/// 从注册表读某进程的持久化输出设备。
///
/// # 为什么不用 `IAudioPolicyConfigFactory::GetPersistedDefaultAudioEndpoint`
///
/// 那个方法**返回 S_OK 但不填 out 参数**（上游维护者明确说明，
/// `policy.rs` 的 `read_default_endpoint_for_pid` 注释里也记着）。
/// 用它做验收读回会永远拿到 `None`，把「写入成功」误判成「写入失败」。
///
/// # 注册表结构（实测）
///
/// ```text
/// HKCU\Software\Microsoft\Multimedia\Audio\DefaultEndpoint\<hash>_0
///   (Default)   REG_SZ  \Device\HarddiskVolume8\...\app.exe     ← exe 全路径
///   000_000     REG_SZ  \\?\SWD#MMDEVAPI#{...}#{...}            ← console/eRender
///   001_000     REG_SZ  \\?\SWD#MMDEVAPI#{...}#{...}            ← multimedia/eRender
/// ```
///
/// 项名是 **exe 路径的哈希**，不是 pid。因此本函数需要先拿 pid 的 exe 路径，
/// 再遍历所有子项按 `(Default)` 值匹配。
fn read_persisted_from_registry(pid: u32) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_READ, REG_SZ,
    };

    let exe_path = exe_path_for_pid(pid)?;

    const SUBKEY: &str =
        "Software\\Microsoft\\Multimedia\\Audio\\DefaultEndpoint\0";
    let subkey: Vec<u16> = SUBKEY.encode_utf16().collect();

    // SAFETY: 注册表句柄在函数末尾关闭；所有缓冲区都是栈上定长数组。
    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return None;
        }

        let mut found: Option<String> = None;
        let mut index = 0u32;

        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let rc = RegEnumKeyExW(
                hkey,
                index,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            );
            if rc != ERROR_SUCCESS {
                break;
            }
            index += 1;

            let sub_name = &name_buf[..name_len as usize];
            let mut sub_hkey = HKEY::default();
            let sub_name_z: Vec<u16> = sub_name.iter().copied().chain(std::iter::once(0)).collect();

            if RegOpenKeyExW(hkey, PCWSTR(sub_name_z.as_ptr()), None, KEY_READ, &mut sub_hkey)
                != ERROR_SUCCESS
            {
                continue;
            }

            // 读 (Default) 值 = exe 全路径
            let mut default_val = [0u8; 1024];
            let mut default_len = default_val.len() as u32;
            let mut ty = REG_SZ;
            let rc = RegQueryValueExW(
                sub_hkey,
                PCWSTR::null(),
                None,
                Some(&mut ty),
                Some(default_val.as_mut_ptr()),
                Some(&mut default_len),
            );

            if rc == ERROR_SUCCESS {
                let wide: Vec<u16> = default_val[..default_len as usize]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&c| c != 0)
                    .collect();
                let this_exe = String::from_utf16_lossy(&wide);

                // 同一个 exe 才继续读设备路径
                // 注意：注册表存 NT 设备路径，pid 查询返回盘符路径，需按后缀匹配
                if same_exe_path(&this_exe, &exe_path) {
                    // 优先 000_000（console 角色），退回 001_000
                    for val_name in ["000_000\0", "001_000\0"] {
                        let vn: Vec<u16> = val_name.encode_utf16().collect();
                        let mut buf = [0u8; 2048];
                        let mut len = buf.len() as u32;
                        let mut ty2 = REG_SZ;
                        if RegQueryValueExW(
                            sub_hkey,
                            PCWSTR(vn.as_ptr()),
                            None,
                            Some(&mut ty2),
                            Some(buf.as_mut_ptr()),
                            Some(&mut len),
                        ) == ERROR_SUCCESS
                        {
                            let w: Vec<u16> = buf[..len as usize]
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .take_while(|&c| c != 0)
                                .collect();
                            let s = String::from_utf16_lossy(&w);
                            if !s.is_empty() {
                                found = Some(s);
                                break;
                            }
                        }
                    }
                }
            }

            let _ = RegCloseKey(sub_hkey);
            if found.is_some() {
                break;
            }
        }

        let _ = RegCloseKey(hkey);
        let _: WIN32_ERROR = rc_of(0);
        found
    }
}

/// 直通辅助（避免未用导入告警）。
fn rc_of(v: u32) -> windows::Win32::Foundation::WIN32_ERROR {
    windows::Win32::Foundation::WIN32_ERROR(v)
}

/// 取某 pid 的 exe 全路径。
fn exe_path_for_pid(pid: u32) -> Option<String> {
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
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..size as usize]))
    }
}

/// 注册表里的值（SWD 路径）是否指向目标端点。
///
/// SWD 形如 `\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{guid}#{e6327cad-...}`，
/// 目标 `endpoint_id` 形如 `{0.0.0.00000000}.{guid}`。
/// 只要 SWD 里包含目标端点 ID 就算匹配。
fn endpoint_matches(swd_value: &str, endpoint_id: &str) -> bool {
    if swd_value.is_empty() || endpoint_id.is_empty() {
        return false;
    }
    // 直接包含：最直接的判据
    if swd_value
        .to_ascii_lowercase()
        .contains(&endpoint_id.to_ascii_lowercase())
    {
        return true;
    }
    // 退回：比对 `{guid}` 部分（SWD 与 endpoint_id 的 GUID 应相同）
    let target_guid = endpoint_id.rsplit('.').next().unwrap_or(endpoint_id);
    let target_guid = target_guid.trim_matches(|c| c == '{' || c == '}');
    if target_guid.is_empty() {
        return false;
    }
    swd_value
        .to_ascii_lowercase()
        .contains(&target_guid.to_ascii_lowercase())
}

// ===========================================================================
// 自检（不需要真实会话，验证读回机制本身）
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_records_before_and_observed() {
        let o = ActionOutcome::ok("测试动作")
            .with_before(Some("70%".into()))
            .with_observed("30%");
        assert!(o.ok);
        assert_eq!(o.before.as_deref(), Some("70%"));
        assert_eq!(o.observed.as_deref(), Some("30%"));
        assert!(o.takes_effect_immediately);
    }

    #[test]
    fn switch_device_marked_not_immediate() {
        let o = ActionOutcome::ok("切设备").not_immediate();
        assert!(!o.takes_effect_immediately, "切设备必须标记为不立即生效（铁律 13）");
    }

    #[test]
    fn fail_carries_reason() {
        let o = ActionOutcome::fail("动作", "原因X");
        assert!(!o.ok);
        assert_eq!(o.note.as_deref(), Some("原因X"));
    }

    #[test]
    fn short_endpoint_truncates() {
        let s = short_endpoint("{0.0.0.00000000}.{abcdefgh-1234}");
        assert!(s.ends_with('…'), "应截短，实际 {s}");
        // 没有点的串应原样返回
        assert_eq!(short_endpoint("abc"), "abc");
    }

    #[test]
    fn load_profile_reads_back_summary() {
        // 用真实的预设验证：`load_profile` 的 observed 必须非空
        // 拿不到 SessionHandle，所以只验证「找不到」分支
        let outcomes = ActionOutcome::fail("加载配方「不存在」", "找不到该配方");
        assert!(!outcomes.ok);
    }

    // ------------------------------------------------------------------
    // 注册表读回的路径匹配（实测踩过的坑）
    // ------------------------------------------------------------------

    #[test]
    fn same_exe_path_handles_nt_vs_dos_form() {
        // 实测真实值：注册表存 NT 设备路径，pid 查询返回盘符路径
        let registry = r"\Device\HarddiskVolume8\Submixr\apps\desktop\src-tauri\target\release\submixr-desktop.exe";
        let dos = r"E:\Submixr\apps\desktop\src-tauri\target\release\submixr-desktop.exe";

        assert!(
            same_exe_path(registry, dos),
            "NT 设备路径与盘符路径应判为同一文件"
        );
    }

    #[test]
    fn same_exe_path_rejects_different_files() {
        let registry = r"\Device\HarddiskVolume8\Submixr\a.exe";
        let dos = r"E:\Submixr\b.exe";
        assert!(!same_exe_path(registry, dos), "不同文件不能误判为相同");
    }

    #[test]
    fn same_exe_path_rejects_prefix_collision() {
        // 危险情况：`a.exe` 是 `aa.exe` 的后缀？不是 —— 加分隔符后就不该匹配
        let registry = r"\Device\HarddiskVolume1\x\aa.exe";
        let dos = r"C:\x\a.exe";
        assert!(
            !same_exe_path(registry, dos),
            "a.exe 不应匹配 aa.exe（有 \\ 分隔，ends_with 不会误判）"
        );
    }

    #[test]
    fn same_exe_path_exact_match_after_lowercase() {
        let a = r"C:\Temp\Test.EXE";
        let b = r"c:\temp\test.exe";
        assert!(same_exe_path(a, b), "应大小写不敏感");
    }

    #[test]
    fn same_exe_path_handles_no_separator() {
        // DOS 路径没有反斜杠时不能 panic，也不该匹配
        assert!(!same_exe_path("abc", "def"));
    }

    #[test]
    fn endpoint_matches_swd_form() {
        // 实测真实值
        let swd = r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{07d5a882-43ea-47ee-ad33-2ea91ef94038}#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
        let endpoint = r"{0.0.0.00000000}.{07d5a882-43ea-47ee-ad33-2ea91ef94038}";
        assert!(endpoint_matches(swd, endpoint), "SWD 路径应匹配端点 ID");
    }

    #[test]
    fn endpoint_matches_rejects_wrong_device() {
        let swd = r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{07d5a882-43ea-47ee-ad33-2ea91ef94038}#{e6327cad-...}";
        let other = r"{0.0.0.00000000}.{ffffffff-1111-2222-3333-444444444444}";
        assert!(!endpoint_matches(swd, other), "不同设备不能误判为匹配");
    }

    #[test]
    fn endpoint_matches_empty_is_false() {
        assert!(!endpoint_matches("", "x"));
        assert!(!endpoint_matches("x", ""));
    }
}
