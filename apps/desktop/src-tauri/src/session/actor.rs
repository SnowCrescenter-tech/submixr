//! 会话线程 Actor 循环与跨线程快照发布。

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::runtime_util::lock_unpoison;

use super::dto::{SessionCmd, SessionHandle, SessionSnapshot, METER_TICK_MS};
use super::manager::SessionManager;

/// 启动会话线程并返回可跨线程克隆的控制句柄。
pub fn spawn() -> SessionHandle {
    let (tx, rx) = channel::<SessionCmd>();
    let snap = Arc::new(Mutex::new(SessionSnapshot::default()));

    let snap_for_thread = snap.clone();
    std::thread::Builder::new()
        .name("submixr-session".into())
        .spawn(move || {
            session_thread(rx, snap_for_thread);
        })
        .expect("无法启动会话线程");

    SessionHandle { tx, snap }
}

fn session_thread(rx: Receiver<SessionCmd>, snap: Arc<Mutex<SessionSnapshot>>) {
    let mut mgr = SessionManager::new();
    if let Err(e) = &mgr {
        eprintln!("[session] 初始化失败：{e}（控音不可用）");
        crate::debug_log::error("session", format!("WASAPI 会话监控初始化失败：{e}"));
    }

    publish(&snap, &mgr);

    let mut last_auto = Instant::now();
    let mut fast_poll = false;
    const AUTO_SLOW: Duration = Duration::from_secs(30);
    const AUTO_FAST: Duration = Duration::from_secs(2);

    loop {
        let tick = if fast_poll {
            METER_TICK_MS
        } else {
            METER_TICK_MS.max(1000)
        };
        match rx.recv_timeout(Duration::from_millis(tick)) {
            Ok(SessionCmd::Refresh) => {
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr);
                last_auto = Instant::now();
            }
            Ok(SessionCmd::MeterTick) => {
                publish_meters(&snap, &mut mgr);
            }
            Ok(SessionCmd::SetMeterFocus {
                output_id,
                input_id,
            }) => {
                if let Ok(m) = mgr.as_mut() {
                    m.focus_output_id = output_id;
                    m.focus_input_id = input_id;
                    m.refresh_endpoint_meters();
                }
                publish_meters(&snap, &mut mgr);
            }
            Ok(SessionCmd::SetVolume { hash, volume }) => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_volume(hash, volume);
                }
                publish(&snap, &mgr);
            }
            Ok(SessionCmd::SetMute { hash, mute }) => {
                if let Ok(m) = mgr.as_mut() {
                    m.set_mute(hash, mute);
                }
                publish(&snap, &mgr);
            }
            Ok(SessionCmd::SetFastPoll { fast }) => {
                fast_poll = fast;
                if let Ok(m) = mgr.as_mut() {
                    let _ = m.refresh();
                }
                publish(&snap, &mgr);
                last_auto = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {
                if fast_poll {
                    publish_meters(&snap, &mut mgr);
                }
                let interval = if fast_poll { AUTO_FAST } else { AUTO_SLOW };
                if last_auto.elapsed() >= interval {
                    if let Ok(m) = mgr.as_mut() {
                        let _ = m.refresh();
                    }
                    publish(&snap, &mgr);
                    last_auto = Instant::now();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(mgr);
}

fn publish(snap: &Arc<Mutex<SessionSnapshot>>, mgr: &Result<SessionManager, String>) {
    let mut s = lock_unpoison(snap);
    match mgr {
        Ok(m) => {
            s.apps = m.apps();
            s.ok = true;
            s.error = None;
            s.last_refresh_ms = now_ms();
            s.last_refresh_us = m.last_refresh_us;
        }
        Err(e) => {
            s.apps.clear();
            s.ok = false;
            s.error = Some(e.clone());
        }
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
