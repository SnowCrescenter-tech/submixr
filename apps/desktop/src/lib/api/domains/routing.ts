/**
 * 应用音频会话控制、Per-App 多设备独立路由与兼容旧版分路 IPC 调用。
 */
import { invoke } from "../transport";
import type {
  AppRouteInfo,
  AppRow,
  AudioEngineStatus,
  DeviceOption,
  MultiOutStrategy,
  OutputDevice,
  PopoverAppCounts,
  PopoverMixerSnapshot,
  RouteResult,
  RouteSupport,
} from "../types";

export const routingApi = {
  /** 刷新设备缓存（会做一次 WASAPI 枚举） */
  listDevices: () => invoke<DeviceOption[]>("list_devices"),
  /** 读设备缓存（零 WASAPI 开销） */
  listDevicesCached: () => invoke<DeviceOption[]>("list_devices_cached"),
  /** 托盘浮窗轻量计数（零进程快照/图标解码开销） */
  getPopoverAppCounts: () => invoke<PopoverAppCounts>("get_popover_app_counts"),
  /** 托盘左键浮窗一次性聚合快照（活跃输出设备分组 + 下挂应用 + 底部极简闭麦状态） */
  getPopoverMixerSnapshot: () => invoke<PopoverMixerSnapshot>("get_popover_mixer_snapshot"),
  listApps: () => invoke<AppRow[]>("list_apps"),
  enumerateOutputs: () => invoke<OutputDevice[]>("enumerate_outputs"),
  refreshSessions: () => invoke<number>("refresh_sessions"),

  /** 为单个应用设置任意物理输出设备组合（空数组表示恢复跟随系统默认） */
  setAppCustomRoute: (exeName: string, pid: number | null, endpointIds: string[], expectedEndpointIds?: string[]) =>
    invoke<AppRow | null>("set_app_custom_route", { exeName, pid, endpointIds, expectedEndpointIds }),
  /** 切换应用多设备策略（虚拟线缆隔离 / 拷贝镜像模式） */
  setAppRouteStrategy: (exeName: string, pid: number | null, strategy: MultiOutStrategy) =>
    invoke<AppRow | null>("set_app_route_strategy", { exeName, pid, strategy }),
  /** 调整应用在特定目标设备上的独立输出音量 (0.0..=1.0) */
  setAppTargetGain: (exeName: string, endpointId: string, gain: number) =>
    invoke<boolean>("set_app_target_gain", { exeName, endpointId, gain }),
  /** 分路静音独立于已保存的增益。 */
  setAppTargetMute: (exeName: string, endpointId: string, muted: boolean) =>
    invoke<boolean>("set_app_target_mute", { exeName, endpointId, muted }),
  /** 调整应用在特定目标设备上的独立延迟补偿 (-100..=100 ms) */
  setAppTargetDelay: (exeName: string, endpointId: string, delayMs: number) =>
    invoke<boolean>("set_app_target_delay", { exeName, endpointId, delayMs }),
  /** 重置单个应用为跟随系统默认 */
  resetAppRoute: (exeName: string, pid: number | null) =>
    invoke<boolean>("reset_app_route", { exeName, pid }),
  /** 清空全部应用自定义路由 */
  clearAllCustomRoutes: () => invoke<boolean>("clear_all_custom_routes"),

  /** 端点级：只影响“原生那一份” */
  setSessionVolume: (hash: number, volume: number) =>
    invoke<boolean>("set_session_volume", { hash, volume }),
  setSessionMute: (hash: number, mute: boolean) =>
    invoke<boolean>("set_session_mute", { hash, mute }),

  /** 兼容分路控制 */
  setBranchRatio: (index: number, ratio: number) =>
    invoke<boolean>("set_branch_ratio", { index, ratio }),
  setBranchDelay: (index: number, ms: number) =>
    invoke<boolean>("set_branch_delay", { index, ms }),
  setAppBranches: (exeName: string, branches: number[]) =>
    invoke<boolean>("set_app_branches", { exeName, branches }),
  effectiveGain: (hash: number, branch: number) =>
    invoke<number>("effective_gain", { hash, branch }),

  /** 定向路由与记忆 */
  routeApp: (pid: number, endpointId: string) =>
    invoke<RouteResult>("route_app", { pid, endpointId }),
  restoreAppRouting: (pid: number) => invoke<boolean>("restore_app_routing", { pid }),
  clearAllRouting: () => invoke<boolean>("clear_all_routing"),
  probeRouteSupport: () => invoke<RouteSupport>("probe_route_support"),
  getAppRoute: (exeName: string) => invoke<AppRouteInfo | null>("get_app_route", { exeName }),
  rememberAppRoute: (exeName: string, endpointId: string) =>
    invoke<boolean>("remember_app_route", { exeName, endpointId }),

  /** 数据面引擎诊断与恢复 */
  getAudioEngineStatus: () => invoke<AudioEngineStatus>("get_audio_engine_status"),
  setAudioTargets: (deviceIndices: number[]) =>
    invoke<boolean>("set_audio_targets", { deviceIndices }),
  restartAudioEngine: () => invoke<number>("restart_audio_engine"),
  retryFailedBranches: () => invoke<number>("retry_failed_branches"),
};
