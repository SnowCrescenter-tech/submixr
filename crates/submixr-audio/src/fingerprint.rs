//! 设备指纹：让同一台物理设备在拔插/换口/休眠后仍能被认回来。
//!
//! # 为什么不能用设备名
//!
//! Windows 的端点 ID（如 `{0.0.0.00000000}.{6f2c…}`）在以下情况会**变**：
//!
//! * 设备换了一个 USB 口（同一台音箱，ID 完全不同）
//! * 驱动重装
//! * 部分设备的 ID 里带会话/登录信息
//!
//! 而 `FriendlyName` 会**撞名**（两个"扬声器"）且会被用户改名。
//!
//! 所以 PRD §7.1 规定指纹 = `endpoint_id` + `container_id` + `friendly_alias` 三元组：
//!
//! | 字段 | 稳定性 | 用途 |
//! |---|---|---|
//! | `endpoint_id` | 高（同一口不变） | 首选精确匹配 |
//! | `container_id` | **最高**（设备级，跨端口稳定） | 换口重连的兜底 |
//! | `friendly_alias` | 低（用户可改） | 最后兜底 + 给用户看 |
//!
//! # `container_id` 是什么
//!
//! Windows 用 `Container ID` 把「一个物理设备的所有功能接口」归组
//! （例如一个耳麦 = 一个扬声器接口 + 一个麦克风接口，共享同一个容器 ID）。
//! 它由设备硬件报告，**不随 USB 端口变化**，所以是换口重连的最佳判据。
//!
//! 本模块**不碰 Windows API**：只做字符串与匹配逻辑，可在任何平台单测。

use std::cmp::Ordering;

/// 由 WASAPI 端点解析出的稳定设备标识。
///
/// 只保留真正需要参与匹配的字段，避免把 `IMMDevice` 指针带进来
/// （COM 接口非 `Send`，指纹必须能跨线程传递）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceId {
    /// 端点 ID（`IMMDevice::GetId()` 的返回值）。
    pub endpoint_id: String,
    /// 容器 ID（`PKEY_Device_ContainerId`）。
    ///
    /// 空字符串表示该设备没有报告容器 ID（老设备/虚拟设备常见）。
    pub container_id: String,
    /// 用户可读的设备名（`PKEY_Device_FriendlyName`）。
    pub friendly_name: String,
    /// 是否为渲染方向（`true` = 扬声器，`false` = 麦克风）。
    pub is_render: bool,
}

impl DeviceId {
    /// 构造。任何字段都可以为空（真实设备可能缺容器 ID）。
    pub fn new(
        endpoint_id: impl Into<String>,
        container_id: impl Into<String>,
        friendly_name: impl Into<String>,
        is_render: bool,
    ) -> Self {
        Self {
            endpoint_id: endpoint_id.into(),
            container_id: container_id.into(),
            friendly_name: friendly_name.into(),
            is_render,
        }
    }
}

impl core::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.container_id.is_empty() {
            write!(f, "{}", self.friendly_name)
        } else {
            write!(f, "{} [{}]", self.friendly_name, short_id(&self.container_id))
        }
    }
}

/// 把长 GUID 截短用于日志展示（保留前 8 字符）。
fn short_id(s: &str) -> String {
    // 端点 ID 形如 `{0.0.0.00000000}.{6f2c4a1e-…}`，取最后一段的前 8 位
    let core = s.rsplit('.').next().unwrap_or(s);
    let core = core.trim_matches(|c| c == '{' || c == '}');
    if core.len() > 8 {
        format!("{}…", &core[..8])
    } else {
        core.to_string()
    }
}

/// 设备指纹：用于在设备重新出现时把它认回来。
///
/// 三字段的匹配优先级见 [`DeviceFingerprint::score`]。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct DeviceFingerprint {
    /// 端点 ID。同一 USB 口重启后通常不变。
    pub endpoint_id: String,
    /// 容器 ID。**跨端口稳定**，是换口重连的关键。
    pub container_id: String,
    /// 设备别名。用户可改、可能撞名，只作最后兜底。
    pub friendly_alias: String,
}

