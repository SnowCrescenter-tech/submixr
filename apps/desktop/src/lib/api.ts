/**
 * IPC 封装与类型定义统一门面（与 `src-tauri` 命令一一对应，具体实现已按领域拆分至 `./api/`）。
 */
export * from "./api/types";
export {
  BROWSER_MOCK,
  STEP_NORMAL,
  STEP_FINE,
  STEP_COARSE,
  wheelStep,
} from "./api/transport";

import { bluetoothSinkApi } from "./api/domains/bluetoothSink";
import { dspProfilesApi } from "./api/domains/dspProfiles";
import { installerApi, onboardingApi } from "./api/domains/onboardingInstaller";
import { routingApi } from "./api/domains/routing";
import { settingsOpsApi } from "./api/domains/settingsOps";
import { systemAudioApi } from "./api/domains/systemAudio";
import { windowPerfApi } from "./api/domains/windowPerf";

export const api = {
  ...windowPerfApi,
  ...systemAudioApi,
  ...routingApi,
  ...settingsOpsApi,
  ...dspProfilesApi,
  ...bluetoothSinkApi,
  ...onboardingApi,
  ...installerApi,
};
