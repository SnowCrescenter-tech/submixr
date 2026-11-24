/**
 * 浏览器调试与无头截图审查专用 Mock IPC 层（仅在无 Tauri 宿主时启用）。
 *
 * 严格遵循与 Rust `#[tauri::command]` 一致的 DTO 结构：
 * - 物理设备均已过滤 Submixr 自有虚拟设备
 * - 4 台物理输出设备（A 系统默认 / B / C / D）演示每应用独立多设备路由与热插拔流转
 * - 全部内部状态实时联动，供交互测试与 Playwright/CDP 视觉回归截图验证
 */

import type {
  AppRow,
  AppSettings,
  AppTargetStatus,
  DebugLogInfo,
  DebugLogLevel,
  DriverHealth,
  DspSettings,
  EndpointItem,
  HotkeyStatus,
  InstallerContext,
  InstallerProgressSnapshot,
  MatrixStatus,
  PerfReport,
  PhysicalDevice,
  ProfileSummary,
  RestorePointResult,
  RouteResult,
  RouteSupport,
  StartupStatus,
  SystemAudioSupport,
  UsbBootCheck,
  VirtualAudioStatus,
  WindowFrameInfo,
} from "./api";

function svgIconDataUrl(bgHex: string, fgHex: string, glyphPath: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="${bgHex}"/><path d="${glyphPath}" fill="none" stroke="${fgHex}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

const ICON_SPOTIFY = svgIconDataUrl(
  "#1DB954",
  "#FFFFFF",
  "M8 12.5c5.2-1.4 11.4-1 16 1.5M9.5 16.8c4.2-1 9.2-.7 12.8 1.2M11 20.8c3.2-.7 6.8-.5 9.5.9",
);
const ICON_DISCORD = svgIconDataUrl(
  "#5865F2",
  "#FFFFFF",
  "M10 11c2.2-1 9.8-1 12 0l1.6 8.2c-2.3 1.7-4.8 2.1-4.8 2.1l-.9-1.8M22 19.2c-1.8.8-10.2.8-12 0l-1.6-8.2c1.1-.5 2.4-.9 3.6-1M13 15.2h.1M19 15.2h.1",
);
const ICON_CHROME = svgIconDataUrl(
  "#2563EB",
  "#FFFFFF",
  "M16 16m-4 0a4 4 0 1 0 8 0a4 4 0 1 0 -8 0M16 12h8.5M12.5 14l-4.2-7.4M16 20l-4.2 7.4",
);
const ICON_CLOUDMUSIC = svgIconDataUrl(
  "#D92D20",
  "#FFFFFF",
  "M14 21V9.5l9-2V19M14 21a2.8 2.8 0 1 1-5.6 0a2.8 2.8 0 0 1 5.6 0M23 19a2.8 2.8 0 1 1-5.6 0a2.8 2.8 0 0 1 5.6 0",
);

const PHYS_A_ID = "{0.0.0.00000000}.{phys-a-desk}";
const PHYS_B_ID = "{0.0.0.00000000}.{phys-b-headset}";
const PHYS_C_ID = "{0.0.0.00000000}.{phys-c-tws}";
const PHYS_D_ID = "{0.0.0.00000000}.{phys-d-hdmi}";

const PHYS_DEVICES: Array<PhysicalDevice & { online: boolean }> = [
  {
    endpoint_id: PHYS_A_ID,
    friendly_name: "桌面有源音箱 A (Realtek High Definition Audio)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{11111111-1111-1111-1111-111111111111}",
    is_default: true,
    online: true,
  },
  {
    endpoint_id: PHYS_B_ID,
    friendly_name: "有线头戴耳机 B (USB-C DAC Audio)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{22222222-2222-2222-2222-222222222222}",
    is_default: false,
    online: true,
  },
  {
    endpoint_id: PHYS_C_ID,
    friendly_name: "无线蓝牙耳机 C (WH-1000XM5 Stereo)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{33333333-3333-3333-3333-333333333333}",
    is_default: false,
    online: true,
  },
  {
    endpoint_id: PHYS_D_ID,
    friendly_name: "显示器 HDMI 音频 D (NVIDIA Output)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{44444444-4444-4444-4444-444444444444}",
    is_default: false,
    online: true,
  },
];

let defaultOutId = PHYS_A_ID;
let defaultInId = "{0.0.1.00000000}.{mic-usb}";

const endpointVols = new Map<string, number>([
  [PHYS_A_ID, 0.78],
  [PHYS_B_ID, 0.85],
  [PHYS_C_ID, 0.72],
  [PHYS_D_ID, 0.65],
  ["{0.0.1.00000000}.{mic-usb}", 0.9],
  ["{0.0.1.00000000}.{mic-array}", 0.75],
]);
const endpointMutes = new Map<string, boolean>();

function mockInputs(): PhysicalDevice[] {
  return [
    {
      endpoint_id: "{0.0.1.00000000}.{mic-usb}",
      friendly_name: "电容麦 (Shure MV7 USB Audio)",
      format: "48000 Hz / 1ch / Float32",
      container_id: "{55555555-5555-5555-5555-555555555555}",
      is_default: defaultInId === "{0.0.1.00000000}.{mic-usb}",
    },
    {
      endpoint_id: "{0.0.1.00000000}.{mic-array}",
      friendly_name: "阵列麦克风 (Realtek High Definition Audio)",
      format: "48000 Hz / 2ch / Float32",
      container_id: "{66666666-6666-6666-6666-666666666666}",
      is_default: defaultInId === "{0.0.1.00000000}.{mic-array}",
    },
  ];
}

interface InternalApp {
  hash: number;
  exe_name: string;
  display_name: string;
  exe_path: string | null;
  icon_data_url: string;
  session_count: number;
  pid: number;
  active: boolean;
  session_volume: number;
  session_muted: boolean;
  assigned_cable: number | null;
  desired: Array<{ endpoint_id: string; label: string; gain: number; delay_ms: number; forceOffline?: boolean }>;
}

function buildInitialApps(): InternalApp[] {
  return [
    {
      hash: 0xd7a97698,
      exe_name: "Spotify.exe",
      display_name: "Spotify",
      exe_path: "C:\\Program Files\\Spotify\\Spotify.exe",
      icon_data_url: ICON_SPOTIFY,
      session_count: 1,
      pid: 12345,
      active: true,
      session_volume: 0.78,
      session_muted: false,
      assigned_cable: 0,
      desired: [
        { endpoint_id: PHYS_A_ID, label: "桌面有源音箱 A (Realtek High Definition Audio)", gain: 1.0, delay_ms: 0 },
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 0.72, delay_ms: 0 },
      ],
    },
    {
      hash: 0x84eb0b2d,
      exe_name: "Discord.exe",
      display_name: "Discord",
      exe_path: "C:\\Users\\Demo\\AppData\\Local\\Discord\\Discord.exe",
      icon_data_url: ICON_DISCORD,
      session_count: 2,
      pid: 23456,
      active: true,
      session_volume: 0.92,
      session_muted: false,
      assigned_cable: 1,
      desired: [
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 0.95, delay_ms: 0, forceOffline: true },
        { endpoint_id: PHYS_C_ID, label: "无线蓝牙耳机 C (WH-1000XM5 Stereo)", gain: 0.85, delay_ms: -12 },
      ],
    },
    {
      hash: 0x63e374ef,
      exe_name: "chrome.exe",
      display_name: "Google Chrome",
      exe_path: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
      icon_data_url: ICON_CHROME,
      session_count: 3,
      pid: 34567,
      active: true,
      session_volume: 0.65,
      session_muted: false,
      assigned_cable: 2,
      desired: [
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 1.0, delay_ms: 0 },
        { endpoint_id: PHYS_C_ID, label: "无线蓝牙耳机 C (WH-1000XM5 Stereo)", gain: 0.8, delay_ms: 0 },
        { endpoint_id: PHYS_D_ID, label: "显示器 HDMI 音频 D (NVIDIA Output)", gain: 0.5, delay_ms: 15 },
      ],
    },
    {
      hash: 0x41b82901,
      exe_name: "cloudmusic.exe",
      display_name: "网易云音乐",
      exe_path: "C:\\Program Files (x86)\\Netease\\CloudMusic\\cloudmusic.exe",
      icon_data_url: ICON_CLOUDMUSIC,
      session_count: 1,
      pid: 45678,
      active: false,
      session_volume: 0.84,
      session_muted: false,
      assigned_cable: null,
      desired: [],
    },
  ];
}

