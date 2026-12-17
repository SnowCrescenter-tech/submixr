//! USB/IP 线协议报文结构与内存编解码辅助。

use super::constants::{
    BASIC_HEADER_SIZE, BUSID_SIZE, DEVICE_INFO_SIZE, DEVICE_LIST_ENTRY_SIZE, DIRECTION_IN,
    INTERFACE_CLASSES, ISO_PACKET_SIZE, MAX_TRANSFER_LENGTH, NO_ISO_PACKETS, OP_HEADER_SIZE,
    OP_REP_DEVLIST, OP_REP_IMPORT, PATH_SIZE, PROTOCOL_VERSION, STATUS_OK, SUBMIT_BODY_SIZE,
};
use super::error::{protocol_error, UsbIpError};

/// 把字符串写进 `\0` 填充的定长字节槽（超长截断）。
pub(super) fn write_fixed_string(destination: &mut [u8], value: &str) {
    destination.fill(0);
    let raw = value.as_bytes();
    let length = raw.len().min(destination.len());
    destination[..length].copy_from_slice(&raw[..length]);
}

/// 从定长字段读字符串：在第一个 `\0` 处截断，非法 UTF-8 用替换字符兜底。
pub fn read_fixed_string(source: &[u8]) -> String {
    let end = source
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(source.len());
    String::from_utf8_lossy(&source[..end]).into_owned()
}

/// 追加一个大端 `u32`。
pub(super) fn put_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

/// 追加一个大端 `i32`。
pub(super) fn put_i32(buffer: &mut Vec<u8>, value: i32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

// ─────────────────────────── OP 头 ───────────────────────────

/// 管理通道报文头（8 字节，大端）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OpHeader {
    /// 协议版本，恒为 [`PROTOCOL_VERSION`]。
    pub version: u16,
    /// 操作码（`OP_REQ_*` / `OP_REP_*`）。
    pub code: u16,
    /// 状态：0 = 成功，1 = 设备未找到（IMPORT 失败）。
    pub status: u32,
}

impl OpHeader {
    /// 构造一个回包用的 OP 头（版本固定为 [`PROTOCOL_VERSION`]）。
    pub fn new(code: u16, status: u32) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            code,
            status,
        }
    }

    /// 编码为 8 字节大端序列。
    pub fn encode(&self) -> [u8; OP_HEADER_SIZE] {
        let mut buffer = [0u8; OP_HEADER_SIZE];
        buffer[0..2].copy_from_slice(&self.version.to_be_bytes());
        buffer[2..4].copy_from_slice(&self.code.to_be_bytes());
        buffer[4..8].copy_from_slice(&self.status.to_be_bytes());
        buffer
    }

    /// 从字节序列解析（版本号校验在 `read_op_header` 里执行）。
    pub fn decode(bytes: &[u8]) -> Result<Self, UsbIpError> {
        if bytes.len() < OP_HEADER_SIZE {
            return Err(protocol_error(format!(
                "OP 头需要 {OP_HEADER_SIZE} 字节，实际只有 {} 字节",
                bytes.len()
            )));
        }
        Ok(Self {
            version: u16::from_be_bytes([bytes[0], bytes[1]]),
            code: u16::from_be_bytes([bytes[2], bytes[3]]),
            status: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        })
    }
}

/// 编码一个 OP 头。
pub fn encode_op_header(code: u16, status: u32) -> [u8; OP_HEADER_SIZE] {
    OpHeader::new(code, status).encode()
}

// ─────────────────────────── BasicHeader ───────────────────────────

/// 传输通道报文头（20 字节，大端）。
///
/// 只有 `command` + `sequence` 参与请求与回复配对，回复里其余三个字段必须为 0。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BasicHeader {
    /// 命令或回复码（`CMD_*` / `RET_*`）。
    pub command: u32,
    /// 序列号，请求与回复必须一致。
    pub sequence: u32,
    /// 设备 ID（仅请求有效；回复必须为 0）。
    pub devid: u32,
    /// 传输方向（仅请求有效；回复必须为 0）。
    pub direction: u32,
    /// 端点号（仅请求有效；回复必须为 0）。
    pub ep: u32,
}

