/**
 * 应用会话、物理端点、Per-App 多设备路由与旧版数据面 DTO 类型定义。
 */

export interface OutputDevice {
  endpoint_id: string;
  friendly_name: string;
  format: string;
}

export interface DeviceOption {
  index: number;
  label: string;
  endpoint_id: string;
  online: boolean;
}

export interface PopoverAppCounts {
  total: number;
  custom: number;
}

export interface PopoverDeviceGroup {
  endpoint_id: string;
  friendly_name: string;
  is_default: boolean;
  volume: number;
  muted: boolean;
  apps: AppRow[];
}

export interface PopoverMixerSnapshot {
  ungrouped_bluetooth?: AppRow | null;
  default_output_id: string | null;
  all_outputs: PhysicalDevice[];
  device_groups: PopoverDeviceGroup[];
  default_input_id: string | null;
  default_input_name: string | null;
  default_input_muted: boolean;
  total_app_count: number;
  custom_app_count: number;
}

export interface BranchGain {
  index: number;
  label: string;
  ratio: number;
  /** 实际生效响度 = 会话音量 × 分路增益 */
  effective: number;
  delay_ms: number;
}

export interface AppTargetStatus {
  endpoint_id: string;
  label: string;
  gain: number;
  muted?: boolean;
  independent?: boolean;
  delay_ms: number;
  online: boolean;
  is_fallback: boolean;
}

export type MultiOutStrategy = "virtual_cable" | "loopback_mirror";

export type LoopbackBackend = "process_loopback" | "device_loopback";

export interface AppRow {
  is_bluetooth?: boolean;
  bluetooth_device_id?: string | null;
  hash: number;
  exe_name: string;
  display_name: string;
  exe_readable: boolean;
  exe_path: string | null;
  icon_data_url: string | null;
  session_count: number;
  /** 主会话进程 ID；0 表示管理员权限受限无法读取 */
  pid: number;
  /** 该应用当前实际绑定的端点 ID（null 表示跟随系统默认） */
  routed_endpoint_id: string | null;
  active: boolean;
  has_session: boolean;
  session_state: "active" | "inactive" | "standby";
  session_volume: number;
  session_muted: boolean;
  multi_out: boolean;
  route_mode: "default" | "single" | "multi" | "fallback";
  multi_out_strategy: MultiOutStrategy;
  assigned_cable: number | null;
  active_render_endpoint_id: string | null;
  loopback_backend: LoopbackBackend | null;
  process_loopback_supported: boolean;
  active_labels: string[];
  offline_labels: string[];
  effective_targets: AppTargetStatus[];
  desired_targets: AppTargetStatus[];
  degraded: boolean;
  notice: string | null;
  /** 虚拟音频驱动当前是否就绪可用 */
  driver_ready: boolean;
  /** 是否已配置虚拟线缆多路但正等待虚拟音频驱动就绪 */
  waiting_driver: boolean;
  branch_gains: BranchGain[];
}

export interface PhysicalDevice {
  endpoint_id: string;
  friendly_name: string;
  format: string;
  container_id: string;
  is_default: boolean;
}

export interface EndpointItem {
  endpoint_id: string;
  friendly_name: string;
}

export interface SystemAudioSupport {
  available: boolean;
  reason: string | null;
}

export type AudioDeviceFlow = "render" | "capture";
export type AudioDeviceState = "active" | "disabled" | "unplugged";
export type AudioDefaultRole = "default" | "communications" | "all";

export interface BatteryComponent {
  name: string;
  percent: number;
  charging: boolean;
  full: boolean;
}

export interface WirelessBatteryInfo {
  key: string;
  name: string;
  via: string;
  kind:
    | "headset"
    | "speaker"
    | "microphone"
    | "mouse"
    | "keyboard"
    | "gamepad"
    | "phone"
    | "other"
    | string;
  percent: number;
  detail: string;
  level_text: string;
  charging: boolean;
  full: boolean;
  asleep: boolean;
  vid: number;
  updated_at_epoch_ms?: number;
  batteries: BatteryComponent[];
}

/** 每台物理蓝牙外设只占一行，可同时关联媒体、通话和麦克风端点。 */
export interface BluetoothAudioDevice {
  id: string;
  name: string;
  container_id: string;
  endpoint_ids: string[];
  connected: boolean;
  can_connect: boolean;
  can_disconnect: boolean;
  is_headset: boolean;
}

export interface BluetoothAudioSnapshot {
  devices: BluetoothAudioDevice[];
  radio_available: boolean | null;
}

export interface ManagedAudioDevice {
  endpoint_id: string;
  flow: AudioDeviceFlow;
  friendly_name: string;
  device_desc: string;
  container_id: string;
  state: AudioDeviceState;
  format: string;
  volume: number;
  muted: boolean;
  is_default: boolean;
  is_default_comm: boolean;
  battery: WirelessBatteryInfo | null;
}

export interface ManagedAudioDevicesResponse {
  flow: AudioDeviceFlow;
  devices: ManagedAudioDevice[];
  other_batteries: WirelessBatteryInfo[];
  battery_updated_at_ms: number;
  policy_config_available: boolean;
}

export interface RouteResult {
  ok: boolean;
  degraded: boolean;
  endpoint_id: string;
  wanted_label: string | null;
  notice: string;
}

export interface RouteSupport {
  available: boolean;
  iid: string | null;
  variant: string | null;
  reason: string | null;
  usbip_driver_installed: boolean;
}

export interface AppRouteInfo {
  exe_name: string;
  endpoint_id: string;
  endpoint_label: string;
  online: boolean;
  degraded: boolean;
}

export interface AudioBranchStatus {
  index: number;
  label: string;
  endpoint_id: string;
  state: "starting" | "running" | "failed" | "stopped";
  error: string | null;
  attempts: number;
  is_default_derived: boolean;
  format: string;
  fill_ratio: number;
  underflows: number;
  overflows: number;
  written_bytes: number;
  consumed_bytes: number;
  gain: number;
  delay_ms: number;
  capacity_bytes: number;
  buffer_latency_ms: number;
  running: boolean;
}

export interface AudioEngineStatus {
  running: boolean;
  available: boolean;
  reason: string | null;
  source_label: string;
  source_active: boolean;
  source_buffered: number;
  source_bytes_read: number;
  source_underruns: number;
  uptime_secs: number;
  branches: AudioBranchStatus[];
  ready_branches: number;
  failed_branches: number;
  default_source: "system_default" | "fallback_own_device" | "fallback_no_default" | "none";
  notice: string | null;
  drift_ratios: number[];
  excluded_own: number;
  unsupported_format: number;
  over_capacity: number;
}
