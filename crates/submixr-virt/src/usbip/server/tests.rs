use std::io::BufWriter;
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::uac1::Device;

use super::super::protocol::{self, BasicHeader, SubmitRequest, CMD_SUBMIT, DIRECTION_IN, DIRECTION_OUT, SPEED_FULL};
use super::handshake::device_info_from;
use super::urb_session::{endpoint_number, IsoScheduler};
use super::timer::InflightGate;
use super::*;

#[test]
fn reserve_iso_timeline() {
    let start = Instant::now();
    let mut timeline = IsoTimeline::new();

    let first = timeline.reserve(ENDPOINT_CAPTURE, 10, start);
    let second = timeline.reserve(ENDPOINT_CAPTURE, 10, start);
    let third = timeline.reserve(ENDPOINT_CAPTURE, 10, start);
    assert_eq!(first.duration_since(start), Duration::from_millis(10));
    assert_eq!(second.duration_since(start), Duration::from_millis(20));
    assert_eq!(third.duration_since(start), Duration::from_millis(30));
    assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), Some(third));

    let playback = timeline.reserve(ENDPOINT_PLAYBACK, 5, start);
    assert_eq!(playback.duration_since(start), Duration::from_millis(5));

    let capped = timeline.reserve(ENDPOINT_CAPTURE, 1000, start);
    assert_eq!(capped.duration_since(start), Duration::from_millis(280));

    let later = start + Duration::from_secs(30);
    let after_idle = timeline.reserve(ENDPOINT_CAPTURE, 10, later);
    assert_eq!(after_idle, later + Duration::from_millis(10));

    timeline.reset();
    assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), None);
}

#[test]
fn endpoint_normalization() {
    assert_eq!(endpoint_number(0x82), ENDPOINT_CAPTURE);
    assert_eq!(endpoint_number(2), ENDPOINT_CAPTURE);
    assert_eq!(endpoint_number(0x01), ENDPOINT_PLAYBACK);
    assert_eq!(endpoint_number(0x00), ENDPOINT_CONTROL);

    let mut submit = SubmitRequest {
        header: BasicHeader {
            command: CMD_SUBMIT,
            sequence: 1,
            devid: 1,
            direction: DIRECTION_IN,
            ep: 0x82,
        },
        body: protocol::SubmitBody::default(),
        out: Vec::new(),
        packets: Vec::new(),
    };
    assert_eq!(submit.header.effective_direction(), DIRECTION_IN);
    submit.header.direction = DIRECTION_OUT;
    submit.header.ep = 0x82;
    assert_eq!(submit.header.effective_direction(), DIRECTION_IN);
    submit.header.ep = 0x01;
    assert_eq!(submit.header.effective_direction(), DIRECTION_OUT);
}

#[test]
fn devlist_uses_the_actual_interface_count_per_device() {
    let output = Device::with_direction(1, 80, crate::uac1::AudioDirection::Playback).unwrap();
    let duplex = Device::new(2, 80).unwrap();
    let info = device_info_from(&output);
    assert_eq!(info.num_interfaces, 2);
    let frame = protocol::encode_devlist_reply(&[info, device_info_from(&duplex)]);
    assert_eq!(frame.len(), 12 + 312 + 2 * 4 + 312 + 3 * 4);
}

#[test]
fn device_info_defaults_before_descriptors() {
    let device = Device::new(7, 40).expect("创建设备");
    let info = device_info_from(&device);
    assert_eq!(info.busid, device.bus_id());
    assert_eq!(info.devnum, 7);
    assert_eq!(info.busnum, 1);
    assert_eq!(info.speed, SPEED_FULL);
    assert_eq!(info.num_interfaces, 3);
    assert_eq!(info.configuration_value, 1);
    assert!(info.path.ends_with(&format!("/{}", device.bus_id())));
}

#[test]
fn config_helpers() {
    let config = ServerConfig::new(Vec::new());
    assert_eq!(config.address, default_address());
    assert_eq!(config.max_iso_inflight, DEFAULT_MAX_ISO_INFLIGHT);
    let with_port = config.with_port(0);
    assert_eq!(with_port.address.port(), 0);
    assert_eq!(with_port.address.ip().to_string(), "127.0.0.1");
    assert_eq!(
        parse_address("127.0.0.1:3240").expect("解析").port(),
        DEFAULT_PORT
    );
}

