use super::setup::*;
use super::*;
use crate::SAMPLE_RATE;

fn dev() -> Device {
    Device::new(1, DEFAULT_LATENCY_MS).expect("设备创建应当成功")
}

#[test]
fn only_exposed_streams_reserve_audio_buffers() {
    for ms in [80, 140, 250] {
        let bytes = FRAME_BYTES * ms as usize;
        for (direction, playback, capture) in [
            (AudioDirection::Playback, bytes, 0),
            (AudioDirection::Capture, 0, bytes),
            (AudioDirection::Duplex, bytes, bytes),
        ] {
            let device = Device::with_direction(1, ms, direction).unwrap();
            assert_eq!(device.playback_ring.capacity(), playback);
            assert_eq!(device.capture_ring.capacity(), capture);
        }
    }
}

#[test]
fn single_direction_exposes_only_the_requested_stream() {
    for (direction, ep, link) in [(AudioDirection::Playback, 0x01, 1), (AudioDirection::Capture, 0x82, 6)] {
        let mut device = Device::with_direction(1, 80, direction).unwrap();
        let cfg = device.descriptors().config();
        assert_eq!(cfg.len(), 110);
        assert_eq!(cfg[4], 2);
        assert_eq!(&cfg[18..27], &[9, 0x24, 1, 0, 1, 40, 0, 1, 1]);
        assert_eq!(&cfg[58..63], &[9, 4, 1, 0, 0]);
        assert_eq!(&cfg[67..72], &[9, 4, 1, 1, 1]);
        assert_eq!(cfg[79], link);
        assert_eq!(&cfg[94..97], &[9, 5, ep]);
        let mut set = |request, index| device.handle_control(std_req(false, request, 1, index, 0), &[]).1;
        assert_eq!(set(REQUEST_SET_CONFIGURATION, 0), 0);
        assert_eq!(set(REQUEST_SET_INTERFACE, 2), Uac1Error::STALL);
        assert_eq!(set(REQUEST_SET_INTERFACE, 1), 0);
        assert_eq!(device.playback_active(), direction == AudioDirection::Playback);
        assert_eq!(device.capture_active(), direction == AudioDirection::Capture);
        assert_eq!(device.alt_setting(2), None);
    }
}

fn std_req(direction_in: bool, request: u8, value: u16, index: u16, length: u16) -> SetupPacket {
    SetupPacket {
        request_type: if direction_in { 0x80 } else { 0x00 },
        request,
        value,
        index,
        length,
    }
}

fn class_req(
    recipient: u8,
    direction_in: bool,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
) -> SetupPacket {
    SetupPacket {
        request_type: 0x20 | recipient | if direction_in { 0x80 } else { 0 },
        request,
        value,
        index,
        length,
    }
}

fn activate_playback(d: &mut Device) {
    assert_eq!(d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]).1, 0);
    assert_eq!(
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 1, 0), &[]).1,
        0
    );
    assert!(d.playback_active());
}

fn activate_capture(d: &mut Device) {
    assert_eq!(d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]).1, 0);
    assert_eq!(
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]).1,
        0
    );
    assert!(d.capture_active());
}

#[test]
fn setup_packet_parse() {
    let raw = [0x21, 0x01, 0x00, 0x02, 0x00, 0x00, 0x01, 0x00];
    let p = SetupPacket::parse(&raw);
    assert_eq!(p.request_type, 0x21);
    assert_eq!(p.request, AUDIO_SET_CUR);
    assert_eq!(p.value, 0x0200, "wValue 小端：高字节 = 选择子 2 (VOLUME)");
    assert_eq!(p.index, 0x0000);
    assert_eq!(p.length, 1);

    assert!(!p.direction_in(), "0x21 的 bit7 = 0，OUT 方向");
    assert!(!p.is_standard(), "0x21 是类请求");
    assert_eq!(p.recipient(), RECIPIENT_INTERFACE);
    assert_eq!(p.value_high(), 0x02);
    assert_eq!(p.value_low(), 0x00);
    assert_eq!(p.index_high(), 0x00);
    assert_eq!(p.index_low(), 0x00);
}

