//! USB/IP 线协议编解码（严格对照 `docs/spec_usbip.md`）。
//!
//! 本模块只负责「字节 ↔ 结构体」，不做任何 I/O 决策；服务端逻辑见 [`super::server`]。
//!
//! ## 字节序（最容易搞混的地方）
//!
//! **USB/IP 报文头一律大端序（网络序）**，而 USB 描述符内部是小端序。
//! 两者在同一个连接里交替出现，改错一个字段 Windows 侧只会表现为「设备无响应」，
//! 不会给出任何可诊断的错误，所以本模块把每个字段的字节位置都写死了。
//!
//! ## 两条铁律（写错就是玄学 bug）
//!
//! 1. **`RET_SUBMIT` 回复的 `devid`/`direction`/`ep` 必须为 0**。
//!    协议规定只有 `command` + `sequence` 用于配对请求与回复；把请求里的
//!    `devid`/`direction`/`ep` 回显回去，usbip-win2 会认为回复不匹配而丢弃，
//!    表现为 URB 永远 Pending、录音/播放无声。
//! 2. **`number_of_packets == 0xFFFF_FFFF`（[`NO_ISO_PACKETS`]）表示非等时传输**。
//!    它既不是负数也不是错误码，把它当 `i32` 解释会得到 -1，进而算错长度。

use std::error::Error;
use std::fmt;
use std::io::{self, Read, Write};

// ─────────────────────────── §1 协议常量 ───────────────────────────

/// USB/IP 协议版本：1.1.1（`usbip-win2` 强制校验，写错直接断开）。
pub const PROTOCOL_VERSION: u16 = 0x0111;

/// OP 层：客户端请求设备列表。
pub const OP_REQ_DEVLIST: u16 = 0x8005;
/// OP 层：服务端回复设备列表。
pub const OP_REP_DEVLIST: u16 = 0x0005;
/// OP 层：客户端请求导入（attach）设备。
pub const OP_REQ_IMPORT: u16 = 0x8003;
/// OP 层：服务端回复导入结果。
pub const OP_REP_IMPORT: u16 = 0x0003;

/// CMD 层：主机提交一个 URB。
pub const CMD_SUBMIT: u32 = 0x0000_0001;
/// CMD 层：主机取消一个未完成的 URB。
pub const CMD_UNLINK: u32 = 0x0000_0002;
/// CMD 层：URB 提交完成回复。
pub const RET_SUBMIT: u32 = 0x0000_0003;
/// CMD 层：URB 取消回复。
pub const RET_UNLINK: u32 = 0x0000_0004;

/// 方向：主机 → 设备（OUT）。
pub const DIRECTION_OUT: u32 = 0;
/// 方向：设备 → 主机（IN）。
pub const DIRECTION_IN: u32 = 1;

/// 设备速度：全速（12 Mbps）。UAC1 音频设备用全速即可满足带宽。
pub const SPEED_FULL: u32 = 2;

/// 非等时 URB 的 `number_of_packets` 取值。
///
/// **铁律**：`0xFFFF_FFFF` 表示「这不是等时传输」，不是负数、不是错误。
pub const NO_ISO_PACKETS: u32 = 0xFFFF_FFFF;

/// 成功（Linux errno 0）。
pub const STATUS_OK: i32 = 0;
/// `-ENOENT`：找不到目标。
pub const STATUS_NO_ENTRY: i32 = -2;
/// `-EINVAL`：参数非法。
pub const STATUS_INVALID: i32 = -22;
/// `-EPIPE`：端点 STALL。
pub const STATUS_PIPE: i32 = -32;
/// `-ECONNRESET`：连接重置。**UNLINK 成功取消目标 URB 时也回这个**。
pub const STATUS_CONN_RESET: i32 = -104;

/// 单次传输长度上限：16 MB，超出视为协议错误并断开（spec §5.4）。
pub const MAX_TRANSFER_LENGTH: u32 = 16 * 1024 * 1024;

/// 等时包数量上限（与参考实现一致，防御性限制）。
pub const MAX_ISO_PACKETS: u32 = 4096;

// ─────────────────────────── §2 报文尺寸常量 ───────────────────────────

