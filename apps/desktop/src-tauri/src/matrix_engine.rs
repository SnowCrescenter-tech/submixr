//! N×M 多虚拟线缆矩阵混音引擎（每应用独立多设备输出与热插拔零断音的核心数据面）。
//!
//! 架构要点：
//! - 上游输入：`DeviceRegistry` 提供的多条独立虚拟线缆（默认 4 条，`0..cable_limit`）。
//! - 矩阵路由表：`MatrixPlan = BTreeMap<phys_endpoint_id, Vec<MatrixFeed { cable_idx, gain, delay_ms }>>`。
//! - 下游输出：每台被矩阵引用的物理输出设备仅运行 **1 个** `PhysOutRuntime`（内含 1 条单分支 `FanoutEngine`
//!   与 1 条 `run_render_thread`）。
//! - **热插拔零断音增删**：当 `B` 断开或插回、或另一个应用增减目标设备时，仍在运行且健康的目标物理设备
//!   （例如 `C`）的渲染线程与无锁环**绝不重建**，仅在非实时 Puller 线程中原子更新混音矩阵权重。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;
use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{run_render_thread, EndpointInfo};
use submixr_audio::fanout::{FanoutEngine, SourceBuffer, TargetSpec};
use submixr_audio::format::AudioFormat;
use submixr_audio::registry::DeviceRegistry;
use submixr_audio::{DRIFT_OBSERVE_INTERVAL_MS, SAMPLE_RATE};
use submixr_virt::uac1::Device;
use submixr_virt::usbip::SharedDevice;

use crate::audio_engine::{
    explain_audio_error, format_is_directly_convertible, is_target_endpoint, BranchState,
    DELAY_LIMIT_MS,
};

/// 单次 Puller 周期最大读取字节（48kHz / 2ch / 16bit × 20ms = 3840 字节）。
const MAX_PULL_BYTES: usize = 3_840;
/// 48kHz / 2ch / 16bit 每帧字节数。
const PCM_FRAME_BYTES: usize = 4;
/// Puller 空闲休眠时间（无任何活跃多路输出时几乎零占用）。
const PULLER_IDLE_SLEEP: Duration = Duration::from_millis(60);
/// Puller 有活动矩阵时的轮询间隔（2ms）。
const PULLER_ACTIVE_SLEEP: Duration = Duration::from_millis(2);
/// 监控线程（PI 漂移闭环）节奏（200ms）。
const MONITOR_TICK: Duration = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);
const MONITOR_SLICE: Duration = Duration::from_millis(20);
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

/// 单条 `(cable_idx, endpoint_id)` 馈送的延迟缓冲线（48kHz / 立体声 i16）。
pub(crate) struct FeedDelayLine {
    delay_ms: i32,
    /// 正延迟环形队列（保存交错后的左右声道 i16 样本）。
    fifo: VecDeque<i16>,
    delay_samples: usize,
    /// 负延迟开流跳过的剩余样本数。
    skip_samples: usize,
}