#[test]
fn setup_packet_parse_in_direction() {
    let p = SetupPacket::parse(&[0xA1, 0x81, 0x00, 0x02, 0x00, 0x05, 0x02, 0x00]);
    assert!(p.direction_in());
    assert!(!p.is_standard());
    assert_eq!(p.recipient(), RECIPIENT_INTERFACE);
    assert_eq!(p.index, 0x0500, "wIndex = 高字节实体 ID | 低字节接口号");
    assert_eq!(p.index_low(), 0, "低字节 = 接口号 0（AudioControl）");
    assert_eq!(p.index_high(), 5, "高字节 = 实体 ID = 录音 Feature Unit");
}

#[test]
fn control_get_descriptor() {
    let mut d = dev();

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 18), &[]);
    assert_eq!(status, 0);
    assert_eq!(data.len(), 18);
    assert_eq!(data, d.descriptors().device());

    let total = d.descriptors().config().len() as u16;
    let (data, status) = d.handle_control(
        std_req(true, REQUEST_GET_DESCRIPTOR, 0x0200, 0, total),
        &[],
    );
    assert_eq!(status, 0);
    assert_eq!(data.len(), total as usize);

    for index in 0u16..=3 {
        let (data, status) = d.handle_control(
            std_req(true, REQUEST_GET_DESCRIPTOR, 0x0300 | index, 0x0409, 255),
            &[],
        );
        assert_eq!(status, 0, "字符串索引 {index} 应当可取");
        assert_eq!(data, d.descriptors().string(index as u8).unwrap());
    }

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0600, 0, 10), &[]);
    assert_eq!(status, -32, "DEVICE_QUALIFIER 应当 STALL（全速设备没有）");
    assert!(data.is_empty());
}

#[test]
fn control_get_descriptor_truncates_to_wlength() {
    let mut d = dev();

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 8), &[]);
    assert_eq!(status, 0);
    assert_eq!(data.len(), 8, "必须按 wLength 截断");
    assert_eq!(data[0], 18, "bLength 仍应可读");

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 0), &[]);
    assert_eq!(status, 0);
    assert!(data.is_empty());

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 1000), &[]);
    assert_eq!(status, 0);
    assert_eq!(data.len(), 18);
}

#[test]
fn control_set_configuration() {
    let mut d = dev();
    assert_eq!(d.configuration(), 0, "上电默认未配置");

    activate_playback(&mut d);
    assert_eq!(d.alt_setting(1), Some(1));

    let (data, status) = d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
    assert_eq!(status, 0);
    assert!(data.is_empty());
    assert_eq!(d.configuration(), 1);
    assert_eq!(d.alt_setting(0), Some(0));
    assert_eq!(d.alt_setting(1), Some(0), "选择配置必须重置所有接口 alt");
    assert_eq!(d.alt_setting(2), Some(0));
    assert!(!d.playback_active());
    assert!(!d.capture_active());

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_CONFIGURATION, 0, 0, 1), &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![1]);

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 2, 0, 0), &[]);
    assert_eq!(status, -32);

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 0, 0, 0), &[]);
    assert_eq!(status, 0);
    assert_eq!(d.configuration(), 0);
}

