/**
 * IPC 封装 + 类型定义（与 src-tauri 的 `#[tauri::command]` 一一对应）。
 *
 * 注意：所有类型都镜像 Rust 侧的 serde 输出，改 Rust 结构时这里必须同步。
 *
 * # 浏览器调试模式
 *
 * 界面是纯 Web（Svelte），但用 Tauri 窗口截图很麻烦（透明窗口 `PrintWindow` 全黑、
 * 屏幕抓取被其他窗口遮挡、`SetForegroundWindow` 受系统限制）。
 *
 * 所以在**没有 Tauri 注入**时（浏览器直开 `npm run dev` 的页面），
 * 自动切到 `mock-ipc` 的假数据 —— 这样能用无头浏览器截出干净、不受遮挡的图。
 *
 * **产品路径完全不受影响**：Tauri 里跑时 `__TAURI_INTERNALS__` 存在，走真实 IPC。
 */

import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { isBrowserMock, mockInvoke } from "./mock-ipc";

/** 统一入口：浏览器下走 mock，Tauri 下走真实 IPC */
function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isBrowserMock()) {
    return mockInvoke<T>(cmd, args);
  }
  return tauriInvoke<T>(cmd, args);
}

/** 是否处于浏览器调试模式（UI 可据此显示提示条） */
export const BROWSER_MOCK = isBrowserMock();

// ---- 类型（镜像 Rust DTO）----

export interface PerfReport {
  cold_start_ms: number;
  warm_show_us: number;
  drawer_expanded: boolean;
  popover_state: "hidden" | "collapsed" | "expanded";
  telemetry: { frames_sent: number; frames_taken: number; frames_overwritten: number };
  onboarding_ms: number;
  onboarding_done: boolean;
  onboarding_step: "Detecting" | "AskMultiOut" | "PickDevices" | "Enabling" | "Done";
}

export interface OutputDevice {
  endpoint_id: string;
  friendly_name: string;
  format: string;
}

export interface DeviceOption {
  index: number;
  label: string;
  endpoint_id: string;
  online: boolean;
}

export interface BranchGain {
  index: number;
  label: string;
  ratio: number;
  /** 实际生效响度 = 会话音量 × 分路增益 */
  effective: number;
  delay_ms: number;
}

export interface AppTargetStatus {
  endpoint_id: string;
  label: string;
  gain: number;
  delay_ms: number;
  online: boolean;
  is_fallback: boolean;
}

export interface AppRow {
  hash: number;
  exe_name: string;
  display_name: string;
  exe_readable: boolean;
  exe_path: string | null;
  icon_data_url: string | null;
  session_count: number;
  /** 主会话进程 ID（按应用换设备要用）。为 0 表示读不到（管理员进程） */
  pid: number;
  /** 该应用当前实际绑定的端点 ID（null = 跟随系统默认） */
  routed_endpoint_id: string | null;
  active: boolean;
  /** 端点级总输入音量 */
  session_volume: number;
  session_muted: boolean;
  multi_out: boolean;
  route_mode: "default" | "single" | "multi" | "fallback";
  assigned_cable: number | null;
  active_labels: string[];
  offline_labels: string[];
  effective_targets: AppTargetStatus[];
  desired_targets: AppTargetStatus[];
  degraded: boolean;
  notice: string | null;
  branch_gains: BranchGain[];
}

export interface PhysicalDevice {
  endpoint_id: string;
  friendly_name: string;
  format: string;
  container_id: string;
  is_default: boolean;
}

export type DebugLogLevel = "error" | "warn" | "info" | "debug" | "trace";

export interface AppSettings {
  onboarding_completed: boolean;
  apps_view_mode: "list" | "grid";
  virtual_cable_count: number;
  buffer_profile: "low" | "balanced" | "stable";
  denoise_enabled: boolean;
  denoise_mix: number;
  denoise_vad_threshold: number;
  denoise_max_attenuation_db: number;
  eq_enabled: boolean;
  preamp_db: number;
  band_gains: number[];
  startup_delay_secs: number;
  hotkey_mic_mute: string;
  hotkey_out_mute: string;
  glass_opacity: number;
  debug_logging: boolean;
  debug_log_level: DebugLogLevel;
}

export interface WindowFrameInfo {
  native_rounded: boolean;
  native_backdrop: boolean;
  backdrop: string;
  os_build: number;
}

export interface DebugLogInfo {
  enabled: boolean;
  level: DebugLogLevel;
  buffered_count: number;
  log_dir: string;
  current_file: string;
  file_count: number;
  total_bytes: number;
}