impl FeedDelayLine {
    fn new(delay_ms: i32) -> Self {
        let clamped = delay_ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        let delay_samples = if clamped > 0 {
            (SAMPLE_RATE as usize / 1000) * (clamped as usize) * 2
        } else {
            0
        };
        let skip_samples = if clamped < 0 {
            (SAMPLE_RATE as usize / 1000) * ((-clamped) as usize) * 2
        } else {
            0
        };
        let mut fifo = VecDeque::with_capacity(delay_samples + 1024);
        if delay_samples > 0 {
            fifo.resize(delay_samples, 0);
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

    /// 处理一段连续样本并按 `gain` 累加进浮点混音缓冲 `accum`。
    fn accumulate(&mut self, src_i16: &[i16], gain: f32, accum: &mut [f32]) {
        if src_i16.is_empty() || gain <= 0.0001 {
            return;
        }
        let n = src_i16.len().min(accum.len());
        if self.delay_ms > 0 && self.delay_samples > 0 {
            for i in 0..n {
                self.fifo.push_back(src_i16[i]);
                let delayed = self.fifo.pop_front().unwrap_or(0);
                accum[i] += delayed as f32 * gain;
            }
        } else if self.skip_samples > 0 {
            let skip = self.skip_samples.min(n);
            self.skip_samples -= skip;
            for i in skip..n {
                accum[i - skip] += src_i16[i] as f32 * gain;
            }
        } else {
            for i in 0..n {
                accum[i] += src_i16[i] as f32 * gain;
            }
        }
    }
}

/// 纯函数：将多条虚拟线缆的 48kHz/2ch i16 字节混音为目标物理端点的 i16 字节。
pub(crate) fn mix_cable_feeds(
    cable_pcm: &HashMap<usize, Vec<i16>>,
    feeds: &[MatrixFeed],
    delays: &mut HashMap<(usize, String), FeedDelayLine>,
    endpoint_id: &str,
    out_bytes: &mut Vec<u8>,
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
        out_bytes.clear();
        return 0;
    }

    let mut accum = vec![0.0f32; max_samples];
    for f in feeds {
        let Some(src) = cable_pcm.get(&f.cable_idx) else {
            continue;
        };
        let key = (f.cable_idx, endpoint_id.to_string());
        let line = delays
            .entry(key)
            .or_insert_with(|| FeedDelayLine::new(f.delay_ms));
        line.set_delay_ms(f.delay_ms);
        line.accumulate(src, f.gain.clamp(0.0, 1.0), &mut accum);
    }

    out_bytes.clear();
    out_bytes.reserve(max_samples * 2);
    for sample in accum {
        let clamped = sample.round().clamp(-32_768.0, 32_767.0) as i16;
        out_bytes.extend_from_slice(&clamped.to_le_bytes());
    }
    max_samples
}

/// 给单物理设备 `FanoutEngine` 喂数的非实时管道。
struct PhysPipeSource {
    queue: Arc<Mutex<VecDeque<u8>>>,
    active: Arc<AtomicBool>,
    format: AudioFormat,
}

impl SourceBuffer for PhysPipeSource {
    fn read(&mut self, out: &mut [u8]) -> usize {
        let max_want = (out.len() / PCM_FRAME_BYTES) * PCM_FRAME_BYTES;
        if max_want == 0 {
            return 0;
        }
        let mut q = match self.queue.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let avail = (q.len() / PCM_FRAME_BYTES) * PCM_FRAME_BYTES;
        let take = avail.min(max_want);
        for dst in out[..take].iter_mut() {
            *dst = q.pop_front().unwrap_or(0);
        }
        take
    }

    fn buffered(&self) -> usize {
        match self.queue.lock() {
            Ok(g) => g.len(),
            Err(p) => p.into_inner().len(),
        }
    }

