//! 离线注入 Windows 的状态与完成顺序，走实际定时器、回复和快照逻辑。

use super::*;

const PHONE: &str = "测试手机";
type Reply = mpsc::Receiver<Result<BluetoothSinkStatusDto, String>>;

fn connecting() -> (ActorRuntime, Reply) {
    let mut rt = ActorRuntime::new(mpsc::channel().0, Arc::default(), Arc::default());
    rt.offline = true;
    rt.cached_adapter = Some(BluetoothAdapterInfoDto {
        os_supported: true,
        has_adapter: true,
        classic_supported: true,
        radio_state: "on".to_string(),
        ..Default::default()
    });
    rt.upsert_device(PHONE.into(), PHONE.into(), true);
    rt.active = true;
    let (tx, rx) = mpsc::channel();
    let conn_gen = rt.next_generation();
    let connect_gen = rt.next_generation();
    let dev = rt.devices.get_mut(PHONE).unwrap();
    dev.conn_gen = conn_gen;
    dev.connect_gen = connect_gen;
    dev.pending_reply = Some(tx);
    dev.state = "connecting".into();
    dev.simulated_state = Some(LinkState::Closed);
    rt.publish_snapshot(false);
    (rt, rx)
}

fn finish(rt: &mut ActorRuntime, result: Result<(), String>) {
    let generation = rt.devices[PHONE].connect_gen;
    rt.handle_connect_finished(PHONE.into(), generation, 1, true, 100, result);
}

fn set_state(rt: &mut ActorRuntime, state: LinkState) {
    rt.devices.get_mut(PHONE).unwrap().simulated_state = Some(state);
}

fn run_timers(rt: &mut ActorRuntime) {
    for (at, _) in &mut rt.timers {
        *at = Instant::now();
    }
    rt.drain_due_timers();
}

#[test]
fn open_success_before_state_keeps_listener_until_poll_confirms() {
    for state in [LinkState::Closed, LinkState::Unreadable] {
        let (mut rt, rx) = connecting();
        let handle = rt.devices[PHONE].conn_gen;
        set_state(&mut rt, state);
        finish(&mut rt, Ok(()));
        assert_eq!(rt.snapshot().overall_state, "connecting");
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        set_state(&mut rt, LinkState::Opened);
        run_timers(&mut rt);
        let result = rx.try_recv().unwrap().unwrap();
        assert_eq!(result.connected_device_id.as_deref(), Some(PHONE));
        assert_eq!(rt.devices[PHONE].conn_gen, handle);
        assert!(rt.timers.is_empty());
    }
}

#[test]
fn opened_before_completion_replies_once_and_survives_late_error() {
    let (mut rt, rx) = connecting();
    set_state(&mut rt, LinkState::Opened);
    rt.sync_connection(PHONE);
    assert!(rx.try_recv().unwrap().is_ok());
    finish(&mut rt, Err("迟到的失败".into()));
    rt.sync_connection(PHONE);
    rt.on_connect_timeout(PHONE.into(), rt.devices[PHONE].connect_gen);
    assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(PHONE));
    assert!(rt.snapshot().last_error.is_none());
    assert!(rt.timers.is_empty());
}

#[test]
fn closed_after_success_times_out_without_false_connection_and_can_accept_incoming() {
    let (mut rt, rx) = connecting();
    let handle = rt.devices[PHONE].conn_gen;
    finish(&mut rt, Ok(()));
    let (_, BtTimerTask::VerifyOpen { deadline, .. }) = &mut rt.timers[0] else {
        panic!("应安排状态复核");
    };
    *deadline = Instant::now();
    run_timers(&mut rt);
    assert!(rx.try_recv().unwrap().unwrap_err().contains("媒体音频"));
    assert_eq!(rt.devices[PHONE].state, "ready");
    assert_eq!(rt.snapshot().overall_state, "listening");
    assert!(rt.snapshot().connected_device_id.is_none());
    set_state(&mut rt, LinkState::Opened);
    rt.sync_connection(PHONE);
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(PHONE));
    assert!(rt.snapshot().last_error.is_none());
}