#[test]
fn control_set_interface() {
    let mut d = dev();

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 1, 0), &[]);
    assert_eq!(status, -32, "配置为 0 时不允许 SET_INTERFACE");

    d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);

    for iface in [1u16, 2] {
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, iface, 0), &[]);
        assert_eq!(status, 0, "接口 {iface} alt 1 应当接受");
        assert_eq!(d.alt_setting(iface as u8), Some(1));
    }
    assert!(d.playback_active());
    assert!(d.capture_active());

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 0, 0), &[]);
    assert_eq!(status, -32, "AudioControl 接口只有 alt 0");
    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 0, 0), &[]);
    assert_eq!(status, 0, "接口 0 alt 0 合法");
    assert_eq!(d.alt_setting(0), Some(0));

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 3, 0), &[]);
    assert_eq!(status, -32, "接口号 3 不存在");

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 2, 1, 0), &[]);
    assert_eq!(status, -32, "alt 2 不存在");

    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 1, 0), &[]);
    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_INTERFACE, 0, 1, 1), &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![1]);

    let (_, status) = d.handle_control(std_req(true, REQUEST_GET_INTERFACE, 0, 5, 1), &[]);
    assert_eq!(status, -32);
}

#[test]
fn set_interface_alt0_resets_ring() {
    let mut d = dev();
    activate_playback(&mut d);
    assert_eq!(d.write_playback(&[7u8; FRAME_BYTES]), FRAME_BYTES);
    assert_eq!(d.playback_ring.len(), FRAME_BYTES);

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 1, 0), &[]);
    assert_eq!(status, 0);
    assert_eq!(d.playback_ring.len(), 0, "切回零带宽时必须清空缓冲");
    assert!(!d.playback_active());
}

#[test]
fn control_sampling_rate() {
    let mut d = dev();

    let rate = [0x80u8, 0xBB, 0x00];
    let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x01, 3);
    let (data, status) = d.handle_control(p, &rate);
    assert_eq!(status, 0, "48000 必须接受");
    assert!(data.is_empty());

    let p = class_req(RECIPIENT_ENDPOINT, true, AUDIO_GET_CUR, 0x0100, 0x01, 3);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![0x80, 0xBB, 0x00], "必须回 3 字节小端 24-bit");
    assert_eq!(bytes_to_rate(&data), 48_000);

    let rate = [0x44u8, 0xAC, 0x00];
    let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x01, 3);
    let (_, status) = d.handle_control(p, &rate);
    assert_eq!(status, -32, "44100 必须 STALL（描述符只声明 48000）");
    assert_eq!(d.sample_rate(), 48_000);

    let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x82, 3);
    let (_, status) = d.handle_control(p, &[0x80, 0xBB, 0x00]);
    assert_eq!(status, 0);

    for req in [AUDIO_GET_MIN, AUDIO_GET_MAX] {
        let p = class_req(RECIPIENT_ENDPOINT, true, req, 0x0100, 0x01, 3);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(bytes_to_rate(&data), 48_000);
    }

    let p = class_req(RECIPIENT_ENDPOINT, true, AUDIO_GET_RES, 0x0100, 0x01, 3);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(bytes_to_rate(&data), 1);

    let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x01, 2);
    let (_, status) = d.handle_control(p, &[0x80, 0xBB]);
    assert_eq!(status, -32);

    let p = class_req(RECIPIENT_ENDPOINT, true, AUDIO_GET_CUR, 0x0100, 0x05, 3);
    let (_, status) = d.handle_control(p, &[]);
    assert_eq!(status, -32);
}