export interface DriverHealth {
  state:
    | "healthy"
    | "driver_missing"
    | "ude_node_missing"
    | "vhci_access_denied"
    | "vc_runtime_missing"
    | "usbip_tools_missing";
  healthy: boolean;
  installer_flag: boolean | null;
  service_registered: boolean;
  filter_service_registered: boolean;
  driver_files_present: boolean;
  vhci_interface_present: boolean;
  vhci_interface_path: string | null;
  vhci_accessible: boolean;
  vhci_open_error_code: number | null;
  vc_runtime_ok: boolean;
  missing_vc_dlls: string[];
  usbip_exe_path: string | null;
  usbip_tools_complete: boolean;
  devnode_available: boolean;
  summary: string;
  detail: string;
  repairable: boolean;
}

export interface StartupStatus {
  is_elevated: boolean;
  autostart_enabled: boolean;
  run_as_admin: boolean;
  delay_secs: number;
  backend: "task_admin" | "task_user" | "registry" | "none" | string;
  exe_path: string;
}

export interface HotkeyStatus {
  mic_mute: string;
  out_mute: string;
  mic_registered: boolean;
  out_registered: boolean;
  mic_error: string | null;
  out_error: string | null;
}

export interface MatrixPhysicalOut {
  endpoint_id: string;
  label: string;
  state: "starting" | "running" | "failed" | "stopped";
  error: string | null;
  feed_count: number;
  fill_ratio: number;
  buffer_latency_ms: number;
  underflows: number;
  overflows: number;
}

export interface MatrixStatus {
  running: boolean;
  buffer_ms: number;
  total_cables: number;
  active_cables: number;
  outputs: MatrixPhysicalOut[];
}

export interface InstallerContext {
  mode: "install" | "uninstall";
  version: string;
  default_install_dir: string;
  existing_install_dir: string | null;
  existing_version: string | null;
  driver_payload_available: boolean;
  driver_installed: boolean;
  is_admin: boolean;
}

export interface UsbBootCheck {
  status: "ok" | "usb_boot" | "unknown";
  exit_code: number;
  summary: string;
  details: string[];
}

export interface RestorePointResult {
  ok: boolean;
  message: string;
}

export interface InstallRequest {
  install_dir: string;
  install_driver: boolean;
  risk_acknowledged: boolean;
  create_desktop_shortcut: boolean;
}

export interface UninstallRequest {
  uninstall_driver: boolean;
  risk_acknowledged: boolean;
  purge_config: boolean;
}

export interface InstallerProgressEvent {
  kind: "running" | "log" | "done" | "error";
  percent: number;
  step_title: string;
  message: string;
  driver_installed: boolean | null;
  warning: string | null;
}

export interface InstallerProgressSnapshot {
  seq: number;
  kind: "idle" | "running" | "log" | "done" | "error";
  percent: number;
  step_title: string;
  message: string;
  driver_installed: boolean | null;
  warning: string | null;
  logs: string[];
}

// ---- 调用 ----

