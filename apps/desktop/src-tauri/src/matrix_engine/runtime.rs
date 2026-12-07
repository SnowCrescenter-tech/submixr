//! 单个物理输出端点的常驻 WASAPI 渲染线程与 Pre-roll 起播门限管理。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{run_render_thread_with_context, PhysicalEndpoint};
use submixr_audio::format::AudioFormat;
use submixr_audio::rtrb::{Consumer, RingBuffer};
use submixr_audio::SAMPLE_RATE;

use crate::audio_common::{explain_audio_error, BranchState};
use crate::runtime_util::{lock_unpoison, sleep_interruptible};

use super::dto::{
    cap_samples_for_ms, OutStats, PullerCmd, MONITOR_SLICE, RENDER_RETRY_DELAYS_MS, STEREO_CH,
    STREAM_FORMAT,
};

/// 将无锁 `Consumer<f32>` 中的立体声样本批量拷出到 `WASAPI` `f32` 渲染字节切片。
pub(crate) fn copy_f32_samples_to_wasapi_bytes(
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

pub(super) fn set_branch_state(slot: &Arc<Mutex<BranchState>>, next: BranchState) {
    *lock_unpoison(slot) = next;
}

pub(super) fn read_branch_state(slot: &Arc<Mutex<BranchState>>) -> BranchState {
    lock_unpoison(slot).clone()
}

/// 渲染填充步骤的状态机决策结果（纯逻辑可脱机单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RenderStepDecision {
    pub(crate) should_read_samples: usize,
    pub(crate) count_underflow: bool,
    pub(crate) reset_to_reprime: bool,
}

/// 决定当前 WASAPI 回调是否放行消费、是否计入真实硬件欠载、以及是否退回 Pre-roll。
///
/// 关键约束：
/// - 只要硬件缓冲 `padding_frames > 0`（设备内部仍有音频正在播放），`rtrb` 瞬时读空不算欠载也不复位 `primed`；
/// - 仅当 `padding_frames == 0`（硬件彻底见底）才记录欠载，且连续 `dry_streak >= 3`（约 30ms 真断供）才退回温和重攒态；
/// - 取出的样本少于 `max_samples` 属于正常供给波动，绝不误判为欠载。
#[must_use]
pub(crate) fn evaluate_render_step(
    primed: &mut bool,
    active_preroll: &mut usize,
    dry_streak: &mut u32,
    avail_samples: usize,
    max_samples: usize,
    padding_frames: u32,
    reprime_samples: usize,
) -> RenderStepDecision {
    if !*primed {
        if avail_samples < *active_preroll {
            return RenderStepDecision {
                should_read_samples: 0,
                count_underflow: false,
                reset_to_reprime: false,
            };
        }
        *primed = true;
        *dry_streak = 0;
    }

    let want = max_samples.min(avail_samples);
    if want > 0 {
        *dry_streak = 0;
        return RenderStepDecision {
            should_read_samples: want,
            count_underflow: false,
            reset_to_reprime: false,
        };
    }

    if padding_frames > 0 {
        return RenderStepDecision {
            should_read_samples: 0,
            count_underflow: false,
            reset_to_reprime: false,
        };
    }

    *dry_streak = dry_streak.saturating_add(1);
    let reset_to_reprime = *dry_streak >= 3;
    if reset_to_reprime {
        *primed = false;
        *active_preroll = reprime_samples;
        *dry_streak = 0;
    }
    RenderStepDecision {
        should_read_samples: 0,
        count_underflow: true,
        reset_to_reprime,
    }
}

/// 单个物理输出端点的常驻渲染句柄。
pub(super) struct PhysOutRuntime {
    pub(super) endpoint_id: String,
    pub(super) label: String,
    pub(super) native_format: AudioFormat,
    pub(super) state: Arc<Mutex<BranchState>>,
    pub(super) first_fill: Arc<AtomicBool>,
    pub(super) stats: Arc<OutStats>,
    pub(super) drift: DriftCompensator,
    pub(super) feed_count: usize,
    stop: Arc<AtomicBool>,
    stopped: bool,
    render_handle: Option<JoinHandle<()>>,
    cmd_tx: mpsc::Sender<PullerCmd>,
    failure_wake: Option<Arc<(Mutex<()>, Condvar)>>,
}