#[test]
fn control_mute_volume() {
    let mut d = dev();

    assert!(!d.mute(), "默认不静音");
    let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0100, 0x0200, 1);
    let (_, status) = d.handle_control(p, &[1]);
    assert_eq!(status, 0);
    assert!(d.mute(), "SET_CUR 1 后应为静音");

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0100, 0x0200, 1);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![1]);

    let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0100, 0x0200, 1);
    d.handle_control(p, &[0]);
    assert!(!d.mute());

    let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0100, 0x0500, 1);
    let (_, status) = d.handle_control(p, &[1]);
    assert_eq!(status, 0);
    assert!(d.mute());

    let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0200, 0x0200, 2);
    let (_, status) = d.handle_control(p, &[0x00, 0xF4]);
    assert_eq!(status, 0);
    assert_eq!(d.volume_q8(), -12 * 256);

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0200, 0x0200, 2);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![0x00, 0xF4], "必须回有符号小端 2 字节");
    assert_eq!(i16::from_le_bytes([data[0], data[1]]), -3072);

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_MIN, 0x0200, 0x0200, 2);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(i16::from_le_bytes([data[0], data[1]]), -60 * 256);

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_MAX, 0x0200, 0x0200, 2);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(i16::from_le_bytes([data[0], data[1]]), 0);

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_RES, 0x0200, 0x0200, 2);
    let (data, status) = d.handle_control(p, &[]);
    assert_eq!(status, 0);
    assert_eq!(i16::from_le_bytes([data[0], data[1]]), 256);

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0100, 0x0900, 1);
    let (_, status) = d.handle_control(p, &[]);
    assert_eq!(status, -32, "实体 9 不存在");

    let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0700, 0x0200, 1);
    let (_, status) = d.handle_control(p, &[]);
    assert_eq!(status, -32);
}

#[test]
fn playback_inactive_discard() {
    let mut d = dev();

    let data = vec![0xAAu8; FRAME_BYTES];
    let accepted = d.write_playback(&data);
    assert_eq!(
        accepted,
        data.len(),
        "未激活时必须返回实际长度（接受并丢弃），不能返回 0 或报错"
    );
    assert_eq!(d.playback_ring.len(), 0, "丢弃即不写进缓冲");

    d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
    assert!(!d.playback_active());
    assert_eq!(d.write_playback(&data), data.len());
    assert_eq!(d.playback_ring.len(), 0);

    activate_playback(&mut d);
    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 1, 0), &[]);
    assert_eq!(d.write_playback(&data), data.len());
    assert_eq!(d.playback_ring.len(), 0);

    activate_playback(&mut d);
    assert_eq!(d.write_playback(&data), FRAME_BYTES);
    assert_eq!(d.playback_ring.len(), FRAME_BYTES);
}

#[test]
fn playback_wakes_on_second_cable_and_detects_already_buffered_data() {
    use std::sync::atomic::AtomicUsize;
    use std::task::{Wake, Waker};

    struct Counter(AtomicUsize);
    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let counter = Arc::new(Counter(AtomicUsize::new(0)));
    let waker = Waker::from(Arc::clone(&counter));
    let mut first = dev();
    let mut second = Device::new(2, DEFAULT_LATENCY_MS).unwrap();
    activate_playback(&mut first);
    activate_playback(&mut second);
    assert!(!first.poll_playback_ready(&waker));
    assert!(!second.poll_playback_ready(&waker));
    second.write_playback(&[1; 4]);
    second.write_playback(&[2; 4]);
    assert_eq!(counter.0.load(Ordering::Relaxed), 1);
    assert!(second.poll_playback_ready(&waker));
    first.write_playback(&[3; 4]);
    assert_eq!(counter.0.load(Ordering::Relaxed), 2);
}

#[test]
fn playback_active_writes_ring() {
    let mut d = dev();
    activate_playback(&mut d);

    let total = FRAME_BYTES * 3;
    assert_eq!(d.write_playback(&vec![1u8; total]), total);
    assert_eq!(d.playback_ring.len(), total);

    let cap = d.playback_ring.capacity();
    let extra = vec![2u8; cap];
    let written = d.write_playback(&extra);
    assert_eq!(written, cap - total, "只写入剩余空间");
    assert_eq!(d.playback_ring.len(), cap);
}

#[test]
fn capture_inactive_silence() {
    let mut d = dev();

    let mut out = vec![0xAAu8; FRAME_BYTES];
    let got = d.read_capture(&mut out);
    assert_eq!(got, out.len(), "未激活时必须返回已填充的长度");
    assert!(out.iter().all(|&b| b == 0), "未激活时必须填充数字静音");

    d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
    let mut out = vec![0x55u8; FRAME_BYTES];
    assert_eq!(d.read_capture(&mut out), out.len());
    assert!(out.iter().all(|&b| b == 0));

    activate_playback(&mut d);
    let mut out = vec![0x55u8; FRAME_BYTES];
    assert_eq!(d.read_capture(&mut out), out.len());
    assert!(out.iter().all(|&b| b == 0));

    let mut out = vec![0x11u8; 7];
    assert_eq!(d.read_capture(&mut out), 7);
    assert!(out.iter().all(|&b| b == 0));
}

