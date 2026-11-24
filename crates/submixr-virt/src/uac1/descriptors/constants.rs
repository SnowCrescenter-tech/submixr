//! UAC1 描述符常量与设备身份定义。
//!
//! 音频格式常量统一由 crate 根常量 [`crate::SAMPLE_RATE`] 等推导，
//! 实体 ID 与端点地址对应控制请求路由表，禁止随意改动。

/// `bDescriptorType` = DEVICE（设备描述符）。
pub const DESC_DEVICE: u8 = 0x01;
/// `bDescriptorType` = CONFIGURATION（配置描述符）。
pub const DESC_CONFIGURATION: u8 = 0x02;
/// `bDescriptorType` = STRING（字符串描述符）。
pub const DESC_STRING: u8 = 0x03;
/// `bDescriptorType` = INTERFACE（接口描述符）。
pub const DESC_INTERFACE: u8 = 0x04;
/// `bDescriptorType` = ENDPOINT（端点描述符）。
pub const DESC_ENDPOINT: u8 = 0x05;
/// `bDescriptorType` = CS_INTERFACE（类特定接口描述符）。
pub const DESC_CS_INTERFACE: u8 = 0x24;
/// `bDescriptorType` = CS_ENDPOINT（类特定端点描述符）。
pub const DESC_CS_ENDPOINT: u8 = 0x25;

// ============================================================================
// 设备身份常量
// ============================================================================

/// 厂商标识。0xFFFF 是「实验/未分配」段，不占用真实 USB-IF 分配的 VID。
pub const VENDOR_ID: u16 = 0xFFFF;
/// 产品标识基址，实际值为 `0xCA00 + 线缆号`。
///
/// `0xCA` 取 `Virtual Cable` 的谐音，方便在设备管理器里认出来。
pub const PRODUCT_ID_BASE: u16 = 0xCA00;
/// USB 版本号：0x0110 = USB 1.1。
///
/// 用 1.1 而不是 2.0 是刻意的：USB 2.0 设备在高/全速含糊时会要求
/// BOS 描述符与 device_qualifier，而 UAC1 音频在全速下就够用
/// （192 KB/s 仅占 12 Mbps 的约 16%）。少一组描述符 = 少一类枚举失败。
pub const BCD_USB: u16 = 0x0110;
/// 设备版本号。
pub const BCD_DEVICE: u16 = 0x0001;

/// 控制端点 0 的最大包长。全速设备固定 64。
pub const EP0_MAX_PACKET_SIZE: u8 = 64;
/// 配置描述符里的 `bConfigurationValue`。
pub const CONFIGURATION_VALUE: u8 = 1;
/// 接口总数：1 个 AudioControl + 2 个 AudioStreaming。
pub const NUM_INTERFACES: u8 = 3;

/// 采样率 48000 Hz，以 3 字节小端 24-bit 表示（0x00BB80）。
pub const SAMPLE_RATE_48K: u32 = crate::SAMPLE_RATE;
/// 声道数。
pub const CHANNELS: u8 = crate::CHANNELS as u8;
/// 单个样本的位数（16-bit PCM）。
pub const BIT_RESOLUTION: u8 = (crate::BYTES_PER_SAMPLE * 8) as u8;

/// 每个等时包（每毫秒一帧）的字节数。
///
/// ```text
/// 48000 Hz x 2 声道 x 2 字节/样本 / 1000 ms = 192 字节/ms
/// ```
pub const PACKET_SIZE: u16 = crate::BYTES_PER_FRAME as u16;

// ============================================================================
// 实体 ID / 端点地址（控制请求里要按这些 ID 路由，别改）
// ============================================================================

/// 播放路径 Input Terminal 的实体 ID（USB 流入口）。
pub const ENTITY_PLAYBACK_INPUT_TERMINAL: u8 = 1;
/// 播放路径 Feature Unit 的实体 ID（静音/音量）。
pub const ENTITY_PLAYBACK_FEATURE_UNIT: u8 = 2;
/// 播放路径 Output Terminal 的实体 ID（扬声器出口）。
pub const ENTITY_PLAYBACK_OUTPUT_TERMINAL: u8 = 3;
/// 录音路径 Input Terminal 的实体 ID（麦克风入口）。
pub const ENTITY_CAPTURE_INPUT_TERMINAL: u8 = 4;
/// 录音路径 Feature Unit 的实体 ID。
pub const ENTITY_CAPTURE_FEATURE_UNIT: u8 = 5;
/// 录音路径 Output Terminal 的实体 ID（USB 流出口）。
pub const ENTITY_CAPTURE_OUTPUT_TERMINAL: u8 = 6;

/// 播放端点地址：EP1 OUT（主机 -> 设备）。
pub const EP_PLAYBACK_OUT: u8 = 0x01;
/// 录音端点地址：EP2 IN（设备 -> 主机）。
pub const EP_CAPTURE_IN: u8 = 0x82;

/// 接口号：AudioControl。
pub const INTERFACE_AUDIO_CONTROL: u8 = 0;
/// 接口号：AudioStreaming 播放。
pub const INTERFACE_STREAMING_PLAYBACK: u8 = 1;
/// 接口号：AudioStreaming 录音。
pub const INTERFACE_STREAMING_CAPTURE: u8 = 2;

/// 字符串描述符索引：厂商。
pub const STRING_INDEX_MANUFACTURER: u8 = 1;
/// 字符串描述符索引：产品名。
pub const STRING_INDEX_PRODUCT: u8 = 2;
/// 字符串描述符索引：序列号。
pub const STRING_INDEX_SERIAL: u8 = 3;

/// 厂商名字符串。
pub(super) const MANUFACTURER: &str = crate::branding::MANUFACTURER;
