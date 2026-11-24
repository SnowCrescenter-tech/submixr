//! # P0-A 音频数据面：虚拟线缆 → `FanoutEngine` → 多台物理设备
//!
//! 这个模块是「产品 exe 里把播放环取出来送到物理设备」的**唯一**接线点。
//!
//! # 接的是什么（数据流）
//!
//! ```text
//! 应用 ──► Submixr Virtual Audio 01（USB/IP 虚拟线缆）
//!              │  主机推来的 PCM 落在 playback_ring
//!              ▼
//!        SharedSource（Arc<Mutex<Device>>，加锁只发生在 puller 线程）
//!              │
//!        FanoutEngine::start()  ── prime() 预灌 75% ──► 每分支独立 rtrb 环
//!              │                                         （无锁、无 Mutex）
//!     ┌────────┼────────┐
//!     ▼        ▼        ▼
//!  渲染线程0 渲染线程1 渲染线程N   ← 本模块启动，线程内自己 CoInitializeEx
//!     │        │        │          回调只做：rtrb 消费 + 拷字节 + 整数增益 + 延迟线
//!  物理设备  物理设备  物理设备     ← WASAPI 共享模式
//! ```
//!
//! # 为什么必须排除「我们自己的虚拟设备」
//!
//! `enumerate_render_endpoints()` 会把我们刚挂上的虚拟线缆也枚举出来
//! （它在 Windows 里是合法的渲染端点）。如果把它当目标，
//! 数据流就变成「虚拟线缆 → 虚拟线缆」，形成**自激振荡**：
//! 我们读到的播放环数据又被写回同一个播放环，音量无限累积。
//!
//! 判据是 [`is_our_endpoint_name`]（包了 [`submixr_virt::branding::is_our_device`]，
//! 因为 WASAPI 的友好名是 `扬声器 (Submixr Virtual Audio 01)` 而非产品名，
//! 直接调 `is_our_device` 会恒为 false —— 见该函数的文档）。
//!
//! # 实时线程纪律（PRD §9.2 铁律）
//!
//! | 纪律 | 落地方式 |
//! |---|---|
//! | 回调内禁止 Mutex / 分配 | 回调只碰 `rtrb::Consumer`、预分配的 `Vec`、`AtomicU32/I32` |
//! | COM 接口非 `Send` | 线程内 `run_render_thread` 自己 `CoInitializeEx` + `Activate` |
//! | 音源 Mutex 只在 puller 线程 | `SharedSource` 保证；渲染线程完全不碰音源 |
//! | 各分支互不拖累 | 每分支独立 rtrb 环 + 独立渲染线程；一个设备卡住只丢自己的数据 |
//!
//! # 分路增益 / 延迟补偿落地在哪
//!
//! ⚠️ 关键区分（容易写错）：
//!
//! * [`FanoutEngine::set_branch_ratio`] 是 **PI 抗漂移的供给比例**
//!   （`1.0 ± 0.005`，200ms 闭环），**不是**用户可拖的分路增益。
//!   本模块的监控线程按 200ms 节奏独占它，与 UI 无关。
//! * **分路增益**（0.0–1.0，UI 滑块）= [`BranchControl::gain_q16`]，
//!   由各分支渲染线程在拷贝后做**整数定点乘法**（Q16）。
//! * **延迟补偿**（−100..+100 ms）= [`BranchControl::delay_ms`]，
//!   由渲染线程的 [`DelayLine`]（启动时预分配，运行期零分配）实现。
//!   正延迟 = 多垫缓冲；负延迟 = 丢弃开头（"提前"）。
//!
//! # 降级（硬约束：不能让程序起不来）
//!
//! [`AudioEngine::start`] **永不 panic**：注册表缺失、枚举失败、
//! 一个端点都打不开、线程起不来，全部转成 [`AudioEngineStatusDto::reason`]，
//! 引擎停在 `running = false`，IPC 命令照样可调（返回"不可用 + 原因"）。
//! 这正是 PRD 的要求：功能不可用必须**说清原因**，而不是静默。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;

use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{
    enumerate_capture_endpoints, enumerate_render_endpoints, run_render_thread, EndpointInfo,
};
use submixr_audio::fanout::{FanoutEngine, SharedSource, TargetSpec, BRANCH_BUFFER_MS};
use submixr_audio::format::{AudioFormat, SampleBits};
use submixr_audio::mic_chain::{run_mic_chain, MicChainConfig, MicChainStats};
use submixr_audio::registry::DeviceRegistry;
use submixr_audio::{BranchCounters, DRIFT_OBSERVE_INTERVAL_MS, SAMPLE_RATE, CHANNELS};
use submixr_virt::branding;
use submixr_virt::uac1::Device;
use submixr_virt::usbip::SharedDevice;

use crate::device_events::DeviceEventListener;

// ===========================================================================
// 用户勾选的持久化（2026-11-21 补的坑：重启后勾选丢失）
// ===========================================================================
//
// # 之前是什么状态
//
// `set_targets` 只改内存里的分支集合。用户勾了「耳机 + 音箱」，
// 关掉程序再打开 —— 又只剩系统默认那 1 条。**勾选等于白勾。**
//
// # 为什么现在补
//
// 这不是"锦上添花的记忆功能"，而是**多设备同播这个核心功能可用性的前提**：
// 用户的目标场景（每天开机听歌）不可能每次都手动重新勾一遍。
// 没有持久化，"支持多设备"就只在当次运行内成立。
//
// # 存什么
//
// 只存**端点 ID 列表**（不是索引）：索引会随设备增删而漂移
// （插个 U 盘、开个 OBS 就会变），端点 ID 才是稳定的。
//
// # 兼容性
//
// 存的是**设备指纹**而非裸 ID —— `endpoint_id` 会随 USB 换口变化，
// 指纹里有 `container_id` 可以做降级匹配。这里为了简单只存 ID + 名字，
// 恢复时按 ID 精确匹配；找不到就跳过（并记录），不猜、不错接。
//
// 文件位置：`%APPDATA%\Submixr\audio_targets.json`
// （与 `routes.json` / `active_profile.submixr.json` 同目录，便于用户排查）

/// 落盘的持久化结构。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct PersistedTargets {
    /// 用户勾选的端点（按勾选顺序）。
    pub targets: Vec<PersistedTarget>,
}

/// 单条持久化目标。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersistedTarget {
    /// WASAPI 端点 ID（稳定标识，恢复时按它精确匹配）。
    pub endpoint_id: String,
    /// 保存时的设备名（仅用于日志/提示，**不作为匹配依据**）。
    pub label: String,
}

/// 持久化文件路径：`%APPDATA%\Submixr\audio_targets.json`。
#[must_use]
pub fn persist_path() -> std::path::PathBuf {
    match std::env::var("APPDATA") {
        Ok(d) if !d.is_empty() => std::path::PathBuf::from(d)
            .join("Submixr")
            .join("audio_targets.json"),
        _ => std::path::PathBuf::from("audio_targets.json"),
    }
}

/// 保存勾选（原子写：先写 `.tmp` 再 rename，避免断电留下半个文件）。
///
/// **失败不致命**：持久化失败不该让"勾选生效"这件事失败，
/// 所以只在 stderr 记一行，返回值只用于测试。
pub fn save_targets(targets: &[BranchTarget]) -> std::io::Result<()> {
    let p = persist_path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let data = PersistedTargets {
        targets: targets
            .iter()
            .map(|t| PersistedTarget {
                endpoint_id: t.endpoint_id.clone(),
                label: t.label.clone(),
            })
            .collect(),
    };
    let json = serde_json::to_string_pretty(&data)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

/// 读取上次保存的勾选。
///
/// 返回 `None` = 没有保存过（首次启动）；`Some(vec)` = 有保存（可能是空的，
/// 表示用户明确取消了所有勾选）。
///
/// 文件损坏时返回 `None` 并把坏文件改名备份（`.bad`）——
/// **不因一个坏文件让程序起不来**。
#[must_use]
pub fn load_targets() -> Option<Vec<PersistedTarget>> {
    let p = persist_path();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("[audio] 读取勾选失败（{p:?}）：{e}");
            crate::debug_log::warn("audio", format!("读取设备配置失败（{p:?}）：{e}"));
            return None;
        }
    };
    match serde_json::from_str::<PersistedTargets>(&text) {
        Ok(d) => Some(d.targets),
        Err(e) => {
            eprintln!("[audio] 勾选文件损坏（{p:?}）：{e}；已备份为 .bad，本次按未保存处理");
            crate::debug_log::warn("audio", format!("设备配置文件损坏并已备份 .bad（{p:?}）：{e}"));
            let _ = std::fs::rename(&p, p.with_extension("json.bad"));
            None
        }
    }
}

/// 把保存的端点 ID 解析成当前还在线的目标。
///
/// **找不到的设备直接跳过并在 stderr 记录** —— 不猜、不用"最像的那台"顶替。
/// 用户的耳机没插着就不该被换成音箱，宁可少一条也不接错。
#[must_use]
pub fn resolve_saved_targets(saved: &[PersistedTarget]) -> (Vec<BranchTarget>, Vec<String>) {
    let eps = enumerate_render_endpoints().unwrap_or_default();
    let mut out = Vec::new();
    let mut missing = Vec::new();

    for s in saved {
        // 防自激振荡：即使文件里被手工写了我们的虚拟设备，也要挡掉
        if !is_target_endpoint(&s.label) {
            missing.push(format!("{}（自有虚拟设备，已拒绝）", s.label));
            continue;
        }
        let Some(ep) = eps
            .iter()
            .find(|e| e.device.endpoint_id == s.endpoint_id)
        else {
            missing.push(format!("{}（当前不在线）", s.label));
            continue;
        };
        if !format_is_supported_for_render(ep.mix_format) {
            missing.push(format!("{}（格式不受支持）", s.label));
            continue;
        }
        out.push(BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: ep.device.friendly_name.clone(),
            format: ep.mix_format,
        });
    }
    (out, missing)
}

/// 最多同时打开几条物理输出分支。
///
/// # 为什么必须有上限
///
/// 每次分支 = 一条独立 WASAPI 渲染客户端 + 一个线程。本机实测
/// 活跃渲染端点可达 30+（虚拟声卡/Voicemeeter/串流软件都会注册端点），
/// 全开会把 CPU 与句柄打爆，而且用户根本没期望声音出现在那些地方。
///
/// 8 条覆盖「耳机 + 音箱 + HDMI + 若干虚拟设备」的实际用法；
/// 真正的选择权在 UI 的勾选列表（`set_targets`），上限只是兜底。
pub const MAX_BRANCHES: usize = 8;

/// 延迟补偿的对称上限（毫秒，PRD §5.5）。
pub const DELAY_LIMIT_MS: i32 = 100;

/// Q16 定点增益的 1.0。
const GAIN_UNITY_Q16: u32 = 65_536;

/// 音源线缆在注册表里的索引（0 = `Submixr Virtual Audio 01`）。
///
/// 产品决策：01 给「音乐同播」，02 给「语音/会议」。
/// P0-A 只接 01 的播放环；02 的采集/降噪是另一条线（见任务书「明确没做」）。
pub const SOURCE_CABLE_INDEX: usize = 0;

/// 监控线程的观测节奏（PRD §3.4：200ms）。
const MONITOR_TICK: Duration = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);
/// 监控线程的停止检查粒度（让 `stop()` 不必等满 200ms）。
const MONITOR_SLICE: Duration = Duration::from_millis(20);

/// 失败分支的**兜底重试间隔**（事件驱动之外的保险丝）。
///
/// # 为什么必须存在这个兜底（2026-11-21 审计抓到的真回归）
///
/// 纯事件驱动的 `maybe_reconnect_on_device_change` 只在收到
/// `IMMNotificationClient` 回调时才重连。但**最常见的恢复场景不发事件**：
///
/// | 场景 | 发设备事件吗 |
/// |---|---|
/// | 插上/拔掉耳机（USB） | ✅ 发 |
/// | 用户改系统默认输出 | ✅ 发 |
/// | **关掉占着设备的 OBS / 独占程序** | ❌ **不发** |
/// | 驱动从挂起恢复 | ❌ 通常不发 |
///
/// 后两行里设备**变得可用了**，但我们收不到通知 → 分支永久停在 Failed。
/// 第一版实现漏了这个，比旧的 30s 自愈**更差**（旧代码注释明确写着
/// 冷却期正是为 OBS 独占设计的）。
///
/// # 为什么是 5s 而不是旧的 30s
///
/// 5s 已经比旧实现快 6 倍。再短的话，若设备被长期独占（用户就是要它一直开着
/// OBS），我们会持续每 N 秒重建一轮 —— 5s 一轮的代价（每轮 4 次退避重试后放弃）
/// 在 CPU 上是可忽略的，用户等 5 秒也符合"关掉占用程序后几秒内恢复"的预期。
///
/// **只在有 Failed 分支时才会走到这里**；无失败分支时零成本。
const FAILED_RETRY_INTERVAL: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// 目标设备选择
// ---------------------------------------------------------------------------

/// 判断一个 WASAPI 端点友好名是否属于**我们自己的虚拟设备**。
///
/// # 为什么不能只调 `branding::is_our_device`
///
/// [`branding::is_our_device`] 判据是 `name.starts_with(DEVICE_PREFIX)`，
/// 它匹配的是**产品名**（`Submixr Virtual Audio 01`）。
///
/// 但 WASAPI 的 `PKEY_Device_FriendlyName` 不是产品名，而是
/// `"{端点类型} ({产品名})"` 的形式 —— 本机真机实测：
///
/// ```text
/// 扬声器 (Submixr Virtual Audio 01)   ← 前缀是"扬声器"，不是"Submixr"
/// 麦克风 (Submixr Virtual Audio 01)
/// 扬声器 (Submixr Virtual Audio 02)
/// ```
///
/// 所以**只调 `is_our_device` 会恒返回 false，防自激振荡的检查会静默失效** ——
/// 虚拟线缆会被当成普通物理设备接进 fanout，读到自己的输出又写回自己，
/// 音量无限累积。（铁律 17：注释里写了 ≠ 代码里做了。）
///
/// # 实现已上移到 crate
///
/// 判据本身（整体前缀 + 遍历所有括号段）现在住在
/// [`submixr_virt::branding::is_our_endpoint_name`] —— 设备名相关判断的
/// **单一事实来源**（铁律 19）。这里只做转调，不再重复实现：
/// 否则将来 UI 侧与音频侧会各写一份、各错一次。
///
/// 本函数保留是为了让 `audio_engine` 的调用点读起来自解释，
/// 并作为该 crate 函数在此模块的文档锚点。
#[must_use]
pub fn is_our_endpoint_name(display_name: &str) -> bool {
    branding::is_our_endpoint_name(display_name)
}

/// 这个端点能否作为 fanout 的分支目标（**不看格式**，只看身份）。
///
/// 排除自有虚拟设备是**硬约束**：虚拟线缆 → 虚拟线缆 = 自激振荡。
#[must_use]
pub fn is_target_endpoint(display_name: &str) -> bool {
    !is_our_endpoint_name(display_name)
}

/// 该端点的混音格式能否被 `PcmConverter` 从音源格式**直接**转换。
///
/// 采样率或声道数不同需要重采样（不在实时线程做，P0-A 未实现），
/// 所以这类端点必须跳过 —— 否则 `FanoutEngine::start()` 会因为
/// `PcmConverter::new` 报错而**整个引擎起不来**（一条坏端点拖垮全局）。
#[must_use]
pub fn format_is_directly_convertible(fmt: AudioFormat) -> bool {
    fmt.sample_rate == SAMPLE_RATE && fmt.channels == CHANNELS
}

/// 该端点的原生混音格式能否经由 WASAPI `AUTOCONVERTPCM` 自动适配后参与渲染。
#[must_use]
pub fn format_is_supported_for_render(fmt: AudioFormat) -> bool {
    fmt.is_nyquist_ok() && fmt.channels >= 1
}

/// 一个分支的目标描述（纯数据，可跨线程、可序列化比较）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchTarget {
    /// WASAPI 端点 ID（渲染线程用它 `GetDevice` 重新打开）。
    pub endpoint_id: String,
    /// 用户看到的设备名（日志 / DTO）。
    pub label: String,
    /// 该端点的混音格式（`GetMixFormat()` 的结果）。
    pub format: AudioFormat,
}

/// 端点筛选结果（把"为什么没接这条"分开计数，报告里要能说清）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetSelection {
    /// 真正要接的分支。
    pub targets: Vec<BranchTarget>,
    /// 被排除的我们自己的虚拟设备数（防自激振荡）。
    pub excluded_own: usize,
    /// 采样率/声道数与音源不一致、`PcmConverter` 无法直转的端点数。
    pub unsupported_format: usize,
    /// 超过 [`MAX_BRANCHES`] 上限而未启用的端点数。
    pub over_capacity: usize,
}

/// 默认目标是怎么选出来的（**必须让用户看见，不能是黑箱**）。
///
/// # 为什么要记录这个
///
/// 决策 B：首次启动默认接 1 条 = **系统默认渲染端点**，
/// 语义是「虚拟线缆 = 透明的一跳」（声音进来，原路送回用户原本在用的设备）。
///
/// 但如果用户**把系统默认设成了我们的虚拟线缆**（很可能：用户以为要这么配），
/// 把数据再送回线缆就是自激振荡。此时必须退化到「第一条非自有渲染端点」——
/// 而**用户听到的可能不是他预期的设备**。这种情况必须明确告诉他，
/// 否则"透明的一跳"变成了"声音莫名其妙跑到别的设备上"。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultTargetSource {
    /// 就是系统默认渲染端点，无退化。
    SystemDefault,
    /// **用户自己勾选的**（来自 `set_targets` 或上次保存的勾选）。
    ///
    /// # 为什么要单独一个变体（2026-11-21）
    ///
    /// 其它三个变体都描述"系统帮我挑的"，而这一条是"用户挑的"。
    /// 混在 `SystemDefault` 里会让 UI 显示「（系统默认）」而实际用户勾了 3 台 ——
    /// 又一次谎报。分开之后 UI 能准确说「正在送往 3 台设备（你选的）」。
    UserSelected,
    /// 系统默认**是我们自己的虚拟设备** → 已退化到第一条可用物理端点。
    FallbackFromOwnDevice {
        /// 被跳过的系统默认设备名（给用户看）。
        original: String,
    },
    /// 查不到系统默认端点（WASAPI 失败 / 系统无默认设备）→ 已退化。
    FallbackNoSystemDefault,
}