impl BasicHeader {
    /// 接收和分发必须使用相同的方向，兼容只在端点地址中标记 IN 的主机。
    pub(crate) fn effective_direction(&self) -> u32 {
        if self.ep & 0x80 != 0 {
            DIRECTION_IN
        } else {
            self.direction
        }
    }

    /// 构造回复用的 BasicHeader（强制把 `devid`/`direction`/`ep` 置 0）。
    pub fn reply(command: u32, sequence: u32) -> Self {
        Self {
            command,
            sequence,
            devid: 0,
            direction: 0,
            ep: 0,
        }
    }

    /// 编码为 20 字节大端序列。
    pub fn encode(&self) -> [u8; BASIC_HEADER_SIZE] {
        let mut buffer = [0u8; BASIC_HEADER_SIZE];
        buffer[0..4].copy_from_slice(&self.command.to_be_bytes());
        buffer[4..8].copy_from_slice(&self.sequence.to_be_bytes());
        buffer[8..12].copy_from_slice(&self.devid.to_be_bytes());
        buffer[12..16].copy_from_slice(&self.direction.to_be_bytes());
        buffer[16..20].copy_from_slice(&self.ep.to_be_bytes());
        buffer
    }

    /// 从字节序列解析。
    pub fn decode(bytes: &[u8]) -> Result<Self, UsbIpError> {
        if bytes.len() < BASIC_HEADER_SIZE {
            return Err(protocol_error(format!(
                "BasicHeader 需要 {BASIC_HEADER_SIZE} 字节，实际只有 {} 字节",
                bytes.len()
            )));
        }
        Ok(Self {
            command: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            sequence: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            devid: u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            direction: u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            ep: u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
        })
    }
}

// ─────────────────────────── CMD_SUBMIT ───────────────────────────

/// CMD_SUBMIT 主体（28 字节，大端：`5 * u32 + [u8; 8] setup`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SubmitBody {
    /// 传输标志（主机侧语义，服务端忽略）。
    pub transfer_flags: u32,
    /// 期望传输长度（IN 方向的最大读取长度）。
    pub transfer_len: u32,
    /// 起始帧号（等时传输用，回复时原样带回）。
    pub start_frame: u32,
    /// 等时包数量；非等时传输为 [`NO_ISO_PACKETS`]。
    pub number_of_packets: u32,
    /// 轮询间隔（毫秒）。
    pub interval: u32,
    /// 8 字节 setup 包（仅控制传输有效）。
    pub setup: [u8; 8],
}

impl SubmitBody {
    /// 是否为等时传输（非 `NO_ISO_PACKETS` 且非 0）。
    pub fn is_isochronous(&self) -> bool {
        self.number_of_packets != NO_ISO_PACKETS && self.number_of_packets != 0
    }

    /// 编码为 28 字节大端序列。
    pub fn encode(&self) -> [u8; SUBMIT_BODY_SIZE] {
        let mut buffer = [0u8; SUBMIT_BODY_SIZE];
        buffer[0..4].copy_from_slice(&self.transfer_flags.to_be_bytes());
        buffer[4..8].copy_from_slice(&self.transfer_len.to_be_bytes());
        buffer[8..12].copy_from_slice(&self.start_frame.to_be_bytes());
        buffer[12..16].copy_from_slice(&self.number_of_packets.to_be_bytes());
        buffer[16..20].copy_from_slice(&self.interval.to_be_bytes());
        buffer[20..28].copy_from_slice(&self.setup);
        buffer
    }