#[test]
fn capture_active_reads_ring_data() {
    let mut d = dev();
    activate_capture(&mut d);

    let payload: Vec<u8> = (0..FRAME_BYTES * 2).map(|i| (i % 251) as u8).collect();
    assert_eq!(
        d.write_capture_data(&payload),
        CaptureWriteResult::Written(payload.len())
    );

    let mut out = vec![0u8; FRAME_BYTES * 2];
    assert_eq!(d.read_capture(&mut out), out.len());
    assert_eq!(out, payload, "录音应当读出录音缓冲里的数据");
}

#[test]
fn playback_and_capture_rings_are_isolated() {
    let mut d = dev();
    activate_playback(&mut d);
    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]);
    assert!(d.playback_active() && d.capture_active());

    let playback_payload = vec![0xA5u8; FRAME_BYTES * 2];
    assert_eq!(d.write_playback(&playback_payload), playback_payload.len());

    let mut captured = vec![0xFFu8; FRAME_BYTES * 2];
    assert_eq!(d.read_capture(&mut captured), captured.len());
    assert!(captured.iter().all(|&b| b == 0), "播放写入的数据不能串到录音方向");

    d.capture_ring.reset();
    d.write_capture_data(&[0x5Au8; FRAME_BYTES]);
    assert_eq!(
        d.playback_buffered(),
        FRAME_BYTES * 2,
        "播放缓冲水位不受录音影响"
    );
    assert_eq!(d.capture_buffered(), FRAME_BYTES);
}

#[test]
fn playback_data_path_upstream_reads_what_host_wrote() {
    let mut d = dev();
    activate_playback(&mut d);

    let payload: Vec<u8> = (0..FRAME_BYTES * 3).map(|i| (i % 173) as u8).collect();
    assert_eq!(d.write_playback(&payload), payload.len());
    assert_eq!(d.playback_buffered(), payload.len());

    let mut out = vec![0u8; payload.len()];
    assert_eq!(d.read_playback_data(&mut out), payload.len());
    assert_eq!(out, payload, "上层应取到主机写入的原始 PCM");
    assert_eq!(d.playback_buffered(), 0);

    assert_eq!(d.read_playback_data(&mut out), 0);
}

#[test]
fn capture_data_path_host_reads_what_upstream_wrote() {
    let mut d = dev();
    activate_capture(&mut d);

    let payload: Vec<u8> = (0..FRAME_BYTES * 2).map(|i| (i % 199) as u8).collect();
    assert_eq!(
        d.write_capture_data(&payload),
        CaptureWriteResult::Written(payload.len())
    );
    assert_eq!(d.capture_buffered(), payload.len());

    let mut out = vec![0u8; payload.len()];
    assert_eq!(d.read_capture(&mut out), payload.len());
    assert_eq!(out, payload, "主机应读到上层写入的麦克风 PCM");
    assert_eq!(d.capture_buffered(), 0);
}

#[test]
fn write_capture_data_discards_when_full() {
    let mut d = dev();
    activate_capture(&mut d);

    let cap = d.capture_ring.capacity();
    assert_eq!(
        d.write_capture_data(&vec![1u8; cap]),
        CaptureWriteResult::Written(cap)
    );
    assert_eq!(
        d.write_capture_data(&[2u8; FRAME_BYTES]),
        CaptureWriteResult::Overflow { written: 0 }
    );
    assert_eq!(d.capture_buffered(), cap);
}