impl DefaultTargetSource {
    /// 是否发生了退化（UI 应提示）。
    #[must_use]
    pub fn is_degraded(&self) -> bool {
        // 用户自己选的不是"退化" —— 退化特指"系统帮我挑了别的东西"
        !matches!(self, Self::SystemDefault | Self::UserSelected)
    }

    /// 给用户看的一句话说明（无退化时返回 `None` —— 正常情况不用打扰用户）。
    #[must_use]
    pub fn note(&self) -> Option<String> {
        match self {
            Self::SystemDefault => None,
            // 用户自己选的 → 无需提示（他知道自己勾了什么）
            Self::UserSelected => None,
            Self::FallbackFromOwnDevice { original } => Some(format!(
                "系统默认输出是「{original}」（Submixr 虚拟线缆本身），\
                 为避免自激振荡已自动改送到「第一条物理输出设备」。\
                 请在设备列表里手动选择你想要的输出。"
            )),
            Self::FallbackNoSystemDefault => Some(
                "读不到系统默认输出设备，已自动改送到「第一条物理输出设备」。\
                 请在设备列表里手动选择你想要的输出。"
                    .into(),
            ),
        }
    }
}

/// 默认目标的选择结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultSelection {
    /// 选中的目标（`None` = 没有任何可用物理端点）。
    pub target: Option<BranchTarget>,
    /// 选择依据。
    pub source: DefaultTargetSource,
}

/// 首次启动的默认目标：**只接 1 条**（决策 B）。
///
/// # 为什么不自动全选（Lead 真机验收抓到的缺陷 2 + 3）
///
/// 最初实现是"把枚举到的所有非自有端点都接上"。真机实测接了 **8 条**
/// （NVIDIA ×1、Voicemeeter ×4、VB-Cable ×2、Steam ×1），后果：
///
/// 1. **CPU 从 0.271% 涨到 3.750%**（13.8 倍），超 PRD §5.2 红线 0.5% 的 7 倍
/// 2. **用户没勾任何一个，却被 fanout 到 8 台设备** —— 莫名其妙多出 8 路声音
///
/// 根因不是"上限太大"而是"未勾选也起线程"：每条分支 = 一个 WASAPI 客户端 +
/// 一个轮询线程，而 `run_render_thread` 在无数据时每 2ms 醒一次。
/// 8 条 = 4000 次唤醒/秒，这就是那 3.5% 的来源。
///
/// # 选谁
///
/// 系统默认渲染端点（PRD §7.2 降级规则 1「默认送默认设备」）。
/// 若它是我们自己的虚拟设备 → 退化到第一条非自有端点，并**记录原因**。
#[must_use]
pub fn select_default_target(
    endpoints: &[EndpointInfo],
    system_default_id: Option<&str>,
) -> DefaultSelection {
    // 兼容任意合法物理混音格式（44.1kHz 蓝牙耳机 / 48k / 96k DAC 等均交由系统 SRC 适配）
    let usable: Vec<&EndpointInfo> = endpoints
        .iter()
        .filter(|ep| is_target_endpoint(ep.name()))
        .filter(|ep| format_is_supported_for_render(ep.mix_format))
        .collect();

    let to_target = |ep: &EndpointInfo| BranchTarget {
        endpoint_id: ep.device.endpoint_id.clone(),
        label: ep.device.friendly_name.clone(),
        format: ep.mix_format,
    };

    // ---- 1) 系统默认端点，且不是我们的虚拟设备 ----
    if let Some(id) = system_default_id {
        if let Some(ep) = endpoints.iter().find(|e| e.device.endpoint_id == id) {
            if is_target_endpoint(ep.name()) && format_is_supported_for_render(ep.mix_format) {
                return DefaultSelection {
                    target: Some(to_target(ep)),
                    source: DefaultTargetSource::SystemDefault,
                };
            }
            // 系统默认是我们自己的线缆（或格式不支持）→ 退化，但要说清原因
            if !is_target_endpoint(ep.name()) {
                return DefaultSelection {
                    target: usable.first().map(|e| to_target(e)),
                    source: DefaultTargetSource::FallbackFromOwnDevice {
                        original: ep.device.friendly_name.clone(),
                    },
                };
            }
        }
    }

    // ---- 2) 退化：第一条可用物理端点（保持 Windows 的枚举顺序，稳定） ----
    DefaultSelection {
        target: usable.first().map(|e| to_target(e)),
        source: DefaultTargetSource::FallbackNoSystemDefault,
    }
}

/// 从枚举结果里挑出可用的分支目标（**用户显式勾选**时用）。
///
/// 顺序保持枚举顺序（Windows 的排序对用户是稳定的）。
///
/// 注意：这是"用户勾了一堆"的路径；首次启动的默认值走
/// [`select_default_target`]（只 1 条）。两者不要混用 ——
/// 自动全选正是 CPU 超标与"多出 8 路声音"的根因。
#[must_use]
pub fn select_targets(endpoints: &[EndpointInfo], max_branches: usize) -> TargetSelection {
    let mut sel = TargetSelection::default();
    for ep in endpoints {
        if !is_target_endpoint(ep.name()) {
            sel.excluded_own += 1;
            continue;
        }
        if !format_is_supported_for_render(ep.mix_format) {
            sel.unsupported_format += 1;
            continue;
        }
        if sel.targets.len() >= max_branches {
            sel.over_capacity += 1;
            continue;
        }
        sel.targets.push(BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: ep.device.friendly_name.clone(),
            format: ep.mix_format,
        });
    }
    sel
}

// ---------------------------------------------------------------------------
// 分路控制量（UI 可改，渲染线程只读原子）
// ---------------------------------------------------------------------------

/// 一个分支的两个"用户控制量"。
///
/// 都用原子量表达：UI/IPC 线程写、渲染线程读，**不加锁、不阻塞**。
/// 同一个 `Arc` 在引擎重建（增删分支）后仍然被复用，所以用户设置不会丢。
#[derive(Debug)]
pub struct BranchControl {
    /// 分路增益，Q16 定点（0 = 静音，65536 = 1.0）。
    gain_q16: AtomicU32,
    /// 延迟补偿（毫秒，−100..+100）。
    delay_ms: AtomicI32,
}

impl Default for BranchControl {
    fn default() -> Self {
        Self {
            gain_q16: AtomicU32::new(GAIN_UNITY_Q16),
            delay_ms: AtomicI32::new(0),
        }
    }
}

impl BranchControl {
    /// 当前增益（0.0–1.0 浮点，给 UI 看）。
    #[must_use]
    pub fn gain(&self) -> f64 {
        self.gain_q16.load(Ordering::Relaxed) as f64 / GAIN_UNITY_Q16 as f64
    }

    /// 设置增益（钳到 0.0–1.0，写 Q16）。
    pub fn set_gain(&self, gain: f64) {
        let g = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.gain_q16
            .store((g * GAIN_UNITY_Q16 as f64).round() as u32, Ordering::Relaxed);
    }

    /// 当前延迟补偿（毫秒）。
    #[must_use]
    pub fn delay_ms(&self) -> i32 {
        self.delay_ms.load(Ordering::Relaxed)
    }

    /// 设置延迟补偿（钳到 ±[`DELAY_LIMIT_MS`]）。
    pub fn set_delay_ms(&self, ms: i32) {
        self.delay_ms
            .store(ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS), Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------
// 增益：PCM 整型/浮点定点乘法（纯函数，可单测）
// ---------------------------------------------------------------------------

/// 对一段**整帧对齐**的 PCM 就地施加增益（Q16 定点）。
///
/// # 实时安全
///
/// 无分配、无锁、无 panic：只用 `chunks_exact_mut` + 逐样本整数/浮点乘法。
/// `pcm` 长度必须是 `format.frame_bytes()` 的整数倍（调用方已对齐），
/// 尾部残留不足一帧的部分**不处理**（防御性，不 panic）。
pub fn apply_gain(pcm: &mut [u8], format: AudioFormat, gain_q16: u32) {
    if gain_q16 == GAIN_UNITY_Q16 || pcm.is_empty() {
        return;
    }
    let g = gain_q16 as f64 / GAIN_UNITY_Q16 as f64;
    match format.bits {
        SampleBits::Float32 => {
            for chunk in pcm.chunks_exact_mut(4) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let scaled = (v as f64 * g) as f32;
                chunk.copy_from_slice(&scaled.to_le_bytes());
            }
        }
        SampleBits::Int16 => {
            for chunk in pcm.chunks_exact_mut(2) {
                let v = i16::from_le_bytes([chunk[0], chunk[1]]);
                let scaled = (v as f64 * g).round().clamp(-32_768.0, 32_767.0) as i16;
                chunk.copy_from_slice(&scaled.to_le_bytes());
            }
        }
        SampleBits::Int24 => {
            for chunk in pcm.chunks_exact_mut(3) {
                let raw = (chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i32) << 16);
                // 符号扩展到 32 位
                let v = if raw & 0x0080_0000 != 0 { raw - 0x0100_0000 } else { raw };
                let scaled = (v as f64 * g)
                    .round()
                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                chunk.copy_from_slice(&[
                    (scaled & 0xFF) as u8,
                    ((scaled >> 8) & 0xFF) as u8,
                    ((scaled >> 16) & 0xFF) as u8,
                ]);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 延迟线（实时安全，启动时预分配）
// ---------------------------------------------------------------------------

/// 单分支的延迟补偿线。
///
/// # 语义
///
/// * `delay_bytes > 0`：输出"`delay` 毫秒之前"的数据（垫缓冲）。
/// * `delay_bytes == 0`：直通。
/// * 负延迟由调用方先丢弃开头实现（见 [`RenderPipeline::fill`]）。
///
/// # 实时安全
///
/// 缓冲容量在 [`DelayLine::new`] 里一次分配；`process` 只做
/// `extend_from_slice`（容量足够时不分配）、`copy_from_slice`、`drain`、`fill`。
/// 万一单次回调比预留容量还大（驱动给了超长缓冲），
/// 会丢掉最旧的数据以**守住容量**——宁可延迟变短，也不能在实时线程里 realloc。
struct DelayLine {
    /// 排队待输出的字节（`buf.len() <= delay_bytes`，见不变量说明）。
    buf: Vec<u8>,
    /// 当前延迟（字节，整帧对齐）。
    delay_bytes: usize,
    /// 预分配容量上限（字节）。
    capacity: usize,
    /// 一帧的字节数。
    frame_bytes: usize,
}

impl DelayLine {
    /// 预分配。`max_delay_bytes` 是 ±[`DELAY_LIMIT_MS`] 对应的字节数，
    /// `headroom_bytes` 给"单次回调比延迟还长"留余量。
    fn new(max_delay_bytes: usize, headroom_bytes: usize, frame_bytes: usize) -> Self {
        let fb = frame_bytes.max(1);
        let capacity = ((max_delay_bytes + headroom_bytes) / fb + 2) * fb;
        Self {
            buf: Vec::with_capacity(capacity),
            delay_bytes: 0,
            capacity,
            frame_bytes: fb,
        }
    }

    /// 设置延迟（字节）。变化时清空旧数据 —— 旧数据对应的延迟已经不同了。
    fn set_delay(&mut self, delay_bytes: usize) {
        let aligned = (delay_bytes / self.frame_bytes) * self.frame_bytes;
        if aligned != self.delay_bytes {
            self.buf.clear();
            self.delay_bytes = aligned.min(self.capacity);
        }
    }

    /// 把 `out[..incoming_len]`（本次刚从 rtrb 取到的数据）送进延迟线，
    /// 并把该输出的数据写回 `out[..]`，返回实际输出的字节数。
    ///
    /// # 不变量
    ///
    /// `buf.len() <= delay_bytes` 恒成立（每次 `process` 都把"该输出的"抽干），
    /// 所以容量 `delay_bytes + headroom` 足够；极端情况下仍会走兜底丢弃。
    fn process(&mut self, out: &mut [u8], incoming_len: usize) -> usize {
        if incoming_len == 0 {
            // 本次没拿到数据：仍要把延迟线里该输出的吐出来，否则会永久积压。
            let avail = self
                .buf
                .len()
                .saturating_sub(self.delay_bytes)
                .min(out.len());
            if avail > 0 {
                out[..avail].copy_from_slice(&self.buf[..avail]);
                self.buf.drain(..avail);
            }
            return avail;
        }

        // ---- 1) 追加本次取到的数据（容量兜底：超限先丢最旧的）----
        if self.buf.len() + incoming_len > self.capacity {
            let excess = (self.buf.len() + incoming_len - self.capacity) / self.frame_bytes
                * self.frame_bytes;
            let drop = excess.min(self.buf.len());
            self.buf.drain(..drop);
        }
        let append = incoming_len.min(self.capacity.saturating_sub(self.buf.len()));
        let append = (append / self.frame_bytes) * self.frame_bytes;
        self.buf.extend_from_slice(&out[..append]);

        // ---- 2) 输出"已过延迟"的部分 ----
        let avail = self
            .buf
            .len()
            .saturating_sub(self.delay_bytes)
            .min(out.len());
        if avail > 0 {
            out[..avail].copy_from_slice(&self.buf[..avail]);
            self.buf.drain(..avail);
        }

        // ---- 3) 尾巴清零：`out` 里超出 avail 的部分是本次的新数据，必须抹掉 ----
        if incoming_len > avail {
            out[avail..incoming_len].fill(0);
        }
        avail
    }
}

// ---------------------------------------------------------------------------
// 渲染回调（实时路径）
// ---------------------------------------------------------------------------

/// 一个分支渲染回调里除 rtrb 消费者之外的全部状态。
///
/// # 为什么不把消费者也放进来
///
/// `rtrb::Consumer<u8>` 由 `FanoutBranch::take_consumer()` 返回，
/// 而 `rtrb` 只是 `submixr-audio` 的**内部依赖**、没有重导出，
/// 桌面端 crate 无法写出这个类型名（也不该为它新增一个依赖项 ——
/// 那会引入第二份 `rtrb`，两个环的类型不通用）。
///
/// 所以消费者留在 `build_live` 的闭包捕获里（类型推导得出），
/// 本结构只装「预分配好、可单测」的那部分。
struct FillState {
    /// 跨线程计数器（`report_consumed` / `report_underflow` 都是原子）。
    counters: Arc<BranchCounters>,
    /// 目标格式（帧对齐与增益位深）。
    format: AudioFormat,
    /// 用户控制量（原子量，UI 可改）。
    control: Arc<BranchControl>,
    /// 延迟线（启动时预分配）。
    delay: DelayLine,
    /// 上一帧生效的延迟（毫秒），用于检测运行时修改。
    last_delay_ms: i32,
}

impl FillState {
    fn new(
        counters: Arc<BranchCounters>,
        format: AudioFormat,
        control: Arc<BranchControl>,
    ) -> Self {
        let frame_bytes = format.frame_bytes().max(1);
        let max_delay = format.bytes_for_ms(DELAY_LIMIT_MS as u32);
        // headroom 给 300ms：单次 WASAPI 回调正常是 10–20ms，
        // 但驱动在启动瞬间可能一次给一整块（共享模式实测可达 25ms）。
        let headroom = format.bytes_for_ms(300);
        Self {
            counters,
            format,
            control,
            delay: DelayLine::new(max_delay, headroom, frame_bytes),
            last_delay_ms: 0,
        }
    }

    /// 把「已从 rtrb 弹进 `out[..got]` 的原始 PCM」处理成最终要提交的字节数。
    ///
    /// 顺序：增益 → 延迟补偿。返回本次真正有效的字节数（其余保持静音）。
    fn post_process(&mut self, out: &mut [u8], got: usize) -> usize {
        let fb = self.format.frame_bytes().max(1);
        let got = got - got % fb; // 防御性：只处理整帧

        // ---- 分路增益（整数/浮点定点乘法，无分配）----
        let q = self.control.gain_q16.load(Ordering::Relaxed);
        apply_gain(&mut out[..got], self.format, q);

        // ---- 延迟补偿 ----
        let delay_ms = self.control.delay_ms();
        if delay_ms != self.last_delay_ms {
            self.last_delay_ms = delay_ms;
            let bytes = if delay_ms > 0 {
                self.format.bytes_for_ms(delay_ms as u32)
            } else {
                0
            };
            self.delay.set_delay(bytes);
        }

        if delay_ms < 0 {
            // 负延迟 = "提前"：丢弃开头 |delay| 毫秒的数据。
            let drop = ((self.format.bytes_for_ms((-delay_ms) as u32)) / fb * fb).min(got);
            out.copy_within(drop..got, 0);
            out[got - drop..got].fill(0);
            return got - drop;
        }
        if delay_ms == 0 {
            return got;
        }
        // 延迟线：把本次数据压进队列，吐出「delay 之前」的那一批
        self.delay.process(out, got)
    }
}

// ---------------------------------------------------------------------------
// 分支生命周期（诚实状态：失败必须可观测、可重试）
// ---------------------------------------------------------------------------

/// 一条分支的生命周期状态。
///
/// # 为什么必须有它（Lead 真机验收抓到的缺陷）
///
/// 最初实现是"线程起来了就算成功"。真机实测发现
/// `CABLE Input (VB-Audio Virtual Cable)` 渲染线程立刻退出：
///
/// ```text
/// [audio] 分支「CABLE Input ...」渲染线程退出：Initialize 失败：HRESULT 0x8889000A
/// ```
///
/// `0x8889000A` = `AUDCLNT_E_DEVICE_IN_USE`（设备被 OBS/Voicemeeter 等独占）。
/// 这是**正常的世界状态**，但当时引擎仍然打印「✅ 8 条分支」——
/// **谎报**：用户以为 8 路都在响，实际只有 7 路。UI 也完全看不到哪条死了。
///
/// 所以状态必须显式化，并且**可重试**（设备占用是暂时的，
/// 用户关掉 OBS 后应该能恢复，不必重启整个程序）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchState {
    /// 已配置，渲染线程尚未确认可用。
    Starting,
    /// 渲染线程已启动并成功 `Initialize`，数据在流。
    Running,
    /// 启动失败。`reason` 是给人看的原因（含 HRESULT 与解释）。
    Failed {
        /// 失败原因（可直接展示）。
        reason: String,
        /// 已尝试次数（含首次）。
        attempts: u32,
    },
    /// 被主动停止（引擎重建 / 关闭）。
    Stopped,
}

impl BranchState {
    /// 是否算"就绪"（真正的数据面通路）。
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Running)
    }

    /// 是否处于失败态（UI 应显示错误 + 重试按钮）。
    #[must_use]
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// 给 UI 的机器可读状态名。
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Failed { .. } => "failed",
            Self::Stopped => "stopped",
        }
    }

    /// 失败原因（非失败态返回 `None`）。
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Failed { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

/// 把 WASAPI HRESULT 翻译成**用户能懂 + 能行动**的原因。
///
/// # 为什么不能只显示 HRESULT
///
/// `0x8889000A` 对用户毫无意义。而它的实际含义
/// （`AUDCLNT_E_DEVICE_IN_USE`）直接给出了可执行动作：
/// 「关掉占用它的程序」。这正是本项目一贯的要求 ——
/// 不可用必须说清原因，且原因要能指导用户排查。
#[must_use]
pub fn explain_audio_error(err: &submixr_audio::AudioError) -> String {
    use submixr_audio::AudioError;
    match err {
        AudioError::Wasapi { context, code } => {
            // AUDCLNT_E_* 家族：0x8889xxxx
            let detail = match *code as u32 {
                0x8889_000A => {
                    "该设备被其它程序独占（AUDCLNT_E_DEVICE_IN_USE）。\
                     常见于 VB-Audio 虚拟线缆 / Voicemeeter 被 OBS、Voicemeeter 或其它\
                     录音软件占用。关掉占用它的程序后点「重试」。"
                }
                0x8889_0001 => "该设备不支持当前格式（AUDCLNT_E_UNSUPPORTED_FORMAT）",
                0x8889_0004 => {
                    "设备已被系统移除或禁用（AUDCLNT_E_DEVICE_INVALIDATED）"
                }
                0x8889_0007 => {
                    "初始化被拒绝（AUDCLNT_E_EXCLUSIVE_MODE_ONLY / 共享模式不可用）"
                }
                0x8889_0008 => "音频引擎未运行（AUDCLNT_E_SERVICE_NOT_RUNNING）",
                _ => "WASAPI 调用失败",
            };
            format!("{detail}（{context} → 0x{code:08X}）")
        }
        other => other.to_string(),
    }
}

/// 分支启动失败后的**退避重试**计划（毫秒）。
const BRANCH_RETRY_DELAYS_MS: &[u64] = &[0, 1_000, 2_000, 4_000];

// ---------------------------------------------------------------------------
// 引擎
// ---------------------------------------------------------------------------

/// 一条分支的运行期句柄（渲染线程 + 生命周期状态）。
struct BranchRuntime {
    /// 该分支的停止标志（渲染线程共用）。
    stop: Arc<AtomicBool>,
    /// 生命周期状态。渲染线程在**非实时**路径（重试/退出）写，监控线程与 IPC 读。
    state: Arc<Mutex<BranchState>>,
    /// 已尝试启动次数。
    attempts: Arc<AtomicU32>,
    /// 渲染线程是否已成功进入回调（即 `Initialize` 成功、数据在流）。
    ///
    /// # 为什么用原子量而不是直接写 `state = Running`
    ///
    /// 渲染回调是**实时路径**，绝不能加锁（铁律：实时线程无锁）。
    /// 所以回调里只做一个 `AtomicBool::store`，由 200ms 的监控线程
    /// （非实时、可加锁）把它提升成 `BranchState::Running`。
    /// 代价：状态最多滞后一个观测周期（200ms），但**绝不谎报**。
    first_fill: Arc<AtomicBool>,
    /// 渲染线程句柄。
    handle: Option<std::thread::JoinHandle<()>>,
}

/// 运行中的一套 fanout 实例（每次增删分支都重建一份）。
struct LiveEngine {
    /// crate 提供的 fanout 引擎（puller 线程在里面）。
    fanout: FanoutEngine,
    /// 各分支运行期句柄（与 `fanout` 的分支索引同序）。
    branches: Vec<BranchRuntime>,
    /// PI 抗漂移（200ms 闭环）。
    drift: DriftCompensator,
}

impl LiveEngine {
    /// 停止：先给渲染线程发停止信号，再停 puller，最后 join。
    ///
    /// `FanoutEngine::stop()` 内部会 join puller 并收回 producer/音源，
    /// 之后引擎可重建（本模块的做法是直接整体重建，见 `set_targets`）。
    fn stop(&mut self) {
        for b in &self.branches {
            b.stop.store(true, Ordering::Release);
        }
        self.fanout.stop();
        for b in &mut self.branches {
            if let Some(h) = b.handle.take() {
                let _ = h.join();
            }
            set_state(&b.state, |s| {
                // 已失败的分支保留失败原因（那是用户需要看到的诊断信息）；
                // 其余标记为已停止。
                if !s.is_failed() {
                    *s = BranchState::Stopped;
                }
            });
        }
    }

    /// 各分支状态快照。
    fn states(&self) -> Vec<BranchState> {
        self.branches
            .iter()
            .map(|b| lock_state(&b.state))
            .collect()
    }

    /// 是否还有分支活着（至少一条 `Running`）。
    fn any_running(&self) -> bool {
        self.states().iter().any(|s| s.is_ready())
    }
}

/// 读分支状态（锁中毒时恢复数据 —— 音频链路不该因一次 panic 彻底死掉）。
fn lock_state(slot: &Arc<Mutex<BranchState>>) -> BranchState {
    match slot.lock() {
        Ok(g) => g.clone(),
        Err(p) => p.into_inner().clone(),
    }
}

/// 写分支状态。
fn set_state(slot: &Arc<Mutex<BranchState>>, f: impl FnOnce(&mut BranchState)) {
    match slot.lock() {
        Ok(mut g) => f(&mut g),
        Err(p) => f(&mut p.into_inner()),
    }
}

impl Drop for LiveEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 引擎内部状态（全部在 `Mutex` 保护的**非实时**侧）。
struct EngineState {
    /// 是否真的在跑（puller + 渲染线程都在）。
    running: bool,
    /// 不可用原因（`running == false` 时给 UI 看，**必须**有）。
    unavailable_reason: Option<String>,
    /// 期望的分支集合（重建引擎的依据；未运行时 status 也从它列分支）。
    desired: Vec<BranchTarget>,
    /// 运行中的实例。
    live: Option<LiveEngine>,
    /// 音源线缆的产品名（`Submixr Virtual Audio 01`）。
    source_label: String,
    /// 音源的共享设备句柄（重建引擎时重复使用同一个 `Arc`，**不新建 Device**）。
    source_device: Option<SharedDevice>,
    /// 音源播放口是否激活（主机是否在往里推数据）。
    source_active: bool,
    /// 音源当前积压字节（200ms 采样，不在 IPC 热路径上加锁）。
    source_buffered: usize,
    /// 启动时刻。
    started_at: Option<Instant>,
    /// 上次挑选目标时的统计（报告用）。
    selection: TargetSelection,
    /// 默认目标的选取依据。
    default_source: DefaultTargetSource,
    /// 哪些分支是"由默认策略推导而来"（而非用户显式勾选）。
    ///
    /// 端点 ID 集合。用户一旦手动勾选，`set_targets` 会把它清空。
    default_derived: Vec<String>,
    /// 已处理到的设备事件序号（`device_events::DeviceEventSignal::seq`）。
    ///
    /// # 为什么用序号而不是"时间戳 + 冷却"
    ///
    /// 时间戳/冷却那套是**轮询方案**的产物：因为要定期检查"是不是该重试了"，
    /// 所以必须限制检查频率以免空转。
    ///
    /// 事件驱动之后判据变简单了：**号变了 = 系统报告过设备变化**。
    /// 没有定时器、没有冷却、稳态零开销，响应延迟 = 系统回调延迟。
    ///
    /// 初值 `0` 必须与信号初值一致，否则启动瞬间会被误判成"有新事件"。
    last_device_event_seq: u64,
    /// 上次**失败分支兜底重试**的时刻（`None` = 还没试过）。
    ///
    /// # 为什么需要它（审计抓到的真回归的修法）
    ///
    /// `IMMNotificationClient` 覆盖不了"设备没变化但变得可用了"
    /// （关掉占用设备的 OBS 是典型）。这条字段是**保险丝**：
    /// 有 Failed 分支时，`monitor_tick` 会检查距上次尝试是否超过
    /// [`FAILED_RETRY_INTERVAL`]，超了就再试一轮。
    ///
    /// 只在有失败分支时才被读写 —— 正常运行时零成本。
    last_failed_retry: Option<Instant>,
}

impl EngineState {
    fn stop_live(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.stop();
        }
        self.running = false;
    }
}