/// OP 头长度：8 字节。
pub const OP_HEADER_SIZE: usize = 8;
/// BasicHeader 长度：20 字节。
pub const BASIC_HEADER_SIZE: usize = 20;
/// CMD_SUBMIT 主体长度：**28 字节** = 5×`u32` + `[u8; 8] setup`。
///
/// 注意 `docs/spec_usbip.md` §2.3 标题写的是「48 字节」，那是**算术笔误**：
/// 48 = 20（`BasicHeader`）+ 28（本主体）。依据：① 该节列出的字段只有
/// 5 个 `u32` + 8 字节 setup；② BSD-2 参考实现
/// `internal_usbip_protocol.go::readSubmitBody` 正是读 5 个 `u32` 再读 8 字节。
/// spec §6 的 `ret_submit_layout` 条目（20+4+4+4+4+4+8=48）也印证：48 是
/// **含头的回复**长度，不是主体长度。已按 28 实现并反馈给 lead 修订文档。
pub const SUBMIT_BODY_SIZE: usize = 5 * 4 + 8;
/// 等时包描述符长度：16 字节。
pub const ISO_PACKET_SIZE: usize = 16;
/// RET_SUBMIT 固定头长度：20 + 4(status) + 4(actual) + 4(start_frame)
/// + 4(number_of_packets) + 4(error_count) + 8(padding) = **48 字节**。
pub const RET_HEADER_SIZE: usize = BASIC_HEADER_SIZE + 4 + 4 + 4 + 4 + 4 + 8;
/// RET_UNLINK 总长度：20 + 4(status) + 24(保留) = **48 字节**。
pub const RET_UNLINK_SIZE: usize = BASIC_HEADER_SIZE + 4 + 24;
/// DEVLIST/IMPORT 回包里的路径字段长度。
pub const PATH_SIZE: usize = 256;
/// DEVLIST/IMPORT 回包里的 busid 字段长度。
pub const BUSID_SIZE: usize = 32;
/// 单个设备的 USB 信息块长度：**312 字节**。
///
/// 构成：`256(path) + 32(busid) + 4(busnum) + 4(devnum) + 4(speed)`
/// `+ 2(idVendor) + 2(idProduct) + 2(bcdDevice) + 1(class) + 1(subclass)`
/// `+ 1(protocol) + 1(bConfigurationValue) + 1(bNumConfigurations)`
/// `+ 1(bNumInterfaces)`。
///
/// 注意尾部是 **6 个独立 `u8`**（不是 4 个）。
pub const DEVICE_INFO_SIZE: usize =
    PATH_SIZE + BUSID_SIZE + 4 + 4 + 4 + 2 + 2 + 2 + 1 + 1 + 1 + 1 + 1 + 1;
/// 每个接口在 DEVLIST 里占 4 字节：{class, subclass, protocol, padding}。
pub const INTERFACE_INFO_SIZE: usize = 4;
/// DEVLIST 里每个设备的完整条目：312 + 3 个接口 × 4 = **324 字节**。
pub const DEVICE_LIST_ENTRY_SIZE: usize = DEVICE_INFO_SIZE + 3 * INTERFACE_INFO_SIZE;

/// DEVLIST 里每个设备要报告的接口类别三元组（spec §3.2）。
///
/// 顺序固定：AudioControl、AudioStreaming 播放、AudioStreaming 录音。
/// 注意每项都是 4 字节，最后 1 字节是 padding（USB/IP 的接口信息是 4 字节对齐）。
pub const INTERFACE_CLASSES: [[u8; INTERFACE_INFO_SIZE]; 3] = [
    [0x01, 0x01, 0x00, 0], // AudioControl
    [0x01, 0x02, 0x00, 0], // AudioStreaming（播放）
    [0x01, 0x02, 0x00, 0], // AudioStreaming（录音）
];

// ─────────────────────────── 错误类型 ───────────────────────────

/// USB/IP 层的错误类型。
#[derive(Debug)]
pub enum UsbIpError {
    /// 底层 TCP / 流 I/O 错误。
    Io(io::Error),
    /// 报文结构非法（长度不足、字段越界等）。
    Protocol(String),
    /// 协议版本不是 1.1.1。
    UnsupportedVersion(u16),
    /// 管理通道收到不支持的操作码。
    UnsupportedOperation(u16),
    /// 传输通道收到不支持的 CMD 命令。
    UnsupportedCommand(u32),
    /// 单次传输长度超过 16 MB 上限。
    TransferTooLarge(u32),
    /// 等时包数量超过 4096 上限。
    TooManyIsoPackets(u32),
    /// IMPORT 请求的 busid 不匹配任何设备。
    DeviceNotFound(String),
    /// 在绑定监听器之前调用了需要监听器的接口（正常路径不会发生）。
    NotBound,
}

impl fmt::Display for UsbIpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O 错误: {error}"),
            Self::Protocol(message) => write!(formatter, "协议错误: {message}"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "不支持的 USB/IP 版本 0x{version:04X}（需要 0x0111）")
            }
            Self::UnsupportedOperation(op) => {
                write!(formatter, "不支持的管理操作码 0x{op:04X}")
            }
            Self::UnsupportedCommand(command) => {
                write!(formatter, "不支持的 URB 命令 0x{command:08X}")
            }
            Self::TransferTooLarge(length) => {
                write!(formatter, "传输长度 {length} 超过上限 {MAX_TRANSFER_LENGTH}")
            }
            Self::TooManyIsoPackets(count) => {
                write!(formatter, "等时包数量 {count} 超过上限 {MAX_ISO_PACKETS}")
            }
            Self::DeviceNotFound(busid) => write!(formatter, "找不到 busid 为 {busid:?} 的设备"),
            Self::NotBound => write!(formatter, "服务端尚未绑定监听端口"),
        }
    }
}

