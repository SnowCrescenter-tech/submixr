//! USB/IP 线协议编解码。
//!
//! 仅负责字节与协议结构之间的映射，不包含连接调度与 I/O 状态机；服务端见 [`super::server`]。
//!
//! ## 两条协议铁律
//!
//! 1. `RET_SUBMIT` 回复中的 `devid`/`direction`/`ep` 必须为 0（见 [`BasicHeader::reply`]）。
//! 2. `number_of_packets == 0xFFFF_FFFF`（[`NO_ISO_PACKETS`]）表示非等时传输，不是错误码。

mod codec;
mod constants;
mod error;
mod wire;

#[cfg(test)]
mod tests;

pub use codec::*;
pub use constants::*;
pub use error::UsbIpError;
pub use wire::*;