    /// 从字节序列解析。
    pub fn decode(bytes: &[u8]) -> Result<Self, UsbIpError> {
        if bytes.len() < SUBMIT_BODY_SIZE {
            return Err(protocol_error(format!(
                "SubmitBody 需要 {SUBMIT_BODY_SIZE} 字节，实际只有 {} 字节",
                bytes.len()
            )));
        }
        let mut setup = [0u8; 8];
        setup.copy_from_slice(&bytes[20..28]);
        Ok(Self {
            transfer_flags: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            transfer_len: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            start_frame: u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            number_of_packets: u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            interval: u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            setup,
        })
    }
}

/// 一个完整的 CMD_SUBMIT 请求（头 + 主体 + OUT 数据 + 等时包描述符）。
#[derive(Debug, Clone, Default)]
pub struct SubmitRequest {
    /// 20 字节 BasicHeader。
    pub header: BasicHeader,
    /// 28 字节主体。
    pub body: SubmitBody,
    /// OUT 方向携带的数据；IN 方向为空。
    pub out: Vec<u8>,
    /// 等时包描述符表；非等时传输为空。
    pub packets: Vec<UsbipIsoPacketDescriptor>,
}

impl SubmitRequest {
    /// 是否为等时传输（见 [`SubmitBody::is_isochronous`]）。
    pub fn is_isochronous(&self) -> bool {
        self.body.is_isochronous()
    }
}

// ─────────────────────────── 等时包描述符 ───────────────────────────

/// 等时包描述符（16 字节，大端）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsbipIsoPacketDescriptor {
    /// 该包在数据区中的起始偏移。
    pub offset: u32,
    /// 该包期望长度。
    pub length: u32,
    /// 实际传输长度（回复时由服务端填写）。
    pub actual_length: u32,
    /// 该包状态（回复时由服务端填写，0 = 成功）。
    pub status: i32,
}

impl UsbipIsoPacketDescriptor {
    /// 编码为 16 字节大端序列。
    pub fn encode(&self) -> [u8; ISO_PACKET_SIZE] {
        let mut buffer = [0u8; ISO_PACKET_SIZE];
        buffer[0..4].copy_from_slice(&self.offset.to_be_bytes());
        buffer[4..8].copy_from_slice(&self.length.to_be_bytes());
        buffer[8..12].copy_from_slice(&self.actual_length.to_be_bytes());
        buffer[12..16].copy_from_slice(&self.status.to_be_bytes());
        buffer
    }

    /// 从字节序列解析。
    pub fn decode(bytes: &[u8]) -> Result<Self, UsbIpError> {
        if bytes.len() < ISO_PACKET_SIZE {
            return Err(protocol_error(format!(
                "等时包描述符需要 {ISO_PACKET_SIZE} 字节，实际只有 {} 字节",
                bytes.len()
            )));
        }
        Ok(Self {
            offset: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            length: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            actual_length: u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            status: i32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
        })
    }
}

/// 成功时按「余量优先」把实际长度摊到每个等时包上。
pub fn mark_iso_packets(packets: &mut [UsbipIsoPacketDescriptor], actual_total: usize) {
    let mut remaining = actual_total;
    for packet in packets.iter_mut() {
        packet.status = STATUS_OK;
        let wanted = (packet.length as usize).min(remaining);
        packet.actual_length = wanted as u32;
        remaining -= wanted;
    }
}

/// 失败时把所有等时包标记为 0 长度 + 错误码。
pub fn mark_iso_error(packets: &mut [UsbipIsoPacketDescriptor], status: i32) {
    for packet in packets.iter_mut() {
        packet.actual_length = 0;
        packet.status = status;
    }
}

/// 计算 IN 方向应回传的字节总数，并受 `transfer_len` 与 16 MB 上限约束。
pub fn response_payload_length(body: &SubmitBody, packets: &[UsbipIsoPacketDescriptor]) -> usize {
    let mut total: u64 = if packets.is_empty() {
        u64::from(body.transfer_len)
    } else {
        packets.iter().map(|packet| u64::from(packet.length)).sum()
    };
    if !packets.is_empty() && body.transfer_len > 0 {
        total = total.min(u64::from(body.transfer_len));
    }
    total.min(u64::from(MAX_TRANSFER_LENGTH)) as usize
}

