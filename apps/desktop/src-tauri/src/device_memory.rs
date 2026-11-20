//! 设备记忆 / 断连降级 / 重连恢复（PRD §7.2）
//!
//! # 用户明确要求的 5 条行为
//!
//! 1. 默认送默认设备
//! 2. 用户可单独调整每个应用的输出
//! 3. **记忆上一次送的设备**
//! 4. **设备无连接时自动降级到默认设备**
//! 5. **设备重连后自动恢复原路由**
//!
//! 本模块只做**纯决策逻辑**（可单测），不碰 COM。真正的设备枚举/路由由
//! 调用方（`session.rs` / `policy.rs`）提供，这样决策可以被完整测试覆盖。
//!
//! # 复用 M2 的 `DeviceFingerprint`
//!
//! `submixr_audio::DeviceFingerprint { endpoint_id, container_id, friendly_alias }`
//! 支持 **USB 换口重连匹配**：同一个物理设备换到另一个 USB 口，`endpoint_id`
//! 会变，但 `container_id` 不变。
//!
//! ## M2 发现的坑（必须处理）
//!
//! Windows 对**不报告容器归属**的设备返回**哨兵值**而不是空串：
//! `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`
//!
//! 直接拿它做匹配会让**所有**这类设备互相"匹配成功" —— 必须先用
//! `is_usable_container_id()` 过滤，退化为按 `endpoint_id` 匹配。

use std::collections::HashMap;

use submixr_audio::DeviceFingerprint;

/// Windows 对"不报告容器归属"的设备返回的哨兵值。
///
/// 实测来源：M2 `fingerprint.rs`（`is_usable_container_id()`）。
pub const SENTINEL_CONTAINER_ID: &str = "{00000000-0000-0000-ffff-ffffffffffff}";

/// 判断 container_id 是否可用于匹配。
///
/// 空串、全零哨兵值都不可用 —— 此时只能退化为按 `endpoint_id` 匹配。
pub fn is_usable_container_id(cid: &str) -> bool {
    let c = cid.trim();
    if c.is_empty() {
        return false;
    }
    // 大小写不敏感比较（Windows 返回的 GUID 大小写不稳定）
    !c.eq_ignore_ascii_case(SENTINEL_CONTAINER_ID)
        && !c.eq_ignore_ascii_case("{00000000-0000-0000-ffff-ffffffffffff}")
}

/// 一个应用的路由记忆。
#[derive(Debug, Clone, PartialEq)]
pub struct RouteMemory {
    /// 应用 exe 名（小写，用作 key）
    pub exe_name: String,
    /// 用户**选择**的设备指纹（可能是当前不在线的设备）
    pub desired: DeviceFingerprint,
    /// 该设备最后一次确认在线的时间戳（ms）
    pub last_seen_ms: u64,
}

/// 设备状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevicePresence {
    /// 设备在线且可用
    Online,
    /// 设备已知但当前不在线（拔掉/禁用）
    Offline,
}

/// 一次路由决策的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct RouteDecision {
    /// 最终要用的端点 ID
    pub endpoint_id: String,
    /// 是否发生了降级（用户选的设备不在线 → 用了默认设备）
    pub degraded: bool,
    /// 降级时，原本想要的设备（用于重连后恢复 + UI 提示）
    pub wanted: Option<DeviceFingerprint>,
    /// 决策理由（写日志/UI 提示用）
    pub reason: DecisionReason,
}

/// 决策理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionReason {
    /// 用户没为该应用指定设备 → 送默认设备（用户要求第 1 条）
    NoPreference,
    /// 用户指定的设备在线 → 直接用（第 2、3 条）
    DesiredOnline,
    /// 用户指定的设备不在线 → 降级到默认设备（第 4 条）
    DesiredOfflineFallback,
    /// 用户指定的设备不在线，且**没有**默认设备可用
    NoDeviceAvailable,
}

/// 设备路由管理器（纯逻辑）。
#[derive(Debug, Default)]
pub struct DeviceRouter {
    /// exe 名 → 路由记忆
    memories: HashMap<String, RouteMemory>,
    /// 当前在线的设备（每次刷新时更新）
    online: Vec<DeviceFingerprint>,
    /// 当前默认设备（可能为 None：没有任何可用输出端点）
    default_device: Option<DeviceFingerprint>,
    /// 累计降级次数（遥测）
    degradations: u64,
    /// 累计恢复次数（遥测）
    recoveries: u64,
}