impl DeviceFingerprint {
    /// 从一次实时的设备枚举结果构造指纹。
    pub fn from_device(d: &DeviceId) -> Self {
        Self {
            endpoint_id: d.endpoint_id.clone(),
            container_id: d.container_id.clone(),
            friendly_alias: d.friendly_name.clone(),
        }
    }

    /// 手工构造（用于配置文件里持久化的指纹）。
    pub fn new(
        endpoint_id: impl Into<String>,
        container_id: impl Into<String>,
        friendly_alias: impl Into<String>,
    ) -> Self {
        Self {
            endpoint_id: endpoint_id.into(),
            container_id: container_id.into(),
            friendly_alias: friendly_alias.into(),
        }
    }

    /// 号码形式？三个字段全空表示这是一个「未配置」的指纹。
    pub fn is_empty(&self) -> bool {
        self.endpoint_id.is_empty()
            && self.container_id.is_empty()
            && self.friendly_alias.is_empty()
    }

    /// 与一个候选设备计算匹配置信度（0 = 不匹配，越大越可信）。
    ///
    /// 评分规则（**顺序即优先级**）：
    ///
    /// | 命中 | 分数 | 含义 |
    /// |---|---|---|
    /// | 端点 ID 完全相同 | 100 | 同一个接口，最可信 |
    /// | 容器 ID 相同且非空 | 80 | **同一台物理设备换了个口** —— 这是重连的核心场景 |
    /// | 别名相同且非空 | 40 | 用户改名/驱动重装后的兜底 |
    /// | 别名互为子串 | 20 | 设备名被系统加了后缀（如 "扬声器 (2- USB Audio)"） |
    ///
    /// 容器 ID 只给 80 分而不是 100：一个容器可能有多个接口
    /// （耳麦的扬声器 + 麦克风），调用方还要按方向过滤，
    /// 所以不能让它和「精确端点」等价。
    pub fn score(&self, candidate: &DeviceId) -> u32 {
        // 1. 端点精确匹配
        if !self.endpoint_id.is_empty() && self.endpoint_id == candidate.endpoint_id {
            return 100;
        }
        // 2. 容器匹配（换口重连）
        //
        // 必须排除「无容器哨兵值」：很多设备都不报告真实容器，
        // 它们共享同一个哨兵字符串。若参与匹配，
        // 会把两台完全无关的设备判为「同一台换了个口」。
        if is_usable_container_id(&self.container_id)
            && is_usable_container_id(&candidate.container_id)
            && eq_ignore_case(&self.container_id, &candidate.container_id)
        {
            return 80;
        }
        // 3. 别名精确匹配
        if !self.friendly_alias.is_empty()
            && eq_ignore_case(&self.friendly_alias, &candidate.friendly_name)
        {
            return 40;
        }
        // 4. 别名互为子串（系统给重名设备加了后缀）
        if !self.friendly_alias.is_empty() && !candidate.friendly_name.is_empty() {
            let a = self.friendly_alias.to_lowercase();
            let b = candidate.friendly_name.to_lowercase();
            if a.contains(&b) || b.contains(&a) {
                return 20;
            }
        }
        0
    }

