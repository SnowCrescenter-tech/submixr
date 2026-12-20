import type { AppRow, PhysicalDevice } from "../api";

/** 弹窗期间只保存目标标识，不复制增益或延迟，避免覆盖其他窗口的调音。 */
export function snapshotOutputs(app: AppRow) {
  return {
    ids: app.desired_targets.map((target) => target.endpoint_id),
    strategy: app.multi_out_strategy,
    pid: app.pid,
  };
}

export function outputOptions(app: AppRow, outputs: PhysicalDevice[]) {
  const rows = new Map(outputs.map((device) => [
    device.endpoint_id,
    { id: device.endpoint_id, name: device.friendly_name, online: true, isDefault: device.is_default },
  ]));
  // 已保存但未被本轮枚举发现的设备也需要可见，用户可保留它等重连。
  for (const target of app.desired_targets) {
    const id = target.endpoint_id;
    const row = rows.get(id);
    if (row) row.online = target.online;
    else rows.set(id, { id, name: target.label, online: false, isDefault: false });
  }
  return [...rows.values()];
}

export function validateSelection(
  app: AppRow,
  original: ReturnType<typeof snapshotOutputs>,
  selected: string[],
  outputs: PhysicalDevice[],
): string | null {
  if (!app.pid) return "当前没有权限更改此应用的输出设备。";
  if (original.pid !== app.pid || original.strategy !== app.multi_out_strategy ||
      original.ids.length !== app.desired_targets.length ||
      original.ids.some((id, i) => app.desired_targets[i].endpoint_id !== id)) {
    return "应用或输出配置已更改，请关闭后重新选择。";
  }
  if (selected.some((id) => !original.ids.includes(id) && !outputs.some((d) => d.endpoint_id === id))) {
    return "新增设备已断开，请取消勾选或等待重连。";
  }
  if (selected.length > 1 && app.multi_out_strategy === "virtual_cable" && !app.driver_ready) {
    return "虚拟音频驱动未就绪，请只选一台设备，或在详情页切换为拷贝镜像。";
  }
  return null;
}
