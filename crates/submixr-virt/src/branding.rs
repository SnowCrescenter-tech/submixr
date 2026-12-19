//! # 品牌与命名 Token（单一事实来源）
//!
//! 本模块是**所有对外可见字符串的唯一来源**。改品牌名、改设备前缀，
//! 只需要改这里，不需要全局搜索替换。
//!
//! # 为什么要有这个模块
//!
//! 设备名一旦散落在描述符、测试、UI、安装器里，改名就会漏改。
//! 漏改的后果不是编译错误，而是**部分设备改名前缀、部分没改** ——
//! 用户会在声音设置里看到两个不同品牌的设备，且我们的设备过滤器会漏掉它们。
//!
//! # 命名规范
//!
//! | 用途 | 格式 | 示例 |
//! |---|---|---|
//! | 产品名（用户可见） | `{DEVICE_PREFIX} {NN}` | `Submixr Virtual Audio 01` |
//! | 序列号（USB iSerial） | `{SERIAL_PREFIX}-{NNN}` | `SUBMIXR-001` |
//! | 厂商名（USB iManufacturer） | [`MANUFACTURER`] | `Submixr` |
//!
//! # ★ 为什么产品名要以 [`DEVICE_PREFIX`] 开头
//!
//! Windows 声音设置、应用内设备选择器都按**产品名字母序**排列。
//! 统一前缀让所有虚拟设备**连续排列在一起**，用户一眼能认出哪些是我们的；
//! 程序侧也可以用同一个前缀做**设备过滤**（见 [`is_our_device`]），
//! 避免把物理设备误判成虚拟线缆。
//!
//! 这条约束写进 PRD 铁律：**虚拟设备的显示名必须以 [`DEVICE_PREFIX`] 开头**。

/// 设备名统一前缀。**所有对外可见的设备名必须以它开头。**
///
/// 用途：
/// 1. 用户侧 —— 在声音设置里连续排列，一眼认出
/// 2. 程序侧 —— [`is_our_device`] 用做设备过滤
pub const DEVICE_PREFIX: &str = "Submixr";

/// USB `iManufacturer` 字符串。
pub const MANUFACTURER: &str = "Submixr";

/// 序列号前缀（USB `iSerialNumber`）。
pub const SERIAL_PREFIX: &str = "SUBMIXR";

/// 产品名中「虚拟音频」部分的固定文案。
///
/// 组合结果是 `Submixr Virtual Audio 01` 这类形式。
/// 选 `Virtual Audio` 而不是 `Virtual Cable`：
/// * `Cable` 是参考实现的用词，容易与 VB-CABLE 混淆
/// * `Audio` 更直白地区分了「这是音频设备」这个品类
const PRODUCT_KIND: &str = "Virtual Audio";

/// 独立录音设备不占用播放线缆编号，用户可在应用中按名称选择。
pub const MICROPHONE_NAME: &str = "Submixr Virtual Microphone";

/// 生成一条虚拟线缆的**产品名**（USB `iProduct`，也是 Windows 显示名）。
///
/// 格式：`Submixr Virtual Audio NN`（两位数字，`01`..`30`）
///
/// # 为什么用两位数字
///
/// Windows 按产品名字母序排列设备。补零保证
/// `01 < 02 < ... < 10` 在字典序下与数值序一致，
/// 否则 `10` 会排在 `2` 前面。
#[must_use]
pub fn product_name(cable_number: usize) -> String {
    debug_assert!(
        (1..=crate::MAX_CABLE_COUNT).contains(&cable_number),
        "线缆号超出范围：{cable_number}"
    );
    format!("{DEVICE_PREFIX} {PRODUCT_KIND} {cable_number:02}")
}

/// 生成一条虚拟线缆的**序列号**（USB `iSerialNumber`）。
///
/// 格式：`SUBMIXR-001`（三位数字）
#[must_use]
pub fn serial_number(cable_number: usize) -> String {
    format!("{SERIAL_PREFIX}-{cable_number:03}")
}