let mockAppsState: InternalApp[] = buildInitialApps();
let emptyOverride = false;
let workspaceTab: "apps" | "settings" = "apps";

function resolveAppRow(a: InternalApp): AppRow {
  const defPhys = PHYS_DEVICES.find((d) => d.endpoint_id === defaultOutId) ?? PHYS_DEVICES[0];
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
      session_volume: a.session_volume,
      session_muted: a.session_muted,
      multi_out: false,
      route_mode: "default",
      assigned_cable: null,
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
      branch_gains: [],
    };
  }

  const effective_targets: AppTargetStatus[] = [];
  const offline_labels: string[] = [];
  const desired_targets: AppTargetStatus[] = [];

  for (const t of a.desired) {
    const dev = PHYS_DEVICES.find((d) => d.endpoint_id === t.endpoint_id);
    const isOnline = !!dev && dev.online && !t.forceOffline;
    desired_targets.push({
      endpoint_id: t.endpoint_id,
      label: t.label,
      gain: t.gain,
      delay_ms: t.delay_ms,
      online: isOnline,
      is_fallback: false,
    });
    if (isOnline && dev) {
      effective_targets.push({
        endpoint_id: dev.endpoint_id,
        label: dev.friendly_name,
        gain: t.gain,
        delay_ms: t.delay_ms,
        online: true,
        is_fallback: false,
      });
    } else {
      offline_labels.push(t.label);
    }
  }

  if (effective_targets.length === 0) {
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
      session_volume: a.session_volume,
      session_muted: a.session_muted,
      multi_out: desired_targets.length >= 2,
      route_mode: "fallback",
      assigned_cable: a.assigned_cable,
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
      notice: `目标设备（${offline_labels.join("、")}）均已断开，已自动回退到默认设备「${defPhys.friendly_name}」；任一设备重连后自动恢复`,
      branch_gains: [],
    };
  }

  const degraded = offline_labels.length > 0;
  const notice = degraded
    ? `设备「${offline_labels.join("、")}」已断开，当前输出至「${effective_targets.map((e) => e.label).join("、")}」；重连后自动恢复`
    : null;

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
    session_volume: a.session_volume,
    session_muted: a.session_muted,
    multi_out: desired_targets.length >= 2 || effective_targets.length >= 2,
    route_mode: a.desired.length >= 2 ? "multi" : "single",
    assigned_cable: a.assigned_cable,
    active_labels: effective_targets.map((e) => e.label),
    offline_labels,
    effective_targets,
    desired_targets,
    degraded,
    notice,
    branch_gains: effective_targets.map((t, index) => ({
      index,
      label: t.label,
      ratio: t.gain,
      effective: t.gain * a.session_volume,
      delay_ms: t.delay_ms,
    })),
  };
}

