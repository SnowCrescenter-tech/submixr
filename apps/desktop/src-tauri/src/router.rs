//! 路由状态机：设备记忆 / 降级 / Multi-Out 分支
//!
//! 对应 PRD §7.2 五条降级规则：
//!
//! 1. **默认送默认设备**
//! 2. 用户可单独调整每个应用的输出
//! 3. **记忆上一次送的设备**
//! 4. **设备无连接时自动降级到默认设备**
//! 5. 设备重连后自动恢复原路由
//!
//! 以及 PRD §5.4 的 Multi-Out 控件语义：
//!
//! ```text
//! ┌─ 应用卡片（Multi-Out 中）──────────┐
//! │  原设备音量（端点级） ─●─── 65%     │  ← 只影响"原生那一份"
//! │  ──────────────────────────────    │
//! │  分路增益                           │
//! │    耳机 ●─────── 100%               │  ← 引擎级，各分路独立
//! │    音箱 ●─────    65%               │
//! │  ⓘ 会话音量会同时影响所有分路        │
//! └────────────────────────────────────┘
//! ```
//!
//! **关键区分（v0 完全没写，写错会被打回）**：
//! - **会话音量（端点级）** = `ISimpleAudioVolume`，只影响该应用送到
//!   **"原生那一份"**（默认设备）的响度
//! - **分路增益（引擎级）** = `FanoutEngine::set_branch_ratio`，每路独立
//! - 两者相乘才决定最终每路的实际响度 → 所以 UI 必须**同时显示**并给出提示

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use submixr_audio::DeviceFingerprint;

use crate::audio_common::DELAY_LIMIT_MS;

/// 可序列化的设备指纹。
///
/// 为什么不直接用 `submixr_audio::DeviceFingerprint` 序列化：
/// 该 crate 的 `DeviceFingerprint` 没有 `#[derive(Serialize, Deserialize)]`
/// （M2 只为内存匹配设计，从未打算持久化）。
/// 本类型字段与它逐一对应，提供双向 `From` 转换，
/// 这样 `.submixr.json` 能存设备记忆，同时不侵入 M2 的 crate。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredFingerprint {
    /// 端点 ID
    pub endpoint_id: String,
    /// 容器 ID（跨换口稳定）
    pub container_id: String,
    /// 设备别名
    pub friendly_alias: String,
}

impl From<&DeviceFingerprint> for StoredFingerprint {
    fn from(f: &DeviceFingerprint) -> Self {
        Self {
            endpoint_id: f.endpoint_id.clone(),
            container_id: f.container_id.clone(),
            friendly_alias: f.friendly_alias.clone(),
        }
    }
}

impl From<StoredFingerprint> for DeviceFingerprint {
    fn from(s: StoredFingerprint) -> Self {
        DeviceFingerprint {
            endpoint_id: s.endpoint_id,
            container_id: s.container_id,
            friendly_alias: s.friendly_alias,
        }
    }
}

/// 一个分路（设备）配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchConfig {
    /// 设备指纹（跨 USB 换口稳定）
    pub fingerprint: StoredFingerprint,
    /// 用户看到的设备名
    pub label: String,
    /// 引擎级增益 0.0–1.0（`FanoutEngine::set_branch_ratio`）
    pub ratio: f64,
    /// 延迟补偿 -150..+150 ms（与 [`DELAY_LIMIT_MS`] 一致）
    pub delay_ms: i32,
    /// 是否被用户勾选（设备勾选列表）
    pub enabled: bool,
}

impl BranchConfig {
    /// 新分路（默认全量增益、零延迟、已启用）。
    pub fn new(label: impl Into<String>, fingerprint: &DeviceFingerprint) -> Self {
        Self {
            fingerprint: StoredFingerprint::from(fingerprint),
            label: label.into(),
            ratio: 1.0,
            delay_ms: 0,
            enabled: true,
        }
    }
}