impl DeviceRouter {
    /// 空路由器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 更新在线设备列表与默认设备。
    ///
    /// 返回**本次刷新中"从离线变回在线"的设备**——它们是需要恢复路由的候选
    /// （用户要求第 5 条）。
    pub fn update_presence(
        &mut self,
        online: Vec<DeviceFingerprint>,
        default_device: Option<DeviceFingerprint>,
    ) -> Vec<DeviceFingerprint> {
        let previously_online = std::mem::take(&mut self.online);
        self.online = online.clone();
        self.default_device = default_device;

        // 找出"上次不在线、这次在线"的设备
        let mut recovered = Vec::new();
        for dev in &self.online {
            let was_online = previously_online
                .iter()
                .any(|d| same_physical_device(d, dev));
            if !was_online && !previously_online.is_empty() {
                recovered.push(dev.clone());
            }
        }
        recovered
    }

    /// 记录用户为某应用选的设备（第 2、3 条）。
    pub fn remember(&mut self, exe_name: &str, device: DeviceFingerprint, now_ms: u64) {
        let key = exe_name.to_ascii_lowercase();
        self.memories.insert(
            key.clone(),
            RouteMemory {
                exe_name: key,
                desired: device,
                last_seen_ms: now_ms,
            },
        );
    }

    /// 忘记某应用的路由（用户"恢复默认"时调用）。
    pub fn forget(&mut self, exe_name: &str) -> bool {
        self.memories.remove(&exe_name.to_ascii_lowercase()).is_some()
    }

    /// 查询某应用记住的设备。
    pub fn memory_for(&self, exe_name: &str) -> Option<&RouteMemory> {
        self.memories.get(&exe_name.to_ascii_lowercase())
    }

    /// 为某应用决定实际用哪个端点。
    ///
    /// 这是 PRD §7.2 五条规则的**完整决策实现**。
    pub fn decide(&mut self, exe_name: &str) -> RouteDecision {
        let desired = self.memory_for(exe_name).map(|m| m.desired.clone());

        let Some(want) = desired else {
            // 第 1 条：没有偏好 → 送默认设备
            return match &self.default_device {
                Some(d) => RouteDecision {
                    endpoint_id: d.endpoint_id.clone(),
                    degraded: false,
                    wanted: None,
                    reason: DecisionReason::NoPreference,
                },
                None => RouteDecision {
                    endpoint_id: String::new(),
                    degraded: false,
                    wanted: None,
                    reason: DecisionReason::NoDeviceAvailable,
                },
            };
        };

        // 第 3 条：检查记住的设备是否在线（支持 USB 换口重连）
        if let Some(actual) = self
            .online
            .iter()
            .find(|d| same_physical_device(d, &want))
        {
            return RouteDecision {
                endpoint_id: actual.endpoint_id.clone(),
                degraded: false,
                wanted: None,
                reason: DecisionReason::DesiredOnline,
            };
        }

        // 第 4 条：用户选的设备不在线 → 降级到默认设备
        self.degradations += 1;
        match &self.default_device {
            Some(d) => RouteDecision {
                endpoint_id: d.endpoint_id.clone(),
                degraded: true,
                wanted: Some(want),
                reason: DecisionReason::DesiredOfflineFallback,
            },
            None => RouteDecision {
                endpoint_id: String::new(),
                degraded: true,
                wanted: Some(want),
                reason: DecisionReason::NoDeviceAvailable,
            },
        }
    }

    /// 设备重连后，找出所有需要恢复的应用（第 5 条）。
    ///
    /// 返回 `(exe_name, endpoint_id)` 列表 —— 调用方据此重新下发路由。
    pub fn recoveries_for(&mut self, reconnected: &[DeviceFingerprint]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (exe, mem) in &self.memories {
            for dev in reconnected {
                if same_physical_device(&mem.desired, dev) {
                    out.push((exe.clone(), dev.endpoint_id.clone()));
                    self.recoveries += 1;
                    break;
                }
            }
        }
        out
    }

    /// 降级次数（遥测）。
    pub fn degradation_count(&self) -> u64 {
        self.degradations
    }

    /// 恢复次数（遥测）。
    pub fn recovery_count(&self) -> u64 {
        self.recoveries
    }

    /// 记忆条目数。
    pub fn memory_count(&self) -> usize {
        self.memories.len()
    }
}

