//! USB/IP 流式读写编解码函数（基于 `std::io::{Read, Write}`）。

use std::io::{Read, Write};

use super::constants::{
    BASIC_HEADER_SIZE, DIRECTION_OUT, ISO_PACKET_SIZE, MAX_ISO_PACKETS, MAX_TRANSFER_LENGTH,
    NO_ISO_PACKETS, OP_HEADER_SIZE, PROTOCOL_VERSION, RET_HEADER_SIZE, RET_SUBMIT, RET_UNLINK,
    RET_UNLINK_SIZE, STATUS_OK, SUBMIT_BODY_SIZE,
};
use super::error::UsbIpError;
use super::wire::{
    encode_op_header, put_i32, put_u32, BasicHeader, OpHeader, SubmitBody, SubmitRequest,
    UsbipIsoPacketDescriptor,
};

/// 读一个 OP 头并校验协议版本。
pub fn read_op_header<R: Read>(reader: &mut R) -> Result<OpHeader, UsbIpError> {
    let mut buffer = [0u8; OP_HEADER_SIZE];
    reader.read_exact(&mut buffer)?;
    let header = OpHeader::decode(&buffer)?;
    if header.version != PROTOCOL_VERSION {
        return Err(UsbIpError::UnsupportedVersion(header.version));
    }
    Ok(header)
}

/// 写一个 OP 头（版本恒为 [`PROTOCOL_VERSION`]）。
pub fn write_op_header<W: Write>(writer: &mut W, code: u16, status: u32) -> Result<(), UsbIpError> {
    writer.write_all(&encode_op_header(code, status))?;
    Ok(())
}

/// 读一个 20 字节 BasicHeader。
pub fn read_basic_header<R: Read>(reader: &mut R) -> Result<BasicHeader, UsbIpError> {
    let mut buffer = [0u8; BASIC_HEADER_SIZE];
    reader.read_exact(&mut buffer)?;
    BasicHeader::decode(&buffer)
}

/// 读 CMD_SUBMIT 主体（28 字节）。
pub fn read_submit_body<R: Read>(
    reader: &mut R,
    _header: BasicHeader,
) -> Result<SubmitBody, UsbIpError> {
    let mut buffer = [0u8; SUBMIT_BODY_SIZE];
    reader.read_exact(&mut buffer)?;
    SubmitBody::decode(&buffer)
}

/// 读等时包描述符表。
pub fn read_iso_packets<R: Read>(
    reader: &mut R,
    count: u32,
) -> Result<Vec<UsbipIsoPacketDescriptor>, UsbIpError> {
    // 0xFFFF_FFFF 表示非等时传输，0 表示无等时包
    if count == NO_ISO_PACKETS || count == 0 {
        return Ok(Vec::new());
    }
    if count > MAX_ISO_PACKETS {
        return Err(UsbIpError::TooManyIsoPackets(count));
    }
    // 常见 10 ms 请求一次读完，长表分批解码，避免每个音频请求额外分配临时字节表。
    let count = count as usize;
    let mut packets = Vec::with_capacity(count);
    let mut buffer = [0u8; 16 * ISO_PACKET_SIZE];
    while packets.len() < count {
        let bytes = ((count - packets.len()) * ISO_PACKET_SIZE).min(buffer.len());
        reader.read_exact(&mut buffer[..bytes])?;
        for raw in buffer[..bytes].chunks_exact(ISO_PACKET_SIZE) {
            packets.push(UsbipIsoPacketDescriptor::decode(raw)?);
        }
    }
    Ok(packets)
}

/// 读一个完整的 CMD_SUBMIT（主体 + OUT 数据 + 等时包描述符）。
pub fn read_submit<R: Read>(
    reader: &mut R,
    header: BasicHeader,
) -> Result<SubmitRequest, UsbIpError> {
    let body = read_submit_body(reader, header)?;
    if body.transfer_len > MAX_TRANSFER_LENGTH {
        return Err(UsbIpError::TransferTooLarge(body.transfer_len));
    }

    let out = if header.effective_direction() == DIRECTION_OUT && body.transfer_len > 0 {
        let mut buffer = vec![0u8; body.transfer_len as usize];
        reader.read_exact(&mut buffer)?;
        buffer
    } else {
        Vec::new()
    };

    let packets = read_iso_packets(reader, body.number_of_packets)?;
    Ok(SubmitRequest {
        header,
        body,
        out,
        packets,
    })
}

