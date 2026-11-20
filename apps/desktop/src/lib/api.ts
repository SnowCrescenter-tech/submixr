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

export interface AppRow {
  hash: number;
  exe_name: string;
  exe_readable: boolean;
  session_count: number;
  /** 主会话进程 ID（按应用换设备要用）。为 0 表示读不到（管理员进程） */
  pid: number;
  /** 该应用当前被定向到的端点 ID（null = 跟随系统默认） */
  routed_endpoint_id: string | null;
  active: boolean;
  /** 端点级（只影响"原生那一份"） */
  session_volume: number;
  session_muted: boolean;
  multi_out: boolean;
  active_labels: string[];
  degraded: boolean;
  notice: string | null;
  branch_gains: BranchGain[];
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
  toggleDrawer: () => invoke<boolean>("toggle_drawer"),

  /** 刷新设备缓存（**会做一次 WASAPI 枚举**，只在抽屉打开/点刷新时调） */
  listDevices: () => invoke<DeviceOption[]>("list_devices"),
  /** 读设备缓存（零 WASAPI 开销，可高频调用） */
  listDevicesCached: () => invoke<DeviceOption[]>("list_devices_cached"),
  listApps: () => invoke<AppRow[]>("list_apps"),
  enumerateOutputs: () => invoke<OutputDevice[]>("enumerate_outputs"),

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
