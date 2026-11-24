//! USB/IP 协议错误定义。

use std::error::Error;
use std::fmt;
use std::io;

use super::constants::{MAX_ISO_PACKETS, MAX_TRANSFER_LENGTH};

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
    /// 在绑定监听器之前调用了需要监听器的接口。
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

/// 构造一个「报文结构非法」错误。
pub(super) fn protocol_error(message: impl Into<String>) -> UsbIpError {
    UsbIpError::Protocol(message.into())
}
