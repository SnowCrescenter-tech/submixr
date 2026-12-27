//! 矩阵混音引擎常量、IPC 状态快照 DTO、无锁统计指标与 Puller 指令枚举。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::Serialize;
use submixr_audio::format::AudioFormat;
use submixr_audio::registry::DeviceRegistry;
use submixr_audio::rtrb::Producer;
use submixr_audio::{DRIFT_OBSERVE_INTERVAL_MS, SAMPLE_RATE};

/// 单次 Puller 周期最大读取字节（48kHz / 2ch / 16bit × 60ms = 11520 字节）。
pub(super) const MAX_PULL_BYTES: usize = 11_520;
/// 虚拟线缆端 48kHz / 2ch / 16bit 每帧字节数。
pub(super) const PCM_FRAME_BYTES: usize = 4;
/// 立体声样本通道数。
pub(super) const STEREO_CH: usize = 2;
/// 矩阵统一下发流格式（48kHz / 2ch / Float32），单帧 8 字节。
pub(super) const STREAM_FORMAT: AudioFormat = AudioFormat::float32_stereo();
/// 多个输出先后释放空间时，给较慢的设备一次追赶机会。
pub(super) const SPACE_GRACE: Duration = Duration::from_millis(2);
/// 监控线程（PI 漂移闭环）节奏（200ms）。
pub(super) const MONITOR_TICK: Duration = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);
pub(super) const MONITOR_SLICE: Duration = Duration::from_millis(20);
/// 诊断周期日志输出间隔（秒）。
pub(super) const DIAG_LOG_INTERVAL: Duration = Duration::from_secs(5);

/// 一条从虚拟线缆到物理设备的混音馈送参数。
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixFeed {
    /// 虚拟线缆索引（`0..cable_limit`）。
    pub cable_idx: usize,
    /// 该应用在此设备上的独立输出增益（0.0..=1.0）。
    pub gain: f32,
    /// 该馈送的独立延迟补偿（-150..=+150 ms）。
    pub delay_ms: i32,
}

/// 矩阵计划：`物理输出端点 ID -> 混入该端点的全部虚拟线缆馈送`。
pub type MatrixPlan = BTreeMap<String, Vec<MatrixFeed>>;

/// 按目标缓冲毫秒数计算环形队列容量（单位：f32 样本）。
#[must_use]
pub(super) fn cap_samples_for_ms(buffer_ms: u32) -> usize {
    let clamped_ms = buffer_ms.clamp(80, 400);
    ((SAMPLE_RATE as usize / 1000) * clamped_ms as usize * STEREO_CH)
        .max(STREAM_FORMAT.frames_for_ms(80) * STEREO_CH)
}

/// 渲染线程与拉流/监控线程共享的无锁原子统计指标。
pub(super) struct OutStats {
    pub(super) cap_samples: u32,
    pub(super) fill_samples: AtomicU32,
    /// 同步采样每次渲染读前、读后的中点，减小 PI 观测与设备周期锁相造成的误差。
    fill_window: AtomicU64,
    pub(super) puller: OnceLock<std::task::Waker>,
    pub(super) waiting_for_space: AtomicBool,
    pub(super) underflows: AtomicU64,
    pub(super) overflows: AtomicU64,
    /// 供 Puller 线程读取的 PI 重采样比例（定点 ppm：`1_000_000 = 1.0`）。
    pub(super) ratio_ppm: AtomicU32,
    /// Pre-roll 起播门限是否已解锁（未解锁前 PI 监控不积分，防止起播误拉偏）。
    pub(super) primed: AtomicBool,
    /// 发生真断供并重置 `primed` 时，通知监控线程清零 PI 积分项以防过冲。
    pub(super) drift_reset_needed: AtomicBool,
}