impl Error for UsbIpError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for UsbIpError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// 构造一个「报文结构非法」错误（内部与测试使用）。
fn protocol_error(message: impl Into<String>) -> UsbIpError {
    UsbIpError::Protocol(message.into())
}

// ─────────────────────────── 小工具 ───────────────────────────

/// 把字符串写进定长字段：先清零，再拷贝，超长截断（USB/IP 的定长字段都是 \0 填充）。
fn write_fixed_string(destination: &mut [u8], value: &str) {
    destination.fill(0);
    let raw = value.as_bytes();
    let length = raw.len().min(destination.len());
    destination[..length].copy_from_slice(&raw[..length]);
}

/// 从定长字段读字符串：在第一个 `\0` 处截断，非法 UTF-8 用替换字符兜底。
///
/// spec §3.1 要求 IMPORT 的 32 字节 busid 按 `\0` 截断后再查找设备。
pub fn read_fixed_string(source: &[u8]) -> String {
    let end = source.iter().position(|byte| *byte == 0).unwrap_or(source.len());
    String::from_utf8_lossy(&source[..end]).into_owned()
}

/// 追加一个大端 `u32`。
fn put_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

/// 追加一个大端 `i32`。
fn put_i32(buffer: &mut Vec<u8>, value: i32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

// ─────────────────────────── §2.1 OP 头 ───────────────────────────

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
        Self { version: PROTOCOL_VERSION, code, status }
    }

    /// 编码为 8 字节大端序列。
    pub fn encode(&self) -> [u8; OP_HEADER_SIZE] {
        let mut buffer = [0u8; OP_HEADER_SIZE];
        buffer[0..2].copy_from_slice(&self.version.to_be_bytes());
        buffer[2..4].copy_from_slice(&self.code.to_be_bytes());
        buffer[4..8].copy_from_slice(&self.status.to_be_bytes());
        buffer
    }

    /// 从字节序列解析（不校验版本，校验在 [`read_op_header`] 里做）。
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

/// 编码一个 OP 头（便捷函数，测试与调用方都用得上）。
pub fn encode_op_header(code: u16, status: u32) -> [u8; OP_HEADER_SIZE] {
    OpHeader::new(code, status).encode()
}

// ─────────────────────────── §2.2 BasicHeader ───────────────────────────

/// 传输通道报文头（20 字节，大端）。
///
/// `command` + `sequence` 是请求与回复的唯一配对依据：USB/IP 规定回复里
/// 其余三个字段必须归零，见 [`BasicHeader::reply`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BasicHeader {
    /// 命令或回复码（`CMD_*` / `RET_*`）。
    pub command: u32,
    /// 序列号，请求与回复必须一致。
    pub sequence: u32,
    /// 设备 ID（仅请求有效；**回复必须为 0**）。
    pub devid: u32,
    /// 传输方向（仅请求有效；**回复必须为 0**）。
    pub direction: u32,
    /// 端点号（仅请求有效；**回复必须为 0**）。
    pub ep: u32,
}