export const api = {
  getPerf: () => invoke<PerfReport>("get_perf"),

  /** 取最新电平帧（原始字节，无背压） */
  pollMeter: async (): Promise<ArrayBuffer> => {
    const res = await invoke<ArrayBuffer | number[]>("poll_meter");
    // Tauri v2 对 Response<Vec<u8>> 返回 ArrayBuffer；保险起见兼容数组
    if (res instanceof ArrayBuffer) return res;
    if (Array.isArray(res)) return new Uint8Array(res).buffer as ArrayBuffer;
    return new ArrayBuffer(0);
  },

  hidePopover: () => invoke<void>("hide_popover"),
  openWorkspace: (tab?: "apps" | "settings") =>
    invoke<boolean>("open_workspace", { tab: tab ?? "apps" }),
  getWorkspaceTab: () => invoke<"apps" | "settings">("get_workspace_tab"),
  closeWorkspace: () => invoke<void>("close_workspace"),
  minimizeWorkspace: () => invoke<void>("minimize_workspace"),
  setPopoverHeight: (height: number) => invoke<void>("set_popover_height", { height }),
  setMeterFocus: (outputId: string | null, inputId: string | null) =>
    invoke<void>("set_meter_focus", { outputId, inputId }),
  toggleDrawer: () => invoke<boolean>("toggle_drawer"),
  /** 读取操作系统应用主题（AppsUseLightTheme）："light" | "dark" */
  getSystemTheme: () => invoke<"light" | "dark">("get_system_theme"),
  /** 读取窗口 DWM 原生圆角与毛玻璃材质能力 */
  getWindowFrameInfo: () => invoke<WindowFrameInfo>("get_window_frame_info"),
  /** 切换主题时同步 DWM 沉浸色（深色/浅色 Acrylic 背景适配） */
  syncWindowBackdrop: (theme: "dark" | "light") =>
    invoke<WindowFrameInfo>("sync_window_backdrop", { theme }),
  /** 调整并持久化毛玻璃背景不透明度（0.35..=0.95） */
  setGlassOpacity: (opacity: number) => invoke<AppSettings>("set_glass_opacity", { opacity }),

  /** 调试日志查询、开关、等级设置、诊断导出与清理 */
  getDebugLogInfo: () => invoke<DebugLogInfo>("get_debug_log_info"),
  setDebugLogging: (enabled: boolean) => invoke<DebugLogInfo>("set_debug_logging", { enabled }),
  setDebugLogLevel: (level: DebugLogLevel) => invoke<DebugLogInfo>("set_debug_log_level", { level }),
  exportDiagnosticReport: () => invoke<string>("export_diagnostic_report"),
  getDriverHealth: () => invoke<DriverHealth>("get_driver_health"),
  retryVirtualAudio: () => invoke<VirtualAudioStatus>("retry_virtual_audio"),
  repairVirtualDriver: () => invoke<VirtualAudioStatus>("repair_virtual_driver"),
  openDebugLogDir: () => invoke<void>("open_debug_log_dir"),
  clearDebugLogs: () => invoke<DebugLogInfo>("clear_debug_logs"),
  appendFrontendLog: (
    level: "ERROR" | "WARN" | "INFO" | "DEBUG" | "TRACE",
    module: string,
    message: string,
  ) => invoke<void>("append_frontend_log", { level, module, message }),

  /** 拖动设备音量滑块结束时播放短促测试反馈音 */
  playVolumePreviewTone: (endpointId: string | null) =>
    invoke<boolean>("play_volume_preview_tone", { endpointId }),

  /** 枚举全部物理输出设备（已屏蔽 Submixr 自有虚拟设备） */
  listPhysicalOutputs: () => invoke<PhysicalDevice[]>("list_physical_outputs"),
  /** 枚举全部物理输入设备（已屏蔽 Submixr 自有虚拟麦） */
  listPhysicalInputs: () => invoke<PhysicalDevice[]>("list_physical_inputs"),
  /** 刷新设备缓存（**会做一次 WASAPI 枚举**，只在抽屉打开/点刷新时调） */
  listDevices: () => invoke<DeviceOption[]>("list_devices"),
  /** 读设备缓存（零 WASAPI 开销，可高频调用） */
  listDevicesCached: () => invoke<DeviceOption[]>("list_devices_cached"),
  listApps: () => invoke<AppRow[]>("list_apps"),
  enumerateOutputs: () => invoke<OutputDevice[]>("enumerate_outputs"),

  /** 为单个应用设置任意物理输出设备组合（空数组 = 恢复跟随系统默认） */
  setAppCustomRoute: (exeName: string, pid: number | null, endpointIds: string[]) =>
    invoke<AppRow | null>("set_app_custom_route", { exeName, pid, endpointIds }),
  /** 调整应用在特定目标设备上的独立输出音量 (0.0..=1.0) */
  setAppTargetGain: (exeName: string, endpointId: string, gain: number) =>
    invoke<boolean>("set_app_target_gain", { exeName, endpointId, gain }),
  /** 调整应用在特定目标设备上的独立延迟补偿 (-100..=100 ms) */
  setAppTargetDelay: (exeName: string, endpointId: string, delayMs: number) =>
    invoke<boolean>("set_app_target_delay", { exeName, endpointId, delayMs }),
  /** 重置单个应用为跟随系统默认 */
  resetAppRoute: (exeName: string, pid: number | null) =>
    invoke<boolean>("reset_app_route", { exeName, pid }),
  /** 清空全部应用自定义路由 */
  clearAllCustomRoutes: () => invoke<boolean>("clear_all_custom_routes"),

  /** 全局持久化设置读取与写入 */
  getAppSettings: () => invoke<AppSettings>("get_app_settings"),
  setAppsViewMode: (mode: "list" | "grid") => invoke<AppSettings>("set_apps_view_mode", { mode }),
  setEngineSettings: (bufferProfile: "low" | "balanced" | "stable", virtualCableCount: number) =>
    invoke<AppSettings>("set_engine_settings", { bufferProfile, virtualCableCount }),
  getMatrixStatus: () => invoke<MatrixStatus>("get_matrix_status"),
  getStartupStatus: () => invoke<StartupStatus>("get_startup_status"),
  setStartupConfig: (enabled: boolean, runAsAdmin: boolean, delaySecs: number) =>
    invoke<StartupStatus>("set_startup_config", { enabled, runAsAdmin, delaySecs }),
  restartAsAdmin: (tab?: "apps" | "settings") =>
    invoke<void>("restart_as_admin", { tab: tab ?? "settings" }),
  getHotkeyStatus: () => invoke<HotkeyStatus>("get_hotkey_status"),
  setHotkeys: (micMute: string, outMute: string) =>
    invoke<HotkeyStatus>("set_hotkeys", { micMute, outMute }),

  /** 端点级：只影响"原生那一份" */
  setSessionVolume: (hash: number, volume: number) =>
    invoke<boolean>("set_session_volume", { hash, volume }),
  setSessionMute: (hash: number, mute: boolean) =>
    invoke<boolean>("set_session_mute", { hash, mute }),

  /** 引擎级：各分路独立 */
  setBranchRatio: (index: number, ratio: number) =>
    invoke<boolean>("set_branch_ratio", { index, ratio }),
  setBranchDelay: (index: number, ms: number) =>
    invoke<boolean>("set_branch_delay", { index, ms }),
  setAppBranches: (exeName: string, branches: number[]) =>
    invoke<boolean>("set_app_branches", { exeName, branches }),

  // ---- M5：DSP（降噪 + 均衡器）----

  /** 读取 DSP 设置（打开面板时调一次）。 */
  getDspSettings: () => invoke<DspSettings>("get_dsp_settings"),

  /**
   * 设置降噪开关与混度。
   *
   * 注意 `enabled=false` 与 `mix=0` 语义不同：
   * - `enabled=false` → 不实例化模型，**零开销**
   * - `mix=0` → 仍跑模型（52µs/帧），只为滑块来回拖动时状态连续
   */
  setDenoise: (enabled: boolean, mix: number) =>
    invoke<DspSettings>("set_denoise", { enabled, mix }),
  /** 设置高级降噪参数（VAD 语音门控阈值 0..=0.95、最大衰减 dB 0..=40） */
  setDenoiseAdvanced: (vadThreshold: number, maxAttenuationDb: number) =>
    invoke<DspSettings>("set_denoise_advanced", { vadThreshold, maxAttenuationDb }),
  /** 仅向导：安装/卸载上下游 IPC */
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

  /** 设置均衡器开关与预放大。 */
  setEqEnabled: (enabled: boolean, preampDb: number) =>
    invoke<DspSettings>("set_eq_enabled", { enabled, preampDb }),

  /** 设置单段增益（滑块拖动时高频调用，后端只改一个 f32）。 */
  setEqBand: (index: number, gainDb: number) =>
    invoke<DspSettings>("set_eq_band", { index, gainDb }),

  /** 批量设置全部段增益（载入预置曲线）。 */
  setEqBands: (gains: number[]) => invoke<DspSettings>("set_eq_bands", { gains }),

  /** 载入 EqualizerAPO 配置，返回非阻塞警告列表。 */
  loadEqapoConfig: (text: string) => invoke<string[]>("load_eqapo_config", { text }),
  // ---- M9：配方管理 ----

  /** 列出全部配方（内置 + 用户保存） */
  listProfiles: () => invoke<ProfileSummary[]>("list_profiles"),

  /**
   * 应用配方。
   *
   * 返回值是**逐项读回结果**的文本（不是 Ok/Err），直接展示给用户。
   */
  applyProfile: (name: string) => invoke<string>("apply_profile", { name }),

  /** 保存当前状态为新配方，返回落盘路径 */
  saveProfile: (name: string) => invoke<string>("save_profile", { name }),

  /** 删除用户配方 */
  deleteProfile: (name: string) => invoke<void>("delete_profile", { name }),
  refreshSessions: () => invoke<number>("refresh_sessions"),

  // 首次配置
  onboardingBegin: () => invoke<void>("onboarding_begin"),
  onboardingStep: (step: "ask" | "pick" | "enable" | "done") =>
    invoke<void>("onboarding_step", { step }),
  onboardingFinish: () => invoke<number>("onboarding_finish"),
  onboardingCompleted: () => invoke<boolean>("onboarding_completed"),
  skipOnboarding: () => invoke<boolean>("skip_onboarding"),
  resetOnboarding: () => invoke<boolean>("reset_onboarding"),
  enableMultiOut: (deviceIndices: number[]) =>
    invoke<string[]>("enable_multi_out", { deviceIndices }),

  effectiveGain: (hash: number, branch: number) =>
    invoke<number>("effective_gain", { hash, branch }),

  // ---- M4：单应用定向路由（通路 B）----
  //
  // ⚠️ 关键语义（M4 实测确认，见 内部文档）：
  //    `SetPersistedDefaultAudioEndpoint` 是**持久化偏好**，
  //    不迁移已在播放的流，只影响该 exe 的**新会话**。
  //    UI 必须提示用户"正在播放的声音需重启应用后生效"，
  //    不能只写注册表然后假装切过去了。

  /** 把某应用定向到指定设备（写持久化偏好，不影响已在播放的流） */
  routeApp: (pid: number, endpointId: string) =>
    invoke<RouteResult>("route_app", { pid, endpointId }),

  /** 恢复某应用为"系统默认"（清除持久化偏好） */
  restoreAppRouting: (pid: number) => invoke<boolean>("restore_app_routing", { pid }),

  /** 清除所有应用的路由偏好（全局重置） */
  clearAllRouting: () => invoke<boolean>("clear_all_routing"),

  /** 查询通路 B 是否可用（双 IID 运行时试探结果） */
  probeRouteSupport: () => invoke<RouteSupport>("probe_route_support"),

  /** 读某应用记住的路由（设备记忆，PRD §7.2 第 3 条） */
  getAppRoute: (exeName: string) => invoke<AppRouteInfo | null>("get_app_route", { exeName }),

  /** 记录用户为某应用选择的设备（设备记忆） */
  rememberAppRoute: (exeName: string, endpointId: string) =>
    invoke<boolean>("remember_app_route", { exeName, endpointId }),

  // ---- M8：系统音频控制面 ----
  //
  // 这些命令让用户**在 Submixr 里完成**原本要去 Windows 声音设置做的事。
  //
  // ★ 所有 setter 都返回**读回值**，不是 void。
  //   M6 的教训：「日志说执行了 ≠ 真的执行了」。
  //   Windows 的 SetDefaultEndpoint 即使返回 S_OK 也可能没真生效
  //   （deviceId 格式不对时会静默失败），所以后端设完立即读回比对，
  //   把读回值透传给前端 —— UI 必须用它更新显示，不能自己猜。

  /** 列出全部活动输出端点（每次调用都重新枚举，不要放轮询） */
  listOutputEndpoints: () => invoke<EndpointItem[]>("list_output_endpoints"),
  /** 列出全部活动输入端点（麦克风） */
  listInputEndpoints: () => invoke<EndpointItem[]>("list_input_endpoints"),

  /** 读当前**系统**默认输出设备（在 Windows 设置里改了这里会跟上） */
  getDefaultOutput: () => invoke<string | null>("get_default_output"),
  /** 读当前**系统**默认输入设备 */
  getDefaultInput: () => invoke<string | null>("get_default_input"),

  /** 设系统默认输出设备，返回读回值（可直接用于更新 UI） */
  setDefaultOutput: (endpointId: string) =>
    invoke<string>("set_default_output", { endpointId }),
  /** 设系统默认输入设备，返回读回值 */
  setDefaultInput: (endpointId: string) =>
    invoke<string>("set_default_input", { endpointId }),

  /**
   * 设端点主音量（0.0–1.0），返回读回值。
   *
   * ⚠️ 拖动中必须防抖（建议 80ms）：每帧调用会以 60Hz 穿越 COM 边界。
   */
  setEndpointVolume: (endpointId: string, volume: number) =>
    invoke<number>("set_endpoint_volume", { endpointId, volume }),
  getEndpointVolume: (endpointId: string) =>
    invoke<number>("get_endpoint_volume", { endpointId }),

  /** 设端点静音，返回读回值 */
  setEndpointMute: (endpointId: string, mute: boolean) =>
    invoke<boolean>("set_endpoint_mute", { endpointId, mute }),
  getEndpointMute: (endpointId: string) =>
    invoke<boolean>("get_endpoint_mute", { endpointId }),

  /** 探测系统音频控制能力（不可用时 UI 要说明原因，不能静默灰显） */
  probeSystemAudio: () => invoke<SystemAudioSupport>("probe_system_audio"),

  // ---- P0-A：音频数据面（虚拟线缆 → 多台物理设备）----
  //
  // 这一组是「核心卖点是否真的在出声」的唯一观测入口。
  // 后端的数据流：虚拟线缆 playback_ring → FanoutEngine → 各物理设备渲染线程。

  /**
   * 读数据面实时状态。
   *
   * **零 WASAPI 开销**（只读原子量 + 已采好的快照），可以安全轮询。
   * `running=false` 时 `reason` 必然非空 —— UI 必须原样展示，不能只灰显。
   */
  getAudioEngineStatus: () => invoke<AudioEngineStatus>("get_audio_engine_status"),

  /**
   * 设置数据面要接哪些设备（勾选列表 → 真生效）。
   *
   * `deviceIndices` 与 `listDevices()` 的 `index` 同语义。
   * 会重建分支（`FanoutEngine` 的分支集合在创建时固定，crate 不动），
   * 因此有一次短暂断音；勾设备是低频操作，UI 可提示「正在切换」。
   *
   * 失败（`Err`）时必须原样展示 —— 尤其「全是自有虚拟设备」这一条：
   * 虚拟线缆再输出到虚拟线缆会自激振荡。
   */
  setAudioTargets: (deviceIndices: number[]) =>
    invoke<boolean>("set_audio_targets", { deviceIndices }),

  /** 重连数据面：重新枚举物理端点并全部接上，返回接了几条分支 */
  restartAudioEngine: () => invoke<number>("restart_audio_engine"),

  /**
   * 重试所有**失败**的分支（设备被独占等暂时性故障恢复后调这个）。
   *
   * 引擎只在有限次退避重试后就停手并标 `failed` —— 因为
   * `AUDCLNT_E_DEVICE_IN_USE` 可能是长期占用，自动无限重试只会白烧 CPU。
   * 用户刚关掉 OBS，点一下这个按钮比我们猜重试时机可靠。
   *
   * 返回重建后**仍失败**的分支数（0 = 全部恢复）。
   */
  retryFailedBranches: () => invoke<number>("retry_failed_branches"),

  // ---- M11：虚拟音频子系统状态 ----
  //
  // # 为什么这个必须暴露给 UI（此前前端从未调用，是真实缺口）
  //
  // 虚拟音频有 6 种状态，其中 4 种是**失败态**（驱动没装 / 挂载失败 /
  // 服务端起不来 / 还没启动）。用户如果看不到，就只能面对一个"点了没反应"
  // 或"没声音但不知道为什么"的界面。
  //
  // 后端 `VirtualAudioStatus::user_message()` 已经写好了**每种状态的人话说明**
  // （含"影响什么、不影响什么、该怎么办"），前端只要显示出来即可 ——
  // 不显示等于把这份工作白做了。
  getVirtualAudioStatus: () => invoke<VirtualAudioStatus>("get_virtual_audio_status"),

  // ---- M11：麦克风链路状态（降噪是否真的在跑）----
  //
  // # 为什么需要这个
  //
  // 降噪原本是"假开关"：`set_denoise` 只改字段，没有任何线程消费。
  // 接线后用户需要能确认它**真的在处理**，而不是又一次"看起来成功"。
  //
  // 判据：有物理麦时 `captured_frames` / `denoise_frames` 会持续增长。
  // 没有物理麦时 `running === false` 且 `reason` 非空。
  getMicChainStatus: () => invoke<MicChainStatus>("get_mic_chain_status"),
};