/// 单个应用的路由配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppRoute {
    /// 应用 exe 名（聚合键）
    pub exe_name: String,
    /// **端点级**会话音量 0.0–1.0（只影响"原生那一份"）
    pub session_volume: f32,
    /// **端点级**静音
    pub session_muted: bool,
    /// 选中的分路（勾选列表 → 只存 enabled 的分路索引）
    pub selected_branches: Vec<usize>,
    /// 该应用是否走 Multi-Out（否则只走默认设备）
    pub multi_out: bool,
}

impl AppRoute {
    /// 默认路由：只走默认设备，音量 100%。
    pub fn default_for(exe_name: impl Into<String>) -> Self {
        Self {
            exe_name: exe_name.into(),
            session_volume: 1.0,
            session_muted: false,
            selected_branches: Vec::new(),
            multi_out: false,
        }
    }
}

/// 设备降级结果（用于 UI 提示"已降级"）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DegradeReason {
    /// 正常，无降级
    None,
    /// 设备无连接 → 已降级到默认设备（PRD §7.2 规则 4）
    Disconnected,
    /// 指纹匹配度过低，拒绝打开（宁可不动也不开错设备）
    LowConfidence,
}

/// 一条路由的解析结果。
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedRoute {
    /// 应用名
    pub exe_name: String,
    /// 实际要送的分路标签
    pub active_labels: Vec<String>,
    /// 是否发生降级
    pub degraded: DegradeReason,
    /// 提示文案（给 UI 直接显示）
    pub notice: Option<String>,
}

/// 路由表（可持久化）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingTable {
    /// 分路列表（顺序决定 `FanoutEngine` 的 branch index）
    pub branches: Vec<BranchConfig>,
    /// 应用路由
    pub apps: HashMap<String, AppRoute>,
    /// 上次使用的主设备指纹（PRD §7.2 规则 3：记忆上一次送的设备）
    pub last_default: Option<StoredFingerprint>,
}

impl Default for RoutingTable {
    fn default() -> Self {
        Self {
            branches: Vec::new(),
            apps: HashMap::new(),
            last_default: None,
        }
    }
}

/// 路由状态机。
pub struct Router {
    table: Mutex<RoutingTable>,
    /// 当前在线设备（endpoint_id 集合），用于降级判定
    online: Mutex<Vec<String>>,
}

impl Router {
    /// 新建。
    pub fn new() -> Self {
        Self {
            table: Mutex::new(RoutingTable::default()),
            online: Mutex::new(Vec::new()),
        }
    }

    /// 设置当前在线设备（每次枚举后调用）。
    pub fn set_online(&self, endpoint_ids: Vec<String>) {
        *self.online.lock().unwrap() = endpoint_ids;
    }

    /// 快照（前端渲染用）。
    pub fn snapshot(&self) -> RoutingTable {
        self.table.lock().unwrap().clone()
    }

    /// 添加/更新分路。
    pub fn upsert_branch(&self, b: BranchConfig) -> usize {
        let mut t = self.table.lock().unwrap();
        if let Some(i) = t
            .branches
            .iter()
            .position(|x| x.fingerprint.endpoint_id == b.fingerprint.endpoint_id)
        {
            t.branches[i] = b;
            i
        } else {
            t.branches.push(b);
            t.branches.len() - 1
        }
    }

    /// 删除分路。
    pub fn remove_branch(&self, index: usize) -> bool {
        let mut t = self.table.lock().unwrap();
        if index < t.branches.len() {
            t.branches.remove(index);
            true
        } else {
            false
        }
    }

    /// 设置分路增益（引擎级）。
    pub fn set_branch_ratio(&self, index: usize, ratio: f64) -> bool {
        let mut t = self.table.lock().unwrap();
        if let Some(b) = t.branches.get_mut(index) {
            b.ratio = ratio.clamp(0.0, 1.0);
            true
        } else {
            false
        }
    }

