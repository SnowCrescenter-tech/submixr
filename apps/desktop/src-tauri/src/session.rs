//! 会话音量控制、热路径电平采集与进程归属查询（COM 对象严格隔离在专属后台线程）。
//!
//! 职责拆分：
//! * [`smoother`]：单/多通道轻量峰值平滑器
//! * [`dto`]：纯数据快照与可跨线程克隆的 [`SessionHandle`]
//! * [`proc_lookup`]：`OpenProcess` + `NtQuerySystemInformation` 进程名与路径查询
//! * [`wasapi_enum`]：全渲染端点音频会话与物理端点 meter 枚举
//! * [`manager`]：COM 会话状态缓存、按 exe 聚合与 15ms 线性斜坡调音
//! * [`actor`]：后台专属会话线程事件循环
//! * [`diag`]：`--dump-sessions` / `--dump-meters` / `--bench-meter` 命令行诊断工具

mod actor;
mod bluetooth;
mod diag;
mod dto;
mod lifecycle;
mod manager;
mod proc_lookup;
mod smoother;
mod wasapi_enum;

#[cfg(test)]
mod tests;

pub use actor::spawn;
pub use diag::{bench_meter, dump_meters, dump_sessions};
pub use dto::{
    AggregatedApp, MeterDemand, MeterSample, MeterWindow, SessionHandle, SessionSnapshot, SessionState,
    METER_TICK_MS,
};
pub use proc_lookup::verify_exe_name_fallback;
pub use smoother::{PeakSmoother, PeakSmoothers, PEAK_DECAY};
