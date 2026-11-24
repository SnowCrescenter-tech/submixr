//! UAC1 设备状态机与控制请求处理。
//!
//! # 职责边界
//!
//! 本模块**只做协议语义**，不碰网络、不碰平台 API。USB/IP 服务端
//! （[`crate::usbip`]）收到 endpoint 0 的 `CMD_SUBMIT` 后：
//!
//! 1. 用 [`SetupPacket::parse`] 把 8 字节 setup 包解析成结构体
//! 2. 调 [`Device::handle_control`]，拿到 `(返回数据, 状态码)`
//! 3. 状态码 `0` 表示成功（按实际长度回 `actual_length`），
//!    负数表示 STALL（[`Uac1Error::STALL`] = -32）
//!
//! # 两条行为铁律（写错会导致 Windows 拆连接 / 设备枚举失败）
//!
//! 1. **播放未激活时：接受并丢弃**
//!    Windows 可能紧挨着 `SET_INTERFACE` 前后就发出第一个等时包。
//!    此时接口状态可能还没切到 alt 1。若这里报错，主机侧会判定端点故障，
//!    进而重置设备 —— 表现为设备在设备管理器里反复掉线。
//!    正确做法：返回**实际长度**（假装写进去了），但不碰环形缓冲。
//!
//! 2. **录音未激活时：填充全 0 + 返回长度**
//!    同理不能报错。全 0 是合法的数字静音 PCM，Windows 会正常播放/采集。
//!
//! # 数据面语义（与 [`crate::usbip`] 的约定）
//!
//! 播放与录音是**两条完全独立的环形缓冲**，绝不共用：
//!
//! ```text
//! 播放：主机等时 OUT(0x01) → write_playback → playback_ring → read_playback_data → 上层混音/输出
//! 录音：上层降噪/麦克风 → write_capture_data → capture_ring → read_capture → 主机等时 IN(0x82)
//! ```
//!
//! 共用一条缓冲会造成「播放的声音从麦克风里出来」（回环串扰），
//! 而且 Submixr 的录音方向要送的是**处理后的麦克风信号**，不是播放回环。
//!
//! | 方法 | 方向 | 返回值的含义 |
//! |---|---|---|
//! | [`Device::write_playback`] | 主机 → 设备 | 「已接受」的字节数。未激活时等于输入长度（丢弃），激活时等于真正写入 `playback_ring` 的字节数 |
//! | [`Device::read_playback_data`] | 设备 → 上层 | 从 `playback_ring` 取出的字节数（上层消费播放数据） |
//! | [`Device::write_capture_data`] | 上层 → 设备 | 写入 `capture_ring` 的字节数（上层生产录音数据） |
//! | [`Device::read_capture`] | 设备 → 主机 | 「已填充」的字节数。未激活时等于 `out.len()`（全 0），激活时也等于 `out.len()`（不足补静音） |
//!
//! 注意 `read_capture` **未激活时返回 `out.len()` 而不是 0** —— 因为缓冲区已经被
//! 我们填成了合法的静音 PCM，调用方直接把整块数据回给主机即可。
//!
//! 这个模块**不知道**上层怎么处理音频：它只提供两个方向的进出水口。
//! 混音/重采样/降噪都在上层完成，通过 `read_playback_data` 取走播放数据、
//! 通过 `write_capture_data` 送入录音数据。

use crate::ring::AudioRing;

use super::descriptors::{
    self, Descriptors, BIT_RESOLUTION, CHANNELS, EP_CAPTURE_IN, EP_PLAYBACK_OUT,
    INTERFACE_AUDIO_CONTROL, INTERFACE_STREAMING_CAPTURE, INTERFACE_STREAMING_PLAYBACK,
    PACKET_SIZE, SAMPLE_RATE_48K,
};
use super::Uac1Error;

// ============================================================================
// 标准请求码（USB 2.0 §9.4）
// ============================================================================

/// GET_STATUS：查询端点/接口状态。
const REQUEST_GET_STATUS: u8 = 0x00;
/// CLEAR_FEATURE。
const REQUEST_CLEAR_FEATURE: u8 = 0x01;
/// SET_FEATURE。
const REQUEST_SET_FEATURE: u8 = 0x03;
/// SET_ADDRESS：分配设备地址。
const REQUEST_SET_ADDRESS: u8 = 0x05;
/// GET_DESCRIPTOR：取设备/配置/字符串描述符。
const REQUEST_GET_DESCRIPTOR: u8 = 0x06;
/// SET_DESCRIPTOR：本设备只读不写，收到时落到 `_ => stall()` 分支。
const REQUEST_SET_DESCRIPTOR: u8 = 0x07;
/// GET_CONFIGURATION：读当前配置值。
const REQUEST_GET_CONFIGURATION: u8 = 0x08;
/// SET_CONFIGURATION：选择配置。
const REQUEST_SET_CONFIGURATION: u8 = 0x09;
/// GET_INTERFACE：读接口当前 alt setting。
const REQUEST_GET_INTERFACE: u8 = 0x0A;
/// SET_INTERFACE：切换接口 alt setting（零带宽 ↔ 实际带宽）。
const REQUEST_SET_INTERFACE: u8 = 0x0B;
/// SYNCH_FRAME：同步帧号（等时端点用）。
const REQUEST_SYNCH_FRAME: u8 = 0x0C;

// ============================================================================
// UAC1 类请求（UAC1 §A.9 / §A.14）
// ============================================================================

/// SET_CUR：写入当前值。
const AUDIO_SET_CUR: u8 = 0x01;
/// GET_CUR：读当前值。
const AUDIO_GET_CUR: u8 = 0x81;
/// GET_MIN：读最小值。
const AUDIO_GET_MIN: u8 = 0x82;
/// GET_MAX：读最大值。
const AUDIO_GET_MAX: u8 = 0x83;
/// GET_RES：读步进。
const AUDIO_GET_RES: u8 = 0x84;

/// 控制选择子：SAMPLING_FREQ_CONTROL（端点类请求）。
const SELECTOR_SAMPLING_FREQ: u8 = 0x01;
/// 控制选择子：MUTE_CONTROL（Feature Unit）。
const SELECTOR_MUTE: u8 = 0x01;
/// 控制选择子：VOLUME_CONTROL（Feature Unit）。
const SELECTOR_VOLUME: u8 = 0x02;

// ============================================================================
// bmRequestType 位域分解
// ============================================================================
//
// 低 5 位（bit0..4）是接收者：0x00 = 设备、0x01 = 接口、0x02 = 端点。
// 标准请求默认发给设备，本模块用 `is_standard()` 统一分流，
// 因此「接收者 = 设备」不需要单独的常量来匹配。

/// bit0..4：接收者 = 接口。
const RECIPIENT_INTERFACE: u8 = 0x01;
/// bit0..4：接收者 = 端点。
const RECIPIENT_ENDPOINT: u8 = 0x02;

/// bit5..6：请求类型掩码。`0x00` = 标准请求（其余是类/厂商请求）。
const REQUEST_TYPE_MASK: u8 = 0x60;
/// bit5..6：标准请求。
const REQUEST_TYPE_STANDARD: u8 = 0x00;
/// bit7：数据方向。1 = 设备 → 主机（IN）。
const REQUEST_DIRECTION_IN: u8 = 0x80;

// ============================================================================
// 设备行为参数
// ============================================================================

/// 环形缓冲的最小延迟（毫秒）。
///
/// 低于 10ms 时 USB 全速一帧（1ms）只有 192 字节，
/// 缓冲深度不足以吸收主机侧的调度抖动，会持续欠载。
pub const MIN_LATENCY_MS: u32 = 10;
/// 环形缓冲的最大延迟（毫秒）。再大就只是徒增不可控的音频延迟。
pub const MAX_LATENCY_MS: u32 = 2_000;
/// 默认延迟（毫秒）。与 `docs/spec_uac1.md` 参考实现一致取 250ms。
pub const DEFAULT_LATENCY_MS: u32 = 250;

/// 音量的最小值（1/256 dB 单位）：-60 dB。
pub const VOLUME_MIN_Q8: i16 = -60 * 256;
/// 音量的最大值（1/256 dB 单位）：0 dB（不做正增益）。
pub const VOLUME_MAX_Q8: i16 = 0;
/// 音量的步进（1/256 dB 单位）：1 dB。
pub const VOLUME_STEP_Q8: i16 = 256;

/// 每个等时包的字节数，转成 `usize` 方便切片。
const FRAME_BYTES: usize = PACKET_SIZE as usize;

// ============================================================================
// SetupPacket
// ============================================================================

