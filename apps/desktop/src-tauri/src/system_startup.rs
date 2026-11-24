//! 开机自启动、开机延迟（0/15/30 秒）与免 UAC 管理员权限自启/提权重启模块。
//!
//! 职责拆分：
//! * [`task_xml`]：Windows Task Scheduler 1.2 XML 构建、转义与解析
//! * [`backend`]：注册表 Run 键、`schtasks.exe` 操作与 UAC 助手提权调用
//! * [`service`]：自启动状态查询、配置应用、卸载清理及 `--apply-startup` 子命令入口

mod backend;
mod service;
mod task_xml;

#[cfg(test)]
mod tests;

pub use crate::platform::process::is_process_elevated;
pub use service::{
    apply_startup_config, cleanup_autostart_on_uninstall, get_startup_status,
    parse_apply_startup_cli, run_apply_startup_cli, spawn_elevated_relaunch, wait_for_pid_exit,
    StartupStatusDto,
};
#[cfg(test)]
pub use task_xml::{build_task_xml, decode_schtasks_output, parse_task_xml, TaskXmlInfo};