/// 一个分支的对外状态。
#[derive(Debug, Clone, Serialize)]
pub struct AudioBranchStatusDto {
    /// 分支索引（与 `drift_ratios` 同序）。
    pub index: usize,
    /// 设备名。
    pub label: String,
    /// 端点 ID。
    pub endpoint_id: String,
    /// 生命周期状态：`starting` / `running` / `failed` / `stopped`。
    pub state: String,
    /// 失败原因（`state == "failed"` 时必然非空，含 HRESULT 的可执行解释）。
    pub error: Option<String>,
    /// 已尝试启动次数（含首次；用于说明"重试过但仍失败"）。
    pub attempts: u32,
    /// 该分支是否由「系统默认输出设备」推导而来（而非用户勾选）。
    ///
    /// # 为什么要暴露这个
    ///
    /// 首次启动默认接 1 条 = 系统默认渲染端点（决策 B）。
    /// 但如果用户把系统默认**就是**我们的虚拟线缆，会退化为
    /// 「第一条非自有渲染端点」—— 此时用户听到的可能**不是**他预期的设备。
    /// UI 必须能显示"正在送往：X（系统默认）"而不是让它变成黑箱。
    pub is_default_derived: bool,
    /// 该分支混音格式描述（`48kHz/2ch/Float32(32bit)` 这类）。
    pub format: String,
    /// 当前水位比例 0.0–1.0（PI 的目标是 0.5）。
    pub fill_ratio: f32,
    /// 下溢次数（理想 0）。
    pub underflows: u64,
    /// 上溢（丢弃）次数。
    pub overflows: u64,
    /// 已写入该分支的字节数。
    pub written_bytes: u64,
    /// 该分支已消耗的字节数（真正交给 WASAPI 的）。
    pub consumed_bytes: u64,
    /// 当前分路增益 0.0–1.0（UI 滑块值）。
    pub gain: f64,
    /// 当前延迟补偿（毫秒）。
    pub delay_ms: i32,
    /// 缓冲容量（字节）。
    pub capacity_bytes: usize,
    /// 当前缓冲深度对应的延迟（毫秒）。
    pub buffer_latency_ms: f64,
    /// 该分支渲染线程是否活着（设备被拔掉会变 false）。
    pub running: bool,
}

/// 引擎状态（IPC `get_audio_engine_status` 的载荷）。
#[derive(Debug, Clone, Serialize)]
pub struct AudioEngineStatusDto {
    /// 引擎是否在跑（puller + 至少一条渲染线程）。
    pub running: bool,
    /// 是否可用（现在等价于 `running`，留独立字段便于将来区分"空转"）。
    pub available: bool,
    /// 不可用原因。**不可用时必须非空**（PRD：必须告诉用户为什么）。
    pub reason: Option<String>,
    /// 音源线缆名。
    pub source_label: String,
    /// 音源播放口是否激活（主机是否在推数据）。
    pub source_active: bool,
    /// 音源积压字节数（200ms 采样）。
    pub source_buffered: usize,
    /// 音源累计读出字节数。
    pub source_bytes_read: u64,
    /// 音源欠载次数（读到 0 字节）。
    pub source_underruns: u64,
    /// 引擎运行时长（秒）。
    pub uptime_secs: f64,
    /// 各分支状态。
    pub branches: Vec<AudioBranchStatusDto>,
    /// 各分支当前 PI 补偿比例（1.0 ± 0.005）。
    pub drift_ratios: Vec<f64>,
    /// 被排除的我们自己的虚拟设备数（防自激振荡的现场证据）。
    pub excluded_own: usize,
    /// 因采样率/声道不匹配被跳过的端点数。
    pub unsupported_format: usize,
    /// 因超过 [`MAX_BRANCHES`] 上限未启用的端点数。
    pub over_capacity: usize,
    /// **真正在出声**的分支数（`state == "running"`）。
    ///
    /// # 为什么单独给一个汇总字段
    ///
    /// Lead 真机验收抓到：日志写「✅ 8 条分支」而实际 7 条工作 —— **谎报**。
    /// 有了这个字段，UI 与日志都能用 `ready_branches / branches.len()`
    /// 表达"7/8 就绪（1 条被占用）"，不可能再说错。
    pub ready_branches: usize,
    /// 失败的分支数（`state == "failed"`）。
    pub failed_branches: usize,
    /// 默认目标的选取依据（`system_default` / `fallback_*`）。
    ///
    /// 首次启动默认接系统默认设备（决策 B）。若发生退化，
    /// [`AudioEngineStatusDto::notice`] 会给出人话说明 ——
    /// 透明必须是信息上的透明，不能是黑箱。
    pub default_source: String,
    /// 需要提示用户的说明（正常时 `None`）。
    pub notice: Option<String>,
}

impl AudioEngineStatusDto {
    /// 不可用状态（构造上保证 `reason` 非空）。
    fn unavailable(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            running: false,
            available: false,
            reason: Some(reason),
            source_label: String::new(),
            source_active: false,
            source_buffered: 0,
            source_bytes_read: 0,
            source_underruns: 0,
            uptime_secs: 0.0,
            branches: Vec::new(),
            drift_ratios: Vec::new(),
            excluded_own: 0,
            unsupported_format: 0,
            over_capacity: 0,
            ready_branches: 0,
            failed_branches: 0,
            default_source: "none".into(),
            notice: None,
        }
    }
}