    /// 从候选列表里解析出最匹配的设备。
    ///
    /// 返回 `None` 表示没有任何候选达到最低可信度（别名子串，20 分）。
    /// 平手时取**先出现的**（调用方通常按系统枚举顺序传入，稳定性更好）。
    pub fn resolve<'a>(&self, candidates: &'a [DeviceId]) -> Option<&'a DeviceId> {
        self.resolve_scored(candidates).map(|(d, _)| d)
    }

    /// 同 [`Self::resolve`]，但把得分一起返回（便于日志诊断）。
    pub fn resolve_scored<'a>(&self, candidates: &'a [DeviceId]) -> Option<(&'a DeviceId, u32)> {
        let mut best: Option<(&DeviceId, u32)> = None;
        for c in candidates {
            let s = self.score(c);
            if s == 0 {
                continue;
            }
            match best {
                None => best = Some((c, s)),
                Some((_, bs)) if s > bs => best = Some((c, s)),
                _ => {}
            }
        }
        best
    }

    /// 从候选列表里解析出**所有**同容器/同名的设备（用于耳麦这类多接口设备）。
    ///
    /// 按方向过滤交给调用方，这里只按得分 ≥ 阈值筛。
    pub fn resolve_all(&self, candidates: &[DeviceId], min_score: u32) -> Vec<DeviceId> {
        let mut out: Vec<(DeviceId, u32)> = candidates
            .iter()
            .map(|c| (c.clone(), self.score(c)))
            .filter(|(_, s)| *s >= min_score && *s > 0)
            .collect();
        // 高分在前，同分保持枚举顺序（sort_by 是稳定排序）
        out.sort_by(|a, b| b.1.cmp(&a.1).then(Ordering::Equal));
        out.into_iter().map(|(d, _)| d).collect()
    }
}

/// 判断一个容器 ID 是否是 Windows 的「无容器」哨兵值。
///
/// # 为什么需要这个函数（M2 真机踩坑）
///
/// Windows 对**没有真实容器归属**的设备（虚拟声卡、部分老驱动）
/// 不返回空字符串，也不返回全零 GUID，而是返回一个固定哨兵：
///
/// ```text
/// {00000000-0000-0000-FFFF-FFFFFFFFFFFF}
/// ```
///
/// 实测（M2）：两台完全不同的设备（Steam Streaming Speakers 与
/// 网易虚拟音频设备）都返回这个值。若把它当有效 ID 参与匹配/去重，
/// 会把**所有这类设备判为同一台** —— 双设备验证直接退化成单设备。
///
/// 识别规则：去掉分隔符后，GUID 的**前 8 字节**全零即视为哨兵。
/// 真实设备的 Container ID 由系统按硬件信息哈希生成，前 8 字节不会全零。
fn is_non_container_sentinel(cid: &str) -> bool {
    if cid.trim().is_empty() {
        return true;
    }
    let digits: String = cid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if digits.len() < 16 {
        return false;
    }
    // 前 16 个 hex 位 = 前 64 位 = 前 8 字节
    digits[..16].chars().all(|c| c == '0')
}

/// 这个容器 ID 是否可用于设备识别。
///
/// 返回 `false` 表示该设备没报告真实容器（空 / 全零 / Windows 哨兵值），
/// 调用方**不应**用它来判断「是不是同一台设备」。
pub fn is_usable_container_id(cid: &str) -> bool {
    !is_non_container_sentinel(cid)
}

