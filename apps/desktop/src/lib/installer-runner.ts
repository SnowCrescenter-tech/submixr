/**
 * 安装 / 卸载向导进度归并状态与纯函数转换工具。
 */
import type { InstallerProgressEvent, InstallerProgressSnapshot } from "./api/types";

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
      message: "清理快捷方式、自启项与卸载注册表…",
      driver_installed: null,
      warning: null,
    },
    {
      kind: "done",
      percent: 100,
      step_title: "卸载完成",
      message: "Submixr 已从当前计算机移除。",
      driver_installed: false,
      warning: null,
    },
  ];
}
