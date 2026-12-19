//! USB/IP TCP 服务端与 UAC1 设备联合端到端集成测试。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream as ClientStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use submixr_virt::uac1::Device;
use submixr_virt::usbip::protocol::{
    encode_op_header, read_fixed_string, BasicHeader, OpHeader, SubmitBody,
    UsbipIsoPacketDescriptor, BASIC_HEADER_SIZE, BUSID_SIZE, CMD_SUBMIT, CMD_UNLINK,
    DEVICE_INFO_SIZE, DEVICE_LIST_ENTRY_SIZE, DIRECTION_IN, DIRECTION_OUT, NO_ISO_PACKETS,
    OP_REP_DEVLIST, OP_REP_IMPORT, OP_REQ_DEVLIST, OP_REQ_IMPORT, PROTOCOL_VERSION, RET_SUBMIT,
    RET_UNLINK, SPEED_FULL, STATUS_CONN_RESET, STATUS_OK, STATUS_PIPE,
};
use submixr_virt::usbip::{
    Server, ServerConfig, SharedDevice, DEFAULT_MAX_ISO_INFLIGHT, ENDPOINT_PLAYBACK,
};

/// 一条 URB 回复（RET_SUBMIT 或 RET_UNLINK）的解析结果。
#[derive(Debug)]
struct Reply {
    header: BasicHeader,
    status: i32,
    actual_length: u32,
    start_frame: u32,
    number_of_packets: u32,
    #[allow(dead_code)]
    error_count: u32,
    data: Vec<u8>,
    packets: Vec<UsbipIsoPacketDescriptor>,
}

fn be_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
}

fn be_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
}

fn read_reply(stream: &mut ClientStream, request_direction: u32) -> Reply {
    let mut header_bytes = [0u8; BASIC_HEADER_SIZE];
    stream.read_exact(&mut header_bytes).expect("读回复头");
    let header = BasicHeader::decode(&header_bytes).expect("解析回复头");

    if header.command == RET_UNLINK {
        let mut tail = [0u8; 28];
        stream.read_exact(&mut tail).expect("读 UNLINK 尾部");
        assert!(tail[4..].iter().all(|byte| *byte == 0), "UNLINK 保留区必须为 0");
        return Reply {
            header,
            status: be_i32(&tail, 0),
            actual_length: 0,
            start_frame: 0,
            number_of_packets: 0,
            error_count: 0,
            data: Vec::new(),
            packets: Vec::new(),
        };
    }

    assert_eq!(header.command, RET_SUBMIT, "只应收到 RET_SUBMIT / RET_UNLINK");
    let mut fixed = [0u8; 28];
    stream.read_exact(&mut fixed).expect("读 RET_SUBMIT 固定段");
    let status = be_i32(&fixed, 0);
    let actual_length = be_u32(&fixed, 4);
    let start_frame = be_u32(&fixed, 8);
    let number_of_packets = be_u32(&fixed, 12);
    let error_count = be_u32(&fixed, 16);
    assert_eq!(be_u32(&fixed, 20), 0, "padding 低 32 位必须为 0");
    assert_eq!(be_u32(&fixed, 24), 0, "padding 高 32 位必须为 0");

    let has_data = request_direction == DIRECTION_IN && status == STATUS_OK;
    let mut data = Vec::new();
    if has_data && actual_length > 0 {
        data = vec![0u8; actual_length as usize];
        stream.read_exact(&mut data).expect("读 RET_SUBMIT 数据");
    } else if request_direction == DIRECTION_OUT {
        debug_assert!(data.is_empty());
    }
    let mut packets = Vec::new();
    if number_of_packets != NO_ISO_PACKETS && number_of_packets != 0 {
        for _ in 0..number_of_packets {
            let mut raw = [0u8; 16];
            stream.read_exact(&mut raw).expect("读等时包描述符");
            packets.push(UsbipIsoPacketDescriptor::decode(&raw).expect("解析等时包"));
        }
    }
    Reply {
        header,
        status,
        actual_length,
        start_frame,
        number_of_packets,
        error_count,
        data,
        packets,
    }
}

