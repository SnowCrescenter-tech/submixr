/**
 * 全局设置、性能窗口信息、自启权限、快捷键、驱动健康与矩阵状态 DTO 类型定义。
 */

export interface PerfReport {
  cold_start_ms: number;
  warm_show_us: number;
  drawer_expanded: boolean;
  popover_state: "hidden" | "collapsed" | "expanded";
  telemetry: { frames_sent: number; frames_taken: number; frames_overwritten: number };
  onboarding_ms: number;
  onboarding_done: boolean;
  onboarding_step: "Detecting" | "AskMultiOut" | "PickDevices" | "Enabling" | "Done";
}

export type DebugLogLevel = "error" | "warn" | "info" | "debug" | "trace";

export interface AppSettings {
  onboarding_completed: boolean;
  apps_view_mode: "list" | "grid";
  virtual_cable_count: number;
  buffer_profile: "low" | "balanced" | "stable";
  denoise_enabled: boolean;
  denoise_mix: number;
  denoise_vad_threshold: number;
  denoise_max_attenuation_db: number;
  eq_enabled: boolean;
  preamp_db: number;
  band_gains: number[];
  startup_delay_secs: number;
  hotkey_mic_mute: string;
  hotkey_out_mute: string;
  glass_opacity: number;
  debug_logging: boolean;
  debug_log_level: DebugLogLevel;
  blacklisted_apps: string[];
  /** 兼容旧版配置，以下两项不影响正式功能的显示和运行。 */
  experimental_bt_sink: boolean;
  experimental_audio_devices: boolean;
  bt_sink_enabled: boolean;
  bt_sink_auto_discover: boolean;
  bt_sink_auto_reconnect: boolean;
  bt_sink_last_device_id: string;
  bt_sink_cod_preset: string;
}

export interface WindowFrameInfo {
  native_rounded: boolean;
  native_backdrop: boolean;
  backdrop: string;
  os_build: number;
}

export interface DebugLogInfo {
  enabled: boolean;
  level: DebugLogLevel;
  buffered_count: number;
  log_dir: string;
  current_file: string;
  file_count: number;
  total_bytes: number;
}

export interface DriverHealth {
  state:
    | "healthy"
    | "driver_missing"
    | "ude_node_missing"
    | "vhci_access_denied"
    | "vc_runtime_missing"
    | "usbip_tools_missing";
  healthy: boolean;
  installer_flag: boolean | null;
  service_registered: boolean;
  filter_service_registered: boolean;
  driver_files_present: boolean;
  vhci_interface_present: boolean;
  vhci_interface_path: string | null;
  vhci_accessible: boolean;
  vhci_open_error_code: number | null;
  vc_runtime_ok: boolean;
  missing_vc_dlls: string[];
  usbip_exe_path: string | null;
  usbip_tools_complete: boolean;
  devnode_available: boolean;
  summary: string;
  detail: string;
  repairable: boolean;
}

export interface StartupStatus {
  is_elevated: boolean;
  autostart_enabled: boolean;
  run_as_admin: boolean;
  delay_secs: number;
  backend: "task_admin" | "task_user" | "registry" | "none" | string;
  exe_path: string;
}

export interface HotkeyStatus {
  mic_mute: string;
  out_mute: string;
  mic_registered: boolean;
  out_registered: boolean;
  mic_error: string | null;
  out_error: string | null;
}

export interface RunningProcess {
  exe_name: string;
  display_name: string;
  icon_data_url: string | null;
  is_audio_active: boolean;
}

export interface MatrixPhysicalOut {
  endpoint_id: string;
  label: string;
  state: "starting" | "running" | "failed" | "stopped";
  error: string | null;
  feed_count: number;
  fill_ratio: number;
  buffer_latency_ms: number;
  underflows: number;
  overflows: number;
}

export interface MatrixStatus {
  running: boolean;
  buffer_ms: number;
  total_cables: number;
  active_cables: number;
  outputs: MatrixPhysicalOut[];
}

export interface VirtualAudioStatus {
  status:
    | "starting"
    | "ready"
    | "driver_missing"
    | "ude_node_missing"
    | "vhci_access_denied"
    | "vc_runtime_missing"
    | "usbip_tools_missing"
    | "attach_failed"
    | "server_failed"
    | "not_started"
    | "unknown";
  available: boolean;
  message: string;
  detail: string | null;
  repairable: boolean;
  cable_count: number;
  max_cables: number;
  dynamic_mode: boolean;
  port: number;
}
