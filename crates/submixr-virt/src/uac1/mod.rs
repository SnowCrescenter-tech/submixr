//! USB Audio Class 1.0 设备模拟。
//!
//! 本模块让 Windows 认出「一个标准的 USB 声卡」：描述符集合 + 控制传输语义
//! + 音频数据缓冲。它**不关心 USB/IP 线协议**（那是 [`crate::usbip`] 的事），
//! 也不关心音频从哪来（那是上层应用的事）。
//!
//! # 文件划分
//!
//! | 文件 | 内容 |
//! |---|---|
//! | [`descriptors`] | 设备/配置/字符串描述符的逐字节构造与校验 |
//! | [`device`] | 设备状态机、控制请求处理、播放/录音数据面 |
//!
//! # 为什么用 UAC1 而不是 UAC2
//!
//! Windows 自带 `usbaudio.sys` 就能驱动 UAC1 全速设备，无需任何额外驱动。
//! UAC2 需要 `USBAUDIO2.sys`（Win10 1703+）且描述符复杂得多，还涉及
//! 时钟源/时钟选择器实体。我们的目标只是「一个 48kHz 立体声 16-bit 端点」，
//! UAC1 足够，且枚举路径最短、最稳。
//!
//! # 铁律速查（细节见 [`device`] 模块文档）
//!
//! 1. **播放未激活 → 接受并丢弃，绝不报错**：Windows 会在 `SET_INTERFACE`
//!    前后抢跑首个等时包，报错会被判为端点故障并拆连接。
//! 2. **录音未激活 → 填全 0 并返回长度**：全 0 是合法的数字静音。
//!
//! # 示例
//!
//! ```rust
//! use submixr_virt::uac1::{Device, SetupPacket};
//!
//! let mut dev = Device::new(1, 250).expect("线缆 1");
//! assert_eq!(dev.bus_id(), "1-1");
//! assert_eq!(dev.product(), submixr_virt::branding::product_name(1));
//!
//! // 枚举第一步：主机读设备描述符。wValue=0x0100（类型 0x01，索引 0）
//! let setup = SetupPacket::parse(&[0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00]);
//! let (data, status) = dev.handle_control(setup, &[]);
//! assert_eq!(status, 0);
//! assert_eq!(data.len(), 18);
//! assert_eq!(data[0], 18); // bLength
//!
//! // 播放未激活时写入不报错（丢包）
//! assert_eq!(dev.write_playback(&[0u8; 192]), 192);
//! ```

pub mod descriptors;
pub mod device;

pub use descriptors::{AudioDirection, Descriptors, PACKET_SIZE, SAMPLE_RATE_48K};
pub use device::{CaptureWriteResult, Device, SetupPacket};

/// 支持的最大线缆数量。
///
/// 取值依据：`usbip-win2` 的 UDE 驱动 `NumberOfUsb20Ports` 默认 30。
/// 超过这个数，主机侧没有足够的端口可以挂载虚拟设备。
pub const MAX_CABLE_NUMBER: usize = 30;

/// UAC1 模块的错误类型。
///
/// 本模块的错误**不表示运行期协议错误**（那些用控制请求的 STALL 状态码
/// 表达），只表示「配置/构造阶段的非法输入」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uac1Error {
    /// 线缆序号不在 `1..=MAX_CABLE_NUMBER` 范围内。
    InvalidCableNumber(usize),
    /// 设备描述符不是合法的 18 字节结构。
    InvalidDeviceDescriptor,
    /// 配置描述符头（9 字节）不合法。
    InvalidConfiguration,
    /// `wTotalLength` 声明值与配置描述符实际长度不一致。
    ///
    /// 这是最经典的事故：字段改了忘记回填长度，结果 Windows 枚举失败。
    TotalLengthMismatch {
        /// 描述符里声明的 `wTotalLength`。
        declared: usize,
        /// 实际字节数。
        actual: usize,
    },
    /// 在 `offset` 处遇到 `bLength < 2` 或描述符越界。
    BadDescriptorAt(usize),
}

impl Uac1Error {
    /// STALL 状态码（EPIPE = -32）。
    ///
    /// USB/IP 的 `RET_SUBMIT.status` 直接用 Linux errno，
    /// 主机侧看到 -32 就会以 STALL 握手结束这次控制传输。
    pub const STALL: i32 = -32;
}

impl core::fmt::Display for Uac1Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidCableNumber(n) => write!(
                f,
                "线缆序号 {n} 非法（合法区间 1..={MAX_CABLE_NUMBER}）"
            ),
            Self::InvalidDeviceDescriptor => write!(f, "设备描述符必须是 18 字节且 bLength=18"),
            Self::InvalidConfiguration => write!(f, "配置描述符头不合法（bLength 应为 9）"),
            Self::TotalLengthMismatch { declared, actual } => write!(
                f,
                "配置描述符 wTotalLength={declared} 与实际长度 {actual} 不一致"
            ),
            Self::BadDescriptorAt(offset) => {
                write!(f, "偏移 {offset} 处的描述符 bLength 非法或越界")
            }
        }
    }
}

impl std::error::Error for Uac1Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_is_chinese_and_informative() {
        let e = Uac1Error::TotalLengthMismatch {
            declared: 193,
            actual: 194,
        };
        let msg = e.to_string();
        assert!(msg.contains("193"), "错误信息要带实际数字：{msg}");
        assert!(msg.contains("194"), "错误信息要带实际数字：{msg}");

        let msg = Uac1Error::InvalidCableNumber(99).to_string();
        assert!(msg.contains("99"));
        assert!(msg.contains("30"), "要告诉用户上限是多少：{msg}");

        assert_eq!(Uac1Error::STALL, -32);
    }

    #[test]
    fn error_implements_std_error() {
        fn assert_error<T: std::error::Error>() {}
        assert_error::<Uac1Error>();
    }

    #[test]
    fn module_reexports_are_usable() {
        // 确认 lib.rs 里 `pub use uac1::{Descriptors, Device, SetupPacket, Uac1Error}`
        // 能解析（类型路径必须稳定，usbip 模块依赖它）。
        let _: fn(usize, u32) -> Result<Device, Uac1Error> = Device::new;
        let _: fn(usize) -> Result<Descriptors, Uac1Error> = Descriptors::new;
        let _: fn(&[u8; 8]) -> SetupPacket = SetupPacket::parse;
        assert_eq!(MAX_CABLE_NUMBER, 30);
        assert_eq!(PACKET_SIZE, 192);
        assert_eq!(SAMPLE_RATE_48K, 48_000);
    }
}
