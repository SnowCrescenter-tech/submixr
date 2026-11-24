//! USB 控制请求 Setup 包解析、数据面写入结果与 UAC1 请求常量。

use super::super::descriptors::PACKET_SIZE;
use super::super::Uac1Error;

// ============================================================================
// 标准请求码（USB 2.0 §9.4）
// ============================================================================

/// GET_STATUS：查询端点/接口状态。
pub(super) const REQUEST_GET_STATUS: u8 = 0x00;
/// CLEAR_FEATURE。
pub(super) const REQUEST_CLEAR_FEATURE: u8 = 0x01;
/// SET_FEATURE。
pub(super) const REQUEST_SET_FEATURE: u8 = 0x03;
/// SET_ADDRESS：分配设备地址。
pub(super) const REQUEST_SET_ADDRESS: u8 = 0x05;
/// GET_DESCRIPTOR：取设备/配置/字符串描述符。
pub(super) const REQUEST_GET_DESCRIPTOR: u8 = 0x06;
/// SET_DESCRIPTOR：本设备只读不写，收到时返回 STALL。
pub(super) const REQUEST_SET_DESCRIPTOR: u8 = 0x07;
/// GET_CONFIGURATION：读当前配置值。
pub(super) const REQUEST_GET_CONFIGURATION: u8 = 0x08;
/// SET_CONFIGURATION：选择配置。
pub(super) const REQUEST_SET_CONFIGURATION: u8 = 0x09;
/// GET_INTERFACE：读接口当前 alt setting。
pub(super) const REQUEST_GET_INTERFACE: u8 = 0x0A;
/// SET_INTERFACE：切换接口 alt setting（零带宽 <-> 实际带宽）。
pub(super) const REQUEST_SET_INTERFACE: u8 = 0x0B;
/// SYNCH_FRAME：同步帧号（等时端点用）。
pub(super) const REQUEST_SYNCH_FRAME: u8 = 0x0C;

// ============================================================================
// UAC1 类请求（UAC1 §A.9 / §A.14）
// ============================================================================

/// SET_CUR：写入当前值。
pub(super) const AUDIO_SET_CUR: u8 = 0x01;
/// GET_CUR：读当前值。
pub(super) const AUDIO_GET_CUR: u8 = 0x81;
/// GET_MIN：读最小值。
pub(super) const AUDIO_GET_MIN: u8 = 0x82;
/// GET_MAX：读最大值。
pub(super) const AUDIO_GET_MAX: u8 = 0x83;
/// GET_RES：读步进。
pub(super) const AUDIO_GET_RES: u8 = 0x84;

/// 控制选择子：SAMPLING_FREQ_CONTROL（端点类请求）。
pub(super) const SELECTOR_SAMPLING_FREQ: u8 = 0x01;
/// 控制选择子：MUTE_CONTROL（Feature Unit）。
pub(super) const SELECTOR_MUTE: u8 = 0x01;
/// 控制选择子：VOLUME_CONTROL（Feature Unit）。
pub(super) const SELECTOR_VOLUME: u8 = 0x02;

// ============================================================================
// bmRequestType 位域分解
// ============================================================================

/// bit0..4：接收者 = 接口。
pub(super) const RECIPIENT_INTERFACE: u8 = 0x01;
/// bit0..4：接收者 = 端点。
pub(super) const RECIPIENT_ENDPOINT: u8 = 0x02;

/// bit5..6：请求类型掩码。`0x00` = 标准请求（其余是类/厂商请求）。
const REQUEST_TYPE_MASK: u8 = 0x60;
/// bit5..6：标准请求。
const REQUEST_TYPE_STANDARD: u8 = 0x00;
/// bit7：数据方向。1 = 设备 -> 主机（IN）。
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
/// 默认延迟（毫秒）。与参考规范一致取 250ms。
pub const DEFAULT_LATENCY_MS: u32 = 250;

/// 音量的最小值（1/256 dB 单位）：-60 dB。
pub const VOLUME_MIN_Q8: i16 = -60 * 256;
/// 音量的最大值（1/256 dB 单位）：0 dB（不做正增益）。
pub const VOLUME_MAX_Q8: i16 = 0;
/// 音量的步进（1/256 dB 单位）：1 dB。
pub const VOLUME_STEP_Q8: i16 = 256;

/// 每个等时包的字节数，转成 `usize` 方便切片。
pub(super) const FRAME_BYTES: usize = PACKET_SIZE as usize;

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

    /// 数据方向是否为「设备 -> 主机」（IN）。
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

/// [`super::Device::write_capture_data`] 的写入结果。
///
/// 生产者（降噪/EQ 线程）必须能区分三种语义：
/// `Inactive`（可暂停 DSP 省 CPU）、`Overflow`（主机读取跟不上）、`Written`（正常）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureWriteResult {
    /// 全部写入成功。
    Written(usize),
    /// 录音端点未激活（主机没有在录音），数据不会被写入缓冲。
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
// 控制传输辅助函数
// ============================================================================

/// 成功应答：没有数据阶段，状态 0。
pub(super) fn ok() -> (Vec<u8>, i32) {
    (Vec::new(), 0)
}

/// STALL 应答：EPIPE(-32)。
pub(super) fn stall() -> (Vec<u8>, i32) {
    (Vec::new(), Uac1Error::STALL)
}

/// 把采样率编码成 3 字节小端 24-bit（UAC1 采样率的标准表示）。
pub(super) fn rate_bytes(rate: u32) -> [u8; 3] {
    [
        (rate & 0xFF) as u8,
        ((rate >> 8) & 0xFF) as u8,
        ((rate >> 16) & 0xFF) as u8,
    ]
}