impl BasicHeader {
    /// 构造回复用的 BasicHeader。
    ///
    /// # 铁律
    ///
    /// **`devid`/`direction`/`ep` 必须为 0**。协议规定只有 `command` 与
    /// `sequence` 参与请求/回复配对；回显请求里的这三个字段会让 usbip-win2
    /// 认为「回复不匹配」而丢弃，表现为 URB 永远 Pending（音频无声音/无录音）。
    /// 这就是为什么本函数只接收 `command` 与 `sequence` 两个参数——从签名上
    /// 杜绝写错。
    pub fn reply(command: u32, sequence: u32) -> Self {
        Self { command, sequence, devid: 0, direction: 0, ep: 0 }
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

// ─────────────────────────── §2.3 CMD_SUBMIT 主体 ───────────────────────────

/// CMD_SUBMIT 主体（48 字节，大端）。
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
    /// 是否为等时传输。
    ///
    /// **铁律**：`number_of_packets == 0xFFFF_FFFF` 表示「非等时」，
    /// 既不是负数也不是错误；`0` 同样表示没有等时包。
    pub fn is_isochronous(&self) -> bool {
        self.number_of_packets != NO_ISO_PACKETS && self.number_of_packets != 0
    }

    /// 编码为 48 字节大端序列。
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
    /// 48 字节主体。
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

/// 成功时按「余量优先」把实际长度摊到每个等时包上（spec §5.3）。
///
/// 前一个包吃满自己的 `length` 后剩余量才留给后一个包，全部包状态置 0。
pub fn mark_iso_packets(packets: &mut [UsbipIsoPacketDescriptor], actual_total: usize) {
    let mut remaining = actual_total;
    for packet in packets.iter_mut() {
        packet.status = STATUS_OK;
        let wanted = (packet.length as usize).min(remaining);
        packet.actual_length = wanted as u32;
        remaining -= wanted;
    }
}

/// 失败时把所有等时包标记为 0 长度 + 错误码（spec §5.3）。
pub fn mark_iso_error(packets: &mut [UsbipIsoPacketDescriptor], status: i32) {
    for packet in packets.iter_mut() {
        packet.actual_length = 0;
        packet.status = status;
    }
}

/// 计算 IN 方向应该回多少字节。
///
/// 有等时包时用各包 `length` 之和（并按 `transfer_len` 与 16 MB 上限收敛），
/// 没有等时包时直接用 `transfer_len`。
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

// ─────────────────────────── §3.2 设备信息块 ───────────────────────────

/// DEVLIST / IMPORT 回包里描述一个 USB 设备的字段集合。
///
/// 这是「协议视图」，与 `uac1::Device` 解耦：服务端负责把设备描述符
/// 翻译成这个结构，协议层只负责按字节布局写出。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceInfo {
    /// sysfs 风格路径，形如 `/sys/devices/platform/submixr/1-3`。
    pub path: String,
    /// busid，形如 `1-3`（总线号-设备号）。
    pub busid: String,
    /// 总线号，恒为 1。
    pub busnum: u32,
    /// 设备号（= 虚拟线缆序号）。
    pub devnum: u32,
    /// 设备速度，全速为 [`SPEED_FULL`]。
    pub speed: u32,
    /// 厂商 ID（来自设备描述符，小端读出的值）。
    pub id_vendor: u16,
    /// 产品 ID（来自设备描述符）。
    pub id_product: u16,
    /// 设备版本号（来自设备描述符）。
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
///
/// 布局：`[u8;256] path` + `[u8;32] busid` + `u32 busnum` + `u32 devnum`
/// + `u32 speed` + `u16 idVendor` + `u16 idProduct` + `u16 bcdDevice`
/// + `u8 class` + `u8 subclass` + `u8 protocol` + `u8 configuration`
/// + `u8 num_configurations` + `u8 num_interfaces`。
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

/// 编码 DEVLIST 回包：`OpHeader` + 设备数量 + 每设备（312 + 3×4 字节）。
pub fn encode_devlist_reply(devices: &[DeviceInfo]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(
        OP_HEADER_SIZE + 4 + devices.len() * DEVICE_LIST_ENTRY_SIZE,
    );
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

// ─────────────────────────── 读取（解码）─ ───────────────────────────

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

/// 读 CMD_SUBMIT 主体（48 字节）。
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
    // 铁律：0xFFFF_FFFF 是「非等时」，不是数量；0 同样是「没有」。
    if count == NO_ISO_PACKETS || count == 0 {
        return Ok(Vec::new());
    }
    if count > MAX_ISO_PACKETS {
        return Err(UsbIpError::TooManyIsoPackets(count));
    }
    let total = count as usize * ISO_PACKET_SIZE;
    let mut buffer = vec![0u8; total];
    reader.read_exact(&mut buffer)?;
    buffer
        .chunks_exact(ISO_PACKET_SIZE)
        .map(UsbipIsoPacketDescriptor::decode)
        .collect()
}

/// IMPORT 请求里的 busid 字段长度（`[u8; 32]`，`\0` 填充）。
pub const IMPORT_BUSID_SIZE: usize = 32;

/// 读一个完整的 CMD_SUBMIT（主体 + OUT 数据 + 等时包描述符）。
///
/// OUT 数据长度必须用 **`body.transfer_len`**，不能用 `BasicHeader` 的任何字段：
/// `direction` 只表明方向（0 = OUT），长度信息只存在于主体里。
pub fn read_submit<R: Read>(
    reader: &mut R,
    header: BasicHeader,
) -> Result<SubmitRequest, UsbIpError> {
    let body = read_submit_body(reader, header)?;
    if body.transfer_len > MAX_TRANSFER_LENGTH {
        // spec §5.4：超过 16 MB 视为协议错误（调用方会断开连接）。
        return Err(UsbIpError::TransferTooLarge(body.transfer_len));
    }

    let out = if header.direction == DIRECTION_OUT && body.transfer_len > 0 {
        let mut buffer = vec![0u8; body.transfer_len as usize];
        reader.read_exact(&mut buffer)?;
        buffer
    } else {
        Vec::new()
    };

    let packets = read_iso_packets(reader, body.number_of_packets)?;
    Ok(SubmitRequest { header, body, out, packets })
}

/// 读 CMD_UNLINK 的负载：目标序列号（4 字节）+ 24 字节保留区。
pub fn read_unlink<R: Read>(reader: &mut R) -> Result<(u32, [u8; 24]), UsbIpError> {
    let mut target = [0u8; 4];
    reader.read_exact(&mut target)?;
    let mut reserved = [0u8; 24];
    reader.read_exact(&mut reserved)?;
    Ok((u32::from_be_bytes(target), reserved))
}

// ─────────────────────────── 写出（编码）─ ───────────────────────────

/// 编码一个完整的 RET_SUBMIT 帧。
///
/// 顺序（spec §2.4）：`BasicHeader` + `status(i32)` + `actual_length(u32)`
/// + `start_frame(u32)` + `number_of_packets(u32)` + `error_count(u32)`
/// + `padding(u64=0)` + 数据 + 等时包描述符。
///
/// # 铁律
///
/// 回复头里的 `devid`/`direction`/`ep` **必须为 0**（见 [`BasicHeader::reply`]）。
/// 另外 `status != 0` 时 `actual_length` 强制为 0 且不带任何数据。
pub fn encode_ret_submit(
    request: &SubmitRequest,
    status: i32,
    actual_length: u32,
    data: &[u8],
    packets: &[UsbipIsoPacketDescriptor],
    error_count: u32,
) -> Vec<u8> {
    // 失败时不允许带数据：长度归零，数据区为空。
    let (actual_length, data) = if status == STATUS_OK {
        (actual_length, data)
    } else {
        (0u32, &[][..])
    };

    // 非等时请求在回复里必须写回 NO_ISO_PACKETS，且不携带等时包描述符。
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

    let mut frame = Vec::with_capacity(
        RET_HEADER_SIZE + data.len() + reply_packets.len() * ISO_PACKET_SIZE,
    );
    // 铁律：只回 command + sequence，devid/direction/ep 必须为 0。
    frame.extend_from_slice(&BasicHeader::reply(RET_SUBMIT, request.header.sequence).encode());
    put_i32(&mut frame, status);
    put_u32(&mut frame, actual_length);
    put_u32(&mut frame, start_frame);
    put_u32(&mut frame, number_of_packets);
    put_u32(&mut frame, error_count);
    frame.extend_from_slice(&0u64.to_be_bytes()); // padding，必须为 0
    frame.extend_from_slice(data);
    for packet in reply_packets {
        frame.extend_from_slice(&packet.encode());
    }
    debug_assert!(frame.len() >= RET_HEADER_SIZE);
    frame
}

/// 写一个完整的 RET_SUBMIT 帧（见 [`encode_ret_submit`]）。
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

/// 编码 RET_UNLINK 帧：`BasicHeader{RET_UNLINK, sequence, 其余 0}` + `status(i32)`
/// + 24 字节 0，总计 48 字节（spec §2.5）。
pub fn encode_ret_unlink(sequence: u32, status: i32) -> Vec<u8> {
    let mut frame = Vec::with_capacity(RET_UNLINK_SIZE);
    frame.extend_from_slice(&BasicHeader::reply(RET_UNLINK, sequence).encode());
    put_i32(&mut frame, status);
    frame.extend_from_slice(&[0u8; 24]);
    debug_assert_eq!(frame.len(), RET_UNLINK_SIZE);
    frame
}

/// 写一个 RET_UNLINK 帧（见 [`encode_ret_unlink`]）。
pub fn write_ret_unlink<W: Write>(
    writer: &mut W,
    request: &BasicHeader,
    status: i32,
) -> Result<(), UsbIpError> {
    writer.write_all(&encode_ret_unlink(request.sequence, status))?;
    Ok(())
}

// ─────────────────────────── 测试 ───────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 从字节序列里取大端 u32（测试辅助）。
    fn be_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
    }

