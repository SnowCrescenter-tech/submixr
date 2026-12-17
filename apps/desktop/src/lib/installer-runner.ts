/**
 * 安装 / 卸载向导进度归并状态与纯函数转换工具。
 */
import type {
  InstallerProgressEvent,
  InstallerProgressSnapshot,
  UsbBootCheck,
} from "./api/types";

export interface WizardProgressState {
  percent: number;
  stepTitle: string;
  currentMsg: string;
  logs: string[];
  finishError: string | null;
  finishWarning: string | null;
  finalDriverInstalled: boolean;
  finished: boolean;
}

/** 合并一条实时事件到向导进度状态 */
export function reduceProgressEvent(
  prev: WizardProgressState,
  ev: InstallerProgressEvent,
): WizardProgressState {
  const next: WizardProgressState = {
    ...prev,
    percent: ev.percent,
    stepTitle: ev.step_title,
    currentMsg: ev.message,
    finalDriverInstalled:
      ev.driver_installed !== null ? ev.driver_installed : prev.finalDriverInstalled,
    finishWarning: ev.warning ?? prev.finishWarning,
  };

  if (ev.message && ev.kind !== "done") {
    next.logs = [...prev.logs.slice(-199), `[${ev.percent}%] ${ev.message}`];
  }
  if (ev.kind === "done") {
    next.finished = true;
  } else if (ev.kind === "error") {
    next.finishError = ev.message;
    next.finished = true;
  }
  return next;
}

/** 合并轮询快照（用于事件丢失时的双保险同步） */
export function reduceProgressSnapshot(
  prev: WizardProgressState,
  snap: InstallerProgressSnapshot,
): WizardProgressState {
  const next: WizardProgressState = {
    ...prev,
    percent: snap.percent,
    stepTitle: snap.step_title,
    currentMsg: snap.message,
    finalDriverInstalled:
      snap.driver_installed !== null ? snap.driver_installed : prev.finalDriverInstalled,
    finishWarning: snap.warning ?? prev.finishWarning,
    logs:
      snap.logs.length > 0 && snap.logs.length >= prev.logs.length ? snap.logs : prev.logs,
  };

  if (snap.kind === "done") {
    next.finished = true;
  } else if (snap.kind === "error") {
    next.finishError = snap.message;
    next.finished = true;
  }
  return next;
}

/** 浏览器预览模式下生成演示用的安装/卸载事件序列 */
export function buildMockProgressEvents(
  target: "install" | "uninstall",
  installDir: string,
  installDriver: boolean,
): InstallerProgressEvent[] {
  if (target === "install") {
    return [
      {
        kind: "running",
        percent: 25,
        step_title: "正在复制程序文件",
        message: `写入目标目录 ${installDir}`,
        driver_installed: null,
        warning: null,
      },
      {
        kind: "running",
        percent: 60,
        step_title: "正在配置快捷方式",
        message: "创建开始菜单与桌面快捷方式…",
        driver_installed: null,
        warning: null,
      },
      {
        kind: "running",
        percent: 85,
        step_title: installDriver ? "正在部署虚拟音频驱动" : "收尾配置",
        message: installDriver ? "Microsoft WHQL 签名验证通过，挂载完成" : "已跳过虚拟驱动",
        driver_installed: installDriver,
        warning: null,
      },
      {
        kind: "done",
        percent: 100,
        step_title: "安装完成",
        message: "Submixr 已准备就绪。",
        driver_installed: installDriver,
        warning: null,
      },
    ];
  }

  return [
    {
      kind: "running",
      percent: 45,
      step_title: "正在移除组件与快捷方式",
      message: installDriver
        ? "卸载虚拟音频驱动并清理快捷方式与卸载注册表…"
        : "清理快捷方式、自启项与卸载注册表…",
      driver_installed: null,
      warning: null,
    },
    {
      kind: "done",
      percent: 100,
      step_title: "卸载完成",
      message: installDriver
        ? "Submixr 主程序及虚拟音频驱动已从您的电脑中安全移除。"
        : "Submixr 主程序已从您的电脑中安全移除。",
      driver_installed: false,
      warning: null,
    },
  ];
}

/**
 * 判断一条安装/卸载日志是否为异常或错误行，用于日志区柔和红色高亮。
 * 排除明确的“退出码 0 / 0 个错误”等正常语句，避免误报。
 */
export function isErrorLogLine(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed) return false;
  // 排除明确的正常退出码提示（且不含其他报错关键词）
  const normalized = trimmed.replace(/(?:退出码|exit\s*code)\s*[:=]?\s*0\b/gi, "");
  if (
    /(?:异常退出码|退出码\s*[:=]?\s*-?[1-9]\d*|失败|报错|异常|错误|无法|拒绝|中止|超时|缺失|未通过)/.test(
      normalized,
    )
  ) {
    return true;
  }
  return /\b(?:error|failed|failure|exception|fatal|denied|abort(?:ed)?|exit\s*code\s*[:=]?\s*-?[1-9]\d*)\b/i.test(
    normalized,
  );
}

/**
 * 将磁盘类型检测明细格式化为面向普通用户的清晰中文摘要。
 * 兼容后端已输出的中文摘要与原始 PowerShell 键值输出（如 `SystemDisk: BusType=NVMe, ...`）。
 */
export function formatUsbBootDetails(
  details: string[],
  status?: UsbBootCheck["status"],
): string[] {
  const cleaned = details
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !/^[-=_*#]{3,}$/.test(line));
  if (cleaned.length === 0) return [];

  // 若后端或 Mock 已提供结构化中文摘要，直接保留并去重
  if (cleaned.some((line) => line.startsWith("系统盘检测："))) {
    return Array.from(new Set(cleaned));
  }

  let busType: string | null = null;
  let model: string | null = null;
  const extras: string[] = [];

  for (const line of cleaned) {
    const busMatch = line.match(/(?:BusType(?:\s*\([^)]*\))?|InterfaceType)\s*[:=]\s*([^,;]+)/i);
    if (busMatch && !busType) {
      busType = busMatch[1].trim();
    }
    const modelMatch = line.match(/Model\s*[:=]\s*([^,;]+)/i);
    if (modelMatch && !model) {
      model = modelMatch[1].trim();
    }
    // 跳过纯底层键值行，其余可读说明保留
    const isRawKv =
      /^(?:SystemDisk|BusType|InterfaceType|IsSystem|IsBoot|Model|PartitionStyle)\b/i.test(line);
    if (!isRawKv) {
      extras.push(line);
    }
  }

  const out: string[] = [];
  if (status === "ok") {
    out.push(`系统盘检测：${busType ?? "内置"} 本地磁盘（校验通过）`);
  } else if (status === "usb_boot") {
    out.push(`系统盘检测：${busType ?? "USB"} 外置介质（已禁用虚拟驱动，仅支持基础版）`);
  } else {
    out.push(
      busType
        ? `系统盘检测：${busType}（无法确认系统盘类型，仅支持安装基础版）`
        : "系统盘检测：无法确认系统盘总线类型（仅支持安装基础版）",
    );
  }
  if (model) {
    out.push(`系统盘型号：${model}`);
  }
  for (const item of extras) {
    if (!out.includes(item)) out.push(item);
  }
  return out;
}