// ─────────────────────────── DEVLIST / IMPORT 设备信息 ───────────────────────────

/// DEVLIST / IMPORT 回包里描述一个 USB 设备的协议视图。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceInfo {
    /// sysfs 风格路径，形如 `/sys/devices/platform/submixr/1-3`。
    pub path: String,
    /// busid，形如 `1-3`（总线号-设备号）。
    pub busid: String,
    /// 总线号，恒为 1。
    pub busnum: u32,
    /// 设备号（虚拟线缆序号）。
    pub devnum: u32,
    /// 设备速度，全速为 [`super::constants::SPEED_FULL`]。
    pub speed: u32,
    /// 厂商 ID。
    pub id_vendor: u16,
    /// 产品 ID。
    pub id_product: u16,
    /// 设备版本号。
    pub bcd_device: u16,
    /// 设备类（UAC1 为 0 = 每接口定义）。
    pub class: u8,
    /// 设备子类。
    pub subclass: u8,
    /// 设备协议。
    pub protocol: u8,
    /// 当前配置值，恒为 1。
    pub configuration_value: u8,
    /// 配置数量。
    pub num_configurations: u8,
    /// 接口数量，UAC1 为 3。
    pub num_interfaces: u8,
}

/// 编码设备信息块（312 字节，大端）。
pub fn encode_device_info(info: &DeviceInfo) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(DEVICE_INFO_SIZE);
    let mut path = [0u8; PATH_SIZE];
    write_fixed_string(&mut path, &info.path);
    buffer.extend_from_slice(&path);
    let mut busid = [0u8; BUSID_SIZE];
    write_fixed_string(&mut busid, &info.busid);
    buffer.extend_from_slice(&busid);
    put_u32(&mut buffer, info.busnum);
    put_u32(&mut buffer, info.devnum);
    put_u32(&mut buffer, info.speed);
    buffer.extend_from_slice(&info.id_vendor.to_be_bytes());
    buffer.extend_from_slice(&info.id_product.to_be_bytes());
    buffer.extend_from_slice(&info.bcd_device.to_be_bytes());
    buffer.push(info.class);
    buffer.push(info.subclass);
    buffer.push(info.protocol);
    buffer.push(info.configuration_value);
    buffer.push(info.num_configurations);
    buffer.push(info.num_interfaces);
    debug_assert_eq!(buffer.len(), DEVICE_INFO_SIZE);
    buffer
}

/// 编码 DEVLIST 回包：`OpHeader` + 设备数量 + 每设备（312 + 3 * 4 字节）。
pub fn encode_devlist_reply(devices: &[DeviceInfo]) -> Vec<u8> {
    let mut frame =
        Vec::with_capacity(OP_HEADER_SIZE + 4 + devices.len() * DEVICE_LIST_ENTRY_SIZE);
    frame.extend_from_slice(&encode_op_header(OP_REP_DEVLIST, 0));
    put_u32(&mut frame, devices.len() as u32);
    for device in devices {
        frame.extend_from_slice(&encode_device_info(device));
        for interface in INTERFACE_CLASSES {
            frame.extend_from_slice(&interface);
        }
        debug_assert_eq!(
            frame.len() % DEVICE_LIST_ENTRY_SIZE,
            (OP_HEADER_SIZE + 4) % DEVICE_LIST_ENTRY_SIZE
        );
    }
    frame
}

/// 编码 IMPORT 回包：成功时带设备信息块，失败（`status != 0`）时只有 OP 头。
pub fn encode_import_reply(status: u32, info: Option<&DeviceInfo>) -> Vec<u8> {
    let mut frame = Vec::with_capacity(OP_HEADER_SIZE + DEVICE_INFO_SIZE);
    frame.extend_from_slice(&encode_op_header(OP_REP_IMPORT, status));
    if status == 0 {
        if let Some(info) = info {
            frame.extend_from_slice(&encode_device_info(info));
        }
    }
    frame
}
