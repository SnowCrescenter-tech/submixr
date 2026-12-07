//! # submixr-audio — 音频引擎（物理端点 + 同源 fanout + 时钟对齐）
//!
//! 本 crate 是 Submixr 的**平台相关层**：直接和 Windows WASAPI 打交道。
//! 纯协议层在 [`submixr_virt`]（不依赖 `windows` crate），两者分工明确。
//!
//! ## 信号流
//!
//! ```text
//! 应用 ──► Virtual Cable 01 (USB/BIP) ──► playback_ring
//!                                              │
//!                                     ┌────────┴────────┐  Puller 线程
//!                                     │  FanoutEngine   │  （非实时，可分配/重采样）
//!                                     └────────┬────────┘
//!                          ┌──────────────────┼──────────────────┐
//!                     branch[0]          branch[1]          branch[N]
//!                    rtrb 环(无锁)      rtrb 环(无锁)       rtrb 环(无锁)
//!                          │                  │                  │
//!                     [每 1ms 拉取]      [每 1ms 拉取]      [每 1ms 拉取]
//!                          ▼                  ▼                  ▼
//!                   PhysicalEndpoint   PhysicalEndpoint   PhysicalEndpoint
//!                     （WASAPI 渲染，独立线程 + MMCSS 优先级）
//! ```
//!
//! ## 为什么这样分层
//!
//! | 约束 | 落地方式 |
//! |---|---|
//! | 实时回调内禁止分配/重采样/加锁 | 回调只做 `rtrb` 消费 + `GetBuffer`/`ReleaseBuffer` 拷贝；重采样在 [`fanout`] 的 puller 线程 |
//! | `rtrb` 端点严禁套 `Mutex` | 每个分支的 producer 归 puller、consumer 归该分支的渲染线程，天然单写单读 |
//! | 各分支缓冲独立 | 每分支一个 `rtrb::RingBuffer`，一个设备卡住只影响自己 |
//! | COM 接口非 `Send` | 渲染线程**在自己的线程内**重新 `Activate`，绝不移动接口指针（M1 踩过的坑） |
//! | USB/IP 零漂移 | PI 只用于物理设备之间的晶振差，不对 USB/IP 做任何补偿 |
//!
//! ## 模块
//!
//! | 模块 | 职责 | 能否脱离 WASAPI 单测 |
//! |---|---|---|
//! | [`endpoint`] | 物理端点枚举与渲染 | ❌ 需要真机 |
//! | [`fingerprint`] | 设备指纹与重连匹配 | ✅ 纯字符串/逻辑 |
//! | [`drift`] | PI 抗漂移控制器 | ✅ 纯数学 |
//! | [`fanout`] | 分发引擎与分支缓冲 | ✅ 缓冲逻辑可测 |
//! | [`format`] | 采样格式与 PCM 转换 | ✅ 纯字节操作 |
//!
//! ## 典型用法
//!
//! 完整链路（真实设备）：
//!
//! ```no_run
//! use std::sync::{Arc, Mutex};
//! use submixr_audio::{AudioFormat, FanoutEngine, SharedSource, TargetSpec};
//! use submixr_virt::uac1::Device;
//!
//! # fn demo(device: Arc<Mutex<Device>>, mix_formats: Vec<AudioFormat>) -> Result<(), submixr_audio::AudioError> {
//! // 1) 音源：虚拟线缆的 playback_ring
//! let source = SharedSource::new(
//!     device,
//!     AudioFormat::cd_quality(),      // 线缆是 48kHz/2ch/16-bit
//!     Device::read_playback_data,     // 读出主机推来的 PCM
//!     Device::playback_buffered,      // 水位
//!     Device::playback_active,        // 是否激活
//! );
//!
//! // 2) 目标：每台物理设备一个分支（格式来自各自的 GetMixFormat）
//! let targets = mix_formats
//!     .into_iter()
//!     .enumerate()
//!     .map(|(i, f)| TargetSpec::new(format!("设备 {i}"), f))
//!     .collect();
//!
//! // 3) 起 fanout：音源数据被复制到各分支的独立无锁缓冲
//! let mut engine = FanoutEngine::new(source, targets)?;
//! engine.start()?;
//!
//! let stats = engine.stats();
//! eprintln!("分支 {} 个，最大下溢 {}", stats.branch_count(), stats.max_underflows());
//! engine.stop();
//! # Ok(())
//! # }
//! ```
//!
//! 纯逻辑部分（PI 控制器、格式转换、指纹匹配）可脱离 WASAPI 单测：
//!
//! ```
//! use submixr_audio::{AudioFormat, DriftCompensator, PcmConverter};
//!
//! // 抗漂移：观测水位 → 得到重采样比例
//! let mut dc = DriftCompensator::new(2);
//! dc.observe(0, 0.30);              // 分支 0 水位偏低
//! let ratio = dc.target_ratio(0);   // 1.0 ± 0.005
//! assert!(ratio >= 1.0 && ratio <= 1.005);
//!
//! // 格式转换：16-bit → float32
//! let conv = PcmConverter::new(
//!     AudioFormat::cd_quality(),
//!     AudioFormat::float32_stereo(),
//! ).unwrap();
//! let src = [0u8; 192];             // 1ms 立体声 16-bit
//! let mut dst = [0u8; 384];         // 1ms 立体声 float32
//! assert_eq!(conv.convert(&src, &mut dst), 48);  // 48 帧
//! ```