/** 一个音频端点（输出/输入通用） */
export interface EndpointItem {
  endpoint_id: string;
  friendly_name: string;
}

/** 系统音频控制能力 */
export interface SystemAudioSupport {
  /** `IPolicyConfig` 是否可用（决定能否切默认设备） */
  available: boolean;
  /** 不可用原因 —— 不能为 null 却 available=false */
  reason: string | null;
}

/**
 * 虚拟音频子系统状态，镜像 Rust 的 `VirtualAudioStatusDto`。
 *
 * 6 种状态里有 4 种是失败态。**`available === false` 时 `message` 必然非空**，
 * 且后端已经写好了"影响什么 / 不影响什么 / 该怎么办"，UI 直接展示即可。
 */
export interface VirtualAudioStatus {
  /** 机器可读状态名（前端按它分支配色/图标） */
  status:
    | "starting"
    | "ready"
    | "driver_missing"
    | "ude_node_missing"
    | "vhci_access_denied"
    | "vc_runtime_missing"
    | "usbip_tools_missing"
    | "attach_failed"
    | "server_failed"
    | "not_started"
    | "unknown";
  /** 虚拟音频功能是否可用 */
  available: boolean;
  /** 人话说明（不可用时必须说清原因与影响范围） */
  message: string;
  /** 底层具体故障详情、错误码或缺失库信息 */
  detail: string | null;
  /** 是否允许一键修复驱动节点 */
  repairable: boolean;
  /** 已挂载的线缆条数（方案 B 最少 1 条，按需扩容） */
  cable_count: number;
  /** 动态通道池上限 */
  max_cables: number;
  /** 是否启用按需动态伸缩模式 */
  dynamic_mode: boolean;
  /** 服务端端口（仅 ready 时非零） */
  port: number;
}