/// USB 控制传输的 8 字节 setup 包（小端）。
///
/// ```text
/// 偏移 字段            含义
/// 0    bmRequestType   方向(bit7) | 类型(bit6..5) | 接收者(bit4..0)
/// 1    bRequest        请求码
/// 2-3  wValue          请求参数（随请求而异）
/// 4-5  wIndex          索引（接口号 / 端点地址 / 实体 ID）
/// 6-7  wLength         数据阶段长度
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SetupPacket {
    /// `bmRequestType`：方向 + 类型 + 接收者。
    pub request_type: u8,
    /// `bRequest`：请求码。
    pub request: u8,
    /// `wValue`：请求值。
    pub value: u16,
    /// `wIndex`：索引。
    pub index: u16,
    /// `wLength`：数据阶段长度（0 表示没有数据阶段）。
    pub length: u16,
}

impl SetupPacket {
    /// 从 8 字节原生缓冲区解析。
    ///
    /// 无失败路径：长度由类型保证，`[u8; 8]` 一定够。
    pub fn parse(b: &[u8; 8]) -> Self {
        Self {
            request_type: b[0],
            request: b[1],
            value: u16::from_le_bytes([b[2], b[3]]),
            index: u16::from_le_bytes([b[4], b[5]]),
            length: u16::from_le_bytes([b[6], b[7]]),
        }
    }

    /// 数据方向是否为「设备 → 主机」（IN）。
    pub fn direction_in(&self) -> bool {
        self.request_type & REQUEST_DIRECTION_IN != 0
    }

    /// 是否标准请求（非类/厂商请求）。
    pub fn is_standard(&self) -> bool {
        self.request_type & REQUEST_TYPE_MASK == REQUEST_TYPE_STANDARD
    }

    /// 接收者（设备 / 接口 / 端点 / 其他）。
    pub fn recipient(&self) -> u8 {
        self.request_type & 0x1F
    }

    /// `wValue` 高字节。GET_DESCRIPTOR 里表示描述符类型。
    pub fn value_high(&self) -> u8 {
        (self.value >> 8) as u8
    }

    /// `wValue` 低字节。GET_DESCRIPTOR 里表示描述符索引；
    /// SET_INTERFACE 里表示 alt setting。
    pub fn value_low(&self) -> u8 {
        (self.value & 0x00FF) as u8
    }

    /// `wIndex` 低字节。接口号 / 端点地址。
    pub fn index_low(&self) -> u8 {
        (self.index & 0x00FF) as u8
    }

    /// `wIndex` 高字节。UAC1 里表示实体 ID（Entity ID）。
    pub fn index_high(&self) -> u8 {
        (self.index >> 8) as u8
    }
}

// ============================================================================
// CaptureWriteResult
// ============================================================================

/// [`Device::write_capture_data`] 的写入结果。
///
/// 生产者（降噪/EQ 线程）必须能区分这三种情况，
/// 因为它们的**产品语义完全不同**：
///
/// ```text
/// Inactive  → 用户没在录（没在 Discord 里选这个麦克风）
///             → 可以暂停 DSP 线程省 CPU（降噪占 0.7% 单核）
/// Overflow  → 主机在读，但读得比我们写得慢
///             → 真问题，应告警；持续发生说明缓冲太小或主机卡住
/// Written   → 一切正常
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureWriteResult {
    /// 全部写入成功。
    Written(usize),
    /// 录音端点未激活（主机没有在录音）。
    ///
    /// 此时数据**不会被写入缓冲**（写进去也没人读）。
    /// 生产者据此可以安全地暂停处理，等端点激活后恢复。
    ///
    /// 判定依据是 [`Device::capture_active`]：
    /// `configuration == 1 && alt_setting[2] == 1`。
    Inactive,
    /// 端点已激活，但缓冲空间不足，只写入了一部分。
    Overflow {
        /// 实际写入的字节数（`0` 表示完全没写进去）。
        written: usize,
    },
}

impl CaptureWriteResult {
    /// 实际写入的字节数（`Inactive` 时为 0）。
    pub fn written(&self) -> usize {
        match self {
            Self::Written(n) => *n,
            Self::Overflow { written } => *written,
            Self::Inactive => 0,
        }
    }

    /// 是否完全写入成功。
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Written(_))
    }

    /// 端点是否未激活（生产者据此可暂停）。
    pub fn is_inactive(&self) -> bool {
        matches!(self, Self::Inactive)
    }

    /// 是否发生了溢出（激活了但写不下）。
    pub fn is_overflow(&self) -> bool {
        matches!(self, Self::Overflow { .. })
    }
}

// ============================================================================
// Device
// ============================================================================

/// 一条虚拟线缆对应的 UAC1 设备（也就是一个「虚拟声卡」）。
///
/// # 并发模型
///
/// 本类型全部方法都要求 `&mut self`，自身不含锁，因此**天然 `Send + Sync`**
/// （内部只有 `Vec`/`String`/`AudioRing`）。USB/IP 服务端用
/// `Arc<Mutex<Device>>` 把它在 URB 线程间共享 —— 控制传输必须串行，
/// 等时传输并发，正好由外层 `Mutex` 保证。
#[derive(Debug)]
pub struct Device {
    /// 线缆序号（1..=30），决定 `bus_id`、`idProduct` 与产品名。
    number: usize,
    /// USB/IP 里的总线 ID，形如 `1-3`。
    bus_id: String,
    /// 描述符集合（枚举阶段返回给主机）。
    descriptors: Descriptors,
    /// 播放方向的环形缓冲：应用写入，等时 OUT 端点读取。
    ///
    /// **必须与录音缓冲分开**：USB 音频的播放和录音是两个独立的数据面，
    /// 共用缓冲会导致「播放的声音从麦克风里出来」（回环串扰）。
    playback_ring: AudioRing,
    /// 录音方向的环形缓冲：上层降噪/混音写入，等时 IN 端点读取。
    capture_ring: AudioRing,

    /// 当前配置值：0（未配置）或 1。
    configuration: u8,
    /// 三个接口各自的 alt setting（索引 = 接口号）。
    alt_setting: [u8; 3],
    /// 当前采样率（Hz）。只支持 48000。
    sample_rate: u32,
    /// 静音状态。
    mute: bool,
    /// 音量，单位 1/256 dB，有符号。
    volume_q8: i16,

    /// 录音方向当前正在发送的 192 字节帧（保持帧对齐，详见 `read_capture`）。
    capture_frame: [u8; FRAME_BYTES],
    /// 当前帧已经发出去多少字节（0..FRAME_BYTES）。
    capture_carry: usize,
    /// 是否有一帧尚未发完。
    capture_has_frame: bool,
}

impl Device {
    /// 创建一条虚拟线缆。
    ///
    /// * `number` —— 线缆序号，合法区间 `1..=`[`super::MAX_CABLE_NUMBER`]
    /// * `latency_ms` —— 环形缓冲的深度（毫秒），会被夹到
    ///   [`MIN_LATENCY_MS`]..=[`MAX_LATENCY_MS`]
    ///
    /// 缓冲容量按 `48000 Hz × 2ch × 2byte × latency` 计算，
    /// 即 `192 × latency_ms` 字节。
    pub fn new(number: usize, latency_ms: u32) -> Result<Self, Uac1Error> {
        if number < 1 || number > super::MAX_CABLE_NUMBER {
            return Err(Uac1Error::InvalidCableNumber(number));
        }

        let latency = latency_ms.clamp(MIN_LATENCY_MS, MAX_LATENCY_MS);
        // AudioRing::new 会再把容量向上取整到整毫秒，保证声道不撕裂。
        // 播放/录音各一个独立缓冲，容量相同。
        let capacity_bytes = FRAME_BYTES * latency as usize;

        Ok(Self {
            number,
            bus_id: format!("1-{number}"),
            descriptors: Descriptors::new(number)?,
            playback_ring: AudioRing::new(capacity_bytes),
            capture_ring: AudioRing::new(capacity_bytes),
            configuration: 0,
            alt_setting: [0; 3],
            sample_rate: SAMPLE_RATE_48K,
            mute: false,
            volume_q8: VOLUME_MAX_Q8,
            capture_frame: [0u8; FRAME_BYTES],
            capture_carry: 0,
            capture_has_frame: false,
        })
    }

    /// USB/IP 总线 ID，形如 `1-3`（`busnum-devnum`）。
    ///
    /// 主机 IMPORT 时按这个字符串找设备，必须与 DEVLIST 里给的一致。
    pub fn bus_id(&self) -> &str {
        &self.bus_id
    }

    /// 线缆序号（1 起）。同时也是 USB/IP 里的设备号。
    pub fn number(&self) -> usize {
        self.number
    }

    /// 产品名，形如 `Virtual Cable 01`。Windows 设备管理器里显示这个名字。
    pub fn product(&self) -> &str {
        self.descriptors.product()
    }

    /// 描述符集合。USB/IP 服务端用它填 DEVLIST / IMPORT 回包。
    pub fn descriptors(&self) -> &Descriptors {
        &self.descriptors
    }

    /// 当前配置值（0 或 1）。
    pub fn configuration(&self) -> u8 {
        self.configuration
    }