    fn format(&self) -> AudioFormat {
        self.format
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }
}

/// 单个物理输出端点的常驻渲染句柄。
struct PhysOutRuntime {
    endpoint_id: String,
    label: String,
    format: AudioFormat,
    queue: Arc<Mutex<VecDeque<u8>>>,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<BranchState>>,
    first_fill: Arc<AtomicBool>,
    attempts: Arc<AtomicU32>,
    fanout: Option<FanoutEngine>,
    render_handle: Option<JoinHandle<()>>,
    drift: DriftCompensator,
    feed_count: usize,
}

impl PhysOutRuntime {
    fn start(
        endpoint_id: String,
        label: String,
        format: AudioFormat,
        buffer_ms: u32,
        feed_count: usize,
    ) -> Result<Self, String> {
        let source_fmt = AudioFormat::cd_quality();
        let queue = Arc::new(Mutex::new(VecDeque::with_capacity(
            source_fmt.bytes_for_ms(buffer_ms.max(80)),
        )));
        let active = Arc::new(AtomicBool::new(true));

        let pipe = PhysPipeSource {
            queue: Arc::clone(&queue),
            active: Arc::clone(&active),
            format: source_fmt,
        };
        let spec = TargetSpec::new(label.clone(), format)
            .with_capacity(format.bytes_for_ms(buffer_ms.clamp(60, 400)));
        let mut fanout = FanoutEngine::new(pipe, vec![spec])
            .map_err(|e| format!("初始化物理输出 {label} 失败：{e}"))?;
        fanout
            .start()
            .map_err(|e| format!("启动物理输出 {label} 引擎失败：{e}"))?;

        let consumer = fanout
            .branches_mut()
            .get_mut(0)
            .and_then(|b| b.take_consumer())
            .ok_or_else(|| format!("无法获取 {label} 音频消费者"))?;
        let counters = fanout
            .branches()
            .get(0)
            .map(|b| b.counters())
            .ok_or_else(|| format!("缺少 {label} 分支计数器"))?;
        counters.set_running(true);

        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(BranchState::Starting));
        let first_fill = Arc::new(AtomicBool::new(false));
        let attempts = Arc::new(AtomicU32::new(0));

        let stop_t = Arc::clone(&stop);
        let state_t = Arc::clone(&state);
        let first_fill_t = Arc::clone(&first_fill);
        let attempts_t = Arc::clone(&attempts);
        let ctr_t = Arc::clone(&counters);
        let ep_id_t = endpoint_id.clone();
        let label_t = label.clone();
        let frame_bytes = format.frame_bytes().max(1);

