import type { BluetoothAudioDevice, ManagedAudioDevice } from "../api/types";

export interface DeviceRow {
  key: string;
  device?: ManagedAudioDevice;
  bluetooth?: BluetoothAudioDevice;
}

/** 只用系统给出的端点归属关联控制目标。名称与电量记录都可能重名。 */
export function audioDeviceRows(
  devices: ManagedAudioDevice[],
  paired: BluetoothAudioDevice[],
  byPeripheral: boolean,
): DeviceRow[] {
  const owners = new Map<string, BluetoothAudioDevice>();
  for (const item of paired) {
    for (const id of item.endpoint_ids) owners.set(id, item);
  }
  if (!byPeripheral) {
    return devices.map((device) => ({
      key: device.endpoint_id,
      device,
      bluetooth: owners.get(device.endpoint_id),
    }));
  }

  // 端点按系统默认角色排序。优先选择在线的播放端点，断开后以配对记录保留设备。
  const outputs = new Map<string, ManagedAudioDevice>();
  for (const device of devices) {
    const owner = owners.get(device.endpoint_id);
    if (!owner || device.flow !== "render") continue;
    const previous = outputs.get(owner.id);
    if (!previous || (previous.state !== "active" && device.state === "active")) {
      outputs.set(owner.id, device);
    }
  }
  return paired.map((bt) => ({ key: bt.id, bluetooth: bt, device: outputs.get(bt.id) }));
}