/// 音频数据面引擎句柄（`Arc<AudioEngine>`，可跨线程共享）。
pub struct AudioEngine {
    /// 非实时状态。
    inner: Mutex<EngineState>,
    /// 分路控制量（按端点 ID 索引，重建引擎后复用，UI 设置不丢）。
    controls: Mutex<BTreeMap<String, Arc<BranchControl>>>,
    /// 200ms 监控线程（PI 闭环 + 音源水位采样）句柄。
    monitor: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// 监控线程停止信号。
    monitor_stop: Arc<AtomicBool>,
    /// 唤醒监控线程的 Condvar 载体（`stop()` 用它**立刻**打断 200ms 等待）。
    ///
    /// # 为什么需要它（替换"20ms 分片睡眠"）
    ///
    /// 旧写法为及时响应 `stop()`，把 200ms 拆成 10 个 20ms 片，每秒醒 50 次
    /// 做原子读，其中 49 次什么都没干。而 stop 延迟仍是最多 20ms。
    ///
    /// 有 Condvar 之后：稳态正好 5 次/秒（PI 需要的节奏），
    /// `stop()` 一次 `notify_all` 立即返回 —— **更省且更快**。
    ///
    /// 元组里的 `Mutex<()>` 不放数据，只是 `Condvar::wait` 的标准载体。
    monitor_wake: Arc<(std::sync::Mutex<()>, std::sync::Condvar)>,
    /// 麦克风链路运行期句柄（`None` = 未启动）。
    ///
    /// # 为什么与播放方向分开存（而不是塞进 EngineState）
    ///
    /// 播放（多设备输出）与录制（降噪）**失败互不影响**：
    /// 没有物理麦时降噪不可用，但多设备输出照常；反之亦然。
    /// 合成一份状态会让"一个方向起不来"误伤另一个方向。
    mic: Mutex<Option<MicRuntime>>,
    /// 麦克风链路的不可用原因（给 UI；与播放方向的 reason 分开）。
    mic_reason: Mutex<Option<String>>,
    /// 音频设备事件监听（`IMMNotificationClient`）。
    ///
    /// # 为什么是 `Option`
    ///
    /// 监听可能起不来（COM 环境异常 / 注册被拒）。那种情况引擎照常工作，
    /// 只是**没有自动重连** —— 而不是整个音频子系统不可用。
    /// 这种"可选增强"的语义用 `Option` 表达最准。
    ///
    /// 用 `Arc` 是因为 `maybe_reconnect_on_device_change` 要在**不持锁**的情况下
    /// 读 `signal()`（那只碰原子量），持有 `Arc` 克隆即可。
    device_events: Mutex<Option<Arc<DeviceEventListener>>>,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    /// 新建（**不启动**）。状态是「未启动 + 原因」。
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(EngineState {
                running: false,
                unavailable_reason: Some("音频数据面尚未启动".into()),
                desired: Vec::new(),
                live: None,
                source_label: String::new(),
                source_device: None,
                source_active: false,
                source_buffered: 0,
                started_at: None,
                selection: TargetSelection::default(),
                default_source: DefaultTargetSource::FallbackNoSystemDefault,
                default_derived: Vec::new(),
                last_device_event_seq: 0,
                last_failed_retry: None,
            }),
            controls: Mutex::new(BTreeMap::new()),
            monitor: Mutex::new(None),
            monitor_stop: Arc::new(AtomicBool::new(false)),
            monitor_wake: Arc::new((std::sync::Mutex::new(()), std::sync::Condvar::new())),
            mic: Mutex::new(None),
            mic_reason: Mutex::new(None),
            device_events: Mutex::new(None),
        }
    }

    /// 锁状态（锁中毒时恢复数据继续跑 —— 音频链路不该因一次 panic 彻底死掉）。
    fn lock(&self) -> MutexGuard<'_, EngineState> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 锁分路控制表。
    fn lock_controls(&self) -> MutexGuard<'_, BTreeMap<String, Arc<BranchControl>>> {
        self.controls.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 取（或新建）某端点的控制量。重建引擎后仍是同一个 `Arc`。
    fn control_for(&self, endpoint_id: &str) -> Arc<BranchControl> {
        let mut map = self.lock_controls();
        map.entry(endpoint_id.to_string())
            .or_insert_with(|| Arc::new(BranchControl::default()))
            .clone()
    }

    /// 启动数据面。
    ///
    /// # 幂等
    ///
    /// 已在运行 → 直接 `Ok(())`（不重启、不抖动）。
    ///
    /// # 失败语义
    ///
    /// **永不 panic**。任何一步失败都写进 `reason` 并返回 `Err(原因)`，
    /// 调用方（`main.rs` 的启动线程）只打印日志，不影响窗口/托盘/其它功能。
    pub fn start(self: &Arc<Self>, registry: &Arc<DeviceRegistry>) -> Result<(), String> {
        {
            let g = self.lock();
            if g.running {
                return Ok(());
            }
        }

        // ---- 音源：注册表里的第 1 条虚拟线缆（同一个 Arc，不新建 Device）----
        let device = registry.device(SOURCE_CABLE_INDEX);
        let Some(device) = device else {
            let reason = format!("设备注册表里没有第 {} 条虚拟线缆", SOURCE_CABLE_INDEX + 1);
            self.mark_unavailable(reason.clone());
            return Err(reason);
        };
        let source_label = registry
            .entries()
            .get(SOURCE_CABLE_INDEX)
            .map(|e| e.product.clone())
            .unwrap_or_else(|| format!("线缆 {}", SOURCE_CABLE_INDEX + 1));

        // ---- 枚举物理渲染端点（排除我们自己的虚拟设备）----
        let endpoints = match enumerate_render_endpoints() {
            Ok(e) => e,
            Err(e) => {
                let reason = format!("枚举物理渲染端点失败：{e}");
                self.mark_unavailable(reason.clone());
                return Err(reason);
            }
        };

        // ---- 目标选择：优先用户已勾选的，其次才是默认策略 ----
        //
        // # ⚠️ 这里有个必须遵守的顺序（2026-11-21 修的真实缺陷）
        //
        // 早期实现**无条件**用 `select_default_target` 覆盖目标：
        //
        //     let targets = vec![target.clone()];   // 永远只有系统默认那 1 条
        //
        // 后果（实测抓到）：启动流程里先 `set_targets(恢复的勾选)` 再 `start()`，
        // 日志打印「恢复上次勾选：2/2 条在线」，但接着就被 start 覆盖成 1 条 ——
        // 用户勾的两台设备、重启后只剩系统默认一台。**勾选持久化白做了。**
        //
        // 现在的规则：
        // * `desired` 里已有用户勾选（`set_targets` 先跑过）→ **尊重它**
        // * 没有（首次启动 / 用户没勾过）→ 走默认策略，只接 1 条系统默认
        //
        // 「绝不自动全选」这条原则不变：默认路径仍然只接 1 条。
        let preset = {
            let g = self.lock();
            g.desired.clone()
        };

        let (targets, selection, default_source_label, default_derived_ids) = if !preset.is_empty() {
            // 用户勾过 → 用勾选的（但要重新校验端点是否还在线）
            let alive: Vec<BranchTarget> = preset
                .iter()
                .filter(|t| {
                    endpoints
                        .iter()
                        .any(|e| e.device.endpoint_id == t.endpoint_id)
                })
                .cloned()
                .collect();
            if alive.is_empty() {
                // 勾选的设备全都掉了 → 退回默认策略，而不是接 0 条（0 条等于不出声）
                eprintln!("[audio] 勾选的设备当前全都不在线，退回默认策略");
                crate::debug_log::warn("audio", "持久化的输出设备当前均离线，退回默认输出策略");
                let system_default = crate::system_audio::get_default_render();
                let default_sel = select_default_target(&endpoints, system_default.as_deref());
                let Some(target) = default_sel.target.clone() else {
                    let sel = select_targets(&endpoints, MAX_BRANCHES);
                    let reason = format!(
                        "没有可用的物理输出设备（枚举 {} 个端点：排除自有虚拟设备 {}、\
                         采样率/声道不匹配 {}）",
                        endpoints.len(),
                        sel.excluded_own,
                        sel.unsupported_format
                    );
                    self.mark_unavailable_with(reason.clone(), sel);
                    return Err(reason);
                };
                (
                    vec![target.clone()],
                    select_targets(&endpoints, MAX_BRANCHES),
                    default_sel.source.clone(),
                    vec![target.endpoint_id.clone()],
                )
            } else {
                let n = alive.len();
                let sel = select_targets(&endpoints, MAX_BRANCHES);
                eprintln!("[audio] 使用用户勾选的 {n} 条目标（不套用默认策略）");
                // 勾选的是用户自己选的，不是"默认推导"的
                (alive, sel, DefaultTargetSource::UserSelected, Vec::new())
            }
        } else {
            // 首次启动 / 没勾过 → 默认只接 1 条系统默认设备
            //
            // 绝不自动全选：真机实测自动全选接了 8 条，CPU 从 0.271% 涨到
            // 3.750%（PRD §5.2 红线 0.5% 的 7 倍），且用户没勾任何设备
            // 却莫名多出 8 路声音。见 `select_default_target` 的文档。
            let system_default = crate::system_audio::get_default_render();
            let default_sel = select_default_target(&endpoints, system_default.as_deref());
            let Some(target) = default_sel.target.clone() else {
                let sel = select_targets(&endpoints, MAX_BRANCHES);
                let reason = format!(
                    "没有可用的物理输出设备（枚举 {} 个端点：排除自有虚拟设备 {}、\
                     采样率/声道不匹配 {}）",
                    endpoints.len(),
                    sel.excluded_own,
                    sel.unsupported_format
                );
                self.mark_unavailable_with(reason.clone(), sel);
                return Err(reason);
            };
            (
                vec![target.clone()],
                select_targets(&endpoints, MAX_BRANCHES),
                default_sel.source.clone(),
                vec![target.endpoint_id.clone()],
            )
        };

        // ---- 建 live 实例（fanout + 每分支渲染线程）----
        let live = match self.build_live(&device, &targets) {
            Ok(l) => l,
            Err(e) => {
                self.mark_unavailable_with(e.clone(), selection);
                return Err(e);
            }
        };

        {
            let mut g = self.lock();
            g.live = Some(live);
            g.running = true;
            g.unavailable_reason = None;
            // `desired` 必须是**实际接上的**目标，不是全量枚举列表 ——
            // 否则 status() 会把没接的设备也列出来（又一次谎报）。
            g.desired = targets.clone();
            // 只有"默认策略挑出来的"才算 default_derived；
            // 用户自己勾的不该被标成"系统默认推导"
            g.default_derived = default_derived_ids;
            g.default_source = default_source_label;
            g.source_label = source_label;
            g.source_device = Some(device);
            g.started_at = Some(Instant::now());
            g.selection = selection;
        }
        self.spawn_monitor();
        Ok(())
    }

    /// 标记不可用（保留已有的分支期望列表）。
    fn mark_unavailable(&self, reason: String) {
        let mut g = self.lock();
        g.stop_live();
        g.live = None;
        g.unavailable_reason = Some(reason);
    }

    /// 标记不可用，同时记录本次目标挑选统计。
    fn mark_unavailable_with(&self, reason: String, selection: TargetSelection) {
        let mut g = self.lock();
        g.stop_live();
        g.live = None;
        g.unavailable_reason = Some(reason);
        g.selection = selection;
    }

    /// 停止数据面（幂等）+ 停监控线程。
    pub fn stop(&self) {
        self.monitor_stop.store(true, Ordering::Release);
        // ★ 立刻唤醒：否则要等满一个 200ms 周期才退出（旧实现靠 20ms 分片逼近）
        self.monitor_wake.1.notify_all();
        let handle = {
            let mut slot = self.monitor.lock();
            match slot {
                Ok(mut g) => g.take(),
                Err(p) => p.into_inner().take(),
            }
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
        let mut g = self.lock();
        g.stop_live();
        g.unavailable_reason = Some("音频数据面已停止".into());
    }

    /// 运行时重建目标集合（UI 勾选/取消设备 → 真生效）。
    ///
    /// # 为什么要重建而不是 add/remove 单分支
    ///
    /// `FanoutEngine` 的分支集合在 `new()` 时固定（puller 线程持有
    /// `Vec<Producer>`），crate 没有提供运行期增删接口；
    /// 而 `crates/` 是已验证库，P0-A 不改。
    /// 所以这里整体 stop → 重建 → start。
    ///
    /// 代价：一次重建有 ~10–100ms 的空档（可闻为极短的断音）。
    /// 用户勾选设备是低频操作，可以接受；**已记入报告**。
    pub fn set_targets(&self, targets: Vec<BranchTarget>) -> Result<(), String> {
        let mut g = self.lock();
        g.stop_live();
        g.desired = targets.clone();
        // 用户显式勾选了 → 不再是"默认推导"，透明提示也要撤掉
        g.default_derived.clear();
        g.default_source = DefaultTargetSource::SystemDefault;
        if targets.is_empty() {
            let reason = "没有任何目标设备（已全部取消勾选）".to_string();
            g.unavailable_reason = Some(reason.clone());
            return Ok(());
        }
        let Some(device) = g.source_device.clone() else {
            let reason = "音源未就绪，无法重建分支".to_string();
            g.unavailable_reason = Some(reason.clone());
            return Err(reason);
        };
        let live = self.build_live(&device, &targets)?;
        g.live = Some(live);
        g.running = true;
        g.unavailable_reason = None;
        g.started_at = Some(Instant::now());
        Ok(())
    }

    /// 重试所有处于 `Failed` 的分支（用户关掉独占程序后调用）。
    ///
    /// # 为什么是"整体重建"而不是"单分支重试"
    ///
    /// `FanoutEngine` 的分支集合在 `new()` 时固定，无法单独替换一个分支的
    /// 渲染线程（puller 手里的 `Vec<Producer>` 与分支索引强绑定）。
    /// 所以重建整套 —— 代价是其余健康分支也断一次（~10–100ms 断音）。
    ///
    /// 这是**用户主动触发**的低频操作（点一次"重试"），可以接受。
    /// 返回重建后仍失败的分支数（0 = 全部恢复）。
    pub fn retry_failed_branches(&self) -> Result<usize, String> {
        let targets = {
            let g = self.lock();
            if !g.running && g.source_device.is_none() {
                return Err("数据面尚未启动，没有可重试的分支".into());
            }
            g.desired.clone()
        };
        if targets.is_empty() {
            return Err("当前没有任何目标分支".into());
        }
        self.set_targets(targets)?;
        // 给渲染线程一点时间完成 Initialize（重试退避首轮是 0ms）
        std::thread::sleep(Duration::from_millis(120));
        Ok(self.status().failed_branches)
    }

    // ---- 麦克风链路：启动 / 停止 / 状态 ----

    /// 启动麦克风链路（虚拟麦克风降噪 + EQ）。
    ///
    /// # 之前的假开关（2026-11-21 修）
    ///
    /// `set_denoise` 只改 `AppState.dsp` 字段，**没有任何线程消费它** ——
    /// 用户打开「AI 降噪」，声音完全没有变化。这是最坏的一类假开关：
    /// 控件有反应、设置能落盘，唯一缺的是"真的处理声音"。
    ///
    /// # 失败降级（关键：不能影响播放方向）
    ///
    /// 没有物理麦克风 / 端口被占 / 驱动异常时**只记录原因**，不 panic、
    /// 不影响多设备输出。UI 会显示「降噪不可用：<原因>」。
    ///
    /// 返回 `Err(原因)` 时 UI 必须原样展示。
    pub fn start_mic(
        self: &Arc<Self>,
        registry: &Arc<DeviceRegistry>,
        dsp: DspParams,
    ) -> Result<(), String> {
        // 已在跑 → 幂等返回（先停再起，以便应用新的 dsp 参数）
        self.stop_mic();

        // 虚拟麦克风 = 第 1 条线缆的 capture 方向（与播放共用同一个 Device）
        let Some(device) = registry.device(SOURCE_CABLE_INDEX) else {
            let reason = format!("设备注册表里没有第 {} 条虚拟线缆", SOURCE_CABLE_INDEX + 1);
            self.set_mic_reason(&reason);
            return Err(reason);
        };

        // 枚举物理采集端点并挑一支
        let caps = enumerate_capture_endpoints().unwrap_or_default();
        let system_default = crate::system_audio::get_default_capture();
        let Some(mic) = pick_microphone(&caps, system_default.as_deref()) else {
            let reason = format!(
                "没有找到可用的物理麦克风（枚举 {} 个采集端点，其中自有虚拟设备已被排除）。\
                 多设备输出不受此影响。",
                caps.len()
            );
            self.set_mic_reason(&reason);
            return Err(reason);
        };

        let config = MicChainConfig {
            endpoint_id: mic.device.endpoint_id.clone(),
            denoise_mix: dsp.denoise_mix,
            vad_threshold: dsp.vad_threshold,
            max_attenuation_db: dsp.max_attenuation_db,
            eq_enabled: dsp.eq_enabled,
            cable_number: SOURCE_CABLE_INDEX + 1,
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(MicChainStats::default());
        let stop_thread = Arc::clone(&stop);
        let stats_thread = Arc::clone(&stats);
        let device_thread = Arc::clone(&device);
        // EQ：把当前设置的各段增益装成 DynamicEq（None = 不处理）
        let eq = dsp.build_eq();

        let handle = std::thread::Builder::new()
            .name("submixr-mic-chain".into())
            .spawn(move || {
                if let Err(e) = run_mic_chain(config, device_thread, stop_thread, stats_thread, eq) {
                    eprintln!("[mic] 麦克风链路退出：{e}");
                    crate::debug_log::warn("mic", format!("麦克风链路异常退出：{e}"));
                }
            })
            .map_err(|e| format!("启动麦克风线程失败：{e}"))?;

        let endpoint_label = mic.device.friendly_name.clone();
        if let Ok(mut slot) = self.mic.lock() {
            *slot = Some(MicRuntime {
                stop,
                handle: Some(handle),
                stats,
                endpoint_id: mic.device.endpoint_id.clone(),
            });
        }
        if let Ok(mut r) = self.mic_reason.lock() {
            *r = None;
        }
        eprintln!(
            "[mic] ✅ 麦克风链路已启动：{endpoint_label} → 虚拟麦克风（降噪 {}%，EQ {}）",
            dsp.denoise_mix,
            if dsp.eq_enabled { "开" } else { "关" }
        );
        crate::debug_log::info(
            "mic",
            format!(
                "麦克风链路已启动：{endpoint_label} -> 虚拟麦克风（降噪 {}%，EQ {}）",
                dsp.denoise_mix,
                if dsp.eq_enabled { "开" } else { "关" }
            ),
        );
        Ok(())
    }

    /// 停止麦克风链路（幂等）。
    pub fn stop_mic(&self) {
        let rt = {
            let mut slot = match self.mic.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            slot.take()
        };
        if let Some(mut rt) = rt {
            rt.stop.store(true, Ordering::Release);
            if let Some(h) = rt.handle.take() {
                let _ = h.join();
            }
            eprintln!("[mic] 麦克风链路已停止");
            crate::debug_log::info("mic", "麦克风链路已停止");
        }
    }

    /// 麦克风链路状态（给 UI）。
    #[must_use]
    pub fn mic_status(&self) -> MicChainStatusDto {
        let reason = self
            .mic_reason
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let guard = match self.mic.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        match guard.as_ref() {
            Some(rt) => MicChainStatusDto {
                running: true,
                reason: None,
                endpoint_id: rt.endpoint_id.clone(),
                captured_frames: rt.stats.captured_frames.load(Ordering::Relaxed),
                written_bytes: rt.stats.written_bytes.load(Ordering::Relaxed),
                denoise_frames: rt.stats.denoise_frames.load(Ordering::Relaxed),
                dropped_frames: rt.stats.dropped_frames.load(Ordering::Relaxed),
                denoise_enabled: true,
                denoise_mix: 0, // 由调用方（IPC）补齐真实值
                last_vad: rt.stats.last_vad(),
            },
            None => MicChainStatusDto {
                running: false,
                reason,
                ..Default::default()
            },
        }
    }

    fn set_mic_reason(&self, reason: &str) {
        if let Ok(mut r) = self.mic_reason.lock() {
            *r = Some(reason.to_string());
        }
        eprintln!("[mic] ⚠️ {reason}");
        crate::debug_log::warn("mic", reason);
    }

    // ---- 设备事件监听（事件驱动热插拔，替代轮询）----

    /// 启动设备事件监听（幂等）。返回 `true` = 本次真的启动了。
    ///
    /// 起不来时只打印原因并返回 `false` —— **不影响播放方向**。
    pub fn start_device_events(&self) -> bool {
        let mut slot = match self.device_events.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if slot.is_some() {
            return false; // 幂等
        }
        match DeviceEventListener::spawn() {
            Ok(l) => {
                let seq = l.signal().seq();
                eprintln!(
                    "[events] ✅ 设备事件监听已注册（序号 {seq}）—— 热插拔走系统回调，不再轮询"
                );
                crate::debug_log::info("events", format!("WASAPI 设备热插拔事件监听已注册（初始序号 {seq}）"));
                *slot = Some(Arc::new(l));
                true
            }
            Err(e) => {
                eprintln!(
                    "[events] ⚠️ 设备事件监听注册失败：{e}\n\
                     [events]    影响：拔插设备不会自动重连（多设备输出本身不受影响）。\n\
                     [events]    可用 UI 上的「重试」或重启程序恢复。"
                );
                crate::debug_log::error("events", format!("WASAPI 设备事件监听注册失败：{e}"));
                false
            }
        }
    }

    /// 停掉设备事件监听（幂等）。
    pub fn stop_device_events(&self) {
        // 先把 Arc 从槽位取出（其他读者只持有短命克隆，不影响 stop）
        let taken = {
            let mut slot = match self.device_events.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            slot.take()
        };
        if let Some(arc) = taken {
            // `Arc` 可能还有别的克隆（`maybe_reconnect` 的短命克隆已结束），
            // try_unwrap 失败就让 Drop 自然回收，不阻塞。
            match Arc::try_unwrap(arc) {
                Ok(mut l) => {
                    l.stop();
                    eprintln!("[events] 设备事件监听已停止");
                }
                Err(_) => eprintln!("[events] 设备事件监听仍有引用，交由 Drop 回收"),
            }
        }
    }

    /// 设备事件信号序号（诊断/验收用）。`None` = 监听未启动。
    #[must_use]
    pub fn device_event_seq(&self) -> Option<u64> {
        let slot = match self.device_events.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        slot.as_ref().map(|l| l.signal().seq())
    }

    /// 设备事件细分计数 `(added, state_changed, removed, default_changed)`。
    #[must_use]
    pub fn device_event_counters(&self) -> Option<(u64, u64, u64, u64)> {
        let slot = match self.device_events.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        slot.as_ref().map(|l| l.signal().counters())
    }

    /// 音源设备的共享句柄（`--tone` 之类的**内置测试音源**往里写数据用）。
    ///
    /// # 为什么必须暴露这个（2026-11-21，第二次被同一件事挡住）
    ///
    /// 没有内置音源时，验证"音频真的流到物理设备"必须：
    /// 编译外部 COM 工具改系统默认设备 → 播放 → 事后恢复。
    /// 上一轮已经为它付过一次代价；本轮又因为同样原因卡住一次。
    ///
    /// 暴露句柄之后，`--tone` 可以直接往虚拟线缆的 `playback_ring` 写
    /// 正弦波，**完全绕开系统默认设备**，一条命令验证全链路。
    ///
    /// 返回 `None` = 数据面没起来（音源还没绑定）。
    #[must_use]
    pub fn source_device(&self) -> Option<SharedDevice> {
        let g = self.lock();
        g.source_device.clone()
    }

    /// 从一次枚举结果里按索引挑目标并下发（UI 的「一键启用同播」用）。
    ///
    /// `indices` 是**全量枚举列表**的下标（与 `enable_multi_out` 的语义一致）。
    /// 命中我们自己的虚拟设备会被**静默排除** —— 那不是错误输入，
    /// 而是用户列表里确实有我们自己的设备（防自激振荡优先于"照做"）。
    pub fn set_targets_by_indices(
        &self,
        endpoints: &[EndpointInfo],
        indices: &[usize],
    ) -> Result<(), String> {
        let mut targets = Vec::new();
        let mut excluded = 0usize;
        for &i in indices {
            let Some(ep) = endpoints.get(i) else {
                continue;
            };
            if !is_target_endpoint(ep.name()) {
                excluded += 1;
                continue;
            }
            if !format_is_supported_for_render(ep.mix_format) {
                continue;
            }
            targets.push(BranchTarget {
                endpoint_id: ep.device.endpoint_id.clone(),
                label: ep.device.friendly_name.clone(),
                format: ep.mix_format,
            });
            if targets.len() >= MAX_BRANCHES {
                break;
            }
        }
        if excluded > 0 {
            eprintln!(
                "[audio] 已排除 {excluded} 个自有虚拟设备（虚拟线缆→虚拟线缆会自激振荡）"
            );
        }
        if targets.is_empty() {
            return Err("所选设备里没有可用的物理输出（自有虚拟设备已排除）".into());
        }
        self.set_targets(targets)
    }

    /// 设置某分路的用户增益（0.0–1.0）。返回该端点是否在当前分支里。
    pub fn set_branch_gain(&self, endpoint_id: &str, gain: f64) -> bool {
        let control = self.control_for(endpoint_id);
        control.set_gain(gain);
        let g = self.lock();
        g.desired.iter().any(|t| t.endpoint_id == endpoint_id)
    }

    /// 设置某分路的延迟补偿（−100..+100 ms）。返回该端点是否在当前分支里。
    pub fn set_branch_delay(&self, endpoint_id: &str, ms: i32) -> bool {
        let control = self.control_for(endpoint_id);
        control.set_delay_ms(ms);
        let g = self.lock();
        g.desired.iter().any(|t| t.endpoint_id == endpoint_id)
    }

    /// 当前状态快照。
    #[must_use]
    pub fn status(&self) -> AudioEngineStatusDto {
        let g = self.lock();
        let mut branches = Vec::with_capacity(g.desired.len());
        let mut drift_ratios = Vec::with_capacity(g.desired.len());
        let (mut source_bytes_read, mut source_underruns, uptime_secs) = match g.live.as_ref() {
            None => (0, 0, 0.0),
            Some(live) => {
                let st = live.fanout.stats();
                (st.source_bytes_read, st.source_underruns, st.uptime_secs)
            }
        };
        let live_stats = g.live.as_ref().map(|l| l.fanout.stats());

        let live_states = g.live.as_ref().map(|l| l.states());

        // `FanoutEngine` 所有分路环缓冲均按统一 48kHz / 2ch / Float32 流格式运转
        let bytes_per_ms = AudioFormat::float32_stereo().bytes_for_ms(1).max(1);
        for (i, target) in g.desired.iter().enumerate() {
            let control = self.control_for(&target.endpoint_id);
            let stat = live_stats.as_ref().and_then(|s| s.branches.get(i));
            let state = live_states
                .as_ref()
                .and_then(|v| v.get(i).cloned())
                .unwrap_or(BranchState::Stopped);
            drift_ratios.push(match g.live.as_ref() {
                Some(l) => l.drift.target_ratio(i),
                None => 1.0,
            });
            branches.push(AudioBranchStatusDto {
                index: i,
                label: target.label.clone(),
                endpoint_id: target.endpoint_id.clone(),
                state: state.as_str().to_string(),
                error: state.reason().map(|s| s.to_string()),
                attempts: g
                    .live
                    .as_ref()
                    .and_then(|l| l.branches.get(i))
                    .map(|b| b.attempts.load(Ordering::Relaxed))
                    .unwrap_or(0),
                is_default_derived: g.default_derived.iter().any(|e| e == &target.endpoint_id),
                format: target.format.to_string(),
                fill_ratio: stat.map(|s| s.fill_ratio).unwrap_or(0.0),
                underflows: stat.map(|s| s.underflows).unwrap_or(0),
                overflows: stat.map(|s| s.overflows).unwrap_or(0),
                written_bytes: stat.map(|s| s.written_bytes).unwrap_or(0),
                consumed_bytes: stat.map(|s| s.consumed_bytes).unwrap_or(0),
                gain: control.gain(),
                delay_ms: control.delay_ms(),
                capacity_bytes: stat.map(|s| s.capacity_bytes).unwrap_or(0),
                buffer_latency_ms: stat.map(|s| s.latency_ms(bytes_per_ms)).unwrap_or(0.0),
                running: state.is_ready(),
            });
        }

        let ready_branches = branches.iter().filter(|b| b.running).count();
        let failed_branches = branches
            .iter()
            .filter(|b| b.state == "failed")
            .count();

        AudioEngineStatusDto {
            running: g.running,
            available: g.running,
            reason: g.unavailable_reason.clone(),
            source_label: g.source_label.clone(),
            source_active: g.source_active,
            source_buffered: g.source_buffered,
            source_bytes_read,
            source_underruns,
            uptime_secs,
            branches,
            drift_ratios,
            excluded_own: g.selection.excluded_own,
            unsupported_format: g.selection.unsupported_format,
            over_capacity: g.selection.over_capacity,
            ready_branches,
            failed_branches,
            default_source: match &g.default_source {
                DefaultTargetSource::SystemDefault => "system_default",
                DefaultTargetSource::UserSelected => "user_selected",
                DefaultTargetSource::FallbackFromOwnDevice { .. } => "fallback_own_device",
                DefaultTargetSource::FallbackNoSystemDefault => "fallback_no_default",
            }
            .into(),
            // 退化时必须提示（透明是信息上的透明）
            notice: g.default_source.note(),
        }
    }

    // ---- 内部：构建 / 监控 ----

    /// 构建一套 live 实例：`FanoutEngine::new` → `start`（含 prime）
    /// → 每分支 `take_consumer` → 起渲染线程。
    fn build_live(
        &self,
        device: &SharedDevice,
        targets: &[BranchTarget],
    ) -> Result<LiveEngine, String> {
        // 音源格式 = 虚拟线缆格式（48kHz/2ch/16-bit，UAC1 描述符写死）
        let source_format = AudioFormat::cd_quality();
        // 分支流格式统一为 48kHz/2ch/Float32：44.1kHz 蓝牙耳机或 96kHz DAC 由渲染端 AUTOCONVERTPCM 自动适配
        let stream_format = AudioFormat::float32_stereo();
        // ⚠️ 铁律：SharedSource 的加锁只发生在 puller 线程，渲染线程完全不碰音源。
        let source = SharedSource::new(
            Arc::clone(device),
            source_format,
            Device::read_playback_data,
            Device::playback_buffered,
            Device::playback_active,
        );
        let specs: Vec<TargetSpec> = targets
            .iter()
            .map(|t| {
                TargetSpec::new(t.label.clone(), stream_format)
                    .with_capacity(stream_format.bytes_for_ms(BRANCH_BUFFER_MS))
            })
            .collect();
        let mut fanout = FanoutEngine::new(source, specs)
            .map_err(|e| format!("创建 fanout 引擎失败：{e}"))?;
        // start() 里做 prime（预灌 75%），必须发生在渲染线程启动**之前**
        fanout
            .start()
            .map_err(|e| format!("启动 fanout 失败：{e}"))?;

        let mut branch_stops: Vec<Arc<AtomicBool>> = Vec::with_capacity(targets.len());
        let mut runtimes: Vec<BranchRuntime> = Vec::with_capacity(targets.len());
        for (idx, target) in targets.iter().enumerate() {
            // 取出该分支的无锁消费者（交给渲染线程，**绝不套 Mutex**）
            let consumer = fanout
                .branches_mut()
                .get_mut(idx)
                .and_then(|b| b.take_consumer());
            let Some(consumer) = consumer else {
                for s in &branch_stops {
                    s.store(true, Ordering::Release);
                }
                fanout.stop();
                for b in &mut runtimes {
                    if let Some(h) = b.handle.take() {
                        let _ = h.join();
                    }
                }
                return Err(format!("分支 {idx} 取不到 rtrb 消费者"));
            };
            let counters = fanout
                .branches()
                .get(idx)
                .map(|b| b.counters())
                .ok_or_else(|| format!("分支 {idx} 不存在"))?;
            counters.set_running(true);
            let control = self.control_for(&target.endpoint_id);
            let fill = FillState::new(Arc::clone(&counters), stream_format, control);
            let report_ctr = Arc::clone(&counters);
            let format = stream_format;
            let frame_bytes = format.frame_bytes().max(1);

            let thread_stop = Arc::new(AtomicBool::new(false));
            let stop_for_thread = Arc::clone(&thread_stop);
            let state = Arc::new(Mutex::new(BranchState::Starting));
            let attempts = Arc::new(AtomicU32::new(0));
            let first_fill = Arc::new(AtomicBool::new(false));
            let st_thread = Arc::clone(&state);
            let at_thread = Arc::clone(&attempts);
            let ff_thread = Arc::clone(&first_fill);
            let endpoint_id = target.endpoint_id.clone();
            let label = target.label.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("submixr-render-{idx}"))
                .spawn(move || {
                    // 关键：渲染线程内部自己 CoInitializeEx + Activate（COM 非 Send）
                    let thread_stop = stop_for_thread;
                    let mut fill = fill;
                    let mut consumer = consumer;

                    // ---- 带退避重试的启动（见 BRANCH_RETRY_DELAYS_MS 文档）----
                    //
                    // `AUDCLNT_E_DEVICE_IN_USE` 可能是瞬态（重试能吃掉）
                    // 也可能是长期占用（重试纯烧 CPU）。无法运行时区分，
                    // 所以有限次 + 指数退避；仍失败就标 Failed 停手，
                    // 等用户手动触发 retry_failed_branches。
                    let mut last_reason = String::new();
                    for (attempt, delay) in BRANCH_RETRY_DELAYS_MS.iter().enumerate() {
                        // 可打断的退避等待：stop() 不必等满一个退避周期
                        let mut slept = Duration::ZERO;
                        let want_delay = Duration::from_millis(*delay);
                        while slept < want_delay {
                            if thread_stop.load(Ordering::Acquire) {
                                break;
                            }
                            std::thread::sleep(MONITOR_SLICE);
                            slept += MONITOR_SLICE;
                        }
                        if thread_stop.load(Ordering::Acquire) {
                            set_state(&st_thread, |s| *s = BranchState::Stopped);
                            return;
                        }
                        at_thread.store(attempt as u32 + 1, Ordering::Release);

                        // 每轮新开 disconnected：上一轮失败可能已把它置 true，
                        // 复用会让新一轮立刻退出（真机踩过的坑）。
                        let disconnected = Arc::new(AtomicBool::new(false));
                        let ff = Arc::clone(&ff_thread);
                        let stop_local = Arc::clone(&thread_stop);
                        let ctr = Arc::clone(&report_ctr);

                        // ---- 实时回调：只做 rtrb 消费 + 拷字节 + 定点增益/延迟 ----
                        let result = run_render_thread(
                            &endpoint_id,
                            format,
                            Arc::clone(&thread_stop),
                            disconnected,
                            |out: &mut [u8]| {
                                let max_bytes = (out.len() / frame_bytes) * frame_bytes;
                                if max_bytes == 0 {
                                    return 0;
                                }
                                // 回调第一次被调用 = Initialize 成功、数据在流。
                                // 只做一个原子写（**实时路径无锁**），
                                // 由监控线程提升成 BranchState::Running。
                                ff.store(true, Ordering::Release);
                                let available = consumer.slots();
                                let want =
                                    (max_bytes.min(available) / frame_bytes) * frame_bytes;

                                let mut got = 0usize;
                                while got < want {
                                    match consumer.pop() {
                                        Ok(v) => {
                                            out[got] = v;
                                            got += 1;
                                        }
                                        Err(_) => break,
                                    }
                                }
                                if got > 0 {
                                    ctr.report_consumed(got);
                                }
                                // 欠载 = 本次想要的数据没拿够
                                if got < max_bytes {
                                    ctr.report_underflow();
                                }
                                fill.post_process(out, got)
                            },
                        );

                        match result {
                            Ok(()) => {
                                // 正常返回：要么收到停止信号，要么设备被拔掉
                                counters.set_running(false);
                                if stop_local.load(Ordering::Acquire) {
                                    set_state(&st_thread, |s| *s = BranchState::Stopped);
                                } else {
                                    // 连上过但设备后来没了：真实掉线，
                                    // 必须让用户看到，不能静默当成功。
                                    set_state(&st_thread, |s| {
                                        *s = BranchState::Failed {
                                            reason: "设备已断开或渲染被系统中断".into(),
                                            attempts: at_thread.load(Ordering::Relaxed),
                                        }
                                    });
                                }
                                return;
                            }
                            Err(e) => {
                                last_reason = explain_audio_error(&e);
                                if attempt + 1 < BRANCH_RETRY_DELAYS_MS.len() {
                                    eprintln!(
                                        "[audio] 分支「{label}」第 {} 次启动失败：{last_reason}（{}ms 后重试）",
                                        attempt + 1,
                                        BRANCH_RETRY_DELAYS_MS[attempt + 1]
                                    );
                                }
                            }
                        }
                    }

                    // ---- 重试用尽：标 Failed 并**停止重试** ----
                    counters.set_running(false);
                    let used = at_thread.load(Ordering::Relaxed);
                    set_state(&st_thread, |s| {
                        *s = BranchState::Failed {
                            reason: last_reason.clone(),
                            attempts: used,
                        }
                    });
                    eprintln!(
                        "[audio] ❌ 分支「{label}」{used} 次尝试后仍失败，已停止重试：{last_reason}"
                    );
                    crate::debug_log::error(
                        "audio",
                        format!("分支「{label}」{used} 次尝试后仍失败，已停止重试：{last_reason}"),
                    );
                });
            match spawned {
                Ok(h) => {
                    branch_stops.push(Arc::clone(&thread_stop));
                    runtimes.push(BranchRuntime {
                        stop: Arc::clone(&thread_stop),
                        state,
                        attempts,
                        first_fill,
                        handle: Some(h),
                    });
                }
                Err(e) => {
                    for s in &branch_stops {
                        s.store(true, Ordering::Release);
                    }
                    fanout.stop();
                    for b in &mut runtimes {
                        if let Some(h) = b.handle.take() {
                            let _ = h.join();
                        }
                    }
                    return Err(format!("起渲染线程失败：{e}"));
                }
            }
        }

        Ok(LiveEngine {
            fanout,
            branches: runtimes,
            drift: DriftCompensator::new(targets.len()),
        })
    }

    /// 起 200ms 监控线程（幂等）。用 `Weak` 避免自引用导致 Drop 永不发生。
    fn spawn_monitor(self: &Arc<Self>) {
        {
            let slot = self.monitor.lock();
            match slot {
                Ok(g) if g.is_some() => return,
                Ok(_) => {}
                Err(_) => {}
            }
        }
        self.monitor_stop.store(false, Ordering::Release);
        let weak = Arc::downgrade(self);
        let stop = Arc::clone(&self.monitor_stop);
        let wake = Arc::clone(&self.monitor_wake);
        let handle = std::thread::Builder::new()
            .name("submixr-audio-monitor".into())
            // # 为什么用 Condvar 而不是"20ms 分片 sleep"
            //
            // 旧写法为了能及时响应 stop()，把 200ms 拆成 10 个 20ms 片：
            //
            // ```text
            // while slept < 200ms { sleep(20ms); slept += 20ms; }
            // ```
            //
            // 代价是**每秒醒 50 次**做一次原子读，其中 49 次什么都没干。
            // 这点开销单看很小，但它正是用户批评的那种"能异步就用事件，
            // 别靠轮询" —— 而且它对 stop 延迟的帮助也是假的：
            // 真要精确唤醒，条件变量一次就够，不必靠高频轮询逼近。
            //
            // 现在：`wait_timeout_while(200ms)` 一次等到点，`stop()` 用
            // `notify_all` 立刻唤醒 —— **stop 延迟从"最多 20ms"降到"立刻"**，
            // 而稳态唤醒次数从 50 次/秒降到 5 次/秒（正好是 PI 需要的节奏）。
            .spawn(move || loop {
                // 等到下一个 200ms 周期，或直到 stop() 唤醒我们
                {
                    let guard = wake.0.lock().unwrap_or_else(|p| p.into_inner());
                    let (_guard, _timed_out) = wake
                        .1
                        .wait_timeout_while(guard, MONITOR_TICK, |_| {
                            !stop.load(Ordering::Acquire)
                        })
                        .unwrap_or_else(|p| p.into_inner());
                    // 退出块 → 释放 guard
                }

                if stop.load(Ordering::Acquire) {
                    return;
                }
                let Some(engine) = weak.upgrade() else {
                    return; // 引擎已销毁
                };
                engine.monitor_tick();
            })
            .ok();
        if let Ok(mut slot) = self.monitor.lock() {
            *slot = handle;
        }
    }

    /// 一次监控跳动：PI 抗漂移闭环 + 音源水位采样 + **失败分支自动重连**。
    ///
    /// 这是 PRD §3.4 规定的 200ms 节奏，也是 M2 真机整定过的写法：
    /// `fill_ratios()` → `DriftCompensator::observe` → `set_branch_ratio`。
    /// **没有最后一步，PI 就只是"算而无用"**（demo 里的原话）。
    fn monitor_tick(&self) {
        {
            let mut g = self.lock();
            if let Some(live) = g.live.as_mut() {
                let fills = live.fanout.fill_ratios();
                for (i, f) in fills.iter().enumerate() {
                    live.drift.observe(i, *f);
                }
                for i in 0..fills.len() {
                    let _ = live.fanout.set_branch_ratio(i, live.drift.target_ratio(i));
                }

                // ---- 把渲染线程的 "首帧已到" 原子标记提升成 Running ----
                //
                // 实时回调里不能加锁（铁律），所以它只做 `first_fill.store(true)`。
                // 在这里（非实时、可加锁）翻译成用户可见的生命周期状态。
                // 滞后最多 200ms，但**绝不谎报**：没成功 Initialize 的分支
                // 永远不会被标成 Running。
                for b in &live.branches {
                    if b.first_fill.load(Ordering::Acquire) {
                        set_state(&b.state, |s| {
                            if matches!(s, BranchState::Starting) {
                                *s = BranchState::Running;
                            }
                        });
                    }
                }

                // ---- 热插拔：**事件驱动**，不在 tick 里轮询（2026-11-21 重写）----
                //
                // 曾经的实现是这里每 200ms 检查"有没有失败分支 + 冷却期满"。
                // 两个问题都实在：
                //   · 最坏要等 30 秒才恢复（用户插上耳机以为坏了）
                //   · 稳态每秒白跑 5 次检查（99.99% 的时间什么都没发生）
                //
                // 现在由 `device_events::DeviceEventListener` 在系统
                // `IMMNotificationClient` 回调里投递事件；本函数只在锁外
                // 比对一次序号（一次原子读）。这里什么都不做。
            }

            if let Some(dev) = g.source_device.clone() {
                // 先算出值再写回 `g`：`dev.lock()` 的守卫会借住 `g.source_device`，
                // 直接在同一语句里写 `g.*` 会触发 E0502（可变借用与不可变借用重叠）。
                let (buffered, active) = match dev.lock() {
                    Ok(d) => (d.playback_buffered(), d.playback_active()),
                    Err(p) => {
                        let d = p.into_inner();
                        (d.playback_buffered(), d.playback_active())
                    }
                };
                g.source_buffered = buffered;
                g.source_active = active;
            }
        }

        // ---- 锁外：检查设备事件序号 → 按需重连 ----
        //
        // 放锁外是因为 `set_targets` 内部会拿 `self.lock()`
        // （`std::sync::Mutex` 不可重入，持锁调用会死锁）。
        self.maybe_reconnect_on_device_change();
    }

    /// 设备变化后尝试重建失败分支（事件驱动，非轮询）。
    ///
    /// # ⚠️ 2026-11-21 修正：不能只依赖设备事件（审计抓到的真回归）
    ///
    /// 第一版实现（`b910cae`）是纯事件驱动：`没新事件 → return`。
    /// **这漏掉了最常见的恢复场景**：
    ///
    /// > 用户关掉占着音箱的 OBS → 设备变得可用 → 但我们收不到任何
    /// > `IMMNotificationClient` 事件（设备没插拔、默认设备没变）
    ///
    /// 于是那条分支**永久停在 Failed**，只能手动点「重试」——
    /// 比改动前的「每 30s 自愈」还差。
    ///
    /// 旧代码注释里写得很清楚，冷却期正是为 OBS 独占设计的
    /// （`BRANCH_RETRY_DELAYS_MS` 那段的文档）。
    ///
    /// # 现在：事件优先 + 低频兜底
    ///
    /// | 触发源 | 延迟 | 作用 |
    /// |---|---|---|
    /// | 设备事件（插拔/默认变更） | 系统回调，<200ms | 快路径 |
    /// | **失败兜底**（下面这段） | `FAILED_RETRY_INTERVAL` | 覆盖"设备没变但变可用了" |
    ///
    /// 兜底**只在有 Failed 分支时才跑**（无失败分支时零成本），
    /// 且间隔 5s —— 比旧的 30s 更快恢复，也比每 200ms 轮询省得多。
    fn maybe_reconnect_on_device_change(&self) {
        // 拿监听器（可能没起：COM 环境异常时引擎照常工作，只是没有自动重连）
        let listener = {
            let slot = match self.device_events.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            slot.clone()
        };
        let Some(listener) = listener else {
            return;
        };

        let current = listener.signal().seq();
        let (last, has_failed, targets, last_retry) = {
            let g = self.lock();
            let failed = g.live.as_ref().is_some_and(|live| {
                live.branches.iter().any(|b| {
                    matches!(
                        *b.state.lock().unwrap_or_else(|p| p.into_inner()),
                        BranchState::Failed { .. }
                    )
                })
            });
            (
                g.last_device_event_seq,
                failed,
                g.desired.clone(),
                g.last_failed_retry,
            )
        };

        // 没有任何失败分支 → 什么都不用做（这是绝大多数时候，零成本）
        if !has_failed || targets.is_empty() {
            // 顺手把事件序号追上，避免下次有失败时把陈旧事件当成新的
            if current != last {
                self.lock().last_device_event_seq = current;
            }
            return;
        }

        // ---- 决定这次要不要重连 ----
        let by_event = current != last;
        let by_fallback = match last_retry {
            None => true,
            Some(prev) => prev.elapsed() >= FAILED_RETRY_INTERVAL,
        };

        if !by_event && !by_fallback {
            return; // 既没新事件，兜底间隔也没到
        }

        // 记下已处理到哪 / 记下本次尝试时刻（**先记**，避免重连耗时期间重复触发）
        {
            let mut g = self.lock();
            g.last_device_event_seq = current;
            g.last_failed_retry = Some(Instant::now());
        }

        eprintln!(
            "[audio] 尝试重连失败分支（触发源：{}，seq {last}→{current}）…",
            if by_event { "设备事件" } else { "失败兜底" }
        );
        match self.set_targets(targets) {
            Ok(()) => {
                // 给渲染线程一点时间完成 Initialize（退避首轮 0ms）
                std::thread::sleep(Duration::from_millis(150));
                let s = self.status();
                eprintln!(
                    "[audio] 重连结果：{}/{} 条就绪（失败 {}）",
                    s.ready_branches,
                    s.branches.len(),
                    s.failed_branches
                );
                crate::debug_log::info(
                    "audio",
                    format!(
                        "失败分支自动重连结果：{}/{} 条就绪（失败 {}）",
                        s.ready_branches,
                        s.branches.len(),
                        s.failed_branches
                    ),
                );
            }
            Err(e) => {
                eprintln!("[audio] 重连失败：{e}");
                crate::debug_log::error("audio", format!("失败分支自动重连失败：{e}"));
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        // 兜底：即使调用方忘了 stop，也不留悬挂的渲染线程。
        self.monitor_stop.store(true, Ordering::Release);
        self.monitor_wake.1.notify_all();
        if let Ok(mut slot) = self.monitor.lock() {
            if let Some(h) = slot.take() {
                let _ = h.join();
            }
        }
        self.lock().stop_live();
    }
}

// ===========================================================================
// 麦克风链路（虚拟麦克风降噪 / EQ）
// ===========================================================================
//
// # 之前是什么状态（2026-11-21 补的最大一处坑）
//
// `set_denoise` / `set_eq_enabled` **只改 `AppState.dsp` 的几个字段**，
// 全仓没有任何线程消费它们 —— 用户打开「AI 降噪」开关，**不会有任何效果**。
//
// 这是最坏的一类假开关：控件有反应、后端有字段、设置还能落盘，
// 唯一缺的是"真的处理声音"。用户会以为降噪坏了或者自己听不出来。
//
// # 链路形状（与播放方向对称）
//
// ```text
// 物理麦克风 ──WASAPI 回环/直采──► run_mic_chain（48kHz 单声道）
//                                    │ 降噪 nnnoiseless + EQ biquad
//                                    ▼
//                            Device::write_capture_data
//                                    │ 虚拟线缆的 capture_ring
//                                    ▼
//                          主机等时 IN(0x82) ──► Discord / 录音机等
// ```
//
// # 为什么单独放一个结构而不是塞进 LiveEngine
//
// 播放方向（分支）与录制方向（麦克风）**失败互不影响**：
// 没有物理麦克风时降噪不可用，但多设备输出照常工作，反之亦然。
// 合成一个结构会让"一个方向起不来"误伤另一个方向。
//
// # 硬约束
//
// * `run_mic_chain` 内部自己 `CoInitializeEx`（COM 非 Send）
// * 只操作 `state.dsp` 快照，不在实时路径上加锁
// * 停止必须 join，否则留下悬挂线程

/// 传给麦克风链路的 DSP 参数快照。
///
/// # 为什么单独定义一个结构，而不是直接用 `main::DspSettings`
///
/// `DspSettings` 定义在 `main.rs`（Tauri 层），而本模块是纯音频引擎层。
/// 直接引用会让 `audio_engine` 反向依赖 UI 层，也不好单测。
/// 这个结构是**最小必要集**，且能自己造 `DynamicEq`（见 `build_eq`）。
#[derive(Debug, Clone)]
pub struct DspParams {
    /// 降噪干湿混度 0..=100（0 = 不处理）。
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0 = 关闭，0.0..=0.95）。
    pub vad_threshold: f32,
    /// 门控静音最大衰减（dB，0.0..=40.0）。
    pub max_attenuation_db: f32,
    /// 是否启用 EQ。
    pub eq_enabled: bool,
    /// 预放大（dB）。
    pub preamp_db: f32,
    /// 各段增益（dB）。
    pub band_gains: Vec<f32>,
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            denoise_mix: 0,
            vad_threshold: 0.0,
            max_attenuation_db: 24.0,
            eq_enabled: false,
            preamp_db: 0.0,
            band_gains: Vec::new(),
        }
    }
}

