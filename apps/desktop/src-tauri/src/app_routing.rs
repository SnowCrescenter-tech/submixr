//! 每应用独立多设备路由、线缆池分配与热插拔自动流转状态机。
//!
//! 持久化文件路径：`%APPDATA%\Submixr\app_routes.json`。
//!
//! 核心流转规则（以应用 2 设定输出 `{B, C}`、系统默认设备 `A` 为例）：
//! 1. 未自定义（或已重置）：跟随系统默认 `A`，不占用内部虚拟线缆。
//! 2. 仅设定单一物理设备（如 `{B}` 且未分配过线缆）：记住 `{B}`，不占用虚拟线缆；
//!    `B` 在线走 `B`，`B` 离线时自动回退到当前系统默认 `A`，`B` 重连自动恢复 `B`。
//! 3. 设定多台设备（如 `{B, C}`）：分配一条独占内部虚拟线缆，通过 N×M 矩阵引擎分别按各自音量输出到 `B` 和 `C`。
//! 4. 部分设备断开（如 `B` 拔掉）：保留期望集合 `{B, C}` 与所占虚拟线缆，仅向在线的 `C` 输出；`B` 插回（含换 USB 口）后无缝恢复 `{B, C}`。
//! 5. 全部目标设备断开（运行中或应用关闭重开时 `B, C` 均离线）：保留期望集合 `{B, C}`，自动回退到当前系统默认设备 `A`；一旦 `B` 或 `C` 任意一台重新连接，立即撤下 `A` 并切回重连设备。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use submixr_audio::DeviceFingerprint;

use crate::app_settings::{config_dir, DEFAULT_CABLE_COUNT_SETTING, MAX_CABLE_COUNT, MIN_CABLE_COUNT};
use crate::audio_common::DELAY_LIMIT_MS;
use crate::device_memory::is_usable_container_id;
use crate::router::StoredFingerprint;

mod hidden;

/// 每应用单个目标输出设备配置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppTargetSpec {
    /// 物理设备指纹（含 endpoint_id / container_id / friendly_alias）。
    pub fingerprint: StoredFingerprint,
    /// 保存时的设备名称（仅用于离线展示，匹配优先走指纹）。
    pub label: String,
    /// 该应用在此设备上的独立输出音量（0.0..=1.0）。
    #[serde(default = "default_gain")]
    pub gain: f32,
    /// 独立保存静音标志，解除静音时无需猜测之前的增益。
    #[serde(default)]
    pub muted: bool,
    /// 该应用在此设备上的延迟补偿（-150..=150 ms）。
    #[serde(default)]
    pub delay_ms: i32,
}

fn default_gain() -> f32 {
    1.0
}

impl AppTargetSpec {
    /// 设备重连后按路由解析使用的同一指纹规则找回参数，精确命中优先。
    pub(crate) fn for_device(
        device: &OnlinePhysicalDevice,
        previous: &[Self],
        online: &[OnlinePhysicalDevice],
    ) -> Self {
        let id = &device.fingerprint.endpoint_id;
        let prior = previous
            .iter()
            .find(|t| &t.fingerprint.endpoint_id == id)
            .or_else(|| {
                previous.iter().find(|t| {
                    match_online_device(&t.fingerprint, online)
                        .is_some_and(|matched| &matched.fingerprint.endpoint_id == id)
                })
            });
        let mut spec = Self::new(
            StoredFingerprint::from(&device.fingerprint),
            &device.label,
            prior.map_or(1.0, |t| t.gain),
            prior.map_or(0, |t| t.delay_ms),
        );
        spec.muted = prior.is_some_and(|t| t.muted);
        spec
    }

    /// 构造默认全音量、零延迟的目标配置。
    #[must_use]
    pub fn new(fingerprint: StoredFingerprint, label: impl Into<String>, gain: f32, delay_ms: i32) -> Self {
        Self {
            fingerprint,
            label: label.into(),
            gain: gain.clamp(0.0, 1.0),
            muted: false,
            delay_ms: delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS),
        }
    }
}

/// 多设备输出策略（默认通过独占虚拟线缆隔离路由，遇到锁死设备池的应用可切换为拷贝镜像模式）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MultiOutStrategy {
    /// 虚拟线缆策略：将应用端点重定向至独占虚拟声卡并经矩阵引擎分路混音输出。
    #[default]
    VirtualCable,
    /// 拷贝镜像策略：保持应用原生输出（或锁死设备）不动，按进程/主设备环回拷贝音频到其余副设备。
    LoopbackMirror,
}

impl MultiOutStrategy {
    /// 转换为持久化/前后端稳定标识符。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VirtualCable => "virtual_cable",
            Self::LoopbackMirror => "loopback_mirror",
        }
    }

    /// 从字符串解析策略（未知值返回 `None`）。
    #[must_use]
    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "virtual_cable" | "virtual" | "cable" => Some(Self::VirtualCable),
            "loopback_mirror" | "mirror" | "loopback" => Some(Self::LoopbackMirror),
            _ => None,
        }
    }
}

/// 单个应用的持久化自定义路由记录。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppCustomRoute {
    /// 可执行文件名（原始大小写显示名；表内按小写键索引）。
    pub exe_name: String,
    /// 持久化时的友好软件名（优先来自 Win32 PE 元数据，兼容旧版缺失字段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// 用户期望输出的目标物理设备列表（含离线未连接的设备）。
    pub targets: Vec<AppTargetSpec>,
    /// 占用的内部虚拟线缆索引（`0..cable_limit`；`None` 表示单设备直连或镜像模式不占通道）。
    pub assigned_cable: Option<usize>,
    /// 多设备输出策略（兼容旧版缺失字段，默认 `VirtualCable`）。
    #[serde(default)]
    pub strategy: MultiOutStrategy,
}

