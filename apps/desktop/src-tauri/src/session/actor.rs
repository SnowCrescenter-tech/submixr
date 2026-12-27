//! 会话线程 Actor 循环、系统音频会话通知调度与跨线程快照发布。

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

use super::dto::{
    MeterSample, SessionChanges, SessionCmd, SessionHandle, SessionSender, SessionSnapshot,
    METER_TICK_MS,
};
use super::manager::{SessionManager, RAMP_INTERVAL};

/// 启动会话线程并返回可跨线程克隆的控制句柄。
pub fn spawn() -> SessionHandle {
    let (tx, rx) = channel::<SessionCmd>();
    let snap = Arc::new(Mutex::new(SessionSnapshot::default()));
    let changes = Arc::new(SessionChanges::default());

    let handle = SessionHandle {
        tx: Arc::new(SessionSender::new(tx.clone())),
        snap: Arc::clone(&snap),
        changes: Arc::clone(&changes),
    };

    std::thread::Builder::new()
        .name("submixr-session".into())
        .spawn(move || {
            session_thread(rx, snap, changes, tx);
        })
        .expect("无法启动会话线程");

    handle
}

/// 托盘隐藏时只为已收到的会话事件安排一次补刷，空闲时无限期等待。
pub(super) fn refresh_deadline(
    last_refresh: Instant,
    pending: bool,
    visible: bool,
) -> Option<Instant> {
    if pending {
        Some(last_refresh + Duration::from_millis(250))
    } else if visible {
        Some(last_refresh + Duration::from_secs(8))
    } else {
        None
    }
}