    /// 指定接口的当前 alt setting。接口号越界返回 `None`。
    pub fn alt_setting(&self, interface: u8) -> Option<u8> {
        self.alt_setting.get(interface as usize).copied()
    }

    /// 当前采样率（Hz）。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 当前静音状态。
    pub fn mute(&self) -> bool {
        self.mute
    }

    /// 当前音量（单位 1/256 dB，有符号）。
    pub fn volume_q8(&self) -> i16 {
        self.volume_q8
    }

    // ------------------------------------------------------------------
    // 激活判定
    // ------------------------------------------------------------------

    /// 播放是否激活：已配置 **且** 接口 1 处于 alt 1。
    pub fn playback_active(&self) -> bool {
        self.configuration == 1 && self.alt_setting[INTERFACE_STREAMING_PLAYBACK as usize] == 1
    }

    /// 录音是否激活：已配置 **且** 接口 2 处于 alt 1。
    pub fn capture_active(&self) -> bool {
        self.configuration == 1 && self.alt_setting[INTERFACE_STREAMING_CAPTURE as usize] == 1
    }

    // ------------------------------------------------------------------
    // 数据面
    // ------------------------------------------------------------------

    /// 写入播放数据（主机 → 设备方向）。
    ///
    /// 返回值语义见模块文档：
    /// * **未激活**：直接返回 `data.len()`，不写缓冲 —— 「接受并丢弃」。
    ///   这是**故意**的：Windows 会在 `SET_INTERFACE` 前后抢跑首个等时包，
    ///   报错会导致主机判定端点故障并重置设备。
    /// * **已激活**：返回真正写进环形缓冲的字节数（缓冲区满时小于输入长度）。
    pub fn write_playback(&mut self, data: &[u8]) -> usize {
        if !self.playback_active() {
            // 铁律 1：接受并丢弃。绝不返回错误。
            return data.len();
        }
        self.playback_ring.write(data)
    }

    /// 上层从播放缓冲取走音频数据（设备 → 上层）。
    ///
    /// 这是播放链路的下游出水口：主机经等时 OUT 端点送进来的 PCM 落在
    /// `playback_ring` 里，由上层混音器/输出线程调用本方法取走。
    ///
    /// 返回实际取出的字节数；缓冲为空时返回 0（**不补静音** ——
    /// 上层是消费者，没有数据就是没有数据，补零反而会掩盖欠载）。
    ///
    /// 与 [`Device::write_playback`] 相对，二者共同构成播放方向的数据通路。
    /// 未激活时缓冲本来就是空的，直接返回 0。
    pub fn read_playback_data(&mut self, out: &mut [u8]) -> usize {
        self.playback_ring.read(out)
    }

    /// 上层向录音缓冲写入音频数据（上层 → 设备）。
    ///
    /// 这是录音链路的进水口：上层把**处理后的麦克风信号**（降噪/EQ 之后）
    /// 写进 `capture_ring`，之后主机通过等时 IN 端点读取。
    ///
    /// # 为什么返回值不是简单的 `usize`
    ///
    /// 生产者（降噪线程）必须能区分两种**语义完全不同**的情况：
    ///
    /// | 情况 | 产品含义 | 生产者应该做什么 |
    /// |---|---|---|
    /// | [`CaptureWriteResult::Inactive`] | 主机根本没在录（用户没在 Discord 里选这个麦克风） | **可以暂停 DSP 省 CPU** |
    /// | [`CaptureWriteResult::Overflow`] | 主机在读，但读得比我们写得慢 | 真问题，需要告警/调参 |
    ///
    /// 旧实现只返回 `usize`：两种情况都表现为"写入 0 字节"，
    /// 生产者**无从区分**，于是会一直空转降噪（实测 0.7% 单核白烧），
    /// 且用户看不到任何反馈。这与 M2 的「亚帧余量静默丢失」是同类缺陷：
    /// 单向的、静默的、纯人不可见的。
    ///
    /// 注意：缓冲满时**仍然丢弃**（不阻塞）—— 音频数据过期即无意义，
    /// 阻塞会拖垮 URB 循环。本方法只是把"丢弃"的原因如实报告。
    pub fn write_capture_data(&mut self, data: &[u8]) -> CaptureWriteResult {
        // 先判激活：未激活时缓冲里的数据永远不会被读走，
        // 这时报告 Inactive 比报告"写满了"有用得多。
        if !self.capture_active() {
            return CaptureWriteResult::Inactive;
        }

        let written = self.capture_ring.write(data);
        if written == data.len() {
            CaptureWriteResult::Written(written)
        } else {
            CaptureWriteResult::Overflow { written }
        }
    }

    /// 播放缓冲里当前积压的字节数。供上层做延迟控制/水位调节。
    pub fn playback_buffered(&self) -> usize {
        self.playback_ring.len()
    }

    /// 录音缓冲里当前积压的字节数。供上层做水位调节。
    pub fn capture_buffered(&self) -> usize {
        self.capture_ring.len()
    }

    /// 读取录音数据（设备 → 主机方向）。
    ///
    /// 数据来自 [`Device::capture_ring`]，由上层通过
    /// [`Device::write_capture_data`] 生产。
    ///
    /// # 帧对齐
    ///
    /// USB 全速等时端点每毫秒一个 192 字节的包。但 USB/IP 的一次 URB
    /// 可能带多个包（例如 10 个包 = 1920 字节），也可能只带一部分。
    /// 这里始终按 **192 字节整数倍** 对齐地从录音缓冲取数：
    /// 缓冲里的数据按 192 字节一帧排队，调用方要多少就给多少，
    /// 不会因为某次 URB 长度变化而让音频「错位」或产生周期性爆音。
    ///
    /// # 欠载
    ///
    /// 缓冲不足一帧时，该帧剩余部分是**数字静音**（全 0）。
    /// 不缩短返回长度、不报错 —— 缩短长度会让主机侧的采样率失准，
    /// 听起来像变速。
    pub fn read_capture(&mut self, out: &mut [u8]) -> usize {
        if !self.capture_active() {
            // 铁律 2：填充数字静音并声称已填满，绝不报错。
            out.fill(0);
            return out.len();
        }

        let mut written = 0usize;
        while written < out.len() {
            // 上一帧发完了，就从环形缓冲取新的一帧。
            if !self.capture_has_frame || self.capture_carry >= FRAME_BYTES {
                let frame = self.fill_capture_frame();
                self.capture_frame = frame;
                self.capture_carry = 0;
                self.capture_has_frame = true;
            }
            let take = (FRAME_BYTES - self.capture_carry).min(out.len() - written);
            let from = self.capture_carry;
            out[written..written + take].copy_from_slice(&self.capture_frame[from..from + take]);
            self.capture_carry += take;
            written += take;
        }
        out.len()
    }

    /// 从录音缓冲取满一帧（不足补静音）。
    fn fill_capture_frame(&mut self) -> [u8; FRAME_BYTES] {
        let mut frame = [0u8; FRAME_BYTES];
        // read_silence 会把可用数据拷进去、剩余字节补 0，返回真实数据字节数
        // （此处不关心返回值 —— 帧长恒定，缺的部分本来就是静音）。
        self.capture_ring.read_silence(&mut frame);
        frame
    }

    // ------------------------------------------------------------------
    // 控制传输
    // ------------------------------------------------------------------

    /// 处理一次控制传输，返回 `(数据阶段数据, 状态码)`。
    ///
    /// * 状态码 `0` 表示成功。数据阶段的数据已按 `wLength` 截断。
    /// * 状态码 [`Uac1Error::STALL`]（-32 / EPIPE）表示 STALL 握手，
    ///   主机侧会中断本次控制传输（这是**正常**的错误应答方式，
    ///   例如 Windows 探测 BOS 描述符时就应该 STALL）。
    ///
    /// `out` 是**主机发来的**数据阶段内容（仅 OUT 方向的请求有意义，
    /// 即 SET_CUR 类请求）；IN 方向的请求会忽略它。
    pub fn handle_control(&mut self, setup: SetupPacket, out: &[u8]) -> (Vec<u8>, i32) {
        // ---- 标准请求：bmRequestType 的 bit5..6 为 0 ----
        if setup.is_standard() {
            return self.handle_standard(setup);
        }

        let recipient = setup.recipient();
        let selector = setup.value_high();

        // ---- UAC1：端点采样率控制 ----
        //
        // 条件：接收者=端点、选择子=SAMPLING_FREQ_CONTROL、
        //       wIndex ∈ {0x01 (播放 OUT), 0x82 (录音 IN)}
        if recipient == RECIPIENT_ENDPOINT
            && selector == SELECTOR_SAMPLING_FREQ
            && (setup.index == EP_PLAYBACK_OUT as u16 || setup.index == EP_CAPTURE_IN as u16)
        {
            return self.handle_sampling_rate(setup, out);
        }

        // ---- UAC1：Feature Unit 静音/音量 ----
        //
        // 条件：接收者=接口、wIndex 低字节=0（AudioControl 接口）、
        //       wIndex 高字节 = 实体 ID ∈ {2 (播放 FU), 5 (录音 FU)}
        if recipient == RECIPIENT_INTERFACE
            && setup.index_low() == INTERFACE_AUDIO_CONTROL
            && (setup.index_high() == descriptors::ENTITY_PLAYBACK_FEATURE_UNIT
                || setup.index_high() == descriptors::ENTITY_CAPTURE_FEATURE_UNIT)
        {
            return self.handle_feature_unit(setup, out);
        }

        // 其余类/厂商请求一律 STALL（Windows 会据此判定「不支持」）。
        stall()
    }

