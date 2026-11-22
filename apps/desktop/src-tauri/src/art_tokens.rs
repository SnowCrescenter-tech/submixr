//! # 美术资产 Token（运行时托盘四态图标的单一来源）
//!
//! 声明式编译期内嵌表，覆盖 `(TrayState, TaskbarTheme, TraySize)` 4 × 2 × 5 = 40 项透明 PNG。
//! 权威源：`docs/brand/submixr_apple_svg.html` + `scripts/brand/gen_apple_brand.mjs`。

/// 托盘运行状态维度（优先级：Heal > Muted > Active > Idle）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayState {
    /// 待机：单路默认或无活跃多路分流
    Idle,
    /// 活跃：Multi-Out 多路输出正常运行中
    Active,
    /// 全局静音：系统默认输出静音
    Muted,
    /// 自愈/降级：存在失败分支或虚拟音频子系统异常恢复中
    Heal,
}

impl TrayState {
    /// 全部四态常量数组（供测试遍历）。
    pub const ALL: [Self; 4] = [Self::Idle, Self::Active, Self::Muted, Self::Heal];
}

/// 任务栏主题语义（描述任务栏背景明暗，而非图标颜色名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskbarTheme {
    /// 深色任务栏 -> 需要浅色/提亮笔画图标（`*-white.png`）
    Dark,
    /// 浅色任务栏 -> 需要深墨笔画图标（`*-dark.png`）
    Light,
}

impl TaskbarTheme {
    /// 从 Windows 注册表 `SystemUsesLightTheme` 映射。
    #[must_use]
    pub fn from_system_uses_light(uses_light: bool) -> Self {
        if uses_light {
            Self::Light
        } else {
            Self::Dark
        }
    }

    /// 读取注册表失败时的安全回退（Windows 11 默认深色任务栏）。
    #[must_use]
    pub const fn fallback() -> Self {
        Self::Dark
    }
}

/// 托盘图标分辨率档位（逻辑像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TraySize {
    Px16,
    Px20,
    Px24,
    Px32,
    Px48,
}

impl TraySize {
    /// 高 DPI 缩放首选内嵌尺寸：固定 32px，缩小比放大更清晰。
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
            Self::Px48 => 48,
        }
    }
}

/// 一条编译期内嵌的托盘 PNG 资产。
pub struct TrayAsset {
    pub state: TrayState,
    pub theme: TaskbarTheme,
    pub size: TraySize,
    pub png: &'static [u8],
}