/**
 * 麦克风链路状态，镜像 Rust 的 `MicChainStatusDto`。
 *
 * `running === true` 时 `captured_frames` / `denoise_frames` 会持续增长 ——
 * 这是"降噪真的在处理声音"的直接证据，不是"开关打开了"。
 */
export interface MicChainStatus {
  /** 链路是否在跑（有物理麦且已启动） */
  running: boolean;
  /** 不可用原因（`running === false` 时可能非空） */
  reason: string | null;
  /** 使用的物理麦克风端点 ID */
  endpoint_id: string;
  /** 已捕获帧数 */
  captured_frames: number;
  /** 写入虚拟麦克风的字节数 */
  written_bytes: number;
  /** 已处理降噪帧数 */
  denoise_frames: number;
  /** 因主机未读取而丢弃的帧数（正常：没人在录音） */
  dropped_frames: number;
  /** 降噪开关 */
  denoise_enabled: boolean;
  /** 降噪混度 0..=100 */
  denoise_mix: number;
  /** 最近一帧 VAD 语音活动概率 0.0..=1.0 */
  last_vad: number;
}

/** 定向路由结果 */
export interface RouteResult {
  /** 是否写入成功 */
  ok: boolean;
  /** 是否发生了降级（用户选的设备不在线） */
  degraded: boolean;
  /** 实际使用的端点 */
  endpoint_id: string;
  /** 降级时，原本想要的设备名（UI 提示用） */
  wanted_label: string | null;
  /** 必须展示给用户的提示（持久化语义） */
  notice: string;
}

