//! # 美术资产 Token（运行时图标的单一来源）
//!
//! 把「哪个主题用哪个图标的哪个尺寸」这件事从代码里抽出来，
//! 变成一份**声明式资产表**。改图标只需要改这个文件 + 换 PNG，
//! 不需要在 `main.rs` 里找 `include_bytes!`。
//!
//! # 为什么要解耦
//!
//! 硬编码 `include_bytes!("../icons/tray/32x32-white.png")` 的问题：
//! 1. **尺寸写死在路径里** —— 想换 24px 或加 48px 要改代码
//! 2. **主题与文件名耦合** —— `white`/`dark` 是文件命名约定，不是语义
//! 3. **新增主题（如高对比度）要改多处**
//!
//! 改成资产表后：
//! * 尺寸是**枚举**，不是路径字符串
//! * 主题是**语义**（`OnDarkTaskbar` / `OnLightTaskbar`），不是颜色名
//! * 加尺寸/加主题只改表
//!
//! # 与品牌规范的关系
//!
//! 本表是 `docs/brand/品牌视觉规范.md` §5「托盘图标规范」的**代码投影**。
//! 规范改了，这张表要同步改；表里的注释都指向规范对应章节。
//!
//! # 高 DPI 说明
//!
//! Windows 托盘在高 DPI 下会取更大尺寸。我们的做法是**内嵌最大可用尺寸**
//! （32px），让系统缩放到 24/20/16——缩小比放大清晰。
//! 若将来要按 DPI 精确取图，在 [`TrayAsset::pick`] 里加 DPI 分支即可。

/// 任务栏主题语义（**不是颜色名**）。
///
/// 用语义而不是 `White`/`Dark` 命名，是因为：
/// 图标颜色是「为了在某种背景上可读」的手段，不是目的。
/// 若将来品牌色改成例如青绿单色，只需换 PNG，枚举不变。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarTheme {
    /// 深色任务栏 → 需要**浅色笔画**的图标（品牌规范：纯白 `#FFFFFF`）
    Dark,
    /// 浅色任务栏 → 需要**深色笔画**的图标（品牌规范：深墨 `#1A1E25`）
    Light,
}

impl TaskbarTheme {
    /// 从 Windows 注册表语义映射：`SystemUsesLightTheme` 的真假。
    ///
    /// 注意命名容易搞反：
    /// * `SystemUsesLightTheme == true` → 系统用**浅色**主题 → 任务栏浅 → 我们需要**深墨**笔画
    /// * `SystemUsesLightTheme == false` → 系统用**深色**主题 → 任务栏深 → 我们需要**白色**笔画
    #[must_use]
    pub fn from_system_uses_light(uses_light: bool) -> Self {
        if uses_light {
            Self::Light
        } else {
            Self::Dark
        }
    }

    /// 读注册表失败时的默认主题。
    ///
    /// 回退到深色任务栏（白色图标），因为 Windows 11 **默认**就是深色任务栏，
    /// 而且白色图标在浅色任务栏上虽不理想但勉强可见，
    /// 深墨图标在深色任务栏上则几乎不可见（更糟的失败模式）。
    #[must_use]
    pub const fn fallback() -> Self {
        Self::Dark
    }
}

/// 托盘图标的候选尺寸（逻辑像素）。
///
/// 只列 Windows 实际会用到的：16/20/24/32。
/// 更高 DPI 下系统会从 32px 缩小。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraySize {
    /// 100% 缩放
    Px16,
    /// 125% 缩放
    Px20,
    /// 150% 缩放
    Px24,
    /// 200% 及以上
    Px32,
}

impl TraySize {
    /// 选用的尺寸：固定 32px，让系统缩小。
    ///
    /// 不按 DPI 精确取图的理由见模块文档「高 DPI 说明」。
    #[must_use]
    pub const fn preferred() -> Self {
        Self::Px32
    }

    /// 逻辑像素值。
    #[must_use]
    pub const fn px(self) -> u32 {
        match self {
            Self::Px16 => 16,
            Self::Px20 => 20,
            Self::Px24 => 24,
            Self::Px32 => 32,
        }
    }
}

/// 一个托盘图标资产（编译期内嵌的 PNG 字节）。
pub struct TrayAsset {
    /// 该资产对应的任务栏主题
    pub theme: TaskbarTheme,
    /// 该资产对应的尺寸
    pub size: TraySize,
    /// 编译期内嵌的 PNG 原始字节
    pub png: &'static [u8],
}

