//! 蓝牙入站音频输出路由桥接契约。
//!
//! 当前版本通过 Windows 原生 A2DP Sink 管线直通系统默认播放端点（零额外延迟）；
//! 本模块同时定义 [`BluetoothAudioSinkBridge`] 抽象，为后续接入 `MatrixEngine`
//! 实现“蓝牙入站 -> 多台电脑物理设备同步分流”预留无破坏性扩展接口。

use serde::{Deserialize, Serialize};

/// 蓝牙入站音频的输出路由策略模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BtOutputRoutingMode {
    /// 直通 Windows 系统默认播放设备（零额外延迟，当前默认模式）。
    SystemDefault,
    /// 预留：捕获并桥接为独立外部音源流接入 Submixr `MatrixEngine` 多路分流。
    MatrixFeedReserved,
}

impl BtOutputRoutingMode {
    /// 返回面向前后端契约的机器可读标识。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemDefault => "system_default",
            Self::MatrixFeedReserved => "matrix_feed",
        }
    }
}

/// 蓝牙入站音频流生命周期桥接契约（为后续接入 `MatrixEngine` 预留扩展点）。
pub trait BluetoothAudioSinkBridge: Send + Sync {
    /// 当前桥接策略模式。
    fn mode(&self) -> BtOutputRoutingMode;

    /// 当远程设备建立 A2DP 音频播放通道时触发。
    fn on_stream_opened(&self, device_id: &str, device_name: &str);

    /// 当远程设备断开或释放 A2DP 音频播放通道时触发。
    fn on_stream_closed(&self, device_id: &str);
}

/// 默认直通实现：交由 Windows `BthA2dp.sys` 渲染至当前系统默认播放设备。
#[derive(Debug, Default)]
pub struct SystemDefaultBridge;

impl BluetoothAudioSinkBridge for SystemDefaultBridge {
    fn mode(&self) -> BtOutputRoutingMode {
        BtOutputRoutingMode::SystemDefault
    }

    fn on_stream_opened(&self, device_id: &str, device_name: &str) {
        crate::debug_log::info(
            "bt",
            format!(
                "蓝牙入站音频通道已建立（直通系统默认输出）：device={} ({})",
                device_name, device_id
            ),
        );
    }

    fn on_stream_closed(&self, device_id: &str) {
        crate::debug_log::info(
            "bt",
            format!("蓝牙入站音频通道已关闭：device={device_id}"),
        );
    }
}