/** 通路 B 支持情况 */
export interface RouteSupport {
  available: boolean;
  iid: string | null;
  variant: string | null;
  /** 不可用时的原因（不能静默降级） */
  reason: string | null;
  /**
   * USB/IP 虚拟音频驱动是否已安装。
   *
   * `false` 时「同音源多设备输出」「虚拟麦克风降噪」不可用，
   * UI 必须**说明原因**（"需安装虚拟音频驱动"），不能只说"不可用"。
   *
   * 注意：单应用音量/静音、换设备、EQ **不依赖它**，全部可用。
   */
  usbip_driver_installed: boolean;
}

/** 某应用记住的路由 */
export interface AppRouteInfo {
  exe_name: string;
  endpoint_id: string;
  endpoint_label: string;
  /** 该设备当前是否在线 */
  online: boolean;
  /** 当前是否处于降级状态 */
  degraded: boolean;
}


/** DSP 设置（M5：降噪 + 均衡器），镜像 Rust 的 `DspSettingsDto`。 */
export interface DspSettings {
  /** 降噪开关。关闭时零开销（不实例化模型）。 */
  denoise_enabled: boolean;
  /** 降噪干湿混度 0..=100。100 = 全降噪。 */
  denoise_mix: number;
  /** VAD 语音门控阈值 0.0..=0.95 */
  vad_threshold: number;
  /** 门控静音最大衰减 0.0..=40.0 dB */
  max_attenuation_db: number;
  /** 均衡器开关。 */
  eq_enabled: boolean;
  /** 预放大（dB，-20..=20）。 */
  preamp_db: number;
  /** 各段增益（dB，-24..=24）。 */
  band_gains: number[];
  /** 各段中心频率（Hz），供 UI 画坐标轴。 */
  band_freqs: number[];
}

