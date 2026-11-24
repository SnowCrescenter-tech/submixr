//! N×M 多虚拟线缆矩阵混音引擎（每应用独立多设备输出与热插拔零断音的核心数据面）。
//!
//! 架构要点：
//! - 上游输入：`DeviceRegistry` 提供的多条独立虚拟线缆（48kHz / 2ch / 16-bit PCM）。
//! - 矩阵路由表：`MatrixPlan = BTreeMap<phys_endpoint_id, Vec<MatrixFeed { cable_idx, gain, delay_ms }>>`。
//! - 下游输出：每台被矩阵引用的物理输出设备仅运行 **1 个** `PhysOutRuntime`，
//!   由单一 `submixr-matrix-puller` 线程直接经浮点混音与逐设备可调重采样写入无锁 `rtrb::RingBuffer<f32>`，
//!   再由带 Pre-roll 起播门限的 WASAPI 事件驱动 `run_render_thread_with_info` 实时消费。
//! - 跨采样率/声道兼容：统一按 `48kHz / 2ch / Float32` 打开 WASAPI 渲染流，由系统 `AUTOCONVERTPCM`
//!   自动适配 44.1kHz 蓝牙耳机与 48k/96k DAC，绝不因采样率不同而静默丢弃设备。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;
use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{run_render_thread_with_info, EndpointInfo, PhysicalEndpoint};
use submixr_audio::format::AudioFormat;
use submixr_audio::registry::DeviceRegistry;
use submixr_audio::rtrb::{Consumer, Producer, RingBuffer};
use submixr_audio::{TimerResolutionGuard, DRIFT_OBSERVE_INTERVAL_MS, SAMPLE_RATE};
use submixr_virt::uac1::Device;
use submixr_virt::usbip::SharedDevice;

use crate::audio_engine::{
    explain_audio_error, format_is_supported_for_render, is_target_endpoint, BranchState,
    DELAY_LIMIT_MS,
};

/// 单次 Puller 周期最大读取字节（48kHz / 2ch / 16bit × 60ms = 11520 字节）。
const MAX_PULL_BYTES: usize = 11_520;
/// 虚拟线缆端 48kHz / 2ch / 16bit 每帧字节数。
const PCM_FRAME_BYTES: usize = 4;
/// 立体声样本通道数。
const STEREO_CH: usize = 2;
/// 矩阵统一下发流格式（48kHz / 2ch / Float32），单帧 8 字节。
const STREAM_FORMAT: AudioFormat = AudioFormat::float32_stereo();
/// Puller 有活动矩阵时的轮询间隔（配合 1ms Windows 定时器精度稳定 ~2ms）。
const PULLER_ACTIVE_SLEEP: Duration = Duration::from_millis(2);
/// 监控线程（PI 漂移闭环）节奏（200ms）。
const MONITOR_TICK: Duration = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);
const MONITOR_SLICE: Duration = Duration::from_millis(20);
/// 诊断周期日志输出间隔（秒）。
const DIAG_LOG_INTERVAL: Duration = Duration::from_secs(5);
/// 物理渲染线程退避重试计划。
const RENDER_RETRY_DELAYS_MS: &[u64] = &[0, 1_000, 2_000];

/// 一条从虚拟线缆到物理设备的混音馈送参数。
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixFeed {
    /// 虚拟线缆索引（`0..cable_limit`）。
    pub cable_idx: usize,
    /// 该应用在此设备上的独立输出增益（0.0..=1.0）。
    pub gain: f32,
    /// 该馈送的独立延迟补偿（-100..=+100 ms）。
    pub delay_ms: i32,
}

/// 矩阵计划：`物理输出端点 ID -> 混入该端点的全部虚拟线缆馈送`。
pub type MatrixPlan = BTreeMap<String, Vec<MatrixFeed>>;

/// 单条 `(cable_idx, endpoint_id)` 馈送的延迟缓冲线（48kHz / 立体声归一化 f32）。
pub(crate) struct FeedDelayLine {
    delay_ms: i32,
    /// 正延迟环形队列（保存交错后的左右声道 f32 样本）。
    fifo: VecDeque<f32>,
    delay_samples: usize,
    /// 负延迟开流跳过的剩余样本数。
    skip_samples: usize,
}

impl FeedDelayLine {
    fn new(delay_ms: i32) -> Self {
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        let delay_samples = if clamped > 0 {
            (SAMPLE_RATE as usize / 1000) * (clamped as usize) * STEREO_CH
        } else {
            0
        };
        let skip_samples = if clamped < 0 {
            (SAMPLE_RATE as usize / 1000) * ((-clamped) as usize) * STEREO_CH
        } else {
            0
        };
        let mut fifo = VecDeque::with_capacity(delay_samples + 1024);
        if delay_samples > 0 {
            fifo.resize(delay_samples, 0.0);
        }
        Self {
            delay_ms: clamped,
            fifo,
            delay_samples,
            skip_samples,
        }
    }

    fn set_delay_ms(&mut self, delay_ms: i32) {
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        if clamped != self.delay_ms {
            *self = Self::new(clamped);
        }
    }

    /// 处理一段连续归一化样本并按 `gain` 直接累加进浮点混音缓冲 `accum`。
    fn accumulate(&mut self, src: &[f32], gain: f32, accum: &mut [f32]) {
        if src.is_empty() || gain <= 0.0001 {
            return;
        }
        let n = src.len().min(accum.len());
        if self.delay_ms > 0 && self.delay_samples > 0 {
            for i in 0..n {
                self.fifo.push_back(src[i]);
                let delayed = self.fifo.pop_front().unwrap_or(0.0);
                accum[i] += delayed * gain;
            }
        } else if self.skip_samples > 0 {
            let skip = self.skip_samples.min(n);
            self.skip_samples -= skip;
            for i in skip..n {
                accum[i - skip] += src[i] * gain;
            }
        } else {
            for i in 0..n {
                accum[i] += src[i] * gain;
            }
        }
    }
}

