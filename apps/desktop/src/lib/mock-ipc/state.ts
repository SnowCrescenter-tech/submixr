/**
 * 浏览器调试 Mock 状态仓库、URL 参数注入与场景钩子注册。
 */
import type {
  AppRow,
  AppSettings,
  AppTargetStatus,
  BluetoothSinkStatus,
  DebugLogInfo,
  DspSettings,
  HotkeyStatus,
  PerfReport,
  ProfileSummary,
  RouteSupport,
  StartupStatus,
  SystemAudioSupport,
  WindowFrameInfo,
} from "../api/types";
import {
  BT_MIC_ID,
  BT_SPEAKER_ID,
  buildInitialApps,
  type InternalApp,
  MOCK_PHYS_DEVICES,
  PHYS_A_ID,
  PHYS_B_ID,
  PHYS_C_ID,
  PHYS_D_ID,
} from "./fixtures/devices";

export const UNHANDLED = Symbol("UNHANDLED");

interface MockWindowHooks {
  __mockCalls?: Array<{ cmd: string; args: unknown }>;
  __mockAppsEmpty?: (empty: boolean) => void;
  __mockOnboardingOverride?: (completed: boolean) => void;
  __mockSetScenario?: (name: "normal" | "fallback" | "empty") => void;
}

export const mockStore = {
  nextHideId: 1,
  hidden: new Map<string, {
    id: number;
    route?: Pick<InternalApp, "desired" | "assigned_cable" | "strategy">;
  }>(),
  defaultOutId: PHYS_A_ID,
  defaultOutCommId: PHYS_B_ID,
  defaultInId: "{0.0.1.00000000}.{mic-usb}",
  defaultInCommId: "{0.0.1.00000000}.{mic-usb}",
  endpointStates: new Map<string, "active" | "disabled" | "unplugged">([
    [PHYS_A_ID, "active"],
    [PHYS_B_ID, "active"],
    [PHYS_C_ID, "active"],
    [PHYS_D_ID, "disabled"],
    [BT_SPEAKER_ID, "unplugged"],
    [BT_MIC_ID, "active"],
    ["{0.0.1.00000000}.{mic-usb}", "active"],
    ["{0.0.1.00000000}.{mic-array}", "active"],
  ]),
  endpointVols: new Map<string, number>([
    [PHYS_A_ID, 0.78],
    [PHYS_B_ID, 0.85],
    [PHYS_C_ID, 0.72],
    [PHYS_D_ID, 0.65],
    ["{0.0.1.00000000}.{mic-usb}", 0.9],
    ["{0.0.1.00000000}.{mic-array}", 0.75],
  ]),
  endpointMutes: new Map<string, boolean>(),
  apps: buildInitialApps() as InternalApp[],
  btSources: new Map<string, InternalApp>(),
  emptyOverride: false,
  failFirstAppRead: false,
  workspaceTab: "apps" as string,
  mockUdeMissingScenario: false,
  mockInstallerMode: "install" as "install" | "uninstall",
  mockUsbBootState: "ok" as "ok" | "usb_boot" | "unknown",
  mockInstallerDriverInstalled: false,
  mockThemeParam: null as "light" | "dark" | null,
  frameSeq: 0,
  calls: [] as Array<{ cmd: string; args: unknown }>,
  audioEngineTargets: [0, 1] as number[],
  dsp: {
    denoise_enabled: true,
    denoise_mix: 85,
    vad_threshold: 0.35,
    max_attenuation_db: 24.0,
    eq_enabled: true,
    preamp_db: 1.5,
    band_gains: [3, 2, 0.5, 0, -1, -1.5, 0, 1.5, 2.5, 3.5],
    band_freqs: [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
  } as DspSettings,
  settings: {
    onboarding_completed: true,
    apps_view_mode: "list",
    virtual_cable_count: 4,
    buffer_profile: "balanced",
    denoise_enabled: true,
    denoise_mix: 85,
    denoise_vad_threshold: 0.35,
    denoise_max_attenuation_db: 24.0,
    eq_enabled: true,
    preamp_db: 1.5,
    band_gains: [3, 2, 0.5, 0, -1, -1.5, 0, 1.5, 2.5, 3.5],
    startup_delay_secs: 0,
    hotkey_mic_mute: "",
    hotkey_out_mute: "",
    glass_opacity: 0.78,
    debug_logging: false,
    debug_log_level: "info",
    blacklisted_apps: [],
    experimental_bt_sink: false,
    experimental_audio_devices: false,
    bt_sink_enabled: false,
    bt_sink_auto_discover: true,
    bt_sink_auto_reconnect: true,
    bt_sink_last_device_id: "",
    bt_sink_cod_preset: "default",
  } as AppSettings,
  btSink: {
    active: false,
    overall_state: "inactive",
    connected_device_id: null,
    connected_device_name: null,
    adapter: {
      os_supported: true,
      os_build: 22631,
      has_adapter: true,
      classic_supported: true,
      radio_state: "on",
      local_name: "Submixr-PC",
      local_address: "",
      connectable: true,
      discoverable: false,
      discoverable_remaining_secs: 0,
      adapter_error: null,
    },
    cod: {
      configured_preset: "default",
      reg_cod_major: null,
      reg_cod_type: null,
      live_cod_raw: 0x2e0104,
      live_cod_hex: "0x2E0104",
      live_service_flags: ["Audio", "Rendering", "Capturing", "Networking"],
      live_cod_major: 1,
      live_cod_minor: 1,
      live_cod_label: "计算机（台式机）",
      pending_reload: false,
      has_backup: false,
    },
    devices: [],
    output_routing_mode: "system_default",
    codec_label: "SBC（Windows 原生 A2DP Sink）",
    last_error: null,
  } as BluetoothSinkStatus,
  debugLog: {
    enabled: false,
    level: "info",
    buffered_count: 14,
    log_dir: "C:\\Users\\Demo\\AppData\\Roaming\\Submixr\\logs",
    current_file: "C:\\Users\\Demo\\AppData\\Roaming\\Submixr\\logs\\submixr-20261124.log",
    file_count: 0,
    total_bytes: 0,
  } as DebugLogInfo,
  frameInfo: {
    native_rounded: false,
    native_backdrop: false,
    backdrop: "solid",
    os_build: 0,
  } as WindowFrameInfo,
  startup: {
    is_elevated: false,
    autostart_enabled: false,
    run_as_admin: false,
    delay_secs: 0,
    backend: "none",
    exe_path: "C:\\Program Files\\Submixr\\submixr-desktop.exe",
  } as StartupStatus,
  hotkeys: {
    mic_mute: "",
    out_mute: "",
    mic_registered: false,
    out_registered: false,
    mic_error: null,
    out_error: null,
  } as HotkeyStatus,
  perf: {
    cold_start_ms: 96,
    warm_show_us: 38,
    drawer_expanded: false,
    popover_state: "collapsed",
    telemetry: { frames_sent: 609, frames_taken: 609, frames_overwritten: 0 },
    onboarding_ms: 6.2,
    onboarding_done: true,
    onboarding_step: "Done",
  } as PerfReport,
  routeSupport: {
    available: true,
    iid: "ab3d4648-e242-459f-b02f-541c70306324",
    variant: "24H2+",
    reason: null,
    usbip_driver_installed: true,
  } as RouteSupport,
  sysAudio: { available: true, reason: null } as SystemAudioSupport,
  profiles: [
    {
      name: "深夜双设备观影",
      is_builtin: false,
      description: "默认 有线耳机 · 2 项应用路由 · 降噪 50%",
      rule_count: 0,
      branch_count: 2,
      denoise_mix: 50,
      app_route_count: 2,
      apply_routes: true,
      default_output_label: "有线头戴耳机 B",
      default_input_label: null,
      include_dsp: true,
      eq_enabled: false,
      updated_at_epoch_ms: 1796890000000,
      detail_lines: [
        "默认播放：有线头戴耳机 B",
        "Google Chrome [多路同播] -> 有线头戴耳机 B + 桌面音箱 A (80%)",
        "AI 降噪：开启 50%",
      ],
    },
    {
      name: "全局默认（还原纯净）",
      is_builtin: true,
      description: "清空全部应用自定义分流，关闭降噪与均衡器，恢复系统默认播放",
      rule_count: 0,
      branch_count: 0,
      denoise_mix: 0,
      app_route_count: 0,
      apply_routes: true,
      default_output_label: null,
      default_input_label: null,
      include_dsp: true,
      eq_enabled: false,
      updated_at_epoch_ms: 0,
      detail_lines: [
        "应用路由：清空全部自定义分流，所有应用跟随系统默认",
        "AI 降噪：关闭",
        "10 段均衡器：关闭",
      ],
    },
    {
      name: "语音开黑",
      is_builtin: true,
      description: "保留当前应用路由，开启 85% AI 麦克风降噪与语音门控",
      rule_count: 0,
      branch_count: 0,
      denoise_mix: 85,
      app_route_count: 0,
      apply_routes: false,
      default_output_label: null,
      default_input_label: null,
      include_dsp: true,
      eq_enabled: false,
      updated_at_epoch_ms: 0,
      detail_lines: [
        "应用路由：保持当前各应用路由不变",
        "AI 降噪：开启 85%（门控 0.30 / 衰减 24 dB）",
        "10 段均衡器：关闭",
      ],
    },
    {
      name: "纯音乐高保真",
      is_builtin: true,
      description: "保留当前应用路由，关闭麦克风降噪与均衡器，零额外麦克风处理开销",
      rule_count: 0,
      branch_count: 0,
      denoise_mix: 0,
      app_route_count: 0,
      apply_routes: false,
      default_output_label: null,
      default_input_label: null,
      include_dsp: true,
      eq_enabled: false,
      updated_at_epoch_ms: 0,
      detail_lines: [
        "应用路由：保持当前各应用路由不变",
        "AI 降噪：关闭",
        "10 段均衡器：关闭",
      ],
    },
  ] as ProfileSummary[],
};

/** 剥离括号驱动名（与后端 `app_routing::short_device_name` 保持一致）。 */
function stripDriverParens(label: string): string {
  const trimmed = label.trim();
  if (!trimmed) return "";
  if (trimmed.endsWith(")")) {
    const idx = trimmed.lastIndexOf("(");
    if (idx > 0) return trimmed.slice(0, idx).trim();
  }
  if (trimmed.endsWith("）")) {
    const idx = trimmed.lastIndexOf("（");
    if (idx > 0) return trimmed.slice(0, idx).trim();
  }
  return trimmed;
}

function formatShortDeviceGroup(labels: string[]): string {
  const shorts = labels.map(stripDriverParens).filter(Boolean);
  if (shorts.length === 0) return "目标设备";
  if (shorts.length === 1) return `「${shorts[0]}」`;
  return `「${shorts[0]}」等 ${shorts.length} 台设备`;
}

function formatShortActiveGroup(labels: string[]): string {
  const shorts = labels.map(stripDriverParens).filter(Boolean);
  if (shorts.length === 0) return "当前在线设备";
  if (shorts.length === 1) return `「${shorts[0]}」`;
  if (shorts.length === 2) return `「${shorts[0]}」与「${shorts[1]}」`;
  return `「${shorts[0]}」等 ${shorts.length} 台设备`;
}

export function resolveAppRow(a: InternalApp): AppRow {
  const driverReady = !mockStore.mockUdeMissingScenario;
  const defPhys =
    MOCK_PHYS_DEVICES.find((d) => d.endpoint_id === mockStore.defaultOutId) ?? MOCK_PHYS_DEVICES[0];
  if (a.desired.length === 0) {
    return {
      hash: a.hash,
      exe_name: a.exe_name,
      display_name: a.display_name,
      exe_readable: true,
      exe_path: a.exe_path,
      icon_data_url: a.icon_data_url,
      session_count: a.session_count,
      pid: a.pid,
      routed_endpoint_id: null,
      active: a.active,
      has_session: true,
      session_state: a.active ? "active" : "inactive",
      session_volume: a.session_volume,
      session_muted: a.session_muted,
      multi_out: false,
      route_mode: "default",
      multi_out_strategy: a.strategy ?? "virtual_cable",
      assigned_cable: null,
      active_render_endpoint_id: defPhys.endpoint_id,
      loopback_backend: null,
      process_loopback_supported: true,
      active_labels: [defPhys.friendly_name],
      offline_labels: [],
      effective_targets: [
        {
          endpoint_id: defPhys.endpoint_id,
          label: defPhys.friendly_name,
          gain: 1.0,
          delay_ms: 0,
          online: true,
          is_fallback: false,
        },
      ],
      desired_targets: [],
      degraded: false,
      notice: null,
      driver_ready: driverReady,
      waiting_driver: false,
      branch_gains: [],
    };
  }

  const effective_targets: AppTargetStatus[] = [];
  const offline_labels: string[] = [];
  const desired_targets: AppTargetStatus[] = [];

  for (const t of a.desired) {
    const dev = MOCK_PHYS_DEVICES.find((d) => d.endpoint_id === t.endpoint_id);
    const isOnline = !!dev && dev.online && !t.forceOffline;
    desired_targets.push({
      endpoint_id: t.endpoint_id,
      label: t.label,
      gain: t.gain,
      muted: t.muted ?? false,
      delay_ms: t.delay_ms,
      online: isOnline,
      is_fallback: false,
    });
    if (isOnline && dev) {
      effective_targets.push({
        endpoint_id: dev.endpoint_id,
        label: dev.friendly_name,
        gain: t.gain,
        muted: t.muted ?? false,
        delay_ms: t.delay_ms,
        online: true,
        is_fallback: false,
      });
    } else {
      offline_labels.push(t.label);
    }
  }

  if (effective_targets.length === 0) {
    const offlineSummary = formatShortDeviceGroup(offline_labels);
    const shortDef = stripDriverParens(defPhys.friendly_name);
    const fallbackNotice = shortDef
      ? `${offlineSummary}已断开，已暂切至默认输出「${shortDef}」，重连后自动恢复`
      : `${offlineSummary}已断开，已暂切至默认输出，重连后自动恢复`;
    return {
      hash: a.hash,
      exe_name: a.exe_name,
      display_name: a.display_name,
      exe_readable: true,
      exe_path: a.exe_path,
      icon_data_url: a.icon_data_url,
      session_count: a.session_count,
      pid: a.pid,
      routed_endpoint_id: null,
      active: a.active,
      has_session: true,
      session_state: a.active ? "active" : "inactive",
      session_volume: a.session_volume,
      session_muted: a.session_muted,
      multi_out: desired_targets.length >= 2,
      route_mode: "fallback",
      multi_out_strategy: a.strategy ?? "virtual_cable",
      assigned_cable: a.assigned_cable,
      active_render_endpoint_id: defPhys.endpoint_id,
      loopback_backend: null,
      process_loopback_supported: true,
      active_labels: [defPhys.friendly_name],
      offline_labels,
      effective_targets: [
        {
          endpoint_id: defPhys.endpoint_id,
          label: defPhys.friendly_name,
          gain: 1.0,
          delay_ms: 0,
          online: true,
          is_fallback: true,
        },
      ],
      desired_targets,
      degraded: true,
      notice: fallbackNotice,
      driver_ready: driverReady,
      waiting_driver: false,
      branch_gains: [],
    };
  }

  const degraded = offline_labels.length > 0;
  const notice = degraded
    ? `${formatShortDeviceGroup(offline_labels)}已断开，当前输出至${formatShortActiveGroup(effective_targets.map((e) => e.label))}，重连后自动恢复`
    : null;
  const routeMode = a.assigned_cable !== null || a.desired.length >= 2 ? "multi" : "single";
  const strategy = a.strategy ?? "virtual_cable";
  const waitingDriver = routeMode === "multi" && strategy === "virtual_cable" && !driverReady;

  return {
    hash: a.hash,
    exe_name: a.exe_name,
    display_name: a.display_name,
    exe_readable: true,
    exe_path: a.exe_path,
    icon_data_url: a.icon_data_url,
    session_count: a.session_count,
    pid: a.pid,
    routed_endpoint_id: effective_targets[0]?.endpoint_id ?? null,
    active: a.active,
    has_session: true,
    session_state: a.active ? "active" : "inactive",
    session_volume: a.session_volume,
    session_muted: a.session_muted,
    multi_out: desired_targets.length >= 2 || effective_targets.length >= 2,
    route_mode: routeMode,
    multi_out_strategy: strategy,
    assigned_cable: a.assigned_cable,
    active_render_endpoint_id: effective_targets[0]?.endpoint_id ?? defPhys.endpoint_id,
    loopback_backend:
      strategy === "loopback_mirror" && a.desired.length >= 2
        ? "process_loopback"
        : null,
    process_loopback_supported: true,
    active_labels: effective_targets.map((e) => e.label),
    offline_labels,
    effective_targets,
    desired_targets,
    degraded,
    notice,
    driver_ready: driverReady,
    waiting_driver: waitingDriver,
    branch_gains: effective_targets.map((t, index) => ({
      index,
      label: t.label,
      ratio: t.gain,
      effective: t.muted ? 0 : t.gain * a.session_volume,
      delay_ms: t.delay_ms,
    })),
  };
}

export function initMockBrowserEnvironment() {
  if (typeof window === "undefined") return;
  const winHooks = window as unknown as MockWindowHooks;
  winHooks.__mockCalls = mockStore.calls;
  winHooks.__mockAppsEmpty = (empty: boolean) => {
    mockStore.emptyOverride = empty;
  };
  winHooks.__mockOnboardingOverride = (completed: boolean) => {
    mockStore.settings.onboarding_completed = completed;
    mockStore.perf.onboarding_done = completed;
  };
  winHooks.__mockSetScenario = (name: "normal" | "fallback" | "empty") => {
    mockStore.apps = buildInitialApps();
    mockStore.emptyOverride = name === "empty";
    if (name === "fallback") {
      const cm = mockStore.apps.find((a) => a.exe_name === "cloudmusic.exe");
      if (cm) {
        cm.assigned_cable = 3;
        cm.desired = [
          { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 1.0, delay_ms: 0, forceOffline: true },
          { endpoint_id: PHYS_C_ID, label: "无线蓝牙耳机 C (WH-1000XM5 Stereo)", gain: 0.9, delay_ms: 0, forceOffline: true },
        ];
      }
    }
  };

  const sp = new URLSearchParams(window.location.search);
  if (sp.get("onboarding") === "0") {
    mockStore.settings.onboarding_completed = false;
    mockStore.perf.onboarding_done = false;
  }
  mockStore.failFirstAppRead = sp.get("failFirstAppRead") === "1";
  const av = sp.get("appsView");
  if (av === "grid" || av === "list") {
    mockStore.settings.apps_view_mode = av;
  }
  const sc = sp.get("scenario");
  if (sc === "fallback" || sc === "empty") {
    winHooks.__mockSetScenario?.(sc);
  } else if (sc === "ude_missing") {
    mockStore.mockUdeMissingScenario = true;
  }
  const m = sp.get("mode");
  if (m === "install" || m === "uninstall") {
    mockStore.mockInstallerMode = m;
    if (m === "uninstall") {
      mockStore.mockInstallerDriverInstalled = true;
    }
  }
  const usb = sp.get("usbBoot");
  if (usb === "ok" || usb === "usb_boot" || usb === "unknown") {
    mockStore.mockUsbBootState = usb;
  }
  const drv = sp.get("driver");
  if (drv === "0") mockStore.mockInstallerDriverInstalled = false;
  if (drv === "1") mockStore.mockInstallerDriverInstalled = true;
  const th = sp.get("theme");
  if (th === "light" || th === "dark") mockStore.mockThemeParam = th;
  if (sp.get("elevated") === "1") mockStore.startup.is_elevated = true;
  if (sp.get("experimentalBt") === "1") mockStore.settings.experimental_bt_sink = true;
  if (sp.get("experimentalDevices") === "1") mockStore.settings.experimental_audio_devices = true;
  if (sp.get("blacklist") === "1") {
    mockStore.settings.blacklisted_apps = ["NahimicSvc64.exe", "WavesSvc64.exe"];
  }
  const btState = sp.get("btState");
  if (btState === "streaming" || btState === "listening") {
    const isStreaming = btState === "streaming";
    mockStore.settings.bt_sink_enabled = true;
    mockStore.btSink = {
      ...mockStore.btSink,
      active: true,
      overall_state: isStreaming ? "streaming" : "listening",
      connected_device_id: isStreaming ? "bt-dev-iphone-16" : null,
      connected_device_name: isStreaming ? "iPhone 16 Pro" : null,
      adapter: {
        ...mockStore.btSink.adapter,
        discoverable: !isStreaming,
        discoverable_remaining_secs: isStreaming ? 0 : 98,
      },
      devices: [
        {
          id: "bt-dev-iphone-16",
          name: "iPhone 16 Pro",
          is_enabled: true,
          state: isStreaming ? "connected" : "ready",
          is_last_connected: true,
          last_error: null,
        },
        {
          id: "bt-dev-switch",
          name: "Nintendo Switch",
          is_enabled: true,
          state: "idle",
          is_last_connected: false,
          last_error: null,
        },
      ],
    };
  }
}