/** 配方摘要（M9），镜像 Rust 的 `ProfileSummary` */
export interface ProfileSummary {
  name: string;
  /** 内置预设不可删除 */
  is_builtin: boolean;
  /** 一句话描述，UI 悬停提示用 */
  description: string;
  rule_count: number;
  branch_count: number;
  denoise_mix: number;
}

// ---- P0-A：音频数据面 ----

/** 一个输出分支的实时状态，镜像 Rust 的 `AudioBranchStatusDto` */
export interface AudioBranchStatus {
  /** 分支索引（与 `drift_ratios` 同序） */
  index: number;
  /** 设备名（用户可见） */
  label: string;
  /** WASAPI 端点 ID */
  endpoint_id: string;
  /**
   * 生命周期状态。
   *
   * **`failed` 时绝不能显示成正常** —— 真机验收抓到过
   * 「日志写 8 条已启动、实际 7 条工作」的谎报。
   */
  state: "starting" | "running" | "failed" | "stopped";
  /** 失败原因（`state === "failed"` 时必然非空，含 HRESULT 的可执行解释） */
  error: string | null;
  /** 已尝试启动次数（说明"重试过但仍失败"） */
  attempts: number;
  /**
   * 该分支是否由「系统默认输出设备」推导而来（而非用户勾选）。
   *
   * 首次启动默认接 1 条系统默认设备。UI 可显示
   * 「正在送往：X（系统默认）」而不是让"透明一跳"变成黑箱。
   */
  is_default_derived: boolean;
  /** 该分支混音格式描述，如 `48000Hz/2ch/Float32(32bit)` */
  format: string;
  /**
   * 当前缓冲水位 0.0–1.0。
   *
   * PI 抗漂移的目标是 **0.5**。长期贴 0 = 供给不足（会听到断音），
   * 长期贴 1 = 设备消费慢（延迟上升）。
   */
  fill_ratio: number;
  /** 下溢次数（理想 0） */
  underflows: number;
  /** 上溢（丢弃）次数 */
  overflows: number;
  /** 已写入该分支的字节数 */
  written_bytes: number;
  /** 该分支已交给 WASAPI 的字节数 */
  consumed_bytes: number;
  /** 分路增益 0.0–1.0（UI 滑块值） */
  gain: number;
  /** 延迟补偿 ms（−100..+100） */
  delay_ms: number;
  /** 缓冲容量（字节） */
  capacity_bytes: number;
  /** 当前缓冲深度对应的延迟（毫秒） */
  buffer_latency_ms: number;
  /** 该分支渲染线程是否在跑（等价于 `state === "running"`） */
  running: boolean;
}

