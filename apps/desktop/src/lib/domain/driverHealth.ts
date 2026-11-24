/**
 * 虚拟音频驱动健康态解析与人类可读提示映射，供设置页与详情页共用。
 */
import type { DriverHealth, VirtualAudioStatus } from "../api/types";

export interface DriverStatusSummary {
  healthy: boolean;
  badgeCls: "chip-success" | "chip-info" | "chip-danger" | "chip-warning";
  badgeText: string;
  friendlyDesc: string;
  compactBannerText: string;
}

/** 综合运行期状态与静态驱动诊断生成徽标文案及用户可读说明 */
export function summarizeDriverStatus(
  virtualStatus: VirtualAudioStatus | null | undefined,
  driverHealth: DriverHealth | null | undefined,
): DriverStatusSummary {
  const healthy = Boolean(virtualStatus?.available || driverHealth?.healthy);

  if (healthy) {
    return {
      healthy: true,
      badgeCls: "chip-success",
      badgeText: "运行正常",
      friendlyDesc: "支持将单个应用的声音同时发送到多台输出设备。",
      compactBannerText: "",
    };
  }

  if (virtualStatus?.status === "starting") {
    return {
      healthy: false,
      badgeCls: "chip-info",
      badgeText: "正在启动",
      friendlyDesc: "正在初始化多设备音频支持，请稍候…",
      compactBannerText: "正在初始化多设备音频支持，请稍候…",
    };
  }

  if (
    virtualStatus?.status === "vc_runtime_missing" ||
    driverHealth?.state === "vc_runtime_missing"
  ) {
    return {
      healthy: false,
      badgeCls: "chip-danger",
      badgeText: "缺少运行库",
      friendlyDesc:
        "系统缺少必需的运行库组件，补充安装后即可启用多设备输出；单设备控音不受影响。",
      compactBannerText: "缺少运行库组件，多设备同播暂不可用；单设备切换不受影响。",
    };
  }

  if (
    virtualStatus?.status === "vhci_access_denied" ||
    driverHealth?.state === "vhci_access_denied"
  ) {
    return {
      healthy: false,
      badgeCls: "chip-warning",
      badgeText: "需要管理员权限",
      friendlyDesc:
        "当前权限无法访问多设备驱动，请以管理员身份运行或点击「一键修复」重试。",
      compactBannerText: "当前权限受限，多设备同播暂不可用；单设备切换不受影响。",
    };
  }

  const isMissingKind =
    virtualStatus?.status === "driver_missing" ||
    virtualStatus?.status === "ude_node_missing" ||
    virtualStatus?.status === "usbip_tools_missing" ||
    driverHealth?.state === "driver_missing" ||
    driverHealth?.state === "ude_node_missing" ||
    driverHealth?.state === "usbip_tools_missing";

  return {
    healthy: false,
    badgeCls: "chip-warning",
    badgeText: "需要修复",
    friendlyDesc: isMissingKind
      ? "多设备音频驱动未就绪，单设备切换与音量控制不受影响。"
      : virtualStatus?.message || "多设备输出暂不可用，单设备切换与音量控制不受影响。",
    compactBannerText: "多设备音频驱动未就绪，单设备切换不受影响。",
  };
}

/** 当顶部已知晓驱动异常横幅时，过滤底层同类重复报错文案 */
export function isDuplicateVirtualDriverError(
  errorMsg: string,
  virtualStatus: VirtualAudioStatus | null | undefined,
): boolean {
  const bannerActive = Boolean(
    virtualStatus && !virtualStatus.available && virtualStatus.status !== "starting",
  );
  return bannerActive && /虚拟|驱动|多设备|UDE|VHCI|usbip/i.test(errorMsg);
}
