//! UAC1 描述符逐字节构建辅助函数。
//!
//! 把对称的实体（InputTerminal / FeatureUnit / OutputTerminal）与对称的
//! AudioStreaming 接口组（播放/录音）收敛到统一构造器，避免手工复制字节表。

use super::constants::{
    BCD_DEVICE, BCD_USB, BIT_RESOLUTION, CHANNELS, CONFIGURATION_VALUE, DESC_CONFIGURATION,
    DESC_CS_ENDPOINT, DESC_CS_INTERFACE, DESC_DEVICE, DESC_ENDPOINT, DESC_INTERFACE, DESC_STRING,
    ENTITY_CAPTURE_FEATURE_UNIT, ENTITY_CAPTURE_INPUT_TERMINAL, ENTITY_CAPTURE_OUTPUT_TERMINAL,
    ENTITY_PLAYBACK_FEATURE_UNIT, ENTITY_PLAYBACK_INPUT_TERMINAL, ENTITY_PLAYBACK_OUTPUT_TERMINAL,
    EP0_MAX_PACKET_SIZE, EP_CAPTURE_IN, EP_PLAYBACK_OUT, INTERFACE_AUDIO_CONTROL,
    INTERFACE_STREAMING_CAPTURE, INTERFACE_STREAMING_PLAYBACK, PACKET_SIZE, PRODUCT_ID_BASE,
    SAMPLE_RATE_48K, STRING_INDEX_MANUFACTURER, STRING_INDEX_PRODUCT, STRING_INDEX_SERIAL,
    VENDOR_ID,
};
use super::AudioDirection;

/// USB Streaming 终端类型（UAC1 终端规范 `0x0101`）。
const TERMINAL_TYPE_USB_STREAMING: u16 = 0x0101;
/// 麦克风终端类型（UAC1 终端规范 `0x0201`）。
const TERMINAL_TYPE_MICROPHONE: u16 = 0x0201;
/// 扬声器终端类型（UAC1 终端规范 `0x0301`）。
const TERMINAL_TYPE_SPEAKER: u16 = 0x0301;

/// 播放等时数据端点属性：等时传输、无同步反馈（`0x09`）。
const EP_ATTR_ISO_DATA: u8 = 0x09;
/// 录音等时端点属性：等时传输 + 异步时钟（`0x0D`）。
const EP_ATTR_ISO_ASYNC: u8 = 0x0D;

/// 把 `bytes` 附加到描述符输出缓冲区，并校验首字节 `bLength` 与实际切片长度一致。
fn push_descriptor(out: &mut Vec<u8>, bytes: &[u8]) {
    debug_assert!(
        !bytes.is_empty() && bytes[0] as usize == bytes.len(),
        "descriptor bLength 与实际长度不一致：首字节 {}，长度 {}",
        bytes[0],
        bytes.len()
    );
    out.extend_from_slice(bytes);
}