/// 逐设备轻量可调比率线性插值重采样器（48kHz 立体声交错 `f32`）。
///
/// 职责：将 PI 漂移控制器产出的 `ratio ∈ [0.995, 1.005]` 实际转换为输出帧数微调，
/// 使蓝牙耳机（经系统 SRC 从 44.1k 适配）与 USB 耳机在独立晶振下长时间保持 50% 稳态水位不失步。
pub(crate) struct BranchResampler {
    last_l: f32,
    last_r: f32,
    has_prev: bool,
    /// 当前输出光标相对本块第 0 帧的相位偏移（可落入 `[-1.0, 0.0)` 跨越块边界）。
    phase: f64,
}

impl BranchResampler {
    fn new() -> Self {
        Self {
            last_l: 0.0,
            last_r: 0.0,
            has_prev: false,
            phase: 0.0,
        }
    }

    /// 将输入立体声浮点样本 `input` 按 `ratio`（输出帧数/输入帧数）写入 `out`。
    fn process(&mut self, input: &[f32], ratio: f64, out: &mut Vec<f32>) {
        out.clear();
        let in_frames = input.len() / STEREO_CH;
        if in_frames == 0 {
            return;
        }

        let ratio = if ratio.is_finite() {
            ratio.clamp(0.95, 1.05)
        } else {
            1.0
        };

        // 零微调且相位归零时直接透传，保留 bit-exact 音质且几乎零 CPU 损耗
        if (ratio - 1.0).abs() < 1e-6 && self.phase.abs() < 1e-6 {
            let len = in_frames * STEREO_CH;
            out.extend_from_slice(&input[..len]);
            self.last_l = input[len - 2];
            self.last_r = input[len - 1];
            self.has_prev = true;
            self.phase = 0.0;
            return;
        }

        if !self.has_prev {
            self.last_l = input[0];
            self.last_r = input[1];
            self.has_prev = true;
        }

        let step = 1.0 / ratio;
        let max_pos = in_frames as f64 - 1.0;
        let mut pos = self.phase;
        out.reserve(((in_frames as f64 * ratio) as usize + 8) * STEREO_CH);

        while pos < max_pos {
            let (l0, r0, l1, r1, frac) = if pos < 0.0 {
                let frac = (pos + 1.0).clamp(0.0, 1.0) as f32;
                (self.last_l, self.last_r, input[0], input[1], frac)
            } else {
                let idx0 = (pos.floor() as usize).min(in_frames.saturating_sub(2));
                let idx1 = idx0 + 1;
                let frac = (pos - idx0 as f64).clamp(0.0, 1.0) as f32;
                let b0 = idx0 * STEREO_CH;
                let b1 = idx1 * STEREO_CH;
                (input[b0], input[b0 + 1], input[b1], input[b1 + 1], frac)
            };

            let ol = l0 + (l1 - l0) * frac;
            let or = r0 + (r1 - r0) * frac;
            out.push(ol);
            out.push(or);
            pos += step;
        }

        let end = in_frames * STEREO_CH;
        self.last_l = input[end - 2];
        self.last_r = input[end - 1];
        self.phase = pos - in_frames as f64;
    }
}

