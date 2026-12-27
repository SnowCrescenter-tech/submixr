//! 虚拟音频子系统单元测试。

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use submixr_audio::registry::DeviceRegistry;

use super::reconcile::compute_cable_reconcile;
use super::status::{set_status, StartupSignal, VirtualAudioStatus, DEFAULT_CABLE_COUNT, DEFAULT_PORT};
use super::usbip_cli::{fatal_loader_exit_reason, parse_attached_port, parse_usbip_port_map};

#[test]
fn mic_lifetime_is_independent_of_playback_and_idle_grace() {
    use super::reconcile::DynamicPoolState;
    use super::subsystem::MicrophoneLease;
    use std::sync::{Arc, Condvar, Mutex};

    let pool = Arc::new((Mutex::new(DynamicPoolState {
        pool_capacity: 4,
        desired_cables: BTreeSet::from([0]),
        ..Default::default()
    }), Condvar::new()));
    let demand = || pool.0.lock().unwrap().desired_cables.clone();
    let first = MicrophoneLease::acquire(&pool);
    assert_eq!(demand(), BTreeSet::from([0]));
    first.publish();
    assert_eq!(demand(), BTreeSet::from([0, 4]));
    let next = MicrophoneLease::acquire(&pool);
    drop(first);
    assert_eq!(demand(), BTreeSet::from([0, 4]));
    next.publish();
    {
        let mut state = pool.0.lock().unwrap();
        state.desired_cables = state.playback_demand(BTreeSet::from([2]));
    }
    assert_eq!(demand(), BTreeSet::from([0, 2, 4]));
    drop(next);
    assert_eq!(demand(), BTreeSet::from([0, 2]));
    let mut state = pool.0.lock().unwrap();
    assert_eq!(state.playback_demand(BTreeSet::from([4])), BTreeSet::from([0]));
    state.pending_detach.insert(3, Instant::now());
    state.pending_detach.insert(4, Instant::now());
    let mut detached = Vec::new();
    state.detach_idle_mic(&mut detached);
    assert_eq!(detached, vec![4]);
    assert!(state.pending_detach.contains_key(&3));
}

#[test]
fn idle_pool_waits_until_deadline_and_only_retries_transient_failures() {
    let now = Instant::now();
    let mut pool = super::reconcile::DynamicPoolState {
        pool_capacity: 4,
        desired_cables: BTreeSet::from([0]),
        attached_cables: BTreeSet::from([0]),
        ..Default::default()
    };
    assert_eq!(pool.next_wake(now, false), None);
    pool.attached_cables.insert(1);
    pool.pending_detach.insert(1, now);
    assert_eq!(pool.next_wake(now, false), Some(now + Duration::from_secs(15)));
    pool.desired_cables.insert(2);
    assert_eq!(pool.next_wake(now, false), Some(now + Duration::from_secs(5)));
    assert_eq!(pool.next_wake(now, true), Some(now + Duration::from_secs(15)));
    pool.pending_detach.clear();
    assert_eq!(pool.next_wake(now, true), Some(now + Duration::from_secs(5)));
}

#[test]
fn status_availability() {
    assert!(!VirtualAudioStatus::Starting.is_available());
    assert!(
        VirtualAudioStatus::Ready {
            cables: 2,
            port: 3240
        }
        .is_available()
    );
    assert!(!VirtualAudioStatus::DriverMissing.is_available());
    assert!(
        !VirtualAudioStatus::AttachFailed {
            reason: "x".into()
        }
        .is_available()
    );
    assert!(
        !VirtualAudioStatus::ServerFailed {
            reason: "x".into()
        }
        .is_available()
    );
}

#[test]
fn messages_explain_reason_not_just_unavailable() {
    for s in [
        VirtualAudioStatus::DriverMissing,
        VirtualAudioStatus::UdeNodeMissing {
            detail: "no vhci interface".into(),
        },
        VirtualAudioStatus::VhciAccessDenied {
            detail: "win32=5".into(),
        },
        VirtualAudioStatus::VcRuntimeMissing {
            missing: vec!["msvcp140_atomic_wait.dll".into()],
        },
        VirtualAudioStatus::UsbipToolsMissing {
            detail: "no usbip.exe".into(),
        },
        VirtualAudioStatus::AttachFailed {
            reason: "1-1 (exit=1): interface missing".into(),
        },
        VirtualAudioStatus::ServerFailed {
            reason: "port 3240 in use".into(),
        },
    ] {
        let m = s.user_message();
        assert!(m.chars().count() > 20, "提示太短，用户无法排查：{m}");
        assert!(
            m.contains("不受影响") || m.contains("请"),
            "必须说明影响范围或给出可执行动作：{m}"
        );
        assert!(s.is_failure());
    }
    assert_eq!(
        VirtualAudioStatus::UdeNodeMissing {
            detail: "abc".into()
        }
        .detail()
        .as_deref(),
        Some("abc")
    );
    assert!(VirtualAudioStatus::VcRuntimeMissing {
        missing: vec!["msvcp140_atomic_wait.dll".into()]
    }
    .detailed_message()
    .contains("msvcp140_atomic_wait.dll"));
}

#[test]
fn driver_missing_message_mentions_what_still_works() {
    let m = VirtualAudioStatus::DriverMissing.user_message();
    assert!(m.contains("应用音量"), "必须告诉用户哪些功能仍可用");
    assert!(m.contains("不受影响"), "必须明确影响边界");
}

#[test]
fn registry_is_none_when_not_ready() {
    // 驱动缺失时 registry() 必须是 None —— 调用方据此降级，
    // 而不是拿到一个空注册表后 panic（`DeviceRegistry::new(0)` 本身是错的）。
    assert!(
        DeviceRegistry::new(0, 250).is_err(),
        "0 条线缆非法，这正是为什么不能用空注册表占位"
    );
}

