//! 虚拟音频子系统（内嵌在桌面端进程里）
//!
//! 职责拆分：
//! * [`status`]：运行状态枚举、端口/延迟常量及启动预检映射
//! * [`usbip_cli`]：`usbip.exe` 命令行封装、输出解析与致命加载故障识别
//! * [`reconcile`]：动态虚拟通道槽位池调和纯函数
//! * [`pool_manager`]：残余端口清理与热挂/热卸循环
//! * [`subsystem`]：[`VirtualAudioSubsystem`] 句柄组装与退出清理

mod pool_manager;
mod reconcile;
mod registration;
mod status;
mod subsystem;
mod usbip_cli;

#[cfg(test)]
mod tests;

pub use pool_manager::TopologyCallback;
pub(crate) use registration::RegistrationWatch;
pub use status::{VirtualAudioStatus, DEFAULT_PORT};
pub use subsystem::{start_dynamic, VirtualAudioSubsystem};
pub(crate) use subsystem::MicrophoneLease;
