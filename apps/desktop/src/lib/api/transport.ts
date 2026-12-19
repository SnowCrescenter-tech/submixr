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

export { STEP_NORMAL, STEP_FINE, STEP_COARSE, wheelStep } from "../utils/volume";