#[test]
fn write_capture_inactive_when_not_activated() {
    let mut d = dev();
    assert!(!d.capture_active());

    let result = d.write_capture_data(&[0u8; FRAME_BYTES]);
    assert_eq!(
        result,
        CaptureWriteResult::Inactive,
        "端点未激活时必须报告 Inactive，而不是静默返回 0"
    );
    assert!(result.is_inactive());
    assert!(!result.is_overflow(), "Inactive 与 Overflow 语义不同");
    assert_eq!(result.written(), 0);
    assert_eq!(d.capture_buffered(), 0, "未激活时不应往缓冲里写");
}

#[test]
fn write_capture_inactive_when_configured_but_alt0() {
    let mut d = dev();
    d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
    assert!(!d.capture_active());

    assert_eq!(
        d.write_capture_data(&[0u8; FRAME_BYTES]),
        CaptureWriteResult::Inactive,
        "配置了但 alt=0（主机还没开流）也应是 Inactive"
    );
}

#[test]
fn write_capture_overflow_is_distinct_from_inactive() {
    let mut d = dev();
    activate_capture(&mut d);

    let cap = d.capture_ring.capacity();
    assert!(d.write_capture_data(&vec![0u8; cap]).is_ok());

    let result = d.write_capture_data(&[0u8; FRAME_BYTES]);
    assert_eq!(result, CaptureWriteResult::Overflow { written: 0 });
    assert!(result.is_overflow());
    assert!(
        !result.is_inactive(),
        "Overflow 与 Inactive 必须能区分开（产品语义完全不同）"
    );
}

#[test]
fn write_capture_partial_overflow_reports_written_count() {
    let mut d = dev();
    activate_capture(&mut d);

    let cap = d.capture_ring.capacity();
    let fill = cap - FRAME_BYTES / 2;
    assert!(d.write_capture_data(&vec![0u8; fill]).is_ok());

    let result = d.write_capture_data(&[0u8; FRAME_BYTES]);
    assert!(
        result.is_overflow(),
        "部分写入也应报告 Overflow，实际 {result:?}"
    );
    assert_eq!(
        result.written(),
        FRAME_BYTES / 2,
        "应报告实际写入的字节数"
    );
}

#[test]
fn write_capture_becomes_ok_after_deactivating_and_reactivating() {
    let mut d = dev();
    activate_capture(&mut d);

    let cap = d.capture_ring.capacity();
    assert!(d.write_capture_data(&vec![0u8; cap]).is_ok());
    assert!(d.write_capture_data(&[0u8; 16]).is_overflow());

    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 2, 0), &[]);
    assert_eq!(d.write_capture_data(&[0u8; 16]), CaptureWriteResult::Inactive);

    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]);
    assert_eq!(
        d.write_capture_data(&[0u8; 16]),
        CaptureWriteResult::Written(16)
    );
}

#[test]
fn capture_write_result_helpers() {
    assert_eq!(CaptureWriteResult::Written(192).written(), 192);
    assert!(CaptureWriteResult::Written(192).is_ok());
    assert!(!CaptureWriteResult::Written(192).is_inactive());

    assert_eq!(CaptureWriteResult::Overflow { written: 64 }.written(), 64);
    assert!(!CaptureWriteResult::Overflow { written: 64 }.is_ok());
    assert!(CaptureWriteResult::Overflow { written: 64 }.is_overflow());

    assert_eq!(CaptureWriteResult::Inactive.written(), 0);
    assert!(CaptureWriteResult::Inactive.is_inactive());
    assert!(!CaptureWriteResult::Inactive.is_ok());
}

