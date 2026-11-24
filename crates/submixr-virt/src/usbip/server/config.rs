//! USB/IP 服务端常量、配置结构与公共同步/网络工具函数。

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::uac1::Device;

use super::super::protocol::UsbIpError;

/// 控制端点（双向）：枚举与 UAC1 类请求均走此端点，必须串行处理。
pub const ENDPOINT_CONTROL: u32 = 0x00;
/// 播放端点号：主机 -> 设备（等时 OUT），规范地址 `0x01`。
pub const ENDPOINT_PLAYBACK: u32 = 0x01;
/// 录音端点号：设备 -> 主机（等时 IN），规范地址 `0x82`。
pub const ENDPOINT_CAPTURE: u32 = 0x02;

/// 默认监听端口：仅绑定回环地址 `127.0.0.1`。
pub const DEFAULT_PORT: u16 = 3240;

/// 默认等时并发上限，控制同时在飞的 URB 线程数。
pub const DEFAULT_MAX_ISO_INFLIGHT: usize = 32;

/// 单次等时预留上限（250 ms）。
pub(super) const MAX_ISO_RESERVATION: Duration = Duration::from_millis(250);
/// 等待线程检查取消/关机标志的时间切片。
pub(super) const WAIT_CHUNK: Duration = Duration::from_millis(2);

/// `serve()` 非阻塞 accept 空闲退避最小间隔（2 ms）。
pub(super) const ACCEPT_POLL_MIN: Duration = Duration::from_millis(2);
/// `serve()` 非阻塞 accept 空闲退避上限（50 ms）。
pub(super) const ACCEPT_POLL_MAX: Duration = Duration::from_millis(50);
/// OP 握手阶段读超时，防止恶意/挂死连接长期占用线程。
pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// 跨连接/URB 线程共享的 UAC1 设备句柄。
pub type SharedDevice = Arc<Mutex<Device>>;

/// USB/IP 服务端配置。
#[derive(Clone)]
pub struct ServerConfig {
    /// 监听地址，默认 `127.0.0.1:3240`；测试常用 `127.0.0.1:0` 获取临时端口。
    pub address: SocketAddr,
    /// 对外暴露的虚拟设备列表。
    pub devices: Vec<SharedDevice>,
    /// 等时 URB 并发上限。
    pub max_iso_inflight: usize,
    /// 是否向标准错误输出详细诊断日志。
    pub verbose: bool,
}

impl ServerConfig {
    /// 使用指定设备列表构造默认配置（监听 `127.0.0.1:3240`）。
    pub fn new(devices: Vec<SharedDevice>) -> Self {
        Self {
            address: default_address(),
            devices,
            max_iso_inflight: DEFAULT_MAX_ISO_INFLIGHT,
            verbose: false,
        }
    }

    /// 便捷构造：把已创建的 `uac1::Device` 列表包装为 [`SharedDevice`]。
    pub fn from_owned_devices(devices: Vec<Device>) -> Self {
        Self::new(
            devices
                .into_iter()
                .map(|device| Arc::new(Mutex::new(device)))
                .collect(),
        )
    }

    /// 指定回环监听端口，其余字段保持默认。
    pub fn with_port(mut self, port: u16) -> Self {
        self.address = SocketAddr::from(([127, 0, 0, 1], port));
        self
    }
}

/// 返回默认监听地址 `127.0.0.1:3240`。
pub fn default_address() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT))
}

/// 解析套接字地址文本（如 `"127.0.0.1:0"` 或 `"127.0.0.1:3240"`）。
pub fn parse_address(address: impl ToSocketAddrs) -> Result<SocketAddr, UsbIpError> {
    let mut addresses = address.to_socket_addrs()?;
    addresses
        .next()
        .ok_or_else(|| UsbIpError::Protocol("地址无法解析".to_string()))
}

/// 获取互斥锁并忽略中毒状态，防止单个工作线程 panic 导致整个服务端瘫痪。
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
