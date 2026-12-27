//! 物理音频端点：WASAPI 共享模式渲染。
//!
//! # 三个必须遵守的实测结论
//!
//! 1. **`Initialize` 后必须调 `GetBufferSize()`**
//!    `GetBuffer()` 的 `NumFramesRequested` 上限就是它，
//!    自己按"10ms = 480 帧"去算会写越界或欠填（PRD §4.1）。
//!
//! 2. **共享模式无法自定帧长**
//!    请求 10ms 实际给 22ms 是常态，所以缓冲容量必须按实测值分配，
//!    不能硬编码。
//!
//! 3. **COM 接口非 `Send`**
//!    `IAudioClient` 等接口指针**不能跨线程移动**。正确做法是在
//!    渲染线程内部重新 `Activate`（M1 之前踩过的坑，见
//!    内部验证原型）。
//!    本模块的 [`PhysicalEndpoint`] 因此**只持有跨线程安全的数据**
//!    （端点 ID 字符串 + 格式），真正的接口在渲染线程里打开。
//!
//! # 实时线程纪律
//!
//! 渲染线程的循环里**只有**：
//! * `rtrb` 消费（无锁）
//! * `GetBuffer` / `ReleaseBuffer` / 内存拷贝
//! * 原子计数
//!
//! 没有分配、没有重采样、没有锁、没有格式化字符串。

pub mod com;
mod enumerate;
mod render;
#[cfg(test)]
mod tests;
pub(crate) mod waveformat;

pub(crate) use com::{ComGuard, MixFormatGuard};
pub use com::TimerResolutionGuard;
pub use enumerate::{
    enumerate_capture_endpoints, enumerate_render_endpoints, EndpointInfo, PhysicalEndpoint,
};
pub use render::{
    run_render_thread, run_render_thread_with_context, run_render_thread_with_info,
    RenderFillContext, RenderInitInfo,
};
pub use waveformat::default_mix_format;
pub(crate) use waveformat::waveformat_to_audio_format;