#[test]
fn capture_underrun_is_digital_silence() {
    let mut d = dev();
    activate_capture(&mut d);

    let mut out = vec![0xAAu8; FRAME_BYTES];
    assert_eq!(d.read_capture(&mut out), FRAME_BYTES);
    assert!(out.iter().all(|&b| b == 0));

    d.write_capture_data(&[0x7Fu8; FRAME_BYTES / 2]);
    let mut out = vec![0xAAu8; FRAME_BYTES];
    assert_eq!(d.read_capture(&mut out), FRAME_BYTES);
    assert!(out[..FRAME_BYTES / 2].iter().all(|&b| b == 0x7F));
    assert!(out[FRAME_BYTES / 2..].iter().all(|&b| b == 0), "不足部分补 0");
}

#[test]
fn capture_keeps_frame_alignment_across_urbs() {
    let mut d = dev();
    activate_capture(&mut d);

    let payload = vec![0x42u8; FRAME_BYTES + FRAME_BYTES / 2];
    d.write_capture_data(&payload);

    let mut first = vec![0u8; 100];
    d.read_capture(&mut first);
    assert!(first.iter().all(|&b| b == 0x42));

    let mut second = vec![0u8; FRAME_BYTES - 100];
    d.read_capture(&mut second);
    assert!(second.iter().all(|&b| b == 0x42));

    let mut third = vec![0u8; FRAME_BYTES];
    d.read_capture(&mut third);
    assert!(third[..FRAME_BYTES / 2].iter().all(|&b| b == 0x42));
    assert!(third[FRAME_BYTES / 2..].iter().all(|&b| b == 0));
}

#[test]
fn capture_matches_frame_by_frame_across_urb_boundaries() {
    use std::collections::VecDeque;

    let mut device = Device::new(1, MIN_LATENCY_MS).unwrap();
    activate_capture(&mut device);
    let capacity = device.capture_ring.capacity();
    let mut queued = VecDeque::<u8>::new();
    let mut pending = VecDeque::new();

    // 刻意跨过环形缓冲末尾，并在半帧欠供后补入新数据，防止新样本覆盖已确定的静音。
    for (offset, (write, read)) in [
        (capacity - 17, FRAME_BYTES * 7 + 3),
        (capacity, FRAME_BYTES * 5 + 13),
        (0, capacity - 16),
        (31, 0),
        (0, 1),
        (capacity, FRAME_BYTES - 1),
        (0, capacity),
        (0, capacity + 7),
    ]
    .into_iter()
    .enumerate()
    {
        let payload: Vec<u8> = (0..write).map(|i| ((i + offset) % 251 + 1) as u8).collect();
        let accepted = write.min(capacity - queued.len());
        assert_eq!(device.write_capture_data(&payload).written(), accepted);
        queued.extend(&payload[..accepted]);

        // 参考模型每次只取一毫秒，先补齐整帧，再按主机请求长度消费。
        while pending.len() < read {
            let end = pending.len() + FRAME_BYTES;
            pending.extend(queued.drain(..queued.len().min(FRAME_BYTES)));
            pending.resize(end, 0u8);
        }
        let expected: Vec<_> = pending.drain(..read).collect();
        let mut actual = vec![0xFF; read];
        assert_eq!(device.read_capture(&mut actual), read);
        assert_eq!(actual, expected, "第 {offset} 次请求");
        assert_eq!(device.capture_buffered(), queued.len());
    }
}

#[test]
fn capture_deactivates_cleanly() {
    let mut d = dev();
    activate_capture(&mut d);
    d.write_capture_data(&[0x33u8; FRAME_BYTES]);

    let mut first = [0; 7];
    d.read_capture(&mut first);
    assert_eq!(first, [0x33; 7]);
    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 2, 0), &[]);
    assert!(!d.capture_active());
    let mut out = vec![0xFFu8; FRAME_BYTES];
    assert_eq!(d.read_capture(&mut out), FRAME_BYTES);
    assert!(out.iter().all(|&b| b == 0));

    d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]);
    assert!(d.capture_active());
    d.write_capture_data(&[0x42; FRAME_BYTES]);
    d.read_capture(&mut out);
    assert_eq!(out, [0x42; FRAME_BYTES], "重新激活后不得重放旧帧");
}

