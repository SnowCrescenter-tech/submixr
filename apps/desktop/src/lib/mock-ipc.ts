/**
 * 浏览器调试与无头截图审查专用 Mock IPC 分发入口（具体实现拆分子模块在 `./mock-ipc/`）。
 */
import { handleBluetoothSinkMock } from "./mock-ipc/handlers/bluetoothSink";
import { handleDspProfilesAndInstallerMock } from "./mock-ipc/handlers/dspProfilesInstaller";
import { handleRoutingMock } from "./mock-ipc/handlers/routing";
import { handleSettingsOpsMock } from "./mock-ipc/handlers/settingsOps";
import { handleWindowAndSysAudioMock } from "./mock-ipc/handlers/windowSysAudio";
import { initMockBrowserEnvironment, mockStore, UNHANDLED } from "./mock-ipc/state";

if (isBrowserMock()) {
  initMockBrowserEnvironment();
}

const HANDLERS = [
  handleWindowAndSysAudioMock,
  handleRoutingMock,
  handleSettingsOpsMock,
  handleDspProfilesAndInstallerMock,
  handleBluetoothSinkMock,
];

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  mockStore.calls.push({ cmd, args });
  await new Promise((r) => setTimeout(r, 6));

  for (const handler of HANDLERS) {
    const result = handler(cmd, args);
    if (result !== UNHANDLED) {
      return result as T;
    }
  }

  console.warn(`[mock] 未实现: ${cmd}`);
  return undefined as T;
}

export function isBrowserMock(): boolean {
  return !(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}