impl OutStats {
    pub(super) fn new(cap_samples: usize) -> Self {
        Self {
            cap_samples: cap_samples as u32,
            fill_samples: AtomicU32::new(0),
            fill_window: AtomicU64::new(0),
            puller: OnceLock::new(),
            waiting_for_space: AtomicBool::new(false),
            underflows: AtomicU64::new(0),
            overflows: AtomicU64::new(0),
            ratio_ppm: AtomicU32::new(1_000_000),
            primed: AtomicBool::new(false),
            drift_reset_needed: AtomicBool::new(false),
        }
    }

    pub(super) fn on_consumed(&self, available: usize, taken: usize) {
        // 高 32 位计次数，低 32 位累积水位，监控线程一次交换即可取走完整窗口。
        let midpoint = available - taken / 2;
        self.fill_window
            .fetch_add((1_u64 << 32) + midpoint as u64, Ordering::Relaxed);
        if self.waiting_for_space.swap(false, Ordering::AcqRel) {
            if let Some(waker) = self.puller.get() {
                waker.wake_by_ref();
            }
        }
    }

    pub(super) fn take_drift_fill(&self) -> Option<f32> {
        let window = self.fill_window.swap(0, Ordering::Relaxed);
        let count = window >> 32;
        (count != 0).then(|| (window as u32 as f32 / count as f32) / self.cap_samples as f32)
    }

    pub(super) fn fill_ratio(&self) -> f32 {
        if self.cap_samples == 0 {
            return 0.0;
        }
        let fill = self.fill_samples.load(Ordering::Relaxed);
        (fill as f32 / self.cap_samples as f32).clamp(0.0, 1.0)
    }

    pub(super) fn buffer_latency_ms(&self) -> f64 {
        let fill_frames = self.fill_samples.load(Ordering::Relaxed) as f64 / STEREO_CH as f64;
        fill_frames / (SAMPLE_RATE as f64 / 1000.0)
    }
}

/// 发送给 `submixr-matrix-puller` 线程的非阻塞控制指令（热路径零加锁）。
pub(super) enum PullerCmd {
    SyncPlan {
        registry: Option<Arc<DeviceRegistry>>,
        plan: MatrixPlan,
    },
    AddBranch {
        endpoint_id: String,
        producer: Producer<f32>,
        stats: Arc<OutStats>,
    },
    /// 同一渲染分支重新打开后换用空队列，旧实例的迟到通知不能覆盖新分支。
    ResumeBranch {
        producer: Producer<f32>,
        stats: Arc<OutStats>,
    },
    RemoveBranch {
        endpoint_id: String,
    },
    /// 已登记的线缆收到数据或渲染队列腾出空间，与路由指令共用等待队列。
    PlaybackReady(Arc<str>),
    Shutdown,
}

/// 单个物理输出在矩阵引擎中的对外状态。
#[derive(Debug, Clone, Serialize)]
pub struct MatrixPhysicalOutDto {
    /// 端点 ID。
    pub endpoint_id: String,
    /// 设备友好名。
    pub label: String,
    /// 运行态：`starting` | `running` | `failed` | `stopped`。
    pub state: String,
    /// 失败原因。
    pub error: Option<String>,
    /// 混入该设备的虚拟通道条数。
    pub feed_count: usize,
    /// 缓冲水位比例。
    pub fill_ratio: f32,
    /// 当前缓冲估计延迟（ms）。
    pub buffer_latency_ms: f64,
    /// 下溢计数。
    pub underflows: u64,
    /// 上溢计数。
    pub overflows: u64,
}

/// 矩阵多路混音引擎状态快照（供设置页性能与通道查看）。
#[derive(Debug, Clone, Serialize)]
pub struct MatrixStatusDto {
    /// 注册表与混音线程是否已就绪。
    pub running: bool,
    /// 当前配置的缓冲档位毫秒数（80 / 140 / 250）。
    pub buffer_ms: u32,
    /// 已注册虚拟线缆总数。
    pub total_cables: usize,
    /// 当前占用的多路通道数。
    pub active_cables: usize,
    /// 物理设备渲染通道列表。
    pub outputs: Vec<MatrixPhysicalOutDto>,
}