/// 运行时路由形态。
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RouteMode {
    /// 未配置自定义路由，跟随系统默认输出。
    Default,
    /// 单个物理设备直连。
    Single,
    /// 多设备并行（或已分配虚拟线缆通道输出）。
    Multi,
    /// 期望目标全部断开，当前自动回退至系统默认输出。
    Fallback,
}

/// 经过在线检测与回退计算后的有效目标输出。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ResolvedTarget {
    /// 当前实际在线端点的 WASAPI `endpoint_id`。
    pub endpoint_id: String,
    /// 设备友好名。
    pub label: String,
    /// 独立输出音量 0.0..=1.0。
    pub gain: f32,
    pub muted: bool,
    /// 独立延迟补偿 -150..=150 ms。
    pub delay_ms: i32,
    /// 是否由“目标全断自动回退默认设备”产生。
    pub is_fallback: bool,
    /// 该端点当前是否在线。
    pub online: bool,
}

impl ResolvedTarget {
    #[must_use]
    pub fn output_gain(&self) -> f32 {
        if self.muted { 0.0 } else { self.gain }
    }
}

/// 应用路由解析结果（供引擎矩阵规划与前端界面共同消费）。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ResolvedAppRoute {
    /// 应用 exe 名。
    pub exe_name: String,
    /// 当前生效模式。
    pub mode: RouteMode,
    /// 多设备输出策略。
    pub strategy: MultiOutStrategy,
    /// 当前占用的虚拟线缆索引（`None` = 不经虚拟线缆）。
    pub assigned_cable: Option<usize>,
    /// 当前实际出声的在线目标（回退时会包含系统默认设备 `is_fallback = true`）。
    pub effective_targets: Vec<ResolvedTarget>,
    /// 用户配置的原始期望列表（包含离线设备）。
    pub desired_targets: Vec<AppTargetSpec>,
    /// 期望列表里当前已断开连接的设备名称列表。
    pub offline_labels: Vec<String>,
    /// 是否发生部分断开或全断回退。
    pub degraded: bool,
    /// 给人看的状态提示文案。
    pub notice: Option<String>,
}

/// 在线物理输出设备描述符（仅用于纯决策匹配）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlinePhysicalDevice {
    /// 设备指纹。
    pub fingerprint: DeviceFingerprint,
    /// 友好名。
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedRoutesFile {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default)]
    routes: Vec<AppCustomRoute>,
}

fn default_schema_version() -> u32 {
    2
}

/// 默认路由持久化文件路径：`%APPDATA%\Submixr\app_routes.json`。
#[must_use]
pub fn routes_path() -> PathBuf {
    config_dir().join("app_routes.json")
}

/// 按小写的 exe 名统一键名。
#[must_use]
pub fn normalize_exe_key(exe_name: &str) -> String {
    exe_name.trim().to_ascii_lowercase()
}