struct TestServer {
    address: SocketAddr,
    server: Arc<Server>,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(device_count: usize) -> Self {
        let devices: Vec<SharedDevice> = (1..=device_count)
            .map(|number| Arc::new(Mutex::new(Device::new(number, 40).expect("创建设备"))))
            .collect();
        Self::start_with(devices)
    }

    fn start_with(devices: Vec<SharedDevice>) -> Self {
        let config = ServerConfig {
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
            devices,
            max_iso_inflight: DEFAULT_MAX_ISO_INFLIGHT,
            verbose: false,
        };
        Self::start_config(config)
    }

    fn start_config(config: ServerConfig) -> Self {
        let server = Arc::new(Server::new(config).expect("构造服务端"));
        let address = server.bind().expect("绑定端口");
        let shutdown = Arc::new(AtomicBool::new(false));
        let server_thread = server.clone();
        let shutdown_thread = shutdown.clone();
        let thread = thread::spawn(move || {
            server_thread.serve(shutdown_thread).expect("service loop");
        });
        Self {
            address,
            server,
            shutdown,
            thread: Some(thread),
        }
    }

    fn connect(&self) -> ClientStream {
        let stream = ClientStream::connect(self.address).expect("连接服务端");
        stream.set_nodelay(true).expect("禁用 Nagle");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("读超时");
        stream
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.server.wake_shutdown(&self.shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn send_op(stream: &mut ClientStream, code: u16) {
    stream.write_all(&encode_op_header(code, 0)).expect("发 OP 请求");
    stream.flush().expect("刷 OP 请求");
}

fn read_op(stream: &mut ClientStream) -> OpHeader {
    let mut raw = [0u8; 8];
    stream.read_exact(&mut raw).expect("读 OP 回包");
    OpHeader::decode(&raw).expect("解析 OP 回包")
}

fn control_submit(
    sequence: u32,
    setup: [u8; 8],
    direction: u32,
    transfer_len: u32,
    out: &[u8],
) -> Vec<u8> {
    let header = BasicHeader {
        command: CMD_SUBMIT,
        sequence,
        devid: 1,
        direction,
        ep: 0,
    };
    let body = SubmitBody {
        transfer_flags: 0,
        transfer_len,
        start_frame: 0,
        number_of_packets: NO_ISO_PACKETS,
        interval: 0,
        setup,
    };
    let mut frame = Vec::new();
    frame.extend_from_slice(&header.encode());
    frame.extend_from_slice(&body.encode());
    frame.extend_from_slice(out);
    frame
}

fn iso_submit(
    sequence: u32,
    endpoint: u32,
    direction: u32,
    packets: u32,
    packet_len: u32,
    out_len: usize,
) -> Vec<u8> {
    let header = BasicHeader {
        command: CMD_SUBMIT,
        sequence,
        devid: 1,
        direction,
        ep: endpoint,
    };
    let body = SubmitBody {
        transfer_flags: 0,
        transfer_len: packets * packet_len,
        start_frame: 0x40,
        number_of_packets: packets,
        interval: 1,
        setup: [0u8; 8],
    };
    let mut frame = Vec::new();
    frame.extend_from_slice(&header.encode());
    frame.extend_from_slice(&body.encode());
    frame.extend_from_slice(&vec![0x33u8; out_len]);
    for index in 0..packets {
        let descriptor = UsbipIsoPacketDescriptor {
            offset: index * packet_len,
            length: packet_len,
            actual_length: 0,
            status: 0,
        };
        frame.extend_from_slice(&descriptor.encode());
    }
    frame
}

fn import_device(server: &TestServer, busid: &str) -> ClientStream {
    let mut stream = server.connect();
    send_op(&mut stream, OP_REQ_IMPORT);
    let mut raw = [0u8; BUSID_SIZE];
    let bytes = busid.as_bytes();
    raw[..bytes.len()].copy_from_slice(bytes);
    stream.write_all(&raw).expect("发 busid");
    stream.flush().expect("刷 busid");
    let op = read_op(&mut stream);
    assert_eq!(op.code, OP_REP_IMPORT);
    assert_eq!(op.status, 0, "IMPORT 应成功");
    let mut info = [0u8; DEVICE_INFO_SIZE];
    stream.read_exact(&mut info).expect("读设备信息");
    stream
}

fn control_roundtrip(
    stream: &mut ClientStream,
    sequence: u32,
    setup: [u8; 8],
    direction: u32,
    transfer_len: u32,
    out: &[u8],
) -> Reply {
    let frame = control_submit(sequence, setup, direction, transfer_len, out);
    stream.write_all(&frame).expect("发控制 SUBMIT");
    stream.flush().expect("刷控制 SUBMIT");
    read_reply(stream, direction)
}

#[test]
fn integration_devlist() {
    let server = TestServer::start(2);
    let mut stream = server.connect();
    send_op(&mut stream, OP_REQ_DEVLIST);

    let mut head = [0u8; 12];
    stream.read_exact(&mut head).expect("读 DEVLIST 头部");
    assert_eq!(u16::from_be_bytes([head[0], head[1]]), PROTOCOL_VERSION);
    assert_eq!(u16::from_be_bytes([head[2], head[3]]), OP_REP_DEVLIST);
    assert_eq!(be_u32(&head, 4), 0, "DEVLIST status 必须为 0");
    assert_eq!(be_u32(&head, 8), 2, "应有 2 个设备");

    let mut entries = vec![0u8; 2 * DEVICE_LIST_ENTRY_SIZE];
    stream.read_exact(&mut entries).expect("读 DEVLIST 条目");
    assert_eq!(entries.len(), 648);

    assert_eq!(
        read_fixed_string(&entries[0..256]),
        "/sys/devices/platform/submixr/1-1"
    );
    assert_eq!(read_fixed_string(&entries[256..288]), "1-1");
    assert_eq!(be_u32(&entries, 288), 1);
    assert_eq!(be_u32(&entries, 292), 1);
    assert_eq!(be_u32(&entries, 296), SPEED_FULL);
    assert_eq!(u16::from_be_bytes([entries[300], entries[301]]), 0xFFFF);
    assert_eq!(u16::from_be_bytes([entries[302], entries[303]]), 0xCA01);
    assert_eq!(u16::from_be_bytes([entries[304], entries[305]]), 0x0001);
    assert_eq!(entries[309], 1);
    assert_eq!(entries[311], 3);
    assert_eq!(&entries[312..316], &[0x01, 0x01, 0x00, 0x00]);
    assert_eq!(&entries[316..320], &[0x01, 0x02, 0x00, 0x00]);
    assert_eq!(&entries[320..324], &[0x01, 0x02, 0x00, 0x00]);

    let second = &entries[DEVICE_LIST_ENTRY_SIZE..];
    assert_eq!(read_fixed_string(&second[256..288]), "1-2");
    assert_eq!(be_u32(second, 292), 2);
    assert_eq!(u16::from_be_bytes([second[302], second[303]]), 0xCA02);

    let mut extra = [0u8; 1];
    match stream.read(&mut extra) {
        Ok(0) => {}
        Ok(count) => panic!("DEVLIST 后不应有多余字节，读到 {count}"),
        Err(error) => panic!("DEVLIST 后应 EOF，实得 {error:?}"),
    }
}

#[test]
fn integration_import() {
    let server = TestServer::start(2);
    let mut stream = server.connect();
    send_op(&mut stream, OP_REQ_IMPORT);
    let mut busid = [0u8; BUSID_SIZE];
    busid[..3].copy_from_slice(b"1-2");
    stream.write_all(&busid).expect("发 busid");
    stream.flush().expect("刷 busid");

    let op = read_op(&mut stream);
    assert_eq!(op.code, OP_REP_IMPORT);
    assert_eq!(op.status, 0);

    let mut info = [0u8; DEVICE_INFO_SIZE];
    stream.read_exact(&mut info).expect("读设备信息");
    assert_eq!(
        read_fixed_string(&info[0..256]),
        "/sys/devices/platform/submixr/1-2"
    );
    assert_eq!(read_fixed_string(&info[256..288]), "1-2");
    assert_eq!(be_u32(&info, 288), 1);
    assert_eq!(be_u32(&info, 292), 2);
    assert_eq!(be_u32(&info, 296), SPEED_FULL);
    assert_eq!(u16::from_be_bytes([info[300], info[301]]), 0xFFFF);
    assert_eq!(u16::from_be_bytes([info[302], info[303]]), 0xCA02);

    let reply = control_roundtrip(
        &mut stream,
        1,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(reply.status, STATUS_OK);
    assert_eq!(reply.actual_length, 18);
    assert_eq!(reply.data.len(), 18);
    assert_eq!(reply.data[0], 18, "bLength");
    assert_eq!(reply.data[1], 0x01, "bDescriptorType = DEVICE");
    assert_eq!(&reply.data[8..10], &[0xFF, 0xFF], "idVendor 小端 0xFFFF");
}

#[test]
fn integration_import_unknown_busid() {
    let server = TestServer::start(1);
    let mut stream = server.connect();
    send_op(&mut stream, OP_REQ_IMPORT);
    let mut busid = [0u8; BUSID_SIZE];
    busid[..3].copy_from_slice(b"9-9");
    stream.write_all(&busid).expect("发 busid");
    stream.flush().expect("刷 busid");

    let op = read_op(&mut stream);
    assert_eq!(op.code, OP_REP_IMPORT);
    assert_eq!(op.status, 1, "未知 busid 必须回 status = 1");
    let mut extra = [0u8; 1];
    match stream.read(&mut extra) {
        Ok(0) => {}
        Ok(count) => panic!("失败回包不应带设备信息，多读 {count} 字节"),
        Err(error) => panic!("应 EOF，实得 {error:?}"),
    }
}

#[test]
fn integration_double_import_is_rejected() {
    let server = TestServer::start(1);

    let mut first = import_device(&server, "1-1");
    let alive = control_roundtrip(
        &mut first,
        1,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(alive.status, STATUS_OK, "第一个连接应正常工作");

    let mut second = server.connect();
    send_op(&mut second, OP_REQ_IMPORT);
    let mut busid = [0u8; BUSID_SIZE];
    busid[..3].copy_from_slice(b"1-1");
    second.write_all(&busid).expect("发 busid");
    second.flush().expect("刷 busid");

    let op = read_op(&mut second);
    assert_eq!(op.code, OP_REP_IMPORT);
    assert_eq!(op.status, 1, "设备已被占用时第二次 IMPORT 必须被拒绝");
    let mut extra = [0u8; 1];
    match second.read(&mut extra) {
        Ok(0) => {}
        Ok(count) => panic!("拒绝回包不应带设备信息，多读 {count} 字节"),
        Err(_) => {}
    }
    drop(second);

    let still_alive = control_roundtrip(
        &mut first,
        2,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(still_alive.status, STATUS_OK, "被拒绝的连接不应影响持有者");

    drop(first);
    let mut retry = None;
    for _ in 0..50 {
        thread::sleep(Duration::from_millis(20));
        let mut candidate = server.connect();
        send_op(&mut candidate, OP_REQ_IMPORT);
        let mut raw = [0u8; BUSID_SIZE];
        raw[..3].copy_from_slice(b"1-1");
        candidate.write_all(&raw).expect("发 busid");
        candidate.flush().expect("刷 busid");
        let op = read_op(&mut candidate);
        if op.status == 0 {
            retry = Some(candidate);
            break;
        }
    }
    let mut retry = retry.expect("原连接关闭后应能重新 IMPORT（租约正确释放）");
    let mut info = [0u8; DEVICE_INFO_SIZE];
    retry.read_exact(&mut info).expect("读设备信息");
    let after = control_roundtrip(
        &mut retry,
        3,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(after.status, STATUS_OK, "重新 IMPORT 后应正常工作");
    assert_eq!(after.data.len(), 18);
}

#[test]
fn integration_disconnect_resets_active_streams_before_reimport() {
    let device = Arc::new(Mutex::new(Device::new(1, 40).expect("创建设备")));
    let server = TestServer::start_with(vec![device.clone()]);
    let mut first = import_device(&server, "1-1");
    for (seq, setup) in [
        (1, [0, 9, 1, 0, 0, 0, 0, 0]),
        (2, [1, 11, 1, 0, 1, 0, 0, 0]),
        (3, [1, 11, 1, 0, 2, 0, 0, 0]),
    ] {
        let reply = control_roundtrip(&mut first, seq, setup, DIRECTION_OUT, 0, &[]);
        assert_eq!(reply.status, STATUS_OK);
    }
    {
        let mut dev = device.lock().unwrap();
        dev.write_playback(&[1; 192]);
        dev.write_capture_data(&[2; 192]);
        assert_eq!(
            (dev.playback_buffered(), dev.capture_buffered()),
            (192, 192)
        );
    }

    // 主机未发送停流控制包就断开，读到 EOF 时服务端应已完成清理。
    first.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(first.read(&mut [0]).unwrap(), 0);
    {
        let dev = device.lock().unwrap();
        assert!(!dev.playback_active() && !dev.capture_active());
        assert_eq!((dev.playback_buffered(), dev.capture_buffered()), (0, 0));
    }

    let mut next = import_device(&server, "1-1");
    let reply = control_roundtrip(
        &mut next,
        4,
        [0x80, 8, 0, 0, 0, 0, 1, 0],
        DIRECTION_IN,
        1,
        &[],
    );
    assert_eq!(reply.data, [0], "新连接应从未配置状态开始");
}

#[test]
fn integration_unsupported_op_disconnects() {
    let server = TestServer::start(1);
    let mut stream = server.connect();
    send_op(&mut stream, OP_REP_DEVLIST);
    let mut buffer = [0u8; 8];
    match stream.read(&mut buffer) {
        Ok(0) => {}
        Ok(count) => panic!("不应有回包，读到 {count} 字节"),
        Err(_) => {}
    }
}

#[test]
fn integration_control_transfers() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let device_descriptor = control_roundtrip(
        &mut stream,
        10,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(device_descriptor.status, STATUS_OK);
    assert_eq!(device_descriptor.actual_length, 18);
    assert_eq!(device_descriptor.data.len(), 18);

    assert_eq!(device_descriptor.header.command, RET_SUBMIT);
    assert_eq!(device_descriptor.header.sequence, 10);
    assert_eq!(device_descriptor.header.devid, 0, "devid 必须为 0");
    assert_eq!(device_descriptor.header.direction, 0, "direction 必须为 0");
    assert_eq!(device_descriptor.header.ep, 0, "ep 必须为 0");

    let set_configuration = control_roundtrip(
        &mut stream,
        11,
        [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(set_configuration.status, STATUS_OK);
    assert_eq!(set_configuration.actual_length, 0);

    let get_configuration = control_roundtrip(
        &mut stream,
        12,
        [0x80, 0x08, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00],
        DIRECTION_IN,
        1,
        &[],
    );
    assert_eq!(get_configuration.status, STATUS_OK);
    assert_eq!(get_configuration.data, vec![1]);

    let stall = control_roundtrip(
        &mut stream,
        13,
        [0x80, 0x06, 0x00, 0x0F, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(stall.status, STATUS_PIPE);
    assert_eq!(stall.actual_length, 0);
    assert!(stall.data.is_empty());

    let after_stall = control_roundtrip(
        &mut stream,
        14,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(after_stall.status, STATUS_OK);
    assert_eq!(after_stall.data.len(), 18);

    let truncated = control_roundtrip(
        &mut stream,
        15,
        [0x80, 0x06, 0x00, 0x02, 0x00, 0x00, 0x09, 0x00],
        DIRECTION_IN,
        9,
        &[],
    );
    assert_eq!(truncated.status, STATUS_OK);
    assert_eq!(truncated.data.len(), 9);
    assert_eq!(truncated.data[1], 0x02, "bDescriptorType = CONFIGURATION");
}

#[test]
fn integration_playback_and_capture() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let setup_configuration = control_roundtrip(
        &mut stream,
        20,
        [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(setup_configuration.status, STATUS_OK);
    for (sequence, interface) in [(21u32, 1u8), (22, 2)] {
        let reply = control_roundtrip(
            &mut stream,
            sequence,
            [0x01, 0x0B, 0x01, 0x00, interface, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(reply.status, STATUS_OK, "SET_INTERFACE({interface}) 应成功");
    }

    stream
        .write_all(&iso_submit(30, ENDPOINT_PLAYBACK, DIRECTION_OUT, 1, 192, 192))
        .expect("发等时 OUT");
    stream.flush().expect("刷等时 OUT");
    let playback = read_reply(&mut stream, DIRECTION_OUT);
    assert_eq!(playback.status, STATUS_OK);
    assert_eq!(playback.actual_length, 192);
    assert_eq!(playback.header.devid, 0);
    assert_eq!(playback.header.direction, 0);
    assert_eq!(playback.header.ep, 0);
    assert_eq!(playback.number_of_packets, 1);
    assert_eq!(playback.packets.len(), 1);
    assert_eq!(playback.packets[0].actual_length, 192);
    assert_eq!(playback.packets[0].status, STATUS_OK);
    assert_eq!(playback.start_frame, 0x40, "start_frame 应原样带回");

    stream
        .write_all(&iso_submit(31, 0x82, DIRECTION_IN, 1, 192, 0))
        .expect("发等时 IN");
    stream.flush().expect("刷等时 IN");
    let capture = read_reply(&mut stream, DIRECTION_IN);
    assert_eq!(capture.status, STATUS_OK);
    assert_eq!(capture.actual_length, 192, "欠载也要回满长度，不能缩短");
    assert_eq!(capture.data.len(), 192);
    assert!(
        capture.data.iter().all(|byte| *byte == 0),
        "无音源时录音应为数字静音，实得首字节 {:#04X}",
        capture.data[0]
    );
    assert_eq!(capture.packets.len(), 1);
    assert_eq!(capture.packets[0].actual_length, 192);
}

#[test]
fn integration_capture_inactive_is_silence() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let setup_configuration = control_roundtrip(
        &mut stream,
        90,
        [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(setup_configuration.status, STATUS_OK);

    stream
        .write_all(&iso_submit(91, 0x82, DIRECTION_IN, 2, 192, 0))
        .expect("发等时 IN");
    stream.flush().expect("刷等时 IN");
    let capture = read_reply(&mut stream, DIRECTION_IN);
    assert_eq!(capture.status, STATUS_OK, "未激活录音必须返回成功");
    assert_eq!(capture.actual_length, 384);
    assert_eq!(capture.data.len(), 384);
    assert!(capture.data.iter().all(|byte| *byte == 0), "未激活录音应为数字静音");
    assert_eq!(capture.packets.len(), 2);
    assert!(capture.packets.iter().all(|packet| packet.status == STATUS_OK));
    assert!(capture.packets.iter().all(|packet| packet.actual_length == 192));
}

#[test]
fn integration_iso_pacing_is_per_endpoint() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let setup_configuration = control_roundtrip(
        &mut stream,
        40,
        [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(setup_configuration.status, STATUS_OK);
    let setup_interface = control_roundtrip(
        &mut stream,
        41,
        [0x01, 0x0B, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(setup_interface.status, STATUS_OK);

    let mut batch = Vec::new();
    batch.extend_from_slice(&iso_submit(50, 0x82, DIRECTION_IN, 10, 192, 0));
    batch.extend_from_slice(&iso_submit(51, 0x82, DIRECTION_IN, 10, 192, 0));
    stream.write_all(&batch).expect("发两条等时 URB");
    stream.flush().expect("刷等时 URB");

    let first = read_reply(&mut stream, DIRECTION_IN);
    let first_at = Instant::now();
    assert_eq!(first.header.sequence, 50);
    assert_eq!(first.number_of_packets, 10);
    assert_eq!(first.actual_length, 10 * 192);
    assert_eq!(first.packets.len(), 10);

    let second = read_reply(&mut stream, DIRECTION_IN);
    let second_at = Instant::now();
    assert_eq!(second.header.sequence, 51);
    assert_eq!(second.number_of_packets, 10);

    let gap = second_at.duration_since(first_at);
    assert!(
        gap >= Duration::from_millis(4),
        "两条等时 URB 的回复间隔应约 10ms，实测 {gap:?}（说明完成时刻没有逐端点累加）"
    );

    stream
        .write_all(&iso_submit(52, ENDPOINT_PLAYBACK, DIRECTION_OUT, 1, 192, 192))
        .expect("发播放 URB");
    stream.flush().expect("刷播放 URB");
    let playback = read_reply(&mut stream, DIRECTION_OUT);
    assert_eq!(playback.header.sequence, 52);
    assert_eq!(playback.status, STATUS_OK);
}

#[test]
fn integration_iso_inflight_limit_applies_across_endpoints() {
    let mut config = ServerConfig::from_owned_devices(vec![Device::new(1, 40).expect("创建设备")])
        .with_port(0);
    config.max_iso_inflight = 1;
    let server = TestServer::start_config(config);
    let mut stream = import_device(&server, "1-1");

    // 第二个端点虽先到期，但并发上限为 1 时必须等待首条回复发出。
    let mut batch = iso_submit(54, ENDPOINT_PLAYBACK, DIRECTION_OUT, 100, 192, 19200);
    batch.extend_from_slice(&iso_submit(55, 0x82, DIRECTION_IN, 1, 192, 0));
    stream.write_all(&batch).expect("提交双端点请求");
    assert_eq!(read_reply(&mut stream, DIRECTION_OUT).header.sequence, 54);
    assert_eq!(read_reply(&mut stream, DIRECTION_IN).header.sequence, 55);
}

#[test]
fn integration_unlink_releases_full_queue_before_unrelated_deadlines() {
    let mut config =
        ServerConfig::from_owned_devices(vec![Device::new(1, 40).expect("创建设备")]).with_port(0);
    config.max_iso_inflight = 2;
    let server = TestServer::start_config(config);
    let mut stream = import_device(&server, "1-1");

    // 录音占满两个名额，取消队尾后，另一端点不应等到首个长录音完成。
    let mut batch = iso_submit(1, 0x82, DIRECTION_IN, 200, 192, 0);
    batch.extend(iso_submit(2, 0x82, DIRECTION_IN, 10, 192, 0));
    let unlink = BasicHeader {
        command: CMD_UNLINK,
        sequence: 3,
        devid: 1,
        direction: 0,
        ep: 0,
    };
    batch.extend(unlink.encode());
    batch.extend(2u32.to_be_bytes());
    batch.extend([0; 24]);
    batch.extend(iso_submit(
        4,
        ENDPOINT_PLAYBACK,
        DIRECTION_OUT,
        10,
        192,
        1920,
    ));
    stream
        .write_all(&batch)
        .expect("提交满队列后取消并恢复播放");

    let mut replies = [
        read_reply(&mut stream, DIRECTION_IN),
        read_reply(&mut stream, DIRECTION_IN),
    ];
    replies.sort_by_key(|reply| reply.header.sequence);
    assert_eq!(replies[0].header.sequence, 2, "已取消的请求应先完成");
    assert_eq!(replies[0].header.command, RET_SUBMIT);
    assert_eq!(replies[1].header.sequence, 3);
    assert_eq!(replies[1].header.command, RET_UNLINK);
    assert!(replies
        .iter()
        .all(|reply| reply.status == STATUS_CONN_RESET));

    let playback = read_reply(&mut stream, DIRECTION_OUT);
    assert_eq!(playback.header.sequence, 4);
    assert_eq!(playback.status, STATUS_OK);
    let capture = read_reply(&mut stream, DIRECTION_IN);
    assert_eq!(capture.header.sequence, 1);
    assert_eq!(capture.status, STATUS_OK);
    assert_eq!(capture.actual_length, 200 * 192);
}

#[test]
fn integration_early_iso_packet_is_tolerated() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    stream
        .write_all(&iso_submit(60, ENDPOINT_PLAYBACK, DIRECTION_OUT, 1, 192, 192))
        .expect("发首包");
    stream.flush().expect("刷首包");
    let early = read_reply(&mut stream, DIRECTION_OUT);
    assert_eq!(early.status, STATUS_OK, "首包早到必须成功，不能报错");
    assert_eq!(early.actual_length, 192);
    assert_eq!(early.header.devid, 0);

    let alive = control_roundtrip(
        &mut stream,
        61,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(alive.status, STATUS_OK);
    assert_eq!(alive.data.len(), 18);
}

#[test]
fn integration_unlink() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let setup_configuration = control_roundtrip(
        &mut stream,
        70,
        [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(setup_configuration.status, STATUS_OK);
    let setup_interface = control_roundtrip(
        &mut stream,
        71,
        [0x01, 0x0B, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00],
        DIRECTION_OUT,
        0,
        &[],
    );
    assert_eq!(setup_interface.status, STATUS_OK);

    stream
        .write_all(&iso_submit(80, 0x82, DIRECTION_IN, 200, 192, 0))
        .expect("发长等时 URB");
    let unlink_header = BasicHeader {
        command: CMD_UNLINK,
        sequence: 81,
        devid: 1,
        direction: 0,
        ep: 0,
    };
    let mut unlink = Vec::new();
    unlink.extend_from_slice(&unlink_header.encode());
    unlink.extend_from_slice(&80u32.to_be_bytes());
    unlink.extend_from_slice(&[0u8; 24]);
    stream.write_all(&unlink).expect("发 UNLINK");
    stream.flush().expect("刷 UNLINK");

    let mut unlink_reply = None;
    let mut cancelled_reply = None;
    for _ in 0..2 {
        let reply = read_reply(&mut stream, DIRECTION_IN);
        match reply.header.command {
            RET_UNLINK => unlink_reply = Some(reply),
            RET_SUBMIT => cancelled_reply = Some(reply),
            other => panic!("意外的回复命令 0x{other:08X}"),
        }
    }

    let unlink_reply = unlink_reply.expect("应收到 RET_UNLINK");
    assert_eq!(unlink_reply.header.sequence, 81);
    assert_eq!(unlink_reply.header.devid, 0);
    assert_eq!(unlink_reply.header.direction, 0);
    assert_eq!(unlink_reply.header.ep, 0);
    assert_eq!(unlink_reply.status, STATUS_CONN_RESET, "取消成功回 -104");

    let cancelled_reply = cancelled_reply.expect("被取消的 URB 也要回包");
    assert_eq!(cancelled_reply.header.sequence, 80);
    assert_eq!(cancelled_reply.status, STATUS_CONN_RESET);
    assert_eq!(cancelled_reply.actual_length, 0);
    assert_eq!(cancelled_reply.packets.len(), 200);
    assert!(cancelled_reply.packets.iter().all(|packet| packet.status == STATUS_CONN_RESET));
    assert!(cancelled_reply.packets.iter().all(|packet| packet.actual_length == 0));

    // 复用同一连接恢复录音，不应继续等被取消的 200 ms 预约到期。
    let resumed_at = Instant::now();
    stream
        .write_all(&iso_submit(83, 2, DIRECTION_IN, 10, 192, 0))
        .expect("重新提交录音请求");
    let resumed = read_reply(&mut stream, DIRECTION_IN);
    let elapsed = resumed_at.elapsed();
    assert_eq!(resumed.header.sequence, 83);
    assert_eq!(resumed.status, STATUS_OK);
    assert_eq!(resumed.actual_length, 1920);
    assert!(
        elapsed < Duration::from_millis(150),
        "恢复录音耗时 {elapsed:?}"
    );

    let alive = control_roundtrip(
        &mut stream,
        82,
        [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        DIRECTION_IN,
        18,
        &[],
    );
    assert_eq!(alive.status, STATUS_OK);
}

#[test]
fn integration_unlink_missing_target() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let unlink_header = BasicHeader {
        command: CMD_UNLINK,
        sequence: 2,
        devid: 1,
        direction: 0,
        ep: 0,
    };
    let mut unlink = Vec::new();
    unlink.extend_from_slice(&unlink_header.encode());
    unlink.extend_from_slice(&9999u32.to_be_bytes());
    unlink.extend_from_slice(&[0u8; 24]);
    stream.write_all(&unlink).expect("发 UNLINK");
    stream.flush().expect("刷 UNLINK");

    let reply = read_reply(&mut stream, DIRECTION_IN);
    assert_eq!(reply.header.command, RET_UNLINK);
    assert_eq!(reply.status, STATUS_OK);
}

#[test]
fn integration_unsupported_urb_command_disconnects() {
    let server = TestServer::start(1);
    let mut stream = import_device(&server, "1-1");

    let header = BasicHeader {
        command: 0x0000_00FF,
        sequence: 1,
        devid: 1,
        direction: 0,
        ep: 0,
    };
    stream.write_all(&header.encode()).expect("发未知命令");
    stream.flush().expect("刷未知命令");

    let mut buffer = [0u8; 8];
    match stream.read(&mut buffer) {
        Ok(0) => {}
        Ok(count) => panic!("不应有回包，读到 {count} 字节"),
        Err(_) => {}
    }
}