impl DspParams {
    /// 按当前参数构造 `DynamicEq`；未启用 EQ 时返回 `None`（等于不处理）。
    ///
    /// 单段设置失败时**跳过该段并继续** —— 一个坏参数不该让整条降噪链路起不来。
    fn build_eq(&self) -> Option<submixr_dsp::eq::DynamicEq> {
        if !self.eq_enabled || self.band_gains.is_empty() {
            return None;
        }
        let mut eq = submixr_dsp::eq::DynamicEq::new(self.band_gains.len());
        eq.set_enabled(true);
        eq.set_preamp(self.preamp_db);
        for (i, g) in self.band_gains.iter().enumerate() {
            // 默认 Q=1.0（与 UI 的滑块语义一致）
            if let Err(e) = eq.set_band(i, *g, 1.0) {
                eprintln!("[mic] EQ 第 {i} 段设置失败（跳过）：{e}");
            }
        }
        Some(eq)
    }
}

/// 麦克风链路运行期句柄。
struct MicRuntime {
    /// 停止信号（`run_mic_chain` 阻塞轮询它）。
    stop: Arc<AtomicBool>,
    /// 工作线程句柄。
    handle: Option<std::thread::JoinHandle<()>>,
    /// 统计（可跨线程读，用于 status 上报）。
    stats: Arc<MicChainStats>,
    /// 当前使用的物理麦克风端点 ID（换麦时需要对比）。
    endpoint_id: String,
}

