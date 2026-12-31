use super::*;

#[test]
fn smoother_attack_is_immediate() {
    let mut s = PeakSmoother::new(PEAK_DECAY);
    assert_eq!(s.update(0.8), 0.8);
    assert_eq!(s.value(), 0.8);
}

#[test]
fn smoother_decay_is_per_frame_multiplier() {
    let mut s = PeakSmoother::new(0.85);
    assert_eq!(s.update(1.0), 1.0);
    assert!((s.update(0.0) - 0.85).abs() < 1e-6);
    assert!((s.update(0.0) - 0.7225).abs() < 1e-6);
    let mut prev = 0.7225;
    for _ in 0..200 {
        let v = s.update(0.0);
        assert!(v <= prev, "衰减必须单调：{v} > {prev}");
        assert!(v >= 0.0, "不能为负：{v}");
        prev = v;
    }
}

#[test]
fn smoother_reaches_exact_silence_after_visible_decay() {
    let mut meters = PeakSmoothers::new(PEAK_DECAY);
    for level in [1.0, 0.125, 0.00051] {
        meters.output(level);
        meters.mic(level);
        meters.session(7, level);
        let mut expected = level;
        for _ in 0..100 {
            expected *= PEAK_DECAY;
            let displayed = if f64::from(expected) > 0.0005 {
                expected
            } else {
                0.0
            };
            assert_eq!(meters.output(0.0), displayed);
            assert_eq!(meters.mic(0.0), displayed);
            assert_eq!(meters.session(7, 0.0), displayed);
            assert_eq!(meters.group_peak(&[7]), displayed);
        }
    }
}

#[test]
fn smoother_preserves_real_subthreshold_peaks_even_after_silence() {
    let mut s = PeakSmoother::new(PEAK_DECAY);
    for level in [0.0005, 1e-8, f32::MIN_POSITIVE] {
        assert_eq!(s.update(level), level);
        assert_eq!(s.update(level), level);
        assert_eq!(s.update(0.0), 0.0);
        assert_eq!(s.value(), 0.0);
    }
    // 单精度舍入后的 0.0005 在前端仍会唤醒动画。
    let mut edge = PeakSmoother::new(0.5);
    edge.update(0.001);
    assert_eq!(edge.update(0.0), 0.0005);
    assert_eq!(edge.update(0.0), 0.0);
}

#[test]
fn smoother_follows_real_signal_down() {
    let mut s = PeakSmoother::new(0.85);
    assert_eq!(s.update(1.0), 1.0);
    assert!((s.update(0.2) - 0.85).abs() < 1e-6);
    assert!((s.update(0.2) - 0.7225).abs() < 1e-6);

    let mut v = 0.7225f32;
    let mut frames = 2;
    while v > 0.2 + 1e-6 {
        v = s.update(0.2);
        frames += 1;
        assert!(frames < 1000, "必须收敛");
    }
    assert!((v - 0.2).abs() < 1e-6, "最终必须精确等于真实值，实得 {v}");
    assert!((8..=12).contains(&frames), "收敛帧数应约 8 帧，实得 {frames}");
}

#[test]
fn smoother_clamps_to_unit_range() {
    for raw in [-5.0f32, -0.1, 1.5, 1e9, f32::INFINITY] {
        let mut s = PeakSmoother::new(0.85);
        let v = s.update(raw);
        assert!((0.0..=1.0).contains(&v), "raw={raw} -> {v} 越界");
    }
}

#[test]
fn smoother_treats_nan_as_zero() {
    let mut s = PeakSmoother::new(0.85);
    s.update(0.5);
    let v = s.update(f32::NAN);
    assert!(v.is_finite(), "NaN 必须被挡掉：{v}");
    assert!((0.0..=1.0).contains(&v));
}

#[test]
fn smoother_decay_zero_kills_hold() {
    let mut s = PeakSmoother::new(0.0);
    assert_eq!(s.update(0.9), 0.9);
    assert_eq!(s.update(0.0), 0.0);
}

