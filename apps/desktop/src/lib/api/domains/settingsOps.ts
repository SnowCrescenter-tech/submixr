/**
 * 全局设置、日志诊断、开机自启/提权、全局快捷键、驱动修复与矩阵状态 IPC 调用。
 */
import { invoke } from "../transport";
import type {
  AppSettings,
  DebugLogInfo,
  DebugLogLevel,
  DriverHealth,
  HotkeyStatus,
  MatrixStatus,
  RunningProcess,
  StartupStatus,
  VirtualAudioStatus,
} from "../types";

export const settingsOpsApi = {
  getDebugLogInfo: () => invoke<DebugLogInfo>("get_debug_log_info"),
  setDebugLogging: (enabled: boolean) => invoke<DebugLogInfo>("set_debug_logging", { enabled }),
  setDebugLogLevel: (level: DebugLogLevel) => invoke<DebugLogInfo>("set_debug_log_level", { level }),
  exportDiagnosticReport: () => invoke<string>("export_diagnostic_report"),
  getDriverHealth: () => invoke<DriverHealth>("get_driver_health"),
  retryVirtualAudio: () => invoke<VirtualAudioStatus>("retry_virtual_audio"),
  repairVirtualDriver: () => invoke<VirtualAudioStatus>("repair_virtual_driver"),
  getVirtualAudioStatus: () => invoke<VirtualAudioStatus>("get_virtual_audio_status"),
  openDebugLogDir: () => invoke<void>("open_debug_log_dir"),
  clearDebugLogs: () => invoke<DebugLogInfo>("clear_debug_logs"),
  appendFrontendLog: (
    level: "ERROR" | "WARN" | "INFO" | "DEBUG" | "TRACE",
    module: string,
    message: string,
  ) => invoke<void>("append_frontend_log", { level, module, message }),

  getAppVersion: () => invoke<string>("get_app_version"),
  getAppSettings: () => invoke<AppSettings>("get_app_settings"),
  setAppsViewMode: (mode: "list" | "grid") => invoke<AppSettings>("set_apps_view_mode", { mode }),
  setEngineSettings: (bufferProfile: "low" | "balanced" | "stable", virtualCableCount: number) =>
    invoke<AppSettings>("set_engine_settings", { bufferProfile, virtualCableCount }),
  setExperimentalBtSink: (enabled: boolean) =>
    invoke<AppSettings>("set_experimental_bt_sink", { enabled }),
  setExperimentalAudioDevices: (enabled: boolean) =>
    invoke<AppSettings>("set_experimental_audio_devices", { enabled }),
  getMatrixStatus: () => invoke<MatrixStatus>("get_matrix_status"),
  getStartupStatus: () => invoke<StartupStatus>("get_startup_status"),
  setStartupConfig: (enabled: boolean, runAsAdmin: boolean, delaySecs: number) =>
    invoke<StartupStatus>("set_startup_config", { enabled, runAsAdmin, delaySecs }),
  restartAsAdmin: (tab?: "apps" | "settings") =>
    invoke<void>("restart_as_admin", { tab: tab ?? "settings" }),
  getHotkeyStatus: () => invoke<HotkeyStatus>("get_hotkey_status"),
  setHotkeys: (micMute: string, outMute: string) =>
    invoke<HotkeyStatus>("set_hotkeys", { micMute, outMute }),
  setHotkeysSuspended: (suspended: boolean) =>
    invoke<void>("set_hotkeys_suspended", { suspended }),
  // 空结果表示有自定义路由，后端尚未修改任何配置。
  addBlacklistedApp: (exeName: string, confirmed = false) =>
    invoke<{ settings: AppSettings; undo_id: number } | null>("add_blacklisted_app", { exeName, confirmed }),
  removeBlacklistedApp: (exeName: string, undoId?: number) =>
    invoke<AppSettings>("remove_blacklisted_app", { exeName, undoId }),
  clearBlacklistedApps: () => invoke<AppSettings>("clear_blacklisted_apps"),
  listRunningProcessNames: () => invoke<string[]>("list_running_process_names"),
  listRunningProcesses: () => invoke<RunningProcess[]>("list_running_processes"),
};
