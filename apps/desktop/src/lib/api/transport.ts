/**
 * Tauri IPC / 浏览器调试 Mock 分流传输层与滑块滚轮步长常量。
 */
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { isBrowserMock, mockInvoke } from "../mock-ipc";

/** 是否处于无 Tauri 注入的浏览器调试模式 */
export const BROWSER_MOCK = isBrowserMock();

/** 统一 IPC 调用入口：浏览器下自动切到 Mock，Tauri 内走真实 IPC */
export function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isBrowserMock()) {
    return mockInvoke<T>(cmd, args);
  }
  return tauriInvoke<T>(cmd, args);
}

// ---- 滑块滚轮微调步长（±2% 默认 / Shift ±1% 精细 / Ctrl ±5% 粗调）----

export const STEP_NORMAL = 0.02;
export const STEP_FINE = 0.01;
export const STEP_COARSE = 0.05;

/** 根据滚轮事件和修饰键计算增量步长 */
export function wheelStep(e: WheelEvent): number {
  const dir = e.deltaY < 0 ? 1 : -1;
  let mag = STEP_NORMAL;
  if (e.shiftKey) mag = STEP_FINE;
  if (e.ctrlKey) mag = STEP_COARSE;
  return dir * mag;
}
