//! USB/IP 服务端：TCP 监听 → OP 握手 → DEVLIST / IMPORT → URB 循环。
//!
//! 对照 `docs/spec_usbip.md` §3/§4/§5。纯 `std` 实现，不依赖 tokio，也不要
//! `unsafe`：Windows 侧只需要 `usbip-win2` 的 UDE 驱动连上来，本进程就是一个
//! 普通 TCP 服务端。
//!
//! ## 线程模型
//!
//! ```text
//! serve() 线程
//!   └─ 每个 TCP 连接一个线程 handle_connection()
//!        ├─ OP 握手（DEVLIST / IMPORT）
//!        └─ URB 循环（单线程读）
//!             ├─ ep0 / 非等时 URB → 就地同步处理（保序，枚举不能乱）
//!             └─ 等时 URB → 预留完成时刻后各开一个线程（数据面并发）
//! ```
//!
//! ## 两条铁律（写错就是玄学 bug，见 [`super::protocol`]）
//!
//! 1. **RET_SUBMIT 回复的 `devid`/`direction`/`ep` 必须为 0**，只有
//!    `command` + `sequence` 参与配对。
//! 2. **等时完成时刻必须逐端点累加预留**（[`IsoTimeline`]），不能每个线程
//!    各自 `sleep(10ms)`：Windows 会一次性排队多个 10ms URB，各自 sleep 会
//!    让整批 URB 同时被回复 → 录音速度比实时快约 10 倍。

use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::uac1::{Device, SetupPacket};

use super::protocol::{
    self, DeviceInfo, SubmitRequest, BUSID_SIZE, CMD_SUBMIT, CMD_UNLINK, DIRECTION_IN, DIRECTION_OUT,
    OP_REQ_DEVLIST, OP_REQ_IMPORT, SPEED_FULL, STATUS_CONN_RESET, STATUS_OK,
    STATUS_PIPE, UsbIpError,
};

// ─────────────────────────── 端点与默认值 ───────────────────────────

/// 控制端点（双向）：枚举与 UAC1 类请求都走这里，**必须串行处理**。
pub const ENDPOINT_CONTROL: u32 = 0x00;
/// 播放端点号：主机 → 设备（等时 OUT），规范登记地址为 `0x01`。
pub const ENDPOINT_PLAYBACK: u32 = 0x01;
/// 录音端点号：设备 → 主机（等时 IN），规范登记地址为 `0x82`。
///
/// 注意：USB/IP 请求里的 `ep` 字段可能带方向位（`0x82`）也可能只给端点号
/// （`2`，`direction` 字段单独表示方向）。本实现两者都接受，见
/// [`endpoint_number`]。
pub const ENDPOINT_CAPTURE: u32 = 0x02;

/// 默认监听地址：只绑定回环，虚拟线缆不需要被局域网访问。
pub const DEFAULT_PORT: u16 = 3240;

/// 默认等时并发上限。Windows 会排队多个 10ms URB，32 个足够深且不会失控。
pub const DEFAULT_MAX_ISO_INFLIGHT: usize = 32;

/// 等时 URB 时长上限（spec §3.4：单次预留最多 250 ms）。
const MAX_ISO_RESERVATION: Duration = Duration::from_millis(250);

/// 等待线程检查取消标志 / 关机标志的粒度。
const WAIT_CHUNK: Duration = Duration::from_millis(2);

/// `serve()` 轮询 accept 的**初始**间隔（监听器设为非阻塞以便响应关机）。
///
/// # 为什么要退避（2026-11-21 优化）
///
/// 固定 2ms 轮询 = **每秒 500 次唤醒**，而稳态下这些唤醒全是
/// "没有新连接"的空转。USB/IP 客户端（usbip-win2 驱动）只在
/// 挂载/重连时连一次，所以 99.99% 的时间都是空的。
///
/// 但**不能**直接改回阻塞 `accept()`：Windows 上 `shutdown()`
/// 不会打断阻塞中的 accept（见 `serve()` 开头的注释），
/// 那样关机要等到下一个连接才生效。
///
/// 折中：**指数退避**——空闲越久轮询越稀，有连接立刻复位。
/// 2ms → 4 → 8 → 16 → 32 → 50（封顶）。稳态 ~20 次/秒 而非 500 次/秒，
/// 而新连接的最坏发现延迟只有 50ms（对人手插拔完全无感）。
const ACCEPT_POLL_MIN: Duration = Duration::from_millis(2);

/// accept 轮询间隔的上限（退避封顶）。
///
/// 50ms 的依据：USB/IP 挂载是低频操作（人手插拔 / 驱动重连），
/// 50ms 延迟不可感知；而每秒 20 次空转对一个常驻服务是可接受的成本。
const ACCEPT_POLL_MAX: Duration = Duration::from_millis(50);

/// 握手阶段读超时：连上来却不发请求的连接不能永久占线程。
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// 共享设备句柄。
///
/// `uac1::Device` 的 `handle_control` / `write_playback` / `read_capture` 都是
/// `&mut self`，因此跨线程共享必须套 `Mutex`。之所以不用 `Arc<Device>`：
/// 状态机（配置、alt setting、环形缓冲）必须可变。
pub type SharedDevice = Arc<Mutex<Device>>;

// ─────────────────────────── 配置 ───────────────────────────

/// 服务端配置。
#[derive(Clone)]
pub struct ServerConfig {
    /// 监听地址，默认 `127.0.0.1:3240`；测试用 `127.0.0.1:0` 拿临时端口。
    pub address: SocketAddr,
    /// 对外暴露的虚拟设备列表（来自 `uac1` 模块）。
    pub devices: Vec<SharedDevice>,
    /// 等时 URB 并发上限（背压，防止主机狂刷导致线程爆炸）。
    pub max_iso_inflight: usize,
    /// 打开后把连接/URB 诊断打到 stderr（排查驱动侧问题时用）。
    pub verbose: bool,
}

impl ServerConfig {
    /// 用一批设备构造配置，监听 `127.0.0.1:3240`。
    pub fn new(devices: Vec<SharedDevice>) -> Self {
        Self {
            address: default_address(),
            devices,
            max_iso_inflight: DEFAULT_MAX_ISO_INFLIGHT,
            verbose: false,
        }
    }

    /// 便捷构造：把已创建好的 `uac1::Device` 直接包成共享句柄。
    pub fn from_owned_devices(devices: Vec<Device>) -> Self {
        Self::new(devices.into_iter().map(|device| Arc::new(Mutex::new(device))).collect())
    }

    /// 指定监听端口（其余字段保持默认）。
    pub fn with_port(mut self, port: u16) -> Self {
        self.address = SocketAddr::from(([127, 0, 0, 1], port));
        self
    }
}

/// 默认监听地址 `127.0.0.1:3240`。
pub fn default_address() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT))
}

// ─────────────────────────── 等时完成时刻时间轴 ───────────────────────────

/// 逐端点的等时完成时刻时间轴（spec §3.4，**本模块最关键的 20 行**）。
///
/// Windows 会一次性排队多个 10ms 的等时 URB。如果每个 URB 的线程各自
/// `sleep(10ms)`，它们会在同一时刻醒来、同时回复，主机会误以为这批音频
/// 数据只花了 10ms → 录音速度比实时快约 10 倍（10 个 URB 一起完成）。
///
/// 正确做法：为每个端点维护一条「下一个可用完成时刻」，每次预留时在
/// **上一条时间轴的末尾**继续累加，从而保留 USB 全速 1 帧/毫秒的节奏，
/// 与主机排队深度无关。
#[derive(Debug, Clone)]
pub struct IsoTimeline {
    next: HashMap<u32, Instant>,
    max_reservation: Duration,
}

impl Default for IsoTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl IsoTimeline {
    /// 新建空时间轴。
    pub fn new() -> Self {
        Self { next: HashMap::new(), max_reservation: MAX_ISO_RESERVATION }
    }

    /// 为一个等时 URB 预留完成时刻，返回应当等待到的绝对时刻。
    ///
    /// - 每个包按 1 毫秒计（全速总线 1 帧 = 1 ms）；
    /// - 单次预留最多 [`MAX_ISO_RESERVATION`]（250 ms），防止主机报出离谱包数；
    /// - 起点取 `max(now, 该端点上一次预留的终点)`：即使主机之前静默过，
    ///   也不会一次补上「欠账」而突发回包。
    pub fn reserve(&mut self, endpoint: u32, packets: u32, now: Instant) -> Instant {
        let mut duration = Duration::from_millis(u64::from(packets));
        if duration > self.max_reservation {
            duration = self.max_reservation;
        }
        let previous = self.next.get(&endpoint).copied();
        let base = match previous {
            Some(previous) if previous > now => previous,
            _ => now,
        };
        let deadline = base + duration;
        self.next.insert(endpoint, deadline);
        deadline
    }

    /// 该端点当前的时间轴终点（没有预留过时为 `None`）。
    pub fn next_deadline(&self, endpoint: u32) -> Option<Instant> {
        self.next.get(&endpoint).copied()
    }

    /// 清空时间轴（连接重建时用）。
    pub fn reset(&mut self) {
        self.next.clear();
    }
}