/// 纯函数：将多条虚拟线缆的归一化 48kHz/2ch `f32` 样本混音并限幅至 `[-1.0, 1.0]`。
pub(crate) fn mix_cable_feeds_f32(
    cable_pcm: &HashMap<usize, Vec<f32>>,
    feeds: &[MatrixFeed],
    delays: &mut HashMap<(usize, String), FeedDelayLine>,
    endpoint_id: &str,
    accum_buf: &mut Vec<f32>,
) -> usize {
    let mut max_samples = 0usize;
    for f in feeds {
        if let Some(buf) = cable_pcm.get(&f.cable_idx) {
            if buf.len() > max_samples {
                max_samples = buf.len();
            }
        }
    }
    if max_samples == 0 {
        accum_buf.clear();
        return 0;
    }

    accum_buf.clear();
    accum_buf.resize(max_samples, 0.0);

    for f in feeds {
        let Some(src) = cable_pcm.get(&f.cable_idx) else {
            continue;
        };
        let key = (f.cable_idx, endpoint_id.to_string());
        let line = delays
            .entry(key)
            .or_insert_with(|| FeedDelayLine::new(f.delay_ms));
        line.set_delay_ms(f.delay_ms);
        line.accumulate(src, f.gain.clamp(0.0, 1.0), accum_buf);
    }

    for s in accum_buf.iter_mut() {
        *s = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    max_samples
}

/// 渲染线程与拉流/监控线程共享的无锁原子统计指标。
struct OutStats {
    cap_samples: u32,
    fill_samples: AtomicU32,
    consumed_frames: AtomicU64,
    underflows: AtomicU64,
    overflows: AtomicU64,
    /// 供 Puller 线程读取的 PI 重采样比例（定点 ppm：`1_000_000 = 1.0`）。
    ratio_ppm: AtomicU32,
    /// Pre-roll 起播门限是否已解锁（未解锁前 PI 监控不积分，防止起播误拉偏）。
    primed: AtomicBool,
}

impl OutStats {
    fn new(cap_samples: usize) -> Self {
        Self {
            cap_samples: cap_samples as u32,
            fill_samples: AtomicU32::new(0),
            consumed_frames: AtomicU64::new(0),
            underflows: AtomicU64::new(0),
            overflows: AtomicU64::new(0),
            ratio_ppm: AtomicU32::new(1_000_000),
            primed: AtomicBool::new(false),
        }
    }

    fn fill_ratio(&self) -> f32 {
        if self.cap_samples == 0 {
            return 0.0;
        }
        let fill = self.fill_samples.load(Ordering::Relaxed);
        (fill as f32 / self.cap_samples as f32).clamp(0.0, 1.0)
    }

    fn buffer_latency_ms(&self) -> f64 {
        let fill_frames = self.fill_samples.load(Ordering::Relaxed) as f64 / STEREO_CH as f64;
        fill_frames / (SAMPLE_RATE as f64 / 1000.0)
    }
}

/// 发送给 `submixr-matrix-puller` 线程的非阻塞控制指令（热路径零加锁）。
enum PullerCmd {
    SyncPlan {
        registry: Option<Arc<DeviceRegistry>>,
        plan: MatrixPlan,
        max_samples: usize,
    },
    AddBranch {
        endpoint_id: String,
        producer: Producer<f32>,
        stats: Arc<OutStats>,
    },
    RemoveBranch {
        endpoint_id: String,
    },
    Shutdown,
}

/// 将无锁 `Consumer<f32>` 中的立体声样本批量拷出到 `WASAPI` `f32` 渲染字节切片。
fn copy_f32_samples_to_wasapi_bytes(
    consumer: &mut Consumer<f32>,
    out_bytes: &mut [u8],
    want_samples: usize,
) -> usize {
    let mut written_samples = 0usize;
    if let Ok(chunk) = consumer.read_chunk(want_samples) {
        let (s1, s2) = chunk.as_slices();
        for &sample in s1.iter().chain(s2.iter()) {
            let off = written_samples * 4;
            out_bytes[off..off + 4].copy_from_slice(&sample.to_le_bytes());
            written_samples += 1;
        }
        chunk.commit_all();
    }
    written_samples
}

/// 单个物理输出端点的常驻渲染句柄。
struct PhysOutRuntime {
    endpoint_id: String,
    label: String,
    native_format: AudioFormat,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<BranchState>>,
    first_fill: Arc<AtomicBool>,
    attempts: Arc<AtomicU32>,
    stats: Arc<OutStats>,
    render_handle: Option<JoinHandle<()>>,
    drift: DriftCompensator,
    feed_count: usize,
    cmd_tx: mpsc::Sender<PullerCmd>,
}

impl PhysOutRuntime {
    fn start(
        endpoint_id: String,
        label: String,
        native_format: AudioFormat,
        buffer_ms: u32,
        feed_count: usize,
        cmd_tx: mpsc::Sender<PullerCmd>,
    ) -> Result<Self, String> {
        let clamped_ms = buffer_ms.clamp(80, 400);
        let cap_samples = ((SAMPLE_RATE as usize / 1000) * clamped_ms as usize * STEREO_CH)
            .max(STREAM_FORMAT.frames_for_ms(80) * STEREO_CH);
        let (producer, mut consumer) = RingBuffer::<f32>::new(cap_samples);
        let stats = Arc::new(OutStats::new(cap_samples));

        // 起播前先要求积累到 50% 水位（夹在 30ms..=70ms 之间），彻底避免冷启动 0% 贴底破音
        let preroll_frames = ((clamped_ms as usize / 2).clamp(30, 70)) * (SAMPLE_RATE as usize / 1000);
        let preroll_samples = (preroll_frames * STEREO_CH).min(cap_samples * 3 / 4);

        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(BranchState::Starting));
        let first_fill = Arc::new(AtomicBool::new(false));
        let attempts = Arc::new(AtomicU32::new(0));

        let stop_t = Arc::clone(&stop);
        let state_t = Arc::clone(&state);
        let first_fill_t = Arc::clone(&first_fill);
        let attempts_t = Arc::clone(&attempts);
        let stats_t = Arc::clone(&stats);
        let ep_id_t = endpoint_id.clone();
        let label_t = label.clone();

        // 注意：必须先把分支写入器移交 puller 再起消费端线程也完全安全；无论先起哪侧，
        // Consumer 在达到 Pre-roll 门限前都不会抽空新缓冲。
        if cmd_tx
            .send(PullerCmd::AddBranch {
                endpoint_id: endpoint_id.clone(),
                producer,
                stats: Arc::clone(&stats),
            })
            .is_err()
        {
            return Err(format!("矩阵拉流线程尚未就绪，无法挂载「{label}」"));
        }

        let handle = std::thread::Builder::new()
            .name(format!(
                "submixr-mx-{}",
                label.chars().take(12).collect::<String>()
            ))
            .spawn(move || {
                let mut primed = false;
                let mut last_reason = String::new();

                for (attempt, delay) in RENDER_RETRY_DELAYS_MS.iter().enumerate() {
                    let mut slept = Duration::ZERO;
                    let want = Duration::from_millis(*delay);
                    while slept < want {
                        if stop_t.load(Ordering::Acquire) {
                            set_branch_state(&state_t, BranchState::Stopped);
                            return;
                        }
                        std::thread::sleep(MONITOR_SLICE);
                        slept += MONITOR_SLICE;
                    }
                    if stop_t.load(Ordering::Acquire) {
                        set_branch_state(&state_t, BranchState::Stopped);
                        return;
                    }
                    attempts_t.store(attempt as u32 + 1, Ordering::Release);

                    let disconnected = Arc::new(AtomicBool::new(false));
                    let ff = Arc::clone(&first_fill_t);
                    let st_ref = Arc::clone(&stats_t);
                    let label_diag = label_t.clone();

                    let res = run_render_thread_with_info(
                        &ep_id_t,
                        STREAM_FORMAT,
                        Arc::clone(&stop_t),
                        disconnected,
                        move |info| {
                            crate::debug_log::info(
                                "matrix",
                                format!(
                                    "物理混音输出「{label_diag}」已就绪：原生={}，流格式={}，系统重采样={}，事件驱动={}，驱动缓冲={} 帧 ({:.1}ms)",
                                    info.native_format,
                                    info.stream_format,
                                    info.autoconvert,
                                    info.event_driven,
                                    info.buffer_frames,
                                    PhysicalEndpoint::buffer_latency_ms_at(
                                        info.buffer_frames,
                                        info.stream_format.sample_rate
                                    ),
                                ),
                            );
                        },
                        |out: &mut [u8]| {
                            // `STREAM_FORMAT` = 48kHz / 2ch / Float32 -> 每帧 8 字节（2 个 f32）
                            let max_frames = out.len() / 8;
                            if max_frames == 0 {
                                return 0;
                            }
                            let avail_samples = (consumer.slots() / STEREO_CH) * STEREO_CH;

                            if !primed {
                                st_ref
                                    .fill_samples
                                    .store(avail_samples as u32, Ordering::Relaxed);
                                if avail_samples < preroll_samples {
                                    // 尚未蓄满起播门限，继续保持静音等待，不耗尽起步水位
                                    return 0;
                                }
                                primed = true;
                                st_ref.primed.store(true, Ordering::Release);
                                ff.store(true, Ordering::Release);
                            }

                            let max_samples = max_frames * STEREO_CH;
                            let want_samples = max_samples.min(avail_samples);
                            if want_samples == 0 {
                                st_ref.fill_samples.store(0, Ordering::Relaxed);
                                st_ref.underflows.fetch_add(1, Ordering::Relaxed);
                                primed = false;
                                st_ref.primed.store(false, Ordering::Release);
                                return 0;
                            }

                            let taken_samples =
                                copy_f32_samples_to_wasapi_bytes(&mut consumer, out, want_samples);
                            let remaining = avail_samples.saturating_sub(taken_samples);
                            st_ref
                                .fill_samples
                                .store(remaining as u32, Ordering::Relaxed);
                            if taken_samples > 0 {
                                ff.store(true, Ordering::Release);
                                st_ref
                                    .consumed_frames
                                    .fetch_add((taken_samples / STEREO_CH) as u64, Ordering::Relaxed);
                            }
                            if taken_samples < max_samples && taken_samples > 0 {
                                // 部分不足整块时只向硬件提交真实帧数，不补尾部静音；仅记轻量计数不破坏连续性
                                st_ref.underflows.fetch_add(1, Ordering::Relaxed);
                            }
                            taken_samples * 4
                        },
                    );

                    match res {
                        Ok(()) => {
                            if stop_t.load(Ordering::Acquire) {
                                crate::debug_log::debug(
                                    "matrix",
                                    format!("物理输出「{label_t}」按指令停止"),
                                );
                                set_branch_state(&state_t, BranchState::Stopped);
                            } else {
                                let msg = format!("物理设备「{label_t}」已断开连接");
                                crate::debug_log::warn("matrix", &msg);
                                set_branch_state(
                                    &state_t,
                                    BranchState::Failed {
                                        reason: msg,
                                        attempts: attempts_t.load(Ordering::Relaxed),
                                    },
                                );
                            }
                            return;
                        }
                        Err(e) => {
                            last_reason = explain_audio_error(&e);
                            crate::debug_log::warn(
                                "matrix",
                                format!(
                                    "物理输出「{label_t}」（原生格式 {}）启动/运行异常：{last_reason}",
                                    native_format
                                ),
                            );
                        }
                    }
                }

                crate::debug_log::error(
                    "matrix",
                    format!("物理输出「{label_t}」多次尝试失败并已放弃：{last_reason}"),
                );
                set_branch_state(
                    &state_t,
                    BranchState::Failed {
                        reason: last_reason,
                        attempts: attempts_t.load(Ordering::Relaxed),
                    },
                );
            })
            .map_err(|e| format!("启动 {label} 渲染线程失败：{e}"))?;

        Ok(Self {
            endpoint_id,
            label,
            native_format,
            stop,
            state,
            first_fill,
            attempts,
            stats,
            render_handle: Some(handle),
            drift: DriftCompensator::new(1),
            feed_count,
            cmd_tx,
        })
    }

    fn stop(&mut self) {
        let _ = self.cmd_tx.send(PullerCmd::RemoveBranch {
            endpoint_id: self.endpoint_id.clone(),
        });
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.render_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PhysOutRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set_branch_state(slot: &Arc<Mutex<BranchState>>, next: BranchState) {
    match slot.lock() {
        Ok(mut g) => *g = next,
        Err(p) => *p.into_inner() = next,
    }
}

fn read_branch_state(slot: &Arc<Mutex<BranchState>>) -> BranchState {
    match slot.lock() {
        Ok(g) => g.clone(),
        Err(p) => p.into_inner().clone(),
    }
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

struct MatrixInner {
    registry: Option<Arc<DeviceRegistry>>,
    buffer_ms: u32,
    plan: MatrixPlan,
    outputs: BTreeMap<String, PhysOutRuntime>,
}

/// N×M 矩阵混音引擎句柄。
pub struct MatrixEngine {
    inner: Arc<Mutex<MatrixInner>>,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<()>, Condvar)>,
    puller_tx: Mutex<Option<mpsc::Sender<PullerCmd>>>,
    puller: Mutex<Option<JoinHandle<()>>>,
    monitor: Mutex<Option<JoinHandle<()>>>,
}

impl Default for MatrixEngine {
    fn default() -> Self {
        Self::new(140)
    }
}

impl MatrixEngine {
    /// 创建尚未绑定注册表的矩阵引擎实例。
    #[must_use]
    pub fn new(buffer_ms: u32) -> Self {
        Self {
            inner: Arc::new(Mutex::new(MatrixInner {
                registry: None,
                buffer_ms: buffer_ms.clamp(80, 400),
                plan: MatrixPlan::new(),
                outputs: BTreeMap::new(),
            })),
            stop: Arc::new(AtomicBool::new(false)),
            wake: Arc::new((Mutex::new(()), Condvar::new())),
            puller_tx: Mutex::new(None),
            puller: Mutex::new(None),
            monitor: Mutex::new(None),
        }
    }

    fn cap_samples_for_ms(buffer_ms: u32) -> usize {
        let clamped_ms = buffer_ms.clamp(80, 400);
        ((SAMPLE_RATE as usize / 1000) * clamped_ms as usize * STEREO_CH)
            .max(STREAM_FORMAT.frames_for_ms(80) * STEREO_CH)
    }

    /// 绑定虚拟设备注册表并启动后台 Puller 与 PI 监控线程（幂等）。
    pub fn start_with_registry(&self, registry: Arc<DeviceRegistry>, buffer_ms: u32) {
        let (plan_snap, max_samples) = {
            let mut g = self.lock_inner();
            g.registry = Some(Arc::clone(&registry));
            g.buffer_ms = buffer_ms.clamp(80, 400);
            (g.plan.clone(), Self::cap_samples_for_ms(g.buffer_ms))
        };
        self.stop.store(false, Ordering::Release);
        let tx = self.ensure_threads();
        if let Some(tx) = tx {
            let _ = tx.send(PullerCmd::SyncPlan {
                registry: Some(registry),
                plan: plan_snap,
                max_samples,
            });
        }
        self.wake.1.notify_all();
    }

    /// 运行期更新目标缓冲延迟（对后续新建或重连通道立即生效，并调整现存队列上限）。
    pub fn set_buffer_ms(&self, buffer_ms: u32) {
        let (reg, plan, max_samples) = {
            let mut g = self.lock_inner();
            g.buffer_ms = buffer_ms.clamp(80, 400);
            (
                g.registry.clone(),
                g.plan.clone(),
                Self::cap_samples_for_ms(g.buffer_ms),
            )
        };
        if let Ok(slot) = self.puller_tx.lock() {
            if let Some(tx) = slot.as_ref() {
                let _ = tx.send(PullerCmd::SyncPlan {
                    registry: reg,
                    plan,
                    max_samples,
                });
            }
        }
    }

    /// 当前目标缓冲时长（ms）。
    #[must_use]
    pub fn buffer_ms(&self) -> u32 {
        self.lock_inner().buffer_ms
    }

    /// 增量应用矩阵计划：仅增删变化或重连的物理设备，健康设备不断音。
    pub fn apply_plan(&self, plan: MatrixPlan, endpoints: &[EndpointInfo]) {
        let tx_opt = self.ensure_threads();
        let buffer_ms;
        let reg_opt;
        let to_stop: Vec<PhysOutRuntime>;
        let mut to_start: Vec<(String, String, AudioFormat, usize)> = Vec::new();
        let mut skipped_warnings: Vec<String> = Vec::new();

        {
            let mut g = self.lock_inner();
            buffer_ms = g.buffer_ms;
            reg_opt = g.registry.clone();
            g.plan = plan.clone();

            // 找出不再被任何通道引用的物理输出并移出（稍后在锁外停线程与 join）
            let remove_ids: Vec<String> = g
                .outputs
                .keys()
                .filter(|id| !plan.contains_key(*id))
                .cloned()
                .collect();
            let mut removed = Vec::with_capacity(remove_ids.len());
            for id in remove_ids {
                if let Some(rt) = g.outputs.remove(&id) {
                    removed.push(rt);
                }
            }

            // 更新已有运行实例的 feed_count；若某个实例曾 Failed 且现在端点重新上线，也移出重起
            let mut retry_ids = Vec::new();
            for (ep_id, feeds) in &plan {
                if let Some(rt) = g.outputs.get_mut(ep_id) {
                    rt.feed_count = feeds.len();
                    if read_branch_state(&rt.state).is_failed()
                        && endpoints.iter().any(|e| &e.device.endpoint_id == ep_id)
                    {
                        retry_ids.push(ep_id.clone());
                    }
                }
            }
            for id in retry_ids {
                if let Some(rt) = g.outputs.remove(&id) {
                    removed.push(rt);
                }
            }
            to_stop = removed;

            for (ep_id, feeds) in &plan {
                if g.outputs.contains_key(ep_id) {
                    continue;
                }
                let Some(ep) = endpoints.iter().find(|e| &e.device.endpoint_id == ep_id) else {
                    skipped_warnings.push(format!(
                        "目标物理设备在当前 WASAPI 枚举中未找到，已跳过：endpoint_id={ep_id}"
                    ));
                    continue;
                };
                if !is_target_endpoint(ep.name()) {
                    skipped_warnings.push(format!(
                        "目标设备「{}」被判定为自有虚拟设备并被拒绝（防回环）：{}",
                        ep.device.friendly_name, ep_id
                    ));
                    continue;
                }
                if !format_is_supported_for_render(ep.mix_format) {
                    skipped_warnings.push(format!(
                        "目标设备「{}」原生格式 {} 超出支持范围，已跳过",
                        ep.device.friendly_name, ep.mix_format
                    ));
                    continue;
                }
                to_start.push((
                    ep_id.clone(),
                    ep.device.friendly_name.clone(),
                    ep.mix_format,
                    feeds.len(),
                ));
            }
        }

        for msg in skipped_warnings {
            crate::debug_log::warn("matrix", msg);
        }

        // 先停止并移除失效/退出设备线程
        for mut rt in to_stop {
            rt.stop();
        }

        // 逐个启动新增物理设备渲染线程（不持有全局锁，绝不阻塞正在播放的其他物理设备）
        let Some(cmd_tx) = tx_opt else {
            return;
        };
        let mut started = Vec::with_capacity(to_start.len());
        for (ep_id, label, native_fmt, feed_count) in to_start {
            match PhysOutRuntime::start(
                ep_id.clone(),
                label.clone(),
                native_fmt,
                buffer_ms,
                feed_count,
                cmd_tx.clone(),
            ) {
                Ok(rt) => {
                    crate::debug_log::info(
                        "matrix",
                        format!(
                            "已启动物理混音输出「{label}」（{feed_count} 路虚拟输入，原生格式 {native_fmt}，缓冲 {buffer_ms}ms）"
                        ),
                    );
                    started.push((ep_id, rt));
                }
                Err(e) => {
                    eprintln!("[matrix] 启动物理输出「{label}」失败：{e}");
                    crate::debug_log::error("matrix", format!("启动物理输出「{label}」失败：{e}"));
                }
            }
        }

        if !started.is_empty() {
            let mut g = self.lock_inner();
            for (ep_id, mut rt) in started {
                if let Some(feeds) = g.plan.get(&ep_id) {
                    rt.feed_count = feeds.len();
                    g.outputs.entry(ep_id).or_insert(rt);
                } else {
                    rt.stop();
                }
            }
        }

        let _ = cmd_tx.send(PullerCmd::SyncPlan {
            registry: reg_opt,
            plan,
            max_samples: Self::cap_samples_for_ms(buffer_ms),
        });
        self.wake.1.notify_all();
    }

    /// 快照当前矩阵引擎状态。
    #[must_use]
    pub fn status(&self, cable_limit: usize, active_cables: usize) -> MatrixStatusDto {
        let g = self.lock_inner();
        let running = g.registry.is_some();
        let total_cables = g.registry.as_ref().map(|r| r.len()).unwrap_or(cable_limit);

        let outputs = g
            .outputs
            .values()
            .map(|rt| {
                let st = read_branch_state(&rt.state);
                MatrixPhysicalOutDto {
                    endpoint_id: rt.endpoint_id.clone(),
                    label: rt.label.clone(),
                    state: st.as_str().to_string(),
                    error: st.reason().map(str::to_string),
                    feed_count: rt.feed_count,
                    fill_ratio: rt.stats.fill_ratio(),
                    buffer_latency_ms: rt.stats.buffer_latency_ms(),
                    underflows: rt.stats.underflows.load(Ordering::Relaxed),
                    overflows: rt.stats.overflows.load(Ordering::Relaxed),
                }
            })
            .collect();

        MatrixStatusDto {
            running,
            buffer_ms: g.buffer_ms,
            total_cables,
            active_cables,
            outputs,
        }
    }

    /// 停止全部后台线程与渲染输出。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.wake.1.notify_all();
        if let Ok(mut tx_slot) = self.puller_tx.lock() {
            if let Some(tx) = tx_slot.take() {
                let _ = tx.send(PullerCmd::Shutdown);
            }
        }
        if let Ok(mut slot) = self.puller.lock() {
            if let Some(h) = slot.take() {
                let _ = h.join();
            }
        }
        if let Ok(mut slot) = self.monitor.lock() {
            if let Some(h) = slot.take() {
                let _ = h.join();
            }
        }
        let mut g = self.lock_inner();
        let mut all: Vec<PhysOutRuntime> = std::mem::take(&mut g.outputs).into_values().collect();
        drop(g);
        for rt in &mut all {
            rt.stop();
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, MatrixInner> {
        match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    fn ensure_threads(&self) -> Option<mpsc::Sender<PullerCmd>> {
        let tx = {
            let mut tx_slot = match self.puller_tx.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let mut pull_slot = match self.puller.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if pull_slot.is_none() || tx_slot.is_none() {
                let (sender, receiver) = mpsc::channel();
                let stop = Arc::clone(&self.stop);
                *pull_slot = std::thread::Builder::new()
                    .name("submixr-matrix-puller".into())
                    .spawn(move || run_puller_loop(receiver, stop))
                    .ok();
                *tx_slot = Some(sender.clone());
                Some(sender)
            } else {
                tx_slot.clone()
            }
        };

        if let Ok(mut m) = self.monitor.lock() {
            if m.is_none() {
                let inner = Arc::clone(&self.inner);
                let stop = Arc::clone(&self.stop);
                let wake = Arc::clone(&self.wake);
                *m = std::thread::Builder::new()
                    .name("submixr-matrix-monitor".into())
                    .spawn(move || run_monitor_loop(inner, stop, wake))
                    .ok();
            }
        }

        tx
    }
}

impl Drop for MatrixEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock_device_read(dev: &SharedDevice, buf: &mut [u8]) -> usize {
    match dev.lock() {
        Ok(mut d) => Device::read_playback_data(&mut d, buf),
        Err(p) => Device::read_playback_data(&mut p.into_inner(), buf),
    }
}

fn lock_device_buffered(dev: &SharedDevice) -> usize {
    match dev.lock() {
        Ok(d) => Device::playback_buffered(&d),
        Err(p) => Device::playback_buffered(&p.into_inner()),
    }
}

struct PullerBranch {
    producer: Producer<f32>,
    stats: Arc<OutStats>,
    resampler: BranchResampler,
}

/// 将 `Vec<f32>` 立体声样本批量推入无锁 `Producer<f32>`，更新真实水位与上溢统计。
fn push_branch_samples(
    branch: &mut PullerBranch,
    samples: &[f32],
    max_samples: usize,
) {
    let aligned = (samples.len() / STEREO_CH) * STEREO_CH;
    if aligned == 0 {
        return;
    }

    let free = (branch.producer.slots() / STEREO_CH) * STEREO_CH;
    let to_write = aligned.min(free);
    if to_write > 0 {
        if let Ok(chunk) = branch.producer.write_chunk_uninit(to_write) {
            chunk.fill_from_iter(samples[..to_write].iter().copied());
        }
    }
    if aligned > to_write {
        branch.stats.overflows.fetch_add(1, Ordering::Relaxed);
    }
    let fill = max_samples.saturating_sub(branch.producer.slots());
    branch.stats.fill_samples.store(fill as u32, Ordering::Relaxed);
}

fn apply_puller_cmd(
    cmd: PullerCmd,
    registry: &mut Option<Arc<DeviceRegistry>>,
    plan: &mut MatrixPlan,
    max_samples: &mut usize,
    branches: &mut HashMap<String, PullerBranch>,
) -> bool {
    match cmd {
        PullerCmd::SyncPlan {
            registry: next_reg,
            plan: next_plan,
            max_samples: next_max,
        } => {
            if next_reg.is_some() {
                *registry = next_reg;
            }
            *plan = next_plan;
            *max_samples = next_max.max(STEREO_CH);
            true
        }
        PullerCmd::AddBranch {
            endpoint_id,
            producer,
            stats,
        } => {
            branches.insert(
                endpoint_id,
                PullerBranch {
                    producer,
                    stats,
                    resampler: BranchResampler::new(),
                },
            );
            true
        }
        PullerCmd::RemoveBranch { endpoint_id } => {
            branches.remove(&endpoint_id);
            true
        }
        PullerCmd::Shutdown => false,
    }
}

/// N×M 矩阵直连无锁拉流混音主循环（热路径彻底无 `Mutex` 锁）。
fn run_puller_loop(rx: mpsc::Receiver<PullerCmd>, stop: Arc<AtomicBool>) {
    let mut registry: Option<Arc<DeviceRegistry>> = None;
    let mut plan = MatrixPlan::new();
    let mut max_samples = MatrixEngine::cap_samples_for_ms(140);
    let mut branches: HashMap<String, PullerBranch> = HashMap::new();

    let mut read_scratch = vec![0u8; MAX_PULL_BYTES];
    let mut delays: HashMap<(usize, String), FeedDelayLine> = HashMap::new();
    let mut accum_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2);
    let mut resampled_buf: Vec<f32> = Vec::with_capacity(MAX_PULL_BYTES / 2 + 64);
    let mut cable_pcm: HashMap<usize, Vec<f32>> = HashMap::new();
    let mut timer_guard: Option<TimerResolutionGuard> = None;

    while !stop.load(Ordering::Acquire) {
        // 清空待处理的配置或设备通道变更指令
        while let Ok(cmd) = rx.try_recv() {
            if !apply_puller_cmd(cmd, &mut registry, &mut plan, &mut max_samples, &mut branches) {
                return;
            }
        }

        let active = registry.is_some() && !plan.is_empty() && !branches.is_empty();
        if !active {
            // 非多路活跃态：立即释放 1ms 定时器并阻塞等待唤醒（兼顾低功耗与微秒级响应）
            timer_guard = None;
            delays.clear();
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(cmd) => {
                    if !apply_puller_cmd(
                        cmd,
                        &mut registry,
                        &mut plan,
                        &mut max_samples,
                        &mut branches,
                    ) {
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }

        if timer_guard.is_none() {
            timer_guard = Some(TimerResolutionGuard::acquire());
        }

        let Some(reg) = registry.as_ref() else {
            continue;
        };

        // 1. 收集被引用的虚拟线缆索引并探测可读整帧上限
        let mut active_cables = HashSet::new();
        for feeds in plan.values() {
            for f in feeds {
                active_cables.insert(f.cable_idx);
            }
        }

        let mut want_chunk = 0usize;
        for &c_idx in &active_cables {
            if let Some(dev) = reg.device(c_idx) {
                let avail = lock_device_buffered(&dev);
                let aligned = (avail / PCM_FRAME_BYTES) * PCM_FRAME_BYTES;
                want_chunk = want_chunk.max(aligned.min(MAX_PULL_BYTES));
            }
        }

        if want_chunk == 0 {
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
            continue;
        }

        cable_pcm.clear();
        for &c_idx in &active_cables {
            let Some(dev) = reg.device(c_idx) else {
                continue;
            };
            let got = lock_device_read(&dev, &mut read_scratch[..want_chunk]);
            let aligned = got - (got % PCM_FRAME_BYTES);
            if aligned == 0 {
                continue;
            }
            let mut samples = Vec::with_capacity(aligned / 2);
            for pair in read_scratch[..aligned].chunks_exact(2) {
                let s = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32_768.0;
                samples.push(s);
            }
            cable_pcm.insert(c_idx, samples);
        }

        if cable_pcm.is_empty() {
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
            continue;
        }

        // 清理已移除的 `(cable_idx, endpoint_id)` 延迟线
        delays.retain(|(c_idx, ep_id), _| {
            plan.get(ep_id)
                .map(|feeds| feeds.iter().any(|f| f.cable_idx == *c_idx))
                .unwrap_or(false)
        });

        // 2. 为每台物理输出在浮点域完成混音 + 独立微调重采样，并批量写入无锁 rtrb
        for (ep_id, branch) in branches.iter_mut() {
            let Some(feeds) = plan.get(ep_id) else {
                continue;
            };
            let n = mix_cable_feeds_f32(&cable_pcm, feeds, &mut delays, ep_id, &mut accum_buf);
            if n == 0 || accum_buf.is_empty() {
                continue;
            }
            let ratio = branch.stats.ratio_ppm.load(Ordering::Relaxed) as f64 / 1_000_000.0;
            branch.resampler.process(&accum_buf, ratio, &mut resampled_buf);
            push_branch_samples(branch, &resampled_buf, max_samples);
        }

        std::thread::sleep(PULLER_ACTIVE_SLEEP);
    }
}

/// 200ms 状态提升、PI 漂移闭环监控与诊断日志采样。
fn run_monitor_loop(
    inner: Arc<Mutex<MatrixInner>>,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<()>, Condvar)>,
) {
    let mut last_tick = Instant::now();
    let mut last_diag = Instant::now();
    let mut prev_events: HashMap<String, (u64, u64)> = HashMap::new();

    while !stop.load(Ordering::Acquire) {
        if let Ok(g) = wake.0.lock() {
            let _ = wake.1.wait_timeout(g, MONITOR_TICK);
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        if last_tick.elapsed() < MONITOR_SLICE {
            continue;
        }
        last_tick = Instant::now();

        let do_periodic_log = last_diag.elapsed() >= DIAG_LOG_INTERVAL;
        if do_periodic_log {
            last_diag = Instant::now();
        }

        let mut g = match inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        let cable_backlog: usize = g
            .registry
            .as_ref()
            .and_then(|r| r.device(0))
            .map(|d| lock_device_buffered(&d))
            .unwrap_or(0);

        let mut diag_lines = Vec::new();
        let mut spike_alerts = Vec::new();

        for rt in g.outputs.values_mut() {
            if rt.first_fill.load(Ordering::Acquire)
                && matches!(read_branch_state(&rt.state), BranchState::Starting)
            {
                set_branch_state(&rt.state, BranchState::Running);
            }

            let fill = rt.stats.fill_ratio();
            if rt.stats.primed.load(Ordering::Relaxed) {
                rt.drift.observe(0, fill);
                let ratio = rt.drift.target_ratio(0);
                let ppm = (ratio * 1_000_000.0).round().clamp(950_000.0, 1_050_000.0) as u32;
                rt.stats.ratio_ppm.store(ppm, Ordering::Relaxed);
            } else {
                rt.stats.ratio_ppm.store(1_000_000, Ordering::Relaxed);
            }

            let u = rt.stats.underflows.load(Ordering::Relaxed);
            let o = rt.stats.overflows.load(Ordering::Relaxed);
            let (pu, po) = prev_events.get(&rt.endpoint_id).copied().unwrap_or((0, 0));
            let du = u.saturating_sub(pu);
            let do_ = o.saturating_sub(po);
            prev_events.insert(rt.endpoint_id.clone(), (u, o));

            if du > 0 || do_ > 0 {
                spike_alerts.push(format!(
                    "{}(+under={} +over={} fill={:.0}%)",
                    rt.label,
                    du,
                    do_,
                    fill * 100.0
                ));
            }
            if do_periodic_log {
                let ratio = rt.stats.ratio_ppm.load(Ordering::Relaxed) as f64 / 1_000_000.0;
                diag_lines.push(format!(
                    "{}[fill={:.0}%, lat={:.0}ms, ratio={:.4}, u={}, o={}]",
                    rt.label,
                    fill * 100.0,
                    rt.stats.buffer_latency_ms(),
                    ratio,
                    u,
                    o
                ));
            }
        }
        drop(g);

        if !spike_alerts.is_empty() {
            crate::debug_log::warn(
                "matrix",
                format!(
                    "检测到缓冲欠载/上溢波动（cable0_backlog={}B）：{}",
                    cable_backlog,
                    spike_alerts.join("; ")
                ),
            );
        }
        if do_periodic_log && !diag_lines.is_empty() {
            crate::debug_log::debug(
                "matrix",
                format!(
                    "周期健康状态（cable0_backlog={}B）：{}",
                    cable_backlog,
                    diag_lines.join(" | ")
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_multiple_cables_with_independent_gains_without_overflow() {
        let mut cable_pcm = HashMap::new();
        // 线缆 0：满正负幅值样本
        cable_pcm.insert(0, vec![0.4f32, -0.4, 0.9, -0.9]);
        // 线缆 1：独立音频
        cable_pcm.insert(1, vec![0.3f32, 0.2, 0.6, -0.6]);

        let feeds = vec![
            MatrixFeed {
                cable_idx: 0,
                gain: 0.5,
                delay_ms: 0,
            },
            MatrixFeed {
                cable_idx: 1,
                gain: 1.0,
                delay_ms: 0,
            },
        ];
        let mut delays = HashMap::new();
        let mut out = Vec::new();
        let samples = mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
        assert_eq!(samples, 4);
        assert_eq!(out.len(), 4);

        // 第 0 样本：0.4*0.5 + 0.3*1.0 = 0.5
        assert!((out[0] - 0.5).abs() < 1e-5);
        // 第 1 样本：-0.4*0.5 + 0.2*1.0 = 0.0
        assert!(out[1].abs() < 1e-5);
        // 第 2 样本：0.9*0.5 + 0.6 = 1.05 -> 饱和钳位至 1.0（绝不爆音溢出）
        assert!((out[2] - 1.0).abs() < 1e-6);
        // 第 3 样本：-0.9*0.5 - 0.6 = -1.05 -> 饱和钳位至 -1.0
        assert!((out[3] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn delay_line_pads_initial_zeros_then_outputs_original_signal() {
        let mut cable_pcm = HashMap::new();
        // 480 samples = 5ms @ 48kHz stereo
        let input: Vec<f32> = (1..=480).map(|i| i as f32 / 1000.0).collect();
        cable_pcm.insert(0, input.clone());

        let feeds = vec![MatrixFeed {
            cable_idx: 0,
            gain: 1.0,
            delay_ms: 5, // 5ms * 48 * 2 = 480 samples 延迟
        }];
        let mut delays = HashMap::new();
        let mut out = Vec::new();

        // 第 1 块：应全为前置延迟 0.0
        mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
        assert!(out.iter().all(|&v| v == 0.0));

        // 第 2 块（推入下一块静音）：应吐出第 1 块的原始序列
        cable_pcm.insert(0, vec![0.0f32; 480]);
        mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn resampler_identity_passthrough_is_bit_exact() {
        let mut res = BranchResampler::new();
        let input: Vec<f32> = (0..960).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut out = Vec::new();
        res.process(&input, 1.0, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn resampler_produces_more_or_fewer_frames_continuously_across_chunks() {
        // 连续 10 个 480 帧块（共 4800 帧 @48kHz）验证 1.005 与 0.995 输出帧数与跨块平滑性
        let mut up = BranchResampler::new();
        let mut down = BranchResampler::new();
        let mut up_total_frames = 0usize;
        let mut down_total_frames = 0usize;
        let mut out = Vec::new();
        let mut prev_ramp = -1.0f32;

        for chunk_idx in 0..10usize {
            let mut input = Vec::with_capacity(480 * 2);
            for f in 0..480usize {
                // 单调斜坡信号，便于校验跨块输出严格单调无反向阶跃跳变
                let val = (chunk_idx * 480 + f) as f32 * 0.0001;
                input.push(val);
                input.push(-val);
            }

            up.process(&input, 1.005, &mut out);
            up_total_frames += out.len() / 2;
            for frame in out.chunks_exact(2) {
                assert!(
                    frame[0] >= prev_ramp - 1e-6,
                    "跨块重采样发现非单调跳变：{prev_ramp} -> {}",
                    frame[0]
                );
                prev_ramp = frame[0];
            }

            down.process(&input, 0.995, &mut out);
            down_total_frames += out.len() / 2;
        }

        // 4800 * 1.005 = 4824；允许首尾边缘 2 帧窗口余量
        assert!(
            (4820..=4828).contains(&up_total_frames),
            "1.005 增帧总数异常：{up_total_frames}"
        );
        // 4800 * 0.995 = 4776
        assert!(
            (4772..=4780).contains(&down_total_frames),
            "0.995 减帧总数异常：{down_total_frames}"
        );
    }
}