#[test]
fn capture_set_interface_zero_preserves_playback_ring() {
    let mut d = dev();
    activate_playback(&mut d);
    assert_eq!(d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]).1, 0);

    let payload = [0x5Au8; FRAME_BYTES * 2];
    assert_eq!(d.write_playback(&payload), payload.len());
    assert_eq!(d.playback_buffered(), payload.len());

    assert_eq!(d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 2, 0), &[]).1, 0);
    assert!(!d.capture_active());
    assert!(d.playback_active());
    assert_eq!(d.playback_buffered(), payload.len());
}

#[test]
fn control_set_address_and_get_status() {
    let mut d = dev();

    let (data, status) = d.handle_control(std_req(false, REQUEST_SET_ADDRESS, 3, 0, 0), &[]);
    assert_eq!(status, 0, "SET_ADDRESS 必须成功");
    assert!(data.is_empty());

    let (data, status) = d.handle_control(std_req(true, REQUEST_GET_STATUS, 0, 0, 2), &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![0, 0]);

    let (data, status) = d.handle_control(std_req(true, REQUEST_SYNCH_FRAME, 0, 0x81, 2), &[]);
    assert_eq!(status, 0);
    assert_eq!(data, vec![0, 0], "SYNCH_FRAME 稳定返回 0");

    for req in [REQUEST_CLEAR_FEATURE, REQUEST_SET_FEATURE] {
        let (_, status) = d.handle_control(std_req(false, req, 0, 0x81, 0), &[]);
        assert_eq!(status, 0);
    }

    let (_, status) = d.handle_control(std_req(false, REQUEST_SET_DESCRIPTOR, 0x0100, 0, 0), &[]);
    assert_eq!(status, -32);
    let (_, status) = d.handle_control(std_req(true, 0xFF, 0, 0, 0), &[]);
    assert_eq!(status, -32);
}

#[test]
fn device_metadata() {
    let d = Device::new(3, DEFAULT_LATENCY_MS).unwrap();
    assert_eq!(d.number(), 3);
    assert_eq!(d.bus_id(), "1-3");
    assert_eq!(d.product(), crate::branding::product_name(3));
    assert!(
        d.product().starts_with(crate::branding::DEVICE_PREFIX),
        "产品名必须带统一前缀（设备过滤依赖它）：{}",
        d.product()
    );
    assert_eq!(d.descriptors().product_id(), 0xCA00 + 3);
    assert_eq!(d.sample_rate(), SAMPLE_RATE);
    assert_eq!(d.configuration(), 0);
    assert_eq!(d.alt_setting(0), Some(0));
    assert_eq!(d.alt_setting(3), None, "接口 3 不存在");
    assert!(!d.playback_active());
    assert!(!d.capture_active());
}

#[test]
fn device_number_and_latency_validated() {
    assert!(Device::new(0, DEFAULT_LATENCY_MS).is_err(), "线缆号 0 非法");
    assert!(
        Device::new(super::super::MAX_CABLE_NUMBER + 1, DEFAULT_LATENCY_MS).is_err(),
        "线缆号越界"
    );
    assert!(Device::new(1, DEFAULT_LATENCY_MS).is_ok());

    let low = Device::new(1, 0).unwrap();
    assert_eq!(
        low.playback_ring.capacity(),
        FRAME_BYTES * MIN_LATENCY_MS as usize
    );
    assert_eq!(low.capture_ring.capacity(), low.playback_ring.capacity());
    let high = Device::new(1, 999_999).unwrap();
    assert_eq!(
        high.playback_ring.capacity(),
        FRAME_BYTES * MAX_LATENCY_MS as usize
    );
    assert_eq!(high.capture_ring.capacity(), high.playback_ring.capacity());
}

#[test]
fn device_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Device>();
    assert_send::<Descriptors>();
    assert_send::<SetupPacket>();
}

fn bytes_to_rate(b: &[u8]) -> u32 {
    u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16)
}
