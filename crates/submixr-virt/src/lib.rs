//! # submixr-virt — 虚拟音频端点层
//!
//! 用 USB/IP 协议模拟 USB Audio Class 1.0 设备，让 Windows 用自带的
//! `USBAUDIO2.sys` 把它识别为标准播放/录音端点。
//!
//! ## 为什么这样做
//!
//! 直接写 Windows 音频驱动需要 EV 证书 + 微软 attestation + 承担 BSOD 责任。
//! 而 `usbip-win2` 的 UDE 驱动已被微软 attestation 签名且是 BSD-2，
//! 所以我们只要在**用户态**实现 USB/IP 服务端，把音频伪装成 USB 声卡即可。
//!
//! ```text
//! 应用 → 虚拟端点 → [本 crate: USB/IP 服务端 + UAC1 模拟]
//!                        ↓ TCP 127.0.0.1
//!                  usbip-win2 UDE 驱动（已签名，不改）
//!                        ↓
//!                  Windows USBAUDIO2.sys（系统自带）
//! ```
//!
//! ## 模块划分
//!
//! | 模块 | 职责 | 是否依赖平台 |
//! |---|---|---|
//! | [`usbip`] | USB/IP 线协议编解码、服务端、URB 循环 | ❌ 纯逻辑 |
//! | [`uac1`] | USB Audio Class 1.0 描述符、控制请求、设备状态机 | ❌ 纯逻辑 |
//! | [`ring`] | 无锁环形缓冲（音频数据） | ❌ 纯逻辑 |
//!
//! **本 crate 不依赖 `windows` crate** —— 保证可在任何平台 `cargo test`。
//!
//! ## 工程铁律（来自 PRD §9.2）
//!
//! 1. `USBIP_CMD_SUBMIT` 的 `Number_of_packets == 0xFFFFFFFF` 表示**非等时传输**，
//!    不是负数，不是错误。
//! 2. `RET_SUBMIT` 回复里 `devid`/`direction`/`endpoint` **必须为 0**。
//! 3. 控制传输（endpoint 0）必须**串行处理**，等时传输可并发。
//! 4. 等时完成时刻必须**逐个预留**（不能各自 sleep 10ms），否则批量释放会导致
//!    捕获速度快 10 倍。

//! ## 第三方代码归属 / Third-Party Attribution
//!
//! 本 crate 的 USB Audio Class 1.0 配置描述符字节序列
//! （[`uac1::descriptors`]）**衍生自 Virtual Cables 项目**的
//! `internal/uac1/descriptors.go`：
//! <https://github.com/tarekwasfy01/Virtual-Cables>
//!
//! 两个实现的配置描述符均为 194 字节 / 21 个描述符，实体拓扑、端点地址、
//! `bMaxPower` 与 AC Header 长度逐字节一致（详见 `descriptors.rs` 模块文档）。
//! 按 BSD-2-Clause 第 1 条「源码再分发须保留版权声明」之要求，全文如下：
//!
//! ```text
//! BSD 2-Clause License
//!
//! Copyright (c) 2026, Tarek Wasfy and AI
//! All rights reserved.
//!
//! Redistribution and use in source and binary forms, with or without
//! modification, are permitted provided that the following conditions are met:
//!
//! 1. Redistributions of source code must retain the above copyright notice, this
//!    list of conditions and the following disclaimer.
//!
//! 2. Redistributions in binary form must reproduce the above copyright notice,
//!    this list of conditions and the following disclaimer in the documentation
//!    and/or other materials provided with the distribution.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//! AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//! IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
//! DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
//! FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
//! DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
//! SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
//! CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
//! OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
//! OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//! ```
//!
//! 完整归属说明见仓库根目录 `THIRD_PARTY_CODE_ATTRIBUTION.md`。

#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

pub mod branding;
pub mod ring;
pub mod uac1;
pub mod usbip;

pub use branding::{
    is_our_device, is_our_endpoint_name, parse_cable_number, product_name, serial_number,
    DEVICE_PREFIX,
};
pub use ring::AudioRing;
pub use uac1::{CaptureWriteResult, Descriptors, Device, SetupPacket, Uac1Error};
pub use usbip::{Server, ServerConfig, UsbIpError};

/// 工作采样率（Hz）。
///
/// UAC1 全速设备的实际约束：48 kHz 立体声 16-bit = 192 KB/s，
/// 在 12 Mbps 全速总线上占用约 16%，留有充足余量。
pub const SAMPLE_RATE: u32 = 48_000;

/// 声道数。
pub const CHANNELS: u16 = 2;

/// 每次采样的字节数（16-bit）。
pub const BYTES_PER_SAMPLE: u16 = 2;

/// 每毫秒的字节数（USB 全速一帧 = 1ms）。
pub const BYTES_PER_FRAME: usize =
    (SAMPLE_RATE as usize / 1000) * CHANNELS as usize * BYTES_PER_SAMPLE as usize;

/// 默认虚拟线缆数量（PRD §3.2）。
pub const DEFAULT_CABLE_COUNT: usize = 2;

/// 驱动支持的端口上限（实测：ude 驱动 `NumberOfUsb20Ports` 默认 30）。
pub const MAX_CABLE_COUNT: usize = 30;