    /// 从字节序列里取大端 i32（测试辅助）。
    fn be_i32(bytes: &[u8], offset: usize) -> i32 {
        i32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
    }

    /// 从字节序列里取大端 u16（测试辅助）。
    fn be_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_be_bytes(bytes[offset..offset + 2].try_into().expect("2 字节"))
    }

    /// 构造一个等时 SUBMIT 请求（测试辅助）。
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
            header: BasicHeader { command: CMD_SUBMIT, sequence, devid: 1, direction, ep: endpoint },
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

    /// 构造一个非等时 SUBMIT 请求（测试辅助）。
    fn non_iso_request(sequence: u32, endpoint: u32, direction: u32, transfer_len: u32) -> SubmitRequest {
        SubmitRequest {
            header: BasicHeader { command: CMD_SUBMIT, sequence, devid: 3, direction, ep: endpoint },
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
        // 版本 0x0111 按大端写成 0x01 0x11
        assert_eq!(&bytes[0..2], &[0x01, 0x11]);
        // 操作码 0x8005 大端
        assert_eq!(&bytes[2..4], &[0x80, 0x05]);
        assert_eq!(&bytes[4..8], &[0x00, 0x00, 0x00, 0x00]);
        assert_eq!(OpHeader::decode(&bytes).expect("解码"), header);

        // status 必须大端：0x01020304 → 01 02 03 04
        let with_status = OpHeader::new(OP_REP_IMPORT, 0x0102_0304);
        assert_eq!(&with_status.encode()[4..8], &[0x01, 0x02, 0x03, 0x04]);

        // 读路径复用解码，但会校验版本号
        let mut cursor = &bytes[..];
        assert_eq!(read_op_header(&mut cursor).expect("读取"), header);

        let wrong_version = [0x01u8, 0x00, 0x80, 0x05, 0, 0, 0, 0];
        let mut cursor = &wrong_version[..];
        match read_op_header(&mut cursor) {
            Err(UsbIpError::UnsupportedVersion(version)) => assert_eq!(version, 0x0100),
            other => panic!("应返回 UnsupportedVersion，实际 {other:?}"),
        }

        // 长度不足必须报协议错误
        assert!(matches!(OpHeader::decode(&[0u8; 4]), Err(UsbIpError::Protocol(_))));
    }

    #[test]
    fn submit_body_parse() {
        // 手工平铺 48 字节，逐字段校验大端位置
        let mut raw = Vec::with_capacity(SUBMIT_BODY_SIZE);
        raw.extend_from_slice(&0x0A0B_0C0Du32.to_be_bytes()); // transfer_flags
        raw.extend_from_slice(&1920u32.to_be_bytes()); // transfer_len
        raw.extend_from_slice(&0x1234_5678u32.to_be_bytes()); // start_frame
        raw.extend_from_slice(&NO_ISO_PACKETS.to_be_bytes()); // number_of_packets
        raw.extend_from_slice(&1u32.to_be_bytes()); // interval
        raw.extend_from_slice(&[0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00]);
        assert_eq!(raw.len(), SUBMIT_BODY_SIZE);

        let mut cursor = &raw[..];
        let body = read_submit_body(&mut cursor, BasicHeader::default()).expect("解析主体");
        assert_eq!(body.transfer_flags, 0x0A0B_0C0D);
        assert_eq!(body.transfer_len, 1920);
        assert_eq!(body.start_frame, 0x1234_5678);
        // 铁律：0xFFFFFFFF = 非等时，不是负数、不是错误
        assert_eq!(body.number_of_packets, NO_ISO_PACKETS);
        assert_eq!(body.number_of_packets, u32::MAX);
        assert!(!body.is_isochronous());
        assert_eq!(body.interval, 1);
        assert_eq!(body.setup, [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00]);

        // 等时判定：只有既非 0xFFFFFFFF 也非 0 才是等时
        let mut iso_body = body;
        iso_body.number_of_packets = 10;
        assert!(iso_body.is_isochronous());
        iso_body.number_of_packets = 0;
        assert!(!iso_body.is_isochronous());

        // 编码与解码互为逆运算
        assert_eq!(SubmitBody::decode(&body.encode()).expect("往返"), body);
    }

    #[test]
    fn ret_submit_layout() {
        // 等时 IN：10 包 × 192 字节
        let request = iso_request(42, 0x82, DIRECTION_IN, 10, 192);
        let mut packets = request.packets.clone();
        let data = vec![0xA5u8; 1920];
        mark_iso_packets(&mut packets, data.len());

        let frame = encode_ret_submit(&request, STATUS_OK, data.len() as u32, &data, &packets, 0);
        // 48 字节固定头 + 1920 数据 + 10 × 16 等时包
        assert_eq!(RET_HEADER_SIZE, 48);
        assert_eq!(frame.len(), RET_HEADER_SIZE + 1920 + 10 * ISO_PACKET_SIZE);
        assert_eq!(frame.len(), 48 + 1920 + 160);

        assert_eq!(be_u32(&frame, 0), RET_SUBMIT);
        assert_eq!(be_u32(&frame, 4), 42);
        assert_eq!(be_i32(&frame, 20), STATUS_OK);
        assert_eq!(be_u32(&frame, 24), 1920); // actual_length
        assert_eq!(be_u32(&frame, 28), 0x100); // start_frame 原样带回
        assert_eq!(be_u32(&frame, 32), 10); // number_of_packets
        assert_eq!(be_u32(&frame, 36), 0); // error_count
        assert_eq!(be_u32(&frame, 40), 0); // padding 低 32 位
        assert_eq!(be_u32(&frame, 44), 0); // padding 高 32 位

        // 数据区和等时包偏移
        assert_eq!(frame[48], 0xA5);
        let first_packet = &frame[48 + 1920..48 + 1920 + ISO_PACKET_SIZE];
        assert_eq!(be_u32(first_packet, 0), 0); // offset
        assert_eq!(be_u32(first_packet, 4), 192); // length
        assert_eq!(be_u32(first_packet, 8), 192); // actual_length
        assert_eq!(be_i32(first_packet, 12), STATUS_OK);
        let last_packet = &frame[48 + 1920 + 9 * ISO_PACKET_SIZE..];
        assert_eq!(be_u32(last_packet, 0), 9 * 192);

        // 非等时：number_of_packets 必须写回 0xFFFFFFFF，且不带等时包
        let plain = non_iso_request(7, 0, DIRECTION_IN, 18);
        let plain_frame = encode_ret_submit(&plain, STATUS_OK, 18, &[1u8; 18], &[], 0);
        assert_eq!(plain_frame.len(), RET_HEADER_SIZE + 18);
        assert_eq!(be_u32(&plain_frame, 24), 18);
        assert_eq!(be_u32(&plain_frame, 28), 0); // 非等时 start_frame 归零
        assert_eq!(be_u32(&plain_frame, 32), NO_ISO_PACKETS);

        // 失败时强制 actual_length = 0 且不带数据
        let failed = encode_ret_submit(&request, STATUS_PIPE, 1920, &data, &packets, 10);
        assert_eq!(failed.len(), RET_HEADER_SIZE + 10 * ISO_PACKET_SIZE);
        assert_eq!(be_i32(&failed, 20), STATUS_PIPE);
        assert_eq!(be_u32(&failed, 24), 0);
    }

    #[test]
    fn ret_submit_zero_ids() {
        // 请求里故意带上非零 devid/direction/ep，回复必须把它们全部清零
        let request = iso_request(9, 0x82, DIRECTION_IN, 2, 192);
        assert_eq!(request.header.devid, 1);
        assert_eq!(request.header.ep, 0x82);

        let frame = encode_ret_submit(&request, STATUS_OK, 0, &[], &request.packets, 0);
        assert_eq!(be_u32(&frame, 0), RET_SUBMIT); // command 正确
        assert_eq!(be_u32(&frame, 4), 9); // sequence 配对
        assert_eq!(be_u32(&frame, 8), 0, "devid 必须为 0");
        assert_eq!(be_u32(&frame, 12), 0, "direction 必须为 0");
        assert_eq!(be_u32(&frame, 16), 0, "endpoint 必须为 0");

        // 写路径同样保证（走 Write 接口后字节一致）
        let mut buffer = Vec::new();
        write_ret_submit(&mut buffer, &request, STATUS_OK, 0, &[], &request.packets, 0)
            .expect("写出 RET_SUBMIT");
        assert_eq!(buffer, frame);

        // UNLINK 回复同样只回 command + sequence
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
            raw.extend_from_slice(&(index * 192).to_be_bytes()); // offset
            raw.extend_from_slice(&192u32.to_be_bytes()); // length
            raw.extend_from_slice(&0u32.to_be_bytes()); // actual_length
            raw.extend_from_slice(&0i32.to_be_bytes()); // status
        }
        let mut cursor = &raw[..];
        let packets = read_iso_packets(&mut cursor, 3).expect("解析等时包");
        assert_eq!(packets.len(), 3);
        assert_eq!(packets[0].offset, 0);
        assert_eq!(packets[1].offset, 192);
        assert_eq!(packets[2].offset, 384);
        assert_eq!(packets[2].length, 192);
        assert_eq!(packets[0].encode().len(), ISO_PACKET_SIZE);
        assert_eq!(UsbipIsoPacketDescriptor::decode(&packets[1].encode()).expect("往返"), packets[1]);

        // 0xFFFFFFFF 与 0 都不产生描述符
        let mut empty_cursor = &raw[..];
        assert!(read_iso_packets(&mut empty_cursor, NO_ISO_PACKETS).expect("非等时").is_empty());
        assert!(read_iso_packets(&mut empty_cursor, 0).expect("零包").is_empty());

        // 超过上限报错，绝不按 4294967295 去分配内存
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

        // 空列表：8 + 4
        assert_eq!(encode_devlist_reply(&[]).len(), OP_HEADER_SIZE + 4);

        // 单设备：8 + 4 + 324
        let single = encode_devlist_reply(std::slice::from_ref(&device));
        assert_eq!(DEVICE_INFO_SIZE, 312);
        assert_eq!(DEVICE_LIST_ENTRY_SIZE, 324);
        assert_eq!(single.len(), OP_HEADER_SIZE + 4 + DEVICE_LIST_ENTRY_SIZE);
        assert_eq!(single.len(), 8 + 4 + 324);
        assert_eq!(be_u16(&single, 2), OP_REP_DEVLIST);
        assert_eq!(be_u32(&single, 8), 1); // 设备数量

        // 设备条目从偏移 12 开始
        let entry = &single[12..];
        assert_eq!(read_fixed_string(&entry[0..256]), "/sys/devices/platform/submixr/1-3");
        assert_eq!(read_fixed_string(&entry[256..288]), "1-3");
        assert_eq!(be_u32(entry, 288), 1); // busnum
        assert_eq!(be_u32(entry, 292), 3); // devnum
        assert_eq!(be_u32(entry, 296), SPEED_FULL);
        assert_eq!(be_u16(entry, 300), 0xFFFF); // idVendor
        assert_eq!(be_u16(entry, 302), 0xCA03); // idProduct
        assert_eq!(be_u16(entry, 304), 0x0001); // bcdDevice
        assert_eq!(entry[306], 0x00); // class
        assert_eq!(entry[307], 0x00); // subclass
        assert_eq!(entry[308], 0x00); // protocol
        assert_eq!(entry[309], 1); // bConfigurationValue
        assert_eq!(entry[310], 1); // bNumConfigurations
        assert_eq!(entry[311], 3); // bNumInterfaces
        // 三个接口各 4 字节：AudioControl、AS 播放、AS 录音
        assert_eq!(&entry[312..316], &[0x01, 0x01, 0x00, 0x00]);
        assert_eq!(&entry[316..320], &[0x01, 0x02, 0x00, 0x00]);
        assert_eq!(&entry[320..324], &[0x01, 0x02, 0x00, 0x00]);

        // 双设备：8 + 4 + 2×324 = 660
        let both = encode_devlist_reply(&[device.clone(), device.clone()]);
        assert_eq!(both.len(), 8 + 4 + 2 * 324);
        assert_eq!(both.len(), 660);
        assert_eq!(be_u32(&both, 8), 2);
        assert_eq!(read_fixed_string(&both[12 + 324 + 256..12 + 324 + 288]), "1-3");

        // IMPORT 成功带 312 字节设备信息，失败只有 OP 头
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
        // 成功取消目标 URB 时回 -ECONNRESET（spec §3.3）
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

        // 没找到目标 URB 时回 0
        let missing = encode_ret_unlink(4, STATUS_OK);
        assert_eq!(missing.len(), 48);
        assert_eq!(be_i32(&missing, 20), 0);

        // 通过 Write 接口写出的字节一致
        let request = BasicHeader { command: CMD_UNLINK, sequence: 3, devid: 0, direction: 0, ep: 0 };
        let mut buffer = Vec::new();
        write_ret_unlink(&mut buffer, &request, STATUS_CONN_RESET).expect("写出 RET_UNLINK");
        assert_eq!(buffer, frame);
    }

    #[test]
    fn submit_read_path_limits() {
        // 完整读路径：头 + 主体 + OUT 数据 + 等时包
        let header = BasicHeader { command: CMD_SUBMIT, sequence: 5, devid: 1, direction: DIRECTION_OUT, ep: 0x01 };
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
        raw.extend_from_slice(&[0x11u8; 384]); // OUT 数据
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

        // transfer_len 超过 16 MB → 协议错误
        let oversized = BasicHeader { command: CMD_SUBMIT, sequence: 6, devid: 1, direction: DIRECTION_OUT, ep: 0x01 };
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

        // UNLINK 负载：目标 seq + 24 字节保留区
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

        // 余量分配：第一个包吃满，第二个包吃部分，第三个包为 0
        mark_iso_packets(&mut packets, 300);
        assert_eq!(packets[0].actual_length, 192);
        assert_eq!(packets[1].actual_length, 108);
        assert_eq!(packets[2].actual_length, 0);
        assert!(packets.iter().all(|packet| packet.status == STATUS_OK));

        // 失败：全部归零 + 错误码
        mark_iso_error(&mut packets, STATUS_CONN_RESET);
        assert!(packets.iter().all(|packet| packet.actual_length == 0));
        assert!(packets.iter().all(|packet| packet.status == STATUS_CONN_RESET));

        // 回包长度计算：等时取各包 length 之和，非等时取 transfer_len
        let body = SubmitBody {
            transfer_flags: 0,
            transfer_len: 500,
            start_frame: 0,
            number_of_packets: 3,
            interval: 1,
            setup: [0u8; 8],
        };
        assert_eq!(response_payload_length(&body, &packets), 500); // 576 收到 transfer_len 收敛
        let plain = SubmitBody { transfer_len: 64, number_of_packets: NO_ISO_PACKETS, ..body };
        assert_eq!(response_payload_length(&plain, &[]), 64);
    }

    #[test]
    fn fixed_string_helpers() {
        let mut slot = [0xFFu8; BUSID_SIZE];
        write_fixed_string(&mut slot, "1-30");
        assert_eq!(&slot[0..4], b"1-30");
        assert!(slot[4..].iter().all(|byte| *byte == 0));
        assert_eq!(read_fixed_string(&slot), "1-30");

        // 超长截断，不越界
        let long = "x".repeat(64);
        let mut small = [0u8; BUSID_SIZE];
        write_fixed_string(&mut small, &long);
        assert_eq!(read_fixed_string(&small).len(), BUSID_SIZE);

        // 中间出现 \0 即截断
        assert_eq!(read_fixed_string(b"1-2\0junk"), "1-2");
    }
}