#[test]
fn brief_close_recovers_and_real_remote_close_keeps_listener() {
    let (mut rt, rx) = connecting();
    let handle = rt.devices[PHONE].conn_gen;
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    set_state(&mut rt, LinkState::Closed);
    rt.sync_connection(PHONE);
    rt.sync_connection(PHONE);
    assert_eq!(rt.timers.len(), 1);
    set_state(&mut rt, LinkState::Opened);
    run_timers(&mut rt);
    assert_eq!(rt.devices[PHONE].state, "connected");
    set_state(&mut rt, LinkState::Closed);
    rt.sync_connection(PHONE);
    run_timers(&mut rt);
    assert_eq!(rt.devices[PHONE].state, "ready");
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    assert!(rt.snapshot().last_error.unwrap().contains("仍在监听"));
    run_timers(&mut rt);
    assert_eq!(rt.devices[PHONE].state, "ready");
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    assert!(rt.timers.is_empty());
}

#[test]
fn incoming_reopen_without_a_callback_is_seen_once_without_dialling() {
    let (mut rt, rx) = connecting();
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    let request = rt.devices[PHONE].connect_gen;
    set_state(&mut rt, LinkState::Closed);
    rt.sync_connection(PHONE);
    run_timers(&mut rt);
    assert_eq!(rt.snapshot().overall_state, "listening");
    set_state(&mut rt, LinkState::Opened);
    run_timers(&mut rt);
    assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(PHONE));
    assert_eq!(rt.devices[PHONE].connect_gen, request);
    assert!(rt.timers.is_empty());
}

#[test]
fn repeated_brief_disconnects_leave_only_the_last_close_check() {
    let (mut rt, rx) = connecting();
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    for _ in 0..1000 {
        set_state(&mut rt, LinkState::Closed);
        rt.sync_connection(PHONE);
        set_state(&mut rt, LinkState::Opened);
        rt.sync_connection(PHONE);
    }
    set_state(&mut rt, LinkState::Closed);
    rt.sync_connection(PHONE);
    assert_eq!(rt.timers.len(), 1);
    run_timers(&mut rt);
    assert_eq!(rt.snapshot().overall_state, "listening");
    set_state(&mut rt, LinkState::Opened);
    rt.sync_connection(PHONE);
    assert_eq!(rt.snapshot().overall_state, "streaming");
}

#[test]
fn radio_recovery_is_coalesced_and_cancelled_when_offline() {
    let (mut rt, rx) = connecting();
    for _ in 0..100 {
        rt.handle_radio_state_changed();
    }
    assert_eq!(rt.timers.len(), 1);
    rt.cached_adapter.as_mut().unwrap().radio_state = "off".into();
    rt.handle_radio_state_changed();
    assert!(rt.timers.is_empty());
    assert!(rx.try_recv().unwrap().is_err());
    assert_eq!(rt.snapshot().overall_state, "unavailable");
}

#[test]
fn delayed_radio_on_does_not_drop_a_new_or_existing_stream() {
    let (mut rt, rx) = connecting();
    rt.handle_radio_state_changed();
    rt.watcher_generation = Some(rt.next_generation());
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    let handle = rt.devices[PHONE].conn_gen;
    for _ in 0..2 {
        run_timers(&mut rt);
        assert_eq!(rt.devices[PHONE].conn_gen, handle);
        assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(PHONE));
        assert!(rt.timers.is_empty());
        rt.handle_radio_state_changed();
    }
    // 真正的关闭仍要复核，不能仅凭无线电可用就维持已连接状态。
    set_state(&mut rt, LinkState::Closed);
    run_timers(&mut rt);
    assert!(rt.devices[PHONE].close_deadline.is_some());
    run_timers(&mut rt);
    assert_eq!(rt.devices[PHONE].state, "ready");
}

