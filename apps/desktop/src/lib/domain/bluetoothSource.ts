import type { AppRow, BluetoothSinkStatus } from "../api/types";

/** 连接建立通常早于音频会话，不能用同名设备或默认输出代替尚未出现的音源。 */
export function isCurrentSource(
  app: AppRow | null,
  status: BluetoothSinkStatus | null,
): app is AppRow {
  return Boolean(app?.is_bluetooth && app.has_session && status?.overall_state === "streaming"
    && status.connected_device_id && app.bluetooth_device_id === status.connected_device_id);
}

export function bluetoothIssue(status: BluetoothSinkStatus | null): string | null {
  if (!status) return null;
  const adapter = status.adapter;
  if (adapter.adapter_error) return adapter.adapter_error;
  if (!adapter.os_supported) return "当前系统不支持蓝牙音频接收";
  if (!adapter.has_adapter) return "未检测到蓝牙适配器";
  if (!adapter.classic_supported) return "当前适配器不支持经典蓝牙音频";
  if (adapter.radio_state === "off" || adapter.radio_state === "disabled") return "请先开启系统蓝牙";
  if (adapter.radio_state === "unavailable" || status.overall_state === "unavailable") {
    return status.last_error || "蓝牙适配器暂不可用";
  }
  if (status.overall_state === "error") return status.last_error || "蓝牙音频连接失败，请重新连接";
  return null;
}
