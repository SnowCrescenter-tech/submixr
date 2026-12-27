//! 同源 fanout 引擎：一个音源 → N 台物理设备。
//!
//! # 核心约束与对策
//!
//! | 铁律（PRD §9.2） | 本模块的落地方式 |
//! |---|---|
//! | 实时回调内禁止分配/重采样/加锁 | 渲染回调只做 `rtrb` 消费 + `GetBuffer` 拷贝；重采样在 puller 线程 |
//! | `rtrb` 端点严禁套 `Mutex` | 每分支 `rtrb::Producer` 只归 puller、`Consumer` 只归该分支渲染线程，天然单写单读 |
//! | 各分支缓冲独立 | 每分支一个独立 `RingBuffer`，一个卡住不影响其他 |
//! | 禁止每帧重枚举设备 | 端点由调用方缓存，本模块不枚举 |
//!
//! # 线程模型
//!
//! ```text
//! ┌──────────────┐   read_playback_data（加锁，但只在 puller 线程）
//! │ 音源 Device  │──────────────┐
//! └──────────────┘              │
//!                      ┌────────▼────────┐
//!                      │  puller 线程    │  每 ~2ms 醒一次（非实时）
//!                      │                 │  取 PCM → 喂 N 个 producer
//!                      └────────┬────────┘
//!              ┌────────────────┼────────────────┐
//!         rtrb(无锁)        rtrb(无锁)        rtrb(无锁)
//!              │                │                │
//!      ┌───────▼──────┐  ┌──────▼───────┐  ┌────▼─────────┐
//!      │ render 线程 0│  │ render 线程 1│  │ render 线程 N │  MMCSS 高优先级
//!      │ 仅 PCM 拷贝  │  │              │  │               │
//!      └───────┬──────┘  └──────┬───────┘  └────┬──────────┘
//!              ▼                ▼                ▼
//!         物理设备 0        物理设备 1        物理设备 N
//! ```

mod branch;
mod engine;
mod puller;
mod resampler;
mod source;
mod stats;
#[cfg(test)]
mod tests;

pub use branch::{FanoutBranch, TargetSpec, BRANCH_BUFFER_MS};
pub use engine::FanoutEngine;
pub use source::{SharedSource, SourceBuffer};
pub use stats::{BranchCounters, BranchStats, FanoutStats};
