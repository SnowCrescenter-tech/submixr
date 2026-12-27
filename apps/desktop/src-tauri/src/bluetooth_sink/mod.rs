//! 蓝牙音频接收子系统（虚拟蓝牙耳机 / Windows 原生 A2DP Sink + 可选 CoD 伪装）。
//!
//! 职责拆分：
//! * [`dto`]：蓝牙适配器、CoD 实时状态与源设备前后端共享 DTO
//! * [`bridge`]：蓝牙入站音频路由桥接抽象（当前直通系统默认设备，预留矩阵引擎扩展契约）
//! * [`radio`]：Win32/WinRT 蓝牙无线电探测、真实 CoD 读回与可见性控制
//! * [`cod`]：可选蓝牙耳机身份（CoD）注册表配置、原子备份及 `--apply-bt-cod` 提权自举
//! * [`actor`]：专属 WinRT MTA 后台事件循环（`DeviceWatcher` + `AudioPlaybackConnection`）
//! * [`manager`]：跨线程安全管理门面 [`BluetoothSinkManager`]

mod actor;
mod bridge;
mod cod;
mod dto;
mod manager;
mod radio;

#[cfg(test)]
mod tests;

pub use cod::{parse_apply_cod_cli, run_apply_cod_cli};
pub use dto::{BluetoothSinkStatusDto, CodProfilePreset};
pub use manager::BluetoothSinkManager;