const MOCK_DSP: DspSettings = {
  denoise_enabled: true,
  denoise_mix: 85,
  vad_threshold: 0.35,
  max_attenuation_db: 24.0,
  eq_enabled: true,
  preamp_db: 1.5,
  band_gains: [3, 2, 0.5, 0, -1, -1.5, 0, 1.5, 2.5, 3.5],
  band_freqs: [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
};

let MOCK_SETTINGS: AppSettings = {
  onboarding_completed: true,
  apps_view_mode: "list",
  virtual_cable_count: 4,
  buffer_profile: "balanced",
  denoise_enabled: MOCK_DSP.denoise_enabled,
  denoise_mix: MOCK_DSP.denoise_mix,
  denoise_vad_threshold: MOCK_DSP.vad_threshold,
  denoise_max_attenuation_db: MOCK_DSP.max_attenuation_db,
  eq_enabled: MOCK_DSP.eq_enabled,
  preamp_db: MOCK_DSP.preamp_db,
  band_gains: [...MOCK_DSP.band_gains],
  startup_delay_secs: 0,
  hotkey_mic_mute: "",
  hotkey_out_mute: "",
  glass_opacity: 0.78,
  debug_logging: false,
  debug_log_level: "info",
};

let MOCK_DEBUG_LOG: DebugLogInfo = {
  enabled: false,
  level: "info",
  buffered_count: 14,
  log_dir: "C:\\Users\\Demo\\AppData\\Roaming\\Submixr\\logs",
  current_file: "C:\\Users\\Demo\\AppData\\Roaming\\Submixr\\logs\\submixr-20261124.log",
  file_count: 0,
  total_bytes: 0,
};

let mockUdeMissingScenario = false;

const MOCK_FRAME_INFO: WindowFrameInfo = {
  native_rounded: false,
  native_backdrop: false,
  backdrop: "solid",
  os_build: 0,
};

let MOCK_STARTUP: StartupStatus = {
  is_elevated: false,
  autostart_enabled: false,
  run_as_admin: false,
  delay_secs: 0,
  backend: "none",
  exe_path: "C:\\Program Files\\Submixr\\submixr-desktop.exe",
};

let MOCK_HOTKEYS: HotkeyStatus = {
  mic_mute: "",
  out_mute: "",
  mic_registered: false,
  out_registered: false,
  mic_error: null,
  out_error: null,
};

const MOCK_PERF: PerfReport = {
  cold_start_ms: 96,
  warm_show_us: 38,
  drawer_expanded: false,
  popover_state: "collapsed",
  telemetry: { frames_sent: 609, frames_taken: 609, frames_overwritten: 0 },
  onboarding_ms: 6.2,
  onboarding_done: true,
  onboarding_step: "Done",
};

const MOCK_ROUTE_SUPPORT: RouteSupport = {
  available: true,
  iid: "ab3d4648-e242-459f-b02f-541c70306324",
  variant: "24H2+",
  reason: null,
  usbip_driver_installed: true,
};

const MOCK_SYS_AUDIO: SystemAudioSupport = { available: true, reason: null };

let MOCK_PROFILES: ProfileSummary[] = [
  { name: "默认（推荐）", is_builtin: true, description: "4 条虚拟多路通道，均衡器关闭", rule_count: 0, branch_count: 2, denoise_mix: 0 },
  { name: "音乐高保真", is_builtin: true, description: "关闭降噪，轻度EQ增强声场", rule_count: 0, branch_count: 2, denoise_mix: 0 },
  { name: "语音会议", is_builtin: true, description: "开启 AI 降噪 85%，清晰人声", rule_count: 1, branch_count: 1, denoise_mix: 85 },
  { name: "直播分轨", is_builtin: true, description: "3 路独立设备分发", rule_count: 2, branch_count: 3, denoise_mix: 60 },
  { name: "深夜影院", is_builtin: false, description: "用户保存配方", rule_count: 1, branch_count: 2, denoise_mix: 50 },
];

interface MockWindowHooks {
  __mockCalls?: Array<{ cmd: string; args: unknown }>;
  __mockAppsEmpty?: (empty: boolean) => void;
  __mockOnboardingOverride?: (completed: boolean) => void;
  __mockSetScenario?: (name: "normal" | "fallback" | "empty") => void;
}

const winHooks = window as unknown as MockWindowHooks;
winHooks.__mockAppsEmpty = (empty: boolean) => {
  emptyOverride = empty;
};
winHooks.__mockOnboardingOverride = (completed: boolean) => {
  MOCK_SETTINGS.onboarding_completed = completed;
  MOCK_PERF.onboarding_done = completed;
};
winHooks.__mockSetScenario = (name: "normal" | "fallback" | "empty") => {
  mockAppsState = buildInitialApps();
  emptyOverride = name === "empty";
  if (name === "fallback") {
    const cm = mockAppsState.find((a) => a.exe_name === "cloudmusic.exe");
    if (cm) {
      cm.assigned_cable = 3;
      cm.desired = [
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 1.0, delay_ms: 0, forceOffline: true },
        { endpoint_id: PHYS_C_ID, label: "无线蓝牙耳机 C (WH-1000XM5 Stereo)", gain: 0.9, delay_ms: 0, forceOffline: true },
      ];
    }
  }
};

