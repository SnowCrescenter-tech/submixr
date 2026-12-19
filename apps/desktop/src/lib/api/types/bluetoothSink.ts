/**
 * 蓝牙音频接收（A2DP Sink）与设备类别（CoD）伪装 IPC 类型定义。
 */

export type CodProfilePreset =
  | "default"
  | "loudspeaker"
  | "headphones"
  | "wearable_headset";

export interface BluetoothCodStatus {
  configured_preset: CodProfilePreset;
  reg_cod_major: number | null;
  reg_cod_type: number | null;
  live_cod_raw: number | null;
  live_cod_hex: string;
  live_service_flags: string[];
  live_cod_major: number | null;
  live_cod_minor: number | null;
  live_cod_label: string;
  pending_reload: boolean;
  has_backup: boolean;
}

export interface BluetoothAdapterInfo {
  os_supported: boolean;
  os_build: number;
  has_adapter: boolean;
  classic_supported: boolean;
  radio_state: "on" | "off" | "disabled" | "unavailable" | "unknown" | string;
  local_name: string;
  local_address: string;
  connectable: boolean;
  discoverable: boolean;
  discoverable_remaining_secs: number;
  adapter_error: string | null;
}

export interface BluetoothSourceDevice {
  id: string;
  name: string;
  is_enabled: boolean;
  state: "idle" | "ready" | "connecting" | "connected" | "error" | string;
  is_last_connected: boolean;
  last_error: string | null;
}

export interface BluetoothSinkStatus {
  active: boolean;
  overall_state:
    | "inactive"
    | "listening"
    | "connecting"
    | "streaming"
    | "unavailable"
    | "error"
    | string;
  connected_device_id: string | null;
  connected_device_name: string | null;
  /** 当前蓝牙音源实际发声的 WASAPI 端点，未确认时为空。 */
  render_endpoint_id?: string | null;
  /** Windows 多媒体角色的默认播放端点。 */
  multimedia_endpoint_id?: string | null;
  adapter: BluetoothAdapterInfo;
  cod: BluetoothCodStatus;
  devices: BluetoothSourceDevice[];
  output_routing_mode: "system_default" | "matrix_feed" | string;
  codec_label: string;
  last_error: string | null;
}