/**
 * 音频数据面状态，镜像 Rust 的 `AudioEngineStatusDto`。
 *
 * 判据：`ready_branches > 0 && branches[*].consumed_bytes > 0`
 * 才说明「虚拟线缆的话真的送到物理设备了」。
 */
export interface AudioEngineStatus {
  /** 引擎是否在跑（puller + 至少一条渲染线程） */
  running: boolean;
  /** 是否可用（当前等价于 running，留独立字段便于将来区分"空转"） */
  available: boolean;
  /** 不可用原因。**不可用时必然非空** —— UI 必须展示 */
  reason: string | null;
  /** 音源线缆名（`Submixr Virtual Audio 01`） */
  source_label: string;
  /** 音源播放口是否激活（主机是否在往里推数据） */
  source_active: boolean;
  /** 音源积压字节数（200ms 采样） */
  source_buffered: number;
  /** 音源累计读出字节数 */
  source_bytes_read: number;
  /** 音源欠载次数（读到 0 字节） */
  source_underruns: number;
  /** 引擎运行时长（秒） */
  uptime_secs: number;
  /** 各分支状态 */
  branches: AudioBranchStatus[];
  /**
   * **真正在出声**的分支数。
   *
   * UI 必须用 `ready_branches / branches.length` 表达就绪率，
   * 不能写"已启动 N 条" —— 那就是谎报。
   */
  ready_branches: number;
  /** 失败的分支数（UI 应显示重试按钮） */
  failed_branches: number;
  /**
   * 默认目标的选取依据：
   * - `system_default` —— 正常，就是系统默认输出设备
   * - `fallback_own_device` —— 系统默认是 Submixr 线缆，已退化到物理设备
   * - `fallback_no_default` —— 读不到系统默认，已退化
   */
  default_source: "system_default" | "fallback_own_device" | "fallback_no_default" | "none";
  /** 需要提示用户的说明（退化 / 恢复失败等；正常时为 null） */
  notice: string | null;
  /** 各分支 PI 补偿比例（1.0 ± 0.005） */
  drift_ratios: number[];
  /** 被排除的我们自己的虚拟设备数（防自激振荡的现场证据） */
  excluded_own: number;
  /** 因采样率/声道不匹配被跳过的端点数 */
  unsupported_format: number;
  /** 因超过上限未启用的端点数 */
  over_capacity: number;
}
// ---- 滑块滚轮微调（PRD §5.3：±2%，Shift ±1%，Ctrl ±5%）----

export const STEP_NORMAL = 0.02;
export const STEP_FINE = 0.01;
export const STEP_COARSE = 0.05;

export function wheelStep(e: WheelEvent): number {
  const dir = e.deltaY < 0 ? 1 : -1;
  let mag = STEP_NORMAL;
  if (e.shiftKey) mag = STEP_FINE;
  if (e.ctrlKey) mag = STEP_COARSE;
  return dir * mag;
}