// ─────────────────────────── 服务端 ───────────────────────────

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
    /// `bind()` 建好的监听器；`serve()` 取走使用（Arc 包着，便于多线程驱动）。
    listener: Mutex<Option<TcpListener>>,
    local_addr: Mutex<SocketAddr>,
}

impl Server {
    /// 构造服务端（不绑定端口，便于先构造再决定是否启动）。
    pub fn new(config: ServerConfig) -> Result<Self, UsbIpError> {
        if config.devices.is_empty() {
            // 没有设备也能跑（DEVLIST 回空列表），但通常是配置错误，给个提示。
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
    ///
    /// 之所以把绑定与 `serve()` 分开：集成测试要拿到端口后才能连上去，
    /// 而 `serve()` 是阻塞的。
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

    /// 阻塞式服务循环，直到 `shutdown` 置位。
    ///
    /// 每个连接一个线程；关机时关闭所有活跃连接并把连接线程 join 回来，
    /// 保证返回后不再有后台线程读写设备。
    pub fn serve(&self, shutdown: Arc<AtomicBool>) -> Result<(), UsbIpError> {
        let listener = match lock(&self.listener).take() {
            Some(listener) => listener,
            None => TcpListener::bind(self.config.address)?,
        };
        *lock(&self.local_addr) = listener.local_addr()?;
        // 监听器设为非阻塞，才能定期检查关机标志（Windows 上 shutdown 不会
        // 打断阻塞中的 accept）。
        listener.set_nonblocking(true)?;

        let registry: Arc<Mutex<HashMap<u64, TcpStream>>> =
            Arc::new(Mutex::new(HashMap::new()));
        // 设备占用表：busid → 连接 ID（保证同一虚拟线缆只被一个连接独占）。
        let occupancy: Occupancy = Arc::new(Mutex::new(HashMap::new()));
        let next_connection_id = AtomicU64::new(0);
        let mut handles: Vec<JoinHandle<()>> = Vec::new();
        // 当前轮询间隔（指数退避：空闲越久越稀，有连接立刻复位）
        let mut poll = ACCEPT_POLL_MIN;

        while !shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, peer)) => {
                    // 有连接进来 → 退避复位（下一轮立刻再检查，可能有连续挂载）
                    poll = ACCEPT_POLL_MIN;
                    // 关掉非阻塞继承，连接线程用普通阻塞 I/O（BIO 更简单）。
                    if let Err(error) = stream.set_nonblocking(false) {
                        if self.config.verbose {
                            eprintln!("submixr-virt: 设置阻塞模式失败 {peer}: {error}");
                        }
                        continue;
                    }
                    let _ = stream.set_nodelay(true);
                    let connection_id = next_connection_id.fetch_add(1, Ordering::Relaxed);
                    if let Ok(clone) = stream.try_clone() {
                        lock(&registry).insert(connection_id, clone);
                    }
                    let devices = self.config.devices.clone();
                    let connection_shutdown = shutdown.clone();
                    let verbose = self.config.verbose;
                    let registry_thread = registry.clone();
                    let occupancy_thread = occupancy.clone();
                    handles.push(thread::spawn(move || {
                        if let Err(error) = handle_connection(
                            stream,
                            &devices,
                            &occupancy_thread,
                            connection_id,
                            &connection_shutdown,
                            verbose,
                        ) {
                            if verbose {
                                eprintln!("submixr-virt: 连接 {peer} 结束: {error}");
                            }
                        }
                        lock(&registry_thread).remove(&connection_id);
                    }));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    // 没有新连接 → 指数退避（封顶 ACCEPT_POLL_MAX）
                    thread::sleep(poll);
                    poll = (poll * 2).min(ACCEPT_POLL_MAX);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }

        // 关机：打断所有活跃连接（阻塞读会立刻返回），再回收连接线程。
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

// ─────────────────────────── 连接处理 ───────────────────────────

/// 已占用设备登记表：`busid → 占用者连接 ID`。
///
/// **为什么需要它**：USB/IP 允许同一设备被 attach 多次（`usbip attach` 自身
/// 不做占用检查），每次 attach 都是一条独立 TCP 连接 + 一套独立 `IsoTimeline`。
/// 两个连接共享同一个 `Device`（同一把 Mutex），状态不会竞争，但**音频流会
/// 互相干扰**：两份等时流交替写入同一条环形缓冲，播放听起来断续/变速，录音
/// 则会被另一半数据污染。
///
/// 真实 USB 设备不可能被两台主机同时独占使用，所以这里拒绝第二次 IMPORT，
/// 保持设备的独占语义。释放靠 [`DeviceLease`] 的 Drop（RAII），连接异常断开
/// 也能正确归还。
type Occupancy = Arc<Mutex<HashMap<String, u64>>>;

/// IMPORT 成功后的设备租约：Drop 时自动从占用表摘除。
///
/// 用 RAII 而不是手动清理，是为了保证 `?` 提前返回、panic、连接异常断开等
/// 所有路径都能释放——手动清理漏一条路径就会让设备永久"被占用"。
struct DeviceLease {
    occupancy: Occupancy,
    busid: String,
    connection_id: u64,
}

impl DeviceLease {
    /// 尝试占用设备；已被占用则返回 `None`。
    fn acquire(occupancy: &Occupancy, busid: &str, connection_id: u64) -> Option<Self> {
        let mut table = lock(occupancy);
        if table.contains_key(busid) {
            return None;
        }
        table.insert(busid.to_string(), connection_id);
        Some(Self {
            occupancy: occupancy.clone(),
            busid: busid.to_string(),
            connection_id,
        })
    }
}

impl Drop for DeviceLease {
    fn drop(&mut self) {
        let mut table = lock(&self.occupancy);
        // 只在自己仍是持有者时摘除，避免误删别人的登记。
        if table.get(&self.busid) == Some(&self.connection_id) {
            table.remove(&self.busid);
        }
    }
}

/// 处理一个客户端的完整生命周期（OP 握手 + 可选 URB 循环）。
fn handle_connection(
    stream: TcpStream,
    devices: &[SharedDevice],
    occupancy: &Occupancy,
    connection_id: u64,
    shutdown: &Arc<AtomicBool>,
    verbose: bool,
) -> Result<(), UsbIpError> {
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let mut reader = BufReader::with_capacity(64 * 1024, stream.try_clone()?);
    let writer = Arc::new(Mutex::new(BufWriter::with_capacity(64 * 1024, stream.try_clone()?)));

    let header = protocol::read_op_header(&mut reader)?;
    if verbose {
        eprintln!("submixr-virt: OP 请求 0x{:04X}", header.code);
    }

    match header.code {
        OP_REQ_DEVLIST => {
            let infos = device_infos(devices);
            let frame = protocol::encode_devlist_reply(&infos);
            send_frame(&writer, &frame)?;
            Ok(())
        }
        OP_REQ_IMPORT => {
            let mut busid_raw = [0u8; BUSID_SIZE];
            reader.read_exact(&mut busid_raw)?;
            // spec §3.1：busid 是 32 字节定长字段，按 \0 截断后查找设备。
            let busid = protocol::read_fixed_string(&busid_raw);
            let Some(device) = find_device(devices, &busid) else {
                // 找不到设备：回 status = 1（非零）后断开。
                send_frame(&writer, &protocol::encode_import_reply(1, None))?;
                if verbose {
                    eprintln!("submixr-virt: IMPORT 找不到设备 {busid:?}");
                }
                return Ok(());
            };
            let info = {
                let guard = lock_device(&device);
                device_info_from(&guard)
            };
            // 独占语义：同一设备同时只能被一个连接 attach。
            // 真实 USB 设备无法被两台主机同时使用；重复 attach 会让两路等时流
            // 交替写同一条环形缓冲，表现为断续/变速/串音。
            let Some(_lease) = DeviceLease::acquire(occupancy, &busid, connection_id) else {
                // status = 1 表示「未找到」——协议里没有专门的"忙"状态码，
                // 复用 1 是既有实现（Virtual Cables）的做法，主机侧会显示 attach 失败。
                send_frame(&writer, &protocol::encode_import_reply(1, None))?;
                if verbose {
                    eprintln!("submixr-virt: IMPORT 拒绝 {busid}（已被其他连接占用）");
                }
                return Ok(());
            };
            send_frame(&writer, &protocol::encode_import_reply(0, Some(&info)))?;
            // 握手完成，进入 URB 循环前取消读超时（音频会话要长连接）。
            stream.set_read_timeout(None)?;
            if verbose {
                eprintln!("submixr-virt: IMPORT 成功 {busid}");
            }
            urb_loop(reader, writer, device, shutdown.clone(), verbose)
        }
        other => Err(UsbIpError::UnsupportedOperation(other)),
    }
}

/// 从设备列表里按 busid 找设备。
fn find_device(devices: &[SharedDevice], busid: &str) -> Option<SharedDevice> {
    devices
        .iter()
        .find(|device| lock_device(device).bus_id() == busid)
        .cloned()
}

/// 收集所有设备的协议视图（DEVLIST / IMPORT 回包用）。
fn device_infos(devices: &[SharedDevice]) -> Vec<DeviceInfo> {
    devices
        .iter()
        .map(|device| device_info_from(&lock_device(device)))
        .collect()
}

/// 把 `uac1::Device` 翻译成 DEVLIST 需要的字段（spec §3.2）。
///
/// 厂商号/产品号/版本号必须**从设备描述符里按小端解析**，不能凭空造：
/// 主机拿它做匹配，写错会「设备列表能看见但 attach 失败」。
fn device_info_from(device: &Device) -> DeviceInfo {
    let busid = device.bus_id().to_string();
    let number = device.number();
    let descriptor = device.descriptors().get_descriptor(0x01, 0).unwrap_or(&[]);

    // 设备描述符布局见 docs/spec_uac1.md §1（USB 描述符是小端）。
    let (id_vendor, id_product, bcd_device, class, subclass, protocol, num_configurations) =
        if descriptor.len() >= 18 {
            (
                u16::from_le_bytes([descriptor[8], descriptor[9]]),
                u16::from_le_bytes([descriptor[10], descriptor[11]]),
                u16::from_le_bytes([descriptor[12], descriptor[13]]),
                descriptor[4],
                descriptor[5],
                descriptor[6],
                descriptor[17],
            )
        } else {
            // 描述符还没生成好的兜底：用 spec_uac1 §1 的固定值。
            (
                0xFFFF,
                0xCA00u16.wrapping_add(number as u16),
                0x0001,
                0x00,
                0x00,
                0x00,
                1,
            )
        };

    DeviceInfo {
        path: format!("/sys/devices/platform/submixr/{busid}"),
        busid,
        busnum: 1,
        devnum: number as u32,
        speed: SPEED_FULL,
        id_vendor,
        id_product,
        bcd_device,
        class,
        subclass,
        protocol,
        configuration_value: 1,
        num_configurations,
        num_interfaces: 3,
    }
}

// ─────────────────────────── URB 循环 ───────────────────────────

/// URB 会话状态：时间轴、未完成 URB 的取消标志、并发闸门。
struct UrbSession {
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    timeline: IsoTimeline,
    /// 未完成 URB：sequence → 取消标志（UNLINK 用）。
    pending: HashMap<u32, Arc<AtomicBool>>,
    handles: Vec<JoinHandle<()>>,
    gate: Arc<InflightGate>,
    shutdown: Arc<AtomicBool>,
    verbose: bool,
}

impl UrbSession {
    /// 写一帧并立即 flush：低延迟音频不能等缓冲满。
    fn send(&self, frame: &[u8]) -> Result<(), UsbIpError> {
        send_frame(&self.writer, frame)
    }

    /// 把 `(status, actual_length, data)` 组装成 RET_SUBMIT 并发出去。
    ///
    /// 铁律：`encode_ret_submit` 内部只写 `command` + `sequence`，
    /// `devid`/`direction`/`ep` 恒为 0。
    fn reply(
        &self,
        submit: &SubmitRequest,
        status: i32,
        actual_length: u32,
        data: &[u8],
        error_count: u32,
    ) -> Result<(), UsbIpError> {
        let frame = protocol::encode_ret_submit(
            submit,
            status,
            actual_length,
            data,
            &submit.packets,
            error_count,
        );
        self.send(&frame)
    }

    /// 同步处理一个 SUBMIT（控制传输与非等时传输都走这里，保序）。
    fn process_submit_sync(&mut self, mut submit: SubmitRequest) -> Result<(), UsbIpError> {
        let (status, actual_length, data) = process_data_urb(&self.device, &mut submit);
        self.reply(&submit, status, actual_length, &data, 0)
    }

    /// 等时 URB：先在单线程读取上下文按端点累加预留时间轴；
    /// 播放 OUT 方向必须在此就地顺序写入 `playback_ring`，避免并发工作线程抢锁乱序。
    fn spawn_iso(&mut self, mut submit: SubmitRequest) -> Result<(), UsbIpError> {
        let sequence = submit.header.sequence;
        let endpoint = endpoint_number(submit.header.ep);
        // 关键：在这里（单线程上下文）按端点累加预留，绝不放到工作线程里。
        let deadline = self.timeline.reserve(endpoint, submit.body.number_of_packets, Instant::now());
        let is_playback = endpoint == ENDPOINT_PLAYBACK
            && effective_direction(&submit) == DIRECTION_OUT;
        let precomputed = if is_playback {
            Some(process_data_urb(&self.device, &mut submit))
        } else {
            None
        };

        let cancel = Arc::new(AtomicBool::new(false));
        self.pending.insert(sequence, cancel.clone());

        let job = IsoJob {
            writer: self.writer.clone(),
            device: self.device.clone(),
            gate: self.gate.clone(),
            cancel,
            shutdown: self.shutdown.clone(),
            deadline,
            submit,
            precomputed,
            verbose: self.verbose,
        };
        self.gate.acquire();
        self.handles.push(thread::spawn(move || job.run()));
        // 回收已经结束的线程句柄，避免长会话里句柄无限增长。
        self.handles.retain(|handle| !handle.is_finished());
        Ok(())
    }

    /// 打印一条 URB 诊断日志（`verbose` 模式下）。
    ///
    /// 格式对照 spec 与参考实现，便于和 `usbip.exe` 的输出交叉核对。
    /// 控制传输只打 8 个 setup + 方向；数据面打端点/长度/等时包数。
    fn trace_submit(&self, submit: &SubmitRequest) {
        let direction = if effective_direction(submit) == DIRECTION_IN { "IN" } else { "OUT" };
        if endpoint_number(submit.header.ep) == ENDPOINT_CONTROL {
            let setup = SetupPacket::parse(&submit.body.setup);
            eprintln!(
                "submixr-virt: URB CTRL seq={} dir={} bmRequestType=0x{:02X} bRequest=0x{:02X} \
                 wValue=0x{:04X} wIndex=0x{:04X} wLength={}",
                submit.header.sequence,
                direction,
                setup.request_type,
                setup.request,
                setup.value,
                setup.index,
                setup.length
            );
        } else {
            eprintln!(
                "submixr-virt: URB DATA seq={} ep=0x{:02X} dir={} len={} iso_packets={}",
                submit.header.sequence,
                submit.header.ep,
                direction,
                submit.body.transfer_len,
                submit.body.number_of_packets
            );
        }
    }

    /// 标记某个未完成 URB 为已取消；返回是否真的找到。
    fn cancel(&mut self, sequence: u32) -> bool {
        match self.pending.remove(&sequence) {
            Some(cancel) => {
                cancel.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// 连接结束时：取消所有未完成 URB 并回收线程。
    fn drain(self) {
        for cancel in self.pending.values() {
            cancel.store(true, Ordering::SeqCst);
        }
        drop(self.pending);
        for handle in self.handles {
            let _ = handle.join();
        }
    }
}

/// 等时 URB 工作线程的上下文。
struct IsoJob {
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    gate: Arc<InflightGate>,
    cancel: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    deadline: Instant,
    submit: SubmitRequest,
    /// 播放 OUT 已在 `spawn_iso` 单线程阶段保序写入缓冲并预先计算的回复元组。
    precomputed: Option<(i32, u32, Vec<u8>)>,
    verbose: bool,
}

impl IsoJob {
    fn run(mut self) {
        let (status, actual_length, data) = if let Some(pre) = self.precomputed.take() {
            if wait_until(self.deadline, &self.cancel, &self.shutdown) {
                pre
            } else {
                cancelled(&mut self.submit)
            }
        } else if !wait_until(self.deadline, &self.cancel, &self.shutdown) {
            // 录音等时 IN 必须等到完成时刻之后再采样 capture_ring，否则采样时刻会漂。
            cancelled(&mut self.submit)
        } else {
            process_data_urb(&self.device, &mut self.submit)
        };

        let error_count = if status == STATUS_OK { 0 } else { self.submit.packets.len() as u32 };
        let frame = protocol::encode_ret_submit(
            &self.submit,
            status,
            actual_length,
            &data,
            &self.submit.packets,
            error_count,
        );
        if let Err(error) = send_frame(&self.writer, &frame) {
            if self.verbose {
                eprintln!("submixr-virt: 等时回复失败 seq={}: {error}", self.submit.header.sequence);
            }
        }
        self.gate.release();
    }
}

/// 被 UNLINK 取消（或服务端关机）时的回复：所有等时包置错误、长度 0。
fn cancelled(submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    protocol::mark_iso_error(&mut submit.packets, STATUS_CONN_RESET);
    (STATUS_CONN_RESET, 0, Vec::new())
}

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

/// 进程存在活跃 USB/IP 连接期间申请 1ms 系统定时器精度，避免 Win10 默认 15.6ms 节拍拖垮等时 URB 回复节奏。
struct WinTimerGuard {
    #[cfg(windows)]
    active: bool,
}

impl WinTimerGuard {
    fn acquire() -> Self {
        #[cfg(windows)]
        {
            // SAFETY: 成对调用 winmm 多媒体定时器 API，1ms 为系统支持的最小周期。
            let rc = unsafe { timeBeginPeriod(1) };
            return Self { active: rc == 0 };
        }
        #[cfg(not(windows))]
        Self {}
    }
}

impl Drop for WinTimerGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.active {
            // SAFETY: 与 `timeBeginPeriod(1)` 严格配对释放。
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

/// URB 主循环：读命令 → 同步/异步处理 → 回包。
fn urb_loop(
    mut reader: BufReader<TcpStream>,
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    shutdown: Arc<AtomicBool>,
    verbose: bool,
) -> Result<(), UsbIpError> {
    let _timer_guard = WinTimerGuard::acquire();
    let mut session = UrbSession {
        writer,
        device,
        timeline: IsoTimeline::new(),
        pending: HashMap::new(),
        handles: Vec::new(),
        gate: Arc::new(InflightGate::new(DEFAULT_MAX_ISO_INFLIGHT)),
        shutdown,
        verbose,
    };

    let result = (|| -> Result<(), UsbIpError> {
        loop {
            if session.shutdown.load(Ordering::SeqCst) {
                return Ok(());
            }
            let header = match protocol::read_basic_header(&mut reader) {
                Ok(header) => header,
                Err(UsbIpError::Io(error))
                    if matches!(
                        error.kind(),
                        io::ErrorKind::UnexpectedEof
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::BrokenPipe
                    ) =>
                {
                    // 主机正常断开（驱动卸载 / 系统关机），不是错误。
                    return Ok(());
                }
                Err(error) => return Err(error),
            };

            match header.command {
                CMD_SUBMIT => {
                    let submit = protocol::read_submit(&mut reader, header)?;
                    // 诊断：URB 级日志。没有这行日志就没法判断「Windows 是否真的
                    // 发起了传输」—— 之前 M1 验收曾把「日志缺失」误判成「零 URB」。
                    if session.verbose {
                        session.trace_submit(&submit);
                    }
                    if header.ep & 0x7F == ENDPOINT_CONTROL || !submit.is_isochronous() {
                        // 铁律：ep0 与非等时传输必须同步处理，否则枚举会随机失败。
                        session.process_submit_sync(submit)?;
                    } else {
                        session.spawn_iso(submit)?;
                    }
                }
                CMD_UNLINK => {
                    let (target, _reserved) = protocol::read_unlink(&mut reader)?;
                    let found = session.cancel(target);
                    let status = if found { STATUS_CONN_RESET } else { STATUS_OK };
                    let frame = protocol::encode_ret_unlink(header.sequence, status);
                    session.send(&frame)?;
                }
                other => return Err(UsbIpError::UnsupportedCommand(other)),
            }
        }
    })();

    session.drain();
    result
}

// ─────────────────────────── URB 数据面处理 ───────────────────────────

/// 处理一个 SUBMIT 的数据面（不含 socket，便于单测与复用）：
/// 返回 `(status, actual_length, 要回给主机的数据)`。
fn process_data_urb(device: &SharedDevice, submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    let endpoint = endpoint_number(submit.header.ep);
    let direction = effective_direction(submit);
    match (endpoint, direction) {
        (ENDPOINT_CONTROL, _) => handle_control(device, submit),
        (ENDPOINT_PLAYBACK, DIRECTION_OUT) => handle_playback(device, submit),
        (ENDPOINT_CAPTURE, DIRECTION_IN) => handle_capture(device, submit),
        _ => {
            // 未定义的端点/方向组合：STALL，等时包也要置错。
            protocol::mark_iso_error(&mut submit.packets, STATUS_PIPE);
            (STATUS_PIPE, 0, Vec::new())
        }
    }
}

/// 控制传输（`ep == 0`）：调用设备状态机，按 `wLength` 截断。
fn handle_control(device: &SharedDevice, submit: &SubmitRequest) -> (i32, u32, Vec<u8>) {
    let setup = SetupPacket::parse(&submit.body.setup);
    let (mut data, status) = {
        let mut guard = lock_device(device);
        guard.handle_control(setup, &submit.out)
    };
    let limit = submit.body.transfer_len as usize;
    if data.len() > limit {
        data.truncate(limit);
    }

    if effective_direction(submit) == DIRECTION_OUT {
        // OUT 请求：主机只关心它发了多少字节过去，不回数据。
        let actual_length = if status == STATUS_OK { submit.out.len() as u32 } else { 0 };
        (status, actual_length, Vec::new())
    } else if status == STATUS_OK {
        (STATUS_OK, data.len() as u32, data)
    } else {
        (status, 0, Vec::new())
    }
}

/// 播放（等时 OUT，ep 1）：写入环形缓冲。
///
/// **首包早到容忍**（spec §5.1）：接口还没激活时主机可能已经把第一个等时包
/// 发过来了（`SET_INTERFACE` 前后的竞态）。此时**接受并丢弃**，返回成功，
/// 绝不能因为「还没激活」拆连接——拆了 Windows 会反复重连并最终禁用设备。
fn handle_playback(device: &SharedDevice, submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    let written = {
        let mut guard = lock_device(device);
        if guard.playback_active() {
            guard.write_playback(&submit.out)
        } else {
            submit.out.len() // 接受并丢弃
        }
    };
    protocol::mark_iso_packets(&mut submit.packets, written);
    (STATUS_OK, written as u32, Vec::new())
}

/// 录音（等时 IN，ep 2/0x82）：从环形缓冲取数据，不足补数字静音。
fn handle_capture(device: &SharedDevice, submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    let length = protocol::response_payload_length(&submit.body, &submit.packets);
    let mut data = vec![0u8; length];
    {
        let mut guard = lock_device(device);
        if guard.capture_active() {
            guard.read_capture(&mut data);
        }
        // 未激活时保持全 0：这就是合法的数字静音，不要返回错误。
    }
    protocol::mark_iso_packets(&mut submit.packets, data.len());
    (STATUS_OK, data.len() as u32, data)
}

// ─────────────────────────── 并发闸门 / 等待 ───────────────────────────

/// 简单的并发闸门：限制同时在飞的等时 URB 数量（背压）。
#[derive(Debug)]
struct InflightGate {
    limit: usize,
    in_flight: Mutex<usize>,
    available: Condvar,
}

impl InflightGate {
    fn new(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            in_flight: Mutex::new(0),
            available: Condvar::new(),
        }
    }

    fn acquire(&self) {
        let mut in_flight = lock(&self.in_flight);
        while *in_flight >= self.limit {
            in_flight = match self.available.wait(in_flight) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        *in_flight += 1;
    }

    fn release(&self) {
        let mut in_flight = lock(&self.in_flight);
        *in_flight = in_flight.saturating_sub(1);
        self.available.notify_one();
    }
}

/// 等到 `deadline`，期间可被 UNLINK（`cancel`）或关机打断。
///
/// 返回 `false` 表示被打断（调用方按 -ECONNRESET 回包）。
fn wait_until(deadline: Instant, cancel: &AtomicBool, shutdown: &AtomicBool) -> bool {
    loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        // 分片睡眠：既保证取消能及时生效，也避免长睡把关机拖住。
        thread::sleep((deadline - now).min(WAIT_CHUNK));
    }
}

// ─────────────────────────── 小工具 ───────────────────────────

/// 从请求的 `ep` 字段取端点号：`0x82` 与 `2` 都视为端点 2。
///
/// 规范登记的端点地址带方向位（`0x82`），但 USB/IP 请求里也常见裸端点号
/// （`2`）+ 独立的 `direction` 字段。两种写法都接受，避免主机制差异导致
/// 音频端点被当成「未知端点」而 STALL。
fn endpoint_number(ep: u32) -> u32 {
    ep & 0x7F
}

/// 有效方向：优先看 `direction` 字段，同时兼容 `ep` 里的方向位。
fn effective_direction(submit: &SubmitRequest) -> u32 {
    if submit.header.direction == DIRECTION_IN || submit.header.ep & 0x80 != 0 {
        DIRECTION_IN
    } else {
        DIRECTION_OUT
    }
}

/// 取锁，忽略「中毒」状态（某个线程 panic 不该让整个服务端瘫掉）。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 取设备锁。
fn lock_device(device: &SharedDevice) -> MutexGuard<'_, Device> {
    lock(device)
}

/// 写一帧到连接并 flush。
fn send_frame(writer: &Arc<Mutex<BufWriter<TcpStream>>>, frame: &[u8]) -> Result<(), UsbIpError> {
    let mut guard = lock(writer);
    guard.write_all(frame)?;
    guard.flush()?;
    Ok(())
}

/// 解析 `ToSocketAddrs`（对外部调用方的小便利，测试里用 `127.0.0.1:0`）。
pub fn parse_address(address: impl ToSocketAddrs) -> Result<SocketAddr, UsbIpError> {
    let mut addresses = address.to_socket_addrs()?;
    addresses
        .next()
        .ok_or_else(|| UsbIpError::Protocol("地址无法解析".to_string()))
}

// ─────────────────────────── 测试 ───────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream as ClientStream;

    use super::super::protocol::{
        encode_op_header, read_fixed_string, BasicHeader, OpHeader, UsbipIsoPacketDescriptor,
        BASIC_HEADER_SIZE, NO_ISO_PACKETS, OP_REP_DEVLIST, OP_REP_IMPORT, PROTOCOL_VERSION,
        RET_SUBMIT, RET_UNLINK,
    };

    // ── 测试辅助：客户端回包解析 ──

    /// 一条 URB 回复（RET_SUBMIT 或 RET_UNLINK）的解析结果。
    #[derive(Debug)]
    struct Reply {
        header: BasicHeader,
        status: i32,
        actual_length: u32,
        start_frame: u32,
        number_of_packets: u32,
        error_count: u32,
        data: Vec<u8>,
        packets: Vec<UsbipIsoPacketDescriptor>,
    }

    fn be_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
    }

    fn be_i32(bytes: &[u8], offset: usize) -> i32 {
        i32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 字节"))
    }

    /// 从连接读一条完整的 URB 回复（按 RET_SUBMIT / RET_UNLINK 布局解析）。
    ///
    /// `request_direction` 是**原始请求**的方向：只有 IN 方向的 RET_SUBMIT 才
    /// 在 `actual_length` 字节后跟数据。OUT 方向（例如播放、SET_CONFIGURATION）
    /// 的回复只报「主机发过来多少字节」，数据区为空 —— 这是 USB/IP 的规定，
    /// 客户端若按 `actual_length` 去读会一直阻塞。
    fn read_reply(stream: &mut ClientStream, request_direction: u32) -> Reply {
        let mut header_bytes = [0u8; BASIC_HEADER_SIZE];
        stream.read_exact(&mut header_bytes).expect("读回复头");
        let header = BasicHeader::decode(&header_bytes).expect("解析回复头");

        if header.command == RET_UNLINK {
            let mut tail = [0u8; 28];
            stream.read_exact(&mut tail).expect("读 UNLINK 尾部");
            assert!(tail[4..].iter().all(|byte| *byte == 0), "UNLINK 保留区必须为 0");
            return Reply {
                header,
                status: be_i32(&tail, 0),
                actual_length: 0,
                start_frame: 0,
                number_of_packets: 0,
                error_count: 0,
                data: Vec::new(),
                packets: Vec::new(),
            };
        }

        assert_eq!(header.command, RET_SUBMIT, "只应收到 RET_SUBMIT / RET_UNLINK");
        let mut fixed = [0u8; 28];
        stream.read_exact(&mut fixed).expect("读 RET_SUBMIT 固定段");
        let status = be_i32(&fixed, 0);
        let actual_length = be_u32(&fixed, 4);
        let start_frame = be_u32(&fixed, 8);
        let number_of_packets = be_u32(&fixed, 12);
        let error_count = be_u32(&fixed, 16);
        assert_eq!(be_u32(&fixed, 20), 0, "padding 低 32 位必须为 0");
        assert_eq!(be_u32(&fixed, 24), 0, "padding 高 32 位必须为 0");

        // 只有 IN 方向的回复带数据区。
        let has_data = request_direction == DIRECTION_IN && status == STATUS_OK;
        let mut data = Vec::new();
        if has_data && actual_length > 0 {
            data = vec![0u8; actual_length as usize];
            stream.read_exact(&mut data).expect("读 RET_SUBMIT 数据");
        } else if request_direction == DIRECTION_OUT {
            debug_assert!(data.is_empty());
        }
        let mut packets = Vec::new();
        if number_of_packets != NO_ISO_PACKETS && number_of_packets != 0 {
            for _ in 0..number_of_packets {
                let mut raw = [0u8; 16];
                stream.read_exact(&mut raw).expect("读等时包描述符");
                packets.push(UsbipIsoPacketDescriptor::decode(&raw).expect("解析等时包"));
            }
        }
        Reply {
            header,
            status,
            actual_length,
            start_frame,
            number_of_packets,
            error_count,
            data,
            packets,
        }
    }

    // ── 测试辅助：起一个真实 TCP 服务端 ──

    struct TestServer {
        address: SocketAddr,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl TestServer {
        fn start(device_count: usize) -> Self {
            let devices: Vec<SharedDevice> = (1..=device_count)
                .map(|number| Arc::new(Mutex::new(Device::new(number, 40).expect("创建设备"))))
                .collect();
            Self::start_with(devices)
        }

        fn start_with(devices: Vec<SharedDevice>) -> Self {
            let config = ServerConfig {
                address: SocketAddr::from(([127, 0, 0, 1], 0)),
                devices,
                max_iso_inflight: DEFAULT_MAX_ISO_INFLIGHT,
                verbose: false,
            };
            let server = Arc::new(Server::new(config).expect("构造服务端"));
            let address = server.bind().expect("绑定端口");
            let shutdown = Arc::new(AtomicBool::new(false));
            let server_thread = server.clone();
            let shutdown_thread = shutdown.clone();
            let thread = thread::spawn(move || {
                server_thread.serve(shutdown_thread).expect("service loop");
            });
            Self { address, shutdown, thread: Some(thread) }
        }

        fn connect(&self) -> ClientStream {
            let stream = ClientStream::connect(self.address).expect("连接服务端");
            stream.set_nodelay(true).expect("禁用 Nagle");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("读超时");
            stream
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// 客户端发一个 OP 请求。
    fn send_op(stream: &mut ClientStream, code: u16) {
        stream.write_all(&encode_op_header(code, 0)).expect("发 OP 请求");
        stream.flush().expect("刷 OP 请求");
    }

    /// 读 OP 回包头。
    fn read_op(stream: &mut ClientStream) -> OpHeader {
        let mut raw = [0u8; 8];
        stream.read_exact(&mut raw).expect("读 OP 回包");
        OpHeader::decode(&raw).expect("解析 OP 回包")
    }

    /// 构造一条控制传输的 SUBMIT 字节流。
    fn control_submit(
        sequence: u32,
        setup: [u8; 8],
        direction: u32,
        transfer_len: u32,
        out: &[u8],
    ) -> Vec<u8> {
        let header = BasicHeader {
            command: CMD_SUBMIT,
            sequence,
            devid: 1,
            direction,
            ep: 0,
        };
        let body = protocol::SubmitBody {
            transfer_flags: 0,
            transfer_len,
            start_frame: 0,
            number_of_packets: NO_ISO_PACKETS,
            interval: 0,
            setup,
        };
        let mut frame = Vec::new();
        frame.extend_from_slice(&header.encode());
        frame.extend_from_slice(&body.encode());
        // OUT 方向才有数据段
        frame.extend_from_slice(out);
        frame
    }

    /// 构造一条等时 SUBMIT 的字节流。
    fn iso_submit(
        sequence: u32,
        endpoint: u32,
        direction: u32,
        packets: u32,
        packet_len: u32,
        out_len: usize,
    ) -> Vec<u8> {
        let header = BasicHeader {
            command: CMD_SUBMIT,
            sequence,
            devid: 1,
            direction,
            ep: endpoint,
        };
        let body = protocol::SubmitBody {
            transfer_flags: 0,
            transfer_len: packets * packet_len,
            start_frame: 0x40,
            number_of_packets: packets,
            interval: 1,
            setup: [0u8; 8],
        };
        let mut frame = Vec::new();
        frame.extend_from_slice(&header.encode());
        frame.extend_from_slice(&body.encode());
        frame.extend_from_slice(&vec![0x33u8; out_len]);
        for index in 0..packets {
            let descriptor = UsbipIsoPacketDescriptor {
                offset: index * packet_len,
                length: packet_len,
                actual_length: 0,
                status: 0,
            };
            frame.extend_from_slice(&descriptor.encode());
        }
        frame
    }

    /// 走完 IMPORT 握手并返回连接（已进入 URB 循环）。
    fn import_device(server: &TestServer, busid: &str) -> ClientStream {
        let mut stream = server.connect();
        send_op(&mut stream, OP_REQ_IMPORT);
        let mut raw = [0u8; BUSID_SIZE];
        let bytes = busid.as_bytes();
        raw[..bytes.len()].copy_from_slice(bytes);
        stream.write_all(&raw).expect("发 busid");
        stream.flush().expect("刷 busid");
        let op = read_op(&mut stream);
        assert_eq!(op.code, OP_REP_IMPORT);
        assert_eq!(op.status, 0, "IMPORT 应成功");
        let mut info = [0u8; protocol::DEVICE_INFO_SIZE];
        stream.read_exact(&mut info).expect("读设备信息");
        stream
    }

    /// 发一个控制请求并读回复。
    fn control_roundtrip(
        stream: &mut ClientStream,
        sequence: u32,
        setup: [u8; 8],
        direction: u32,
        transfer_len: u32,
        out: &[u8],
    ) -> Reply {
        let frame = control_submit(sequence, setup, direction, transfer_len, out);
        stream.write_all(&frame).expect("发控制 SUBMIT");
        stream.flush().expect("刷控制 SUBMIT");
        read_reply(stream, direction)
    }

    // ── 时间轴（spec §6: reserve_iso_timeline）──

    #[test]
    fn reserve_iso_timeline() {
        let start = Instant::now();
        let mut timeline = IsoTimeline::new();

        // 连续 3 次预留 10 包（10ms）：必须依次排在 10/20/30ms，不能同时完成。
        let first = timeline.reserve(ENDPOINT_CAPTURE, 10, start);
        let second = timeline.reserve(ENDPOINT_CAPTURE, 10, start);
        let third = timeline.reserve(ENDPOINT_CAPTURE, 10, start);
        assert_eq!(first.duration_since(start), Duration::from_millis(10));
        assert_eq!(second.duration_since(start), Duration::from_millis(20));
        assert_eq!(third.duration_since(start), Duration::from_millis(30));
        assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), Some(third));

        // 不同端点各有独立时间轴（播放/录音不能互相拖累）。
        let playback = timeline.reserve(ENDPOINT_PLAYBACK, 5, start);
        assert_eq!(playback.duration_since(start), Duration::from_millis(5));

        // 单次预留上限 250ms：1000 包不能把时间轴推到 1 秒后。
        let capped = timeline.reserve(ENDPOINT_CAPTURE, 1000, start);
        assert_eq!(capped.duration_since(start), Duration::from_millis(280));

        // 空闲很久后（起点已落在过去）从 now 重新起算，不补「欠账」。
        let later = start + Duration::from_secs(30);
        let after_idle = timeline.reserve(ENDPOINT_CAPTURE, 10, later);
        assert_eq!(after_idle, later + Duration::from_millis(10));

        // 清空后回到初始状态。
        timeline.reset();
        assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), None);
    }

    #[test]
    fn endpoint_normalization() {
        // 规范登记的 0x82 与裸端点号 2 必须指向同一个录音端点。
        assert_eq!(endpoint_number(0x82), ENDPOINT_CAPTURE);
        assert_eq!(endpoint_number(2), ENDPOINT_CAPTURE);
        assert_eq!(endpoint_number(0x01), ENDPOINT_PLAYBACK);
        assert_eq!(endpoint_number(0x00), ENDPOINT_CONTROL);

        let mut submit = SubmitRequest {
            header: BasicHeader {
                command: CMD_SUBMIT,
                sequence: 1,
                devid: 1,
                direction: DIRECTION_IN,
                ep: 0x82,
            },
            body: protocol::SubmitBody::default(),
            out: Vec::new(),
            packets: Vec::new(),
        };
        assert_eq!(effective_direction(&submit), DIRECTION_IN);
        // 只有 ep 方向位、没有 direction 字段时也要认成 IN
        submit.header.direction = DIRECTION_OUT;
        submit.header.ep = 0x82;
        assert_eq!(effective_direction(&submit), DIRECTION_IN);
        submit.header.ep = 0x01;
        assert_eq!(effective_direction(&submit), DIRECTION_OUT);
    }

    // ── 集成测试：DEVLIST / IMPORT ──

    #[test]
    fn integration_devlist() {
        let server = TestServer::start(2);
        let mut stream = server.connect();
        send_op(&mut stream, OP_REQ_DEVLIST);

        let mut head = [0u8; 12];
        stream.read_exact(&mut head).expect("读 DEVLIST 头部");
        assert_eq!(u16::from_be_bytes([head[0], head[1]]), PROTOCOL_VERSION);
        assert_eq!(u16::from_be_bytes([head[2], head[3]]), OP_REP_DEVLIST);
        assert_eq!(be_u32(&head, 4), 0, "DEVLIST status 必须为 0");
        assert_eq!(be_u32(&head, 8), 2, "应有 2 个设备");

        let mut entries = vec![0u8; 2 * protocol::DEVICE_LIST_ENTRY_SIZE];
        stream.read_exact(&mut entries).expect("读 DEVLIST 条目");
        assert_eq!(entries.len(), 648);

        // 第一台：1-1，devnum 1，VID 0xFFFF，PID 0xCA01
        assert_eq!(
            read_fixed_string(&entries[0..256]),
            "/sys/devices/platform/submixr/1-1"
        );
        assert_eq!(read_fixed_string(&entries[256..288]), "1-1");
        assert_eq!(be_u32(&entries, 288), 1); // busnum
        assert_eq!(be_u32(&entries, 292), 1); // devnum
        assert_eq!(be_u32(&entries, 296), SPEED_FULL);
        assert_eq!(u16::from_be_bytes([entries[300], entries[301]]), 0xFFFF);
        assert_eq!(u16::from_be_bytes([entries[302], entries[303]]), 0xCA01);
        assert_eq!(u16::from_be_bytes([entries[304], entries[305]]), 0x0001);
        assert_eq!(entries[309], 1); // bConfigurationValue
        assert_eq!(entries[311], 3); // bNumInterfaces
        assert_eq!(&entries[312..316], &[0x01, 0x01, 0x00, 0x00]);
        assert_eq!(&entries[316..320], &[0x01, 0x02, 0x00, 0x00]);
        assert_eq!(&entries[320..324], &[0x01, 0x02, 0x00, 0x00]);

        // 第二台：1-2，PID 0xCA02
        let second = &entries[protocol::DEVICE_LIST_ENTRY_SIZE..];
        assert_eq!(read_fixed_string(&second[256..288]), "1-2");
        assert_eq!(be_u32(second, 292), 2);
        assert_eq!(u16::from_be_bytes([second[302], second[303]]), 0xCA02);

        // DEVLIST 后服务端应主动关连接（没有多余字节）。
        let mut extra = [0u8; 1];
        match stream.read(&mut extra) {
            Ok(0) => {}
            Ok(count) => panic!("DEVLIST 后不应有多余字节，读到 {count}"),
            Err(error) => panic!("DEVLIST 后应 EOF，实得 {error:?}"),
        }
    }

    #[test]
    fn integration_import() {
        let server = TestServer::start(2);
        let mut stream = server.connect();
        send_op(&mut stream, OP_REQ_IMPORT);
        let mut busid = [0u8; BUSID_SIZE];
        busid[..3].copy_from_slice(b"1-2");
        stream.write_all(&busid).expect("发 busid");
        stream.flush().expect("刷 busid");

        let op = read_op(&mut stream);
        assert_eq!(op.code, OP_REP_IMPORT);
        assert_eq!(op.status, 0);

        let mut info = [0u8; protocol::DEVICE_INFO_SIZE];
        stream.read_exact(&mut info).expect("读设备信息");
        assert_eq!(
            read_fixed_string(&info[0..256]),
            "/sys/devices/platform/submixr/1-2"
        );
        assert_eq!(read_fixed_string(&info[256..288]), "1-2");
        assert_eq!(be_u32(&info, 288), 1);
        assert_eq!(be_u32(&info, 292), 2); // devnum = 线缆序号
        assert_eq!(be_u32(&info, 296), SPEED_FULL);
        assert_eq!(u16::from_be_bytes([info[300], info[301]]), 0xFFFF);
        assert_eq!(u16::from_be_bytes([info[302], info[303]]), 0xCA02);

        // 握手完成后应进入 URB 循环：控制请求能正常往返。
        let reply = control_roundtrip(
            &mut stream,
            1,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00], // GET_DESCRIPTOR(DEVICE, 18)
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(reply.status, STATUS_OK);
        assert_eq!(reply.actual_length, 18);
        assert_eq!(reply.data.len(), 18);
        assert_eq!(reply.data[0], 18, "bLength");
        assert_eq!(reply.data[1], 0x01, "bDescriptorType = DEVICE");
        assert_eq!(&reply.data[8..10], &[0xFF, 0xFF], "idVendor 小端 0xFFFF");
    }

    #[test]
    fn integration_import_unknown_busid() {
        let server = TestServer::start(1);
        let mut stream = server.connect();
        send_op(&mut stream, OP_REQ_IMPORT);
        let mut busid = [0u8; BUSID_SIZE];
        busid[..3].copy_from_slice(b"9-9");
        stream.write_all(&busid).expect("发 busid");
        stream.flush().expect("刷 busid");

        let op = read_op(&mut stream);
        assert_eq!(op.code, OP_REP_IMPORT);
        assert_eq!(op.status, 1, "未知 busid 必须回 status = 1");
        // 失败回包只有 8 字节 OP 头，随后断开。
        let mut extra = [0u8; 1];
        match stream.read(&mut extra) {
            Ok(0) => {}
            Ok(count) => panic!("失败回包不应带设备信息，多读 {count} 字节"),
            Err(error) => panic!("应 EOF，实得 {error:?}"),
        }
    }

    #[test]
    fn integration_double_import_is_rejected() {
        // 同一虚拟线缆被重复 attach 时必须拒绝第二个连接。
        //
        // 为什么重要：每次 attach 都是一条独立 TCP 连接 + 独立 IsoTimeline，
        // 但共享同一个 Device。两路等时流交替写同一条环形缓冲 → 播放断续/
        // 变速、录音串音。真实 USB 设备也不可能被两台主机同时独占。
        let server = TestServer::start(1);

        // 第一个连接：正常 IMPORT 成功并保持打开（进入 URB 循环）
        let mut first = import_device(&server, "1-1");
        // 确认它还活着（能正常做控制传输）
        let alive = control_roundtrip(
            &mut first,
            1,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(alive.status, STATUS_OK, "第一个连接应正常工作");

        // 第二个连接：IMPORT 必须被拒绝（status = 1）
        let mut second = server.connect();
        send_op(&mut second, OP_REQ_IMPORT);
        let mut busid = [0u8; BUSID_SIZE];
        busid[..3].copy_from_slice(b"1-1");
        second.write_all(&busid).expect("发 busid");
        second.flush().expect("刷 busid");

        let op = read_op(&mut second);
        assert_eq!(op.code, OP_REP_IMPORT);
        assert_eq!(op.status, 1, "设备已被占用时第二次 IMPORT 必须被拒绝");
        // 被拒连接只回 8 字节 OP 头，不带设备信息，随后断开
        let mut extra = [0u8; 1];
        match second.read(&mut extra) {
            Ok(0) => {}
            Ok(count) => panic!("拒绝回包不应带设备信息，多读 {count} 字节"),
            Err(_) => {}
        }
        drop(second);

        // 关键：第一个连接的设备租约在第二个连接被拒时**不能被误删**
        let still_alive = control_roundtrip(
            &mut first,
            2,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(still_alive.status, STATUS_OK, "被拒绝的连接不应影响持有者");

        // 第一个连接关闭后，租约释放，此时应能重新 IMPORT
        drop(first);
        // 给服务端一点时间跑完连接清理（Drop 里要先 join 等时线程）
        let mut retry = None;
        for _ in 0..50 {
            thread::sleep(Duration::from_millis(20));
            let mut candidate = server.connect();
            send_op(&mut candidate, OP_REQ_IMPORT);
            let mut raw = [0u8; BUSID_SIZE];
            raw[..3].copy_from_slice(b"1-1");
            candidate.write_all(&raw).expect("发 busid");
            candidate.flush().expect("刷 busid");
            let op = match read_op(&mut candidate) {
                header => header,
            };
            if op.status == 0 {
                retry = Some(candidate);
                break;
            }
        }
        let retry = retry.expect("原连接关闭后应能重新 IMPORT（租约正确释放）");
        // 新连接可用
        let mut retry = retry;
        let mut info = [0u8; protocol::DEVICE_INFO_SIZE];
        retry.read_exact(&mut info).expect("读设备信息");
        let after = control_roundtrip(
            &mut retry,
            3,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(after.status, STATUS_OK, "重新 IMPORT 后应正常工作");
        assert_eq!(after.data.len(), 18);
    }

    #[test]
    fn integration_unsupported_op_disconnects() {
        let server = TestServer::start(1);
        let mut stream = server.connect();
        // 客户端发了一个「回复」操作码，服务端必须拒绝并断开。
        send_op(&mut stream, OP_REP_DEVLIST);
        let mut buffer = [0u8; 8];
        match stream.read(&mut buffer) {
            Ok(0) => {}
            Ok(count) => panic!("不应有回包，读到 {count} 字节"),
            Err(_) => {}
        }
    }

    // ── 集成测试：控制传输 ──

    #[test]
    fn integration_control_transfers() {
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        // 1) GET_DESCRIPTOR(DEVICE)：回 18 字节设备描述符
        let device_descriptor = control_roundtrip(
            &mut stream,
            10,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(device_descriptor.status, STATUS_OK);
        assert_eq!(device_descriptor.actual_length, 18);
        assert_eq!(device_descriptor.data.len(), 18);

        // 2) 回复里的 devid/direction/ep 必须全 0（铁律）
        assert_eq!(device_descriptor.header.command, RET_SUBMIT);
        assert_eq!(device_descriptor.header.sequence, 10);
        assert_eq!(device_descriptor.header.devid, 0, "devid 必须为 0");
        assert_eq!(device_descriptor.header.direction, 0, "direction 必须为 0");
        assert_eq!(device_descriptor.header.ep, 0, "ep 必须为 0");

        // 3) SET_CONFIGURATION(1)：OUT、无数据
        let set_configuration = control_roundtrip(
            &mut stream,
            11,
            [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(set_configuration.status, STATUS_OK);
        assert_eq!(set_configuration.actual_length, 0);

        // 4) GET_CONFIGURATION：回 1 字节 0x01
        let get_configuration = control_roundtrip(
            &mut stream,
            12,
            [0x80, 0x08, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00],
            DIRECTION_IN,
            1,
            &[],
        );
        assert_eq!(get_configuration.status, STATUS_OK);
        assert_eq!(get_configuration.data, vec![1]);

        // 5) 不支持的请求必须 STALL（-32），连接不能断
        let stall = control_roundtrip(
            &mut stream,
            13,
            [0x80, 0x06, 0x00, 0x0F, 0x00, 0x00, 0x12, 0x00], // 不存在的描述符类型
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(stall.status, STATUS_PIPE);
        assert_eq!(stall.actual_length, 0);
        assert!(stall.data.is_empty());

        // 6) STALL 之后连接仍可用
        let after_stall = control_roundtrip(
            &mut stream,
            14,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(after_stall.status, STATUS_OK);
        assert_eq!(after_stall.data.len(), 18);

        // 7) GET_DESCRIPTOR(配置)：第二次读取应由服务端按 wLength 截断
        let truncated = control_roundtrip(
            &mut stream,
            15,
            [0x80, 0x06, 0x00, 0x02, 0x00, 0x00, 0x09, 0x00], // 只要前 9 字节
            DIRECTION_IN,
            9,
            &[],
        );
        assert_eq!(truncated.status, STATUS_OK);
        assert_eq!(truncated.data.len(), 9);
        assert_eq!(truncated.data[1], 0x02, "bDescriptorType = CONFIGURATION");
    }

    // ── 集成测试：等时数据面 ──

    #[test]
    fn integration_playback_and_capture() {
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        // 先激活播放/录音接口：SET_CONFIGURATION(1) + SET_INTERFACE(1,1) + SET_INTERFACE(2,1)
        let setup_configuration = control_roundtrip(
            &mut stream,
            20,
            [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(setup_configuration.status, STATUS_OK);
        for (sequence, interface) in [(21u32, 1u8), (22, 2)] {
            let reply = control_roundtrip(
                &mut stream,
                sequence,
                [0x01, 0x0B, 0x01, 0x00, interface, 0x00, 0x00, 0x00], // SET_INTERFACE alt 1
                DIRECTION_OUT,
                0,
                &[],
            );
            assert_eq!(reply.status, STATUS_OK, "SET_INTERFACE({interface}) 应成功");
        }

        // 播放：1 包 × 192 字节等时 OUT
        stream
            .write_all(&iso_submit(30, ENDPOINT_PLAYBACK, DIRECTION_OUT, 1, 192, 192))
            .expect("发等时 OUT");
        stream.flush().expect("刷等时 OUT");
        let playback = read_reply(&mut stream, DIRECTION_OUT);
        assert_eq!(playback.status, STATUS_OK);
        assert_eq!(playback.actual_length, 192);
        assert_eq!(playback.header.devid, 0);
        assert_eq!(playback.header.direction, 0);
        assert_eq!(playback.header.ep, 0);
        assert_eq!(playback.number_of_packets, 1);
        assert_eq!(playback.packets.len(), 1);
        assert_eq!(playback.packets[0].actual_length, 192);
        assert_eq!(playback.packets[0].status, STATUS_OK);
        assert_eq!(playback.start_frame, 0x40, "start_frame 应原样带回");

        // 录音：1 包 × 192 字节等时 IN。
        //
        // 播放与录音是**两条独立的环形缓冲**（playback_ring / capture_ring）：
        // 刚写进播放的数据不会出现在录音里，所以已激活但没有音源时，
        // 录音必须是数字静音（全 0）且长度不能被缩短
        // （缩短会让主机侧采样率失准，听起来像变速）。
        stream
            .write_all(&iso_submit(31, 0x82, DIRECTION_IN, 1, 192, 0))
            .expect("发等时 IN");
        stream.flush().expect("刷等时 IN");
        let capture = read_reply(&mut stream, DIRECTION_IN);
        assert_eq!(capture.status, STATUS_OK);
        assert_eq!(capture.actual_length, 192, "欠载也要回满长度，不能缩短");
        assert_eq!(capture.data.len(), 192);
        assert!(
            capture.data.iter().all(|byte| *byte == 0),
            "无音源时录音应为数字静音，实得首字节 {:#04X}",
            capture.data[0]
        );
        assert_eq!(capture.packets.len(), 1);
        assert_eq!(capture.packets[0].actual_length, 192);
    }

    #[test]
    fn integration_capture_inactive_is_silence() {
        // 铁律：录音接口未激活（只 SET_CONFIGURATION、没有 SET_INTERFACE alt1）
        // 时必须回数字静音 + 成功，不能报错也不能缩短长度。
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        let setup_configuration = control_roundtrip(
            &mut stream,
            90,
            [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(setup_configuration.status, STATUS_OK);
        // 注意：故意不 SET_INTERFACE，让录音接口保持 alt 0（未激活）

        stream
            .write_all(&iso_submit(91, 0x82, DIRECTION_IN, 2, 192, 0))
            .expect("发等时 IN");
        stream.flush().expect("刷等时 IN");
        let capture = read_reply(&mut stream, DIRECTION_IN);
        assert_eq!(capture.status, STATUS_OK, "未激活录音必须返回成功");
        assert_eq!(capture.actual_length, 384);
        assert_eq!(capture.data.len(), 384);
        assert!(capture.data.iter().all(|byte| *byte == 0), "未激活录音应为数字静音");
        assert_eq!(capture.packets.len(), 2);
        assert!(capture.packets.iter().all(|packet| packet.status == STATUS_OK));
        assert!(capture.packets.iter().all(|packet| packet.actual_length == 192));
    }

    #[test]
    fn integration_iso_pacing_is_per_endpoint() {
        // 关键回归：两个 10ms 的等时 URB 连续入队时，回复必须相隔约 10ms，
        // 而不是同时到（同时到就是录音快 10 倍的 bug）。
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        let setup_configuration = control_roundtrip(
            &mut stream,
            40,
            [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(setup_configuration.status, STATUS_OK);
        let setup_interface = control_roundtrip(
            &mut stream,
            41,
            [0x01, 0x0B, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00], // 录音接口 alt 1
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(setup_interface.status, STATUS_OK);

        // 一次性把两条 URB（各 10 包 = 10ms）压进连接
        let mut batch = Vec::new();
        batch.extend_from_slice(&iso_submit(50, 0x82, DIRECTION_IN, 10, 192, 0));
        batch.extend_from_slice(&iso_submit(51, 0x82, DIRECTION_IN, 10, 192, 0));
        stream.write_all(&batch).expect("发两条等时 URB");
        stream.flush().expect("刷等时 URB");

        let first = read_reply(&mut stream, DIRECTION_IN);
        let first_at = Instant::now();
        assert_eq!(first.header.sequence, 50);
        assert_eq!(first.number_of_packets, 10);
        assert_eq!(first.actual_length, 10 * 192);
        assert_eq!(first.packets.len(), 10);

        let second = read_reply(&mut stream, DIRECTION_IN);
        let second_at = Instant::now();
        assert_eq!(second.header.sequence, 51);
        assert_eq!(second.number_of_packets, 10);

        // 若各自 sleep 10ms，两条回复几乎同时到（间隔 ≈ 0）。
        // 逐端点时间轴保证第二条排在第一条的完成时刻之后。
        let gap = second_at.duration_since(first_at);
        assert!(
            gap >= Duration::from_millis(4),
            "两条等时 URB 的回复间隔应约 10ms，实测 {gap:?}（说明完成时刻没有逐端点累加）"
        );

        // 独立的播放端点不应被录音时间轴拖慢（各有各的轴）。
        stream
            .write_all(&iso_submit(52, ENDPOINT_PLAYBACK, DIRECTION_OUT, 1, 192, 192))
            .expect("发播放 URB");
        stream.flush().expect("刷播放 URB");
        let playback = read_reply(&mut stream, DIRECTION_OUT);
        assert_eq!(playback.header.sequence, 52);
        assert_eq!(playback.status, STATUS_OK);
    }

    #[test]
    fn integration_early_iso_packet_is_tolerated() {
        // 铁律：接口未激活时首包早到，必须「接受并丢弃」，不能拆连接。
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        // 还没 SET_CONFIGURATION / SET_INTERFACE 就发等时 OUT
        stream
            .write_all(&iso_submit(60, ENDPOINT_PLAYBACK, DIRECTION_OUT, 1, 192, 192))
            .expect("发首包");
        stream.flush().expect("刷首包");
        let early = read_reply(&mut stream, DIRECTION_OUT);
        assert_eq!(early.status, STATUS_OK, "首包早到必须成功，不能报错");
        assert_eq!(early.actual_length, 192);
        assert_eq!(early.header.devid, 0);

        // 连接必须还活着：后续控制请求仍能正常往返
        let alive = control_roundtrip(
            &mut stream,
            61,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(alive.status, STATUS_OK);
        assert_eq!(alive.data.len(), 18);
    }

    #[test]
    fn integration_unlink() {
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        let setup_configuration = control_roundtrip(
            &mut stream,
            70,
            [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(setup_configuration.status, STATUS_OK);
        let setup_interface = control_roundtrip(
            &mut stream,
            71,
            [0x01, 0x0B, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00],
            DIRECTION_OUT,
            0,
            &[],
        );
        assert_eq!(setup_interface.status, STATUS_OK);

        // 一条很长的等时 URB（200 包 = 200ms），马上就要取消它
        stream
            .write_all(&iso_submit(80, 0x82, DIRECTION_IN, 200, 192, 0))
            .expect("发长等时 URB");
        // 紧跟一条 UNLINK，目标是上面的 sequence
        let unlink_header = BasicHeader {
            command: CMD_UNLINK,
            sequence: 81,
            devid: 1,
            direction: 0,
            ep: 0,
        };
        let mut unlink = Vec::new();
        unlink.extend_from_slice(&unlink_header.encode());
        unlink.extend_from_slice(&80u32.to_be_bytes());
        unlink.extend_from_slice(&[0u8; 24]);
        stream.write_all(&unlink).expect("发 UNLINK");
        stream.flush().expect("刷 UNLINK");

        // 先到的可能是 UNLINK 回复，也可能是被取消 URB 的 SUBMIT 回复，都收齐。
        let mut unlink_reply = None;
        let mut cancelled_reply = None;
        for _ in 0..2 {
            let reply = read_reply(&mut stream, DIRECTION_IN);
            match reply.header.command {
                RET_UNLINK => unlink_reply = Some(reply),
                RET_SUBMIT => cancelled_reply = Some(reply),
                other => panic!("意外的回复命令 0x{other:08X}"),
            }
        }

        let unlink_reply = unlink_reply.expect("应收到 RET_UNLINK");
        assert_eq!(unlink_reply.header.sequence, 81);
        assert_eq!(unlink_reply.header.devid, 0);
        assert_eq!(unlink_reply.header.direction, 0);
        assert_eq!(unlink_reply.header.ep, 0);
        assert_eq!(unlink_reply.status, STATUS_CONN_RESET, "取消成功回 -104");

        let cancelled_reply = cancelled_reply.expect("被取消的 URB 也要回包");
        assert_eq!(cancelled_reply.header.sequence, 80);
        assert_eq!(cancelled_reply.status, STATUS_CONN_RESET);
        assert_eq!(cancelled_reply.actual_length, 0);
        assert_eq!(cancelled_reply.packets.len(), 200);
        assert!(cancelled_reply.packets.iter().all(|packet| packet.status == STATUS_CONN_RESET));
        assert!(cancelled_reply.packets.iter().all(|packet| packet.actual_length == 0));

        // 取消后连接仍然可用
        let alive = control_roundtrip(
            &mut stream,
            82,
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00],
            DIRECTION_IN,
            18,
            &[],
        );
        assert_eq!(alive.status, STATUS_OK);
    }

    #[test]
    fn integration_unlink_missing_target() {
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        // 取消一个不存在的 sequence：回 status = 0（不是 -104）
        let unlink_header = BasicHeader {
            command: CMD_UNLINK,
            sequence: 2,
            devid: 1,
            direction: 0,
            ep: 0,
        };
        let mut unlink = Vec::new();
        unlink.extend_from_slice(&unlink_header.encode());
        unlink.extend_from_slice(&9999u32.to_be_bytes());
        unlink.extend_from_slice(&[0u8; 24]);
        stream.write_all(&unlink).expect("发 UNLINK");
        stream.flush().expect("刷 UNLINK");

        let reply = read_reply(&mut stream, DIRECTION_IN);
        assert_eq!(reply.header.command, RET_UNLINK);
        assert_eq!(reply.status, STATUS_OK);
    }

    #[test]
    fn integration_unsupported_urb_command_disconnects() {
        let server = TestServer::start(1);
        let mut stream = import_device(&server, "1-1");

        let header = BasicHeader {
            command: 0x0000_00FF, // 未定义命令
            sequence: 1,
            devid: 1,
            direction: 0,
            ep: 0,
        };
        stream.write_all(&header.encode()).expect("发未知命令");
        stream.flush().expect("刷未知命令");

        // 服务端应断开连接（读到 EOF），不发任何回复
        let mut buffer = [0u8; 8];
        match stream.read(&mut buffer) {
            Ok(0) => {}
            Ok(count) => panic!("不应有回包，读到 {count} 字节"),
            Err(_) => {}
        }
    }

    #[test]
    fn device_info_defaults_before_descriptors() {
        // 描述符兜底路径：拿不到设备描述符时仍要给出可用的 DEVLIST 字段。
        let device = Device::new(7, 40).expect("创建设备");
        let info = device_info_from(&device);
        assert_eq!(info.busid, device.bus_id());
        assert_eq!(info.devnum, 7);
        assert_eq!(info.busnum, 1);
        assert_eq!(info.speed, SPEED_FULL);
        assert_eq!(info.num_interfaces, 3);
        assert_eq!(info.configuration_value, 1);
        assert!(info.path.ends_with(&format!("/{}", device.bus_id())));
    }

    #[test]
    fn config_helpers() {
        let config = ServerConfig::new(Vec::new());
        assert_eq!(config.address, default_address());
        assert_eq!(config.max_iso_inflight, DEFAULT_MAX_ISO_INFLIGHT);
        let with_port = config.with_port(0);
        assert_eq!(with_port.address.port(), 0);
        assert_eq!(with_port.address.ip().to_string(), "127.0.0.1");
        assert_eq!(parse_address("127.0.0.1:3240").expect("解析").port(), DEFAULT_PORT);
    }
}