impl PhysOutRuntime {
    pub(super) fn start(
        endpoint_id: String,
        label: String,
        native_format: AudioFormat,
        buffer_ms: u32,
        feed_count: usize,
        cmd_tx: mpsc::Sender<PullerCmd>,
        failure_wake: Option<Arc<(Mutex<()>, Condvar)>>,
    ) -> Result<Self, String> {
        let clamped_ms = buffer_ms.clamp(80, 400);
        let cap_samples = cap_samples_for_ms(clamped_ms);
        let (producer, mut consumer) = RingBuffer::<f32>::new(cap_samples);
        let stats = Arc::new(OutStats::new(cap_samples));

        // 起播前先要求积累到 50% 水位（夹在 30ms..=70ms 之间），彻底避免冷启动 0% 贴底破音；
        // 断供恢复重攒采用更温和的 20ms（或半数预攒）门限，避免长时间等待引入连续卡顿。
        let preroll_frames =
            ((clamped_ms as usize / 2).clamp(30, 70)) * (SAMPLE_RATE as usize / 1000);
        let preroll_samples = (preroll_frames * STEREO_CH).min(cap_samples * 3 / 4);
        let reprime_samples =
            (preroll_samples / 2).max((SAMPLE_RATE as usize / 1000) * 20 * STEREO_CH);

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
        let failure_wake_t = failure_wake.clone();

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
                const RUNTIME_RECONNECT_DELAYS_MS: &[u64] = &[150, 500, 1_500];
                let mut primed = false;
                let mut active_preroll = preroll_samples;
                let mut dry_streak = 0u32;
                let mut last_reason = String::new();
                let mut runtime_reconnects = 0usize;

                'retry: for (attempt, delay) in RENDER_RETRY_DELAYS_MS.iter().enumerate() {
                    sleep_interruptible(&stop_t, Duration::from_millis(*delay), MONITOR_SLICE);
                    if stop_t.load(Ordering::Acquire) {
                        set_branch_state(&state_t, BranchState::Stopped);
                        return;
                    }
                    attempts_t.store(attempt as u32 + 1, Ordering::Release);

                    loop {
                        let disconnected = Arc::new(AtomicBool::new(false));
                        let ff = Arc::clone(&first_fill_t);
                        let st_ref = Arc::clone(&stats_t);
                        let label_diag = label_t.clone();

                        let res = run_render_thread_with_context(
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
                            |out: &mut [u8], ctx| {
                                let max_frames = out.len() / 8;
                                if max_frames == 0 {
                                    return 0;
                                }
                                let avail_samples = (consumer.slots() / STEREO_CH) * STEREO_CH;
                                let max_samples = max_frames * STEREO_CH;
                                let was_primed = primed;

                                let step = evaluate_render_step(
                                    &mut primed,
                                    &mut active_preroll,
                                    &mut dry_streak,
                                    avail_samples,
                                    max_samples,
                                    ctx.padding_frames,
                                    reprime_samples,
                                );

                                if !was_primed && primed {
                                    st_ref.primed.store(true, Ordering::Release);
                                    ff.store(true, Ordering::Release);
                                }

                                if step.should_read_samples == 0 {
                                    st_ref
                                        .fill_samples
                                        .store(avail_samples as u32, Ordering::Relaxed);
                                    if step.count_underflow {
                                        st_ref.underflows.fetch_add(1, Ordering::Relaxed);
                                    }
                                    if step.reset_to_reprime {
                                        st_ref.primed.store(false, Ordering::Release);
                                        st_ref.drift_reset_needed.store(true, Ordering::Release);
                                    }
                                    return 0;
                                }

                                let taken_samples = copy_f32_samples_to_wasapi_bytes(
                                    &mut consumer,
                                    out,
                                    step.should_read_samples,
                                );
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
                                    return;
                                }
                                // 切流或驱动重置触发瞬时 EndpointDisconnected：做有限次快速自愈重试，不立即判死
                                if let Some(&re_delay) =
                                    RUNTIME_RECONNECT_DELAYS_MS.get(runtime_reconnects)
                                {
                                    runtime_reconnects += 1;
                                    primed = false;
                                    active_preroll = reprime_samples;
                                    dry_streak = 0;
                                    stats_t.primed.store(false, Ordering::Release);
                                    stats_t.drift_reset_needed.store(true, Ordering::Release);
                                    crate::debug_log::warn(
                                        "matrix",
                                        format!(
                                            "物理输出「{label_t}」流瞬时中断，{}ms 后自动重连（第 {runtime_reconnects} 次）",
                                            re_delay
                                        ),
                                    );
                                    sleep_interruptible(
                                        &stop_t,
                                        Duration::from_millis(re_delay),
                                        MONITOR_SLICE,
                                    );
                                    if stop_t.load(Ordering::Acquire) {
                                        set_branch_state(&state_t, BranchState::Stopped);
                                        return;
                                    }
                                    continue;
                                }

                                let msg = format!("物理设备「{label_t}」已断开连接");
                                crate::debug_log::warn("matrix", &msg);
                                set_branch_state(
                                    &state_t,
                                    BranchState::Failed {
                                        reason: msg,
                                        attempts: attempts_t.load(Ordering::Relaxed),
                                    },
                                );
                                if let Some(w) = failure_wake_t.as_ref() {
                                    w.1.notify_all();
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
                                continue 'retry;
                            }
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
                if let Some(w) = failure_wake_t.as_ref() {
                    w.1.notify_all();
                }
            })
            .map_err(|e| format!("启动 {label} 渲染线程失败：{e}"))?;

        Ok(Self {
            endpoint_id,
            label,
            native_format,
            stop,
            stopped: false,
            state,
            first_fill,
            stats,
            render_handle: Some(handle),
            drift: DriftCompensator::new(1),
            feed_count,
            cmd_tx,
            failure_wake,
        })
    }

    pub(super) fn rebuild_with_buffer_ms(&mut self, buffer_ms: u32) -> Result<Self, String> {
        self.stop();
        Self::start(
            self.endpoint_id.clone(),
            self.label.clone(),
            self.native_format,
            buffer_ms,
            self.feed_count,
            self.cmd_tx.clone(),
            self.failure_wake.clone(),
        )
    }

    pub(super) fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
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
