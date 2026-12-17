//! USB/IP 服务端：TCP 监听、OP 握手、DEVLIST/IMPORT 及 URB 循环调度。
//!
//! 职责划分：
//! * [`config`]：常量、`ServerConfig`、共享设备句柄与锁工具
//! * [`timeline`]：逐端点等时完成时刻时间轴（[`IsoTimeline`]）
//! * [`lease`]：RAII 设备独占租约
//! * [`timer`]：Windows 高精度定时器守卫与等时并发闸门
//! * [`handshake`]：OP_REQ_DEVLIST / OP_REQ_IMPORT 握手与设备映射
//! * [`urb_session`]：URB 主循环及控制/音频等时处理

mod config;
mod handshake;
mod lease;
mod timeline;
mod timer;
mod urb_session;

#[cfg(test)]
mod tests;

pub use config::{
    default_address, parse_address, ServerConfig, SharedDevice, DEFAULT_MAX_ISO_INFLIGHT,
    DEFAULT_PORT, ENDPOINT_CAPTURE, ENDPOINT_CONTROL, ENDPOINT_PLAYBACK,
};
pub use timeline::IsoTimeline;

use std::collections::HashMap;
use std::io;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::protocol::UsbIpError;
use config::lock;
use handshake::handle_connection;
use lease::Occupancy;

/// USB/IP 服务端。
///
/// ```no_run
/// use std::sync::atomic::AtomicBool;
/// use std::sync::Arc;
/// use submixr_virt::usbip::{Server, ServerConfig};
/// # fn demo(devices: Vec<submixr_virt::usbip::SharedDevice>) -> Result<(), Box<dyn std::error::Error>> {
/// let server = Server::new(ServerConfig::new(devices))?;
/// let address = server.bind()?;
/// println!("监听 {address}");
/// server.serve(Arc::new(AtomicBool::new(false)))?; // 阻塞
/// # Ok(())
/// # }
/// ```
pub struct Server {
    config: ServerConfig,
    listener: Mutex<Option<TcpListener>>,
    local_addr: Mutex<SocketAddr>,
}

impl Server {
    /// 构造服务端（不绑定端口，便于先构造再决定是否启动）。
    pub fn new(config: ServerConfig) -> Result<Self, UsbIpError> {
        if config.devices.is_empty() {
            eprintln!("submixr-virt: 警告：USB/IP 服务端没有任何虚拟设备");
        }
        let local_addr = config.address;
        Ok(Self {
            config,
            listener: Mutex::new(None),
            local_addr: Mutex::new(local_addr),
        })
    }

    /// 同步绑定监听端口并返回实际地址（`port = 0` 时是内核分配的端口）。
    pub fn bind(&self) -> Result<SocketAddr, UsbIpError> {
        let mut slot = lock(&self.listener);
        if let Some(listener) = slot.as_ref() {
            return Ok(listener.local_addr()?);
        }
        let listener = TcpListener::bind(self.config.address)?;
        let address = listener.local_addr()?;
        *lock(&self.local_addr) = address;
        *slot = Some(listener);
        Ok(address)
    }

    /// 当前监听地址（未绑定时返回配置里的地址）。
    pub fn local_addr(&self) -> SocketAddr {
        *lock(&self.local_addr)
    }

    /// 设备数量（测试与诊断用）。
    pub fn device_count(&self) -> usize {
        self.config.devices.len()
    }

    /// 通知阻塞在 `accept()` 的服务端线程立即退出（置位 `shutdown` 并发起一次本地自连唤醒）。
    pub fn wake_shutdown(&self, shutdown: &AtomicBool) {
        shutdown.store(true, Ordering::SeqCst);
        let addr = *lock(&self.local_addr);
        if addr.port() != 0 {
            let connect_ip = if addr.ip().is_unspecified() {
                SocketAddr::from(([127, 0, 0, 1], addr.port()))
            } else {
                addr
            };
            let _ = TcpStream::connect_timeout(&connect_ip, Duration::from_millis(150));
        }
    }

    /// 阻塞式服务循环，直到 `shutdown` 置位。
    ///
    /// 采用阻塞 `accept()`（空闲 0 Hz 零轮询）；关机时通过 [`Self::wake_shutdown`] 唤醒并安全回收连接线程。
    pub fn serve(&self, shutdown: Arc<AtomicBool>) -> Result<(), UsbIpError> {
        let listener = match lock(&self.listener).take() {
            Some(listener) => listener,
            None => TcpListener::bind(self.config.address)?,
        };
        *lock(&self.local_addr) = listener.local_addr()?;

        let registry: Arc<Mutex<HashMap<u64, TcpStream>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let occupancy: Occupancy = Arc::new(Mutex::new(HashMap::new()));
        let next_connection_id = AtomicU64::new(0);
        let mut handles: Vec<JoinHandle<()>> = Vec::new();

        while !shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, peer)) => {
                    if shutdown.load(Ordering::SeqCst) {
                        drop(stream);
                        break;
                    }
                    let _ = stream.set_nodelay(true);
                    let connection_id = next_connection_id.fetch_add(1, Ordering::Relaxed);
                    if let Ok(clone) = stream.try_clone() {
                        lock(&registry).insert(connection_id, clone);
                    }
                    let devices = self.config.devices.clone();
                    let max_iso_inflight = self.config.max_iso_inflight;
                    let connection_shutdown = shutdown.clone();
                    let verbose = self.config.verbose;
                    let registry_thread = registry.clone();
                    let occupancy_thread = occupancy.clone();
                    handles.retain(|h| !h.is_finished());
                    handles.push(thread::spawn(move || {
                        if let Err(error) = handle_connection(
                            stream,
                            &devices,
                            &occupancy_thread,
                            connection_id,
                            &connection_shutdown,
                            max_iso_inflight,
                            verbose,
                        ) {
                            if verbose {
                                eprintln!("submixr-virt: 连接 {peer} 结束: {error}");
                            }
                        }
                        lock(&registry_thread).remove(&connection_id);
                    }));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }

        for stream in lock(&registry).values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        lock(&registry).clear();
        for handle in handles.drain(..) {
            let _ = handle.join();
        }
        Ok(())
    }
}