/// 读 CMD_UNLINK 的负载：目标序列号（4 字节）+ 24 字节保留区。
pub fn read_unlink<R: Read>(reader: &mut R) -> Result<(u32, [u8; 24]), UsbIpError> {
    let mut target = [0u8; 4];
    reader.read_exact(&mut target)?;
    let mut reserved = [0u8; 24];
    reader.read_exact(&mut reserved)?;
    Ok((u32::from_be_bytes(target), reserved))
}

/// 编码一个完整的 RET_SUBMIT 帧（回复头 `devid`/`direction`/`ep` 强制为 0）。
pub fn encode_ret_submit(
    request: &SubmitRequest,
    status: i32,
    actual_length: u32,
    data: &[u8],
    packets: &[UsbipIsoPacketDescriptor],
    error_count: u32,
) -> Vec<u8> {
    let mut frame = Vec::new();
    encode_ret_submit_into(
        &mut frame,
        request,
        status,
        actual_length,
        data,
        packets,
        error_count,
    );
    frame
}

/// 复用调用方独占的回复缓冲，长帧切到短帧时不能带上上一帧的数据。
pub(crate) fn encode_ret_submit_into(
    frame: &mut Vec<u8>,
    request: &SubmitRequest,
    status: i32,
    actual_length: u32,
    data: &[u8],
    packets: &[UsbipIsoPacketDescriptor],
    error_count: u32,
) {
    let (actual_length, data) = if status == STATUS_OK {
        (actual_length, data)
    } else {
        (0u32, &[][..])
    };

    let is_isochronous = request.is_isochronous();
    let (start_frame, reply_packets) = if is_isochronous {
        (request.body.start_frame, packets)
    } else {
        (0u32, &[][..])
    };
    let number_of_packets = if is_isochronous {
        reply_packets.len() as u32
    } else {
        NO_ISO_PACKETS
    };

    frame.clear();
    frame.reserve_exact(RET_HEADER_SIZE + data.len() + reply_packets.len() * ISO_PACKET_SIZE);
    frame.extend_from_slice(&BasicHeader::reply(RET_SUBMIT, request.header.sequence).encode());
    put_i32(frame, status);
    put_u32(frame, actual_length);
    put_u32(frame, start_frame);
    put_u32(frame, number_of_packets);
    put_u32(frame, error_count);
    frame.extend_from_slice(&0u64.to_be_bytes());
    frame.extend_from_slice(data);
    for packet in reply_packets {
        frame.extend_from_slice(&packet.encode());
    }
    debug_assert!(frame.len() >= RET_HEADER_SIZE);
}

/// 写一个完整的 RET_SUBMIT 帧。
pub fn write_ret_submit<W: Write>(
    writer: &mut W,
    request: &SubmitRequest,
    status: i32,
    actual_length: u32,
    data: &[u8],
    packets: &[UsbipIsoPacketDescriptor],
    error_count: u32,
) -> Result<(), UsbIpError> {
    let frame = encode_ret_submit(request, status, actual_length, data, packets, error_count);
    writer.write_all(&frame)?;
    Ok(())
}

/// 编码 RET_UNLINK 帧（48 字节）。
pub fn encode_ret_unlink(sequence: u32, status: i32) -> Vec<u8> {
    let mut frame = Vec::with_capacity(RET_UNLINK_SIZE);
    frame.extend_from_slice(&BasicHeader::reply(RET_UNLINK, sequence).encode());
    put_i32(&mut frame, status);
    frame.extend_from_slice(&[0u8; 24]);
    debug_assert_eq!(frame.len(), RET_UNLINK_SIZE);
    frame
}

/// 写一个 RET_UNLINK 帧。
pub fn write_ret_unlink<W: Write>(
    writer: &mut W,
    request: &BasicHeader,
    status: i32,
) -> Result<(), UsbIpError> {
    writer.write_all(&encode_ret_unlink(request.sequence, status))?;
    Ok(())
}