    /// 标准请求分发。
    fn handle_standard(&mut self, setup: SetupPacket) -> (Vec<u8>, i32) {
        match setup.request {
            // ---------------- GET_DESCRIPTOR ----------------
            REQUEST_GET_DESCRIPTOR => {
                let typ = setup.value_high();
                let index = setup.value_low();
                match self.descriptors.get_descriptor(typ, index) {
                    // 按 wLength 截断。Windows 只请求前 8 字节探长度是常规操作。
                    Some(d) => {
                        let n = (setup.length as usize).min(d.len());
                        (d[..n].to_vec(), 0)
                    }
                    // 没有这个描述符：STALL 是正确应答（不是错误）。
                    // 例如全速设备收到 DEVICE_QUALIFIER(0x06)/BOS(0x0F) 的探测。
                    None => stall(),
                }
            }

            // ---------------- SET_ADDRESS ----------------
            // 地址由 USB/IP 层管理，这里只需确认。
            REQUEST_SET_ADDRESS => ok(),

            // ---------------- SET_CONFIGURATION ----------------
            REQUEST_SET_CONFIGURATION => {
                if setup.value > 1 {
                    // 只支持配置 1（和「未配置」0）。
                    return stall();
                }
                self.configuration = setup.value_low();
                // 选择配置会重置所有接口为 alt 0，并清空音频缓冲。
                self.alt_setting = [0; 3];
                self.reset_audio_state();
                ok()
            }

            // ---------------- GET_CONFIGURATION ----------------
            REQUEST_GET_CONFIGURATION => {
                let current = self.configuration;
                self.fill_with(setup, 1, |_, buf| buf[0] = current)
            }

            // ---------------- SET_INTERFACE ----------------
            REQUEST_SET_INTERFACE => {
                let interface = setup.index_low();
                let alt = setup.value_low();

                // 校验四条：配置必须为 1、接口 ≤ 2、alt ≤ 1、接口 0 只能 alt 0。
                if self.configuration != 1 {
                    return stall();
                }
                if setup.value > 1 {
                    return stall();
                }
                if interface > INTERFACE_STREAMING_CAPTURE {
                    return stall();
                }
                if interface == INTERFACE_AUDIO_CONTROL && alt != 0 {
                    // AudioControl 接口没有 alt setting（描述符里只有 alt 0）。
                    return stall();
                }

                self.alt_setting[interface as usize] = alt;
                // 切回零带宽时仅清空对应方向的缓冲，避免开关虚拟麦克风打断多设备播放流。
                if alt == 0 {
                    match interface {
                        INTERFACE_STREAMING_PLAYBACK => self.reset_playback_state(),
                        INTERFACE_STREAMING_CAPTURE => self.reset_capture_state(),
                        _ => {}
                    }
                }
                ok()
            }

            // ---------------- GET_INTERFACE ----------------
            REQUEST_GET_INTERFACE => {
                let interface = setup.index_low();
                let Some(alt) = self.alt_setting(interface) else {
                    return stall();
                };
                self.fill_with(setup, 1, move |_, buf| buf[0] = alt)
            }

            // ---------------- GET_STATUS ----------------
            // 全 0：不自供电、端点未 halt。远端唤醒等特性都未启用。
            REQUEST_GET_STATUS => self.fill_with(setup, 2, |_, buf| buf.fill(0)),

            // ---------------- SYNCH_FRAME ----------------
            // 全速设备 1 帧/ms，帧号稳定给 0 即可。
            // 给 0 比 STALL 好：主机侧同步请求失败会反复重试。
            REQUEST_SYNCH_FRAME => self.fill_with(setup, 2, |_, buf| buf.fill(0)),

            // ---------------- CLEAR_FEATURE / SET_FEATURE ----------------
            // 我们没有任何真正实现的特性（远端唤醒、端点 halt 都由
            // 上层忽略）。直接确认，避免主机因失败反复重试。
            REQUEST_CLEAR_FEATURE | REQUEST_SET_FEATURE => ok(),

            // ---------------- SET_DESCRIPTOR ----------------
            // 本设备没有可写的描述符，明确 STALL。
            REQUEST_SET_DESCRIPTOR => stall(),

            // ---------------- 其余未知标准请求 ----------------
            _ => stall(),
        }
    }

    /// UAC1 端点采样率控制（数据为 3 字节小端 24-bit 整数）。
    fn handle_sampling_rate(&mut self, setup: SetupPacket, out: &[u8]) -> (Vec<u8>, i32) {
        match setup.request {
            AUDIO_SET_CUR => {
                // 必须给满 3 字节，否则无法判断主机意图。
                if out.len() < 3 {
                    return stall();
                }
                let rate =
                    u32::from(out[0]) | (u32::from(out[1]) << 8) | (u32::from(out[2]) << 16);
                if rate != SAMPLE_RATE_48K {
                    // 描述符里只声明了 48000 一个离散采样率，
                    // 其他值必须 STALL —— 否则主机会以为可以跑 44100，
                    // 之后按错误的包长算时隙，结果就是持续爆音。
                    return stall();
                }
                self.sample_rate = SAMPLE_RATE_48K;
                ok()
            }
            AUDIO_GET_CUR => {
                let rate = self.sample_rate;
                self.fill_with(setup, 3, move |_, buf| buf.copy_from_slice(&rate_bytes(rate)))
            }
            // MIN/MAX 都返回 48000：只支持单一采样率。
            AUDIO_GET_MIN | AUDIO_GET_MAX => {
                self.fill_with(setup, 3, |_, buf| buf.copy_from_slice(&rate_bytes(SAMPLE_RATE_48K)))
            }
            // 步进返回 1 Hz（离散单点时无实际意义，但主机可能查询）。
            AUDIO_GET_RES => self.fill_with(setup, 3, |_, buf| buf.copy_from_slice(&rate_bytes(1))),
            _ => stall(),
        }
    }

    /// UAC1 Feature Unit 的静音 / 音量控制。
    fn handle_feature_unit(&mut self, setup: SetupPacket, out: &[u8]) -> (Vec<u8>, i32) {
        match setup.value_high() {
            SELECTOR_MUTE => match setup.request {
                AUDIO_SET_CUR => {
                    // bmMute 是 1 字节布尔（bit0）。
                    if let Some(&v) = out.first() {
                        self.mute = v != 0;
                    }
                    ok()
                }
                AUDIO_GET_CUR => {
                    let mute = self.mute;
                    self.fill_with(setup, 1, move |_, buf| buf[0] = u8::from(mute))
                }
                _ => stall(),
            },

            SELECTOR_VOLUME => match setup.request {
                AUDIO_SET_CUR => {
                    // 2 字节有符号小端，单位 1/256 dB。
                    if out.len() >= 2 {
                        self.volume_q8 = i16::from_le_bytes([out[0], out[1]]);
                    }
                    ok()
                }
                AUDIO_GET_CUR => {
                    let v = self.volume_q8;
                    self.fill_with(setup, 2, move |_, buf| buf.copy_from_slice(&v.to_le_bytes()))
                }
                AUDIO_GET_MIN => self.fill_with(setup, 2, |_, buf| {
                    buf.copy_from_slice(&VOLUME_MIN_Q8.to_le_bytes())
                }),
                AUDIO_GET_MAX => self.fill_with(setup, 2, |_, buf| {
                    buf.copy_from_slice(&VOLUME_MAX_Q8.to_le_bytes())
                }),
                AUDIO_GET_RES => self.fill_with(setup, 2, |_, buf| {
                    buf.copy_from_slice(&VOLUME_STEP_Q8.to_le_bytes())
                }),
                _ => stall(),
            },

            _ => stall(),
        }
    }

