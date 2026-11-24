//! Windows 个性化主题（系统任务栏与应用深浅色）注册表读取。
//!
//! 独立于 `main.rs` 抽离，消除 `installer_mode` 对入口模块的反向依赖。

use windows::Win32::System::Registry::HKEY_CURRENT_USER;

use crate::platform::registry::query_reg_dword;

const PERSONALIZE_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

/// 读取个性化注册表中的布尔 DWORD 标记；读取失败时返回 `default_light`。
#[must_use]
fn read_personalize_light_flag(value_name: &str, default_light: bool) -> bool {
    match query_reg_dword(HKEY_CURRENT_USER, PERSONALIZE_SUBKEY, value_name) {
        Some(v) => v == 1,
        None => default_light,
    }
}

/// 系统任务栏是否使用浅色主题（用于自动匹配托盘深/浅色图标）。
#[must_use]
pub fn system_uses_light_theme() -> bool {
    read_personalize_light_flag("SystemUsesLightTheme", false)
}

/// Windows 应用默认主题是否为浅色（用于应用界面与安装向导自动跟随系统主题）。
#[must_use]
pub fn apps_use_light_theme() -> bool {
    read_personalize_light_flag("AppsUseLightTheme", false)
}