fn session_thread(
    rx: Receiver<SessionCmd>,
    snap: Arc<Mutex<SessionSnapshot>>,
    changes: Arc<SessionChanges>,
    notify_tx: Sender<SessionCmd>,
) {
    let mut mgr = SessionManager::new_with_notifications(Some(notify_tx));

    let mut last_sig: Option<u64> = None;
    publish(&snap, &mgr, &changes, &mut last_sig);

    let mut last_auto = Instant::now();
    let mut pending_refresh = false;
    let mut fast_poll = false;
    let mut next_meter = Instant::now();
    let mut scratch = MeterSample::default();
    let mut ramps = Vec::new();
    let mut replies = std::collections::HashMap::<u32, Sender<bool>>::new();
    let mut next_step = Instant::now();
    let mut step = 0;
    const TICK: Duration = Duration::from_millis(METER_TICK_MS);

    loop {
        // 按截止时间调度，连续拖动音量也不能无限推迟电平采样或合并窗口末尾的刷新。
        let refresh_at = refresh_deadline(last_auto, pending_refresh, fast_poll)
            .into_iter()
            .chain(mgr.next_session_deadline)
            .min();
        let now = Instant::now();
        let deadline = refresh_at
            .into_iter()
            .chain(fast_poll.then_some(next_meter))
            .min();
        // 斜坡只占一个共享时间窗。窗口内按时采样，其他命令保留在队列中继续合并，
        // 避免刷新替换正在写入的 COM 接口，或让后发的静音抢在最终音量之前。
        let cmd = if !ramps.is_empty() {
            if now >= next_step {
                if mgr.advance_ramps(&mut ramps, step) {
                    publish(&snap, &mgr, &changes, &mut last_sig);
                    // 完成整段斜坡并发布读回快照后，另一窗口才可同步这次操作。
                    for (hash, reply) in replies.drain() {
                        let _ = reply.send(mgr.write_succeeded(hash));
                    }
                    step = 0;
                } else {
                    step += 1;
                    next_step += RAMP_INTERVAL;
                }
                continue;
            }
            if !fast_poll || now < next_meter {
                let wake = if fast_poll {
                    next_meter.min(next_step)
                } else {
                    next_step
                };
                std::thread::sleep(wake.saturating_duration_since(now));
                continue;
            }
            SessionCmd::MeterTick
        } else if refresh_at.is_some_and(|at| now >= at) {
            SessionCmd::Refresh
        } else if fast_poll && now >= next_meter {
            SessionCmd::MeterTick
        } else if let Some(at) = deadline {
            match rx.recv_timeout(at.saturating_duration_since(now)) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            // 隐藏且无待处理事件时不设超时。
            match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            }
        };

        match cmd {
            SessionCmd::Shutdown => break,
            SessionCmd::SetBluetoothSource(source) => {
                if mgr.set_bluetooth_source(source) {
                    publish(&snap, &mgr, &changes, &mut last_sig);
                }
            }
            SessionCmd::Refresh | SessionCmd::RefreshSync(_) => {
                mgr.refresh();
                publish(&snap, &mgr, &changes, &mut last_sig);
                last_auto = Instant::now();
                pending_refresh = false;
                if let SessionCmd::RefreshSync(reply) = cmd {
                    let _ = reply.send(());
                }
            }
            SessionCmd::DebouncedRefresh => pending_refresh = true,
            SessionCmd::MeterTick => {
                publish_meters(&snap, &mut mgr, &mut scratch);
                next_meter = Instant::now() + TICK;
            }
            SessionCmd::SetMeterFocus {
                window,
                output_id,
                input_id,
            } => {
                if mgr.change_meter_focus(window, output_id, input_id) {
                    mgr.refresh_endpoint_meters();
                    lock_unpoison(&snap).meter_error = mgr.meter_error.clone();
                    publish_meters(&snap, &mut mgr, &mut scratch);
                    next_meter = Instant::now() + TICK;
                }
            }
            SessionCmd::SetBlacklist(set) => {
                mgr.set_blacklist(set);
                publish(&snap, &mgr, &changes, &mut last_sig);
            }
            SessionCmd::SetVolumes(batch) => {
                let batch = std::mem::take(&mut *lock_unpoison(&batch));
                mgr.prepare_volumes(&batch.targets, &mut ramps);
                if !ramps.is_empty() {
                    replies = batch.replies;
                }
                next_step = Instant::now();
            }
            SessionCmd::SetMute { hash, mute, reply } => {
                mgr.prepare_mute(hash, mute, &mut ramps);
                if let Some(tx) = reply {
                    if !ramps.is_empty() {
                        replies.insert(hash, tx);
                    }
                }
                next_step = Instant::now();
            }
            SessionCmd::SetFastPoll { fast } => {
                if fast && !fast_poll {
                    mgr.refresh();
                    publish(&snap, &mgr, &changes, &mut last_sig);
                    last_auto = Instant::now();
                    pending_refresh = false;
                    next_meter = last_auto;
                }
                fast_poll = fast;
            }
        }
    }

    drop(mgr);
}

fn publish(
    snap: &Arc<Mutex<SessionSnapshot>>,
    mgr: &SessionManager,
    changes: &SessionChanges,
    last_sig: &mut Option<u64>,
) {
    let apps = mgr.apps();
    let sig = mgr.apps_signature();
    {
        let mut s = lock_unpoison(snap);
        s.replace_apps(apps);
        s.ok = mgr.refresh_error.is_none();
        s.error.clone_from(&mgr.refresh_error);
        s.meter_error.clone_from(&mgr.meter_error);
        if s.ok {
            s.last_refresh_ms = now_ms();
            s.last_refresh_us = mgr.last_refresh_us;
        }
    }
    if mgr.refresh_error.is_none() && *last_sig != Some(sig) {
        *last_sig = Some(sig);
        changes.notify();
    }
}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn publish_meters(
    snap: &Arc<Mutex<SessionSnapshot>>,
    mgr: &mut SessionManager,
    scratch: &mut MeterSample,
) {
    // 双缓冲交替复用，避免采样期间持有跨线程快照锁。
    mgr.sample_meters(scratch);
    scratch.sampled_at = Some(Instant::now());
    std::mem::swap(&mut lock_unpoison(snap).meters, scratch);
}
