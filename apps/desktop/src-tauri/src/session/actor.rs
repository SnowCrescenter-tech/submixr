//! 会话线程 Actor 循环、系统音频会话通知调度与跨线程快照发布。

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

use super::dto::{
    MeterDemand, MeterSample, SessionChanges, SessionCmd, SessionHandle, SessionSender,
    SessionSnapshot, METER_TICK_MS,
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
    let mut visible = false;
    let mut last_meter = None;
    let mut last_demand = MeterDemand::default();
    let mut scratch = MeterSample::default();
    let mut ramps = Vec::new();
    let mut replies = std::collections::HashMap::<u32, Sender<bool>>::new();
    let mut next_step = Instant::now();
    let mut step = 0;

    loop {
        // 会话拓扑同步独立于电平，设置页仍要处理设备变化与定期复核。
        let refresh_at = refresh_deadline(last_auto, pending_refresh, visible)
            .into_iter()
            .chain(mgr.next_session_deadline)
            .min();
        let now = Instant::now();
        // 调音斜坡期间保留命令顺序，避免刷新替换正在写入的 COM 接口。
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
            std::thread::sleep(next_step.saturating_duration_since(now));
            continue;
        } else if refresh_at.is_some_and(|at| now >= at) {
            SessionCmd::Refresh
        } else if let Some(at) = refresh_at {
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
                // 命令行诊断不依赖界面是否可见。
                last_demand = MeterDemand::ALL;
                last_meter = Some(publish_meters(&snap, &mut mgr, &mut scratch, last_demand));
            }
            SessionCmd::ReadMeters {
                requested,
                fresh,
                demand,
                reply,
            } => {
                if !visible || reply.is_closed() || requested.elapsed() >= METER_EXPIRY {
                    continue;
                }
                if (mgr.endpoint_meters_dirty && demand.endpoints())
                    || !last_demand.covers(demand)
                    || needs_sample(last_meter, requested, fresh)
                {
                    if last_meter.is_none_or(|at| at.elapsed() >= METER_EXPIRY) {
                        mgr.reset_meter_peaks();
                    }
                    last_demand = demand;
                    last_meter = Some(publish_meters(&snap, &mut mgr, &mut scratch, demand));
                }
                if let Some(at) = last_meter {
                    let _ = reply.try_send(at);
                }
            }
            SessionCmd::SetMeterFocus {
                window,
                output_id,
                input_id,
            } => {
                if mgr.change_meter_focus(window, output_id, input_id) {
                    // 新目标的包络已单独清理，切换一窗不能重置另一窗的平滑。
                    lock_unpoison(&snap).meters.sampled_at = None;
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
            SessionCmd::SetUiVisible(show) => {
                if show && !visible {
                    mgr.refresh();
                    publish(&snap, &mgr, &changes, &mut last_sig);
                    last_auto = Instant::now();
                    pending_refresh = false;
                }
                if !show {
                    last_meter = None;
                    lock_unpoison(&snap).meters.sampled_at = None;
                }
                visible = show;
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
        if mgr.endpoint_meters_dirty && s.meters.demand.endpoints() {
            s.meters.sampled_at = None;
        }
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

const METER_EXPIRY: Duration = Duration::from_millis(METER_TICK_MS * 3);

pub(super) fn needs_sample(last: Option<Instant>, requested: Instant, fresh: bool) -> bool {
    // 两窗共用周期，给前端定时器预留少量抖动。重开时只接受请求之后采到的帧。
    let interval = Duration::from_millis(METER_TICK_MS * 4 / 5);
    last.is_none_or(|at| requested > at && (fresh || requested.duration_since(at) >= interval))
}

#[test]
fn adjacent_polls_share_a_sample_but_resume_needs_a_new_one() {
    let start = Instant::now();
    let last = Some(start);
    assert!(needs_sample(None, start, false));
    assert!(!needs_sample(last, start, false));
    assert!(!needs_sample(
        last,
        start + Duration::from_millis(25),
        false
    ));
    assert!(needs_sample(last, start + Duration::from_millis(1), true));
    assert!(needs_sample(last, start + Duration::from_millis(49), false));
    // 同时排队的两窗，在第一个请求完成采样后可复用结果。
    assert!(!needs_sample(
        Some(start + Duration::from_millis(2)),
        start,
        true
    ));
}

fn publish_meters(
    snap: &Arc<Mutex<SessionSnapshot>>,
    mgr: &mut SessionManager,
    scratch: &mut MeterSample,
    demand: MeterDemand,
) -> Instant {
    let refresh_endpoints = mgr.endpoint_meters_dirty && demand.endpoints();
    if refresh_endpoints {
        mgr.refresh_endpoint_meters();
    }
    // 双缓冲交替复用，避免采样期间持有跨线程快照锁。
    mgr.sample_requested_meters(scratch, demand);
    let at = Instant::now();
    scratch.sampled_at = Some(at);
    let mut snapshot = lock_unpoison(snap);
    if refresh_endpoints {
        snapshot.meter_error.clone_from(&mgr.meter_error);
    }
    scratch.seq = snapshot.meters.seq.wrapping_add(1);
    std::mem::swap(&mut snapshot.meters, scratch);
    at
}
