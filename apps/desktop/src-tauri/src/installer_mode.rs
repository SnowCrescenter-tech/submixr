//! 自制现代安装与卸载向导宿主运行时（替代旧版 NSIS 丑陋向导，消除 32 位重定向与确认框溢出问题）。
//!
//! 职责拆分：
//! * [`cli`]：安装/卸载 CLI 识别、卸载自举拷贝与自我清理
//! * [`dto`]：向导 IPC DTO、参数校验与进度日志快照状态
//! * [`win32_ops`]：64 位卸载注册表、COM 快捷方式、目录挑选与向导日志写入
//! * [`ps_runner`]：PowerShell 流式脚本执行与 USB 启动检测
//! * [`flows`]：安装与卸载后台主流程
//! * [`host`]：单窗体 WebView2 向导宿主与命令绑定

mod cli;
mod dto;
mod flows;
mod host;
mod ps_runner;
mod win32_ops;

#[cfg(test)]
mod tests;

pub use cli::{parse_installer_cli, InstallerCli};
pub use dto::{
    format_uninstall_string, validate_install_request, validate_uninstall_request,
    InstallRequestDto, InstallerProgressSnapshot, UninstallRequestDto,
};
pub use host::run;
pub use ps_runner::run_usb_boot_guard_script;
