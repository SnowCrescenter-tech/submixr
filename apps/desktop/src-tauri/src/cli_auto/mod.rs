//! `--auto` 自动化诊断与真机验收模式分发器及公共 CLI 参数解析。

mod audio_verify;
mod perf_verify;
mod policy_probe;
mod rule_verify;
mod ui_verify;

use std::sync::Arc;
use std::time::Duration;

use tauri::Manager;

use crate::state::AppState;

/// 读取指定 CLI 开关（如 `--secs`）紧邻的字符串参数值。
pub(super) fn arg_value(name: &str) -> Option<String> {
    std::env::args()
        .position(|a| a == name)
        .and_then(|i| std::env::args().nth(i + 1))
}

/// 读取 `u64` 参数，缺省或非法时回落到默认值。
pub(super) fn parse_arg_u64(name: &str, default: u64) -> u64 {
    arg_value(name).and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// 读取 `u32` 参数，缺省或非法时回落到默认值。
pub(super) fn parse_arg_u32(name: &str, default: u32) -> u32 {
    arg_value(name).and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// 读取 `usize` 参数，缺省或非法时回落到默认值。
pub(super) fn parse_arg_usize(name: &str, default: usize) -> usize {
    arg_value(name).and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// 分发 `--auto <mode>` 子命令。
pub fn auto_run(h: &tauri::AppHandle, mode: &str, verbose: bool) {
    std::thread::sleep(Duration::from_millis(3000));
    let st = h.state::<Arc<AppState>>();
    st.wm.set_auto_hide_on_blur(false);

    if perf_verify::handle(h, mode, verbose)
        || ui_verify::handle(h, mode)
        || policy_probe::handle(mode)
        || rule_verify::handle(h, mode)
        || audio_verify::handle(h, mode)
    {
        return;
    }

    eprintln!("[auto] 未知模式：{mode}");
}
