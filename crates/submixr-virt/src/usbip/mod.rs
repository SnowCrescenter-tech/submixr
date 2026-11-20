//! USB/IP 线协议 + 服务端实现（纯逻辑，不依赖 `windows` crate）。
//!
//! ## 为什么需要这一层
//!
//! Windows 侧用 `usbip-win2` 的 UDE 驱动（已被微软 attestation 签名）把 TCP 上
//! 的 USB 流量本地化成一个真实 USB 设备。我们只要说对 USB/IP 协议，Windows 就会
//! 用系统自带的 `USBAUDIO2.sys` 把我们的虚拟线缆识别成标准声卡——不需要自己写
//! 内核驱动、不需要 EV 证书。
//!
//! ## 模块划分
//!
//! | 子模块 | 职责 |
//! |---|---|
//! | [`protocol`] | 常量、结构体、字节编解码（无 I/O） |
//! | [`server`] | TCP 监听、OP 握手、URB 循环、等时时刻预留 |
//!
//! ```text
//! 主机 (usbip-win2 UDE)  --TCP 127.0.0.1:3240-->  Server::serve()
//!                                                   │
//!                                                   ├─ OP_DEVLIST → 设备列表
//!                                                   ├─ OP_IMPORT  → 进入 URB 循环
//!                                                   └─ URB 循环 ─→ uac1::Device（状态机）
//! ```
//!
//! ## 三条必须记住的协议约定
//!
//! 1. **`RET_SUBMIT` 回复的 `devid`/`direction`/`ep` 必须为 0**。
//!    USB/IP 只靠 `command` + `sequence` 配对请求与回复；把请求里的
//!    `devid`/`direction`/`ep` 回显回去，主机认为回复不匹配而丢弃，
//!    现象是「URB 永远 Pending、设备无声」。见
//!    [`protocol::BasicHeader::reply`]（签名上就只收 command + sequence）。
//! 2. **`number_of_packets == 0xFFFF_FFFF` 表示非等时传输**（[`protocol::NO_ISO_PACKETS`]）。
//!    不是负数，不是错误码；按 `i32` 解释会得 -1 并算错长度。
//! 3. **等时完成时刻必须逐端点累加预留**（[`server::IsoTimeline`]）。
//!    Windows 会一次性排队多个 10ms URB；若每个线程各自 `sleep(10ms)`，
//!    整批会同时回复，捕获速度比实时快约 10 倍。
//!
//! ## 端点映射
//!
//! | 端点 | 方向 | 用途 |
//! |---|---|---|
//! | [`server::ENDPOINT_CONTROL`] = `0x00` | 双向 | 控制传输（枚举、UAC1 类请求），**必须串行** |
//! | [`server::ENDPOINT_PLAYBACK`] = `0x01` | OUT | 播放：主机 → 设备 |
//! | [`server::ENDPOINT_CAPTURE`] = `0x82` | IN | 录音：设备 → 主机 |
//!
//! ## 典型用法
//!
//! ```no_run
//! use std::sync::atomic::AtomicBool;
//! use std::sync::Arc;
//! use submixr_virt::usbip::{Server, ServerConfig, SharedDevice};
//! # fn demo(devices: Vec<SharedDevice>) -> Result<(), Box<dyn std::error::Error>> {
//! let server = Server::new(ServerConfig::new(devices))?;
//! let address = server.bind()?;              // 先绑定，便于知道端口
//! eprintln!("USB/IP 服务端监听 {address}");
//! server.serve(Arc::new(AtomicBool::new(false)))?; // 阻塞，直到 shutdown 置位
//! # Ok(())
//! # }
//! ```

pub mod protocol;
pub mod server;

// ── 协议层：常量与结构体 ──
pub use protocol::{
    read_basic_header, read_iso_packets, read_op_header, read_submit, read_submit_body,
    read_unlink, write_op_header, write_ret_submit, write_ret_unlink,
    BasicHeader, DeviceInfo, OpHeader, SubmitBody, SubmitRequest, UsbIpError,
    UsbipIsoPacketDescriptor,
    BASIC_HEADER_SIZE, CMD_SUBMIT, CMD_UNLINK, DEVICE_INFO_SIZE, DEVICE_LIST_ENTRY_SIZE,
    DIRECTION_IN, DIRECTION_OUT, INTERFACE_CLASSES, ISO_PACKET_SIZE, MAX_ISO_PACKETS,
    MAX_TRANSFER_LENGTH, NO_ISO_PACKETS, OP_HEADER_SIZE, OP_REP_DEVLIST, OP_REP_IMPORT,
    OP_REQ_DEVLIST, OP_REQ_IMPORT, PROTOCOL_VERSION, RET_HEADER_SIZE, RET_SUBMIT, RET_UNLINK,
    RET_UNLINK_SIZE, SPEED_FULL, STATUS_CONN_RESET, STATUS_INVALID, STATUS_NO_ENTRY, STATUS_OK,
    STATUS_PIPE, SUBMIT_BODY_SIZE,
};

// ── 服务端 ──
pub use server::{
    default_address, parse_address, IsoTimeline, Server, ServerConfig, SharedDevice,
    DEFAULT_MAX_ISO_INFLIGHT, DEFAULT_PORT, ENDPOINT_CAPTURE, ENDPOINT_CONTROL, ENDPOINT_PLAYBACK,
};