    /// 构造按 `wLength` 截断的应答数据，内容由 `write_fn` 填充。
    ///
    /// 统一处理「声明长度 `want`、实际返回取 `min(wLength, want)`」这条规则，
    /// 这是 USB 控制传输的硬性要求：返回超过 `wLength` 会被主机判为 babble，
    /// 少给则会让主机的解析长度错位。
    ///
    /// 闭包拿到的是**完整 `want` 长度**的缓冲区，因此可以直接
    /// `copy_from_slice`；截断发生在之后，闭包不必关心 `wLength`。
    fn fill_with<F>(&mut self, setup: SetupPacket, want: usize, write_fn: F) -> (Vec<u8>, i32)
    where
        F: FnOnce(&mut Self, &mut [u8]),
    {
        let mut buf = vec![0u8; want];
        write_fn(self, &mut buf);
        let n = (setup.length as usize).min(want);
        buf.truncate(n);
        (buf, 0)
    }

    /// 仅清空播放环形缓冲。
    fn reset_playback_state(&mut self) {
        self.playback_ring.reset();
    }

    /// 仅清空录音环形缓冲与帧对齐状态。
    fn reset_capture_state(&mut self) {
        self.capture_ring.reset();
        self.capture_frame = [0u8; FRAME_BYTES];
        self.capture_carry = 0;
        self.capture_has_frame = false;
    }

    /// 清空双向音频数据流状态（仅在整机重新配置时使用）。
    fn reset_audio_state(&mut self) {
        self.reset_playback_state();
        self.reset_capture_state();
    }
}

// ============================================================================
// 辅助函数
// ============================================================================

/// 成功应答：没有数据阶段，状态 0。
fn ok() -> (Vec<u8>, i32) {
    (Vec::new(), 0)
}

/// STALL 应答：EPIPE(-32)。
fn stall() -> (Vec<u8>, i32) {
    (Vec::new(), Uac1Error::STALL)
}

/// 把采样率编码成 3 字节小端 24-bit（UAC1 采样率的标准表示）。
fn rate_bytes(rate: u32) -> [u8; 3] {
    [
        (rate & 0xFF) as u8,
        ((rate >> 8) & 0xFF) as u8,
        ((rate >> 16) & 0xFF) as u8,
    ]
}

