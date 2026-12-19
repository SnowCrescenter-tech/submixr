//! USB Audio Class 1.0 描述符构造。
//!
//! # 为什么这个文件必须逐字节正确
//!
//! Windows 的 `usbaudio.sys` / `USBAUDIO2.sys` 在枚举阶段会严格校验描述符集合：
//! 类型、长度、实体 ID 引用关系、`wTotalLength` 与实际长度的一致性，
//! 任何一处不符都会导致设备在「未知设备」状态下枚举失败。
//! 因此本模块里的每个字节都来自实测兼容规范（对应 `docs/spec_uac1.md` §1-§3，
//! 基于 Virtual Cables 0.5.13 协议布局），不得凭理论任意改写字段。
//!
//! # 拓扑
//!
//! ```text
//! 播放：USB 等时流(EP 0x01 OUT) -> InputTerminal(1) -> FeatureUnit(2) -> OutputTerminal(3) -> 扬声器
//! 录音：麦克风 -> InputTerminal(4) -> FeatureUnit(5) -> OutputTerminal(6) -> USB 等时流(EP 0x82 IN)
//! ```
//!
//! 双向模式的 AudioControl 接口（0）承载 6 个实体，两个 AudioStreaming 接口分别
//! 用于播放和录音。单向模式仅保留对应的 3 个实体和一个接口（1）。

mod builder;
mod constants;

#[cfg(test)]
mod tests;

pub use constants::*;

use builder::{configuration_descriptor, device_descriptor, string_descriptor};

use super::Uac1Error;

/// 桌面端将播放与按需挂载的录音设备分离，通用工具保留双向模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioDirection {
    /// 同一设备发布播放和录音两个接口。
    Duplex,
    /// 只发布播放接口。
    Playback,
    /// 只发布录音接口。
    Capture,
}

impl AudioDirection {
    pub(super) fn playback(self) -> bool {
        self != Self::Capture
    }

    pub(super) fn capture(self) -> bool {
        self != Self::Playback
    }

    pub(super) fn capture_interface(self) -> u8 {
        if self.playback() {
            INTERFACE_STREAMING_CAPTURE
        } else {
            1
        }
    }

    pub(super) fn interface_count(self) -> u8 {
        if self == Self::Duplex {
            NUM_INTERFACES
        } else {
            2
        }
    }
}

/// 一组完整的 UAC1 设备描述符。
#[derive(Debug, Clone)]
pub struct Descriptors {
    pub(super) direction: AudioDirection,
    /// 线缆序号（1 起）。决定 `idProduct` 与字符串内容。
    cable_number: usize,
    /// 产品名，形如 `Virtual Cable 01`。
    product: String,
    /// 序列号，形如 `SUBMIXR-001`。
    serial: String,

    /// 设备描述符（固定 18 字节）。
    device: Vec<u8>,
    /// 配置描述符集合（含 `wTotalLength` 回填后的完整字节流）。
    pub(super) config: Vec<u8>,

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
        Self::with_direction(cable_number, AudioDirection::Duplex)
    }

    pub(super) fn with_direction(
        cable_number: usize,
        direction: AudioDirection,
    ) -> Result<Self, Uac1Error> {
        if cable_number < 1 || cable_number > super::MAX_CABLE_NUMBER {
            return Err(Uac1Error::InvalidCableNumber(cable_number));
        }

        let product = if direction == AudioDirection::Capture {
            crate::branding::MICROPHONE_NAME.to_owned()
        } else {
            crate::branding::product_name(cable_number)
        };
        let serial = crate::branding::serial_number(cable_number);

        let device = device_descriptor(cable_number);
        let config = configuration_descriptor(direction);

        let strings = [
            // 索引 0 是语言 ID 数组（LANGID[0] = 0x0409 en-US）
            vec![4, DESC_STRING, 0x09, 0x04],
            string_descriptor(MANUFACTURER),
            string_descriptor(&product),
            string_descriptor(&serial),
        ];

        let d = Self {
            direction,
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
    /// 其他类型（含 Windows 会探测的 `0x06` DEVICE_QUALIFIER、`0x0F` BOS）
    /// 一律返回 `None`，由调用方回 STALL。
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

    /// 校验描述符集合的自洽性（长度前缀、类型码与 `wTotalLength`）。
    pub fn validate(&self) -> Result<(), Uac1Error> {
        if self.device.len() != 18 || self.device[0] != 18 || self.device[1] != DESC_DEVICE {
            return Err(Uac1Error::InvalidDeviceDescriptor);
        }

        if self.config.len() < 9 || self.config[0] != 9 || self.config[1] != DESC_CONFIGURATION {
            return Err(Uac1Error::InvalidConfiguration);
        }

        let total = u16::from_le_bytes([self.config[2], self.config[3]]) as usize;
        if total != self.config.len() {
            return Err(Uac1Error::TotalLengthMismatch {
                declared: total,
                actual: self.config.len(),
            });
        }

        let mut pos = 0usize;
        while pos < self.config.len() {
            let length = self.config[pos] as usize;
            if length < 2 || pos + length > self.config.len() {
                return Err(Uac1Error::BadDescriptorAt(pos));
            }
            pos += length;
        }
        if pos != self.config.len() {
            return Err(Uac1Error::BadDescriptorAt(pos));
        }

        Ok(())
    }
}
