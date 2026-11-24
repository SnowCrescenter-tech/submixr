//! USB/IP 协议魔数、命令码、状态码与报文尺寸常量。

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

/// 方向：主机 -> 设备（OUT）。
pub const DIRECTION_OUT: u32 = 0;
/// 方向：设备 -> 主机（IN）。
pub const DIRECTION_IN: u32 = 1;

/// 设备速度：全速（12 Mbps）。UAC1 音频设备用全速即可满足带宽。
pub const SPEED_FULL: u32 = 2;

/// 非等时 URB 的 `number_of_packets` 取值。
///
/// `0xFFFF_FFFF` 表示「非等时传输」，既不是负数也不是错误。
pub const NO_ISO_PACKETS: u32 = 0xFFFF_FFFF;

/// 成功（Linux errno 0）。
pub const STATUS_OK: i32 = 0;
/// `-ENOENT`：找不到目标。
pub const STATUS_NO_ENTRY: i32 = -2;
/// `-EINVAL`：参数非法。
pub const STATUS_INVALID: i32 = -22;
/// `-EPIPE`：端点 STALL。
pub const STATUS_PIPE: i32 = -32;
/// `-ECONNRESET`：连接重置（UNLINK 成功取消目标 URB 时也返回该状态）。
pub const STATUS_CONN_RESET: i32 = -104;

/// 单次传输长度上限：16 MB，超出视为协议错误并断开。
pub const MAX_TRANSFER_LENGTH: u32 = 16 * 1024 * 1024;

/// 等时包数量上限（防御性限制）。
pub const MAX_ISO_PACKETS: u32 = 4096;

/// OP 头长度：8 字节。
pub const OP_HEADER_SIZE: usize = 8;
/// BasicHeader 长度：20 字节。
pub const BASIC_HEADER_SIZE: usize = 20;
/// CMD_SUBMIT 主体长度：28 字节（`5 * u32 + [u8; 8] setup`）。
pub const SUBMIT_BODY_SIZE: usize = 5 * 4 + 8;
/// 等时包描述符长度：16 字节。
pub const ISO_PACKET_SIZE: usize = 16;
/// RET_SUBMIT 固定头长度：48 字节（`20 + 5 * 4 + 8`）。
pub const RET_HEADER_SIZE: usize = BASIC_HEADER_SIZE + 4 + 4 + 4 + 4 + 4 + 8;
/// RET_UNLINK 总长度：48 字节（`20 + 4 + 24`）。
pub const RET_UNLINK_SIZE: usize = BASIC_HEADER_SIZE + 4 + 24;
/// DEVLIST/IMPORT 回包里的路径字段长度。
pub const PATH_SIZE: usize = 256;
/// DEVLIST/IMPORT 回包里的 busid 字段长度。
pub const BUSID_SIZE: usize = 32;
/// IMPORT 请求里的 busid 字段长度（与 [`BUSID_SIZE`] 一致，`\0` 填充）。
pub const IMPORT_BUSID_SIZE: usize = BUSID_SIZE;

/// 单个设备的 USB 信息块长度：312 字节。
pub const DEVICE_INFO_SIZE: usize =
    PATH_SIZE + BUSID_SIZE + 4 + 4 + 4 + 2 + 2 + 2 + 1 + 1 + 1 + 1 + 1 + 1;
/// 每个接口在 DEVLIST 里占 4 字节：`{class, subclass, protocol, padding}`。
pub const INTERFACE_INFO_SIZE: usize = 4;
/// DEVLIST 里每个设备的完整条目：312 + 3 * 4 = 324 字节。
pub const DEVICE_LIST_ENTRY_SIZE: usize = DEVICE_INFO_SIZE + 3 * INTERFACE_INFO_SIZE;

/// DEVLIST 里每个设备报告的接口类别三元组：AudioControl、AS 播放、AS 录音。
pub const INTERFACE_CLASSES: [[u8; INTERFACE_INFO_SIZE]; 3] = [
    [0x01, 0x01, 0x00, 0],
    [0x01, 0x02, 0x00, 0],
    [0x01, 0x02, 0x00, 0],
];
