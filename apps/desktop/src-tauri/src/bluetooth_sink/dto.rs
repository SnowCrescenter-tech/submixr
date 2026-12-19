//! 蓝牙音频接收（A2DP Sink）前后端共享 DTO 与 CoD 预设契约。

use serde::{Deserialize, Serialize};

/// 蓝牙设备类别（Class of Device）伪装预设。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodProfilePreset {
    /// 系统默认（清除自定义注册表键值，还原 Windows 默认识别类别）。
    Default,
    /// 蓝牙音箱（COD Major = 4, COD Type = 5，Nintendo Switch / 音频发射器推荐）。
    Loudspeaker,
    /// 头戴式耳机（COD Major = 4, COD Type = 6，立体声音乐耳机）。
    Headphones,
    /// 穿戴式耳机（COD Major = 4, COD Type = 1）。
    WearableHeadset,
}

impl CodProfilePreset {
    /// 转换为持久化/前端识别的规范字符串标识。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Loudspeaker => "loudspeaker",
            Self::Headphones => "headphones",
            Self::WearableHeadset => "wearable_headset",
        }
    }

    /// 从配置或前端参数解析预设（兼容 `"headset"` 别名，非法值返回 `None`）。
    #[must_use]
    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" => Some(Self::Default),
            "loudspeaker" | "speaker" => Some(Self::Loudspeaker),
            "headphones" => Some(Self::Headphones),
            "wearable_headset" | "headset" => Some(Self::WearableHeadset),
            _ => None,
        }
    }

    /// 规范化任意配置串为稳定标识。
    #[must_use]
    pub fn normalize_setting(raw: &str) -> String {
        Self::from_str_opt(raw)
            .unwrap_or(Self::Default)
            .as_str()
            .to_string()
    }

    /// 返回写入 `BTHPORT\Parameters` 的 `(COD Major, COD Type)`，默认模式返回 `None`。
    #[must_use]
    pub const fn target_major_minor(self) -> Option<(u32, u32)> {
        match self {
            Self::Default => None,
            Self::Loudspeaker => Some((4, 5)),
            Self::Headphones => Some((4, 6)),
            Self::WearableHeadset => Some((4, 1)),
        }
    }

    /// 从注册表读回的 `(COD Major, COD Type)` 反推当前匹配预设。
    #[must_use]
    pub fn from_registry_values(major: Option<u32>, minor_type: Option<u32>) -> Self {
        match (major, minor_type) {
            (Some(4), Some(5)) => Self::Loudspeaker,
            (Some(4), Some(6)) => Self::Headphones,
            (Some(4), Some(1)) => Self::WearableHeadset,
            _ => Self::Default,
        }
    }
}

/// 蓝牙设备类别（CoD）伪装注册表与硬件实时读回状态。
#[derive(Debug, Clone, Serialize)]
pub struct BluetoothCodStatusDto {
    /// 注册表中配置的目标预设。
    pub configured_preset: CodProfilePreset,
    /// 注册表 `COD Major` 当前值（`None` 表示未自定义）。
    pub reg_cod_major: Option<u32>,
    /// 注册表 `COD Type` 当前值（`None` 表示未自定义）。
    pub reg_cod_type: Option<u32>,
    /// 本机蓝牙控制器当前实时对外广播的原始 24-bit CoD（来自 `BluetoothGetRadioInfo`）。
    pub live_cod_raw: Option<u32>,
    /// 实时广播 CoD 的 24-bit 十六进制字符串（如 `"0x2E4418"`，未读到为空串）。
    pub live_cod_hex: String,
    /// 实时广播的服务类别位（Bits 23..13）可读标签，便于诊断 Windows 附加服务位。
    pub live_service_flags: Vec<String>,
    /// 实时广播的主要设备类别（Major Device Class，5-bit）。
    pub live_cod_major: Option<u8>,
    /// 实时广播的次要设备类别（Minor Device Class，6-bit）。
    pub live_cod_minor: Option<u8>,
    /// 面向用户的硬件真实 CoD 中文描述。
    pub live_cod_label: String,
    /// 注册表目标与硬件当前实时广播不一致，需要重载蓝牙适配器或重启系统生效。
    pub pending_reload: bool,
    /// 是否存在首次修改前的原始配置备份（可用于一键恢复）。
    pub has_backup: bool,
}

impl Default for BluetoothCodStatusDto {
    fn default() -> Self {
        Self {
            configured_preset: CodProfilePreset::Default,
            reg_cod_major: None,
            reg_cod_type: None,
            live_cod_raw: None,
            live_cod_hex: String::new(),
            live_service_flags: Vec::new(),
            live_cod_major: None,
            live_cod_minor: None,
            live_cod_label: "未检测到蓝牙控制器".to_string(),
            pending_reload: false,
            has_backup: false,
        }
    }
}