#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

pub mod drift;
pub mod endpoint;
pub mod fanout;
pub mod fingerprint;
pub mod format;
pub mod loopback;
pub mod mic_chain;
pub(crate) mod persist;
pub mod profile;
pub mod registry;
pub mod route_store;

/// 获取 `Mutex` 锁并在对端 panic 毒化时透明恢复，保证音频链路不因单次异常永久停摆。
#[inline]
pub(crate) fn lock_unpoison<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub use drift::{DriftCompensator, DriftLimits};
pub use endpoint::{
    enumerate_capture_endpoints, enumerate_render_endpoints, run_render_thread_with_context,
    run_render_thread_with_info, EndpointInfo, PhysicalEndpoint, RenderFillContext, RenderInitInfo,
    TimerResolutionGuard,
};
pub use fanout::{
    BranchCounters, BranchStats, FanoutBranch, FanoutEngine, FanoutStats, SharedSource, SourceBuffer,
    TargetSpec,
};
pub use fingerprint::{DeviceFingerprint, DeviceId};
pub use format::{AudioFormat, PcmConverter, SampleBits};
pub use mic_chain::{MicChainConfig, MicChainStats, run_mic_chain};
pub use profile::{Profile, ProfileError, SCHEMA_VERSION};
pub use registry::{assert_single_creation, creation_count, DeviceRegistry, RegistryEntry};
pub use route_store::{RouteStore, RoutesFile};
/// 重导出无锁单生产/单消费环形缓冲，供上层数据面直连使用。
pub use rtrb;

/// 音频引擎统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioError {
    /// WASAPI / COM 调用失败，附带原始 HRESULT 与上下文。
    Wasapi {
        /// 出错的操作名，例如 `"IAudioClient::Initialize"`。
        context: &'static str,
        /// Win32 错误码（HRESULT 的 `0x…` 数值）。
        code: i32,
    },
    /// 找不到指纹匹配的端点。
    EndpointNotFound(String),
    /// 端点已断开（设备被拔掉 / 被禁用）。
    EndpointDisconnected,
    /// 不支持的采样格式。
    UnsupportedFormat(String),
    /// 格式参数非法（采样率/声道数/位深）。
    InvalidFormat(String),
    /// 引擎状态非法（例如未 start 就 stats、重复 start）。
    InvalidState(&'static str),
    /// 分支索引越界。
    BranchOutOfRange {
        /// 请求的分支号。
        index: usize,
        /// 实际分支数。
        count: usize,
    },
}

impl AudioError {
    /// 从 HRESULT 构造 WASAPI 错误。
    pub fn wasapi(context: &'static str, code: i32) -> Self {
        Self::Wasapi { context, code }
    }
}

impl core::fmt::Display for AudioError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Wasapi { context, code } => {
                // 负数常见（HRESULT），用 16 进制更便于和 MSDN 对照
                write!(f, "{context} 失败：HRESULT 0x{code:08X}")
            }
            Self::EndpointNotFound(name) => write!(f, "找不到音频端点：{name}"),
            Self::EndpointDisconnected => write!(f, "音频端点已断开"),
            Self::UnsupportedFormat(s) => write!(f, "不支持的采样格式：{s}"),
            Self::InvalidFormat(s) => write!(f, "非法的格式参数：{s}"),
            Self::InvalidState(s) => write!(f, "引擎状态非法：{s}"),
            Self::BranchOutOfRange { index, count } => {
                write!(f, "分支索引 {index} 越界（共 {count} 个分支）")
            }
        }
    }
}

impl std::error::Error for AudioError {}

/// 引擎默认采样率（与虚拟线缆一致）。
pub const SAMPLE_RATE: u32 = 48_000;
/// 引擎默认声道数。
pub const CHANNELS: u16 = 2;
/// 每毫秒的帧数（48kHz）。
pub const FRAMES_PER_MS: usize = SAMPLE_RATE as usize / 1000;

/// 每 200ms 做一次 PI 观测（PRD §3.4 的规定节奏）。
pub const DRIFT_OBSERVE_INTERVAL_MS: u64 = 200;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_carries_context() {
        let e = AudioError::wasapi("IAudioClient::Initialize", 0x8889_0004u32 as i32);
        let s = e.to_string();
        assert!(s.contains("IAudioClient::Initialize"), "{s}");
        assert!(s.contains("0x88890004"), "{s}");

        let e = AudioError::BranchOutOfRange { index: 5, count: 2 };
        assert!(e.to_string().contains('5'));
        assert!(e.to_string().contains('2'));
    }

    #[test]
    fn error_implements_std_error() {
        fn assert_error<T: std::error::Error>() {}
        assert_error::<AudioError>();
    }

    #[test]
    fn constants_are_consistent() {
        assert_eq!(FRAMES_PER_MS, 48);
        assert_eq!(SAMPLE_RATE / 1000, FRAMES_PER_MS as u32);
        assert_eq!(DRIFT_OBSERVE_INTERVAL_MS, 200);
    }
}