#[test]
fn incomplete_enumeration_does_not_evict_a_live_device() {
    let (mut rt, rx) = connecting();
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    let handle = rt.devices[PHONE].conn_gen;
    rt.remove_missing_sources(&[], 1);
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    assert_eq!(rt.publish_snapshot(false).overall_state, "streaming");
    rt.remove_missing_sources(&[], 0);
    assert!(rt.publish_snapshot(false).devices.is_empty());
}

#[test]
fn old_watcher_cannot_remove_an_already_reconnected_device() {
    let (mut rt, rx) = connecting();
    let old = rt.next_generation();
    rt.watcher_generation = Some(old);
    rt.stop_watcher();
    let new = rt.next_generation();
    rt.watcher_generation = Some(new);
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    rt.handle_watcher_event(old, WatcherEvent::Removed(PHONE.into()));
    rt.handle_watcher_event(old, WatcherEvent::Stopped);
    assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(PHONE));
    assert!(rt.timers.is_empty());
    set_state(&mut rt, LinkState::Closed);
    rt.handle_watcher_event(new, WatcherEvent::Removed(PHONE.into()));
    assert_eq!(rt.snapshot().overall_state, "listening");
    assert!(rt.snapshot().devices.is_empty());
}

#[test]
fn live_stream_survives_remove_add_but_permanent_removal_releases_it() {
    let (mut rt, rx) = connecting();
    let generation = rt.next_generation();
    rt.watcher_generation = Some(generation);
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    let handle = rt.devices[PHONE].conn_gen;
    for _ in 0..100 {
        rt.handle_watcher_event(generation, WatcherEvent::Removed(PHONE.into()));
        rt.sync_connection(PHONE);
    }
    assert_eq!(rt.timers.len(), 1);
    rt.handle_watcher_event(
        generation,
        WatcherEvent::Added {
            id: PHONE.into(),
            name: PHONE.into(),
            is_enabled: true,
        },
    );
    assert!(rt.timers.is_empty());
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(PHONE));
    rt.handle_watcher_event(generation, WatcherEvent::Removed(PHONE.into()));
    run_timers(&mut rt);
    assert_eq!(rt.snapshot().overall_state, "listening");
    assert!(rt.snapshot().devices.is_empty());
    assert!(rt.timers.is_empty());
}

#[test]
fn normal_remote_close_does_not_report_an_error() {
    let (mut rt, rx) = connecting();
    set_state(&mut rt, LinkState::Opened);
    finish(&mut rt, Ok(()));
    assert!(rx.try_recv().unwrap().is_ok());
    rt.devices.get_mut(PHONE).unwrap().opened_at = Some(Instant::now() - Duration::from_secs(60));
    set_state(&mut rt, LinkState::Closed);
    rt.sync_connection(PHONE);
    run_timers(&mut rt);
    assert_eq!(rt.devices[PHONE].state, "ready");
    assert!(rt.snapshot().last_error.is_none());
}

#[test]
fn cancellation_rejects_late_success_and_verification() {
    let (mut rt, rx) = connecting();
    let generation = rt.devices[PHONE].connect_gen;
    finish(&mut rt, Ok(()));
    rt.handle_cancel_connect(PHONE);
    assert!(rx.try_recv().unwrap().unwrap_err().contains("取消"));
    rt.handle_connect_finished(PHONE.into(), generation, 1, false, 1, Ok(()));
    rt.verify_open(PHONE.into(), generation, Instant::now());
    assert_eq!(rt.devices[PHONE].state, "idle");
    assert!(rt.snapshot().last_error.is_none());
}

#[test]
fn retry_cannot_be_cancelled_by_first_attempt_timer() {
    let (mut rt, rx) = connecting();
    let first = rt.devices[PHONE].connect_gen;
    finish(&mut rt, Err("短暂错误".into()));
    let second = rt.devices[PHONE].connect_gen;
    assert_ne!(first, second);
    rt.on_connect_timeout(PHONE.into(), first);
    assert!(rt.is_connecting(PHONE, second));
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(matches!(
        rt.timers[0].1,
        BtTimerTask::DelayedConnect {
            retry_budget: 0,
            ..
        }
    ));
}