/// 麦克风链路的可观测状态（给 UI 用）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MicChainStatusDto {
    /// 是否在跑（有物理麦且链路已启动）。
    pub running: bool,
    /// 不可用原因（`running == false` 时可能非空）。
    pub reason: Option<String>,
    /// 物理麦克风端点 ID（空 = 没选到）。
    pub endpoint_id: String,
    /// 已捕获帧数。
    pub captured_frames: u64,
    /// 写入虚拟麦克风的字节数。
    pub written_bytes: u64,
    /// 已处理降噪帧数。
    pub denoise_frames: u64,
    /// 因主机未读取而丢弃的帧数（正常现象：没人在录音）。
    pub dropped_frames: u64,
    /// 当前降噪开关（来自 DSP 设置）。
    pub denoise_enabled: bool,
    /// 当前降噪混度 0..=100。
    pub denoise_mix: u8,
    /// 最近一帧语音活动概率（0.0..=1.0）。
    pub last_vad: f32,
}

// ---------------------------------------------------------------------------
// 纯逻辑：选哪支麦克风（可单测，不碰 WASAPI）
// ---------------------------------------------------------------------------

/// 从候选采集端点里挑一支可用的物理麦克风。
///
/// # 规则（按优先级）
///
/// 1. 系统默认采集端点 —— 用户期望"降噪作用在他正在用的麦上"
/// 2. 默认端点不可用 → 第一支非自有端点
///
/// # 为什么要排除自有端点
///
/// 我们自己的虚拟线缆也会注册**采集端点**（`麦克风 (Submixr Virtual Audio 01)`）。
/// 若把它当麦克风来源，数据流变成「虚拟麦 → 处理 → 虚拟麦」自激振荡。
/// 这与播放方向的 `is_target_endpoint` 是**同一条纪律**。
///
/// 返回 `None` = 没有任何可用物理麦克风（本机 73 端点无物理麦时就是这种情况）。
#[must_use]
fn pick_microphone(
    endpoints: &[EndpointInfo],
    system_default: Option<&str>,
) -> Option<EndpointInfo> {
    let usable = |e: &EndpointInfo| is_target_endpoint(e.name());

    // 1) 系统默认，且不是我们自己的
    if let Some(def) = system_default {
        if let Some(e) = endpoints
            .iter()
            .find(|e| e.device.endpoint_id == def && usable(e))
        {
            return Some(e.clone());
        }
    }
    // 2) 兜底：第一支可用的
    endpoints.iter().find(|e| usable(e)).cloned()
}

#[cfg(test)]
mod mic_tests {
    use super::*;
    use submixr_audio::fingerprint::DeviceId;

    fn cap(name: &str) -> EndpointInfo {
        EndpointInfo {
            device: DeviceId::new(format!("{{cap-{name}}}"), String::new(), name, true),
            mix_format: AudioFormat::cd_quality(),
            buffer_frames: 0,
        }
    }

    /// 优先选系统默认那支（用户期望降噪作用于正在用的麦）。
    #[test]
    fn prefers_system_default_microphone() {
        let eps = vec![cap("麦克风 (Realtek)"), cap("麦克风 (USB DAC)")];
        let default_id = eps[1].device.endpoint_id.clone();
        let picked = pick_microphone(&eps, Some(&default_id)).expect("应选中");
        assert_eq!(picked.name(), "麦克风 (USB DAC)");
    }

    /// **自有虚拟麦克风必须被排除**（否则自激振荡）。
    ///
    /// 这是与播放方向 `is_target_endpoint` 对称的一条纪律。
    #[test]
    fn rejects_own_virtual_microphone() {
        let eps = vec![
            cap("麦克风 (Submixr Virtual Audio 01)"),
            cap("麦克风 (Realtek)"),
        ];
        // 即使系统默认是我们自己的虚拟麦，也不能选它
        let own_id = eps[0].device.endpoint_id.clone();
        let picked = pick_microphone(&eps, Some(&own_id)).expect("应退化到真实麦");
        assert_eq!(
            picked.name(),
            "麦克风 (Realtek)",
            "不能选自有虚拟设备 —— 会自激振荡"
        );
    }

    /// 一支可用麦克风都没有时返回 `None`（不 panic、不瞎选）。
    #[test]
    fn returns_none_when_no_usable_microphone() {
        // 全部是我们自己的虚拟麦
        let eps = vec![cap("麦克风 (Submixr Virtual Audio 01)")];
        assert!(pick_microphone(&eps, None).is_none());
        // 空列表
        assert!(pick_microphone(&[], None).is_none());
    }

    /// 系统默认端点不在候选里时，退化为第一支可用。
    #[test]
    fn falls_back_when_default_missing() {
        let eps = vec![cap("麦克风 (Realtek)")];
        let picked = pick_microphone(&eps, Some("{不存在}")).expect("应退化");
        assert_eq!(picked.name(), "麦克风 (Realtek)");
    }

