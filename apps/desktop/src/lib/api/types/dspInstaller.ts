/**
 * 麦克风降噪、均衡器 DSP、设备配方与安装/卸载向导 DTO 类型定义。
 */

export interface MicChainStatus {
  running: boolean;
  reason: string | null;
  endpoint_id: string;
  endpoint_label: string;
  captured_frames: number;
  written_bytes: number;
  denoise_frames: number;
  dropped_frames: number;
  denoise_enabled: boolean;
  denoise_mix: number;
  last_vad: number;
}

export interface DspSettings {
  denoise_enabled: boolean;
  denoise_mix: number;
  vad_threshold: number;
  max_attenuation_db: number;
  eq_enabled: boolean;
  preamp_db: number;
  band_gains: number[];
  band_freqs: number[];
}

export interface ProfileSummary {
  name: string;
  is_builtin: boolean;
  description: string;
  rule_count: number;
  branch_count: number;
  denoise_mix: number;
  app_route_count: number;
  apply_routes: boolean;
  default_output_label: string | null;
  default_input_label: string | null;
  include_dsp: boolean;
  eq_enabled: boolean;
  updated_at_epoch_ms: number;
  detail_lines: string[];
}

export interface InstallerContext {
  mode: "install" | "uninstall";
  version: string;
  default_install_dir: string;
  existing_install_dir: string | null;
  existing_version: string | null;
  driver_payload_available: boolean;
  driver_installed: boolean;
  is_admin: boolean;
}

export interface UsbBootCheck {
  status: "ok" | "usb_boot" | "unknown";
  exit_code: number;
  summary: string;
  details: string[];
}

export interface RestorePointResult {
  ok: boolean;
  message: string;
}

export interface InstallRequest {
  install_dir: string;
  install_driver: boolean;
  risk_acknowledged: boolean;
  create_desktop_shortcut: boolean;
}

export interface UninstallRequest {
  uninstall_driver: boolean;
  risk_acknowledged: boolean;
  purge_config: boolean;
}

export interface InstallerProgressEvent {
  kind: "running" | "log" | "done" | "error";
  percent: number;
  step_title: string;
  message: string;
  driver_installed: boolean | null;
  warning: string | null;
}

export interface InstallerProgressSnapshot {
  seq: number;
  kind: "idle" | "running" | "log" | "done" | "error";
  percent: number;
  step_title: string;
  message: string;
  driver_installed: boolean | null;
  warning: string | null;
  logs: string[];
}