const mockCalls: Array<{ cmd: string; args: unknown }> = [];
winHooks.__mockCalls = mockCalls;

// 支持无头截图脚本直接通过 URL 查询参数切入特定初始状态（消除异步竞赛）
let mockInstallerMode: "install" | "uninstall" = "install";
let mockUsbBootState: "ok" | "usb_boot" | "unknown" = "ok";
let mockInstallerDriverInstalled = false;
let mockThemeParam: "light" | "dark" | null = null;

if (typeof window !== "undefined") {
  const sp = new URLSearchParams(window.location.search);
  if (sp.get("onboarding") === "0") {
    MOCK_SETTINGS.onboarding_completed = false;
    MOCK_PERF.onboarding_done = false;
  }
  const av = sp.get("appsView");
  if (av === "grid" || av === "list") {
    MOCK_SETTINGS.apps_view_mode = av;
  }
  const sc = sp.get("scenario");
  if (sc === "fallback" || sc === "empty") {
    winHooks.__mockSetScenario?.(sc);
  } else if (sc === "ude_missing") {
    mockUdeMissingScenario = true;
  }
  const m = sp.get("mode");
  if (m === "install" || m === "uninstall") {
    mockInstallerMode = m;
    if (m === "uninstall") {
      mockInstallerDriverInstalled = true;
    }
  }
  const usb = sp.get("usbBoot");
  if (usb === "ok" || usb === "usb_boot" || usb === "unknown") {
    mockUsbBootState = usb;
  }
  const drv = sp.get("driver");
  if (drv === "0") mockInstallerDriverInstalled = false;
  if (drv === "1") mockInstallerDriverInstalled = true;
  const th = sp.get("theme");
  if (th === "light" || th === "dark") mockThemeParam = th;
  if (sp.get("elevated") === "1") MOCK_STARTUP.is_elevated = true;
}

