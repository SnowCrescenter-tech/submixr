//! USB Audio Class 1.0 描述符构造。
//!
//! # 为什么这个文件必须逐字节正确
//!
//! Windows 的 `usbaudio.sys` / `USBAUDIO2.sys` 在枚举阶段会严格校验描述符集合：
//! 类型、长度、实体 ID 引用关系、`wTotalLength` 与实际长度的一致性，
//! 任何一处不符都会导致设备在「未知设备」状态下枚举失败。
//! 因此本文件里的每个字节都来自 [`docs/spec_uac1.md`](../../../../docs/spec_uac1.md)
//! §1–§3 的实测结果（对应 Virtual Cables 0.5.13 的 `internal/uac1/descriptors.go`），
//! **不要凭 UAC1 规范「推算」字段** —— 规范允许的写法有很多种，
//! 只有这一种被 Windows 实测接受。
//!
//! # 拓扑
//!
//! ```text
//! 播放：USB 等时流(EP 0x01 OUT) → InputTerminal(1) → FeatureUnit(2) → OutputTerminal(3) → 扬声器
//! 录音：麦克风 → InputTerminal(4) → FeatureUnit(5) → OutputTerminal(6) → USB 等时流(EP 0x82 IN)
//! ```
//!
//! 一个 AudioControl 接口（0）承载全部 6 个实体，两个 AudioStreaming 接口
//! （1 = 播放、2 = 录音）各自有 alt 0（零带宽）与 alt 1（实际流）。

use super::Uac1Error;

// ============================================================================
// 描述符类型码（USB 2.0 §9.5 / UAC1 §A）
// ============================================================================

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
/// BOS 描述符与 device_qualifier，而 UAC1 音频在**全速**下就够用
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
pub const SAMPLE_RATE_48K: u32 = 48_000;
/// 声道数。
pub const CHANNELS: u8 = 2;
/// 单个样本的位数（16-bit PCM）。
pub const BIT_RESOLUTION: u8 = 16;

/// 每个等时包（每毫秒一帧）的字节数。
///
/// ```text
/// 48000 Hz × 2 声道 × 2 字节/样本 ÷ 1000 ms = 192 字节/ms
/// ```
pub const PACKET_SIZE: u16 = 192;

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

/// 播放端点地址：EP1 OUT（主机 → 设备）。
pub const EP_PLAYBACK_OUT: u8 = 0x01;
/// 录音端点地址：EP2 IN（设备 → 主机）。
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
const MANUFACTURER: &str = crate::branding::MANUFACTURER;

/// 把 `length` 与 `bytes` 一起补齐成「长度前缀 + 校验」的小工具。
///
/// 用 `debug_assert` 而不是运行时错误：这是构建期内部的编码错误，
/// 出问题时应该在测试里炸掉，而不是让线上设备静默枚举失败。
fn push_descriptor(out: &mut Vec<u8>, bytes: &[u8]) {
    debug_assert!(
        !bytes.is_empty() && bytes[0] as usize == bytes.len(),
        "descriptor bLength 与实际长度不一致：首字节 {}，长度 {}",
        bytes[0],
        bytes.len()
    );
    out.extend_from_slice(bytes);
}