/// 常量自检：确保描述符里的位深/声道与 `PACKET_SIZE` 推导一致。
///
/// 放在编译期（`const` 上下文）比运行时断言更早暴露问题。
const _: () = assert!(
    (SAMPLE_RATE_48K as usize / 1000) * (CHANNELS as usize) * (BIT_RESOLUTION as usize / 8)
        == PACKET_SIZE as usize,
    "每毫秒包长必须等于 48000/1000 × 声道数 × 每样本字节数"
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;

    // ------------------------------------------------------------------
    // 测试辅助
    // ------------------------------------------------------------------

    fn dev() -> Device {
        Device::new(1, DEFAULT_LATENCY_MS).expect("设备创建应当成功")
    }

    /// 构造标准请求。
    fn std_req(direction_in: bool, request: u8, value: u16, index: u16, length: u16) -> SetupPacket {
        SetupPacket {
            request_type: if direction_in { 0x80 } else { 0x00 },
            request,
            value,
            index,
            length,
        }
    }

    /// 构造类请求（接收者 + 类型 + 方向）。
    fn class_req(
        recipient: u8,
        direction_in: bool,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
    ) -> SetupPacket {
        SetupPacket {
            request_type: 0x20 | recipient | if direction_in { 0x80 } else { 0 },
            request,
            value,
            index,
            length,
        }
    }

    /// 把设备推进到「播放路径激活」状态。
    fn activate_playback(d: &mut Device) {
        assert_eq!(d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]).1, 0);
        assert_eq!(
            d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 1, 0), &[]).1,
            0
        );
        assert!(d.playback_active());
    }

    /// 把设备推进到「录音路径激活」状态。
    fn activate_capture(d: &mut Device) {
        assert_eq!(d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]).1, 0);
        assert_eq!(
            d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]).1,
            0
        );
        assert!(d.capture_active());
    }

    // ------------------------------------------------------------------
    // SetupPacket
    // ------------------------------------------------------------------

    #[test]
    fn setup_packet_parse() {
        let raw = [0x21, 0x01, 0x00, 0x02, 0x00, 0x00, 0x01, 0x00];
        let p = SetupPacket::parse(&raw);
        assert_eq!(p.request_type, 0x21);
        assert_eq!(p.request, AUDIO_SET_CUR);
        assert_eq!(p.value, 0x0200, "wValue 小端：高字节 = 选择子 2 (VOLUME)");
        assert_eq!(p.index, 0x0000);
        assert_eq!(p.length, 1);

        assert!(p.direction_in() == false, "0x21 的 bit7 = 0，OUT 方向");
        assert!(!p.is_standard(), "0x21 是类请求");
        assert_eq!(p.recipient(), RECIPIENT_INTERFACE);
        assert_eq!(p.value_high(), 0x02);
        assert_eq!(p.value_low(), 0x00);
        assert_eq!(p.index_high(), 0x00);
        assert_eq!(p.index_low(), 0x00);
    }

    #[test]
    fn setup_packet_parse_in_direction() {
        // 0xA1 = IN(0x80) | 类请求(0x20) | 接收者=接口(0x01)
        // wIndex = 0x0500 → 接口 0、实体 5（录音 Feature Unit）
        let p = SetupPacket::parse(&[0xA1, 0x81, 0x00, 0x02, 0x00, 0x05, 0x02, 0x00]);
        assert!(p.direction_in());
        assert!(!p.is_standard());
        assert_eq!(p.recipient(), RECIPIENT_INTERFACE);
        assert_eq!(p.index, 0x0500, "wIndex = 高字节实体 ID | 低字节接口号");
        assert_eq!(p.index_low(), 0, "低字节 = 接口号 0（AudioControl）");
        assert_eq!(p.index_high(), 5, "高字节 = 实体 ID = 录音 Feature Unit");
    }

    // ------------------------------------------------------------------
    // spec §6：control_get_descriptor
    // ------------------------------------------------------------------
    #[test]
    fn control_get_descriptor() {
        let mut d = dev();

        // 设备描述符（wValue 高字节 0x01）
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 18), &[]);
        assert_eq!(status, 0);
        assert_eq!(data.len(), 18);
        assert_eq!(data, d.descriptors().device());

        // 配置描述符（wValue 高字节 0x02）
        let total = d.descriptors().config().len() as u16;
        let (data, status) = d.handle_control(
            std_req(true, REQUEST_GET_DESCRIPTOR, 0x0200, 0, total),
            &[],
        );
        assert_eq!(status, 0);
        assert_eq!(data.len(), total as usize);

        // 字符串描述符 0/1/2/3
        for index in 0u16..=3 {
            let (data, status) = d.handle_control(
                std_req(true, REQUEST_GET_DESCRIPTOR, 0x0300 | index, 0x0409, 255),
                &[],
            );
            assert_eq!(status, 0, "字符串索引 {index} 应当可取");
            assert_eq!(data, d.descriptors().string(index as u8).unwrap());
        }

        // 不存在的描述符 → STALL -32
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0600, 0, 10), &[]);
        assert_eq!(status, -32, "DEVICE_QUALIFIER 应当 STALL（全速设备没有）");
        assert!(data.is_empty());
    }

    #[test]
    fn control_get_descriptor_truncates_to_wlength() {
        let mut d = dev();

        // Windows 常用「先请求前 8 字节」探测设备描述符长度
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 8), &[]);
        assert_eq!(status, 0);
        assert_eq!(data.len(), 8, "必须按 wLength 截断");
        assert_eq!(data[0], 18, "bLength 仍应可读");

        // wLength = 0 是合法探测
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 0), &[]);
        assert_eq!(status, 0);
        assert!(data.is_empty());

        // wLength 大于实际长度：只返回实际长度
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_DESCRIPTOR, 0x0100, 0, 1000), &[]);
        assert_eq!(status, 0);
        assert_eq!(data.len(), 18);
    }

    // ------------------------------------------------------------------
    // spec §6：control_set_configuration
    // ------------------------------------------------------------------
    #[test]
    fn control_set_configuration() {
        let mut d = dev();
        assert_eq!(d.configuration(), 0, "上电默认未配置");

        // 先激活两个接口，验证 SET_CONFIGURATION 会把 alt 全部归零
        activate_playback(&mut d);
        assert_eq!(d.alt_setting(1), Some(1));

        let (data, status) = d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
        assert_eq!(status, 0);
        assert!(data.is_empty());
        assert_eq!(d.configuration(), 1);
        assert_eq!(d.alt_setting(0), Some(0));
        assert_eq!(d.alt_setting(1), Some(0), "选择配置必须重置所有接口 alt");
        assert_eq!(d.alt_setting(2), Some(0));
        assert!(!d.playback_active());
        assert!(!d.capture_active());

        // GET_CONFIGURATION 读回
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_CONFIGURATION, 0, 0, 1), &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![1]);

        // 非法配置值 → STALL
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 2, 0, 0), &[]);
        assert_eq!(status, -32);

        // 配置 0（取消配置）合法
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 0, 0, 0), &[]);
        assert_eq!(status, 0);
        assert_eq!(d.configuration(), 0);
    }

    // ------------------------------------------------------------------
    // spec §6：control_set_interface
    // ------------------------------------------------------------------
    #[test]
    fn control_set_interface() {
        let mut d = dev();

        // 未配置时切接口必须 STALL
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 1, 0), &[]);
        assert_eq!(status, -32, "配置为 0 时不允许 SET_INTERFACE");

        // 正常流程
        d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);

        // 接口 1 / 2 的 alt 1 合法
        for iface in [1u16, 2] {
            let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, iface, 0), &[]);
            assert_eq!(status, 0, "接口 {iface} alt 1 应当接受");
            assert_eq!(d.alt_setting(iface as u8), Some(1));
        }
        assert!(d.playback_active());
        assert!(d.capture_active());

        // 接口 0 只能 alt 0
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 0, 0), &[]);
        assert_eq!(status, -32, "AudioControl 接口只有 alt 0");
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 0, 0), &[]);
        assert_eq!(status, 0, "接口 0 alt 0 合法");
        assert_eq!(d.alt_setting(0), Some(0));

        // 接口号越界（≤ 2 才合法）
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 3, 0), &[]);
        assert_eq!(status, -32, "接口号 3 不存在");

        // alt 越界（≤ 1 才合法）
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 2, 1, 0), &[]);
        assert_eq!(status, -32, "alt 2 不存在");

        // GET_INTERFACE 往返
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 1, 0), &[]);
        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_INTERFACE, 0, 1, 1), &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![1]);

        // 不存在的接口 GET_INTERFACE
        let (_, status) = d.handle_control(std_req(true, REQUEST_GET_INTERFACE, 0, 5, 1), &[]);
        assert_eq!(status, -32);
    }

    #[test]
    fn set_interface_alt0_resets_ring() {
        let mut d = dev();
        activate_playback(&mut d);
        assert_eq!(d.write_playback(&[7u8; FRAME_BYTES]), FRAME_BYTES);
        assert_eq!(d.playback_ring.len(), FRAME_BYTES);

        // 回到 alt 0 应清空缓冲
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 1, 0), &[]);
        assert_eq!(status, 0);
        assert_eq!(d.playback_ring.len(), 0, "切回零带宽时必须清空缓冲");
        assert!(!d.playback_active());
    }

    // ------------------------------------------------------------------
    // spec §6：control_sampling_rate
    // ------------------------------------------------------------------
    #[test]
    fn control_sampling_rate() {
        let mut d = dev();

        // SET_CUR 48000（3 字节小端 24-bit）→ 成功
        let rate = [0x80u8, 0xBB, 0x00];
        let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x01, 3);
        let (data, status) = d.handle_control(p, &rate);
        assert_eq!(status, 0, "48000 必须接受");
        assert!(data.is_empty());

        // GET_CUR 读回 48000
        let p = class_req(RECIPIENT_ENDPOINT, true, AUDIO_GET_CUR, 0x0100, 0x01, 3);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![0x80, 0xBB, 0x00], "必须回 3 字节小端 24-bit");
        assert_eq!(bytes_to_rate(&data), 48_000);

        // SET_CUR 44100 → STALL
        let rate = [0x44u8, 0xAC, 0x00];
        let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x01, 3);
        let (_, status) = d.handle_control(p, &rate);
        assert_eq!(status, -32, "44100 必须 STALL（描述符只声明 48000）");
        // 采样率未被污染
        assert_eq!(d.sample_rate(), 48_000);

        // 录音端点 0x82 同样支持
        let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x82, 3);
        let (_, status) = d.handle_control(p, &[0x80, 0xBB, 0x00]);
        assert_eq!(status, 0);

        // GET_MIN / GET_MAX 都是 48000
        for req in [AUDIO_GET_MIN, AUDIO_GET_MAX] {
            let p = class_req(RECIPIENT_ENDPOINT, true, req, 0x0100, 0x01, 3);
            let (data, status) = d.handle_control(p, &[]);
            assert_eq!(status, 0);
            assert_eq!(bytes_to_rate(&data), 48_000);
        }

        // GET_RES 返回 1
        let p = class_req(RECIPIENT_ENDPOINT, true, AUDIO_GET_RES, 0x0100, 0x01, 3);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(bytes_to_rate(&data), 1);

        // 数据不足 3 字节 → STALL
        let p = class_req(RECIPIENT_ENDPOINT, false, AUDIO_SET_CUR, 0x0100, 0x01, 2);
        let (_, status) = d.handle_control(p, &[0x80, 0xBB]);
        assert_eq!(status, -32);

        // 未知端点地址 → STALL（不落到采样率分支）
        let p = class_req(RECIPIENT_ENDPOINT, true, AUDIO_GET_CUR, 0x0100, 0x05, 3);
        let (_, status) = d.handle_control(p, &[]);
        assert_eq!(status, -32);
    }

    // ------------------------------------------------------------------
    // spec §6：control_mute_volume
    // ------------------------------------------------------------------
    #[test]
    fn control_mute_volume() {
        let mut d = dev();

        // ---- MUTE 往返 ----
        assert!(!d.mute(), "默认不静音");
        // 播放 Feature Unit（实体 2）：wIndex = 0x0200（高字节=实体 ID，低字节=接口 0）
        let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0100, 0x0200, 1);
        let (_, status) = d.handle_control(p, &[1]);
        assert_eq!(status, 0);
        assert!(d.mute(), "SET_CUR 1 后应为静音");

        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0100, 0x0200, 1);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![1]);

        // 取消静音
        let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0100, 0x0200, 1);
        d.handle_control(p, &[0]);
        assert!(!d.mute());

        // 录音 Feature Unit（实体 5）：wIndex = 0x0500，也接受同一控制
        let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0100, 0x0500, 1);
        let (_, status) = d.handle_control(p, &[1]);
        assert_eq!(status, 0);
        assert!(d.mute());

        // ---- VOLUME 往返 ----
        // -12 dB = -12 × 256 = -3072 = 0xF400（16-bit 补码）。
        // 小端存储 → 低字节 0x00 在前、高字节 0xF4 在后，即 [0x00, 0xF4]。
        let p = class_req(RECIPIENT_INTERFACE, false, AUDIO_SET_CUR, 0x0200, 0x0200, 2);
        let (_, status) = d.handle_control(p, &[0x00, 0xF4]);
        assert_eq!(status, 0);
        assert_eq!(d.volume_q8(), -12 * 256);

        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0200, 0x0200, 2);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![0x00, 0xF4], "必须回有符号小端 2 字节");
        assert_eq!(i16::from_le_bytes([data[0], data[1]]), -3072);

        // GET_MIN = -60 dB
        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_MIN, 0x0200, 0x0200, 2);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(i16::from_le_bytes([data[0], data[1]]), -60 * 256);

        // GET_MAX = 0 dB
        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_MAX, 0x0200, 0x0200, 2);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(i16::from_le_bytes([data[0], data[1]]), 0);

        // GET_RES = 1 dB = 256
        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_RES, 0x0200, 0x0200, 2);
        let (data, status) = d.handle_control(p, &[]);
        assert_eq!(status, 0);
        assert_eq!(i16::from_le_bytes([data[0], data[1]]), 256);

        // 未知实体 ID → STALL
        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0100, 0x0900, 1);
        let (_, status) = d.handle_control(p, &[]);
        assert_eq!(status, -32, "实体 9 不存在");

        // 未知选择子 → STALL
        let p = class_req(RECIPIENT_INTERFACE, true, AUDIO_GET_CUR, 0x0700, 0x0200, 1);
        let (_, status) = d.handle_control(p, &[]);
        assert_eq!(status, -32);
    }

    // ------------------------------------------------------------------
    // spec §6：playback_inactive_discard（铁律 1）
    // ------------------------------------------------------------------
    #[test]
    fn playback_inactive_discard() {
        let mut d = dev();

        // 完全未配置时写入：必须「接受」，不报错
        let data = vec![0xAAu8; FRAME_BYTES];
        let accepted = d.write_playback(&data);
        assert_eq!(
            accepted,
            data.len(),
            "未激活时必须返回实际长度（接受并丢弃），不能返回 0 或报错"
        );
        assert_eq!(d.playback_ring.len(), 0, "丢弃即不写进缓冲");

        // 已配置但接口还是 alt 0（正是 Windows 抢跑首包的窗口期）
        d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
        assert!(!d.playback_active());
        assert_eq!(d.write_playback(&data), data.len());
        assert_eq!(d.playback_ring.len(), 0);

        // 切回 alt 0 期间同样接受并丢弃
        activate_playback(&mut d);
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 1, 0), &[]);
        assert_eq!(d.write_playback(&data), data.len());
        assert_eq!(d.playback_ring.len(), 0);

        // 激活后才会真正写进缓冲
        activate_playback(&mut d);
        assert_eq!(d.write_playback(&data), FRAME_BYTES);
        assert_eq!(d.playback_ring.len(), FRAME_BYTES);
    }

    #[test]
    fn playback_active_writes_ring() {
        let mut d = dev();
        activate_playback(&mut d);

        // 三个整帧
        let total = FRAME_BYTES * 3;
        assert_eq!(d.write_playback(&vec![1u8; total]), total);
        assert_eq!(d.playback_ring.len(), total);

        // 写满后多出的部分被丢弃（不阻塞、不报错）
        let cap = d.playback_ring.capacity();
        let extra = vec![2u8; cap];
        let written = d.write_playback(&extra);
        assert_eq!(written, cap - total, "只写入剩余空间");
        assert_eq!(d.playback_ring.len(), cap);
    }

    // ------------------------------------------------------------------
    // spec §6：capture_inactive_silence（铁律 2）
    // ------------------------------------------------------------------
    #[test]
    fn capture_inactive_silence() {
        let mut d = dev();

        // 完全未配置：读出必须全 0，且返回长度
        let mut out = vec![0xAAu8; FRAME_BYTES];
        let got = d.read_capture(&mut out);
        assert_eq!(got, out.len(), "未激活时必须返回已填充的长度");
        assert!(out.iter().all(|&b| b == 0), "未激活时必须填充数字静音");

        // 已配置但录音接口还是 alt 0
        d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
        let mut out = vec![0x55u8; FRAME_BYTES];
        assert_eq!(d.read_capture(&mut out), out.len());
        assert!(out.iter().all(|&b| b == 0));

        // 播放已激活但录音未激活：仍然静音
        activate_playback(&mut d);
        let mut out = vec![0x55u8; FRAME_BYTES];
        assert_eq!(d.read_capture(&mut out), out.len());
        assert!(out.iter().all(|&b| b == 0));

        // 任意长度都成立
        let mut out = vec![0x11u8; 7];
        assert_eq!(d.read_capture(&mut out), 7);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn capture_active_reads_ring_data() {
        let mut d = dev();
        activate_capture(&mut d);

        // 录音缓冲由上层（降噪/混音）填数据，本模块只负责读出。
        let payload: Vec<u8> = (0..FRAME_BYTES * 2).map(|i| (i % 251) as u8).collect();
        assert_eq!(
            d.write_capture_data(&payload),
            CaptureWriteResult::Written(payload.len())
        );

        let mut out = vec![0u8; FRAME_BYTES * 2];
        assert_eq!(d.read_capture(&mut out), out.len());
        assert_eq!(out, payload, "录音应当读出录音缓冲里的数据");
    }

    #[test]
    fn playback_and_capture_rings_are_isolated() {
        let mut d = dev();
        activate_playback(&mut d);
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]);
        assert!(d.playback_active() && d.capture_active());

        // 播放方向写入的数据绝不能跑到录音方向去（否则会「播放的声音从麦克风出来」）
        let playback_payload = vec![0xA5u8; FRAME_BYTES * 2];
        assert_eq!(d.write_playback(&playback_payload), playback_payload.len());

        let mut captured = vec![0xFFu8; FRAME_BYTES * 2];
        assert_eq!(d.read_capture(&mut captured), captured.len());
        assert!(
            captured.iter().all(|&b| b == 0),
            "播放写入的数据不能串到录音方向"
        );

        // 反之亦然：录音缓冲里的数据不影响播放缓冲水位
        d.capture_ring.reset();
        d.write_capture_data(&[0x5Au8; FRAME_BYTES]);
        assert_eq!(
            d.playback_buffered(),
            FRAME_BYTES * 2,
            "播放缓冲水位不受录音影响"
        );
        assert_eq!(d.capture_buffered(), FRAME_BYTES);
    }

    /// 播放数据通路：主机写入 → 上层取走。
    #[test]
    fn playback_data_path_upstream_reads_what_host_wrote() {
        let mut d = dev();
        activate_playback(&mut d);

        let payload: Vec<u8> = (0..FRAME_BYTES * 3).map(|i| (i % 173) as u8).collect();
        assert_eq!(d.write_playback(&payload), payload.len());
        assert_eq!(d.playback_buffered(), payload.len());

        let mut out = vec![0u8; payload.len()];
        assert_eq!(d.read_playback_data(&mut out), payload.len());
        assert_eq!(out, payload, "上层应取到主机写入的原始 PCM");
        assert_eq!(d.playback_buffered(), 0);

        // 空缓冲读取出 0，且不阻塞、不补静音
        assert_eq!(d.read_playback_data(&mut out), 0);
    }

    /// 录音数据通路：上层写入 → 主机读出。
    #[test]
    fn capture_data_path_host_reads_what_upstream_wrote() {
        let mut d = dev();
        activate_capture(&mut d);

        let payload: Vec<u8> = (0..FRAME_BYTES * 2).map(|i| (i % 199) as u8).collect();
        assert_eq!(
            d.write_capture_data(&payload),
            CaptureWriteResult::Written(payload.len())
        );
        assert_eq!(d.capture_buffered(), payload.len());

        let mut out = vec![0u8; payload.len()];
        assert_eq!(d.read_capture(&mut out), payload.len());
        assert_eq!(out, payload, "主机应读到上层写入的麦克风 PCM");
        assert_eq!(d.capture_buffered(), 0);
    }

    /// 录音缓冲满时丢弃新数据而不是阻塞。
    #[test]
    fn write_capture_data_discards_when_full() {
        let mut d = dev();
        activate_capture(&mut d);

        let cap = d.capture_ring.capacity();
        assert_eq!(
            d.write_capture_data(&vec![1u8; cap]),
            CaptureWriteResult::Written(cap)
        );
        // 满了之后再写：接受 0 字节，不 panic、不阻塞
        assert_eq!(
            d.write_capture_data(&[2u8; FRAME_BYTES]),
            CaptureWriteResult::Overflow { written: 0 }
        );
        assert_eq!(d.capture_buffered(), cap);
    }

    // ------------------------------------------------------------------
    // CaptureWriteResult：区分「未打开」与「暂时满」
    //
    // 这是 M5 发现的真实隐患：旧实现两者都返回 0，生产者无从区分，
    // 于是当用户没在 Discord 里选虚拟麦克风时，降噪线程会永远空转
    // （0.7% 单核白烧）且没有任何反馈。
    // ------------------------------------------------------------------

    #[test]
    fn write_capture_inactive_when_not_activated() {
        let mut d = dev();
        // 全新设备：configuration=0，录音接口未激活
        assert!(!d.capture_active());

        let result = d.write_capture_data(&[0u8; FRAME_BYTES]);
        assert_eq!(
            result,
            CaptureWriteResult::Inactive,
            "端点未激活时必须报告 Inactive，而不是静默返回 0"
        );
        assert!(result.is_inactive());
        assert!(!result.is_overflow(), "Inactive 与 Overflow 语义不同");
        assert_eq!(result.written(), 0);
        assert_eq!(d.capture_buffered(), 0, "未激活时不应往缓冲里写");
    }

    #[test]
    fn write_capture_inactive_when_configured_but_alt0() {
        let mut d = dev();
        // 只 SET_CONFIGURATION，录音接口仍在 alt 0
        d.handle_control(std_req(false, REQUEST_SET_CONFIGURATION, 1, 0, 0), &[]);
        assert!(!d.capture_active());

        assert_eq!(
            d.write_capture_data(&[0u8; FRAME_BYTES]),
            CaptureWriteResult::Inactive,
            "配置了但 alt=0（主机还没开流）也应是 Inactive"
        );
    }

    #[test]
    fn write_capture_overflow_is_distinct_from_inactive() {
        let mut d = dev();
        activate_capture(&mut d);

        let cap = d.capture_ring.capacity();
        // 先灌满
        assert!(d.write_capture_data(&vec![0u8; cap]).is_ok());

        // 再写：激活了但满 → Overflow（不是 Inactive）
        let result = d.write_capture_data(&[0u8; FRAME_BYTES]);
        assert_eq!(result, CaptureWriteResult::Overflow { written: 0 });
        assert!(result.is_overflow());
        assert!(
            !result.is_inactive(),
            "Overflow 与 Inactive 必须能区分开（产品语义完全不同）"
        );
    }

    #[test]
    fn write_capture_partial_overflow_reports_written_count() {
        let mut d = dev();
        activate_capture(&mut d);

        let cap = d.capture_ring.capacity();
        // 灌到只剩 FRAME_BYTES/2 的空间
        let fill = cap - FRAME_BYTES / 2;
        assert!(d.write_capture_data(&vec![0u8; fill]).is_ok());

        // 写一整帧：只能写进去一半
        let result = d.write_capture_data(&[0u8; FRAME_BYTES]);
        assert!(
            result.is_overflow(),
            "部分写入也应报告 Overflow，实际 {result:?}"
        );
        assert_eq!(
            result.written(),
            FRAME_BYTES / 2,
            "应报告实际写入的字节数"
        );
    }

    #[test]
    fn write_capture_becomes_ok_after_deactivating_and_reactivating() {
        let mut d = dev();
        activate_capture(&mut d);

        let cap = d.capture_ring.capacity();
        assert!(d.write_capture_data(&vec![0u8; cap]).is_ok());
        assert!(d.write_capture_data(&[0u8; 16]).is_overflow());

        // 关掉录音接口 → 应立即变回 Inactive
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 2, 0), &[]);
        assert_eq!(d.write_capture_data(&[0u8; 16]), CaptureWriteResult::Inactive);

        // 重新激活 → 缓冲已在切 alt0 时清空，应该又能写
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]);
        assert_eq!(
            d.write_capture_data(&[0u8; 16]),
            CaptureWriteResult::Written(16)
        );
    }

    #[test]
    fn capture_write_result_helpers() {
        assert_eq!(CaptureWriteResult::Written(192).written(), 192);
        assert!(CaptureWriteResult::Written(192).is_ok());
        assert!(!CaptureWriteResult::Written(192).is_inactive());

        assert_eq!(CaptureWriteResult::Overflow { written: 64 }.written(), 64);
        assert!(!CaptureWriteResult::Overflow { written: 64 }.is_ok());
        assert!(CaptureWriteResult::Overflow { written: 64 }.is_overflow());

        assert_eq!(CaptureWriteResult::Inactive.written(), 0);
        assert!(CaptureWriteResult::Inactive.is_inactive());
        assert!(!CaptureWriteResult::Inactive.is_ok());
    }

    #[test]
    fn capture_underrun_is_digital_silence() {
        let mut d = dev();
        activate_capture(&mut d);

        // 缓冲是空的：整帧必须全是 0，但长度不变
        let mut out = vec![0xAAu8; FRAME_BYTES];
        assert_eq!(d.read_capture(&mut out), FRAME_BYTES);
        assert!(out.iter().all(|&b| b == 0));

        // 半帧数据 + 半帧静音
        d.write_capture_data(&[0x7Fu8; FRAME_BYTES / 2]);
        let mut out = vec![0xAAu8; FRAME_BYTES];
        assert_eq!(d.read_capture(&mut out), FRAME_BYTES);
        assert!(out[..FRAME_BYTES / 2].iter().all(|&b| b == 0x7F));
        assert!(out[FRAME_BYTES / 2..].iter().all(|&b| b == 0), "不足部分补 0");
    }

    #[test]
    fn capture_keeps_frame_alignment_across_urbs() {
        let mut d = dev();
        activate_capture(&mut d);

        // 写入 1.5 帧数据
        let payload = vec![0x42u8; FRAME_BYTES + FRAME_BYTES / 2];
        d.write_capture_data(&payload);

        // 第一次只要 100 字节（不足一帧），应拿到帧的前 100 字节
        let mut first = vec![0u8; 100];
        d.read_capture(&mut first);
        assert!(first.iter().all(|&b| b == 0x42));

        // 再要 92 字节，应当仍是同一帧的剩余部分（不是重新取帧）
        let mut second = vec![0u8; FRAME_BYTES - 100];
        d.read_capture(&mut second);
        assert!(second.iter().all(|&b| b == 0x42));

        // 再要 92 字节，进入下一帧（剩余 96 字节真实数据 + 静音）
        let mut third = vec![0u8; FRAME_BYTES];
        d.read_capture(&mut third);
        assert!(third[..FRAME_BYTES / 2].iter().all(|&b| b == 0x42));
        assert!(third[FRAME_BYTES / 2..].iter().all(|&b| b == 0));
    }

    #[test]
    fn capture_deactivates_cleanly() {
        let mut d = dev();
        activate_capture(&mut d);
        d.write_capture_data(&[0x33u8; FRAME_BYTES]);

        // 关掉录音接口：之后再读必须是静音
        d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 2, 0), &[]);
        assert!(!d.capture_active());
        let mut out = vec![0xFFu8; FRAME_BYTES];
        assert_eq!(d.read_capture(&mut out), FRAME_BYTES);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn capture_set_interface_zero_preserves_playback_ring() {
        let mut d = dev();
        activate_playback(&mut d);
        assert_eq!(d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 1, 2, 0), &[]).1, 0);

        let payload = [0x5Au8; FRAME_BYTES * 2];
        assert_eq!(d.write_playback(&payload), payload.len());
        assert_eq!(d.playback_buffered(), payload.len());

        // 关闭虚拟麦克风（接口 2 切到 alt 0）绝不能清空播放方向缓冲
        assert_eq!(d.handle_control(std_req(false, REQUEST_SET_INTERFACE, 0, 2, 0), &[]).1, 0);
        assert!(!d.capture_active());
        assert!(d.playback_active());
        assert_eq!(d.playback_buffered(), payload.len());
    }

    // ------------------------------------------------------------------
    // 其余标准请求
    // ------------------------------------------------------------------
    #[test]
    fn control_set_address_and_get_status() {
        let mut d = dev();

        let (data, status) = d.handle_control(std_req(false, REQUEST_SET_ADDRESS, 3, 0, 0), &[]);
        assert_eq!(status, 0, "SET_ADDRESS 必须成功");
        assert!(data.is_empty());

        let (data, status) = d.handle_control(std_req(true, REQUEST_GET_STATUS, 0, 0, 2), &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![0, 0]);

        let (data, status) = d.handle_control(std_req(true, REQUEST_SYNCH_FRAME, 0, 0x81, 2), &[]);
        assert_eq!(status, 0);
        assert_eq!(data, vec![0, 0], "SYNCH_FRAME 稳定返回 0");

        // CLEAR_FEATURE / SET_FEATURE 直接确认
        for req in [REQUEST_CLEAR_FEATURE, REQUEST_SET_FEATURE] {
            let (_, status) = d.handle_control(std_req(false, req, 0, 0x81, 0), &[]);
            assert_eq!(status, 0);
        }

        // 未实现的标准请求 → STALL
        let (_, status) = d.handle_control(std_req(false, REQUEST_SET_DESCRIPTOR, 0x0100, 0, 0), &[]);
        assert_eq!(status, -32);
        let (_, status) = d.handle_control(std_req(true, 0xFF, 0, 0, 0), &[]);
        assert_eq!(status, -32);
    }

    // ------------------------------------------------------------------
    // 设备元信息
    // ------------------------------------------------------------------
    #[test]
    fn device_metadata() {
        let d = Device::new(3, DEFAULT_LATENCY_MS).unwrap();
        assert_eq!(d.number(), 3);
        assert_eq!(d.bus_id(), "1-3");
        assert_eq!(d.product(), crate::branding::product_name(3));
        assert!(
            d.product().starts_with(crate::branding::DEVICE_PREFIX),
            "产品名必须带统一前缀（设备过滤依赖它）：{}",
            d.product()
        );
        assert_eq!(d.descriptors().product_id(), 0xCA00 + 3);
        assert_eq!(d.sample_rate(), SAMPLE_RATE);
        assert_eq!(d.configuration(), 0);
        assert_eq!(d.alt_setting(0), Some(0));
        assert_eq!(d.alt_setting(3), None, "接口 3 不存在");
        assert!(!d.playback_active());
        assert!(!d.capture_active());
    }

    #[test]
    fn device_number_and_latency_validated() {
        assert!(Device::new(0, DEFAULT_LATENCY_MS).is_err(), "线缆号 0 非法");
        assert!(
            Device::new(super::super::MAX_CABLE_NUMBER + 1, DEFAULT_LATENCY_MS).is_err(),
            "线缆号越界"
        );
        assert!(Device::new(1, DEFAULT_LATENCY_MS).is_ok());

        // 延迟会被夹到合法区间，不应 panic
        let low = Device::new(1, 0).unwrap();
        assert_eq!(
            low.playback_ring.capacity(),
            FRAME_BYTES * MIN_LATENCY_MS as usize
        );
        assert_eq!(low.capture_ring.capacity(), low.playback_ring.capacity());
        let high = Device::new(1, 999_999).unwrap();
        assert_eq!(
            high.playback_ring.capacity(),
            FRAME_BYTES * MAX_LATENCY_MS as usize
        );
        assert_eq!(high.capture_ring.capacity(), high.playback_ring.capacity());
    }

    #[test]
    fn device_is_send() {
        // 编译期断言：usbip 服务端要用 Arc<Mutex<Device>> 跨线程共享。
        fn assert_send<T: Send>() {}
        assert_send::<Device>();
        assert_send::<Descriptors>();
        assert_send::<SetupPacket>();
    }

    /// 3 字节小端 24-bit → u32。
    fn bytes_to_rate(b: &[u8]) -> u32 {
        u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16)
    }
}