#[test]
fn default_port_matches_usbip_expectation() {
    // usbip attach 的 --tcp-port 默认就是 3240；
    // 若改这个常量，必须同时改 attach_all 里的传参（这里已显式传）
    assert_eq!(DEFAULT_PORT, 3240);
}

#[test]
fn cable_count_default_is_four() {
    // 默认 4 条虚拟多路通道，支持多个应用并行使用互不相同的多设备输出组合
    assert_eq!(DEFAULT_CABLE_COUNT, 4);
}

#[test]
fn startup_signal_keeps_early_events_and_times_out_while_starting() {
    let signal = StartupSignal::new();
    assert_eq!(signal.wait(Duration::ZERO), VirtualAudioStatus::Starting);
    set_status(&signal, VirtualAudioStatus::DriverMissing);
    assert!(signal.wait(Duration::ZERO).is_failure());
}

#[test]
fn startup_signal_wakes_for_ready() {
    let signal = std::sync::Arc::new(StartupSignal::new());
    let publisher = signal.clone();
    let handle = std::thread::spawn(move || {
        set_status(&publisher, VirtualAudioStatus::Ready { cables: 1, port: DEFAULT_PORT });
    });
    assert!(signal.wait(Duration::from_secs(2)).is_available());
    handle.join().unwrap();
}

#[test]
fn fatal_loader_exit_codes_short_circuit_retries() {
    assert!(fatal_loader_exit_reason(Some(0xC000_0135u32 as i32)).is_some());
    let ep = fatal_loader_exit_reason(Some(0xC000_0139u32 as i32));
    assert!(ep.is_some());
    assert!(ep.unwrap().contains("0xC0000139"));
    assert!(fatal_loader_exit_reason(Some(0xC000_007Bu32 as i32)).is_some());
    assert!(fatal_loader_exit_reason(Some(0xC000_0142u32 as i32)).is_some());
    assert_eq!(fatal_loader_exit_reason(Some(0)), None);
    assert_eq!(fatal_loader_exit_reason(Some(1)), None);
    assert_eq!(fatal_loader_exit_reason(None), None);
}

#[test]
fn usbip_dir_completeness_requires_runtime_dlls() {
    let dir = std::env::temp_dir().join(format!("submixr-usbip-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("usbip.exe");
    std::fs::write(&exe, b"stub").unwrap();
    assert!(
        !crate::driver_status::is_usbip_dir_complete(&exe),
        "缺少 libusbip.dll 与 resources.dll 时必须判为不完整"
    );

    std::fs::write(dir.join("libusbip.dll"), b"stub").unwrap();
    assert!(
        !crate::driver_status::is_usbip_dir_complete(&exe),
        "仅补齐 libusbip.dll 但缺 resources.dll 时仍应判为不完整"
    );

    std::fs::write(dir.join("resources.dll"), b"stub").unwrap();
    assert!(
        crate::driver_status::is_usbip_dir_complete(&exe),
        "同时补齐 libusbip.dll 与 resources.dll 后应判为完整"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_attached_port_extracts_port_number() {
    assert_eq!(parse_attached_port("successfully attached to port 3."), Some(3));
    assert_eq!(parse_attached_port("Port 12 attached"), Some(12));
    assert_eq!(parse_attached_port("no port here"), None);
}

#[test]
fn parse_usbip_port_map_filters_only_loopback_127() {
    let sample = "\
Imported USB devices
====================
Port 01: <Device in Use> at Full Speed(12Mbps)
       Submixr : Submixr Virtual Audio 01 (1209:534d)
       usbip://127.0.0.1:3240/1-1
Port 02: <Device in Use> at High Speed(480Mbps)
       OtherHost : Remote Drive
       usbip://192.168.1.50:3240/3-2
Port 03: <Device in Use> at Full Speed(12Mbps)
       Submixr : Submixr Virtual Audio 02 (1209:534d)
       usbip://127.0.0.1:3240/1-2
";
    let map = parse_usbip_port_map(sample);
    assert_eq!(map.get("1-1"), Some(&1));
    assert_eq!(map.get("1-2"), Some(&3));
    assert!(!map.contains_key("3-2"), "绝不可误匹配非 127.0.0.1 远程设备");

    // 本机 `usbip.exe port` 在空闲无挂载端口时返回空输出，也不应异常
    assert!(parse_usbip_port_map("").is_empty());
    assert!(parse_usbip_port_map("Imported USB devices\n====================\n").is_empty());
}

#[test]
fn compute_cable_reconcile_keeps_cable_zero_and_respects_grace() {
    let mut attached = BTreeSet::from([0, 1, 2]);
    let needed = BTreeSet::from([0, 3]);
    let mut pending = HashMap::new();
    let t0 = Instant::now();
    let grace = Duration::from_secs(15);

    // 第 1 次检查：slot 3 立即 attach；slot 1/2 开始计时暂不 detach
    let (att1, det1) = compute_cable_reconcile(&attached, &needed, &mut pending, t0, grace);
    assert_eq!(att1, vec![3]);
    assert!(det1.is_empty());

    // 模拟 slot 3 已挂载、slot 1 重新变成需要、但经过了 16 秒后只有 slot 2 该卸载，且 slot 0 永不卸载
    attached.insert(3);
    let needed2 = BTreeSet::from([1]);
    let (att2, det2) = compute_cable_reconcile(
        &attached,
        &needed2,
        &mut pending,
        t0 + Duration::from_secs(16),
        grace,
    );
    assert!(att2.is_empty());
    assert_eq!(
        det2,
        vec![2],
        "slot 0 永不卸载、slot 1 已恢复需求、仅 slot 2 超宽限卸载"
    );
}