/// 判断两个指纹是否指**同一个物理设备**。
///
/// # 匹配策略（按优先级）
///
/// 1. `endpoint_id` 完全相同 → 同一个端点，直接匹配
/// 2. 两者 `container_id` 都可用，且相等 → **同一物理设备换了端口**
///    （USB 换口后 endpoint_id 变、container_id 不变）
/// 3. 否则不匹配
///
/// # 为什么必须过滤哨兵 container_id
///
/// Windows 对不报告容器归属的设备返回
/// `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`。
/// 若不过滤，两台毫不相干的这类设备会 `container_id` 相等 → **误判为同一设备**，
/// 后果是把 A 设备的路由套到 B 设备上。M2 已实测并处理。
pub fn same_physical_device(a: &DeviceFingerprint, b: &DeviceFingerprint) -> bool {
    if a.endpoint_id == b.endpoint_id {
        return true;
    }
    if is_usable_container_id(&a.container_id) && is_usable_container_id(&b.container_id) {
        return a.container_id.eq_ignore_ascii_case(&b.container_id);
    }
    false
}

/// 便捷构造（测试用）。
fn dev(endpoint_id: &str, container_id: &str, alias: &str) -> DeviceFingerprint {
    DeviceFingerprint {
        endpoint_id: endpoint_id.into(),
        container_id: container_id.into(),
        friendly_alias: alias.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EP_USB: &str = "{0.0.0.00000000}.{aaaa}";
    const EP_USB_OTHER_PORT: &str = "{0.0.0.00000000}.{bbbb}";
    const EP_HDMI: &str = "{0.0.0.00000000}.{cccc}";
    const CID_USB: &str = "{11111111-1111-1111-1111-111111111111}";
    const CID_HDMI: &str = "{22222222-2222-2222-2222-222222222222}";

    fn usb() -> DeviceFingerprint { dev(EP_USB, CID_USB, "USB Headset") }
    fn usb_other_port() -> DeviceFingerprint { dev(EP_USB_OTHER_PORT, CID_USB, "USB Headset") }
    fn hdmi() -> DeviceFingerprint { dev(EP_HDMI, CID_HDMI, "HDMI Speakers") }

    // ---- 第 1 条：默认送默认设备 ----

    #[test]
    fn rule1_no_preference_goes_to_default() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb(), hdmi()], Some(hdmi()));
        let d = r.decide("game.exe");
        assert_eq!(d.endpoint_id, EP_HDMI);
        assert!(!d.degraded);
        assert_eq!(d.reason, DecisionReason::NoPreference);
    }

    // ---- 第 2、3 条：可单独指定 + 记忆 ----

    #[test]
    fn rule23_remembers_and_uses_user_choice() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb(), hdmi()], Some(hdmi()));
        r.remember("spotify.exe", usb(), 1000);
        let d = r.decide("spotify.exe");
        assert_eq!(d.endpoint_id, EP_USB, "应使用用户指定的 USB 而不是默认 HDMI");
        assert!(!d.degraded);
        assert_eq!(d.reason, DecisionReason::DesiredOnline);
    }

    #[test]
    fn rule23_exe_name_case_insensitive() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb()], Some(hdmi()));
        r.remember("SPOTIFY.EXE", usb(), 1);
        // 大小写不同也要能查到记忆
        assert!(r.memory_for("Spotify.exe").is_some());
        assert_eq!(r.decide("spotify.exe").endpoint_id, EP_USB);
    }

    // ---- USB 换口重连（M2 指纹的核心价值）----

    #[test]
    fn usb_moved_to_other_port_still_matches() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb()], Some(hdmi()));
        r.remember("game.exe", usb(), 1);
        // 用户把 USB 耳机换到另一个口：endpoint_id 变了，container_id 没变
        r.update_presence(vec![usb_other_port(), hdmi()], Some(hdmi()));
        let d = r.decide("game.exe");
        assert_eq!(d.endpoint_id, EP_USB_OTHER_PORT, "换口后应仍匹配到同一物理设备");
        assert!(!d.degraded, "换口不算降级");
    }

    // ---- 第 4 条：无连接时降级 ----

    #[test]
    fn rule4_offline_device_degrades_to_default() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb(), hdmi()], Some(hdmi()));
        r.remember("game.exe", usb(), 1);
        // USB 被拔掉
        r.update_presence(vec![hdmi()], Some(hdmi()));
        let d = r.decide("game.exe");
        assert_eq!(d.endpoint_id, EP_HDMI, "应降级到默认设备");
        assert!(d.degraded, "必须标记为降级（UI 要提示）");
        assert_eq!(d.wanted.as_ref().unwrap().endpoint_id, EP_USB, "要记住原本想要的设备");
        assert_eq!(d.reason, DecisionReason::DesiredOfflineFallback);
        assert_eq!(r.degradation_count(), 1);
    }

    #[test]
    fn rule4_no_default_available_reports_no_device() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb()], Some(usb()));
        r.remember("game.exe", usb(), 1);
        // 全部设备消失
        r.update_presence(vec![], None);
        let d = r.decide("game.exe");
        assert!(d.endpoint_id.is_empty());
        assert!(d.degraded);
        assert_eq!(d.reason, DecisionReason::NoDeviceAvailable);
    }

    // ---- 第 5 条：重连后恢复 ----

    #[test]
    fn rule5_reconnect_reports_recovery() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb(), hdmi()], Some(hdmi()));
        r.remember("game.exe", usb(), 1);
        r.update_presence(vec![hdmi()], Some(hdmi())); // 拔掉
        assert!(r.decide("game.exe").degraded);

        // 重新插上
        let reconnected = r.update_presence(vec![usb(), hdmi()], Some(hdmi()));
        assert_eq!(reconnected.len(), 1, "应检测到 1 个设备重连");

        let rec = r.recoveries_for(&reconnected);
        assert_eq!(rec.len(), 1, "game.exe 应被恢复");
        assert_eq!(rec[0].0, "game.exe");
        assert_eq!(rec[0].1, EP_USB);
        assert_eq!(r.recovery_count(), 1);

        // 恢复后决策不再降级
        let d = r.decide("game.exe");
        assert!(!d.degraded);
        assert_eq!(d.endpoint_id, EP_USB);
    }

    #[test]
    fn rule5_reconnect_on_other_port_recovers() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb()], Some(hdmi()));
        r.remember("game.exe", usb(), 1);
        r.update_presence(vec![hdmi()], Some(hdmi()));
        // 插到**另一个** USB 口
        let reconnected = r.update_presence(vec![usb_other_port(), hdmi()], Some(hdmi()));
        assert_eq!(reconnected.len(), 1);
        let rec = r.recoveries_for(&reconnected);
        assert_eq!(rec[0].1, EP_USB_OTHER_PORT, "换口重连也要恢复");
    }

    // ---- 哨兵 container_id（M2 坑）----

    #[test]
    fn sentinel_container_id_is_not_usable() {
        assert!(!is_usable_container_id(SENTINEL_CONTAINER_ID));
        assert!(!is_usable_container_id("{00000000-0000-0000-FFFF-FFFFFFFFFFFF}"));
        assert!(!is_usable_container_id(""));
        assert!(!is_usable_container_id("   "));
        assert!(is_usable_container_id(CID_USB));
    }

    #[test]
    fn sentinel_container_ids_do_not_falsely_match() {
        // 两台毫不相干的设备，都返回哨兵 container_id。
        // 若不过滤，它们会"匹配成功" → 把 A 的路由套到 B 上。
        let a = dev("{0.0.0.00000000}.{device_a}", SENTINEL_CONTAINER_ID, "Device A");
        let b = dev("{0.0.0.00000000}.{device_b}", SENTINEL_CONTAINER_ID, "Device B");
        assert!(
            !same_physical_device(&a, &b),
            "哨兵 container_id 不得导致误匹配"
        );
    }

    #[test]
    fn same_endpoint_always_matches() {
        let a = dev(EP_USB, SENTINEL_CONTAINER_ID, "X");
        let b = dev(EP_USB, CID_HDMI, "Y");
        assert!(same_physical_device(&a, &b), "endpoint_id 相同就是同一端点");
    }

    #[test]
    fn different_devices_with_different_containers_do_not_match() {
        assert!(!same_physical_device(&usb(), &hdmi()));
    }

    #[test]
    fn container_match_is_case_insensitive() {
        // Windows 返回的 GUID 大小写不稳定
        let a = dev(EP_USB, "{AAAAAAAA-1111-1111-1111-111111111111}", "X");
        let b = dev(EP_USB_OTHER_PORT, "{aaaaaaaa-1111-1111-1111-111111111111}", "X");
        assert!(same_physical_device(&a, &b));
    }

    // ---- 其它 ----

    #[test]
    fn forget_removes_memory() {
        let mut r = DeviceRouter::new();
        r.update_presence(vec![usb()], Some(hdmi()));
        r.remember("game.exe", usb(), 1);
        assert!(r.forget("GAME.EXE"));
        assert!(!r.forget("game.exe"), "第二次忘记应返回 false");
        assert_eq!(r.memory_count(), 0);
        // 忘记后回落到默认设备
        assert_eq!(r.decide("game.exe").reason, DecisionReason::NoPreference);
    }

    #[test]
    fn first_update_reports_no_recovery() {
        // 首次刷新时 previously_online 为空，不应把全部设备当"重连"
        let mut r = DeviceRouter::new();
        let rec = r.update_presence(vec![usb(), hdmi()], Some(hdmi()));
        assert!(rec.is_empty(), "首次枚举不是重连");
    }
}