#[test]
fn smoothers_are_per_hash_independent() {
    let mut col = PeakSmoothers::new(0.85);
    assert_eq!(col.session(1, 0.9), 0.9);
    assert_eq!(col.session(2, 0.1), 0.1, "不同 hash 不能互相影响");
    assert_eq!(col.output(0.5), 0.5);
    assert_eq!(col.mic(0.25), 0.25);
    assert_eq!(col.output(0.5), 0.5, "端点通道与会话通道互不影响");
}

#[test]
fn smoothers_prune_drops_dead_slots() {
    let mut col = PeakSmoothers::new(0.85);
    for h in 1..=10u32 {
        col.session(h, 0.5);
    }
    assert_eq!(col.by_hash.len(), 10);
    col.prune([1, 2, 3]);
    assert_eq!(col.by_hash.len(), 3, "只保留还活着的会话槽位");
    assert!(col.by_hash.contains_key(&1));
    assert!(!col.by_hash.contains_key(&9));
}

#[test]
fn smoothers_prune_never_grows() {
    let mut col = PeakSmoothers::new(0.85);
    col.session(1, 0.5);
    col.prune([1, 2, 3, 4]);
    assert_eq!(col.by_hash.len(), 1);
}

#[test]
fn smoother_replacement_drops_inactive_child_and_respects_decay() {
    let mut col = PeakSmoothers::new(0.5);
    col.session(1, 1.0);
    col.session(2, 0.5);
    col.prune([2, 3]);
    col.session(2, 0.0);
    col.session(3, 0.125);
    assert_eq!(col.group_peak(&[1, 2, 3]), 0.25);
    assert_eq!(col.group_peak(&[1]), 0.0);
    assert_eq!(col.session(1, 0.0), 0.0);
}

#[test]
fn aggregate_peak_is_max_over_children() {
    let children = [0.0f32, 0.42, 0.13];
    let got = children.iter().copied().fold(0.0f32, f32::max);
    assert!((got - 0.42).abs() < 1e-6);
    assert!(got > 0.001, "主会话 0 但子会话有声 -> 必须报出峰值");
}

#[test]
fn aggregate_peak_empty_group_is_zero() {
    let children: [f32; 0] = [];
    assert_eq!(children.iter().copied().fold(0.0f32, f32::max), 0.0);
}

#[test]
fn snapshot_default_has_zero_meters() {
    let s = SessionSnapshot::default();
    assert_eq!(s.meters.output_peak, 0.0);
    assert_eq!(s.meters.mic_peak, 0.0);
    assert!(s.meters.sessions.is_empty());
}

#[test]
fn self_process_filter_catches_pid_and_exe_names() {
    use crate::platform::process::is_self_process;

    assert!(is_self_process(1234, Some("anything.exe"), 1234, Some("submixr-desktop.exe")));
    assert!(is_self_process(5678, Some("submixr-desktop.exe"), 1234, None));
    assert!(is_self_process(5678, Some("  Submixr-Desktop.EXE "), 1234, None));
    assert!(is_self_process(5678, Some("submixr.exe"), 1234, None));
    assert!(is_self_process(5678, Some("custom-bin.exe"), 1234, Some("custom-bin.exe")));
    assert!(!is_self_process(5678, Some("cloudmusic.exe"), 1234, Some("submixr-desktop.exe")));
    assert!(!is_self_process(0, None, 1234, Some("submixr-desktop.exe")));
}

fn test_app(exe: &str, state: SessionState) -> AggregatedApp {
    AggregatedApp {
        bluetooth_source: None,
        exe_name: exe.into(),
        exe_path: None,
        exe_readable: true,
        primary_hash: 1,
        pid: 100,
        pids: vec![100],
        volume: 0.8,
        muted: state == SessionState::Inactive,
        session_count: 1,
        state,
        child_hashes: vec![1],
        child_volumes: vec![0.8],
        peak: 0.0,
        render_endpoint_id: None,
    }
}