    /// 设置分路延迟补偿（±[`DELAY_LIMIT_MS`] ms）。
    pub fn set_branch_delay(&self, index: usize, ms: i32) -> bool {
        let mut t = self.table.lock().unwrap();
        if let Some(b) = t.branches.get_mut(index) {
            b.delay_ms = ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
            true
        } else {
            false
        }
    }

    /// 设置应用路由。
    pub fn set_app(&self, route: AppRoute) {
        let mut t = self.table.lock().unwrap();
        t.apps.insert(route.exe_name.clone(), route);
    }

    /// 读应用路由（没有则返回默认）。
    pub fn app_route(&self, exe: &str) -> AppRoute {
        self.table
            .lock()
            .unwrap()
            .apps
            .get(exe)
            .cloned()
            .unwrap_or_else(|| AppRoute::default_for(exe))
    }

    /// 解析某应用**实际**要送到哪些分路，并给出降级原因。
    ///
    /// 这就是 PRD §7.2 规则 4/5 的落地：设备拔掉 → 降级到默认；
    /// 重连（endpoint_id 回到 online 列表）→ 自动恢复。
    pub fn resolve(&self, exe: &str) -> ResolvedRoute {
        let table = self.table.lock().unwrap();
        let online = self.online.lock().unwrap();
        let route = table
            .apps
            .get(exe)
            .cloned()
            .unwrap_or_else(|| AppRoute::default_for(exe));

        if !route.multi_out {
            return ResolvedRoute {
                exe_name: exe.to_string(),
                active_labels: vec!["默认设备".to_string()],
                degraded: DegradeReason::None,
                notice: None,
            };
        }

        let mut active = Vec::new();
        let mut any_disconnected = false;
        for &i in &route.selected_branches {
            let Some(b) = table.branches.get(i) else {
                continue;
            };
            if !b.enabled {
                continue;
            }
            if online.iter().any(|id| id == &b.fingerprint.endpoint_id) {
                active.push(b.label.clone());
            } else {
                any_disconnected = true;
            }
        }

        // 规则 4：全掉线 → 降级到默认设备
        if active.is_empty() {
            return ResolvedRoute {
                exe_name: exe.to_string(),
                active_labels: vec!["默认设备".to_string()],
                degraded: DegradeReason::Disconnected,
                notice: Some("所选设备均已断开，已降级到默认设备".to_string()),
            };
        }

        ResolvedRoute {
            exe_name: exe.to_string(),
            active_labels: active,
            degraded: if any_disconnected {
                DegradeReason::Disconnected
            } else {
                DegradeReason::None
            },
            notice: if any_disconnected {
                Some("部分设备已断开，已自动跳过".to_string())
            } else {
                None
            },
        }
    }

