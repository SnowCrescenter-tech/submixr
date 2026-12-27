//! 桌面端 IPC 对外序列化 DTO 定义（全端共用的纯数据结构）。

use serde::Serialize;

use crate::ipc::TelemetryStats;
use crate::state::{DspSettings, OnboardingStep};
use crate::wireless_battery::WirelessBatteryDto;

/// DSP 设置的前端镜像（serde）。
#[derive(Debug, Clone, Serialize)]
pub struct DspSettingsDto {
    /// 降噪开关。
    pub denoise_enabled: bool,
    /// 降噪干湿混度（0..=100）。
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0..=0.95）。
    pub vad_threshold: f32,
    /// 门控最大衰减（dB）。
    pub max_attenuation_db: f32,
    /// EQ 开关。
    pub eq_enabled: bool,
    /// 预放大（dB）。
    pub preamp_db: f32,
    /// 各段增益（dB）。
    pub band_gains: Vec<f32>,
    /// 各段频率（Hz）。
    pub band_freqs: Vec<f32>,
}

impl From<&DspSettings> for DspSettingsDto {
    fn from(s: &DspSettings) -> Self {
        Self {
            denoise_enabled: s.denoise_enabled,
            denoise_mix: s.denoise_mix,
            vad_threshold: s.vad_threshold,
            max_attenuation_db: s.max_attenuation_db,
            eq_enabled: s.eq_enabled,
            preamp_db: s.preamp_db,
            band_gains: s.band_gains.clone(),
            band_freqs: s.band_freqs.clone(),
        }
    }
}

/// 后端自报性能（验收用）。
#[derive(Debug, Clone, Serialize)]
pub struct PerfReport {
    /// 冷启动首帧 ms
    pub cold_start_ms: u64,
    /// 热窗 show() 耗时 us
    pub warm_show_us: u64,
    /// 抽屉是否展开
    pub drawer_expanded: bool,
    /// 浮窗状态
    pub popover_state: &'static str,
    /// 遥测计数
    pub telemetry: TelemetryStats,
    /// 首次配置耗时 ms（0 = 未完成）
    pub onboarding_ms: u64,
    /// 首次配置是否已完成
    pub onboarding_done: bool,
    /// 当前 onboarding 步骤
    pub onboarding_step: OnboardingStep,
}

/// 一个渲染用的设备选项（勾选列表）。
#[derive(Debug, Clone, Serialize)]
pub struct DeviceOption {
    /// 索引（路由表 branch index）
    pub index: usize,
    /// 显示名
    pub label: String,
    /// 端点 ID（判定在线）
    pub endpoint_id: String,
    /// 当前是否在线
    pub online: bool,
}

/// 单个已解析/期望目标的完整前后端 DTO。
#[derive(Debug, Clone, Serialize)]
pub struct AppTargetStatusDto {
    /// 物理设备端点 ID
    pub endpoint_id: String,
    /// 设备友好名
    pub label: String,
    /// 独立输出音量 0.0..=1.0
    pub gain: f32,
    pub muted: bool,
    /// 托盘按实际输出链路填写，镜像主设备和原生直出只支持会话音量。
    pub independent: bool,
    /// 独立延迟补偿 -150..=150 ms
    pub delay_ms: i32,
    /// 当前是否在线
    pub online: bool,
    /// 是否由全部目标离线触发的默认设备回退
    pub is_fallback: bool,
}

