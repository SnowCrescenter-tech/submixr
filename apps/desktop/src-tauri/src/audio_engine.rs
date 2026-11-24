//! 音频数据面引擎（WASAPI 多分支输出 + 虚拟麦克风降噪/EQ + 设备热插拔事件联动）。
//!
//! 职责拆分：
//! * [`persistence`]：用户勾选输出目标的原子持久化与恢复解析
//! * [`targets`]：分支目标筛选、防自激振荡过滤与默认单设备策略
//! * [`dsp`]：实时安全增益缩放、原子分路控制与预分配延迟线
//! * [`dto`]：播放数据面 IPC 状态快照结构
//! * [`mic`]：虚拟麦克风降噪 + EQ 链路参数与物理麦选择逻辑
//! * [`monitor`]：分支运行期句柄与 200ms PI 监控状态容器
//! * [`engine`]：[`AudioEngine`] 生命周期调度

mod dsp;
mod dto;
mod engine;
mod mic;
mod monitor;
mod persistence;
mod targets;

#[cfg(test)]
mod tests;

pub use crate::audio_common::*;

pub use dto::AudioEngineStatusDto;
pub use engine::AudioEngine;
pub use mic::{DspParams, MicChainStatusDto};
pub use persistence::{persist_path, save_targets};
pub use targets::BranchTarget;