        let handle = std::thread::Builder::new()
            .name(format!("submixr-mx-{}", label.chars().take(12).collect::<String>()))
            .spawn(move || {
                let mut consumer = consumer;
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
                    let ctr = Arc::clone(&ctr_t);
                    let res = run_render_thread(
                        &ep_id_t,
                        format,
                        Arc::clone(&stop_t),
                        disconnected,
                        |out: &mut [u8]| {
                            let max_bytes = (out.len() / frame_bytes) * frame_bytes;
                            if max_bytes == 0 {
                                return 0;
                            }
                            ff.store(true, Ordering::Release);
                            let avail = consumer.slots();
                            let want_bytes =
                                (max_bytes.min(avail) / frame_bytes) * frame_bytes;
                            let mut got = 0usize;
                            while got < want_bytes {
                                match consumer.pop() {
                                    Ok(v) => {
                                        out[got] = v;
                                        got += 1;
                                    }
                                    Err(_) => break,
                                }
                            }
                            if got > 0 {
                                ctr.report_consumed(got);
                            }
                            if got < max_bytes {
                                ctr.report_underflow();
                            }
                            got
                        },
                    );

                    match res {
                        Ok(()) => {
                            counters.set_running(false);
                            if stop_t.load(Ordering::Acquire) {
                                crate::debug_log::debug("matrix", format!("物理输出「{label_t}」按指令停止"));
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
                                format!("物理输出「{label_t}」启动/运行异常：{last_reason}"),
                            );
                        }
                    }
                }

                counters.set_running(false);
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
            format,
            queue,
            active,
            stop,
            state,
            first_fill,
            attempts,
            fanout: Some(fanout),
            render_handle: Some(handle),
            drift: DriftCompensator::new(1),
            feed_count,
        })
    }

    fn stop(&mut self) {
        self.active.store(false, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Some(mut f) = self.fanout.take() {
            f.stop();
        }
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
                buffer_ms: buffer_ms.clamp(60, 400),
                plan: MatrixPlan::new(),
                outputs: BTreeMap::new(),
            })),
            stop: Arc::new(AtomicBool::new(false)),
            wake: Arc::new((Mutex::new(()), Condvar::new())),
            puller: Mutex::new(None),
            monitor: Mutex::new(None),
        }
    }

    /// 绑定虚拟设备注册表并启动后台 Puller 与 PI 监控线程（幂等）。
    pub fn start_with_registry(&self, registry: Arc<DeviceRegistry>, buffer_ms: u32) {
        {
            let mut g = self.lock_inner();
            g.registry = Some(registry);
            g.buffer_ms = buffer_ms.clamp(60, 400);
        }
        self.stop.store(false, Ordering::Release);
        self.ensure_threads();
    }

    /// 运行期更新目标缓冲延迟（对后续新建或重连通道立即生效，并调整现存队列上限）。
    pub fn set_buffer_ms(&self, buffer_ms: u32) {
        let mut g = self.lock_inner();
        g.buffer_ms = buffer_ms.clamp(60, 400);
    }

    /// 当前目标缓冲时长（ms）。
    #[must_use]
    pub fn buffer_ms(&self) -> u32 {
        self.lock_inner().buffer_ms
    }

    /// 增量应用矩阵计划：仅增删变化或重连的物理设备，健康设备不断音！
    pub fn apply_plan(&self, plan: MatrixPlan, endpoints: &[EndpointInfo]) {
        // 先在无锁状态下整理好需要启动的新物理设备规格，降低持锁时长
        let buffer_ms;
        let to_stop: Vec<PhysOutRuntime>;
        let to_start: Vec<(String, String, AudioFormat, usize)>;

        {
            let mut g = self.lock_inner();
            buffer_ms = g.buffer_ms;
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
            to_stop = removed;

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
            let mut to_stop_full = to_stop;
            for id in retry_ids {
                if let Some(rt) = g.outputs.remove(&id) {
                    to_stop_full.push(rt);
                }
            }

            let mut need_start = Vec::new();
            for (ep_id, feeds) in &plan {
                if g.outputs.contains_key(ep_id) {
                    continue;
                }
                if let Some(ep) = endpoints.iter().find(|e| &e.device.endpoint_id == ep_id) {
                    if is_target_endpoint(ep.name()) && format_is_directly_convertible(ep.mix_format) {
                        need_start.push((
                            ep_id.clone(),
                            ep.device.friendly_name.clone(),
                            ep.mix_format,
                            feeds.len(),
                        ));
                    }
                }
            }
            to_start = need_start;

            // 先释放多余线程
            drop(g);
            for mut rt in to_stop_full {
                rt.stop();
            }
        }

        // 逐个启动新增物理设备渲染线程（此时未持有全局锁）
        let mut started = Vec::with_capacity(to_start.len());
        for (ep_id, label, fmt, feed_count) in to_start {
            match PhysOutRuntime::start(ep_id.clone(), label.clone(), fmt, buffer_ms, feed_count) {
                Ok(rt) => {
                    crate::debug_log::info(
                        "matrix",
                        format!("已启动物理混音输出「{label}」（{feed_count} 路虚拟输入，缓冲 {buffer_ms}ms）"),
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
    }

    /// 快照当前矩阵引擎状态。
    #[must_use]
    pub fn status(&self, cable_limit: usize, active_cables: usize) -> MatrixStatusDto {
        let g = self.lock_inner();
        let running = g.registry.is_some();
        let total_cables = g
            .registry
            .as_ref()
            .map(|r| r.len())
            .unwrap_or(cable_limit);

        let outputs = g
            .outputs
            .values()
            .map(|rt| {
                let st = read_branch_state(&rt.state);
                let fan_stat = rt
                    .fanout
                    .as_ref()
                    .and_then(|f| f.stats().branches.first().copied());
                let bytes_per_ms = rt.format.bytes_for_ms(1).max(1);
                MatrixPhysicalOutDto {
                    endpoint_id: rt.endpoint_id.clone(),
                    label: rt.label.clone(),
                    state: st.as_str().to_string(),
                    error: st.reason().map(str::to_string),
                    feed_count: rt.feed_count,
                    fill_ratio: fan_stat.map(|s| s.fill_ratio).unwrap_or(0.0),
                    buffer_latency_ms: fan_stat.map(|s| s.latency_ms(bytes_per_ms)).unwrap_or(0.0),
                    underflows: fan_stat.map(|s| s.underflows).unwrap_or(0),
                    overflows: fan_stat.map(|s| s.overflows).unwrap_or(0),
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

    fn ensure_threads(&self) {
        if let Ok(mut p) = self.puller.lock() {
            if p.is_none() {
                let inner = Arc::clone(&self.inner);
                let stop = Arc::clone(&self.stop);
                *p = std::thread::Builder::new()
                    .name("submixr-matrix-puller".into())
                    .spawn(move || run_puller_loop(inner, stop))
                    .ok();
            }
        }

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

/// N×M 矩阵非实时拉流混音主循环。
fn run_puller_loop(inner: Arc<Mutex<MatrixInner>>, stop: Arc<AtomicBool>) {
    let mut read_scratch = vec![0u8; MAX_PULL_BYTES];
    let mut delays: HashMap<(usize, String), FeedDelayLine> = HashMap::new();
    let mut mix_bytes: Vec<u8> = Vec::with_capacity(MAX_PULL_BYTES);
    let mut cable_pcm: HashMap<usize, Vec<i16>> = HashMap::new();

    while !stop.load(Ordering::Acquire) {
        // 1. 极简加锁拍下计划与目标队列句柄快照
        let (registry_opt, plan_snap, targets_snap, max_queue_bytes) = {
            let g = match inner.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let targets: Vec<(String, Arc<Mutex<VecDeque<u8>>>)> = g
                .outputs
                .iter()
                .map(|(id, rt)| (id.clone(), Arc::clone(&rt.queue)))
                .collect();
            let cap_bytes = AudioFormat::cd_quality().bytes_for_ms(g.buffer_ms.max(80));
            (g.registry.clone(), g.plan.clone(), targets, cap_bytes)
        };

        let Some(registry) = registry_opt else {
            std::thread::sleep(PULLER_IDLE_SLEEP);
            continue;
        };
        if plan_snap.is_empty() || targets_snap.is_empty() {
            delays.clear();
            std::thread::sleep(PULLER_IDLE_SLEEP);
            continue;
        }

        // 2. 收集全部被引用的虚拟线缆索引并各读一次（一次读取可分发到多台物理设备）
        let mut active_cables = HashSet::new();
        for feeds in plan_snap.values() {
            for f in feeds {
                active_cables.insert(f.cable_idx);
            }
        }

        let mut want_chunk = 0usize;
        for &c_idx in &active_cables {
            if let Some(dev) = registry.device(c_idx) {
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
            let Some(dev) = registry.device(c_idx) else {
                continue;
            };
            let got = lock_device_read(&dev, &mut read_scratch[..want_chunk]);
            let aligned = got - (got % PCM_FRAME_BYTES);
            if aligned == 0 {
                continue;
            }
            let mut samples = Vec::with_capacity(aligned / 2);
            for pair in read_scratch[..aligned].chunks_exact(2) {
                samples.push(i16::from_le_bytes([pair[0], pair[1]]));
            }
            cable_pcm.insert(c_idx, samples);
        }

        if cable_pcm.is_empty() {
            std::thread::sleep(PULLER_ACTIVE_SLEEP);
            continue;
        }

        // 清理已移除的 (cable_idx, endpoint_id) 延迟缓冲
        delays.retain(|(c_idx, ep_id), _| {
            plan_snap
                .get(ep_id)
                .map(|feeds| feeds.iter().any(|f| f.cable_idx == *c_idx))
                .unwrap_or(false)
        });

        // 3. 为每台物理输出混音并投递进管道队列
        for (ep_id, queue_arc) in &targets_snap {
            let Some(feeds) = plan_snap.get(ep_id) else {
                continue;
            };
            let n = mix_cable_feeds(&cable_pcm, feeds, &mut delays, ep_id, &mut mix_bytes);
            if n == 0 || mix_bytes.is_empty() {
                continue;
            }
            if let Ok(mut q) = queue_arc.lock() {
                while q.len() + mix_bytes.len() > max_queue_bytes && q.len() >= PCM_FRAME_BYTES {
                    let drop_bytes = (q.len() + mix_bytes.len() - max_queue_bytes)
                        .min(q.len());
                    let aligned_drop = (drop_bytes / PCM_FRAME_BYTES) * PCM_FRAME_BYTES;
                    if aligned_drop == 0 {
                        break;
                    }
                    q.drain(..aligned_drop);
                }
                q.extend(mix_bytes.iter().copied());
            }
        }

        std::thread::sleep(Duration::from_millis(1));
    }
}

/// 200ms 状态提升与 PI 漂移闭环监控。
fn run_monitor_loop(
    inner: Arc<Mutex<MatrixInner>>,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<()>, Condvar)>,
) {
    let mut last_tick = Instant::now();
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

        let mut g = match inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        for rt in g.outputs.values_mut() {
            if rt.first_fill.load(Ordering::Acquire)
                && matches!(read_branch_state(&rt.state), BranchState::Starting)
            {
                set_branch_state(&rt.state, BranchState::Running);
            }
            let default_fill = rt.drift.limits().target_fill;
            if let Some(fanout) = rt.fanout.as_mut() {
                let fill = fanout
                    .stats()
                    .branches
                    .first()
                    .map(|b| b.fill_ratio)
                    .unwrap_or(default_fill);
                rt.drift.observe(0, fill);
                let ratio = rt.drift.target_ratio(0);
                let _ = fanout.set_branch_ratio(0, ratio);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_multiple_cables_with_independent_gains_without_overflow() {
        let mut cable_pcm = HashMap::new();
        // 线缆 0：满正幅值与适中正值
        cable_pcm.insert(0, vec![10_000i16, -10_000, 30_000, -30_000]);
        // 线缆 1：独立音频
        cable_pcm.insert(1, vec![10_000i16, 4_000, 20_000, -20_000]);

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
        let samples = mix_cable_feeds(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
        assert_eq!(samples, 4);
        assert_eq!(out.len(), 8);

        let decoded: Vec<i16> = out
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        // 第 0 样本：10000*0.5 + 10000*1.0 = 15000
        assert!((decoded[0] - 15_000).abs() <= 1);
        // 第 1 样本：-10000*0.5 + 4000*1.0 = -1000
        assert!((decoded[1] + 1_000).abs() <= 1);
        // 第 2 样本：30000*0.5 + 20000 = 35000 -> 饱和钳位至 32767（绝不回绕爆音）
        assert_eq!(decoded[2], 32_767);
        // 第 3 样本：-30000*0.5 - 20000 = -35000 -> 饱和钳位至 -32768
        assert_eq!(decoded[3], -32_768);
    }

    #[test]
    fn delay_line_pads_initial_zeros_then_outputs_original_signal() {
        let mut cable_pcm = HashMap::new();
        // 480 samples = 5ms @ 48kHz stereo
        let input: Vec<i16> = (1..=480).map(|i| (i * 10) as i16).collect();
        cable_pcm.insert(0, input.clone());

        let feeds = vec![MatrixFeed {
            cable_idx: 0,
            gain: 1.0,
            delay_ms: 5, // 5ms * 48 * 2 = 480 samples 延迟
        }];
        let mut delays = HashMap::new();
        let mut out = Vec::new();

        // 第 1 块：应全为前置延迟 0
        mix_cable_feeds(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
        let s1: Vec<i16> = out
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert!(s1.iter().all(|&v| v == 0));

        // 第 2 块（推入下一块零或新数据）：应吐出第 1 块的原始序列
        cable_pcm.insert(0, vec![0i16; 480]);
        mix_cable_feeds(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
        let s2: Vec<i16> = out
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(s2, input);
    }
}