#[test]
fn meter_rows_follow_apps_across_add_remove_and_reorder() {
    let app = |hash, peak| AggregatedApp {
        primary_hash: hash,
        child_hashes: vec![hash],
        peak,
        ..test_app("test.exe", SessionState::Active)
    };
    let mut snap = SessionSnapshot::default();
    snap.replace_apps(vec![app(1, 0.3), app(2, 0.4), app(3, 0.1)]);
    assert_eq!(snap.meters.sessions, [(1, 0.3), (2, 0.4), (3, 0.1)]);
    snap.meters.sessions[1].1 = 0.9;
    snap.replace_apps(vec![app(3, 0.0), app(4, 0.7), app(2, 0.2)]);
    assert_eq!(snap.meters.sessions, [(3, 0.1), (4, 0.7), (2, 0.9)]);
    snap.replace_apps(Vec::new());
    assert!(snap.meters.sessions.is_empty());
}

#[test]
fn session_state_rank_and_active_count_exclude_inactive() {
    assert!(SessionState::Active.sort_rank() < SessionState::GracePeriod.sort_rank());
    assert!(SessionState::GracePeriod.sort_rank() < SessionState::Inactive.sort_rank());
    assert!(SessionState::Inactive.sort_rank() < SessionState::Expired.sort_rank());

    let mk = test_app;
    let snap = SessionSnapshot {
        apps: vec![
            mk("spotify.exe", SessionState::Active),
            mk("discord.exe", SessionState::GracePeriod),
            mk("cloudmusic.exe", SessionState::Inactive),
        ],
        ..Default::default()
    };
    assert_eq!(snap.active_count(), 1, "active_count 只统计正在发声的 Active 会话");
}

#[test]
fn meter_sample_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<MeterSample>();
    assert_send_sync::<SessionSnapshot>();
    assert_send_sync::<AggregatedApp>();
    assert_send_sync::<PeakSmoother>();
    assert_send_sync::<PeakSmoothers>();
}

#[test]
#[ignore = "需要真机正在播放声音；用 --ignored 手动跑"]
fn dump_meters_nonzero() {
    let out = dump_meters(3);
    println!("{out}");
    assert!(out.contains("[结论]"), "必须有结论行");
}

#[test]
#[ignore = "需要真机 WASAPI 会话；用 --ignored 手动跑"]
fn bench_meter_hot_path() {
    let out = bench_meter(2000);
    println!("{out}");
    assert!(out.contains("sample_meters"), "必须有采样耗时行");
}

#[test]
fn hidden_session_refresh_only_wakes_for_pending_events() {
    use super::actor::refresh_deadline;
    use std::time::{Duration, Instant};

    let last = Instant::now();
    let trailing = Some(last + Duration::from_millis(250));
    assert_eq!(refresh_deadline(last, false, false), None);
    assert_eq!(refresh_deadline(last, true, false), trailing);
    assert_eq!(refresh_deadline(last, true, true), trailing);
    assert_eq!(refresh_deadline(last, false, true), Some(last + Duration::from_secs(8)));
}

#[test]
fn last_control_handle_stops_actor_even_when_callbacks_hold_senders() {
    use super::dto::{SessionCmd, SessionSender};
    use std::sync::{mpsc, Arc};

    let (tx, rx) = mpsc::channel();
    let sender = Arc::new(SessionSender::new(tx.clone()));
    let other = Arc::clone(&sender);
    drop(sender);
    assert!(rx.try_recv().is_err());
    other.set_volume(1, 0.3);
    drop(other);
    assert!(matches!(rx.try_recv(), Ok(SessionCmd::SetVolumes(_))));
    assert!(matches!(rx.try_recv(), Ok(SessionCmd::Shutdown)));
    drop(tx);
}
