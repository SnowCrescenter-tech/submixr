use super::wire::write_fixed_string;
use super::*;

fn be_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
}

fn be_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
}

fn be_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes(bytes[offset..offset + 2].try_into().expect("2 字节"))
}

fn iso_request(sequence: u32, endpoint: u32, direction: u32, count: u32, length: u32) -> SubmitRequest {
    let packets = (0..count)
        .map(|index| UsbipIsoPacketDescriptor {
            offset: index * length,
            length,
            actual_length: 0,
            status: 0,
        })
        .collect();
    SubmitRequest {
        header: BasicHeader {
            command: CMD_SUBMIT,
            sequence,
            devid: 1,
            direction,
            ep: endpoint,
        },
        body: SubmitBody {
            transfer_flags: 0,
            transfer_len: count * length,
            start_frame: 0x100,
            number_of_packets: count,
            interval: 1,
            setup: [0u8; 8],
        },
        out: Vec::new(),
        packets,
    }
}

fn non_iso_request(sequence: u32, endpoint: u32, direction: u32, transfer_len: u32) -> SubmitRequest {
    SubmitRequest {
        header: BasicHeader {
            command: CMD_SUBMIT,
            sequence,
            devid: 3,
            direction,
            ep: endpoint,
        },
        body: SubmitBody {
            transfer_flags: 0,
            transfer_len,
            start_frame: 7,
            number_of_packets: NO_ISO_PACKETS,
            interval: 0,
            setup: [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
        },
        out: Vec::new(),
        packets: Vec::new(),
    }
}

#[test]
fn op_header_roundtrip() {
    let header = OpHeader::new(OP_REQ_DEVLIST, 0);
    let bytes = header.encode();
    assert_eq!(bytes.len(), OP_HEADER_SIZE);
    assert_eq!(&bytes[0..2], &[0x01, 0x11]);
    assert_eq!(&bytes[2..4], &[0x80, 0x05]);
    assert_eq!(&bytes[4..8], &[0x00, 0x00, 0x00, 0x00]);
    assert_eq!(OpHeader::decode(&bytes).expect("解码"), header);

    let with_status = OpHeader::new(OP_REP_IMPORT, 0x0102_0304);
    assert_eq!(&with_status.encode()[4..8], &[0x01, 0x02, 0x03, 0x04]);

    let mut cursor = &bytes[..];
    assert_eq!(read_op_header(&mut cursor).expect("读取"), header);

    let wrong_version = [0x01u8, 0x00, 0x80, 0x05, 0, 0, 0, 0];
    let mut cursor = &wrong_version[..];
    match read_op_header(&mut cursor) {
        Err(UsbIpError::UnsupportedVersion(version)) => assert_eq!(version, 0x0100),
        other => panic!("应返回 UnsupportedVersion，实际 {other:?}"),
    }

    assert!(matches!(OpHeader::decode(&[0u8; 4]), Err(UsbIpError::Protocol(_))));
}

#[test]
fn submit_body_parse() {
    let mut raw = Vec::with_capacity(SUBMIT_BODY_SIZE);
    raw.extend_from_slice(&0x0A0B_0C0Du32.to_be_bytes());
    raw.extend_from_slice(&1920u32.to_be_bytes());
    raw.extend_from_slice(&0x1234_5678u32.to_be_bytes());
    raw.extend_from_slice(&NO_ISO_PACKETS.to_be_bytes());
    raw.extend_from_slice(&1u32.to_be_bytes());
    raw.extend_from_slice(&[0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00]);
    assert_eq!(raw.len(), SUBMIT_BODY_SIZE);

    let mut cursor = &raw[..];
    let body = read_submit_body(&mut cursor, BasicHeader::default()).expect("解析主体");
    assert_eq!(body.transfer_flags, 0x0A0B_0C0D);
    assert_eq!(body.transfer_len, 1920);
    assert_eq!(body.start_frame, 0x1234_5678);
    assert_eq!(body.number_of_packets, NO_ISO_PACKETS);
    assert_eq!(body.number_of_packets, u32::MAX);
    assert!(!body.is_isochronous());
    assert_eq!(body.interval, 1);
    assert_eq!(body.setup, [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00]);

    let mut iso_body = body;
    iso_body.number_of_packets = 10;
    assert!(iso_body.is_isochronous());
    iso_body.number_of_packets = 0;
    assert!(!iso_body.is_isochronous());

    assert_eq!(SubmitBody::decode(&body.encode()).expect("往返"), body);
}

#[test]
fn ret_submit_layout() {
    let request = iso_request(42, 0x82, DIRECTION_IN, 10, 192);
    let mut packets = request.packets.clone();
    let data = vec![0xA5u8; 1920];
    mark_iso_packets(&mut packets, data.len());

    let frame = encode_ret_submit(&request, STATUS_OK, data.len() as u32, &data, &packets, 0);
    assert_eq!(RET_HEADER_SIZE, 48);
    assert_eq!(frame.len(), RET_HEADER_SIZE + 1920 + 10 * ISO_PACKET_SIZE);
    assert_eq!(frame.len(), 48 + 1920 + 160);

    assert_eq!(be_u32(&frame, 0), RET_SUBMIT);
    assert_eq!(be_u32(&frame, 4), 42);
    assert_eq!(be_i32(&frame, 20), STATUS_OK);
    assert_eq!(be_u32(&frame, 24), 1920);
    assert_eq!(be_u32(&frame, 28), 0x100);
    assert_eq!(be_u32(&frame, 32), 10);
    assert_eq!(be_u32(&frame, 36), 0);
    assert_eq!(be_u32(&frame, 40), 0);
    assert_eq!(be_u32(&frame, 44), 0);

    assert_eq!(frame[48], 0xA5);
    let first_packet = &frame[48 + 1920..48 + 1920 + ISO_PACKET_SIZE];
    assert_eq!(be_u32(first_packet, 0), 0);
    assert_eq!(be_u32(first_packet, 4), 192);
    assert_eq!(be_u32(first_packet, 8), 192);
    assert_eq!(be_i32(first_packet, 12), STATUS_OK);
    let last_packet = &frame[48 + 1920 + 9 * ISO_PACKET_SIZE..];
    assert_eq!(be_u32(last_packet, 0), 9 * 192);

    let plain = non_iso_request(7, 0, DIRECTION_IN, 18);
    let plain_frame = encode_ret_submit(&plain, STATUS_OK, 18, &[1u8; 18], &[], 0);
    assert_eq!(plain_frame.len(), RET_HEADER_SIZE + 18);
    assert_eq!(be_u32(&plain_frame, 24), 18);
    assert_eq!(be_u32(&plain_frame, 28), 0);
    assert_eq!(be_u32(&plain_frame, 32), NO_ISO_PACKETS);

    let failed = encode_ret_submit(&request, STATUS_PIPE, 1920, &data, &packets, 10);
    assert_eq!(failed.len(), RET_HEADER_SIZE + 10 * ISO_PACKET_SIZE);
    assert_eq!(be_i32(&failed, 20), STATUS_PIPE);
    assert_eq!(be_u32(&failed, 24), 0);
}

#[test]
fn ret_submit_reuses_buffer_across_capture_playback_and_cancel() {
    let mut capture = iso_request(42, 0x82, DIRECTION_IN, 10, 192);
    let mut playback = iso_request(43, 1, DIRECTION_OUT, 10, 192);
    let mut cancelled = iso_request(44, 0x82, DIRECTION_IN, 1, 192);
    let data = [0xA5; 1920];
    mark_iso_packets(&mut capture.packets, data.len());
    mark_iso_packets(&mut playback.packets, data.len());
    mark_iso_error(&mut cancelled.packets, STATUS_CONN_RESET);
    let mut frame = Vec::with_capacity(RET_HEADER_SIZE + data.len() + 10 * ISO_PACKET_SIZE);
    let allocation = (frame.as_ptr(), frame.capacity());

    for (request, status, payload, errors) in [
        (&capture, STATUS_OK, data.as_slice(), 0),
        (&playback, STATUS_OK, &[][..], 0),
        (&cancelled, STATUS_CONN_RESET, data.as_slice(), 1),
        (&capture, STATUS_OK, data.as_slice(), 0),
    ] {
        let expected = encode_ret_submit(request, status, 1920, payload, &request.packets, errors);
        encode_ret_submit_into(
            &mut frame,
            request,
            status,
            1920,
            payload,
            &request.packets,
            errors,
        );
        assert_eq!(frame, expected);
        assert_eq!((frame.as_ptr(), frame.capacity()), allocation);
    }
}

#[test]
fn ret_submit_zero_ids() {
    let request = iso_request(9, 0x82, DIRECTION_IN, 2, 192);
    assert_eq!(request.header.devid, 1);
    assert_eq!(request.header.ep, 0x82);

    let frame = encode_ret_submit(&request, STATUS_OK, 0, &[], &request.packets, 0);
    assert_eq!(be_u32(&frame, 0), RET_SUBMIT);
    assert_eq!(be_u32(&frame, 4), 9);
    assert_eq!(be_u32(&frame, 8), 0, "devid 必须为 0");
    assert_eq!(be_u32(&frame, 12), 0, "direction 必须为 0");
    assert_eq!(be_u32(&frame, 16), 0, "endpoint 必须为 0");

    let mut buffer = Vec::new();
    write_ret_submit(&mut buffer, &request, STATUS_OK, 0, &[], &request.packets, 0)
        .expect("写出 RET_SUBMIT");
    assert_eq!(buffer, frame);

    let unlink = encode_ret_unlink(11, STATUS_CONN_RESET);
    assert_eq!(be_u32(&unlink, 0), RET_UNLINK);
    assert_eq!(be_u32(&unlink, 4), 11);
    assert_eq!(be_u32(&unlink, 8), 0);
    assert_eq!(be_u32(&unlink, 12), 0);
    assert_eq!(be_u32(&unlink, 16), 0);
}

#[test]
fn iso_packets_parse() {
    let mut raw = Vec::with_capacity(3 * ISO_PACKET_SIZE);
    for index in 0..3u32 {
        raw.extend_from_slice(&(index * 192).to_be_bytes());
        raw.extend_from_slice(&192u32.to_be_bytes());
        raw.extend_from_slice(&0u32.to_be_bytes());
        raw.extend_from_slice(&0i32.to_be_bytes());
    }
    let mut cursor = &raw[..];
    let packets = read_iso_packets(&mut cursor, 3).expect("解析等时包");
    assert_eq!(packets.len(), 3);
    assert_eq!(packets[0].offset, 0);
    assert_eq!(packets[1].offset, 192);
    assert_eq!(packets[2].offset, 384);
    assert_eq!(packets[2].length, 192);
    assert_eq!(packets[0].encode().len(), ISO_PACKET_SIZE);
    assert_eq!(
        UsbipIsoPacketDescriptor::decode(&packets[1].encode()).expect("往返"),
        packets[1]
    );

    let mut empty_cursor = &raw[..];
    assert!(read_iso_packets(&mut empty_cursor, NO_ISO_PACKETS)
        .expect("非等时")
        .is_empty());
    assert!(read_iso_packets(&mut empty_cursor, 0).expect("零包").is_empty());

    let mut cursor = &raw[..];
    assert!(matches!(
        read_iso_packets(&mut cursor, MAX_ISO_PACKETS + 1),
        Err(UsbIpError::TooManyIsoPackets(_))
    ));
}

#[test]
fn devlist_format() {
    let device = DeviceInfo {
        path: "/sys/devices/platform/submixr/1-3".to_string(),
        busid: "1-3".to_string(),
        busnum: 1,
        devnum: 3,
        speed: SPEED_FULL,
        id_vendor: 0xFFFF,
        id_product: 0xCA03,
        bcd_device: 0x0001,
        class: 0x00,
        subclass: 0x00,
        protocol: 0x00,
        configuration_value: 1,
        num_configurations: 1,
        num_interfaces: 3,
    };

    assert_eq!(encode_devlist_reply(&[]).len(), OP_HEADER_SIZE + 4);

    let single = encode_devlist_reply(std::slice::from_ref(&device));
    assert_eq!(DEVICE_INFO_SIZE, 312);
    assert_eq!(DEVICE_LIST_ENTRY_SIZE, 324);
    assert_eq!(single.len(), OP_HEADER_SIZE + 4 + DEVICE_LIST_ENTRY_SIZE);
    assert_eq!(single.len(), 8 + 4 + 324);
    assert_eq!(be_u16(&single, 2), OP_REP_DEVLIST);
    assert_eq!(be_u32(&single, 8), 1);

    let entry = &single[12..];
    assert_eq!(read_fixed_string(&entry[0..256]), "/sys/devices/platform/submixr/1-3");
    assert_eq!(read_fixed_string(&entry[256..288]), "1-3");
    assert_eq!(be_u32(entry, 288), 1);
    assert_eq!(be_u32(entry, 292), 3);
    assert_eq!(be_u32(entry, 296), SPEED_FULL);
    assert_eq!(be_u16(entry, 300), 0xFFFF);
    assert_eq!(be_u16(entry, 302), 0xCA03);
    assert_eq!(be_u16(entry, 304), 0x0001);
    assert_eq!(entry[306], 0x00);
    assert_eq!(entry[307], 0x00);
    assert_eq!(entry[308], 0x00);
    assert_eq!(entry[309], 1);
    assert_eq!(entry[310], 1);
    assert_eq!(entry[311], 3);
    assert_eq!(&entry[312..316], &[0x01, 0x01, 0x00, 0x00]);
    assert_eq!(&entry[316..320], &[0x01, 0x02, 0x00, 0x00]);
    assert_eq!(&entry[320..324], &[0x01, 0x02, 0x00, 0x00]);

    let both = encode_devlist_reply(&[device.clone(), device.clone()]);
    assert_eq!(both.len(), 8 + 4 + 2 * 324);
    assert_eq!(both.len(), 660);
    assert_eq!(be_u32(&both, 8), 2);
    assert_eq!(read_fixed_string(&both[12 + 324 + 256..12 + 324 + 288]), "1-3");

    let imported = encode_import_reply(0, Some(&device));
    assert_eq!(imported.len(), OP_HEADER_SIZE + DEVICE_INFO_SIZE);
    assert_eq!(imported.len(), 8 + 312);
    assert_eq!(read_fixed_string(&imported[8 + 256..8 + 288]), "1-3");
    let rejected = encode_import_reply(1, None);
    assert_eq!(rejected.len(), OP_HEADER_SIZE);
    assert_eq!(be_u32(&rejected, 4), 1);
}

#[test]
fn unlink_reply() {
    let frame = encode_ret_unlink(3, STATUS_CONN_RESET);
    assert_eq!(frame.len(), RET_UNLINK_SIZE);
    assert_eq!(frame.len(), 48);
    assert_eq!(be_u32(&frame, 0), RET_UNLINK);
    assert_eq!(be_u32(&frame, 4), 3);
    assert_eq!(be_u32(&frame, 8), 0);
    assert_eq!(be_u32(&frame, 12), 0);
    assert_eq!(be_u32(&frame, 16), 0);
    assert_eq!(be_i32(&frame, 20), STATUS_CONN_RESET);
    assert_eq!(be_i32(&frame, 20), -104);
    assert!(frame[24..].iter().all(|byte| *byte == 0));

    let missing = encode_ret_unlink(4, STATUS_OK);
    assert_eq!(missing.len(), 48);
    assert_eq!(be_i32(&missing, 20), 0);

    let request = BasicHeader {
        command: CMD_UNLINK,
        sequence: 3,
        devid: 0,
        direction: 0,
        ep: 0,
    };
    let mut buffer = Vec::new();
    write_ret_unlink(&mut buffer, &request, STATUS_CONN_RESET).expect("写出 RET_UNLINK");
    assert_eq!(buffer, frame);
}

#[test]
fn submit_with_in_endpoint_bit_preserves_next_header() {
    // 兼容只在端点地址标记 IN 的主机，读取时不能把描述符或后续命令当作 OUT 数据。
    let request = iso_request(42, 0x82, DIRECTION_OUT, 2, 192);
    let mut raw = request.body.encode().to_vec();
    for packet in &request.packets {
        raw.extend_from_slice(&packet.encode());
    }
    let next = BasicHeader {
        command: CMD_UNLINK,
        sequence: 43,
        ..Default::default()
    };
    raw.extend_from_slice(&next.encode());
    let mut cursor = raw.as_slice();
    let parsed = read_submit(&mut cursor, request.header).expect("读取录音请求");
    assert!(parsed.out.is_empty());
    assert_eq!(parsed.packets, request.packets);
    assert_eq!(read_basic_header(&mut cursor).expect("读取后续命令"), next);
}

#[test]
fn iso_packets_decode_multiple_batches_and_reject_truncation() {
    let request = iso_request(7, 0x82, DIRECTION_IN, 65, 192);
    let mut raw = Vec::new();
    for packet in &request.packets {
        raw.extend_from_slice(&packet.encode());
    }
    let mut cursor = raw.as_slice();
    assert_eq!(
        read_iso_packets(&mut cursor, 65).expect("解析多批描述符"),
        request.packets
    );
    assert!(cursor.is_empty());
    raw.pop();
    assert!(matches!(
        read_iso_packets(&mut raw.as_slice(), 65),
        Err(UsbIpError::Io(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof
    ));
}

#[test]
fn submit_read_path_limits() {
    let header = BasicHeader {
        command: CMD_SUBMIT,
        sequence: 5,
        devid: 1,
        direction: DIRECTION_OUT,
        ep: 0x01,
    };
    let mut raw = Vec::new();
    raw.extend_from_slice(&header.encode());
    raw.extend_from_slice(
        &SubmitBody {
            transfer_flags: 0,
            transfer_len: 384,
            start_frame: 0,
            number_of_packets: 2,
            interval: 1,
            setup: [0u8; 8],
        }
        .encode(),
    );
    raw.extend_from_slice(&[0x11u8; 384]);
    for index in 0..2u32 {
        raw.extend_from_slice(
            &UsbipIsoPacketDescriptor {
                offset: index * 192,
                length: 192,
                actual_length: 0,
                status: 0,
            }
            .encode(),
        );
    }
    let mut cursor = &raw[BASIC_HEADER_SIZE..];
    let request = read_submit(&mut cursor, header).expect("读取 SUBMIT");
    assert_eq!(request.header, header);
    assert_eq!(request.out.len(), 384);
    assert!(request.out.iter().all(|byte| *byte == 0x11));
    assert_eq!(request.packets.len(), 2);
    assert!(cursor.is_empty(), "整个 SUBMIT 应被完整消费");

    let oversized = BasicHeader {
        command: CMD_SUBMIT,
        sequence: 6,
        devid: 1,
        direction: DIRECTION_OUT,
        ep: 0x01,
    };
    let mut raw = Vec::new();
    raw.extend_from_slice(
        &SubmitBody {
            transfer_flags: 0,
            transfer_len: MAX_TRANSFER_LENGTH + 1,
            start_frame: 0,
            number_of_packets: NO_ISO_PACKETS,
            interval: 0,
            setup: [0u8; 8],
        }
        .encode(),
    );
    let mut cursor = &raw[..];
    assert!(matches!(
        read_submit(&mut cursor, oversized),
        Err(UsbIpError::TransferTooLarge(_))
    ));

    let mut raw = Vec::new();
    raw.extend_from_slice(&77u32.to_be_bytes());
    raw.extend_from_slice(&[0u8; 24]);
    let mut cursor = &raw[..];
    let (target, reserved) = read_unlink(&mut cursor).expect("读取 UNLINK");
    assert_eq!(target, 77);
    assert_eq!(reserved, [0u8; 24]);
    assert!(cursor.is_empty());
}

#[test]
fn iso_packet_marking() {
    let mut packets: Vec<UsbipIsoPacketDescriptor> = (0..3)
        .map(|index| UsbipIsoPacketDescriptor {
            offset: index * 192,
            length: 192,
            actual_length: 0,
            status: 0,
        })
        .collect();

    mark_iso_packets(&mut packets, 300);
    assert_eq!(packets[0].actual_length, 192);
    assert_eq!(packets[1].actual_length, 108);
    assert_eq!(packets[2].actual_length, 0);
    assert!(packets.iter().all(|packet| packet.status == STATUS_OK));

    mark_iso_error(&mut packets, STATUS_CONN_RESET);
    assert!(packets.iter().all(|packet| packet.actual_length == 0));
    assert!(packets.iter().all(|packet| packet.status == STATUS_CONN_RESET));

    let body = SubmitBody {
        transfer_flags: 0,
        transfer_len: 500,
        start_frame: 0,
        number_of_packets: 3,
        interval: 1,
        setup: [0u8; 8],
    };
    assert_eq!(response_payload_length(&body, &packets), 500);
    let plain = SubmitBody {
        transfer_len: 64,
        number_of_packets: NO_ISO_PACKETS,
        ..body
    };
    assert_eq!(response_payload_length(&plain, &[]), 64);
}

#[test]
fn fixed_string_helpers() {
    let mut slot = [0xFFu8; BUSID_SIZE];
    write_fixed_string(&mut slot, "1-30");
    assert_eq!(&slot[0..4], b"1-30");
    assert!(slot[4..].iter().all(|byte| *byte == 0));
    assert_eq!(read_fixed_string(&slot), "1-30");

    let long = "x".repeat(64);
    let mut small = [0u8; BUSID_SIZE];
    write_fixed_string(&mut small, &long);
    assert_eq!(read_fixed_string(&small).len(), BUSID_SIZE);

    assert_eq!(read_fixed_string(b"1-2\0junk"), "1-2");
}
