/**
 * Tauri IPC / 浏览器调试 Mock 分流传输层与滑块滚轮步长常量。
 */
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { isBrowserMock, mockInvoke } from "#mock-ipc";

declare const __SUBMIXR_ENABLE_MOCK__: boolean;

const MOCK_ENABLED = typeof __SUBMIXR_ENABLE_MOCK__ !== "undefined" && __SUBMIXR_ENABLE_MOCK__;

/** 是否处于无 Tauri 注入的浏览器调试模式（生产构建恒为 false） */
export const BROWSER_MOCK = MOCK_ENABLED && isBrowserMock();

/** 统一 IPC 调用入口：开发/审计浏览器下走 Mock，Tauri 内与生产包强制走真实 IPC */
export function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (BROWSER_MOCK) {
    return mockInvoke<T>(cmd, args);
  }
  if (
    typeof window === "undefined" ||
    !(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__
  ) {
    return Promise.reject(
      new Error(`未检测到桌面宿主桥接，无法执行 ${cmd}；请通过 Submixr 桌面程序启动。`),
    );
  }
  return tauriInvoke<T>(cmd, args);
}

export { STEP_NORMAL, STEP_FINE, STEP_COARSE, wheelStep } from "../utils/volume";