    /// 序列化为 JSON（PRD §7.1 `.submixr.json`）。
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.snapshot())
    }

    /// 从 JSON 反序列化。
    pub fn load_json(&self, s: &str) -> Result<(), serde_json::Error> {
        let t: RoutingTable = serde_json::from_str(s)?;
        *self.table.lock().unwrap() = t;
        Ok(())
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

/// 计算某分路的最终实际响度（端点级 × 引擎级）。
///
/// UI 必须能解释"为什么我把分路增益拖到 50% 但声音还是 25%"——
/// 因为会话音量也在乘。
pub fn effective_gain(session_volume: f32, session_muted: bool, branch_ratio: f64) -> f64 {
    if session_muted {
        0.0
    } else {
        session_volume.clamp(0.0, 1.0) as f64 * branch_ratio.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(id: &str) -> StoredFingerprint {
        StoredFingerprint {
            endpoint_id: id.to_string(),
            container_id: String::new(),
            friendly_alias: id.to_string(),
        }
    }

    #[test]
    fn default_route_goes_to_default_device() {
        let r = Router::new();
        let res = r.resolve("Spotify.exe");
        assert_eq!(res.degraded, DegradeReason::None);
        assert_eq!(res.active_labels, vec!["默认设备"]);
    }

    #[test]
    fn disconnected_branch_degrades_to_default() {
        let r = Router::new();
        r.upsert_branch(BranchConfig::new("耳机", &fp("A").into()));
        r.set_online(vec![]); // 全部掉线
        r.set_app(AppRoute {
            exe_name: "Spotify.exe".into(),
            session_volume: 1.0,
            session_muted: false,
            selected_branches: vec![0],
            multi_out: true,
        });
        let res = r.resolve("Spotify.exe");
        assert_eq!(res.degraded, DegradeReason::Disconnected);
        assert_eq!(res.active_labels, vec!["默认设备"]);
        assert!(res.notice.is_some());
    }

    #[test]
    fn reconnect_restores_route() {
        let r = Router::new();
        r.upsert_branch(BranchConfig::new("耳机", &fp("A").into()));
        r.set_app(AppRoute {
            exe_name: "Spotify.exe".into(),
            session_volume: 1.0,
            session_muted: false,
            selected_branches: vec![0],
            multi_out: true,
        });
        // 掉线 → 降级
        r.set_online(vec![]);
        assert_eq!(r.resolve("Spotify.exe").degraded, DegradeReason::Disconnected);
        // 重连 → 自动恢复（规则 5）
        r.set_online(vec!["A".into()]);
        let res = r.resolve("Spotify.exe");
        assert_eq!(res.degraded, DegradeReason::None);
        assert_eq!(res.active_labels, vec!["耳机"]);
    }

    #[test]
    fn partial_disconnect_skips_only_missing() {
        let r = Router::new();
        r.upsert_branch(BranchConfig::new("耳机", &fp("A").into()));
        r.upsert_branch(BranchConfig::new("音箱", &fp("B").into()));
        r.set_online(vec!["B".into()]); // 耳机掉了
        r.set_app(AppRoute {
            exe_name: "x".into(),
            session_volume: 1.0,
            session_muted: false,
            selected_branches: vec![0, 1],
            multi_out: true,
        });
        let res = r.resolve("x");
        assert_eq!(res.active_labels, vec!["音箱"]);
        assert_eq!(res.degraded, DegradeReason::Disconnected);
    }

    #[test]
    fn effective_gain_multiplies_both_levels() {
        // 端点级 65% × 引擎级 50% = 32.5%
        //
        // 容差用 1e-6 而非 1e-9：`session_volume` 是 **f32**（WASAPI 原生就是
        // float32），转 f64 后 `0.65f32 as f64 == 0.6499999761581421`，
        // 乘积与 0.325 差约 1.19e-8。这是输入位宽决定的，不是逻辑错误
        // （1e-9 容差会误报——本测试首跑即踩到）。
        let g = effective_gain(0.65, false, 0.5);
        assert!((g - 0.325).abs() < 1e-6, "实际 {g}，应在 f32 精度内接近 32.5%");

        // 静音直接归零，与分路增益无关
        assert_eq!(effective_gain(1.0, true, 1.0), 0.0);
        // 边界
        assert_eq!(effective_gain(1.0, false, 1.0), 1.0);
        assert_eq!(effective_gain(0.0, false, 1.0), 0.0);
    }

    #[test]
    fn delay_clamped_to_pm_limit() {
        let r = Router::new();
        r.upsert_branch(BranchConfig::new("耳机", &fp("A").into()));
        r.set_branch_delay(0, 500);
        assert_eq!(r.snapshot().branches[0].delay_ms, DELAY_LIMIT_MS);
        r.set_branch_delay(0, -500);
        assert_eq!(r.snapshot().branches[0].delay_ms, -DELAY_LIMIT_MS);
    }

    #[test]
    fn json_roundtrip() {
        let r = Router::new();
        r.upsert_branch(BranchConfig::new("耳机", &fp("A").into()));
        r.set_app(AppRoute::default_for("Spotify.exe"));
        let j = r.to_json().expect("序列化");
        let r2 = Router::new();
        r2.load_json(&j).expect("反序列化");
        assert_eq!(r2.snapshot().branches.len(), 1);
        assert!(r2.snapshot().apps.contains_key("Spotify.exe"));
    }
}
