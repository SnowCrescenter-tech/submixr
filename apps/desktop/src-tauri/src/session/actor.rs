//! 会话线程 Actor 循环、系统音频会话创建通知桥接与跨线程快照发布。

use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

use super::dto::{SessionCmd, SessionHandle, SessionSnapshot, METER_TICK_MS};
use super::manager::SessionManager;

/// 启动会话线程并返回可跨线程克隆的控制句柄。
pub fn spawn() -> SessionHandle {
    let (tx, rx) = channel::<SessionCmd>();
    let snap = Arc::new(Mutex::new(SessionSnapshot::default()));
    let change_seq = Arc::new(AtomicU64::new(0));
    let watcher_wake: Arc<Mutex<Option<Arc<(Mutex<()>, Condvar)>>>> = Arc::new(Mutex::new(None));

    let handle = SessionHandle {
        tx: tx.clone(),
        snap: Arc::clone(&snap),
        change_seq: Arc::clone(&change_seq),
        watcher_wake: Arc::clone(&watcher_wake),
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
            let mut last_sent: Option<Instant> = None;
            while let Ok(ev) = reg.rx.recv() {
                // 仅关注新会话建立或退出，避免频繁冗余扫描；250ms 合并防抖窗口
                if !matches!(
                    ev,
                    crate::rules::SessionEvent::Created { .. }
                        | crate::rules::SessionEvent::Expired { .. }
                ) {
                    continue;
                }
                let should_send = last_sent
                    .map(|t| t.elapsed() >= Duration::from_millis(250))
                    .unwrap_or(true);
                if should_send {
                    last_sent = Some(Instant::now());
                    handle.request_debounced_refresh();
                }
            }
        })
        .ok();
}

fn session_thread(
    rx: Receiver<SessionCmd>,
    snap: Arc<Mutex<SessionSnapshot>>,
    handle: SessionHandle,
) {
    let mut mgr = SessionManager::new();
    if let Err(e) = &mgr {
        eprintln!("[session] 初始化失败：{e}（控音不可用）");
        crate::debug_log::error("session", format!("WASAPI 会话监控初始化失败：{e}"));
    }

    let mut last_sig: Option<u64> = None;
    publish(&snap, &mgr, &handle, &mut last_sig);
    spawn_session_notifier_bridge(handle.clone());

    let mut last_auto = Instant::now();
    let mut last_debounced = Instant::now();
    let mut fast_poll = false;
    // 已有 IAudioSessionNotification 实时通知新会话与退出，可见期兜底全量校正放宽至 8s 降低 COM 枚举开销
    const AUTO_FAST: Duration = Duration::from_secs(8);

    loop {
        let cmd = if fast_poll {
            match rx.recv_timeout(Duration::from_millis(METER_TICK_MS)) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => {
                    publish_meters(&snap, &mut mgr);
                    if last_auto.elapsed() >= AUTO_FAST {
                        if let Ok(m) = mgr.as_mut() {
                            let _ = m.refresh();
                        }
                        publish(&snap, &mgr, &handle, &mut last_sig);
                        last_auto = Instant::now();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            // 隐藏到托盘且无音频窗口可见时真正 0 Hz 阻塞，彻底取消 1s/30s 定时全系统扫描
            match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            }
        };

        match cmd {
            SessionCmd::Refresh => {
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr, &handle, &mut last_sig);
                last_auto = Instant::now();
            }
            SessionCmd::RefreshSync(reply) => {
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr, &handle, &mut last_sig);
                last_auto = Instant::now();
                let _ = reply.send(());
            }
            SessionCmd::DebouncedRefresh => {
                if last_debounced.elapsed() >= Duration::from_millis(200) {
                    if let Ok(m) = mgr.as_mut() {
                        let _ = m.refresh();
                    }
                    publish(&snap, &mgr, &handle, &mut last_sig);
                    last_auto = Instant::now();
                    last_debounced = Instant::now();
                }
            }
            SessionCmd::MeterTick => {
                publish_meters(&snap, &mut mgr);
            }
            SessionCmd::SetMeterFocus {
                output_id,
                input_id,
            } => {
                let mut changed = false;
                if let Ok(m) = mgr.as_mut() {
                    if m.focus_output_id != output_id || m.focus_input_id != input_id {
                        m.focus_output_id = output_id;
                        m.focus_input_id = input_id;
                        m.refresh_endpoint_meters();
                        changed = true;
                    }
                }
                if changed {
                    publish_meters(&snap, &mut mgr);
                }
            }
            SessionCmd::SetBlacklist(set) => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_blacklist(set);
                }
                publish(&snap, &mgr, &handle, &mut last_sig);
            }
            SessionCmd::SetVolume { hash, volume } => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_volume(hash, volume);
                }
                publish(&snap, &mgr, &handle, &mut last_sig);
            }
            SessionCmd::SetMute { hash, mute } => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_mute(hash, mute);
                }
                publish(&snap, &mgr, &handle, &mut last_sig);
            }
            SessionCmd::SetFastPoll { fast } => {
                fast_poll = fast;
                if fast {
                    if let Ok(m) = mgr.as_mut() {
                        let _ = m.refresh();
                    }
                    publish(&snap, &mgr, &handle, &mut last_sig);
                    last_auto = Instant::now();
                }
            }
        }
    }

    drop(mgr);
}

fn publish(
    snap: &Arc<Mutex<SessionSnapshot>>,
    mgr: &Result<SessionManager, String>,
    handle: &SessionHandle,
    last_sig: &mut Option<u64>,
) {
    let sig_changed = {
        let mut s = lock_unpoison(snap);
        match mgr {
            Ok(m) => {
                s.apps = m.apps();
                s.ok = true;
                s.error = None;
                s.last_refresh_ms = now_ms();
                s.last_refresh_us = m.last_refresh_us;
                let sig = m.apps_signature();
                let changed = *last_sig != Some(sig);
                *last_sig = Some(sig);
                changed
            }
            Err(e) => {
                s.apps.clear();
                s.ok = false;
                s.error = Some(e.clone());
                false
            }
        }
    };
    if sig_changed {
        handle.notify_apps_changed();
    }
}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn publish_meters(snap: &Arc<Mutex<SessionSnapshot>>, mgr: &mut Result<SessionManager, String>) {
    let Ok(m) = mgr else { return };
    let sample = m.sample_meters();
    lock_unpoison(snap).meters = sample;
}