/// 托盘资产表 —— **唯一来源**。加尺寸/加主题只改这里。
///
/// 文件命名约定：`{px}x{px}-{white|dark}.png`
/// * `white` = 给**深色**任务栏用的浅色笔画（[`TaskbarTheme::Dark`]）
/// * `dark`  = 给**浅色**任务栏用的深墨笔画（[`TaskbarTheme::Light`]）
///
/// 命名里的 `white`/`dark` 描述的是**图标颜色**，
/// 而 [`TaskbarTheme`] 描述的是**任务栏背景** —— 两者恰好相反，注意别搞混。
static TRAY_ASSETS: &[TrayAsset] = &[
    // ---- 32px（首选，系统会缩小）----
    TrayAsset {
        theme: TaskbarTheme::Dark,
        size: TraySize::Px32,
        png: include_bytes!("../icons/tray/32x32-white.png"),
    },
    TrayAsset {
        theme: TaskbarTheme::Light,
        size: TraySize::Px32,
        png: include_bytes!("../icons/tray/32x32-dark.png"),
    },
    // ---- 24px（150% 缩放，备用）----
    TrayAsset {
        theme: TaskbarTheme::Dark,
        size: TraySize::Px24,
        png: include_bytes!("../icons/tray/24x24-white.png"),
    },
    TrayAsset {
        theme: TaskbarTheme::Light,
        size: TraySize::Px24,
        png: include_bytes!("../icons/tray/24x24-dark.png"),
    },
    // ---- 16px（100% 缩放，极端情况兜底）----
    TrayAsset {
        theme: TaskbarTheme::Dark,
        size: TraySize::Px16,
        png: include_bytes!("../icons/tray/16x16-white.png"),
    },
    TrayAsset {
        theme: TaskbarTheme::Light,
        size: TraySize::Px16,
        png: include_bytes!("../icons/tray/16x16-dark.png"),
    },
];

impl TrayAsset {
    /// 按主题 + 尺寸取资产。
    ///
    /// 找不到精确匹配时**降级到同主题的最大尺寸**，
    /// 再找不到就降级到 [`TaskbarTheme::fallback`] 主题的最大尺寸。
    /// 这个降级链保证 `None` 只在资产表完全为空时出现。
    #[must_use]
    pub fn pick(theme: TaskbarTheme, size: TraySize) -> Option<&'static TrayAsset> {
        // 1. 精确匹配
        if let Some(a) = TRAY_ASSETS
            .iter()
            .find(|a| a.theme == theme && a.size == size)
        {
            return Some(a);
        }
        // 2. 同主题的最大尺寸（缩小比放大清晰）
        if let Some(a) = TRAY_ASSETS
            .iter()
            .filter(|a| a.theme == theme)
            .max_by_key(|a| a.size.px())
        {
            return Some(a);
        }
        // 3. 回退主题的最大尺寸
        let fb = TaskbarTheme::fallback();
        TRAY_ASSETS
            .iter()
            .filter(|a| a.theme == fb)
            .max_by_key(|a| a.size.px())
    }

    /// 按主题取托盘图标（用 [`TraySize::preferred`]）。
    #[must_use]
    pub fn for_theme(theme: TaskbarTheme) -> Option<&'static TrayAsset> {
        Self::pick(theme, TraySize::preferred())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_has_asset() {
        for theme in [TaskbarTheme::Dark, TaskbarTheme::Light] {
            let a = TrayAsset::for_theme(theme);
            assert!(a.is_some(), "主题 {theme:?} 必须有托盘资产");
            assert_eq!(a.unwrap().theme, theme, "取到的资产主题必须匹配");
        }
    }

    #[test]
    fn preferred_size_is_32() {
        assert_eq!(TraySize::preferred().px(), 32, "应内嵌最大尺寸让系统缩小");
    }

    #[test]
    fn assets_are_non_empty_png() {
        for a in TRAY_ASSETS {
            // PNG magic: 89 50 4E 47 0D 0A 1A 0A
            assert!(
                a.png.len() > 8 && a.png[..4] == [0x89, 0x50, 0x4E, 0x47],
                "尺寸 {:?} 主题 {:?} 的资产不是合法 PNG",
                a.size,
                a.theme
            );
        }
    }

    #[test]
    fn theme_mapping_matches_windows_semantics() {
        // SystemUsesLightTheme=true → 浅色任务栏 → 需要深墨图标
        assert_eq!(
            TaskbarTheme::from_system_uses_light(true),
            TaskbarTheme::Light
        );
        // false → 深色任务栏 → 需要白色图标
        assert_eq!(
            TaskbarTheme::from_system_uses_light(false),
            TaskbarTheme::Dark
        );
    }

    #[test]
    fn fallback_survives_invisible_case() {
        // 回退必须是白色图标（深色任务栏）：
        // 白色在浅色背景上勉强可见，深墨在深色背景上几乎不可见。
        assert_eq!(TaskbarTheme::fallback(), TaskbarTheme::Dark);
    }

    #[test]
    fn pick_falls_back_to_largest_same_theme() {
        // 请求一个表里没有的尺寸组合时，应降级到同主题最大尺寸而不是返回 None
        let a = TrayAsset::pick(TaskbarTheme::Dark, TraySize::Px20);
        assert!(a.is_some(), "缺精确匹配时应降级，不应返回 None");
        assert_eq!(a.unwrap().theme, TaskbarTheme::Dark);
    }

    #[test]
    fn dark_and_light_assets_differ() {
        let d = TrayAsset::for_theme(TaskbarTheme::Dark).unwrap();
        let l = TrayAsset::for_theme(TaskbarTheme::Light).unwrap();
        assert_ne!(
            d.png.as_ptr(),
            l.png.as_ptr(),
            "深色/浅色主题必须指向不同资产"
        );
    }
}
