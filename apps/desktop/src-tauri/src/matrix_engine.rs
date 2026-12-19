//! N×M 多虚拟线缆矩阵混音引擎（每应用独立多设备输出与热插拔零断音的核心数据面）。
//!
//! 职责拆分：
//! * [`dto`]：引擎参数常量、矩阵计划/状态 DTO 与 Puller 指令定义
//! * [`dsp`]：馈送延迟缓冲线、可调比率重采样器与防饱和限幅混音
//! * [`runtime`]：物理输出端点的 WASAPI 渲染线程与 Pre-roll 起播门限
//! * [`puller`]：无锁拉流混音主循环
//! * [`monitor`]：200ms PI 漂移闭环监控与诊断日志采样
//! * [`engine`]：[`MatrixEngine`] 生命周期管理与增量计划调度

pub(crate) mod dsp;
mod dto;
mod engine;
mod monitor;
mod puller;
pub(crate) mod runtime;

#[cfg(test)]
mod scheduling_tests;
#[cfg(test)]
mod tests;

pub use dto::{MatrixFeed, MatrixPlan, MatrixStatusDto};
pub use engine::MatrixEngine;