let mockFrameSeq = 0;

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  mockCalls.push({ cmd, args });
  await new Promise((r) => setTimeout(r, 6));
  const as = (v: unknown) => v as T;

  switch (cmd) {
    case "get_perf":
      return as({ ...MOCK_PERF, onboarding_done: MOCK_SETTINGS.onboarding_completed });
    case "poll_meter": {
      const t = performance.now() / 1000;
      const wave = (phase: number) => Math.abs(Math.sin(t * 2.2 + phase)) * 0.82;
      const out = wave(0);
      const mic = wave(1.7) * 0.62;
      const rows = emptyOverride
        ? []
        : mockAppsState.map((a, idx) => [a.hash, a.session_muted || !a.active ? 0 : wave(idx * 0.8)] as [number, number]);
      const buf = new ArrayBuffer(16 + 8 * rows.length);
      const dv = new DataView(buf);
      dv.setUint32(0, mockFrameSeq++, true);
      dv.setFloat32(4, out, true);
      dv.setFloat32(8, mic, true);
      dv.setUint32(12, rows.length, true);
      rows.forEach(([hash, peak], i) => {
        const off = 16 + 8 * i;
        dv.setUint32(off, hash, true);
        dv.setFloat32(off + 4, peak, true);
      });
      return as(buf);
    }

    case "hide_popover":
    case "close_workspace":
    case "minimize_workspace":
    case "set_popover_height":
    case "set_meter_focus":
      return as(undefined);
    case "open_workspace":
      workspaceTab = (args?.tab as "apps" | "settings") ?? "apps";
      return as(true);
    case "get_workspace_tab":
      return as(workspaceTab);
    case "toggle_drawer":
      MOCK_PERF.drawer_expanded = !MOCK_PERF.drawer_expanded;
      return as(MOCK_PERF.drawer_expanded);
    case "get_system_theme":
      return as(
        mockThemeParam ??
          (typeof window !== "undefined" &&
          window.matchMedia &&
          window.matchMedia("(prefers-color-scheme: light)").matches
            ? "light"
            : "dark"),
      );

    case "list_physical_outputs":
      return as(
        PHYS_DEVICES.filter((d) => d.online).map((d) => ({
          ...d,
          is_default: d.endpoint_id === defaultOutId,
        })),
      );
    case "list_physical_inputs":
      return as(mockInputs());
    case "list_output_endpoints":
      return as(
        PHYS_DEVICES.filter((d) => d.online).map((d) => ({
          endpoint_id: d.endpoint_id,
          friendly_name: d.friendly_name,
        })) satisfies EndpointItem[],
      );
    case "list_input_endpoints":
      return as(mockInputs().map((i) => ({ endpoint_id: i.endpoint_id, friendly_name: i.friendly_name })));
    case "get_default_output":
      return as(defaultOutId);
    case "get_default_input":
      return as(defaultInId);
    case "set_default_output":
      defaultOutId = args?.endpointId as string;
      return as(defaultOutId);
    case "set_default_input":
      defaultInId = args?.endpointId as string;
      return as(defaultInId);
    case "get_endpoint_volume":
      return as(endpointVols.get(args?.endpointId as string) ?? 0.78);
    case "set_endpoint_volume": {
      const id = args?.endpointId as string;
      const v = Math.max(0, Math.min(1, Number(args?.volume ?? 0.78)));
      endpointVols.set(id, v);
      return as(v);
    }
    case "get_endpoint_mute":
      return as(endpointMutes.get(args?.endpointId as string) ?? false);
    case "set_endpoint_mute": {
      const id = args?.endpointId as string;
      const m = Boolean(args?.mute);
      endpointMutes.set(id, m);
      return as(m);
    }
    case "probe_system_audio":
      return as(MOCK_SYS_AUDIO);
    case "list_devices":
    case "list_devices_cached":
      return as(
        PHYS_DEVICES.map((d, index) => ({
          index,
          label: d.friendly_name,
          endpoint_id: d.endpoint_id,
          online: d.online,
        })),
      );
    case "enumerate_outputs":
      return as(
        PHYS_DEVICES.map((d) => ({
          endpoint_id: d.endpoint_id,
          friendly_name: d.friendly_name,
          format: d.format,
        })),
      );

    case "list_apps":
      return as(emptyOverride ? [] : mockAppsState.map(resolveAppRow));
    case "set_session_volume": {
      const a = mockAppsState.find((x) => x.hash === args?.hash);
      if (a) a.session_volume = Math.max(0, Math.min(1, Number(args?.volume ?? 1)));
      return as(true);
    }
    case "set_session_mute": {
      const a = mockAppsState.find((x) => x.hash === args?.hash);
      if (a) a.session_muted = Boolean(args?.mute);
      return as(true);
    }
    case "set_app_custom_route": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const ids = (args?.endpointIds as string[]) ?? [];
      const app = mockAppsState.find((x) => x.exe_name.toLowerCase() === exeName);
      if (!app) return as(null);
      if (ids.length === 0) {
        app.desired = [];
        app.assigned_cable = null;
      } else {
        const prevMap = new Map(app.desired.map((t) => [t.endpoint_id, t]));
        app.desired = ids.map((id) => {
          const prev = prevMap.get(id);
          const phys = PHYS_DEVICES.find((d) => d.endpoint_id === id);
          return {
            endpoint_id: id,
            label: prev?.label ?? phys?.friendly_name ?? id,
            gain: prev?.gain ?? 1.0,
            delay_ms: prev?.delay_ms ?? 0,
            forceOffline: prev?.forceOffline,
          };
        });
        if (ids.length >= 2 && app.assigned_cable === null) {
          app.assigned_cable = 3;
        }
      }
      return as(resolveAppRow(app));
    }
    case "set_app_target_gain": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const epId = String(args?.endpointId ?? "");
      const gain = Math.max(0, Math.min(1, Number(args?.gain ?? 1)));
      const app = mockAppsState.find((x) => x.exe_name.toLowerCase() === exeName);
      const t = app?.desired.find((x) => x.endpoint_id === epId);
      if (t) t.gain = gain;
      return as(Boolean(t));
    }
    case "set_app_target_delay": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const epId = String(args?.endpointId ?? "");
      const delay = Math.max(-100, Math.min(100, Number(args?.delayMs ?? 0)));
      const app = mockAppsState.find((x) => x.exe_name.toLowerCase() === exeName);
      const t = app?.desired.find((x) => x.endpoint_id === epId);
      if (t) t.delay_ms = delay;
      return as(Boolean(t));
    }
    case "reset_app_route": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const app = mockAppsState.find((x) => x.exe_name.toLowerCase() === exeName);
      if (app) {
        app.desired = [];
        app.assigned_cable = null;
      }
      return as(true);
    }
    case "clear_all_custom_routes":
      for (const a of mockAppsState) {
        a.desired = [];
        a.assigned_cable = null;
      }
      return as(true);
    case "refresh_sessions":
      return as(emptyOverride ? 0 : mockAppsState.length);

    case "get_app_settings":
      return as({ ...MOCK_SETTINGS });
    case "set_apps_view_mode":
      MOCK_SETTINGS.apps_view_mode = args?.mode === "grid" ? "grid" : "list";
      return as({ ...MOCK_SETTINGS });
    case "set_engine_settings":
      MOCK_SETTINGS.buffer_profile = (args?.bufferProfile as AppSettings["buffer_profile"]) ?? "balanced";
      MOCK_SETTINGS.virtual_cable_count = Math.max(2, Math.min(12, Number(args?.virtualCableCount ?? 4)));
      return as({ ...MOCK_SETTINGS });
    case "get_window_frame_info":
    case "sync_window_backdrop":
      return as({ ...MOCK_FRAME_INFO });
    case "set_glass_opacity": {
      const val = Number(args?.opacity ?? 0.78);
      MOCK_SETTINGS.glass_opacity = Number.isFinite(val) ? Math.max(0.35, Math.min(0.95, val)) : 0.78;
      return as({ ...MOCK_SETTINGS });
    }
    case "get_debug_log_info":
      return as({ ...MOCK_DEBUG_LOG });
    case "set_debug_logging": {
      const enabled = Boolean(args?.enabled);
      MOCK_SETTINGS.debug_logging = enabled;
      MOCK_DEBUG_LOG = {
        ...MOCK_DEBUG_LOG,
        enabled,
        file_count: enabled ? Math.max(1, MOCK_DEBUG_LOG.file_count) : MOCK_DEBUG_LOG.file_count,
        total_bytes: enabled ? Math.max(256, MOCK_DEBUG_LOG.total_bytes) : MOCK_DEBUG_LOG.total_bytes,
      };
      return as({ ...MOCK_DEBUG_LOG });
    }
    case "set_debug_log_level": {
      const lv = String(args?.level ?? "info").toLowerCase();
      const safeLv: DebugLogLevel =
        lv === "error" || lv === "warn" || lv === "info" || lv === "debug" || lv === "trace"
          ? lv
          : "info";
      MOCK_SETTINGS.debug_log_level = safeLv;
      MOCK_DEBUG_LOG = { ...MOCK_DEBUG_LOG, level: safeLv };
      return as({ ...MOCK_DEBUG_LOG });
    }
    case "export_diagnostic_report":
      return as("C:\\Users\\Demo\\AppData\\Roaming\\Submixr\\logs\\submixr-diag-20261124-131500.txt");
    case "get_driver_health":
      return as(
        mockUdeMissingScenario
          ? ({
              state: "driver_missing",
              healthy: false,
              installer_flag: true,
              service_registered: false,
              filter_service_registered: true,
              driver_files_present: true,
              vhci_interface_present: false,
              vhci_interface_path: null,
              vhci_accessible: false,
              vhci_open_error_code: null,
              vc_runtime_ok: true,
              missing_vc_dlls: [],
              usbip_exe_path: "C:\\Program Files\\Submixr\\driver\\usbip.exe",
              usbip_tools_complete: true,
              devnode_available: true,
              summary: "虚拟音频组件未完成安装",
              detail:
                "driver_files_present=true, service_registered=false, filter_service_registered=true, installer_flag=Some(true)（仅驱动包暂存在 DriverStore，尚未注册内核服务并创建虚拟设备节点）",
              repairable: true,
            } satisfies DriverHealth)
          : ({
              state: "healthy",
              healthy: true,
              installer_flag: true,
              service_registered: true,
              filter_service_registered: true,
              driver_files_present: true,
              vhci_interface_present: true,
              vhci_interface_path: "\\\\?\\ROOT#USB#0001#{b4030c06-dc5f-4fcc-87eb-e5515a0935c0}",
              vhci_accessible: true,
              vhci_open_error_code: null,
              vc_runtime_ok: true,
              missing_vc_dlls: [],
              usbip_exe_path: "C:\\Program Files\\Submixr\\driver\\usbip.exe",
              usbip_tools_complete: true,
              devnode_available: true,
              summary: "虚拟音频组件运行正常",
              detail: "VHCI 接口在线且可读写，VC++ 运行库与配套工具完整",
              repairable: false,
            } satisfies DriverHealth),
      );
    case "retry_virtual_audio":
    case "repair_virtual_driver":
      mockUdeMissingScenario = false;
      return as({
        status: "ready",
        available: true,
        message: "虚拟音频已就绪",
        detail: null,
        repairable: false,
        cable_count: 1,
        max_cables: MOCK_SETTINGS.virtual_cable_count,
        dynamic_mode: true,
        port: 3240,
      } satisfies VirtualAudioStatus);
    case "open_debug_log_dir":
    case "append_frontend_log":
      return as(undefined);
    case "clear_debug_logs":
      MOCK_DEBUG_LOG = { ...MOCK_DEBUG_LOG, file_count: 0, total_bytes: 0 };
      return as({ ...MOCK_DEBUG_LOG });
    case "play_volume_preview_tone":
      return as(true);
    case "get_matrix_status": {
      const bufferMs = MOCK_SETTINGS.buffer_profile === "low" ? 80 : MOCK_SETTINGS.buffer_profile === "stable" ? 250 : 140;
      const activeCables = new Set(mockAppsState.map((a) => a.assigned_cable).filter((c) => c !== null)).size;
      return as({
        running: true,
        buffer_ms: bufferMs,
        total_cables: MOCK_SETTINGS.virtual_cable_count,
        active_cables: activeCables,
        outputs: [
          { endpoint_id: PHYS_A_ID, label: PHYS_DEVICES[0].friendly_name, state: "running", error: null, feed_count: 1, fill_ratio: 0.5, buffer_latency_ms: bufferMs * 0.5, underflows: 0, overflows: 0 },
          { endpoint_id: PHYS_B_ID, label: PHYS_DEVICES[1].friendly_name, state: "running", error: null, feed_count: 2, fill_ratio: 0.51, buffer_latency_ms: bufferMs * 0.5, underflows: 0, overflows: 0 },
          { endpoint_id: PHYS_C_ID, label: PHYS_DEVICES[2].friendly_name, state: "running", error: null, feed_count: 2, fill_ratio: 0.49, buffer_latency_ms: bufferMs * 0.5, underflows: 0, overflows: 0 },
        ],
      } satisfies MatrixStatus);
    }

    case "get_startup_status":
      return as({ ...MOCK_STARTUP });
    case "set_startup_config": {
      const enabled = Boolean(args?.enabled);
      const admin = enabled && Boolean(args?.runAsAdmin);
      const delay = [0, 15, 30].includes(Number(args?.delaySecs)) ? Number(args?.delaySecs) : 0;
      MOCK_STARTUP = {
        ...MOCK_STARTUP,
        autostart_enabled: enabled,
        run_as_admin: admin,
        delay_secs: enabled ? delay : 0,
        backend: !enabled ? "none" : admin ? "task_admin" : delay > 0 ? "task_user" : "registry",
      };
      MOCK_SETTINGS.startup_delay_secs = MOCK_STARTUP.delay_secs;
      return as({ ...MOCK_STARTUP });
    }
    case "restart_as_admin":
      MOCK_STARTUP = { ...MOCK_STARTUP, is_elevated: true };
      return as(undefined);
    case "get_hotkey_status":
      return as({ ...MOCK_HOTKEYS });
    case "set_hotkeys": {
      const micMute = String(args?.micMute ?? "").trim();
      const outMute = String(args?.outMute ?? "").trim();
      MOCK_SETTINGS.hotkey_mic_mute = micMute;
      MOCK_SETTINGS.hotkey_out_mute = outMute;
      MOCK_HOTKEYS = {
        mic_mute: micMute,
        out_mute: outMute,
        mic_registered: micMute.length > 0,
        out_registered: outMute.length > 0,
        mic_error: null,
        out_error: null,
      };
      return as({ ...MOCK_HOTKEYS });
    }

    case "probe_route_support":
      return as(MOCK_ROUTE_SUPPORT);
    case "route_app":
      return as({ ok: true, degraded: false, endpoint_id: String(args?.endpointId ?? ""), wanted_label: null, notice: "已更新定向策略" } satisfies RouteResult);
    case "restore_app_routing":
    case "clear_all_routing":
    case "set_branch_ratio":
    case "set_branch_delay":
    case "set_app_branches":
    case "remember_app_route":
      return as(true);
    case "get_app_route":
      return as(null);
    case "list_route_memory":
      return as([]);
    case "effective_gain":
      return as(1.0);

    case "get_dsp_settings":
      return as({ ...MOCK_DSP });
    case "set_denoise":
      MOCK_DSP.denoise_enabled = Boolean(args?.enabled);
      MOCK_DSP.denoise_mix = Math.max(0, Math.min(100, Number(args?.mix ?? 100)));
      MOCK_SETTINGS.denoise_enabled = MOCK_DSP.denoise_enabled;
      MOCK_SETTINGS.denoise_mix = MOCK_DSP.denoise_mix;
      return as({ ...MOCK_DSP });
    case "set_denoise_advanced":
      MOCK_DSP.vad_threshold = Math.max(0, Math.min(0.95, Number(args?.vadThreshold ?? 0)));
      MOCK_DSP.max_attenuation_db = Math.max(0, Math.min(40, Number(args?.maxAttenuationDb ?? 24)));
      MOCK_SETTINGS.denoise_vad_threshold = MOCK_DSP.vad_threshold;
      MOCK_SETTINGS.denoise_max_attenuation_db = MOCK_DSP.max_attenuation_db;
      return as({ ...MOCK_DSP });
    case "set_eq_enabled":
      MOCK_DSP.eq_enabled = Boolean(args?.enabled);
      MOCK_DSP.preamp_db = Number(args?.preampDb ?? 0);
      return as({ ...MOCK_DSP });
    case "set_eq_band":
      MOCK_DSP.band_gains[Number(args?.index ?? 0)] = Number(args?.gainDb ?? 0);
      return as({ ...MOCK_DSP });
    case "set_eq_bands":
      MOCK_DSP.band_gains = [...((args?.gains as number[]) ?? MOCK_DSP.band_gains)];
      return as({ ...MOCK_DSP });
    case "load_eqapo_config":
      return as([]);
    case "get_mic_chain_status":
      return as({
        running: MOCK_DSP.denoise_enabled || MOCK_DSP.eq_enabled,
        reason: null,
        endpoint_id: defaultInId,
        captured_frames: 48200,
        written_bytes: 192800,
        denoise_frames: MOCK_DSP.denoise_enabled ? 48200 : 0,
        dropped_frames: 0,
        denoise_enabled: MOCK_DSP.denoise_enabled,
        denoise_mix: MOCK_DSP.denoise_enabled ? MOCK_DSP.denoise_mix : 0,
        last_vad: MOCK_DSP.denoise_enabled ? 0.74 : 0.0,
      });

    case "onboarding_completed":
      return as(MOCK_SETTINGS.onboarding_completed);
    case "onboarding_begin":
    case "onboarding_step":
      return as(undefined);
    case "onboarding_finish":
    case "skip_onboarding":
      MOCK_SETTINGS.onboarding_completed = true;
      MOCK_PERF.onboarding_done = true;
      return as(cmd === "skip_onboarding" ? true : 6.2);
    case "reset_onboarding":
      MOCK_SETTINGS.onboarding_completed = false;
      MOCK_PERF.onboarding_done = false;
      return as(true);

    case "list_profiles":
      return as([...MOCK_PROFILES]);
    case "apply_profile":
      return as(`配方「${args?.name}」已应用：参数已同步并读回确认`);
    case "save_profile": {
      const name = String(args?.name ?? "").trim();
      if (name && !MOCK_PROFILES.some((p) => p.name === name)) {
        MOCK_PROFILES.push({
          name,
          is_builtin: false,
          description: "用户保存配方",
          rule_count: 1,
          branch_count: 2,
          denoise_mix: MOCK_DSP.denoise_mix,
        });
      }
      return as(name);
    }
    case "delete_profile":
      MOCK_PROFILES = MOCK_PROFILES.filter((p) => p.name !== args?.name || p.is_builtin);
      return as(undefined);

    case "get_virtual_audio_status":
      return as(
        mockUdeMissingScenario
          ? ({
              status: "driver_missing",
              available: false,
              message:
                "虚拟音频组件尚未完成安装，单设备切换、应用音量与均衡器不受影响。请点击「一键修复」或重新运行安装程序启用多设备支持。",
              detail:
                "driver_files_present=true, service_registered=false, filter_service_registered=true, installer_flag=Some(true)（仅驱动包暂存在 DriverStore，尚未注册内核服务并创建虚拟设备节点）",
              repairable: true,
              cable_count: 0,
              max_cables: MOCK_SETTINGS.virtual_cable_count,
              dynamic_mode: true,
              port: 0,
            } satisfies VirtualAudioStatus)
          : ({
              status: "ready",
              available: true,
              message: "虚拟音频组件运行正常",
              detail: null,
              repairable: false,
              cable_count: 2,
              max_cables: MOCK_SETTINGS.virtual_cable_count,
              dynamic_mode: true,
              port: 3240,
            } satisfies VirtualAudioStatus),
      );
    case "restart_audio_engine":
    case "retry_failed_branches":
      return as(0);

    case "installer_get_context": {
      const ctx: InstallerContext = {
        mode: mockInstallerMode,
        version: "0.1.0",
        default_install_dir: "C:\\Program Files\\Submixr",
        existing_install_dir: mockInstallerMode === "uninstall" ? "C:\\Program Files\\Submixr" : null,
        existing_version: mockInstallerMode === "uninstall" ? "0.1.0" : null,
        driver_payload_available: true,
        driver_installed: mockInstallerDriverInstalled,
        is_admin: true,
      };
      return as(ctx);
    }
    case "installer_check_usb_boot": {
      const check: UsbBootCheck =
        mockUsbBootState === "usb_boot"
          ? {
              status: "usb_boot",
              exit_code: 1,
              summary: "检测到当前系统正从 USB 外置磁盘启动，禁止安装虚拟驱动以防系统失联。",
              details: ["SystemDisk: BusType=USB, MediaType=External"],
            }
          : mockUsbBootState === "unknown"
            ? {
                status: "unknown",
                exit_code: 2,
                summary: "无法读取启动磁盘总线类型，出于安全原则默认中止安装。",
                details: ["Get-Disk 调用返回非预期状态"],
              }
            : {
                status: "ok",
                exit_code: 0,
                summary: "已确认为内置固定硬盘启动（NVMe / SATA），可安全安装虚拟音频驱动。",
                details: ["SystemDisk: BusType=NVMe, IsSystem=True, IsBoot=True"],
              };
      return as(check);
    }
    case "installer_pick_directory":
      return as(String(args?.initialDir ?? "C:\\Program Files\\Submixr"));
    case "installer_create_restore_point": {
      const res: RestorePointResult = {
        ok: true,
        message: "已创建系统还原点：Submixr 虚拟音频驱动安装前",
      };
      return as(res);
    }
    case "installer_start_install":
    case "installer_start_uninstall":
    case "installer_open_log_dir":
    case "installer_launch_app_and_exit":
    case "installer_close":
    case "installer_minimize":
      return as(undefined);
    case "installer_get_progress": {
      const snap: InstallerProgressSnapshot = {
        seq: 0,
        kind: "idle",
        percent: 0,
        step_title: "",
        message: "",
        driver_installed: null,
        warning: null,
        logs: [],
      };
      return as(snap);
    }

    default:
      console.warn(`[mock] 未实现: ${cmd}`);
      return as(undefined);
  }
}

export function isBrowserMock(): boolean {
  return !(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}