#[test]
fn iso_scheduler_releases_pending_entries_without_leak_and_cancels_cleanly() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定测试端口");
    let addr = listener.local_addr().expect("取地址");
    let client = std::net::TcpStream::connect(addr).expect("连接回环");
    let (_server_stream, _) = listener.accept().expect("接受连接");

    let writer = Arc::new(Mutex::new(BufWriter::new(client)));
    let device = Arc::new(Mutex::new(Device::new(1, 40).expect("创建设备")));
    let gate = Arc::new(InflightGate::new(64));
    let shutdown = Arc::new(AtomicBool::new(false));
    let sched = IsoScheduler::spawn(writer, device, gate, shutdown, false);

    let now = Instant::now();
    for seq in 1..=1000u32 {
        let submit = SubmitRequest {
            header: BasicHeader {
                command: CMD_SUBMIT,
                sequence: seq,
                devid: 1,
                direction: DIRECTION_OUT,
                ep: 0x01,
            },
            body: protocol::SubmitBody::default(),
            out: Vec::new(),
            packets: Vec::new(),
        };
        sched.enqueue(submit, now, Some((0, 0, Vec::new())));
    }

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if sched.active_len() == (0, 0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(sched.active_len(), (0, 0), "完成后队列与取消记录必须彻底清空");

    // 验证未来任务可被 cancel 立即取消不卡住
    let future_submit = SubmitRequest {
        header: BasicHeader {
            command: CMD_SUBMIT,
            sequence: 9999,
            devid: 1,
            direction: DIRECTION_OUT,
            ep: 0x01,
        },
        body: protocol::SubmitBody::default(),
        out: Vec::new(),
        packets: Vec::new(),
    };
    sched.enqueue(
        future_submit,
        Instant::now() + Duration::from_secs(10),
        Some((0, 0, Vec::new())),
    );
    assert!(sched.cancel(9999, &mut IsoTimeline::new()));

    let cancel_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < cancel_deadline {
        if sched.active_len() == (0, 0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(sched.active_len(), (0, 0));
    sched.drain();
}

#[test]
fn urb_loop_stays_alive_across_idle_timeouts() {
    use std::io::{BufReader, Read, Write};
    use super::urb_session::urb_loop;

    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定回环端口");
    let addr = listener.local_addr().expect("读取回环地址");
    let mut client = std::net::TcpStream::connect(addr).expect("连接回环");
    let (server_stream, _) = listener.accept().expect("接受连接");

    let reader = BufReader::new(server_stream.try_clone().expect("克隆读句柄"));
    // 刻意设置短读超时，模拟极端场景下 socket 超时事件，验证长连接不被误断开
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(25)))
        .expect("设置测试短超时");
    let writer = Arc::new(Mutex::new(BufWriter::new(server_stream)));
    let device = Arc::new(Mutex::new(Device::new(1, 40).expect("创建设备")));
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_t = Arc::clone(&shutdown);

    let handle = std::thread::spawn(move || {
        urb_loop(
            reader,
            writer,
            device,
            shutdown_t,
            DEFAULT_MAX_ISO_INFLIGHT,
            false,
        )
    });

    // 空闲超过 4 倍读超时窗口，连接必须保持存活并能正常响应后续命令
    std::thread::sleep(Duration::from_millis(120));

    // 发送一条 CMD_UNLINK(seq=77, target=999)，应收到 48 字节 RET_UNLINK
    let mut unlink_req = Vec::with_capacity(48);
    unlink_req.extend_from_slice(&0x0000_0002u32.to_be_bytes()); // CMD_UNLINK
    unlink_req.extend_from_slice(&77u32.to_be_bytes()); // seq
    unlink_req.extend_from_slice(&1u32.to_be_bytes()); // devid
    unlink_req.extend_from_slice(&0u32.to_be_bytes()); // direction
    unlink_req.extend_from_slice(&0u32.to_be_bytes()); // ep
    unlink_req.extend_from_slice(&999u32.to_be_bytes()); // target seq
    unlink_req.extend_from_slice(&[0u8; 24]); // padding
    client.write_all(&unlink_req).expect("发送 UNLINK");
    client.flush().expect("刷新");

    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("设置客户端超时");
    let mut reply = [0u8; 48];
    client.read_exact(&mut reply).expect("空闲超时后长连接仍应正常回复 RET_UNLINK");
    assert_eq!(u32::from_be_bytes([reply[0], reply[1], reply[2], reply[3]]), 0x0000_0004);
    assert_eq!(u32::from_be_bytes([reply[4], reply[5], reply[6], reply[7]]), 77);

    shutdown.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(client);
    let res = handle.join().expect("线程退出");
    assert!(res.is_ok(), "正常关机应无错返回: {res:?}");
}