/// 拼接一个字符串描述符。
///
/// # 格式
///
/// ```text
/// [u8 bLength] [0x03 bDescriptorType] [UTF-16LE 每字符 2 字节]…
/// ```
///
/// `bLength = 2 + 字符数 × 2`。USB 规定 `bLength` 是单字节，
/// 所以最长只能到 126 个 UTF-16 码元（255 字节）；超出就截断 ——
/// 序列号太长会让 Windows 侧显示被裁，但不影响枚举。
fn string_descriptor(s: &str) -> Vec<u8> {
    // 先把字符按 UTF-16 展开。用 `encode_utf16` 而不是从 `char` 强转，
    // 保证 BMP 外的字符（例如 emoji）也能正确编码成代理对。
    let units: Vec<u16> = s.encode_utf16().collect();

    // 2 字节头部 + 每字符 2 字节。上限见 USB 2.0 §9.6.1：bLength 为 u8。
    let mut units = &units[..];
    let max_units = (u8::MAX as usize - 2) / 2;
    if units.len() > max_units {
        units = &units[..max_units];
    }

    let length = 2 + units.len() * 2;
    let mut b = Vec::with_capacity(length);
    b.push(length as u8); // 0: bLength
    b.push(DESC_STRING); // 1: bDescriptorType = STRING
    for u in units {
        // 2: UTF-16LE 码元（小端：低字节在前）
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// 一组完整的 UAC1 设备描述符。
///
/// 一条虚拟线缆对应一个 `Descriptors` 实例，彼此只差 `idProduct`、
/// 产品名与序列号（其余字节完全相同）。
#[derive(Debug, Clone)]
pub struct Descriptors {
    /// 线缆序号（1 起）。决定 `idProduct` 与字符串内容。
    cable_number: usize,
    /// 产品名，形如 `Virtual Cable 01`。
    product: String,
    /// 序列号，形如 `SUBMIXR-001`。
    serial: String,

    /// 设备描述符（固定 18 字节）。
    device: Vec<u8>,
    /// 配置描述符集合（含接口/端点/类特定描述符，`wTotalLength` 已回填）。
    config: Vec<u8>,

    /// 字符串描述符表：[0] = LANGID，[1] = 厂商，[2] = 产品，[3] = 序列号。
    strings: [Vec<u8>; 4],
}

impl Descriptors {
    /// 按线缆序号构造全套描述符。
    ///
    /// 线缆号合法区间是 `1..=`[`super::MAX_CABLE_NUMBER`]；它同时决定：
    /// * `idProduct = 0xCA00 + n`（DEVLIST 里的 `idProduct` 也要一致）
    /// * 产品名 —— 由 [`crate::branding::product_name`] 生成（统一前缀，供设备过滤）
    /// * 序列号 —— 由 [`crate::branding::serial_number`] 生成
    pub fn new(cable_number: usize) -> Result<Self, Uac1Error> {
        if cable_number < 1 || cable_number > super::MAX_CABLE_NUMBER {
            return Err(Uac1Error::InvalidCableNumber(cable_number));
        }

        // 命名统一走 branding 模块 —— 改品牌名只需改一处，不会漏改测试与 UI。
        let product = crate::branding::product_name(cable_number);
        let serial = crate::branding::serial_number(cable_number);

        let device = device_descriptor(cable_number);
        let config = configuration_descriptor();

        let strings = [
            // 索引 0 是「语言 ID 数组」，不是普通字符串：
            // 04 03 09 04 = bLength 4, STRING, LANGID[0] = 0x0409 (en-US)
            vec![4, DESC_STRING, 0x09, 0x04],
            string_descriptor(MANUFACTURER),
            string_descriptor(&product),
            string_descriptor(&serial),
        ];

        let d = Self {
            cable_number,
            product,
            serial,
            device,
            config,
            strings,
        };
        d.validate()?;
        Ok(d)
    }

    /// 线缆序号。
    pub fn cable_number(&self) -> usize {
        self.cable_number
    }

    /// 产品名（同时用作产品字符串描述符的内容）。
    pub fn product(&self) -> &str {
        &self.product
    }

    /// 序列号。
    pub fn serial(&self) -> &str {
        &self.serial
    }

    /// 设备描述符（18 字节）。
    pub fn device(&self) -> &[u8] {
        &self.device
    }

    /// 配置描述符集合（含 `wTotalLength` 回填后的完整字节流）。
    pub fn config(&self) -> &[u8] {
        &self.config
    }

    /// 取第 `index` 个字符串描述符（0..=3）。
    pub fn string(&self, index: u8) -> Option<&[u8]> {
        self.strings.get(index as usize).map(|v| v.as_slice())
    }

    /// 按描述符类型与索引取描述符。
    ///
    /// `typ` 对应 GET_DESCRIPTOR 的 `wValue` 高字节：
    /// * `0x01` DEVICE，只接受 `index == 0`
    /// * `0x02` CONFIGURATION，只接受 `index == 0`
    /// * `0x03` STRING，接受 0..=3
    ///
    /// 其他类型（含 Windows 会探测的 `0x06` DEVICE_QUALIFIER、
    /// `0x0F` BOS）一律返回 `None`，由调用方回 STALL ——
    /// 全速 USB 1.1 设备本就不该有 BOS/qualifier，返回 STALL 是**正确**行为，
    /// Windows 收到 STALL 就知道「这台设备没有这个描述符」并继续枚举。
    pub fn get_descriptor(&self, typ: u8, index: u8) -> Option<&[u8]> {
        match typ {
            DESC_DEVICE if index == 0 => Some(&self.device),
            DESC_CONFIGURATION if index == 0 => Some(&self.config),
            DESC_STRING => self.string(index),
            _ => None,
        }
    }

    /// 设备描述符里的 `idProduct`。
    pub fn product_id(&self) -> u16 {
        PRODUCT_ID_BASE + self.cable_number as u16
    }

    /// 校验描述符集合的自洽性。
    ///
    /// 这是枚举前最后一道防线。检查项：
    /// 1. 设备描述符恰好 18 字节，`bLength == 18`，类型正确
    /// 2. 配置描述符 `bLength == 9`，类型正确
    /// 3. `wTotalLength` 与 `config.len()` 完全一致（**最高频事故点**）
    /// 4. 从头遍历每个描述符：`bLength >= 2` 且不越界
    pub fn validate(&self) -> Result<(), Uac1Error> {
        // --- 设备描述符 ---
        if self.device.len() != 18 {
            return Err(Uac1Error::InvalidDeviceDescriptor);
        }
        if self.device[0] != 18 || self.device[1] != DESC_DEVICE {
            return Err(Uac1Error::InvalidDeviceDescriptor);
        }

        // --- 配置描述符头 ---
        if self.config.len() < 9 {
            return Err(Uac1Error::InvalidConfiguration);
        }
        if self.config[0] != 9 || self.config[1] != DESC_CONFIGURATION {
            return Err(Uac1Error::InvalidConfiguration);
        }

        // --- wTotalLength 回填正确性 ---
        let total = u16::from_le_bytes([self.config[2], self.config[3]]) as usize;
        if total != self.config.len() {
            return Err(Uac1Error::TotalLengthMismatch {
                declared: total,
                actual: self.config.len(),
            });
        }

        // --- 逐描述符遍历，确保不会越界 ---
        let mut pos = 0usize;
        while pos < self.config.len() {
            let length = self.config[pos] as usize;
            // bLength 至少 2（长度 + 类型），且不能走出缓冲区
            if length < 2 {
                return Err(Uac1Error::BadDescriptorAt(pos));
            }
            if pos + length > self.config.len() {
                return Err(Uac1Error::BadDescriptorAt(pos));
            }
            pos += length;
        }
        // 上面的循环若在非边界处结束会提前 return，这里再确认一次恰好对齐
        if pos != self.config.len() {
            return Err(Uac1Error::BadDescriptorAt(pos));
        }

        Ok(())
    }
}

// ============================================================================
// 设备描述符
// ============================================================================

/// 构建设备描述符（18 字节，多字节字段全小端）。
///
/// ```text
/// 偏移  值        含义
/// 0     18        bLength            = 18 字节
/// 1     0x01      bDescriptorType    = DEVICE
/// 2-3   0x0110    bcdUSB             = USB 1.1
/// 4     0x00      bDeviceClass       = 0（在接口描述符里定义）
/// 5     0x00      bDeviceSubClass    = 0
/// 6     0x00      bDeviceProtocol    = 0
/// 7     64        bMaxPacketSize0    = 控制端点包长
/// 8-9   0xFFFF    idVendor
/// 10-11 0xCA00+n  idProduct
/// 12-13 0x0001    bcdDevice
/// 14    1         iManufacturer      = 字符串索引 1
/// 15    2         iProduct           = 字符串索引 2
/// 16    3         iSerialNumber      = 字符串索引 3
/// 17    1         bNumConfigurations = 1
/// ```
fn device_descriptor(cable_number: usize) -> Vec<u8> {
    let pid = PRODUCT_ID_BASE + cable_number as u16;
    let mut b = Vec::with_capacity(18);

    b.push(18); // 0  bLength
    b.push(DESC_DEVICE); // 1  bDescriptorType
    b.extend_from_slice(&BCD_USB.to_le_bytes()); // 2-3   bcdUSB
    b.push(0x00); // 4  bDeviceClass：音频类在接口上声明
    b.push(0x00); // 5  bDeviceSubClass
    b.push(0x00); // 6  bDeviceProtocol
    b.push(EP0_MAX_PACKET_SIZE); // 7  bMaxPacketSize0
    b.extend_from_slice(&VENDOR_ID.to_le_bytes()); // 8-9   idVendor
    b.extend_from_slice(&pid.to_le_bytes()); // 10-11 idProduct
    b.extend_from_slice(&BCD_DEVICE.to_le_bytes()); // 12-13 bcdDevice
    b.push(STRING_INDEX_MANUFACTURER); // 14 iManufacturer
    b.push(STRING_INDEX_PRODUCT); // 15 iProduct
    b.push(STRING_INDEX_SERIAL); // 16 iSerialNumber
    b.push(1); // 17 bNumConfigurations

    debug_assert_eq!(b.len(), 18);
    b
}

// ============================================================================
// 配置描述符
// ============================================================================

/// 构建完整配置描述符集合。
///
/// 总长 **194 字节**，共 21 个描述符，布局见 `docs/spec_uac1.md` §2.1：
///
/// | # | 段 | 长度 | 内容 |
/// |---|---|---|---|
/// | 1 | 配置头 | 9 | `wTotalLength` 最后回填 = 194 |
/// | 2 | AudioControl 接口 | 9 | bInterfaceNumber=0 |
/// | 3 | AC Header | 10 | 声明两个 AS 接口（1、2），`wTotalLength=0x48` |
/// | 4-6 | 播放三实体 | 12+10+9 | ID 1 / 2 / 3 |
/// | 7-9 | 录音三实体 | 12+10+9 | ID 4 / 5 / 6 |
/// | 10-11 | AS1 alt0 / alt1 | 9+9 | 播放，EP 0x01 |
/// | 12-15 | AS1 类特定 | 7+11+9+7 | General / Type I / EP / CS EP |
/// | 16-17 | AS2 alt0 / alt1 | 9+9 | 录音，EP 0x82 |
/// | 18-21 | AS2 类特定 | 7+11+9+7 | 同上 |
///
/// 合计 9+9+10+(12+10+9)+(12+10+9)+(9+9+7+11+9+7)+(9+9+7+11+9+7) = 194。
/// **绝不手写 194 这个常量**：长度一律由实际拼接结果回填，
/// 再由 [`Descriptors::validate`] 与 `config_total_length` 测试独立验证。
fn configuration_descriptor() -> Vec<u8> {
    let mut b: Vec<u8> = Vec::with_capacity(192);

    // ---------------- 配置描述符头（9 字节）----------------
    // wTotalLength 先填 0，全部拼接完再回填。
    b.extend_from_slice(&[
        9,                     // 0 bLength
        DESC_CONFIGURATION,    // 1 bDescriptorType = CONFIGURATION
        0x00,                  // 2 wTotalLength 低字节（回填）
        0x00,                  // 3 wTotalLength 高字节（回填）
        NUM_INTERFACES,        // 4 bNumInterfaces = 3
        CONFIGURATION_VALUE,   // 5 bConfigurationValue = 1
        0x00,                  // 6 iConfiguration：无配置字符串
        0x80,                  // 7 bmAttributes：bit7 保留位必须为 1，这里只置位它 = 总线供电
        50,                    // 8 bMaxPower：50 × 2mA = 100mA
    ]);

    // ---------------- AudioControl 接口（接口 0）----------------
    push_descriptor(
        &mut b,
        &[
            9,          // bLength
            DESC_INTERFACE, // bDescriptorType = INTERFACE
            0,          // bInterfaceNumber = 0
            0,          // bAlternateSetting = 0（AC 接口没有 alt）
            0,          // bNumEndpoints = 0（控制接口不带端点）
            0x01,       // bInterfaceClass = AUDIO
            0x01,       // bInterfaceSubClass = AUDIOCONTROL
            0x00,       // bInterfaceProtocol = 0（未定义）
            0,          // iInterface = 0
        ],
    );

    // ---------------- AC Header（类特定，10 字节）----------------
    //
    // 0A 24 01 00 01 48 00 02 01 02
    //        │     │  │  │  │  └ baInterfaceNr[1] = 2（录音 AS 接口）
    //        │     │  │  │  └ baInterfaceNr[0] = 1（播放 AS 接口）
    //        │     │  │  └ bInCollection = 2（本 AC 接口带的 AS 接口数量）
    //        │     │  └ wTotalLength = 0x0048（本 AC 接口所有类特定描述符总长，
    //        │     │                     从本 Header 起算到最后一个实体；
    //        │     │                     0x48 = 72，**不含**接口描述符本身）
    //        │     └ bcdADC = 0x0100（UAC 1.0）
    //        └ bDescriptorSubtype = HEADER(1)
    push_descriptor(
        &mut b,
        &[
            10,                 // bLength
            DESC_CS_INTERFACE,  // bDescriptorType = CS_INTERFACE
            0x01,               // bDescriptorSubtype = HEADER
            0x00, 0x01,         // bcdADC = 1.00（小端）
            72, 0,              // wTotalLength = 72
            0x02,               // bInCollection = 2
            1,                  // baInterfaceNr[0] = 1（播放 AS）
            2,                  // baInterfaceNr[1] = 2（录音 AS）
        ],
    );

    // ---------------- 播放路径实体：ID 1 / 2 / 3 ----------------
    //
    // 方向：USB 等时流 → InputTerminal(1) → FeatureUnit(2) → OutputTerminal(3) → 扬声器
    //
    // a. Input Terminal（12 字节）：
    //    0C 24 02 01 01 01 00 02 03 00 00 00
    //           │  │  │  │  │  │  │  └ iChannelNames = 0
    //           │  │  │  │  │  │  └ bNrChannels = 2（立体声）
    //           │  │  │  │  │  └ bAssocTerminal = 0（无关联）
    //           │  │  │  │  └ bTerminalID = 1
    //           │  │  │  └ wTerminalType = 0x0101（USB Streaming）
    //           │  │  └ bTerminalID = 1
    //           │  └ bDescriptorSubtype = INPUT_TERMINAL(2)
    //           └ CS_INTERFACE
    push_descriptor(
        &mut b,
        &[
            12,                 // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x02,               // bDescriptorSubtype = INPUT_TERMINAL
            ENTITY_PLAYBACK_INPUT_TERMINAL, // bTerminalID = 1
            0x01, 0x01,         // wTerminalType = 0x0101 USB Streaming（小端）
            0x00,               // bAssocTerminal = 0
            CHANNELS,           // bNrChannels = 2
            0x03, 0x00,         // wChannelConfig = 0x0003 → FL|FR（左右声道）
            0x00,               // iChannelNames = 0
            0x00,               // iTerminal = 0
        ],
    );

    // b. Feature Unit（10 字节）：
    //    0A 24 06 02 01 01 03 00 00 00
    //           │  │  │  │  │  └ bmaControls[0] = 0x03 → 主声道支持 MUTE|VOLUME
    //           │  │  │  │  └ bNrInPins = 1（单输入）
    //           │  │  │  └ bSourceID = 1（来自 InputTerminal 1）
    //           │  │  └ bUnitID = 2
    //           │  └ bDescriptorSubtype = FEATURE_UNIT(6)
    //           └ CS_INTERFACE
    push_descriptor(
        &mut b,
        &[
            10,                 // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x06,               // bDescriptorSubtype = FEATURE_UNIT
            ENTITY_PLAYBACK_FEATURE_UNIT, // bUnitID = 2
            ENTITY_PLAYBACK_INPUT_TERMINAL, // bSourceID = 1
            0x01,               // bControlSize = 1 字节位图
            0x03,               // bmaControls[0] = MUTE(bit0) | VOLUME(bit1)
            0x00,               // bmaControls[1]：声道 0 无独立控制
            0x00,               // bmaControls[2]：声道 1 无独立控制
            0x00,               // iFeature = 0
        ],
    );

    // c. Output Terminal（9 字节）：
    //    09 24 03 03 01 03 00 02 00
    //           │  │  │  │  │  │  └ iTerminal = 0
    //           │  │  │  │  │  └ bSourceID = 2（来自 FeatureUnit 2）
    //           │  │  │  │  └ bAssocTerminal = 0
    //           │  │  │  └ wTerminalType = 0x0301（Speaker）
    //           │  │  └ bTerminalID = 3
    //           │  └ bDescriptorSubtype = OUTPUT_TERMINAL(3)
    //           └ CS_INTERFACE
    push_descriptor(
        &mut b,
        &[
            9,                  // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x03,               // bDescriptorSubtype = OUTPUT_TERMINAL
            ENTITY_PLAYBACK_OUTPUT_TERMINAL, // bTerminalID = 3
            0x01, 0x03,         // wTerminalType = 0x0301 Speaker（小端）
            0x00,               // bAssocTerminal = 0
            ENTITY_PLAYBACK_FEATURE_UNIT, // bSourceID = 2
            0x00,               // iTerminal = 0
        ],
    );

    // ---------------- 录音路径实体：ID 4 / 5 / 6 ----------------
    //
    // 方向：麦克风 → InputTerminal(4) → FeatureUnit(5) → OutputTerminal(6) → USB 等时流
    //
    // a. Input Terminal（12 字节）：
    //    0C 24 02 04 01 02 00 02 03 00 00 00
    //              └ wTerminalType = 0x0201（Microphone）
    push_descriptor(
        &mut b,
        &[
            12,                 // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x02,               // bDescriptorSubtype = INPUT_TERMINAL
            ENTITY_CAPTURE_INPUT_TERMINAL, // bTerminalID = 4
            0x01, 0x02,         // wTerminalType = 0x0201 Microphone
            0x00,               // bAssocTerminal = 0
            CHANNELS,           // bNrChannels = 2
            0x03, 0x00,         // wChannelConfig = FL|FR
            0x00,               // iChannelNames = 0
            0x00,               // iTerminal = 0
        ],
    );

    // b. Feature Unit（10 字节）：
    //    0A 24 06 05 04 01 03 00 00 00
    //              │  └ bSourceID = 4
    //              └ bUnitID = 5
    push_descriptor(
        &mut b,
        &[
            10,                 // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x06,               // bDescriptorSubtype = FEATURE_UNIT
            ENTITY_CAPTURE_FEATURE_UNIT, // bUnitID = 5
            ENTITY_CAPTURE_INPUT_TERMINAL, // bSourceID = 4
            0x01,               // bControlSize = 1
            0x03,               // bmaControls[0] = MUTE | VOLUME
            0x00,               // bmaControls[1]
            0x00,               // bmaControls[2]
            0x00,               // iFeature = 0
        ],
    );

    // c. Output Terminal（9 字节）：
    //    09 24 03 06 01 01 00 05 00
    //           │  │  │  │  │  │  └ iTerminal = 0
    //           │  │  │  │  │  └ bSourceID = 5（来自 FeatureUnit 5）
    //           │  │  │  │  └ bAssocTerminal = 0
    //           │  │  │  └ wTerminalType = 0x0101（USB Streaming）
    //           │  │  └ bTerminalID = 6
    //           │  └ bDescriptorSubtype = OUTPUT_TERMINAL(3)
    //           └ CS_INTERFACE
    push_descriptor(
        &mut b,
        &[
            9,                  // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x03,               // bDescriptorSubtype = OUTPUT_TERMINAL
            ENTITY_CAPTURE_OUTPUT_TERMINAL, // bTerminalID = 6
            0x01, 0x01,         // wTerminalType = 0x0101 USB Streaming
            0x00,               // bAssocTerminal = 0
            ENTITY_CAPTURE_FEATURE_UNIT, // bSourceID = 5
            0x00,               // iTerminal = 0
        ],
    );

    // ---------------- AS 接口 1（播放）：alt 0 / alt 1 ----------------
    //
    // alt 0：零带宽。Windows 枚举时先选它，之后再切到 alt 1 开始传流。
    push_descriptor(
        &mut b,
        &[
            9,                          // bLength
            DESC_INTERFACE,             // bDescriptorType
            INTERFACE_STREAMING_PLAYBACK, // bInterfaceNumber = 1
            0,                          // bAlternateSetting = 0
            0,                          // bNumEndpoints = 0
            0x01,                       // bInterfaceClass = AUDIO
            0x02,                       // bInterfaceSubClass = AUDIOSTREAMING
            0x00,                       // bInterfaceProtocol = 0
            0,                          // iInterface = 0
        ],
    );
    // alt 1：实际音频流，带 1 个等时 OUT 端点。
    push_descriptor(
        &mut b,
        &[
            9,
            DESC_INTERFACE,
            INTERFACE_STREAMING_PLAYBACK,
            1,      // bAlternateSetting = 1
            1,      // bNumEndpoints = 1
            0x01,   // AUDIO
            0x02,   // AUDIOSTREAMING
            0x00,
            0,
        ],
    );
    // AS General（类特定，7 字节）：07 24 01 01 01 01 00
    //   bDescriptorSubtype = AS_GENERAL(1)
    //   bTerminalLink = 1（关联播放 InputTerminal 1，数据流入它的方向）
    //   bDelay = 1（单位：帧，1ms 的解码延迟）
    //   wFormatTag = 0x0001（PCM）
    push_descriptor(
        &mut b,
        &[
            7,                  // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x01,               // bDescriptorSubtype = AS_GENERAL
            ENTITY_PLAYBACK_INPUT_TERMINAL, // bTerminalLink = 1
            0x01,               // bDelay = 1
            0x01, 0x00,         // wFormatTag = PCM (1)
        ],
    );
    // Type I 格式描述符（11 字节）：0B 24 02 01 02 02 10 01 80 BB 00
    //   bDescriptorSubtype = FORMAT_TYPE(2)
    //   bFormatType = 1（FORMAT_TYPE_I，未压缩 PCM）
    //   bNrChannels = 2 / subframe 2 字节 = 16 bit
    //   bBitResolution = 16
    //   bSamFreqType = 1（只支持一个采样率，不是连续区间）
    //   tSamFreq = 0x00BB80 = 48000（3 字节小端 24-bit）
    push_descriptor(
        &mut b,
        &[
            11,                 // bLength
            DESC_CS_INTERFACE,  // bDescriptorType
            0x02,               // bDescriptorSubtype = FORMAT_TYPE
            0x01,               // bFormatType = FORMAT_TYPE_I
            CHANNELS,           // bNrChannels = 2
            0x02,               // bSubframeSize = 2 字节
            BIT_RESOLUTION,     // bBitResolution = 16
            0x01,               // bSamFreqType = 1（离散，单值）
            0x80, 0xBB, 0x00,   // tSamFreq = 0x00BB80 = 48000 Hz
        ],
    );
    // 标准端点描述符（9 字节）：09 05 01 09 C0 00 01 00 00
    //   bEndpointAddress = 0x01（EP1，方向 OUT）
    //   bmAttributes = 0x09 → bit0-1 = 01 等时（isochronous），bit2 = 0 非同步于帧；
    //                   bit4-5 = 00 未使用。0x09 = 等时 + 数据端点
    //   wMaxPacketSize = 0x00C0 = 192 字节/帧（48000×2×2÷1000）
    //   bInterval = 1（每 1 个微帧/帧轮询一次；全速下 1 = 1ms）
    push_descriptor(
        &mut b,
        &[
            9,                  // bLength
            DESC_ENDPOINT,      // bDescriptorType
            EP_PLAYBACK_OUT,    // bEndpointAddress = 0x01（OUT）
            0x09,               // bmAttributes = Isochronous（bit0-1 = 01）
            (PACKET_SIZE & 0xFF) as u8, // wMaxPacketSize 低字节 = 0xC0
            (PACKET_SIZE >> 8) as u8,   // wMaxPacketSize 高字节 = 0x00
            1,                  // bInterval = 1ms
            0,                  // bRefresh = 0
            0,                  // bSynchAddress = 0
        ],
    );
    // CS Endpoint（类特定，7 字节）：07 25 01 00 00 00 00
    //   bDescriptorType = CS_ENDPOINT(0x25)
    //   bDescriptorSubtype = EP_GENERAL(1)
    //   bmAttributes = 0x00（不支持采样率控制以外的特性）
    //   其余 LockDelay / bLockDelayUnits / wLockDelay 全 0
    //   —— 这组全 0 是关键：Windows 会据此认为端点无需锁延迟协商。
    push_descriptor(
        &mut b,
        &[7, DESC_CS_ENDPOINT, 0x01, 0x00, 0x00, 0x00, 0x00],
    );

    // ---------------- AS 接口 2（录音）：alt 0 / alt 1 ----------------
    push_descriptor(
        &mut b,
        &[
            9,
            DESC_INTERFACE,
            INTERFACE_STREAMING_CAPTURE, // bInterfaceNumber = 2
            0,                           // bAlternateSetting = 0
            0,                           // bNumEndpoints = 0
            0x01,
            0x02,
            0x00,
            0,
        ],
    );
    push_descriptor(
        &mut b,
        &[
            9,
            DESC_INTERFACE,
            INTERFACE_STREAMING_CAPTURE,
            1,      // bAlternateSetting = 1
            1,      // bNumEndpoints = 1
            0x01,
            0x02,
            0x00,
            0,
        ],
    );
    // AS General：bTerminalLink = 6（关联录音 OutputTerminal 6）
    push_descriptor(
        &mut b,
        &[
            7,
            DESC_CS_INTERFACE,
            0x01, // AS_GENERAL
            ENTITY_CAPTURE_OUTPUT_TERMINAL, // bTerminalLink = 6
            0x01, // bDelay = 1
            0x01, 0x00, // PCM
        ],
    );
    // Type I：2ch / 16bit / 48kHz（与播放完全一致）
    push_descriptor(
        &mut b,
        &[
            11,
            DESC_CS_INTERFACE,
            0x02, // FORMAT_TYPE
            0x01, // FORMAT_TYPE_I
            CHANNELS,
            0x02,
            BIT_RESOLUTION,
            0x01,
            0x80, 0xBB, 0x00, // 48000
        ],
    );
    // 标准端点描述符：09 05 82 0D C0 00 01 00 00
    //   bEndpointAddress = 0x82（EP2，方向 IN）
    //   bmAttributes = 0x0D = 0000 1101 → 等时(bit0-1=01) + 异步(bit2-3=11)
    //     录音端点用异步（asynchronous）：采样时钟由设备侧自由运行，
    //     主机靠 feedback/采样率控制来补偿漂移。0x0D 是 Virtual Cables
    //     实测被 Windows 接受的取值，别改成 0x09。
    push_descriptor(
        &mut b,
        &[
            9,
            DESC_ENDPOINT,
            EP_CAPTURE_IN,      // bEndpointAddress = 0x82（IN）
            0x0D,               // bmAttributes = Isochronous + Asynchronous
            (PACKET_SIZE & 0xFF) as u8,
            (PACKET_SIZE >> 8) as u8,
            1,                  // bInterval = 1ms
            0,                  // bRefresh
            0,                  // bSynchAddress
        ],
    );
    // CS Endpoint：同样全 0（SAMPLING_FREQ_CONTROL 由 bmAttributes=0 表示
    // 未启用，采样率通过 AC 接口的端点控制请求读写）
    push_descriptor(
        &mut b,
        &[7, DESC_CS_ENDPOINT, 0x01, 0x00, 0x00, 0x00, 0x00],
    );

    // ---------------- 回填 wTotalLength ----------------
    //
    // 必须在所有子描述符拼完之后做。`validate()` 会校验它，
    // `config_total_length` 测试也会独立再验一遍。
    let total = u16::try_from(b.len()).expect("配置描述符超过 65535 字节，wTotalLength 溢出");
    b[2] = (total & 0xFF) as u8;
    b[3] = (total >> 8) as u8;

    b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 随便挑一条线缆，覆盖到所有描述符构造分支。
    fn sample() -> Descriptors {
        Descriptors::new(1).expect("线缆 1 的描述符应当构造成功")
    }

    // ------------------------------------------------------------------
    // spec §6：device_descriptor_len
    // ------------------------------------------------------------------
    #[test]
    fn device_descriptor_len() {
        let d = sample();
        assert_eq!(d.device().len(), 18, "设备描述符必须恰好 18 字节");
        assert_eq!(d.device()[0], 18, "bLength 必须为 18");
        assert_eq!(d.device()[1], DESC_DEVICE);
    }

    // ------------------------------------------------------------------
    // spec §6：device_descriptor_fields
    // ------------------------------------------------------------------
    #[test]
    fn device_descriptor_fields() {
        let d = sample();
        let b = d.device();

        assert_eq!(
            u16::from_le_bytes([b[2], b[3]]),
            BCD_USB,
            "bcdUSB 必须为 0x0110（USB 1.1 全速）"
        );
        assert_eq!(b[4], 0x00, "bDeviceClass 在接口上定义");
        assert_eq!(b[7], 64, "bMaxPacketSize0 必须为 64");
        assert_eq!(
            u16::from_le_bytes([b[8], b[9]]),
            0xFFFF,
            "idVendor 必须为 0xFFFF"
        );
        assert_eq!(
            u16::from_le_bytes([b[10], b[11]]),
            0xCA00 + 1,
            "idProduct 必须为 0xCA00 + 线缆号"
        );
        assert_eq!(u16::from_le_bytes([b[12], b[13]]), 0x0001, "bcdDevice");
        assert_eq!(b[14], 1, "iManufacturer");
        assert_eq!(b[15], 2, "iProduct");
        assert_eq!(b[16], 3, "iSerialNumber");
        assert_eq!(b[17], 1, "bNumConfigurations");
    }

    #[test]
    fn product_id_tracks_cable_number() {
        for n in [1usize, 2, 17, 30] {
            let d = Descriptors::new(n).unwrap();
            assert_eq!(d.product_id(), 0xCA00 + n as u16);
        }
    }

    #[test]
    fn cable_number_range_enforced() {
        assert!(Descriptors::new(0).is_err(), "线缆号 0 非法");
        assert!(Descriptors::new(31).is_err(), "线缆号超过上限应报错");
        assert!(Descriptors::new(1).is_ok());
        assert!(Descriptors::new(super::super::MAX_CABLE_NUMBER).is_ok());
    }

    // ------------------------------------------------------------------
    // spec §6：config_total_length
    // ------------------------------------------------------------------
    #[test]
    fn config_total_length() {
        let d = sample();
        let cfg = d.config();
        let declared = u16::from_le_bytes([cfg[2], cfg[3]]) as usize;
        assert_eq!(
            declared,
            cfg.len(),
            "wTotalLength 必须等于实际长度（declared={declared}, actual={}）",
            cfg.len()
        );
    }

    // ------------------------------------------------------------------
    // spec §6：config_walk
    // ------------------------------------------------------------------
    #[test]
    fn config_walk() {
        let d = sample();
        let cfg = d.config();
        let mut pos = 0usize;
        let mut count = 0usize;
        while pos < cfg.len() {
            let len = cfg[pos] as usize;
            assert!(len >= 2, "偏移 {pos} 处 bLength={len} 非法");
            assert!(
                pos + len <= cfg.len(),
                "偏移 {pos} 处 bLength={len} 越界（总长 {}）",
                cfg.len()
            );
            pos += len;
            count += 1;
        }
        assert_eq!(pos, cfg.len(), "描述符遍历未恰好走到末尾");
        // 22 个描述符：配置头1 + AC接口1 + AC类特定(Header+6实体)=7
        //            + 2×(AS alt0 + AS alt1 + 4 个类特定)=12 → 1+1+7+12=21
        assert_eq!(count, 21, "描述符个数应为 21");
    }

    #[test]
    fn config_layout_matches_spec() {
        let d = sample();
        let cfg = d.config();

        // 配置头逐字节核对 spec §2.2
        assert_eq!(
            &cfg[..9],
            &[9, 0x02, cfg[2], cfg[3], 3, 1, 0, 0x80, 50],
            "配置头字节不符合 spec §2.2"
        );

        // AudioControl 接口：09 04 00 00 00 01 01 00 00
        assert_eq!(
            &cfg[9..18],
            &[9, 0x04, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00],
            "AudioControl 接口描述符不符合 spec"
        );

        // AC Header：0A 24 01 00 01 48 00 02 01 02
        assert_eq!(
            &cfg[18..28],
            &[10, 0x24, 0x01, 0x00, 0x01, 0x48, 0x00, 0x02, 0x01, 0x02],
            "AC Header 不符合 spec §2.2（wTotalLength 必须为 0x0048=72）"
        );

        // 播放路径三实体（ID 1/2/3）
        assert_eq!(
            &cfg[28..40],
            &[12, 0x24, 0x02, 1, 0x01, 0x01, 0x00, 2, 0x03, 0x00, 0x00, 0x00],
            "播放 Input Terminal(1) 不符合 spec"
        );
        assert_eq!(
            &cfg[40..50],
            &[10, 0x24, 0x06, 2, 1, 1, 0x03, 0x00, 0x00, 0x00],
            "播放 Feature Unit(2) 不符合 spec"
        );
        assert_eq!(
            &cfg[50..59],
            &[9, 0x24, 0x03, 3, 0x01, 0x03, 0x00, 2, 0x00],
            "播放 Output Terminal(3) 不符合 spec"
        );

        // 录音路径三实体（ID 4/5/6）
        assert_eq!(
            &cfg[59..71],
            &[12, 0x24, 0x02, 4, 0x01, 0x02, 0x00, 2, 0x03, 0x00, 0x00, 0x00],
            "录音 Input Terminal(4) 不符合 spec"
        );
        assert_eq!(
            &cfg[71..81],
            &[10, 0x24, 0x06, 5, 4, 1, 0x03, 0x00, 0x00, 0x00],
            "录音 Feature Unit(5) 不符合 spec"
        );
        assert_eq!(
            &cfg[81..90],
            &[9, 0x24, 0x03, 6, 0x01, 0x01, 0x00, 5, 0x00],
            "录音 Output Terminal(6) 不符合 spec"
        );

        // AS1 alt0 / alt1
        assert_eq!(
            &cfg[90..99],
            &[9, 0x04, 0x01, 0x00, 0x00, 0x01, 0x02, 0x00, 0x00],
            "AS1 alt0 不符合 spec"
        );
        assert_eq!(
            &cfg[99..108],
            &[9, 0x04, 0x01, 0x01, 0x01, 0x01, 0x02, 0x00, 0x00],
            "AS1 alt1 不符合 spec"
        );
        // AS1 General / Type I / EP / CS EP
        assert_eq!(
            &cfg[108..115],
            &[7, 0x24, 0x01, 0x01, 0x01, 0x01, 0x00],
            "AS1 General 不符合 spec"
        );
        assert_eq!(
            &cfg[115..126],
            &[11, 0x24, 0x02, 0x01, 2, 2, 16, 1, 0x80, 0xBB, 0x00],
            "播放 Type I 格式描述符不符合 spec §2.2"
        );
        assert_eq!(
            &cfg[126..135],
            &[9, 0x05, 0x01, 0x09, 0xC0, 0x00, 0x01, 0x00, 0x00],
            "播放端点描述符不符合 spec（EP 0x01 OUT, 0x09, 192）"
        );
        assert_eq!(
            &cfg[135..142],
            &[7, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00],
            "播放 CS Endpoint 不符合 spec"
        );

        // AS2 alt0 / alt1
        assert_eq!(
            &cfg[142..151],
            &[9, 0x04, 0x02, 0x00, 0x00, 0x01, 0x02, 0x00, 0x00],
            "AS2 alt0 不符合 spec"
        );
        assert_eq!(
            &cfg[151..160],
            &[9, 0x04, 0x02, 0x01, 0x01, 0x01, 0x02, 0x00, 0x00],
            "AS2 alt1 不符合 spec"
        );
        assert_eq!(
            &cfg[160..167],
            &[7, 0x24, 0x01, 0x06, 0x01, 0x01, 0x00],
            "AS2 General 应符合 bTerminalLink=6"
        );
        assert_eq!(
            &cfg[167..178],
            &[11, 0x24, 0x02, 0x01, 2, 2, 16, 1, 0x80, 0xBB, 0x00],
            "录音 Type I 格式描述符不符合 spec"
        );
        assert_eq!(
            &cfg[178..187],
            &[9, 0x05, 0x82, 0x0D, 0xC0, 0x00, 0x01, 0x00, 0x00],
            "录音端点描述符不符合 spec（EP 0x82 IN, 0x0D, 192）"
        );
        assert_eq!(
            &cfg[187..194],
            &[7, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00],
            "录音 CS Endpoint 不符合 spec"
        );

        assert_eq!(cfg.len(), 194, "配置描述符总长应为 194 字节");
    }

    // ------------------------------------------------------------------
    // spec §6：config_has_two_as
    // ------------------------------------------------------------------
    #[test]
    fn config_has_two_as() {
        let d = sample();
        let cfg = d.config();

        // 收集所有 AudioStreaming 接口（class=0x01, subclass=0x02）的编号
        let mut as_interfaces = Vec::new();
        let mut pos = 0usize;
        while pos < cfg.len() {
            let len = cfg[pos] as usize;
            if cfg[pos + 1] == DESC_INTERFACE
                && cfg[pos + 5] == 0x01   // bInterfaceClass = AUDIO
                && cfg[pos + 6] == 0x02
            // bInterfaceSubClass = AUDIOSTREAMING
            {
                as_interfaces.push(cfg[pos + 2]);
            }
            pos += len;
        }

        assert_eq!(
            as_interfaces,
            vec![1, 1, 2, 2],
            "应当有 2 个 AS 接口，每个含 alt0/alt1：接口 1 与接口 2"
        );

        if let [_, _, a, _, b, _] = as_interfaces[..] {
            assert_ne!(a, b, "两个 AS 接口编号必须不同");
        }
    }

    // ------------------------------------------------------------------
    // spec §6：endpoint_packet_size
    // ------------------------------------------------------------------
    #[test]
    fn endpoint_packet_size() {
        // 先验证常量本身的推导
        assert_eq!(
            (SAMPLE_RATE_48K as usize / 1000) * CHANNELS as usize * 2,
            PACKET_SIZE as usize,
            "48000 Hz × 2ch × 2byte ÷ 1000ms 必须等于 192"
        );
        assert_eq!(PACKET_SIZE, 192);
        assert_eq!(PACKET_SIZE, 0x00C0);

        // 再验证描述符里实际落地的字节
        let d = sample();
        let cfg = d.config();

        // 播放端点：偏移 126，wMaxPacketSize 在 +4/+5
        assert_eq!(cfg[126 + 4], 0xC0, "播放端点 wMaxPacketSize 低字节");
        assert_eq!(cfg[126 + 5], 0x00, "播放端点 wMaxPacketSize 高字节");
        assert_eq!(
            u16::from_le_bytes([cfg[126 + 4], cfg[126 + 5]]),
            192,
            "播放端点每帧必须 192 字节"
        );

        // 录音端点：偏移 178
        assert_eq!(cfg[178 + 4], 0xC0, "录音端点 wMaxPacketSize 低字节");
        assert_eq!(cfg[178 + 5], 0x00, "录音端点 wMaxPacketSize 高字节");
        assert_eq!(
            u16::from_le_bytes([cfg[178 + 4], cfg[178 + 5]]),
            192,
            "录音端点每帧必须 192 字节"
        );
    }

    // ------------------------------------------------------------------
    // spec §6：format_rate_bytes
    // ------------------------------------------------------------------
    #[test]
    fn format_rate_bytes() {
        let d = sample();
        let cfg = d.config();

        // 播放 Type I 格式：偏移 115，tSamFreq 在 +8/+9/+10
        let play_rate = &cfg[115 + 8..115 + 11];
        assert_eq!(
            play_rate,
            &[0x80, 0xBB, 0x00],
            "播放采样率字节必须为 80 BB 00"
        );
        let rate = play_rate[0] as u32 | (play_rate[1] as u32) << 8 | (play_rate[2] as u32) << 16;
        assert_eq!(rate, 48_000, "3 字节小端 24-bit 必须解出 48000");
        assert_eq!(rate, 0x00BB80);

        // 录音 Type I 格式：偏移 167
        let cap_rate = &cfg[167 + 8..167 + 11];
        assert_eq!(cap_rate, &[0x80, 0xBB, 0x00], "录音采样率字节必须为 80 BB 00");
        let rate = cap_rate[0] as u32 | (cap_rate[1] as u32) << 8 | (cap_rate[2] as u32) << 16;
        assert_eq!(rate, 48_000);
    }

    // ------------------------------------------------------------------
    // spec §6：string_descriptor_utf16
    // ------------------------------------------------------------------
    #[test]
    fn string_descriptor_utf16() {
        let d = sample();

        // 索引 0：语言 ID
        let lang = d.string(0).expect("语言描述符必须存在");
        assert_eq!(lang, &[4, 0x03, 0x09, 0x04], "LANGID 必须为 en-US 0x0409");

        // 索引 1：厂商
        let vendor = d.string(1).unwrap();
        assert_eq!(vendor[0] as usize, vendor.len(), "bLength 必须等于实际长度");
        assert_eq!(vendor[1], DESC_STRING);
        assert_eq!(vendor.len(), 2 + crate::branding::MANUFACTURER.len() * 2);
        // 'S' = 0x0053 → 小端 53 00
        assert_eq!(&vendor[2..4], &[0x53, 0x00]);

        // 索引 2：产品名
        let product = d.string(2).unwrap();
        assert_eq!(product.len(), 2 + d.product().len() * 2);
        assert_eq!(product[0] as usize, product.len());
        // 产品名必须与 branding 模块的产出完全一致（改名只需改 branding）
        assert_eq!(d.product(), crate::branding::product_name(1));
        assert!(
            d.product().starts_with(crate::branding::DEVICE_PREFIX),
            "产品名必须以统一前缀开头，否则设备过滤会失效：{}",
            d.product()
        );

        // 索引 3：序列号
        let serial = d.string(3).unwrap();
        assert_eq!(serial.len(), 2 + d.serial().len() * 2);
        assert_eq!(serial[0] as usize, serial.len());
        assert_eq!(d.serial(), crate::branding::serial_number(1));

        // 逐码元还原，验证确实是 UTF-16LE
        let decode = |b: &[u8]| -> String {
            let units: Vec<u16> = b[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&units).expect("必须是合法 UTF-16")
        };
        assert_eq!(decode(vendor), crate::branding::MANUFACTURER);
        assert_eq!(decode(product), crate::branding::product_name(1));
        assert_eq!(decode(serial), crate::branding::serial_number(1));

        // 不存在的索引
        assert!(d.string(4).is_none());
    }

    #[test]
    fn string_descriptor_truncates_long_input() {
        // 127 个 ASCII 字符会超过 bLength 的 u8 上限（2 + 127*2 = 256）
        let long = "x".repeat(200);
        let b = string_descriptor(&long);
        assert!(b[0] as usize <= u8::MAX as usize);
        assert_eq!(b[0] as usize, b.len(), "截断后长度前缀仍须自洽");
        assert_eq!((b.len() - 2) % 2, 0, "必须保持完整 UTF-16 码元");
    }

    #[test]
    fn string_descriptor_handles_non_bmp() {
        // 非 BMP 字符（🎵 U+1F3B5）编码成代理对，占 2 个码元
        let b = string_descriptor("🎵");
        assert_eq!(b.len(), 2 + 4, "代理对占 2 个 UTF-16 码元");
        let units: Vec<u16> = b[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), "🎵");
    }

    // ------------------------------------------------------------------
    // get_descriptor
    // ------------------------------------------------------------------
    #[test]
    fn get_descriptor_dispatch() {
        let d = sample();

        assert_eq!(d.get_descriptor(DESC_DEVICE, 0).unwrap(), d.device());
        assert_eq!(d.get_descriptor(DESC_CONFIGURATION, 0).unwrap(), d.config());
        assert_eq!(d.get_descriptor(DESC_STRING, 1).unwrap(), d.string(1).unwrap());

        // 不支持的组合返回 None（调用方据此回 STALL）
        assert!(d.get_descriptor(DESC_DEVICE, 1).is_none());
        assert!(d.get_descriptor(DESC_CONFIGURATION, 1).is_none());
        assert!(d.get_descriptor(DESC_STRING, 9).is_none());
        assert!(d.get_descriptor(0x06, 0).is_none(), "全速设备没有 device_qualifier");
        assert!(d.get_descriptor(0x0F, 0).is_none(), "USB 1.1 没有 BOS");
    }

    #[test]
    fn validate_accepts_good_descriptors() {
        for n in 1..=super::super::MAX_CABLE_NUMBER {
            Descriptors::new(n)
                .unwrap_or_else(|e| panic!("线缆 {n} 描述符构造/校验失败：{e}"))
                .validate()
                .unwrap();
        }
    }

    #[test]
    fn validate_rejects_bad_total_length() {
        let mut d = sample();
        // 故意把 wTotalLength 改错 1 字节
        let wrong = (d.config.len() as u16) + 1;
        d.config[2] = (wrong & 0xFF) as u8;
        d.config[3] = (wrong >> 8) as u8;
        assert!(matches!(
            d.validate(),
            Err(Uac1Error::TotalLengthMismatch { .. })
        ));
    }

    #[test]
    fn validate_rejects_overrun_descriptor() {
        let mut d = sample();
        // 把最后一段描述符的 bLength 改大，模拟越界
        let last = d.config.len() - 7;
        d.config[last] = 200;
        assert!(matches!(d.validate(), Err(Uac1Error::BadDescriptorAt(_))));
    }
}