/// 本机蓝牙无线电硬件与系统支持信息。
#[derive(Debug, Clone, Serialize)]
pub struct BluetoothAdapterInfoDto {
    /// 当前 Windows 版本是否支持 `AudioPlaybackConnection`（需 Build >= 19041）。
    pub os_supported: bool,
    /// 真实 Windows Build 号。
    pub os_build: u32,
    /// 是否检测到经典蓝牙硬件适配器。
    pub has_adapter: bool,
    /// 是否支持经典蓝牙（BR/EDR A2DP 必须）。
    pub classic_supported: bool,
    /// 蓝牙无线电开关状态：`"on"` | `"off"` | `"disabled"` | `"unavailable"` | `"unknown"`。
    pub radio_state: String,
    /// 本机蓝牙对外广播名称（通常即计算机名）。
    pub local_name: String,
    /// 本机蓝牙控制器 MAC 地址（`XX:XX:XX:XX:XX:XX`）。
    pub local_address: String,
    /// 是否允许外部设备发起传入连接。
    pub connectable: bool,
    /// 当前是否处于可被外部设备发现状态。
    pub discoverable: bool,
    /// 由 Submixr 开启的限时发现剩余秒数（0 表示未开启限时发现）。
    pub discoverable_remaining_secs: u32,
    /// 底层适配器异常信息。
    pub adapter_error: Option<String>,
}

impl Default for BluetoothAdapterInfoDto {
    fn default() -> Self {
        Self {
            os_supported: false,
            os_build: 0,
            has_adapter: false,
            classic_supported: false,
            radio_state: "unknown".to_string(),
            local_name: String::new(),
            local_address: String::new(),
            connectable: false,
            discoverable: false,
            discoverable_remaining_secs: 0,
            adapter_error: None,
        }
    }
}

/// 已配对且支持 A2DP 音频源（可向本机发送声音）的远程设备条目。
#[derive(Debug, Clone, Serialize)]
pub struct BluetoothSourceDeviceDto {
    /// Windows `DeviceInformation.Id`（即 `AudioPlaybackConnection` 目标 ID）。
    pub id: String,
    /// 远程设备友好名称。
    pub name: String,
    /// 系统层面是否启用该设备。
    pub is_enabled: bool,
    /// 运行态：`"idle"` | `"ready"` | `"connecting"` | `"connected"` | `"error"`。
    pub state: String,
    /// 是否为最近一次成功连接的设备。
    pub is_last_connected: bool,
    /// 最近一次连接或初始化错误说明。
    pub last_error: Option<String>,
}

/// 蓝牙音频接收子系统对外完整状态快照。
#[derive(Debug, Clone, Serialize)]
pub struct BluetoothSinkStatusDto {
    /// 蓝牙接收服务是否已激活。
    pub active: bool,
    /// 全局汇总状态：`"inactive"` | `"listening"` | `"connecting"` | `"streaming"` | `"unavailable"` | `"error"`。
    pub overall_state: String,
    /// 当前正在播放音频的远程设备 ID。
    pub connected_device_id: Option<String>,
    /// 当前正在播放音频的远程设备友好名称。
    pub connected_device_name: Option<String>,
    /// 已经在 WASAPI 确认的活动蓝牙播放端点。
    pub render_endpoint_id: Option<String>,
    /// Windows 多媒体角色的默认输出，可能与控制台角色不同。
    pub multimedia_endpoint_id: Option<String>,
    /// 本机蓝牙适配器信息。
    pub adapter: BluetoothAdapterInfoDto,
    /// 设备类别（CoD）伪装与硬件实时读回状态。
    pub cod: BluetoothCodStatusDto,
    /// 已配对可连接音频源设备列表。
    pub devices: Vec<BluetoothSourceDeviceDto>,
    /// 音频输出路由模式（当前 `"system_default"`，预留 `"matrix_feed"`）。
    pub output_routing_mode: String,
    /// Windows 原生 A2DP Sink 音频编码说明（系统栈硬编码仅支持 SBC）。
    pub codec_label: String,
    /// 最近一次全局操作错误。
    pub last_error: Option<String>,
}

impl BluetoothSinkStatusDto {
    pub fn with_session(mut self, sessions: &crate::session::SessionHandle) -> Self {
        self.render_endpoint_id = self.connected_device_id.as_deref()
            .and_then(|id| sessions.bluetooth_render_endpoint(id));
        self
    }
}

impl Default for BluetoothSinkStatusDto {
    fn default() -> Self {
        Self {
            active: false,
            overall_state: "inactive".to_string(),
            connected_device_id: None,
            connected_device_name: None,
            render_endpoint_id: None,
            multimedia_endpoint_id: None,
            adapter: BluetoothAdapterInfoDto::default(),
            cod: BluetoothCodStatusDto::default(),
            devices: Vec::new(),
            output_routing_mode: "system_default".to_string(),
            codec_label: "SBC（Windows 原生 A2DP Sink）".to_string(),
            last_error: None,
        }
    }
}