/// 大小写不敏感比较（设备名可能因系统语言/大小写差异不一致）。
///
/// 用 `to_lowercase` 而不是 `eq_ignore_ascii_case`：设备名可能含中文，
/// 虽然中文没有大小写，但混排的英文部分需要统一。
fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(ep: &str, cid: &str, name: &str) -> DeviceId {
        DeviceId::new(ep, cid, name, true)
    }

    const EP_A: &str = "{0.0.0.00000000}.{aaaaaaaa-1111-2222-3333-444444444444}";
    const EP_A_MOVED: &str = "{0.0.0.00000000}.{bbbbbbbb-1111-2222-3333-444444444444}";
    const CID_A: &str = "{aaaaaaaa-0000-0000-0000-000000000000}";
    const CID_B: &str = "{bbbbbbbb-0000-0000-0000-000000000000}";

    #[test]
    fn endpoint_exact_match_scores_highest() {
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器 (USB Audio)");
        let cand = id(EP_A, CID_A, "扬声器 (USB Audio)");
        assert_eq!(fp.score(&cand), 100);
        assert_eq!(fp.resolve(&[cand.clone()]).unwrap().endpoint_id, EP_A);
    }

    #[test]
    fn container_match_survives_usb_port_change() {
        // 核心场景：同一台音箱换了个 USB 口 → endpoint_id 变了，container_id 没变
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器 (USB Audio)");
        let moved = id(EP_A_MOVED, CID_A, "扬声器 (USB Audio)");

        assert_eq!(fp.score(&moved), 80, "容器 ID 相同应给 80 分");
        let pool = [moved];
        let got = fp.resolve(&pool).expect("换口后仍应能解析到");
        assert_eq!(got.endpoint_id, EP_A_MOVED, "应命中换口后的新端点");
    }

    #[test]
    fn alias_match_is_last_resort() {
        // 端点 ID 和容器 ID 都变了（驱动重装），只有名字还在
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器 (USB Audio)");
        let renamed_driver = id("{new-guid}", CID_B, "扬声器 (USB Audio)");
        assert_eq!(fp.score(&renamed_driver), 40);
        assert!(fp.resolve(&[renamed_driver]).is_some());
    }

    #[test]
    fn alias_substring_match_scores_lowest() {
        // Windows 给重名设备加后缀
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器");
        let with_suffix = id("{x}", CID_B, "扬声器 (2- USB Audio)");
        assert_eq!(fp.score(&with_suffix), 20);
        assert!(fp.resolve(&[with_suffix]).is_some());
    }

    #[test]
    fn no_match_returns_none() {
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器");
        let unrelated = id("{zzz}", CID_B, "麦克风 (Realtek)");
        assert_eq!(fp.score(&unrelated), 0);
        assert!(fp.resolve(&[unrelated]).is_none());
    }

    #[test]
    fn empty_fingerprint_matches_nothing() {
        let fp = DeviceFingerprint::default();
        assert!(fp.is_empty());
        let any = id(EP_A, CID_A, "扬声器");
        assert_eq!(fp.score(&any), 0, "空指纹不能匹配任何设备");
        assert!(fp.resolve(&[any]).is_none());
    }

    #[test]
    fn empty_container_does_not_false_match() {
        // 两个设备都没有容器 ID（虚拟设备常见）：不能因为都空就判为同一台
        let fp = DeviceFingerprint::new(EP_A, "", "扬声器");
        let other = id("{other}", "", "扬声器");
        // 端点不同、容器都空、别名相同 → 40 分（别名兜底），不是 80
        assert_eq!(fp.score(&other), 40);
    }

    #[test]
    fn resolve_picks_highest_score_among_many() {
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器");
        let candidates = vec![
            id("{x1}", CID_B, "完全不相关"),
            id("{x2}", CID_B, "扬声器"),          // 40 分
            id(EP_A, CID_B, "随便什么名字"),       // 100 分
            id("{x3}", CID_A, "别的名字"),         // 80 分
        ];
        let (best, score) = fp.resolve_scored(&candidates).unwrap();
        assert_eq!(score, 100);
        assert_eq!(best.endpoint_id, EP_A);
    }

    #[test]
    fn resolve_is_stable_on_ties() {
        // 两个候选同分（都是别名精确匹配）→ 取枚举顺序靠前的
        let fp = DeviceFingerprint::new("", "", "扬声器");
        let candidates = vec![
            id("{first}", CID_B, "扬声器"),
            id("{second}", CID_B, "扬声器"),
        ];
        let got = fp.resolve(&candidates).unwrap();
        assert_eq!(got.endpoint_id, "{first}", "同分应取先出现的（枚举顺序稳定）");
    }

    #[test]
    fn resolve_all_returns_sorted_by_score() {
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器");
        let candidates = vec![
            id("{x1}", CID_B, "扬声器"),   // 40
            id(EP_A, CID_B, "别的"),       // 100
            id("{x2}", CID_A, "别的2"),    // 80
        ];
        let all = fp.resolve_all(&candidates, 20);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].endpoint_id, EP_A, "最高分应排最前");
        assert_eq!(all[1].endpoint_id, "{x2}");
        assert_eq!(all[2].endpoint_id, "{x1}");

        // 阈值为 80 时只剩两个
        let strict = fp.resolve_all(&candidates, 80);
        assert_eq!(strict.len(), 2);
    }

    #[test]
    fn from_device_roundtrip() {
        let d = id(EP_A, CID_A, "扬声器 (USB Audio)");
        let fp = DeviceFingerprint::from_device(&d);
        assert_eq!(fp.endpoint_id, EP_A);
        assert_eq!(fp.container_id, CID_A);
        assert_eq!(fp.friendly_alias, "扬声器 (USB Audio)");
        assert_eq!(fp.score(&d), 100);
    }

    #[test]
    fn matching_is_case_insensitive_for_names_and_container() {
        let fp = DeviceFingerprint::new(EP_A, CID_A.to_lowercase(), "Speaker (USB Audio)");
        let upper_cid = CID_A.to_uppercase();
        let cand = id(EP_A, &upper_cid, "speaker (usb audio)");
        // 端点 ID 精确匹配优先（100）；即便端点不同，容器/名也大小写不敏感
        assert_eq!(fp.score(&cand), 100);

        let fp2 = DeviceFingerprint::new("", CID_A.to_lowercase(), "");
        let cand2 = id("{other}", &upper_cid, "x");
        assert_eq!(fp2.score(&cand2), 80, "容器 ID 比较应大小写不敏感");
    }

    #[test]
    fn short_id_makes_logs_readable() {
        assert_eq!(short_id("{0.0.0.00000000}.{6f2c4a1e-1111}"), "6f2c4a1e…");
        assert_eq!(short_id("abc"), "abc");
    }

    #[test]
    fn display_omits_empty_container() {
        let d = id(EP_A, "", "扬声器");
        assert_eq!(d.to_string(), "扬声器");
        let d = id(EP_A, CID_A, "扬声器");
        assert!(d.to_string().contains("扬声器"));
        assert!(d.to_string().contains("aaaaaaaa"));
    }

    // ------------------------------------------------------------------
    // 回归测试：Windows「无容器」哨兵值（M2 真机踩坑）
    // ------------------------------------------------------------------

    /// Windows 对不报告 Container ID 的设备返回固定哨兵值
    /// `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`。
    ///
    /// 真机 bug（M2）：两台完全不同的设备都返回这个值，
    /// 若当成有效容器 ID，会把它们判为「同一台」——
    /// 双设备验证直接退化成单设备（实测踩过）。
    #[test]
    fn sentinel_container_is_not_usable() {
        const SENTINEL: &str = "{00000000-0000-0000-FFFF-FFFFFFFFFFFF}";

        assert!(
            !is_usable_container_id(SENTINEL),
            "Windows 哨兵值不能用于设备识别"
        );
        assert!(!is_usable_container_id(""), "空字符串不可用");
        assert!(
            !is_usable_container_id("{00000000-0000-0000-0000-000000000000}"),
            "全零 GUID 不可用"
        );

        // 真实容器 ID 前 8 字节非零，可用
        assert!(is_usable_container_id(CID_A));
        assert!(is_usable_container_id(
            "{6f2c4a1e-1111-2222-3333-444444444444}"
        ));
    }

    /// 两台设备共享哨兵容器 ID 时，**不能**被判为同一台。
    #[test]
    fn sentinel_container_does_not_cause_false_positive() {
        const SENTINEL: &str = "{00000000-0000-0000-FFFF-FFFFFFFFFFFF}";

        let fp = DeviceFingerprint::new("{端点A}", SENTINEL, "设备甲");
        let other = id("{端点B}", SENTINEL, "设备乙（完全不同的设备）");

        // 端点不同、名字不同、容器都是哨兵 → 必须完全不匹配
        assert_eq!(
            fp.score(&other),
            0,
            "共享哨兵容器的两台设备不能被判为同一台"
        );
        assert!(fp.resolve(&[other]).is_none());
    }

    /// 真实容器 ID 仍应正常参与「换口重连」匹配（不能因噎废食）。
    #[test]
    fn real_container_still_matches_after_sentinel_fix() {
        let fp = DeviceFingerprint::new(EP_A, CID_A, "扬声器");
        let moved = id(EP_A_MOVED, CID_A, "扬声器");
        assert_eq!(fp.score(&moved), 80, "真实容器 ID 的换口匹配必须保留");
    }
}