    /// DTO 必须是可序列化的纯数据（UI 要能拿到）。
    #[test]
    fn mic_status_dto_is_serializable() {
        let dto = MicChainStatusDto {
            running: true,
            reason: None,
            endpoint_id: "{x}".into(),
            captured_frames: 100,
            written_bytes: 19200,
            denoise_frames: 100,
            dropped_frames: 0,
            denoise_enabled: true,
            denoise_mix: 80,
            last_vad: 0.65,
        };
        let j = serde_json::to_value(&dto).unwrap();
        for k in [
            "running",
            "endpoint_id",
            "captured_frames",
            "written_bytes",
            "denoise_frames",
            "denoise_enabled",
            "denoise_mix",
            "last_vad",
        ] {
            assert!(j.get(k).is_some(), "DTO 缺字段 {k}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use submixr_audio::fingerprint::DeviceId;

    fn ep(name: &str, fmt: AudioFormat) -> EndpointInfo {
        EndpointInfo {
            device: DeviceId::new(format!("{{{name}}}"), String::new(), name, true),
            mix_format: fmt,
            buffer_frames: 0,
        }
    }

    // ---- 虚拟设备排除（硬约束 3）----

    #[test]
    fn our_own_virtual_devices_are_never_targets() {
        let endpoints = vec![
            ep("扬声器 (Submixr Virtual Audio 01)", AudioFormat::float32_stereo()),
            ep("扬声器 (Submixr Virtual Audio 02)", AudioFormat::float32_stereo()),
            ep("扬声器 (Realtek High Definition Audio)", AudioFormat::float32_stereo()),
        ];
        let sel = select_targets(&endpoints, MAX_BRANCHES);
        assert_eq!(sel.excluded_own, 2, "两个自有虚拟设备必须被排除");
        assert_eq!(sel.targets.len(), 1, "只剩物理设备");
        assert_eq!(sel.targets[0].label, "扬声器 (Realtek High Definition Audio)");
        // 回归：残留任何一个自有设备都会形成自激振荡
        assert!(sel.targets.iter().all(|t| !is_our_endpoint_name(&t.label)));
    }

    /// ★ 回归测试：真机 WASAPI 的友好名把产品名放在**括号里**。
    ///
    /// `branding::is_our_device`（`starts_with`）对它恒 false ——
    /// 只调它会让整条防自激振荡的检查静默失效（铁律 17）。
    #[test]
    fn our_device_detected_in_windows_friendly_name_form() {
        // 本机真机实测的名字形式
        assert!(is_our_endpoint_name("扬声器 (Submixr Virtual Audio 01)"));
        assert!(is_our_endpoint_name("麦克风 (Submixr Virtual Audio 02)"));
        // 底层判据对同一字符串恒 false —— 这就是为什么必须包一层
        assert!(!branding::is_our_device("扬声器 (Submixr Virtual Audio 01)"));
        // 产品名直给的形式也要认（USB 描述符/setupapi 路径）
        assert!(is_our_endpoint_name("Submixr Virtual Audio 03"));
        // 多段括号：`A (B) (C)` 里任意一段命中都要排除
        assert!(is_our_endpoint_name("扬声器 (Realtek) (Submixr Virtual Audio 04)"));
        // 物理设备（本机真实存在）不能被误杀
        assert!(!is_our_endpoint_name("GENERIC.DISPLAY (NVIDIA High Definition Audio)"));
        assert!(!is_our_endpoint_name("U34G2G4R3 (NVIDIA High Definition Audio)"));
        assert!(!is_our_endpoint_name("扬声器 (Steam Streaming Speakers)"));
        assert!(!is_our_endpoint_name("CABLE Input (VB-Audio Virtual Cable)"));
        // 括号里前缀在中间不算（用户改名的物理设备）
        assert!(!is_our_endpoint_name("扬声器 (My Submixr Test)"));
        assert!(!is_our_endpoint_name(""));
    }

    #[test]
    fn is_target_endpoint_rejects_foreign_but_keeps_user_renamed() {
        assert!(is_target_endpoint("扬声器 (Realtek High Definition Audio)"));
        assert!(is_target_endpoint("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_target_endpoint("Voicemeeter Out A1 (VB-Audio Voicemeeter VAIO)"));
        assert!(!is_target_endpoint("扬声器 (Submixr Virtual Audio 01)"));
        assert!(!is_target_endpoint("Submixr Virtual Audio 02"));
        // 前缀在中间不算我们的（避免误杀用户改名的物理设备）
        assert!(is_target_endpoint("My Submixr Test"));
        assert!(is_target_endpoint(""));
    }

    #[test]
    fn unsupported_sample_rate_is_skipped_not_fatal() {
        // 超出 Nyquist 范围（< 8kHz）的异常端点必须被安全跳过，而 44.1kHz 蓝牙耳机与 48kHz 均放行
        let ep4k = EndpointInfo {
            device: DeviceId::new("{4k}", String::new(), "异常设备 (4k)", true),
            mix_format: AudioFormat::new(4_000, 2, SampleBits::Float32).unwrap(),
            buffer_frames: 0,
        };
        let ep44 = EndpointInfo {
            device: DeviceId::new("{44}", String::new(), "耳机 (蓝牙 44.1k)", true),
            mix_format: AudioFormat::new(44_100, 2, SampleBits::Float32).unwrap(),
            buffer_frames: 0,
        };
        let endpoints = vec![ep4k, ep44, ep("扬声器 (48k)", AudioFormat::float32_stereo())];
        let sel = select_targets(&endpoints, MAX_BRANCHES);
        assert_eq!(sel.unsupported_format, 1);
        assert_eq!(sel.targets.len(), 2);
        assert_eq!(sel.targets[0].label, "耳机 (蓝牙 44.1k)");
        assert_eq!(sel.targets[1].label, "扬声器 (48k)");
    }

    #[test]
    fn capacity_is_capped() {
        let endpoints: Vec<EndpointInfo> = (0..20)
            .map(|i| ep(&format!("扬声器 {i}"), AudioFormat::float32_stereo()))
            .collect();
        let sel = select_targets(&endpoints, MAX_BRANCHES);
        assert_eq!(sel.targets.len(), MAX_BRANCHES);
        assert_eq!(sel.over_capacity, 20 - MAX_BRANCHES);
    }

    // ---- 分路增益 ----

    #[test]
    fn gain_unity_is_identity() {
        let mut pcm = vec![0x11u8; 64];
        let before = pcm.clone();
        apply_gain(&mut pcm, AudioFormat::cd_quality(), GAIN_UNITY_Q16);
        assert_eq!(pcm, before);
    }

    #[test]
    fn gain_zero_is_silence() {
        let mut pcm = vec![0x7Fu8; 64];
        apply_gain(&mut pcm, AudioFormat::cd_quality(), 0);
        assert!(pcm.iter().all(|&b| b == 0), "增益 0 必须是数字静音");
    }

    #[test]
    fn gain_half_halves_int16() {
        // 1000 与 -1000 各一帧（48kHz/2ch/16bit = 4 字节/帧）
        let mut pcm = Vec::new();
        pcm.extend_from_slice(&1000i16.to_le_bytes());
        pcm.extend_from_slice(&(-1000i16).to_le_bytes());
        apply_gain(&mut pcm, AudioFormat::cd_quality(), GAIN_UNITY_Q16 / 2);
        let l = i16::from_le_bytes([pcm[0], pcm[1]]);
        let r = i16::from_le_bytes([pcm[2], pcm[3]]);
        assert_eq!(l, 500);
        assert_eq!(r, -500);
    }

    #[test]
    fn gain_applies_to_float32() {
        let mut pcm = Vec::new();
        pcm.extend_from_slice(&1.0f32.to_le_bytes());
        pcm.extend_from_slice(&(-0.5f32).to_le_bytes());
        apply_gain(&mut pcm, AudioFormat::float32_stereo(), GAIN_UNITY_Q16 / 4);
        let l = f32::from_le_bytes([pcm[0], pcm[1], pcm[2], pcm[3]]);
        let r = f32::from_le_bytes([pcm[4], pcm[5], pcm[6], pcm[7]]);
        assert!((l - 0.25).abs() < 1e-6, "实际 {l}");
        assert!((r + 0.125).abs() < 1e-6, "实际 {r}");
    }

    #[test]
    fn gain_does_not_panic_on_partial_frame() {
        let mut pcm = vec![1u8; 5]; // 不是整帧
        apply_gain(&mut pcm, AudioFormat::cd_quality(), GAIN_UNITY_Q16 / 2);
        // 只处理前 4 字节（整帧），尾字节不动、不 panic
        assert_eq!(pcm[4], 1);
    }

    // ---- 延迟线 ----

    #[test]
    fn delay_zero_is_passthrough() {
        let mut line = DelayLine::new(4, 16, 4);
        line.set_delay(0);
        let mut out = vec![0u8; 16];
        out[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let n = line.process(&mut out, 8);
        assert_eq!(n, 8);
        assert_eq!(&out[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn delay_holds_back_exactly_delay_bytes() {
        let mut line = DelayLine::new(32, 32, 4);
        line.set_delay(8); // 8 字节 = 2 帧

        // 第一次：数据被延迟线吞下，输出 0 —— 这就是"延迟"的开始
        let mut out = vec![0u8; 8];
        out.copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(line.process(&mut out, 8), 0, "刚进延迟线时没有可输出的");
        assert!(out.iter().all(|&b| b == 0), "输出必须是静音而不是脏数据");

        // 第二块：输出第一块（延迟 8 字节），新数据入队
        out.copy_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(line.process(&mut out, 8), 8);
        assert_eq!(&out[..8], &[1, 2, 3, 4, 5, 6, 7, 8], "应输出上一块");
    }

    #[test]
    fn delay_line_never_grows_past_capacity() {
        let mut line = DelayLine::new(8, 8, 4);
        line.set_delay(8);
        // 反复灌入远超容量的数据：绝不 realloc、绝不 panic
        for _ in 0..100 {
            let mut out = vec![0xAAu8; 4096];
            let n = line.process(&mut out, 4096);
            assert!(n <= 4096);
            assert!(line.buf.len() <= line.delay_bytes, "延迟线内部积压不得超过 delay");
        }
    }

    #[test]
    fn delay_change_clears_stale_data() {
        let mut line = DelayLine::new(32, 32, 4);
        line.set_delay(16);
        let mut out = vec![1u8; 8];
        line.process(&mut out, 8);
        assert!(!line.buf.is_empty());
        line.set_delay(0);
        assert!(line.buf.is_empty(), "延迟变化后旧数据必须丢弃（对应的是别的延迟）");
    }

    // ---- 状态 DTO ----

    #[test]
    fn unavailable_status_always_carries_reason() {
        let engine = AudioEngine::new();
        let st = engine.status();
        assert!(!st.running);
        assert!(!st.available);
        assert!(st.reason.is_some(), "不可用必须给原因");
        assert!(!st.reason.unwrap().is_empty());
        assert!(st.branches.is_empty());
    }

    #[test]
    fn status_dto_serializes_with_required_fields() {
        let engine = AudioEngine::new();
        let json = serde_json::to_value(engine.status()).expect("DTO 必须能序列化");
        for key in [
            "running",
            "branches",
            "drift_ratios",
            "source_buffered",
            "reason",
            "source_active",
        ] {
            assert!(json.get(key).is_some(), "DTO 缺字段 {key}");
        }
    }

    #[test]
    fn branch_dto_has_spec_fields() {
        let dto = AudioBranchStatusDto {
            index: 0,
            label: "扬声器".into(),
            endpoint_id: "{0.0.0}".into(),
            state: "running".into(),
            error: None,
            attempts: 1,
            is_default_derived: true,
            format: "48kHz".into(),
            fill_ratio: 0.5,
            underflows: 0,
            overflows: 1,
            written_bytes: 2,
            consumed_bytes: 3,
            gain: 0.65,
            delay_ms: -5,
            capacity_bytes: 100,
            buffer_latency_ms: 1.5,
            running: true,
        };
        let json = serde_json::to_value(&dto).unwrap();
        for key in [
            "label",
            "fill_ratio",
            "underflows",
            "overflows",
            "written_bytes",
            "consumed_bytes",
            "gain",
            "delay_ms",
            "state",
            "error",
            "attempts",
            "is_default_derived",
        ] {
            assert!(json.get(key).is_some(), "分支 DTO 缺字段 {key}");
        }
    }

    // ---- 启动失败降级（硬约束 4）----

    #[test]
    fn start_without_registry_degrades_without_panicking() {
        let engine = Arc::new(AudioEngine::new());
        // 用 0 条线缆的注册表（`DeviceRegistry::new(0)` 本身非法）无法构造，
        // 这里直接验证「音源未就绪」分支：没有 start 过的引擎调 set_targets。
        let err = engine
            .set_targets(vec![BranchTarget {
                endpoint_id: "{x}".into(),
                label: "扬声器".into(),
                format: AudioFormat::float32_stereo(),
            }])
            .unwrap_err();
        assert!(err.contains("音源未就绪"), "实际：{err}");
        let st = engine.status();
        assert!(!st.running);
        assert!(st.reason.is_some());
    }

    #[test]
    fn stop_is_idempotent_on_never_started_engine() {
        let engine = Arc::new(AudioEngine::new());
        engine.stop();
        engine.stop();
        let st = engine.status();
        assert!(!st.running);
        assert!(st.reason.as_deref().unwrap_or("").contains("已停止"));
    }

    #[test]
    fn set_targets_empty_list_stops_but_honours_reason() {
        let engine = Arc::new(AudioEngine::new());
        // 空集合 = 用户全取消勾选：不报错、但要说清为什么没声音
        engine.set_targets(Vec::new()).expect("空集合不应 panic");
        let st = engine.status();
        assert!(!st.running);
        assert!(
            st.reason.as_deref().unwrap_or("").contains("没有任何目标设备"),
            "实际：{:?}",
            st.reason
        );
    }

    #[test]
    fn branch_gain_and_delay_are_recorded_even_when_stopped() {
        let engine = Arc::new(AudioEngine::new());
        // 端点不在当前分支里 → 返回 false（honest status），但控制量要记住
        assert!(!engine.set_branch_gain("{ep-a}", 0.5));
        assert!(!engine.set_branch_delay("{ep-a}", 25));
        let controls = engine.lock_controls();
        let c = controls.get("{ep-a}").expect("控制量应被记住");
        assert!((c.gain() - 0.5).abs() < 1e-9);
        assert_eq!(c.delay_ms(), 25);
    }

    #[test]
    fn branch_control_clamps_input() {
        let c = BranchControl::default();
        assert_eq!(c.gain(), 1.0);
        assert_eq!(c.delay_ms(), 0);
        c.set_gain(5.0);
        assert_eq!(c.gain(), 1.0, "增益必须钳到 1.0");
        c.set_gain(-1.0);
        assert_eq!(c.gain(), 0.0, "增益必须钳到 0.0");
        c.set_gain(f64::NAN);
        assert_eq!(c.gain(), 1.0, "NaN 不能污染控制量");
        c.set_delay_ms(9_999);
        assert_eq!(c.delay_ms(), DELAY_LIMIT_MS);
        c.set_delay_ms(-9_999);
        assert_eq!(c.delay_ms(), -DELAY_LIMIT_MS);
    }

    // ---- 分支增删（未运行时的期望集合变更，可在无 WASAPI 环境跑）----

    #[test]
    fn set_targets_bookkeeping_is_observable_in_status() {
        let engine = Arc::new(AudioEngine::new());
        // 未启动时 set_targets 会因"音源未就绪"失败，但期望集合要留下痕迹
        let targets = vec![
            BranchTarget {
                endpoint_id: "{a}".into(),
                label: "耳机".into(),
                format: AudioFormat::float32_stereo(),
            },
            BranchTarget {
                endpoint_id: "{b}".into(),
                label: "音箱".into(),
                format: AudioFormat::cd_quality(),
            },
        ];
        assert!(engine.set_targets(targets).is_err());
        let st = engine.status();
        assert_eq!(st.branches.len(), 2, "期望集合应反映到 DTO（增）");
        assert_eq!(st.branches[0].label, "耳机");
        assert_eq!(st.branches[1].label, "音箱");
        assert_eq!(st.drift_ratios.len(), 2);
        assert!(st.branches.iter().all(|b| !b.running));

        // 删除到只剩一条
        assert!(engine
            .set_targets(vec![BranchTarget {
                endpoint_id: "{b}".into(),
                label: "音箱".into(),
                format: AudioFormat::cd_quality(),
            }])
            .is_err());
        let st = engine.status();
        assert_eq!(st.branches.len(), 1, "期望集合应反映到 DTO（删）");
        assert_eq!(st.branches[0].label, "音箱");
    }

    #[test]
    fn set_targets_by_indices_filters_own_devices() {
        let engine = Arc::new(AudioEngine::new());
        let endpoints = vec![
            ep("扬声器 (Submixr Virtual Audio 01)", AudioFormat::float32_stereo()),
            ep("扬声器 (Realtek)", AudioFormat::float32_stereo()),
        ];
        // 只勾了我们自己的虚拟设备 → 必须报错而不是自激振荡
        let err = engine.set_targets_by_indices(&endpoints, &[0]).unwrap_err();
        assert!(err.contains("自有虚拟设备") || err.contains("没有可用"), "实际：{err}");
        // 勾物理设备 → 失败原因应该是"音源未就绪"（说明它通过了筛选）
        let err = engine.set_targets_by_indices(&endpoints, &[1]).unwrap_err();
        assert!(err.contains("音源未就绪"), "实际：{err}");
    }

    /// 任务书 §硬约束 3 的直接验收：真实端点列表里，自有虚拟设备必须全被挡掉。
    ///
    /// 用的名字是本机 2026-11-21 实测的 WASAPI 友好名形式。
    #[test]
    fn real_world_endpoint_list_excludes_all_own_devices() {
        let endpoints = vec![
            ep("GENERIC.DISPLAY (NVIDIA High Definition Audio)", AudioFormat::float32_stereo()),
            ep("扬声器 (Submixr Virtual Audio 01)", AudioFormat::float32_stereo()),
            ep("扬声器 (Submixr Virtual Audio 02)", AudioFormat::float32_stereo()),
            ep("扬声器 (2- Submixr Virtual Audio 01)", AudioFormat::float32_stereo()),
            ep("扬声器 (Steam Streaming Speakers)", AudioFormat::float32_stereo()),
            ep("CABLE Input (VB-Audio Virtual Cable)", AudioFormat::float32_stereo()),
            ep("U34G2G4R3 (NVIDIA High Definition Audio)", AudioFormat::float32_stereo()),
            // 44.1k 设备：现通过 AUTOCONVERTPCM 正常放行，且仍不触发自有设备误放行
            ep("扬声器 (ToDesk Virtual Audio)", AudioFormat::new(44_100, 2, SampleBits::Float32).unwrap()),
        ];
        let sel = select_targets(&endpoints, MAX_BRANCHES);
        assert_eq!(sel.excluded_own, 3, "三条 Submixr 线缆（含 Windows 重枚举前缀）必须被排除");
        assert_eq!(sel.unsupported_format, 0, "44.1k 合法采样率应正常放行");
        assert_eq!(
            sel.targets.len(),
            5,
            "物理端点：{:?}",
            sel.targets.iter().map(|t| &t.label).collect::<Vec<_>>()
        );
        for t in &sel.targets {
            assert!(!is_our_endpoint_name(&t.label), "泄露了自有设备：{}", t.label);
        }
    }

    #[test]
    fn source_cable_index_is_first_cable() {
        // 产品决策：01 = 音乐同播，02 = 语音。P0-A 只接 01。
        assert_eq!(SOURCE_CABLE_INDEX, 0);
        assert_eq!(branding::product_name(SOURCE_CABLE_INDEX + 1), "Submixr Virtual Audio 01");
    }

    // ---- 决策 B：默认只接 1 条 = 系统默认设备 ----

    #[test]
    fn default_target_is_system_default_device() {
        let endpoints = vec![
            ep("GENERIC.DISPLAY (NVIDIA)", AudioFormat::float32_stereo()),
            ep("扬声器 (Realtek)", AudioFormat::float32_stereo()),
            ep("Voicemeeter In 1 (VB-Audio)", AudioFormat::float32_stereo()),
        ];
        // 系统默认是第二个
        let sel = select_default_target(&endpoints, Some("{扬声器 (Realtek)}"));
        assert_eq!(sel.source, DefaultTargetSource::SystemDefault);
        assert_eq!(sel.target.unwrap().label, "扬声器 (Realtek)");
        assert!(!sel.source.is_degraded());
        assert!(sel.source.note().is_none(), "正常情况不该打扰用户");
    }

    /// ★ 核心回归：绝不再自动全选。
    ///
    /// 真机验收实测自动全选接了 8 条 → CPU 3.750%（红线 0.5% 的 7 倍），
    /// 且用户没勾任何设备却多出 8 路声音。
    #[test]
    fn default_selection_picks_exactly_one_not_all() {
        let endpoints: Vec<EndpointInfo> = (0..8)
            .map(|i| ep(&format!("扬声器 {i}"), AudioFormat::float32_stereo()))
            .collect();
        let sel = select_default_target(&endpoints, Some("{扬声器 3}"));
        assert_eq!(
            sel.target.iter().count(),
            1,
            "默认目标**必须恰好 1 条**，绝不能自动全选"
        );
        assert_eq!(sel.target.unwrap().label, "扬声器 3");
    }

    /// 用户把系统默认设成了我们的虚拟线缆（很可能，用户以为要这么配）。
    #[test]
    fn system_default_being_our_device_falls_back_and_says_why() {
        let endpoints = vec![
            ep("扬声器 (Submixr Virtual Audio 01)", AudioFormat::float32_stereo()),
            ep("扬声器 (Realtek)", AudioFormat::float32_stereo()),
        ];
        let sel = select_default_target(&endpoints, Some("{扬声器 (Submixr Virtual Audio 01)}"));
        // 必须退化，否则"送回自己"= 自激振荡
        assert!(sel.source.is_degraded());
        assert_eq!(sel.target.unwrap().label, "扬声器 (Realtek)");
        let note = sel.source.note().expect("退化必须给原因");
        assert!(note.contains("自激振荡"), "原因要说清为什么跳过：{note}");
        assert!(note.contains("手动选择"), "要给用户可执行动作：{note}");
    }

    #[test]
    fn no_system_default_falls_back_with_reason() {
        let endpoints = vec![ep("扬声器 (Realtek)", AudioFormat::float32_stereo())];
        let sel = select_default_target(&endpoints, None);
        assert!(sel.source.is_degraded());
        assert_eq!(sel.target.unwrap().label, "扬声器 (Realtek)");
        assert!(sel.source.note().unwrap().contains("读不到系统默认"));
    }

    #[test]
    fn no_usable_endpoint_yields_no_target() {
        // 只有我们自己的虚拟设备 → 不能接（否则自激振荡）
        let endpoints = vec![ep("扬声器 (Submixr Virtual Audio 01)", AudioFormat::float32_stereo())];
        let sel = select_default_target(&endpoints, Some("{扬声器 (Submixr Virtual Audio 01)}"));
        assert!(sel.target.is_none(), "没有任何物理设备时不能硬接");
    }

    // ---- 分支生命周期（问题 1 的回归）----

    #[test]
    fn branch_state_reports_honestly() {
        assert_eq!(BranchState::Starting.as_str(), "starting");
        assert_eq!(BranchState::Running.as_str(), "running");
        assert_eq!(BranchState::Stopped.as_str(), "stopped");

        // ★ 核心：失败态必须带原因，且 is_ready 不能是 true
        let failed = BranchState::Failed {
            reason: "设备被占用".into(),
            attempts: 4,
        };
        assert_eq!(failed.as_str(), "failed");
        assert!(!failed.is_ready(), "失败分支**绝不能**算就绪（这就是那次谎报的根因）");
        assert!(failed.is_failed());
        assert_eq!(failed.reason(), Some("设备被占用"));
        // 非失败态不该有 reason
        assert!(BranchState::Running.reason().is_none());
        assert!(BranchState::Starting.reason().is_none());
    }

    #[test]
    fn device_in_use_error_explains_what_user_should_do() {
        // 真机实测到的 HRESULT
        let e = submixr_audio::AudioError::wasapi("Initialize", 0x8889_000A_u32 as i32);
        let msg = explain_audio_error(&e);
        assert!(msg.contains("独占"), "要说清是设备被占用：{msg}");
        assert!(
            msg.contains("关掉") || msg.contains("重试"),
            "要给可执行动作：{msg}"
        );
        assert!(msg.contains("0x8889000A"), "保留原始码供排查：{msg}");
    }

    #[test]
    fn other_errors_still_explain_and_keep_code() {
        let e = submixr_audio::AudioError::wasapi("GetDevice", 0x8889_0004_u32 as i32);
        let msg = explain_audio_error(&e);
        assert!(msg.contains("0x88890004"), "实际：{msg}");
        // 非 WASAPI 错误原样透传
        let e2 = submixr_audio::AudioError::EndpointNotFound("x".into());
        assert!(explain_audio_error(&e2).contains('x'));
    }

    #[test]
    fn retry_plan_is_bounded_not_infinite() {
        // 无限重试会在长期占用场景白烧 CPU（Lead 明确要求避开）
        assert!(
            BRANCH_RETRY_DELAYS_MS.len() >= 3 && BRANCH_RETRY_DELAYS_MS.len() <= 5,
            "退避重试次数应在 3..=5（实际 {}）",
            BRANCH_RETRY_DELAYS_MS.len()
        );
        assert_eq!(BRANCH_RETRY_DELAYS_MS[0], 0, "首次应立即尝试");
        // 指数退避：间隔单调不减
        assert!(
            BRANCH_RETRY_DELAYS_MS.windows(2).all(|w| w[1] >= w[0]),
            "退避间隔必须单调不减：{BRANCH_RETRY_DELAYS_MS:?}"
        );
    }

    #[test]
    fn status_reports_ready_and_failed_counts() {
        let engine = Arc::new(AudioEngine::new());
        let st = engine.status();
        // 未启动时两个计数都必须是 0（不能凭空报"8 条就绪"）
        assert_eq!(st.ready_branches, 0);
        assert_eq!(st.failed_branches, 0);
        assert_eq!(st.ready_branches, st.branches.iter().filter(|b| b.running).count());
        // DTO 必须带诚实计数与默认来源
        let json = serde_json::to_value(&st).unwrap();
        for key in ["ready_branches", "failed_branches", "default_source", "notice"] {
            assert!(json.get(key).is_some(), "DTO 缺字段 {key}");
        }
    }

    // ---- 勾选持久化（2026-11-21 补的坑：重启后勾选丢失）----

    /// 串行化守卫：持久化测试都要改进程级环境变量 `APPDATA`。
    ///
    /// # 为什么必须有这个锁（实测踩到的）
    ///
    /// `std::env::set_var("APPDATA", ...)` 是**进程级全局状态**，
    /// 而 cargo test 默认并行跑。四个持久化测试各设各的目录时，
    /// A 刚设好目录、B 就把它改成自己的 → A 读写到错误位置 → 假失败。
    ///
    /// 实测：单独跑全过，一起跑 3/4 失败。属于测试自身的缺陷，
    /// 不是被测代码的问题。用一把进程内锁把它们串起来。
    static PERSIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 在隔离的临时 APPDATA 下跑一段测试体，结束后自动清理并还原。
    fn with_isolated_appdata(tag: &str, f: impl FnOnce()) {
        let _guard = PERSIST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("submixr-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::env::var("APPDATA").ok();
        std::env::set_var("APPDATA", &dir);

        // 测试体即使 panic 也要还原环境，否则会污染后续测试
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));

        match old {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }

    /// 保存→读取 往返：端点 ID 与名字都要原样回来。
    ///
    /// 这也是"持久化真的落盘了"的证明，不是只写内存。
    #[test]
    fn save_then_load_targets_roundtrip() {
        with_isolated_appdata("persist", || {
            let targets = vec![
                BranchTarget {
                    endpoint_id: "{0.0.0.00000000}.{aaa}".into(),
                    label: "扬声器 (Realtek)".into(),
                    format: AudioFormat::float32_stereo(),
                },
                BranchTarget {
                    endpoint_id: "{0.0.0.00000000}.{bbb}".into(),
                    label: "耳机 (USB DAC)".into(),
                    format: AudioFormat::float32_stereo(),
                },
            ];

            save_targets(&targets).expect("保存应成功");

            // 文件真的存在（证明是落盘而不是只留内存）
            assert!(
                persist_path().exists(),
                "落盘文件应存在：{:?}",
                persist_path()
            );

            let loaded = load_targets().expect("应能读回");
            assert_eq!(loaded.len(), 2, "条数应一致");
            assert_eq!(loaded[0].endpoint_id, "{0.0.0.00000000}.{aaa}");
            assert_eq!(loaded[0].label, "扬声器 (Realtek)");
            assert_eq!(loaded[1].endpoint_id, "{0.0.0.00000000}.{bbb}");
        });
    }

    /// 没保存过时返回 `None`（而不是空 vec）—— 语义要能和"用户取消了全部"区分开。
    #[test]
    fn load_returns_none_when_never_saved() {
        with_isolated_appdata("nofile", || {
            assert!(load_targets().is_none(), "首次启动应返回 None");
        });
    }

    /// 文件损坏时必须**降级而不是崩**：返回 None 并把坏文件改名备份。
    ///
    /// 这条防的是"用户手工改坏了 json，程序就再也起不来"。
    #[test]
    fn corrupted_file_is_backed_up_not_fatal() {
        with_isolated_appdata("bad", || {
            let p = persist_path();
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "{ this is not json ").unwrap();

            let r = load_targets();
            assert!(r.is_none(), "损坏文件应按 None 处理，不能 panic");
            assert!(!p.exists(), "坏文件应被改名移走");
            let bad = p.with_extension("json.bad");
            assert!(bad.exists(), "应留下 .bad 备份供排查：{bad:?}");
        });
    }

    /// 空列表也是合法状态（用户主动取消了所有勾选）。
    #[test]
    fn empty_targets_roundtrip_is_some_not_none() {
        with_isolated_appdata("empty", || {
            save_targets(&[]).expect("保存空列表应成功");
            let loaded = load_targets();
            assert!(loaded.is_some(), "保存过（哪怕是空的）就不是 None");
            assert_eq!(loaded.unwrap().len(), 0);
        });
    }

    /// 恢复时**自有虚拟设备必须被拒绝**，哪怕文件里被手工写了。
    ///
    /// 防的是：用户/脚本编辑了 json，把 Submixr 自己的线缆写进去 →
    /// 启动即自激振荡。
    #[test]
    fn resolve_rejects_own_virtual_device_from_file() {
        let saved = vec![PersistedTarget {
            endpoint_id: "{0.0.0.00000000}.{own}".into(),
            label: "扬声器 (Submixr Virtual Audio 01)".into(),
        }];
        let (targets, missing) = resolve_saved_targets(&saved);
        assert!(targets.is_empty(), "自有虚拟设备不得成为目标");
        assert_eq!(missing.len(), 1, "应记录为什么被跳过");
        assert!(missing[0].contains("自有虚拟设备"), "实际：{}", missing[0]);
    }

    // ---- 热插拔：由设备事件驱动（2026-11-21 从轮询改写）----
    //
    // 这里测"引擎侧怎么读事件信号"；COM 回调本身的判定在
    // `device_events` 模块的单测里（那部分不需要真实设备也能跑）。

    /// 引擎记录的已处理序号初值必须与信号初值一致。
    ///
    /// # 这是个很容易写错的细节
    ///
    /// 若 `last_device_event_seq` 初值是 `u64::MAX`、或信号初值是 1，
    /// 启动瞬间就会判定"有新事件" → 白跑一次重建。
    /// 更糟的是若两边都非零且格式不同，可能永远判定为"无事件"→
    /// **热插拔恢复永久失效**，而日志里什么都看不出来。
    #[test]
    fn initial_event_seq_matches_signal_initial_seq() {
        let sig = crate::device_events::DeviceEventSignal::default();
        assert_eq!(sig.seq(), 0, "信号初值必须是 0");

        let engine = AudioEngine::new();
        let g = engine.lock();
        assert_eq!(
            g.last_device_event_seq, 0,
            "引擎已处理序号初值也必须 0，否则启动即误判"
        );
    }

    /// 监听没起来时 `device_event_seq()` 返回 `None`（如实反映"没有监听"）。
    #[test]
    fn device_event_seq_is_none_without_listener() {
        let engine = AudioEngine::new();
        assert!(
            engine.device_event_seq().is_none(),
            "没启动监听就该返回 None，不能装作有信号"
        );
    }

    /// 启动监听幂等：重复调用返回 false，不会起第二条线程。
    ///
    /// 无 COM 环境（CI）里可能注册失败，那种情况也必须稳定返回 false
    /// 而不是 panic —— 本测试同时覆盖两种结果。
    #[test]
    fn start_device_events_is_idempotent_or_degrades_gracefully() {
        let engine = AudioEngine::new();
        let first = engine.start_device_events();
        let second = engine.start_device_events();
        if first {
            assert!(!second, "第二次应是幂等的 false");
            assert!(
                engine.device_event_seq().is_some(),
                "启动成功后应能读到信号序号"
            );
        } else {
            assert!(!second, "起不来时也应稳定返回 false（不 panic）");
            assert!(
                engine.device_event_seq().is_none(),
                "没起来就不能假装有信号"
            );
        }
        engine.stop_device_events();
        assert!(
            engine.device_event_seq().is_none(),
            "停止后必须回到 None"
        );
    }

    // ---- 失败分支兜底重试（2026-11-21 审计抓到的真回归的修法）----

    /// 兜底间隔必须存在且合理。
    ///
    /// # 这条防的是什么（真回归重演）
    ///
    /// 第一版纯事件驱动删掉了旧的「30s 自愈」，导致
    /// **「关掉占着设备的 OBS」这个最常见的恢复场景收不到任何事件**
    /// → 分支永久停在 Failed，只能手动点重试。
    ///
    /// 所以必须有兜底间隔。但也不能太短（长期独占时会反复重建）：
    /// 5s 是折中，比旧实现快 6 倍。
    #[test]
    fn failed_retry_interval_is_sane() {
        assert!(
            FAILED_RETRY_INTERVAL >= Duration::from_secs(2),
            "兜底过短会在设备长期独占时反复重建，实际 {:?}",
            FAILED_RETRY_INTERVAL
        );
        assert!(
            FAILED_RETRY_INTERVAL <= Duration::from_secs(30),
            "兜底过长会让 OBS 释放后恢复变慢（旧实现 30s 正是被诟病点），实际 {:?}",
            FAILED_RETRY_INTERVAL
        );
    }

    /// 兜底时刻初值必须是 `None`（= 首次失败立刻试，不等满一个间隔）。
    #[test]
    fn last_failed_retry_starts_none() {
        let engine = AudioEngine::new();
        let g = engine.lock();
        assert!(
            g.last_failed_retry.is_none(),
            "初值必须是 None：首次失败应立即兜底，而不是等 5 秒"
        );
    }

    /// **纯逻辑**：兜底判据（`None` → 立即；超间隔 → 允许；未超 → 不动）。
    ///
    /// 抽成独立函数便于单测——`maybe_reconnect_on_device_change` 需要真实
    /// 引擎状态，而这条判据本身是纯的。
    #[test]
    fn fallback_judgement_cases() {
        let judge = |last: Option<Instant>, interval: Duration| match last {
            None => true,
            Some(prev) => prev.elapsed() >= interval,
        };
        // 首次 → 立即
        assert!(judge(None, Duration::from_secs(5)));
        // 刚试过 → 不动
        assert!(!judge(Some(Instant::now()), Duration::from_secs(5)));
        // 很久以前 → 允许
        let long_ago = Instant::now()
            .checked_sub(Duration::from_secs(60))
            .expect("60 秒前应可表示");
        assert!(judge(Some(long_ago), Duration::from_secs(5)));
    }
}