macro_rules! tray_assets_table {
    ($(($state_variant:expr, $prefix:literal)),* $(,)?) => {
        &[
            $(
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Dark,  size: TraySize::Px16, png: include_bytes!(concat!("../icons/tray/", $prefix, "-16-white.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Light, size: TraySize::Px16, png: include_bytes!(concat!("../icons/tray/", $prefix, "-16-dark.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Dark,  size: TraySize::Px20, png: include_bytes!(concat!("../icons/tray/", $prefix, "-20-white.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Light, size: TraySize::Px20, png: include_bytes!(concat!("../icons/tray/", $prefix, "-20-dark.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Dark,  size: TraySize::Px24, png: include_bytes!(concat!("../icons/tray/", $prefix, "-24-white.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Light, size: TraySize::Px24, png: include_bytes!(concat!("../icons/tray/", $prefix, "-24-dark.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Dark,  size: TraySize::Px32, png: include_bytes!(concat!("../icons/tray/", $prefix, "-32-white.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Light, size: TraySize::Px32, png: include_bytes!(concat!("../icons/tray/", $prefix, "-32-dark.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Dark,  size: TraySize::Px48, png: include_bytes!(concat!("../icons/tray/", $prefix, "-48-white.png")) },
                TrayAsset { state: $state_variant, theme: TaskbarTheme::Light, size: TraySize::Px48, png: include_bytes!(concat!("../icons/tray/", $prefix, "-48-dark.png")) },
            )*
        ]
    };
}

/// 4 运行态 × 2 任务栏主题 × 5 分辨率 = 40 项托盘内嵌表。
static TRAY_ASSETS: &[TrayAsset] = tray_assets_table!(
    (TrayState::Idle, "idle"),
    (TrayState::Active, "active"),
    (TrayState::Muted, "muted"),
    (TrayState::Heal, "heal"),
);

impl TrayAsset {
    /// 按 `(运行态, 任务栏主题, 尺寸)` 精准选取，缺失时按同态同主题 -> 回退主题逐级降级。
    #[must_use]
    pub fn pick(state: TrayState, theme: TaskbarTheme, size: TraySize) -> Option<&'static TrayAsset> {
        if let Some(a) = TRAY_ASSETS
            .iter()
            .find(|a| a.state == state && a.theme == theme && a.size == size)
        {
            return Some(a);
        }
        if let Some(a) = TRAY_ASSETS
            .iter()
            .filter(|a| a.state == state && a.theme == theme)
            .max_by_key(|a| a.size.px())
        {
            return Some(a);
        }
        let fb = TaskbarTheme::fallback();
        TRAY_ASSETS
            .iter()
            .filter(|a| a.state == TrayState::Idle && a.theme == fb)
            .max_by_key(|a| a.size.px())
    }

    /// 按 `(运行态, 任务栏主题)` 选取首选尺寸（32px）托盘图标。
    #[must_use]
    pub fn for_state_theme(state: TrayState, theme: TaskbarTheme) -> Option<&'static TrayAsset> {
        Self::pick(state, theme, TraySize::preferred())
    }

    /// 兼容旧调用：按任务栏主题取待机态首选尺寸托盘图标。
    #[must_use]
    pub fn for_theme(theme: TaskbarTheme) -> Option<&'static TrayAsset> {
        Self::for_state_theme(TrayState::Idle, theme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn total_asset_count_is_40() {
        assert_eq!(TRAY_ASSETS.len(), 40, "应精确内嵌 4 态 × 2 主题 × 5 尺寸 = 40 枚 PNG");
    }

    #[test]
    fn every_state_and_theme_has_preferred_asset() {
        for state in TrayState::ALL {
            for theme in [TaskbarTheme::Dark, TaskbarTheme::Light] {
                let a = TrayAsset::for_state_theme(state, theme);
                assert!(a.is_some(), "状态 {state:?} 主题 {theme:?} 必须有托盘资产");
                let a = a.unwrap();
                assert_eq!(a.state, state);
                assert_eq!(a.theme, theme);
                assert_eq!(a.size, TraySize::preferred());
            }
        }
    }

    #[test]
    fn preferred_size_is_32() {
        assert_eq!(TraySize::preferred().px(), 32);
    }

    #[test]
    fn all_40_assets_are_valid_non_empty_png() {
        for a in TRAY_ASSETS {
            assert!(
                a.png.len() > 32 && a.png[..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A],
                "状态 {:?} 主题 {:?} 尺寸 {:?} 不是合法 PNG",
                a.state,
                a.theme,
                a.size
            );
        }
    }

    #[test]
    fn all_8_state_theme_combinations_have_distinct_png_fingerprints() {
        let mut seen: HashSet<&[u8]> = HashSet::new();
        for state in TrayState::ALL {
            for theme in [TaskbarTheme::Dark, TaskbarTheme::Light] {
                let a = TrayAsset::for_state_theme(state, theme).unwrap();
                assert!(
                    seen.insert(a.png),
                    "状态 {state:?} 主题 {theme:?} 的 PNG 字节与其他组合重复"
                );
            }
        }
        assert_eq!(seen.len(), 8);
    }

    #[test]
    fn theme_mapping_matches_windows_semantics() {
        assert_eq!(TaskbarTheme::from_system_uses_light(true), TaskbarTheme::Light);
        assert_eq!(TaskbarTheme::from_system_uses_light(false), TaskbarTheme::Dark);
        assert_eq!(TaskbarTheme::fallback(), TaskbarTheme::Dark);
    }
}
