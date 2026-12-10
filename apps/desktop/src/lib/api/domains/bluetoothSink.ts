/**
 * 蓝牙音频接收（A2DP Sink）与设备类别伪装 IPC 调用封装。
 */
import { invoke } from "../transport";
import type { AppSettings, BluetoothSinkStatus, CodProfilePreset } from "../types";

export const bluetoothSinkApi = {
  getBtSinkStatus: () => invoke<BluetoothSinkStatus>("get_bt_sink_status"),

  setBtSinkActive: (active: boolean) =>
    invoke<BluetoothSinkStatus>("set_bt_sink_active", { active }),

  setBtDiscoverable: (discoverable: boolean, durationSecs?: number) =>
    invoke<BluetoothSinkStatus>("set_bt_discoverable", {
      discoverable,
      durationSecs: durationSecs ?? null,
    }),

  refreshBtSinkDevices: () => invoke<BluetoothSinkStatus>("refresh_bt_sink_devices"),

  connectBtSinkDevice: (deviceId: string) =>
    invoke<BluetoothSinkStatus>("connect_bt_sink_device", { deviceId }),

  disconnectBtSinkDevice: (deviceId: string) =>
    invoke<BluetoothSinkStatus>("disconnect_bt_sink_device", { deviceId }),

  reconnectBtSinkStream: () =>
    invoke<BluetoothSinkStatus>("reconnect_bt_sink_stream"),

  setBtSinkPreferences: (autoDiscover: boolean, autoReconnect: boolean) =>
    invoke<AppSettings>("set_bt_sink_preferences", { autoDiscover, autoReconnect }),

  openBtSystemSettings: () => invoke<void>("open_bt_system_settings"),

  openBtAboutSettings: () => invoke<void>("open_bt_about_settings"),

  applyBtCodPreset: (preset: CodProfilePreset, reloadAdapter: boolean) =>
    invoke<BluetoothSinkStatus>("apply_bt_cod_preset", { preset, reloadAdapter }),

  recoverBtAdapter: () => invoke<BluetoothSinkStatus>("recover_bt_adapter"),
};