#[test]
fn disabling_during_retry_cooldown_allows_a_new_connection() {
    let (mut rt, rx) = connecting();
    finish(&mut rt, Err("快速失败".into()));
    let retry = rt.devices[PHONE].connect_gen;
    assert!(rt.upsert_device(PHONE.into(), PHONE.into(), false));
    // 冷却期间没有句柄，也必须结束等待中的请求，不能永久停在连接中。
    run_timers(&mut rt);
    assert_eq!(rt.publish_snapshot(false).overall_state, "listening");
    assert!(rx.try_recv().unwrap().unwrap_err().contains("禁用"));
    rt.handle_connect_finished(PHONE.into(), retry, 0, false, 5, Ok(()));
    assert_eq!(rt.devices[PHONE].state, "idle");
    // 离线注入重新启用与手动连接，避免触发真实设备枚举。
    rt.active = false;
    rt.upsert_device(PHONE.into(), PHONE.into(), true);
    rt.active = true;
    let (tx, next) = mpsc::channel();
    rt.start_async_connect(PHONE.into(), false, 1, Some(tx));
    set_state(&mut rt, LinkState::Opened);
    rt.sync_connection(PHONE);
    assert_eq!(next.try_recv().unwrap().unwrap().overall_state, "streaming");
}

#[test]
fn timeout_checks_live_state_before_cancelling() {
    let (mut rt, rx) = connecting();
    set_state(&mut rt, LinkState::Opened);
    rt.on_connect_timeout(PHONE.into(), rt.devices[PHONE].connect_gen);
    assert!(rx.try_recv().unwrap().is_ok());
    assert_eq!(rt.devices[PHONE].state, "connected");
}

#[test]
fn unreadable_handle_is_rebuilt_only_after_recheck() {
    let (mut rt, rx) = connecting();
    let handle = rt.devices[PHONE].conn_gen;
    set_state(&mut rt, LinkState::Unreadable);
    finish(&mut rt, Ok(()));
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    rt.on_connect_timeout(PHONE.into(), rt.devices[PHONE].connect_gen);
    assert!(rx.try_recv().unwrap().unwrap_err().contains("无法读取"));
    assert_ne!(rt.devices[PHONE].conn_gen, handle);
    assert!(rt
        .timers
        .iter()
        .any(|(_, task)| matches!(task, BtTimerTask::ReArmDevice { .. })));
}

#[test]
fn new_source_wins_over_old_completion_and_timeout() {
    let (mut rt, rx) = connecting();
    let old_generation = rt.devices[PHONE].connect_gen;
    const TABLET: &str = "测试平板";
    rt.active = false;
    rt.upsert_device(TABLET.into(), TABLET.into(), true);
    rt.active = true;
    let tablet = rt.devices.get_mut(TABLET).unwrap();
    tablet.state = "ready".into();
    tablet.simulated_state = Some(LinkState::Opened);
    rt.sync_connection(TABLET);
    assert!(rx.try_recv().unwrap().unwrap_err().contains("切换"));
    rt.handle_connect_finished(PHONE.into(), old_generation, 0, false, 5, Ok(()));
    rt.on_connect_timeout(PHONE.into(), old_generation);
    assert_eq!(rt.snapshot().connected_device_id.as_deref(), Some(TABLET));
    assert_eq!(rt.devices[PHONE].state, "idle");
}

#[test]
fn output_change_and_duplicate_connect_preserve_active_session() {
    let (mut rt, rx) = connecting();
    let handle = rt.devices[PHONE].conn_gen;
    rt.sync_connections();
    set_state(&mut rt, LinkState::Opened);
    rt.sync_connections();
    assert!(rx.try_recv().unwrap().is_ok());
    let (tx, duplicate) = mpsc::channel();
    rt.start_async_connect(PHONE.into(), false, 1, Some(tx));
    rt.sync_connections();
    assert!(duplicate.try_recv().unwrap().is_ok());
    assert_eq!(rt.devices[PHONE].conn_gen, handle);
    assert!(rt.timers.is_empty());
}