/// 拼接一个 UTF-16LE 字符串描述符（`bLength` 上限 255 字节，超出时按码元边界截断）。
pub(super) fn string_descriptor(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();

    // 2 字节头部 + 每码元 2 字节，受单字节 bLength 上限约束。
    let max_units = (u8::MAX as usize - 2) / 2;
    let units = &units[..units.len().min(max_units)];

    let length = 2 + units.len() * 2;
    let mut b = Vec::with_capacity(length);
    b.push(length as u8);
    b.push(DESC_STRING);
    for u in units {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// 构建 18 字节设备描述符。
pub(super) fn device_descriptor(cable_number: usize) -> Vec<u8> {
    let pid = PRODUCT_ID_BASE + cable_number as u16;
    let mut b = Vec::with_capacity(18);

    b.push(18); // bLength
    b.push(DESC_DEVICE);
    b.extend_from_slice(&BCD_USB.to_le_bytes());
    b.push(0x00); // bDeviceClass：音频类在接口上声明
    b.push(0x00); // bDeviceSubClass
    b.push(0x00); // bDeviceProtocol
    b.push(EP0_MAX_PACKET_SIZE);
    b.extend_from_slice(&VENDOR_ID.to_le_bytes());
    b.extend_from_slice(&pid.to_le_bytes());
    b.extend_from_slice(&BCD_DEVICE.to_le_bytes());
    b.push(STRING_INDEX_MANUFACTURER);
    b.push(STRING_INDEX_PRODUCT);
    b.push(STRING_INDEX_SERIAL);
    b.push(1); // bNumConfigurations

    debug_assert_eq!(b.len(), 18);
    b
}

/// 写入标准 AudioControl 接口与类特定 AC Header 描述符。
fn push_ac_section_header(out: &mut Vec<u8>, direction: AudioDirection) {
    // 标准 AudioControl 接口描述符（接口 0，无端点）
    push_descriptor(
        out,
        &[
            9,
            DESC_INTERFACE,
            INTERFACE_AUDIO_CONTROL,
            0,    // bAlternateSetting = 0
            0,    // bNumEndpoints = 0
            0x01, // bInterfaceClass = AUDIO
            0x01, // bInterfaceSubClass = AUDIOCONTROL
            0x00, // bInterfaceProtocol
            0,    // iInterface
        ],
    );

    // 每个 AS 接口对应一组终端和功能单元，单向时接口号仍从 1 开始。
    let streams = direction.interface_count() - 1;
    let len = 8 + streams;
    let total = len + streams * (12 + 10 + 9);
    let header = [
        len,
        DESC_CS_INTERFACE,
        0x01,
        0x00,
        0x01,
        total,
        0,
        streams,
        INTERFACE_STREAMING_PLAYBACK,
        INTERFACE_STREAMING_CAPTURE,
    ];
    push_descriptor(out, &header[..usize::from(len)]);
}

/// 写入 Input Terminal 描述符（12 字节）。
fn push_input_terminal(out: &mut Vec<u8>, id: u8, terminal_type: u16) {
    let [tt_lo, tt_hi] = terminal_type.to_le_bytes();
    push_descriptor(
        out,
        &[
            12,
            DESC_CS_INTERFACE,
            0x02, // bDescriptorSubtype = INPUT_TERMINAL
            id,
            tt_lo,
            tt_hi,
            0x00,     // bAssocTerminal = 0
            CHANNELS, // bNrChannels = 2
            0x03,
            0x00, // wChannelConfig = FL | FR
            0x00, // iChannelNames = 0
            0x00, // iTerminal = 0
        ],
    );
}

/// 写入 Feature Unit 描述符（10 字节，支持主声道 MUTE | VOLUME）。
fn push_feature_unit(out: &mut Vec<u8>, unit_id: u8, source_id: u8) {
    push_descriptor(
        out,
        &[
            10,
            DESC_CS_INTERFACE,
            0x06, // bDescriptorSubtype = FEATURE_UNIT
            unit_id,
            source_id,
            0x01, // bControlSize = 1 字节位图
            0x03, // bmaControls[0] = MUTE(bit0) | VOLUME(bit1)
            0x00, // bmaControls[1]
            0x00, // bmaControls[2]
            0x00, // iFeature = 0
        ],
    );
}

/// 写入 Output Terminal 描述符（9 字节）。
fn push_output_terminal(out: &mut Vec<u8>, id: u8, terminal_type: u16, source_id: u8) {
    let [tt_lo, tt_hi] = terminal_type.to_le_bytes();
    push_descriptor(
        out,
        &[
            9,
            DESC_CS_INTERFACE,
            0x03, // bDescriptorSubtype = OUTPUT_TERMINAL
            id,
            tt_lo,
            tt_hi,
            0x00, // bAssocTerminal = 0
            source_id,
            0x00, // iTerminal = 0
        ],
    );
}

/// 写入一条 AudioStreaming 接口的完整描述符组（alt 0/1、AS General、Type I、端点与 CS 端点）。
fn push_as_streaming_group(
    out: &mut Vec<u8>,
    interface: u8,
    terminal_link: u8,
    endpoint: u8,
    ep_attributes: u8,
) {
    // alt 0：零带宽占位设置；alt 1：激活后启用 1 个等时端点
    for (alt, num_ep) in [(0u8, 0u8), (1u8, 1u8)] {
        push_descriptor(
            out,
            &[
                9,
                DESC_INTERFACE,
                interface,
                alt,
                num_ep,
                0x01, // AUDIO
                0x02, // AUDIOSTREAMING
                0x00,
                0,
            ],
        );
    }

    // AS General（7 字节）
    push_descriptor(
        out,
        &[
            7,
            DESC_CS_INTERFACE,
            0x01, // AS_GENERAL
            terminal_link,
            0x01, // bDelay = 1ms
            0x01,
            0x00, // wFormatTag = PCM (0x0001)
        ],
    );

    // Type I 格式（11 字节）：2ch / 16-bit / 48kHz（24-bit 小端 0x00BB80）
    let rate_le = SAMPLE_RATE_48K.to_le_bytes();
    push_descriptor(
        out,
        &[
            11,
            DESC_CS_INTERFACE,
            0x02, // FORMAT_TYPE
            0x01, // FORMAT_TYPE_I
            CHANNELS,
            crate::BYTES_PER_SAMPLE as u8, // bSubframeSize = 2
            BIT_RESOLUTION,
            0x01, // bSamFreqType = 1（单一离散采样率）
            rate_le[0],
            rate_le[1],
            rate_le[2],
        ],
    );

    // 标准等时音频端点（9 字节）
    let [pkt_lo, pkt_hi] = PACKET_SIZE.to_le_bytes();
    push_descriptor(
        out,
        &[
            9,
            DESC_ENDPOINT,
            endpoint,
            ep_attributes,
            pkt_lo,
            pkt_hi,
            1, // bInterval = 1ms
            0, // bRefresh = 0
            0, // bSynchAddress = 0
        ],
    );

    // CS Endpoint（7 字节）：LockDelay 字段保持全 0 以免 Windows 请求锁延迟协商
    push_descriptor(out, &[7, DESC_CS_ENDPOINT, 0x01, 0x00, 0x00, 0x00, 0x00]);
}

/// 按实际发布的方向构建配置描述符集合并回填总长。
pub(super) fn configuration_descriptor(direction: AudioDirection) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::with_capacity(194);

    // 配置描述符头（9 字节），wTotalLength 先占位 0，拼接完成后统一回填
    b.extend_from_slice(&[
        9,
        DESC_CONFIGURATION,
        0x00,
        0x00,
        direction.interface_count(),
        CONFIGURATION_VALUE,
        0x00, // iConfiguration
        0x80, // bmAttributes：总线供电
        50,   // bMaxPower：50 * 2mA = 100mA
    ]);

    push_ac_section_header(&mut b, direction);

    if direction.playback() {
        // 播放路径实体：ID 1 -> 2 -> 3
        push_input_terminal(
            &mut b,
            ENTITY_PLAYBACK_INPUT_TERMINAL,
            TERMINAL_TYPE_USB_STREAMING,
        );
        push_feature_unit(
            &mut b,
            ENTITY_PLAYBACK_FEATURE_UNIT,
            ENTITY_PLAYBACK_INPUT_TERMINAL,
        );
        push_output_terminal(
            &mut b,
            ENTITY_PLAYBACK_OUTPUT_TERMINAL,
            TERMINAL_TYPE_SPEAKER,
            ENTITY_PLAYBACK_FEATURE_UNIT,
        );
    }
    if direction.capture() {
        // 录音路径实体：ID 4 -> 5 -> 6
        push_input_terminal(
            &mut b,
            ENTITY_CAPTURE_INPUT_TERMINAL,
            TERMINAL_TYPE_MICROPHONE,
        );
        push_feature_unit(
            &mut b,
            ENTITY_CAPTURE_FEATURE_UNIT,
            ENTITY_CAPTURE_INPUT_TERMINAL,
        );
        push_output_terminal(
            &mut b,
            ENTITY_CAPTURE_OUTPUT_TERMINAL,
            TERMINAL_TYPE_USB_STREAMING,
            ENTITY_CAPTURE_FEATURE_UNIT,
        );
    }
    if direction.playback() {
        push_as_streaming_group(
            &mut b,
            INTERFACE_STREAMING_PLAYBACK,
            ENTITY_PLAYBACK_INPUT_TERMINAL,
            EP_PLAYBACK_OUT,
            EP_ATTR_ISO_DATA,
        );
    }
    if direction.capture() {
        push_as_streaming_group(
            &mut b,
            direction.capture_interface(),
            ENTITY_CAPTURE_OUTPUT_TERMINAL,
            EP_CAPTURE_IN,
            EP_ATTR_ISO_ASYNC,
        );
    }

    // 回填实际配置描述符总长
    let total = u16::try_from(b.len()).expect("配置描述符超过 65535 字节，wTotalLength 溢出");
    let [total_lo, total_hi] = total.to_le_bytes();
    b[2] = total_lo;
    b[3] = total_hi;

    b
}