/// 一个渲染用的应用行（应用声音设置列表 / 网格 / 详情页通用）。
#[derive(Debug, Clone, Serialize)]
pub struct AppRow {
    /// 蓝牙接收仅控制独立会话，不通过宿主程序配置路由。
    pub is_bluetooth: bool,
    /// 同名手机重连时，音量控制只绑定到当前已识别的音源。
    pub bluetooth_device_id: Option<String>,
    /// 服务端稳定 hash（控音量用）
    pub hash: u32,
    /// exe 名
    pub exe_name: String,
    /// 去掉 `.exe` 后的友好展示名
    pub display_name: String,
    /// exe 名是否可读（管理员进程读不到 -> false）
    pub exe_readable: bool,
    /// 可执行文件完整路径
    pub exe_path: Option<String>,
    /// 提取并缓存的真实应用图标 DataURL（32x32 PNG）
    pub icon_data_url: Option<String>,
    /// 子会话数
    pub session_count: usize,
    /// 主会话进程 ID（0 = 管理员进程，无法通过 SetPersistedDefaultAudioEndpoint 定向）
    pub pid: u32,
    /// 该应用当前实际绑定的端点 ID（`None` = 跟随系统默认）
    pub routed_endpoint_id: Option<String>,
    /// 是否 Active
    pub active: bool,
    /// 是否已存在真实 WASAPI 会话（`false` 表示后台已选输出设备待机中，待发声后开放音量调节）
    pub has_session: bool,
    /// 会话状态标识：`"active"` | `"inactive"` | `"standby"`
    pub session_state: String,
    /// 端点级会话音量 0.0–1.0（总输入音量）
    pub session_volume: f32,
    /// 端点级静音
    pub session_muted: bool,
    /// 是否 Multi-Out（当前或期望输出 >= 2 台设备）
    pub multi_out: bool,
    /// `"default"` | `"single"` | `"multi"` | `"fallback"`
    pub route_mode: String,
    /// 多设备输出策略：`"virtual_cable"` | `"loopback_mirror"`
    pub multi_out_strategy: String,
    /// 占用的虚拟线缆索引（`None` = 未占虚拟线缆）
    pub assigned_cable: Option<usize>,
    /// 该应用当前实际发声的物理渲染端点 ID（由会话枚举获取）
    pub active_render_endpoint_id: Option<String>,
    /// 当前拷贝镜像实际激活的后端：`"process_loopback"` | `"device_loopback"` | `None`
    pub loopback_backend: Option<String>,
    /// 本机 Windows 版本是否支持进程级精准环回（Build >= 20348）
    pub process_loopback_supported: bool,
    /// 当前在线输出设备名称列表
    pub active_labels: Vec<String>,
    /// 当前已断开的期望设备名称列表
    pub offline_labels: Vec<String>,
    /// 当前生效目标（在线期望目标，或回退后的系统默认设备）
    pub effective_targets: Vec<AppTargetStatusDto>,
    /// 用户保存的全部期望目标（含断线离线设备）
    pub desired_targets: Vec<AppTargetStatusDto>,
    /// 是否发生部分断开或全断回退
    pub degraded: bool,
    /// 状态提示文案
    pub notice: Option<String>,
    /// 虚拟音频驱动当前是否就绪可用（用于前端准确区分单选拦截与多路等待驱动态）
    #[serde(default)]
    pub driver_ready: bool,
    /// 当前是否处于“已配置虚拟线缆多路，但等待虚拟音频驱动就绪”的状态
    #[serde(default)]
    pub waiting_driver: bool,
    /// 兼容字段：每个分路的增益
    pub branch_gains: Vec<BranchGain>,
}

/// 当前运行中的进程详情（供黑名单选择器展示图标、友好名与音频活跃状态）。
#[derive(Debug, Clone, Serialize)]
pub struct RunningProcessDto {
    /// 可执行文件名（如 `chrome.exe`、`NahimicSvc64.exe`）
    pub exe_name: String,
    /// 面向用户的友好软件名（优先 Win32 PE 元数据，失败回退去 `.exe` 后缀）
    pub display_name: String,
    /// 提取并缓存的 32x32 PNG 图标 DataURL（无权读取系统受保护进程路径时为 `None`）
    pub icon_data_url: Option<String>,
    /// 当前是否正在系统音频会话中活跃发声
    pub is_audio_active: bool,
}

/// 物理输出/输入端点条目（已排除 Submixr 自有虚拟设备）。
#[derive(Debug, Clone, Serialize)]
pub struct PhysicalDeviceDto {
    pub endpoint_id: String,
    pub friendly_name: String,
    pub format: String,
    pub container_id: String,
    pub is_default: bool,
}

/// 托盘左键浮窗中的单个活跃输出设备分组（设备主控 + 归属其下的应用列表）。
#[derive(Debug, Clone, Serialize)]
pub struct PopoverDeviceGroupDto {
    pub endpoint_id: String,
    pub friendly_name: String,
    pub is_default: bool,
    pub volume: f32,
    pub muted: bool,
    pub apps: Vec<AppRow>,
}