/// 判断一个设备显示名是否属于 Submixr 的虚拟设备。
///
/// # 用途
///
/// 设备枚举时过滤出我们自己的虚拟线缆，避免：
/// * 把物理设备误当成虚拟线缆去写数据
/// * 在 UI 里把别人的设备列成我们的
///
/// # 匹配规则
///
/// 只认 [`DEVICE_PREFIX`] 开头。**不用 `contains`**——
/// 用户可能给别的设备改名成 `My Submixr Test`，`contains` 会误匹配。
#[must_use]
pub fn is_our_device(display_name: &str) -> bool {
    display_name.starts_with(DEVICE_PREFIX)
}

/// 判断一个 **WASAPI 端点友好名**是否属于 Submixr 的虚拟设备（[`is_our_device`] 的伴生函数）。
///
/// # 为什么需要它 —— `is_our_device` 对真实端点名恒返回 false
///
/// [`is_our_device`] 判据是 `starts_with(DEVICE_PREFIX)`，它匹配的是
/// **产品名**（[`product_name`] 的产出：`Submixr Virtual Audio 01`）。
///
/// 但 WASAPI 的 `PKEY_Device_FriendlyName` 不是产品名，而是
/// `"{端点类型} ({产品名})"` 的嵌套形式。真机实测（2026-11-21）：
///
/// ```text
/// 扬声器 (Submixr Virtual Audio 01)   ← 前缀是"扬声器"，产品名在括号里
/// 麦克风 (Submixr Virtual Audio 01)
/// 扬声器 (Submixr Virtual Audio 02)
/// ```
///
/// 于是 `is_our_device("扬声器 (Submixr Virtual Audio 01)") == false` ——
/// **任何"用 `is_our_device` 过滤枚举结果"的代码都会静默失效**。
///
/// # 失效后果（为什么这个函数是必需的，不是锦上添花）
///
/// 同源多设备输出（fanout）会把我们自己的虚拟线缆当成普通物理设备接上，
/// 形成 **虚拟线缆 → 虚拟线缆的自激振荡**：读到自己的输出又写回自己，
/// 音量无限累积。这是 PRD 铁律 17「注释里写了 ≠ 代码里做了」的实例。
///
/// # 匹配规则（两条，任一命中即判定为我们的设备）
///
/// 1. **整体**以 [`DEVICE_PREFIX`] 开头 —— 某些枚举路径直接给产品名
///    （USB 描述符、`setupapi` 列表、以及 [`product_name`] 本身）。
/// 2. **任一括号段**以 [`DEVICE_PREFIX`] 开头 —— Windows 的真实嵌套形式。
///
/// 两个判据都用 `starts_with` 而非 `contains`：用户可能把物理设备改名成
/// `My Submixr Test`，`contains` 会误杀（与 [`is_our_device`] 同一纪律）。
///
/// # 为什么要遍历**所有**括号段
///
/// 端点名可能形如 `扬声器 (Realtek) (Submixr Virtual Audio 04)`。
/// 若只取最外层（`find('(')`..`rfind(')')`）会把两段拼成
/// `Realtek) (Submixr Virtual Audio 04`，前缀判据失效。
#[must_use]
pub fn is_our_endpoint_name(display_name: &str) -> bool {
    if is_our_device(strip_windows_enum_prefix(display_name)) {
        return true;
    }
    display_name
        .split('(')
        .skip(1)
        .filter_map(|seg| seg.split(')').next())
        .any(|inner| is_our_device(strip_windows_enum_prefix(inner)))
}

/// 剥离 Windows 驱动重枚举时可能附带的数字前缀（如 `2- Submixr Virtual Audio 01`）。
fn strip_windows_enum_prefix(segment: &str) -> &str {
    let trimmed = segment.trim();
    let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len > 0 {
        if let Some(after) = trimmed[digits_len..].strip_prefix('-') {
            return after.trim_start();
        }
    }
    trimmed
}

