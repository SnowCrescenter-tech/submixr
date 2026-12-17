//! 会话线程 Actor 循环、系统音频会话创建通知桥接与跨线程快照发布。

use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

use super::dto::{MeterSample, SessionCmd, SessionHandle, SessionSnapshot, METER_TICK_MS};
use super::manager::SessionManager;

/// 启动会话线程并返回可跨线程克隆的控制句柄。
pub fn spawn() -> SessionHandle {
    let (tx, rx) = channel::<SessionCmd>();
    let snap = Arc::new(Mutex::new(SessionSnapshot::default()));
    let change_seq = Arc::new(AtomicU64::new(0));

    let handle = SessionHandle {
        tx: tx.clone(),
        snap: Arc::clone(&snap),
        change_seq: Arc::clone(&change_seq),
        watcher_wake: Arc::default(),
    };

    let notify_handle = handle.clone();
    std::thread::Builder::new()
        .name("submixr-session".into())
        .spawn(move || {
            session_thread(rx, snap, notify_handle);
        })
        .expect("无法启动会话线程");

    handle
}

fn spawn_session_notifier_bridge(handle: SessionHandle) {
    std::thread::Builder::new()
        .name("submixr-session-notify".into())
        .spawn(move || {
            let Ok(reg) = crate::rules::register_notifications() else {
                return;
            };
            while let Ok(ev) = reg.rx.recv() {
                // 仅关注新会话建立或退出，避免频繁冗余扫描；250ms 合并防抖窗口
                if !matches!(
                    ev,
                    crate::rules::SessionEvent::Created { .. }
                        | crate::rules::SessionEvent::Expired { .. }
                ) {
                    continue;
                }
                handle.request_debounced_refresh();
            }
        })
        .ok();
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
    handle: SessionHandle,
) {
    let mut mgr = SessionManager::new();

    let mut last_sig: Option<u64> = None;
    publish(&snap, &mgr, &handle, &mut last_sig);
    spawn_session_notifier_bridge(handle.clone());

    let mut last_auto = Instant::now();
    let mut pending_refresh = false;
    let mut fast_poll = false;
    let mut next_meter = Instant::now();
    let mut scratch = MeterSample::default();
    const TICK: Duration = Duration::from_millis(METER_TICK_MS);

    loop {
        // 按截止时间调度，连续拖动音量也不能无限推迟电平采样或合并窗口末尾的刷新。
        let refresh_at = refresh_deadline(last_auto, pending_refresh, fast_poll);
        let now = Instant::now();
        let deadline = refresh_at
            .into_iter()
            .chain(fast_poll.then_some(next_meter))
            .min();
        let cmd = if refresh_at.is_some_and(|at| now >= at) {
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
            SessionCmd::Refresh | SessionCmd::RefreshSync(_) => {
                mgr.refresh();
                publish(&snap, &mgr, &handle, &mut last_sig);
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
                output_id,
                input_id,
            } => {
                if mgr.focus_output_id != output_id || mgr.focus_input_id != input_id {
                    mgr.focus_output_id = output_id;
                    mgr.focus_input_id = input_id;
                    mgr.refresh_endpoint_meters();
                    lock_unpoison(&snap).meter_error = mgr.meter_error.clone();
                    publish_meters(&snap, &mut mgr, &mut scratch);
                    next_meter = Instant::now() + TICK;
                }
            }
            SessionCmd::SetBlacklist(set) => {
                mgr.set_blacklist(set);
                publish(&snap, &mgr, &handle, &mut last_sig);
            }
            SessionCmd::SetVolume { hash, volume } => {
                mgr.set_volume(hash, volume);
                publish(&snap, &mgr, &handle, &mut last_sig);
            }
            SessionCmd::SetMute { hash, mute } => {
                mgr.set_mute(hash, mute);
                publish(&snap, &mgr, &handle, &mut last_sig);
            }
            SessionCmd::SetFastPoll { fast } => {
                if fast && !fast_poll {
                    mgr.refresh();
                    publish(&snap, &mgr, &handle, &mut last_sig);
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
    handle: &SessionHandle,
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
        handle.notify_apps_changed();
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
    std::mem::swap(&mut lock_unpoison(snap).meters, scratch);
}