/// 托盘左键浮窗一次性聚合快照（活跃输出设备分组 + 下挂应用 + 底部极简闭麦状态）。
#[derive(Debug, Clone, Serialize)]
pub struct PopoverMixerSnapshotDto {
    /// 蓝牙实际输出不在物理设备列表中时，仍在蓝牙卡片中提供会话级调音。
    pub ungrouped_bluetooth: Option<AppRow>,
    pub default_output_id: Option<String>,
    pub all_outputs: Vec<PhysicalDeviceDto>,
    pub device_groups: Vec<PopoverDeviceGroupDto>,
    pub default_input_id: Option<String>,
    pub default_input_name: Option<String>,
    pub default_input_muted: bool,
    pub total_app_count: usize,
    pub custom_app_count: usize,
}

/// 实验性“音频设备管理”页面单台设备完整快照。
#[derive(Debug, Clone, Serialize)]
pub struct ManagedAudioDeviceDto {
    pub endpoint_id: String,
    /// `"render"` | `"capture"`
    pub flow: String,
    pub friendly_name: String,
    pub device_desc: String,
    pub container_id: String,
    /// `"active"` | `"disabled"` | `"unplugged"`
    pub state: String,
    pub format: String,
    pub volume: f32,
    pub muted: bool,
    pub is_default: bool,
    pub is_default_comm: bool,
    pub battery: Option<WirelessBatteryDto>,
}

/// 实验性“音频设备管理”页面枚举响应（含音频端点与未匹配到的其余无线外设电量）。
#[derive(Debug, Clone, Serialize)]
pub struct ManagedAudioDevicesResponse {
    pub flow: String,
    pub devices: Vec<ManagedAudioDeviceDto>,
    pub other_batteries: Vec<WirelessBatteryDto>,
    pub battery_updated_at_ms: u64,
    pub policy_config_available: bool,
}

/// 一个分路的增益。
#[derive(Debug, Clone, Serialize)]
pub struct BranchGain {
    /// 分路索引
    pub index: usize,
    /// 分路名
    pub label: String,
    /// 引擎级增益 0.0–1.0
    pub ratio: f64,
    /// 实际生效响度 = 会话音量 * 分路增益
    pub effective: f64,
    /// 延迟补偿 ms
    pub delay_ms: i32,
}

/// 一个物理输出设备（枚举结果）。
#[derive(Debug, Clone, Serialize)]
pub struct OutputDevice {
    /// 端点 ID
    pub endpoint_id: String,
    /// 友好名
    pub friendly_name: String,
    /// 混音格式描述
    pub format: String,
}

/// 一个音频端点的最小信息（输出/输入通用）。
#[derive(Serialize)]
pub struct EndpointItem {
    /// WASAPI 端点 ID（完整格式，含 `{0.0.0.00000000}.{guid}` 前缀）
    pub endpoint_id: String,
    /// 友好名（用户看到的设备名）
    pub friendly_name: String,
}

/// 系统音频控制能力探测结果。
#[derive(Serialize)]
pub struct SystemAudioSupport {
    /// `IPolicyConfig` 是否可用（决定能否切换默认设备）
    pub available: bool,
    /// 不可用时的原因
    pub reason: Option<String>,
}

/// 虚拟音频子系统状态（UI 用它决定多设备输出/虚拟麦克风是否可用）。
#[derive(Serialize)]
pub struct VirtualAudioStatusDto {
    /// 机器可读状态名
    pub status: String,
    /// 虚拟音频功能是否可用
    pub available: bool,
    /// 给用户看的说明
    pub message: String,
    /// 底层精确原因、错误码或缺失依赖详情
    pub detail: Option<String>,
    /// 是否可通过内置驱动脚本一键修复 UDE 节点
    pub repairable: bool,
    /// 当前已向 Windows 动态挂载的线缆条数
    pub cable_count: usize,
    /// 用户设定的动态扩展线缆数量上限
    pub max_cables: usize,
    /// 是否启用方案 B 按需动态伸缩模式
    pub dynamic_mode: bool,
    /// 服务端端口（仅 ready 时非零）
    pub port: u16,
}
