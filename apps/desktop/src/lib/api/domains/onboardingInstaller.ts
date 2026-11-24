/**
 * 首次使用引导与自制安装/卸载向导 IPC 调用。
 */
import { invoke } from "../transport";
import type {
  InstallerContext,
  InstallerProgressSnapshot,
  InstallRequest,
  RestorePointResult,
  UninstallRequest,
  UsbBootCheck,
} from "../types";

export const onboardingApi = {
  onboardingBegin: () => invoke<void>("onboarding_begin"),
  onboardingStep: (step: "ask" | "pick" | "enable" | "done") =>
    invoke<void>("onboarding_step", { step }),
  onboardingFinish: () => invoke<number>("onboarding_finish"),
  onboardingCompleted: () => invoke<boolean>("onboarding_completed"),
  skipOnboarding: () => invoke<boolean>("skip_onboarding"),
  resetOnboarding: () => invoke<boolean>("reset_onboarding"),
  enableMultiOut: (deviceIndices: number[]) =>
    invoke<string[]>("enable_multi_out", { deviceIndices }),
};

export const installerApi = {
  installerGetContext: () => invoke<InstallerContext>("installer_get_context"),
  installerCheckUsbBoot: () => invoke<UsbBootCheck>("installer_check_usb_boot"),
  installerPickDirectory: (initialDir: string) =>
    invoke<string | null>("installer_pick_directory", { initialDir }),
  installerCreateRestorePoint: () => invoke<RestorePointResult>("installer_create_restore_point"),
  installerStartInstall: (request: InstallRequest) =>
    invoke<void>("installer_start_install", { request }),
  installerStartUninstall: (request: UninstallRequest) =>
    invoke<void>("installer_start_uninstall", { request }),
  installerGetProgress: () =>
    invoke<InstallerProgressSnapshot>("installer_get_progress"),
  installerOpenLogDir: () => invoke<void>("installer_open_log_dir"),
  installerLaunchAppAndExit: (launch: boolean) =>
    invoke<void>("installer_launch_app_and_exit", { launch }),
  installerClose: () => invoke<void>("installer_close"),
  installerMinimize: () => invoke<void>("installer_minimize"),
};