/// 剥离 Windows 音频端点友好名末尾括号内的驱动/硬件描述（例如 `耳机 B (USB-C DAC)` -> `耳机 B`），
/// 避免警告提示条出现括号套括号与窄屏型号折断。
#[must_use]
pub fn short_device_name(friendly_name: &str) -> String {
    let trimmed = friendly_name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(inner) = trimmed.strip_suffix(')') {
        if let Some(pos) = inner.rfind('(') {
            let head = inner[..pos].trim();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    if let Some(inner) = trimmed.strip_suffix('）') {
        if let Some(pos) = inner.rfind('（') {
            let head = inner[..pos].trim();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    trimmed.to_string()
}

fn format_short_device_group(labels: &[String]) -> String {
    let shorts: Vec<String> = labels
        .iter()
        .map(|s| short_device_name(s))
        .filter(|s| !s.is_empty())
        .collect();
    match shorts.as_slice() {
        [] => "目标设备".to_string(),
        [only] => format!("「{only}」"),
        [first, ..] => format!("「{first}」等 {} 台设备", shorts.len()),
    }
}

fn format_short_active_targets(targets: &[ResolvedTarget]) -> String {
    let shorts: Vec<String> = targets
        .iter()
        .map(|t| short_device_name(&t.label))
        .filter(|s| !s.is_empty())
        .collect();
    match shorts.as_slice() {
        [] => "当前在线设备".to_string(),
        [only] => format!("「{only}」"),
        [a, b] => format!("「{a}」与「{b}」"),
        [first, ..] => format!("「{first}」等 {} 台设备", shorts.len()),
    }
}

/// 判断期望指纹是否匹配某台当前在线的物理设备。
///
/// 严格三阶段匹配：
/// 1. 优先全量精确匹配 `endpoint_id`（杜绝共享 `container_id` 的多端点设备被抢占）；
/// 2. 精确 ID 不在线且 `container_id` 有效时，在同容器设备中唯一匹配或结合友好名区分（如 HDMI+DP、耳机双声道）；
/// 3. 无可用 `container_id` 时按 `friendly_alias` 精确兜底。
#[must_use]
pub fn match_online_device<'a>(
    wanted: &StoredFingerprint,
    online: &'a [OnlinePhysicalDevice],
) -> Option<&'a OnlinePhysicalDevice> {
    if let Some(exact) = online
        .iter()
        .find(|d| d.fingerprint.endpoint_id == wanted.endpoint_id)
    {
        return Some(exact);
    }

    if is_usable_container_id(&wanted.container_id) {
        let same_container: Vec<&OnlinePhysicalDevice> = online
            .iter()
            .filter(|d| {
                is_usable_container_id(&d.fingerprint.container_id)
                    && d.fingerprint
                        .container_id
                        .eq_ignore_ascii_case(&wanted.container_id)
            })
            .collect();
        if same_container.len() == 1 {
            return Some(same_container[0]);
        }
        if same_container.len() > 1 && !wanted.friendly_alias.trim().is_empty() {
            return same_container
                .into_iter()
                .find(|d| d.label.eq_ignore_ascii_case(&wanted.friendly_alias));
        }
        return None;
    }

    if !wanted.friendly_alias.trim().is_empty() {
        return online
            .iter()
            .find(|d| d.label.eq_ignore_ascii_case(&wanted.friendly_alias));
    }
    None
}

/// Per-App 自定义多设备路由器与线缆池管理器。
#[derive(Debug, Clone)]
pub struct AppRouteManager {
    // 仅在当前进程内保留短期撤销记录，绝不混入场景或持久化路由。
    hidden: hidden::UndoHistory,
    /// key = `exe_name.to_ascii_lowercase()`
    routes: BTreeMap<String, AppCustomRoute>,
    /// 当前启用的虚拟线缆池上限（2..=12，默认 4）
    cable_limit: usize,
}

impl Default for AppRouteManager {
    fn default() -> Self {
        Self::new(DEFAULT_CABLE_COUNT_SETTING)
    }
}

impl AppRouteManager {
    /// 创建管理器。
    #[must_use]
    pub fn new(cable_limit: usize) -> Self {
        Self {
            hidden: Default::default(),
            routes: BTreeMap::new(),
            cable_limit: cable_limit.clamp(MIN_CABLE_COUNT, MAX_CABLE_COUNT),
        }
    }

    /// 更新虚拟线缆上限（不会破坏已分配且仍在区间内的映射）。
    pub fn set_cable_limit(&mut self, limit: usize) {
        self.cable_limit = limit.clamp(MIN_CABLE_COUNT, MAX_CABLE_COUNT);
    }

    /// 获取虚拟线缆池上限。
    #[must_use]
    pub fn cable_limit(&self) -> usize {
        self.cable_limit
    }

    /// 从磁盘加载（缺失或损坏时回退空表）。
    #[must_use]
    pub fn load_from(path: &Path, cable_limit: usize) -> Self {
        let mut mgr = Self::new(cable_limit);
        let Ok(text) = std::fs::read_to_string(path) else {
            return mgr;
        };
        let Ok(parsed) = serde_json::from_str::<PersistedRoutesFile>(&text) else {
            eprintln!("[routing] 解析 {} 失败，已回退空路由表", path.display());
            crate::debug_log::warn(
                "routing",
                format!("解析持久化路由表 {} 失败，已回退空表", path.display()),
            );
            return mgr;
        };

        let mut used_cables = HashSet::new();
        for mut r in parsed.routes {
            if r.targets.is_empty() {
                continue;
            }
            for t in &mut r.targets {
                t.gain = t.gain.clamp(0.0, 1.0);
                t.delay_ms = t.delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
            }
            if r.strategy == MultiOutStrategy::LoopbackMirror {
                r.assigned_cable = None;
            } else {
                if let Some(c) = r.assigned_cable {
                    if c < mgr.cable_limit && used_cables.insert(c) {
                        r.assigned_cable = Some(c);
                    } else {
                        r.assigned_cable = None;
                    }
                }
                // 多设备配置若缺线缆则尽量补配
                if r.targets.len() >= 2 && r.assigned_cable.is_none() {
                    if let Some(free) = (0..mgr.cable_limit).find(|idx| !used_cables.contains(idx)) {
                        used_cables.insert(free);
                        r.assigned_cable = Some(free);
                    }
                }
            }
            let key = normalize_exe_key(&r.exe_name);
            if !key.is_empty() {
                mgr.routes.insert(key, r);
            }
        }
        mgr
    }

    /// 原子保存路由配置到指定路径。
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let payload = PersistedRoutesFile {
            schema_version: default_schema_version(),
            routes: self.routes.values().cloned().collect(),
        };
        crate::storage::write_json_atomic(path, &payload, "应用路由")
    }

    /// 查找一个尚未被其他应用占用的虚拟线缆槽位。
    #[must_use]
    pub fn find_free_cable(&self, exclude_exe_key: Option<&str>) -> Option<usize> {
        let used: HashSet<usize> = self
            .routes
            .iter()
            .filter(|(k, _)| Some(k.as_str()) != exclude_exe_key)
            .filter_map(|(_, r)| r.assigned_cable)
            .collect();
        (0..self.cable_limit).find(|idx| !used.contains(idx))
    }

    /// 已占用虚拟线缆数。
    #[must_use]
    pub fn active_cable_count(&self) -> usize {
        self.routes
            .values()
            .filter_map(|r| r.assigned_cable)
            .collect::<HashSet<_>>()
            .len()
    }

    /// 收集当前所有需要保持挂载的虚拟线缆槽位索引集合。
    #[must_use]
    pub fn required_cables(&self) -> std::collections::BTreeSet<usize> {
        self.routes
            .values()
            .filter_map(|r| r.assigned_cable)
            .collect()
    }

    /// 获取某应用的原始自定义记录。
    #[must_use]
    pub fn get(&self, exe_name: &str) -> Option<&AppCustomRoute> {
        self.routes.get(&normalize_exe_key(exe_name))
    }

    /// 返回当前所有持久化的自定义路由记录。
    #[must_use]
    pub fn all_routes(&self) -> Vec<AppCustomRoute> {
        self.routes.values().cloned().collect()
    }

    /// 用场景方案中的整表应用路由替换当前全部自定义路由（自动校验参数并重分配无冲突虚拟通道）。
    pub fn replace_all_routes(&mut self, incoming: Vec<AppCustomRoute>) {
        self.clear_all();
        let mut used_cables = HashSet::new();
        for mut r in incoming {
            let key = normalize_exe_key(&r.exe_name);
            if key.is_empty() || r.targets.is_empty() {
                continue;
            }
            let mut deduped: Vec<AppTargetSpec> = Vec::with_capacity(r.targets.len());
            let mut seen_eps = HashSet::new();
            for mut t in r.targets.drain(..) {
                t.gain = if t.gain.is_finite() {
                    t.gain.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                t.delay_ms = t.delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
                if seen_eps.insert(t.fingerprint.endpoint_id.clone()) {
                    deduped.push(t);
                }
            }
            if deduped.is_empty() {
                continue;
            }
            r.targets = deduped;
            if r.strategy == MultiOutStrategy::LoopbackMirror {
                r.assigned_cable = None;
            } else {
                if let Some(c) = r.assigned_cable {
                    if c < self.cable_limit && used_cables.insert(c) {
                        r.assigned_cable = Some(c);
                    } else {
                        r.assigned_cable = None;
                    }
                }
                if r.targets.len() >= 2 && r.assigned_cable.is_none() {
                    if let Some(free) = (0..self.cable_limit).find(|idx| !used_cables.contains(idx))
                    {
                        used_cables.insert(free);
                        r.assigned_cable = Some(free);
                    }
                }
            }
            self.routes.insert(key, r);
        }
    }

    /// 为指定应用设置自定义目标列表（传空数组等价恢复默认）。
    ///
    /// 返回占用/切换后的虚拟线缆索引（`None` 表示单设备直连或已恢复默认）。
    pub fn set_route(
        &mut self,
        exe_name: &str,
        mut targets: Vec<AppTargetSpec>,
    ) -> Result<Option<usize>, String> {
        let key = normalize_exe_key(exe_name);
        if key.is_empty() {
            return Err("无效的应用标识".to_string());
        }

        // 去重同 endpoint_id 并钳位参数
        let mut deduped: Vec<AppTargetSpec> = Vec::with_capacity(targets.len());
        let mut seen = HashSet::new();
        for mut t in targets.drain(..) {
            t.gain = t.gain.clamp(0.0, 1.0);
            t.delay_ms = t.delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
            if seen.insert(t.fingerprint.endpoint_id.clone()) {
                deduped.push(t);
            }
        }

        if deduped.is_empty() {
            self.routes.remove(&key);
            return Ok(None);
        }

        let existing_route = self.routes.get(&key);
        let existing_display_name = existing_route.and_then(|r| r.display_name.clone());
        let strategy = existing_route
            .map(|r| r.strategy)
            .unwrap_or(MultiOutStrategy::VirtualCable);
        let existing_cable = existing_route.and_then(|r| r.assigned_cable);
        let assigned_cable = if strategy == MultiOutStrategy::LoopbackMirror {
            None
        } else if deduped.len() >= 2 {
            if let Some(c) = existing_cable.filter(|&c| c < self.cable_limit) {
                Some(c)
            } else if let Some(free) = self.find_free_cable(Some(&key)) {
                Some(free)
            } else {
                return Err(format!(
                    "虚拟多路通道已全部占用（{}/{}），可在「设置 -> 性能与通道」调大通道上限或释放其他应用的多设备配置",
                    self.active_cable_count(),
                    self.cable_limit
                ));
            }
        } else {
            // 仅 1 台设备：若此前已在该应用绑定过虚拟线缆，继续保留以避免 Windows 强制重启应用切流
            existing_cable.filter(|&c| c < self.cable_limit)
        };

        self.routes.insert(
            key,
            AppCustomRoute {
                exe_name: exe_name.trim().to_string(),
                display_name: existing_display_name,
                targets: deduped,
                assigned_cable,
                strategy,
            },
        );
        Ok(assigned_cable)
    }

    /// 更新指定应用自定义路由记录的友好软件名（用于场景方案明细友好展示）。
    pub fn set_display_name(&mut self, exe_name: &str, display_name: Option<String>) {
        let key = normalize_exe_key(exe_name);
        let cleaned = display_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(route) = self.routes.get_mut(&key) {
            if cleaned.is_some() {
                route.display_name = cleaned;
            }
        }
    }

    /// 切换指定应用的多设备策略（虚拟线缆 <-> 拷贝镜像）。
    ///
    /// 若该应用尚无自定义路由记录且切向 `LoopbackMirror`，会先创建一条目标为空的策略占位记录。
    pub fn set_strategy(
        &mut self,
        exe_name: &str,
        strategy: MultiOutStrategy,
    ) -> Result<Option<usize>, String> {
        let key = normalize_exe_key(exe_name);
        if key.is_empty() {
            return Err("无效的应用标识".to_string());
        }

        if let Some(existing) = self.routes.get(&key) {
            if existing.strategy == strategy {
                return Ok(existing.assigned_cable);
            }
            let target_count = existing.targets.len();
            let current_cable = existing.assigned_cable;
            let next_cable = match strategy {
                MultiOutStrategy::LoopbackMirror => None,
                MultiOutStrategy::VirtualCable => {
                    if target_count >= 2 {
                        if let Some(c) = current_cable.filter(|&c| c < self.cable_limit) {
                            Some(c)
                        } else if let Some(free) = self.find_free_cable(Some(&key)) {
                            Some(free)
                        } else {
                            return Err(format!(
                                "虚拟多路通道已全部占用（{}/{}），无法切回虚拟线缆模式，请释放其他应用或调大通道上限",
                                self.active_cable_count(),
                                self.cable_limit
                            ));
                        }
                    } else {
                        current_cable.filter(|&c| c < self.cable_limit)
                    }
                }
            };

            if let Some(route) = self.routes.get_mut(&key) {
                route.strategy = strategy;
                route.assigned_cable = next_cable;
            }
            return Ok(next_cable);
        }

        if strategy == MultiOutStrategy::LoopbackMirror {
            self.routes.insert(
                key,
                AppCustomRoute {
                    exe_name: exe_name.trim().to_string(),
                    display_name: None,
                    targets: Vec::new(),
                    assigned_cable: None,
                    strategy,
                },
            );
        }
        Ok(None)
    }

    fn target_mut(
        &mut self,
        exe_name: &str,
        endpoint_id: &str,
        online: &[OnlinePhysicalDevice],
    ) -> Option<&mut AppTargetSpec> {
        let route = self.routes.get_mut(&normalize_exe_key(exe_name))?;
        route.targets.iter_mut().find(|target| {
            target.fingerprint.endpoint_id == endpoint_id
                || match_online_device(&target.fingerprint, online)
                    .is_some_and(|dev| dev.fingerprint.endpoint_id == endpoint_id)
        })
    }

    /// 静音只改变指定分路，不影响同一应用在其他设备上的增益。
    pub fn update_target_mute(
        &mut self,
        exe_name: &str,
        endpoint_id: &str,
        muted: bool,
        online: &[OnlinePhysicalDevice],
    ) -> bool {
        let Some(target) = self.target_mut(exe_name, endpoint_id, online) else {
            return false;
        };
        target.muted = muted;
        true
    }

    /// 就地更新某应用在指定设备上的独立输出音量（0.0..=1.0）。
    pub fn update_target_gain(
        &mut self,
        exe_name: &str,
        endpoint_id: &str,
        gain: f32,
        online: &[OnlinePhysicalDevice],
    ) -> bool {
        let Some(target) = self.target_mut(exe_name, endpoint_id, online) else {
            return false;
        };
        target.gain = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            1.0
        };
        true
    }

    /// 就地更新某应用在指定设备上的独立延迟补偿（-150..=150 ms）。
    pub fn update_target_delay(
        &mut self,
        exe_name: &str,
        endpoint_id: &str,
        delay_ms: i32,
        online: &[OnlinePhysicalDevice],
    ) -> bool {
        let key = normalize_exe_key(exe_name);
        let Some(route) = self.routes.get_mut(&key) else {
            return false;
        };
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        for t in &mut route.targets {
            if t.fingerprint.endpoint_id == endpoint_id {
                t.delay_ms = clamped;
                return true;
            }
            if let Some(matched) = match_online_device(&t.fingerprint, online) {
                if matched.fingerprint.endpoint_id == endpoint_id {
                    t.delay_ms = clamped;
                    return true;
                }
            }
        }
        false
    }

    /// 清除单个应用的自定义路由，释放其虚拟线缆槽位。
    pub fn clear_route(&mut self, exe_name: &str) -> Option<usize> {
        let key = normalize_exe_key(exe_name);
        self.routes.remove(&key).and_then(|r| r.assigned_cable)
    }

    /// 清空所有应用的自定义路由记录。
    pub fn clear_all(&mut self) {
        self.hidden.clear();
        self.routes.clear();
    }

    /// 解析单个应用当前的有效输出与热插拔降级/回退状态。
    #[must_use]
    pub fn resolve_for(
        &self,
        exe_name: &str,
        online: &[OnlinePhysicalDevice],
        default_device: Option<&OnlinePhysicalDevice>,
    ) -> ResolvedAppRoute {
        let key = normalize_exe_key(exe_name);
        let Some(route) = self.routes.get(&key) else {
            let effective = match default_device {
                Some(def) => vec![ResolvedTarget {
                    endpoint_id: def.fingerprint.endpoint_id.clone(),
                    label: def.label.clone(),
                    gain: 1.0,
                    muted: false,
                    delay_ms: 0,
                    is_fallback: false,
                    online: true,
                }],
                None => Vec::new(),
            };
            return ResolvedAppRoute {
                exe_name: exe_name.to_string(),
                mode: RouteMode::Default,
                strategy: MultiOutStrategy::VirtualCable,
                assigned_cable: None,
                effective_targets: effective,
                desired_targets: Vec::new(),
                offline_labels: Vec::new(),
                degraded: false,
                notice: None,
            };
        };

        if route.targets.is_empty() {
            let effective = match default_device {
                Some(def) => vec![ResolvedTarget {
                    endpoint_id: def.fingerprint.endpoint_id.clone(),
                    label: def.label.clone(),
                    gain: 1.0,
                    muted: false,
                    delay_ms: 0,
                    is_fallback: false,
                    online: true,
                }],
                None => Vec::new(),
            };
            return ResolvedAppRoute {
                exe_name: route.exe_name.clone(),
                mode: RouteMode::Default,
                strategy: route.strategy,
                assigned_cable: None,
                effective_targets: effective,
                desired_targets: Vec::new(),
                offline_labels: Vec::new(),
                degraded: false,
                notice: None,
            };
        }

        let mut effective = Vec::new();
        let mut seen_ep_ids = HashSet::new();
        let mut offline_labels = Vec::new();
        for t in &route.targets {
            if let Some(dev) = match_online_device(&t.fingerprint, online) {
                if seen_ep_ids.insert(dev.fingerprint.endpoint_id.clone()) {
                    effective.push(ResolvedTarget {
                        endpoint_id: dev.fingerprint.endpoint_id.clone(),
                        label: dev.label.clone(),
                        gain: t.gain,
                        muted: t.muted,
                        delay_ms: t.delay_ms,
                        is_fallback: false,
                        online: true,
                    });
                }
            } else {
                offline_labels.push(t.label.clone());
            }
        }

        if effective.is_empty() {
            // 规则 5：所设目标全部断开 -> 自动回退到当前系统默认设备 A（保留原期望集合与虚拟通道，等待重连自动切回）
            let (fallback_vec, def_name) = match default_device {
                Some(def) => (
                    vec![ResolvedTarget {
                        endpoint_id: def.fingerprint.endpoint_id.clone(),
                        label: def.label.clone(),
                        gain: 1.0,
                        muted: false,
                        delay_ms: 0,
                        is_fallback: true,
                        online: true,
                    }],
                    def.label.clone(),
                ),
                None => (Vec::new(), "无可用物理设备".to_string()),
            };
            let offline_summary = format_short_device_group(&offline_labels);
            let notice = if default_device.is_some() {
                let short_def = short_device_name(&def_name);
                if short_def.is_empty() {
                    format!("{offline_summary}已断开，已暂切至默认输出，重连后自动恢复")
                } else {
                    format!("{offline_summary}已断开，已暂切至默认输出「{short_def}」，重连后自动恢复")
                }
            } else {
                format!("{offline_summary}已断开，且当前无可用系统默认输出")
            };
            return ResolvedAppRoute {
                exe_name: route.exe_name.clone(),
                mode: RouteMode::Fallback,
                strategy: route.strategy,
                assigned_cable: route.assigned_cable,
                effective_targets: fallback_vec,
                desired_targets: route.targets.clone(),
                offline_labels,
                degraded: true,
                notice: Some(notice),
            };
        }

        let degraded = !offline_labels.is_empty();
        let notice = if degraded {
            let offline_summary = format_short_device_group(&offline_labels);
            let active_summary = format_short_active_targets(&effective);
            Some(format!(
                "{offline_summary}已断开，当前输出至{active_summary}，重连后自动恢复"
            ))
        } else {
            None
        };

        let mode = if route.assigned_cable.is_some() || route.targets.len() >= 2 {
            RouteMode::Multi
        } else {
            RouteMode::Single
        };

        ResolvedAppRoute {
            exe_name: route.exe_name.clone(),
            mode,
            strategy: route.strategy,
            assigned_cable: route.assigned_cable,
            effective_targets: effective,
            desired_targets: route.targets.clone(),
            offline_labels,
            degraded,
            notice,
        }
    }

    /// 一次性解析全部持久化路由。
    #[must_use]
    pub fn resolve_all(
        &self,
        online: &[OnlinePhysicalDevice],
        default_device: Option<&OnlinePhysicalDevice>,
    ) -> Vec<ResolvedAppRoute> {
        self.routes
            .values()
            .map(|r| self.resolve_for(&r.exe_name, online, default_device))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phys(id: &str, cid: &str, name: &str) -> OnlinePhysicalDevice {
        OnlinePhysicalDevice {
            fingerprint: DeviceFingerprint {
                endpoint_id: id.into(),
                container_id: cid.into(),
                friendly_alias: name.into(),
            },
            label: name.into(),
        }
    }

    fn spec(dev: &OnlinePhysicalDevice, gain: f32) -> AppTargetSpec {
        AppTargetSpec::new(StoredFingerprint::from(&dev.fingerprint), &dev.label, gain, 0)
    }

    #[test]
    fn route_edit_preserves_reconnected_target_parameters() {
        let mut old = spec(&phys("old", "cid-a", "旧名称"), 0.42);
        old.muted = true;
        old.delay_ms = -17;
        let online = [phys("new", "cid-a", "新名称"), phys("other", "cid-b", "旧名称")];
        let previous = [old];
        let restored = AppTargetSpec::for_device(&online[0], &previous, &online);
        assert_eq!(restored.fingerprint.endpoint_id, "new");
        assert_eq!((restored.gain, restored.delay_ms, restored.muted), (0.42, -17, true));
        assert_eq!(AppTargetSpec::for_device(&online[1], &previous, &online), spec(&online[1], 1.0));
    }

    #[test]
    fn branch_mute_is_independent_and_survives_restore() {
        let a = phys("{a}", "{cid-a}", "音箱");
        let b = phys("{b}", "{cid-b}", "耳机");
        let online = [a.clone(), b.clone()];
        let mut mgr = AppRouteManager::new(4);
        mgr.set_route("test.exe", vec![spec(&a, 0.5), spec(&b, 0.72)]).unwrap();
        assert!(!mgr.update_target_mute("test.exe", "{other}", true, &online));
        assert!(mgr.update_target_mute("test.exe", "{b}", true, &online));
        let resolved = mgr.resolve_for("test.exe", &online, Some(&a));
        assert_eq!(resolved.effective_targets[0].output_gain(), 0.5);
        assert_eq!(resolved.effective_targets[1].output_gain(), 0.0);
        let json = serde_json::to_string(&resolved.desired_targets).unwrap();
        let mut restored = AppRouteManager::new(4);
        restored.set_route("test.exe", serde_json::from_str(&json).unwrap()).unwrap();
        assert!(restored.get("test.exe").unwrap().targets[1].muted);
        assert!(restored.update_target_mute("test.exe", "{b}", false, &online));
        let resolved = restored.resolve_for("test.exe", &online, Some(&a));
        assert_eq!(resolved.effective_targets[1].output_gain(), 0.72);
        let mut old = serde_json::to_value(spec(&b, 0.72)).unwrap();
        old.as_object_mut().unwrap().remove("muted");
        assert!(!serde_json::from_value::<AppTargetSpec>(old).unwrap().muted);
    }

    #[test]
    fn independent_apps_can_output_to_distinct_multi_device_sets() {
        let dev_a = phys("{a}", "{cid-a}", "设备 A（默认）");
        let dev_b = phys("{b}", "{cid-b}", "设备 B（耳机）");
        let dev_c = phys("{c}", "{cid-c}", "设备 C（音箱）");
        let dev_d = phys("{d}", "{cid-d}", "设备 D（显示器）");
        let online = vec![dev_a.clone(), dev_b.clone(), dev_c.clone(), dev_d.clone()];

        let mut mgr = AppRouteManager::new(4);
        let c1 = mgr
            .set_route("app1.exe", vec![spec(&dev_a, 1.0), spec(&dev_b, 0.8)])
            .unwrap();
        let c2 = mgr
            .set_route("app2.exe", vec![spec(&dev_b, 0.5), spec(&dev_c, 0.9)])
            .unwrap();
        let c3 = mgr
            .set_route(
                "app3.exe",
                vec![spec(&dev_b, 0.7), spec(&dev_c, 0.7), spec(&dev_d, 0.4)],
            )
            .unwrap();

        assert_eq!(c1, Some(0));
        assert_eq!(c2, Some(1));
        assert_eq!(c3, Some(2));
        assert_eq!(mgr.active_cable_count(), 3);

        let r2 = mgr.resolve_for("app2.exe", &online, Some(&dev_a));
        assert_eq!(r2.mode, RouteMode::Multi);
        assert_eq!(r2.effective_targets.len(), 2);
        assert!((r2.effective_targets[0].gain - 0.5).abs() < 1e-6);
        assert!((r2.effective_targets[1].gain - 0.9).abs() < 1e-6);
    }

    #[test]
    fn single_device_custom_route_does_not_consume_virtual_cable() {
        let dev_a = phys("{a}", "{cid-a}", "设备 A");
        let dev_b = phys("{b}", "{cid-b}", "设备 B");
        let online = vec![dev_a.clone(), dev_b.clone()];

        let mut mgr = AppRouteManager::new(4);
        let c = mgr.set_route("chrome.exe", vec![spec(&dev_b, 1.0)]).unwrap();
        assert_eq!(c, None, "单设备直连不应占用虚拟多路通道");
        assert_eq!(mgr.active_cable_count(), 0);

        let r = mgr.resolve_for("chrome.exe", &online, Some(&dev_a));
        assert_eq!(r.mode, RouteMode::Single);
        assert_eq!(r.effective_targets[0].endpoint_id, "{b}");
    }

    #[test]
    fn hotplug_partial_disconnect_fallback_and_reconnect_recovery() {
        let dev_a = phys("{a}", "{cid-a}", "设备 A（默认）");
        let dev_b = phys("{b}", "{cid-b}", "设备 B（USB 耳机）");
        let dev_c = phys("{c}", "{cid-c}", "设备 C（桌面音箱）");

        let mut mgr = AppRouteManager::new(4);
        mgr.set_route("app2.exe", vec![spec(&dev_b, 0.6), spec(&dev_c, 0.9)])
            .unwrap();

        // 1. B 断开 -> 自动仅输出至 C，期望列表保持 {B, C} 与原虚拟线缆
        let only_ac = vec![dev_a.clone(), dev_c.clone()];
        let r = mgr.resolve_for("app2.exe", &only_ac, Some(&dev_a));
        assert_eq!(r.mode, RouteMode::Multi);
        assert!(r.degraded);
        assert_eq!(r.effective_targets.len(), 1);
        assert_eq!(r.effective_targets[0].endpoint_id, "{c}");
        assert_eq!(r.offline_labels, vec!["设备 B（USB 耳机）"]);
        assert_eq!(r.desired_targets.len(), 2);

        // 2. B 换 USB 口插回（endpoint_id 变为 {b2}，container_id 不变）-> 自动恢复 {B, C} 且保留 0.6/0.9 增益
        let dev_b_replugged = phys("{b2}", "{cid-b}", "设备 B（USB 耳机）");
        let all_online = vec![dev_a.clone(), dev_b_replugged.clone(), dev_c.clone()];
        let r_restored = mgr.resolve_for("app2.exe", &all_online, Some(&dev_a));
        assert!(!r_restored.degraded);
        assert_eq!(r_restored.effective_targets.len(), 2);
        assert_eq!(r_restored.effective_targets[0].endpoint_id, "{b2}");
        assert!((r_restored.effective_targets[0].gain - 0.6).abs() < 1e-6);

        // 3. B 和 C 同时断开（含重启软件后重新加载持久化场景）-> 自动回退到默认设备 A
        let dir = std::env::temp_dir().join(format!("submixr-route-{}", std::process::id()));
        let path = dir.join("app_routes.json");
        mgr.save_to(&path).unwrap();
        let reloaded = AppRouteManager::load_from(&path, 4);

        let only_a = vec![dev_a.clone()];
        let r_fallback = reloaded.resolve_for("app2.exe", &only_a, Some(&dev_a));
        assert_eq!(r_fallback.mode, RouteMode::Fallback);
        assert!(r_fallback.degraded);
        assert_eq!(r_fallback.effective_targets.len(), 1);
        assert_eq!(r_fallback.effective_targets[0].endpoint_id, "{a}");
        assert!(r_fallback.effective_targets[0].is_fallback);
        assert_eq!(r_fallback.desired_targets.len(), 2);

        // 4. B 重新连接 -> 立刻撤下 A，恢复 B
        let with_ab = vec![dev_a.clone(), dev_b_replugged];
        let r_recovered = reloaded.resolve_for("app2.exe", &with_ab, Some(&dev_a));
        assert_eq!(r_recovered.mode, RouteMode::Multi);
        assert_eq!(r_recovered.effective_targets.len(), 1);
        assert_eq!(r_recovered.effective_targets[0].endpoint_id, "{b2}");
        assert!(!r_recovered.effective_targets[0].is_fallback);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_cable_pool_limit_and_releases_on_clear() {
        let dev_a = phys("{a}", "{cid-a}", "A");
        let dev_b = phys("{b}", "{cid-b}", "B");

        let mut mgr = AppRouteManager::new(2);
        mgr.set_route("app1.exe", vec![spec(&dev_a, 1.0), spec(&dev_b, 1.0)])
            .unwrap();
        mgr.set_route("app2.exe", vec![spec(&dev_a, 1.0), spec(&dev_b, 1.0)])
            .unwrap();
        let err = mgr
            .set_route("app3.exe", vec![spec(&dev_a, 1.0), spec(&dev_b, 1.0)])
            .unwrap_err();
        assert!(err.contains("已全部占用"));

        mgr.clear_route("app1.exe");
        assert_eq!(mgr.active_cable_count(), 1);
        let c3 = mgr
            .set_route("app3.exe", vec![spec(&dev_a, 1.0), spec(&dev_b, 1.0)])
            .unwrap();
        assert_eq!(c3, Some(0), "释放后的空闲槽位应被复用");
    }

    #[test]
    fn shared_container_and_null_guid_devices_resolve_independently() {
        // 场景 A：共享同一个有效 container_id（如显卡 HDMI+DP、双通道耳机 Game+Chat）
        let shared_cid = "{11111111-2222-3333-4444-555555555555}";
        let dev_game = phys("{ep-game}", shared_cid, "Headset Game");
        let dev_chat = phys("{ep-chat}", shared_cid, "Headset Chat");
        // 场景 B：均上报全零 GUID_NULL 的两个不相关设备
        let null_guid = "{00000000-0000-0000-0000-000000000000}";
        let dev_null_1 = phys("{ep-null-1}", null_guid, "Speakers A");
        let dev_null_2 = phys("{ep-null-2}", null_guid, "Speakers B");

        let online = vec![
            dev_game.clone(),
            dev_chat.clone(),
            dev_null_1.clone(),
            dev_null_2.clone(),
        ];

        let mut mgr = AppRouteManager::new(4);
        mgr.set_route(
            "dual.exe",
            vec![
                spec(&dev_game, 0.8),
                spec(&dev_chat, 0.6),
                spec(&dev_null_1, 1.0),
                spec(&dev_null_2, 0.5),
            ],
        )
        .unwrap();

        let resolved = mgr.resolve_for("dual.exe", &online, Some(&dev_game));
        assert_eq!(resolved.effective_targets.len(), 4);
        assert_eq!(resolved.effective_targets[0].endpoint_id, "{ep-game}");
        assert_eq!(resolved.effective_targets[1].endpoint_id, "{ep-chat}");
        assert_eq!(resolved.effective_targets[2].endpoint_id, "{ep-null-1}");
        assert_eq!(resolved.effective_targets[3].endpoint_id, "{ep-null-2}");
    }

    #[test]
    fn strategy_switch_releases_and_reclaims_virtual_cable() {
        let dev_a = phys("{a}", "{cid-a}", "A");
        let dev_b = phys("{b}", "{cid-b}", "B");
        let online = vec![dev_a.clone(), dev_b.clone()];

        let mut mgr = AppRouteManager::new(2);
        let c0 = mgr
            .set_route("locked_app.exe", vec![spec(&dev_a, 1.0), spec(&dev_b, 0.8)])
            .unwrap();
        assert_eq!(c0, Some(0));
        assert_eq!(mgr.active_cable_count(), 1);

        let c_mirror = mgr
            .set_strategy("locked_app.exe", MultiOutStrategy::LoopbackMirror)
            .unwrap();
        assert_eq!(c_mirror, None, "切为拷贝镜像模式应立即释放虚拟线缆");
        assert_eq!(mgr.active_cable_count(), 0);

        let r_mirror = mgr.resolve_for("locked_app.exe", &online, Some(&dev_a));
        assert_eq!(r_mirror.mode, RouteMode::Multi);
        assert_eq!(r_mirror.strategy, MultiOutStrategy::LoopbackMirror);
        assert_eq!(r_mirror.assigned_cable, None);

        let c_back = mgr
            .set_strategy("locked_app.exe", MultiOutStrategy::VirtualCable)
            .unwrap();
        assert_eq!(c_back, Some(0), "切回虚拟线缆模式应重新分配通道");
        assert_eq!(mgr.active_cable_count(), 1);
    }

    #[test]
    fn legacy_json_without_strategy_defaults_to_virtual_cable() {
        let legacy = r#"{"schema_version":2,"routes":[{"exe_name":"a.exe","targets":[],"assigned_cable":null}]}"#;
        let parsed: PersistedRoutesFile = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.routes[0].strategy, MultiOutStrategy::VirtualCable);
        assert_eq!(parsed.routes[0].display_name, None);
    }

    #[test]
    fn delay_clamps_to_150ms_and_notice_strips_driver_parentheses() {
        let dev_a = phys("{a}", "{cid-a}", "桌面有源音箱 A (Realtek High Definition Audio)");
        let dev_b = phys("{b}", "{cid-b}", "有线头戴耳机 B (USB-C DAC Audio)");
        let dev_c = phys("{c}", "{cid-c}", "无线蓝牙耳机 C (WH-1000XM5 Stereo)");

        assert_eq!(short_device_name(&dev_b.label), "有线头戴耳机 B");
        assert_eq!(short_device_name("设备 B（USB 耳机）"), "设备 B");

        let mut mgr = AppRouteManager::new(4);
        mgr.set_route(
            "music.exe",
            vec![
                AppTargetSpec::new(StoredFingerprint::from(&dev_b.fingerprint), &dev_b.label, 1.0, 220),
                AppTargetSpec::new(StoredFingerprint::from(&dev_c.fingerprint), &dev_c.label, 0.9, -220),
            ],
        )
        .unwrap();
        let saved = mgr.get("music.exe").unwrap();
        assert_eq!(saved.targets[0].delay_ms, DELAY_LIMIT_MS);
        assert_eq!(saved.targets[1].delay_ms, -DELAY_LIMIT_MS);

        // 两台全部断开 -> 剥离括号驱动名并合并计数
        let fallback = mgr.resolve_for("music.exe", &[dev_a.clone()], Some(&dev_a));
        let notice = fallback.notice.unwrap();
        assert!(notice.contains("「有线头戴耳机 B」等 2 台设备已断开"), "实际：{notice}");
        assert!(notice.contains("「桌面有源音箱 A」"), "实际：{notice}");
        assert!(!notice.contains("USB-C DAC Audio"), "不应包含括号驱动名：{notice}");

        // 单台断开 -> 剥离括号驱动名
        let partial = mgr.resolve_for("music.exe", &[dev_a.clone(), dev_c.clone()], Some(&dev_a));
        let p_notice = partial.notice.unwrap();
        assert!(p_notice.contains("「有线头戴耳机 B」已断开"), "实际：{p_notice}");
        assert!(p_notice.contains("「无线蓝牙耳机 C」"), "实际：{p_notice}");
        assert!(!p_notice.contains("WH-1000XM5"), "不应包含括号驱动名：{p_notice}");
    }
}