/// 从设备显示名里解析出线缆号。
/// 用于把 WASAPI 枚举到的端点映射回具体的 `Device`。
///
/// # 返回
///
/// * `Some(n)` —— 解析成功，`n` 是线缆号
/// * `None` —— 不是我们的设备，或格式不符合 [`product_name`] 的规范
///
/// # 为什么不用 `split_whitespace().last()` 简单取尾
///
/// 那样会把用户手动改名的 `Submixr ... foo 99` 也解析成 99。
/// 这里要求**精确匹配** [`product_name`] 的产出格式。
#[must_use]
pub fn parse_cable_number(display_name: &str) -> Option<usize> {
    let rest = display_name.strip_prefix(DEVICE_PREFIX)?;
    let rest = rest.strip_prefix(' ')?;
    let rest = rest.strip_prefix(PRODUCT_KIND)?;
    let rest = rest.strip_prefix(' ')?;
    // 必须恰好两位数字，且与 product_name 的产出完全一致
    if rest.len() != 2 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: usize = rest.parse().ok()?;
    // 反向校验：确保这个号能生成回同一个名字
    if n < 1 || n > crate::MAX_CABLE_COUNT || product_name(n) != display_name {
        return None;
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_name_has_prefix() {
        for n in [1usize, 2, 9, 10, 30] {
            let name = product_name(n);
            assert!(
                name.starts_with(DEVICE_PREFIX),
                "产品名必须以设备前缀开头，实际：{name}"
            );
            assert!(is_our_device(&name), "应被识别为我们的设备：{name}");
        }
    }

    #[test]
    fn product_name_zero_pads() {
        assert_eq!(product_name(1), "Submixr Virtual Audio 01");
        assert_eq!(product_name(9), "Submixr Virtual Audio 09");
        assert_eq!(product_name(10), "Submixr Virtual Audio 10");
        assert_eq!(product_name(30), "Submixr Virtual Audio 30");
    }

    #[test]
    fn product_name_sorts_lexicographically() {
        // Windows 按名字母序排列。补零后字典序应与数值序一致。
        let mut names: Vec<String> = (1..=10).map(product_name).collect();
        let sorted = {
            let mut c = names.clone();
            c.sort();
            c
        };
        assert_eq!(names, sorted, "补零后字典序应等于数值序");
        names.clear();
    }

    #[test]
    fn serial_number_format() {
        assert_eq!(serial_number(1), "SUBMIXR-001");
        assert_eq!(serial_number(30), "SUBMIXR-030");
    }

    #[test]
    fn is_our_device_rejects_foreign() {        assert!(!is_our_device("Realtek High Definition Audio"));
        assert!(!is_our_device("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(!is_our_device("Voicemeeter In 3"));
        assert!(!is_our_device(""));
        // 前缀在中间不算 —— 避免误匹配用户改名的设备
        assert!(!is_our_device("My Submixr Test"));
    }

    #[test]
    fn parse_cable_number_roundtrip() {
        for n in [1usize, 5, 10, 30] {
            let name = product_name(n);
            assert_eq!(parse_cable_number(&name), Some(n), "往返解析失败：{name}");
        }
    }

    #[test]
    fn parse_cable_number_rejects_malformed() {
        assert_eq!(parse_cable_number("Submixr Virtual Audio 1"), None, "未补零应拒绝");
        assert_eq!(parse_cable_number("Submixr Virtual Audio 01x"), None);
        assert_eq!(parse_cable_number("Submixr Virtual Audio 99"), None, "超范围应拒绝");
        assert_eq!(parse_cable_number("Submixr Virtual Audio 00"), None, "0 号非法");
        assert_eq!(parse_cable_number("Other Virtual Audio 01"), None);
        assert_eq!(parse_cable_number(""), None);
    }

    #[test]
    fn parse_rejects_user_renamed_device() {
        // 用户把某个设备改名成带前缀但格式不对的样子，不应被解析成线缆
        assert_eq!(parse_cable_number("Submixr Virtual Audio Foo 01"), None);
        assert_eq!(parse_cable_number("Submixr 01"), None);
    }

    // ------------------------------------------------------------------
    // is_our_endpoint_name：WASAPI 友好名的嵌套形式
    //
    // 这一组是**真机回归保护**：2026-11-21 实测发现
    // `is_our_device` 对 WASAPI 端点名恒返回 false，若用它过滤
    // fanout 的目标端点会造成「虚拟线缆 → 虚拟线缆」自激振荡。
    // ------------------------------------------------------------------

    #[test]
    fn endpoint_name_detects_windows_nested_form() {
        // 本机真机实测的名字形式（产品名在括号里）
        assert!(is_our_endpoint_name("扬声器 (Submixr Virtual Audio 01)"));
        assert!(is_our_endpoint_name("麦克风 (Submixr Virtual Audio 02)"));
        assert!(is_our_endpoint_name("扬声器 (Submixr Virtual Audio 30)"));
    }

    #[test]
    fn is_our_device_alone_is_insufficient_on_endpoint_names() {
        // ★ 这就是必须存在 is_our_endpoint_name 的理由：
        // 同一个字符串，底层判据给 false，伴生函数给 true。
        let wasapi_name = "扬声器 (Submixr Virtual Audio 01)";
        assert!(
            !is_our_device(wasapi_name),
            "底层判据对 WASAPI 端点名应为 false（正是坑所在）"
        );
        assert!(
            is_our_endpoint_name(wasapi_name),
            "伴生函数必须能识别嵌套形式"
        );
    }

    #[test]
    fn endpoint_name_still_accepts_product_name_form() {
        // 某些枚举路径（USB 描述符 / setupapi）直接给产品名
        for n in [1usize, 2, 10] {
            let product = product_name(n);
            assert!(is_our_device(&product));
            assert!(is_our_endpoint_name(&product), "产品名直给也要认：{product}");
        }
    }

    #[test]
    fn endpoint_name_checks_all_bracket_segments() {
        // 多段括号：任意一段命中都要排除（只取最外层会漏）
        assert!(is_our_endpoint_name("扬声器 (Realtek) (Submixr Virtual Audio 04)"));
        assert!(is_our_endpoint_name("A (B) (C) (Submixr Virtual Audio 05)"));
    }

    #[test]
    fn endpoint_name_rejects_all_physical_devices() {
        // 本机 2026-11-21 实测存在的物理/第三方虚拟端点，一个都不能误杀
        for name in [
            "GENERIC.DISPLAY (NVIDIA High Definition Audio)",
            "U34G2G4R3 (NVIDIA High Definition Audio)",
            "扬声器 (Steam Streaming Speakers)",
            "扬声器 (ToDesk Virtual Audio)",
            "扬声器 (网易虚拟音频设备)",
            "CABLE Input (VB-Audio Virtual Cable)",
            "Voicemeeter In 3 (VB-Audio Voicemeeter VAIO)",
            "Voicemeeter Out A1 (VB-Audio Voicemeeter VAIO)",
        ] {
            assert!(!is_our_endpoint_name(name), "误杀物理设备：{name}");
        }
    }

    #[test]
    fn endpoint_name_keeps_starts_with_discipline() {
        // 与 is_our_device 同一纪律：前缀在中间不算
        assert!(!is_our_endpoint_name("扬声器 (My Submixr Test)"));
        assert!(!is_our_endpoint_name("My Submixr Test"));
        assert!(!is_our_endpoint_name(""));
        assert!(!is_our_endpoint_name("(Realtek)"));
        // 未闭合括号不应 panic。
        //
        // 未闭合时 `split(')').next()` 取到的是剩余全部内容，
        // 所以带产品名前缀的**仍会被判定为我们的设备** ——
        // 这是**更安全**的方向（宁可多排除一个不可能的端点，
        // 也不要把自己的线缆漏进 fanout 造成自激振荡）。
        assert!(is_our_endpoint_name("扬声器 (Submixr Virtual Audio 01"));
        assert!(is_our_endpoint_name("扬声器 (Submixr Virtual Audio"));
        assert!(!is_our_endpoint_name("扬声器 (Realtek"));
    }

    #[test]
    fn endpoint_name_recognizes_windows_numbered_prefix() {
        assert!(is_our_endpoint_name("扬声器 (2- Submixr Virtual Audio 01)"));
        assert!(is_our_endpoint_name("麦克风 (10-Submixr Virtual Audio 02)"));
        assert!(is_our_endpoint_name("3- Submixr Virtual Audio 01"));
        assert!(!is_our_endpoint_name("扬声器 (2- My Submixr Test)"));
    }
}
