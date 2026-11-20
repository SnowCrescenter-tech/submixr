/**
 * 浏览器调试入口（不经过 Tauri 窗口）。
 *
 * # 为什么需要这个
 *
 * Submixr 的界面是 **WebView2 渲染的纯 Web 前端**（Svelte + Tailwind），
 * 但截图很麻烦：
 * - 托盘浮窗默认隐藏
 * - `PrintWindow` 对透明窗口返回黑图
 * - 用屏幕抓取会被其他窗口遮挡
 * - 窗口 `alwaysOnTop` 但 `SetForegroundWindow` 受系统限制
 *
 * 而界面本身**不依赖 Tauri 才能渲染** —— 它只需要 IPC 返回数据。
 * 所以在浏览器里挂一个 **mock IPC 层**，就能：
 * 1. 用 `localhost` 直接看界面
 * 2. 用无头浏览器截图（不受任何窗口遮挡）
 * 3. 快速迭代样式（Vite HMR）
 *
 * # 与真实 IPC 的关系
 *
 * mock 的**数据结构与 `lib/api.ts` 的类型完全一致**（镜像 Rust 的 serde DTO）。
 * 一旦 Rust 侧的 DTO 变了，这里要同步改 —— 否则会掩盖真实问题。
 *
 * **这不改变任何产品代码**：只在 `?mock` 查询参数或独立入口下生效。
 */

import type {
  AppRow,
  DspSettings,
  EndpointItem,
  PerfReport,
  ProfileSummary,
  RouteResult,
  RouteSupport,
  SystemAudioSupport,
} from "./lib/api";

// ---------------------------------------------------------------------------
// Mock 数据（结构与 Rust DTO 一一对应）
// ---------------------------------------------------------------------------

/** 构造一个带真实感的应用列表，覆盖各种状态 */
function mockApps(): AppRow[] {
  return [
    {
      hash: 0xd7a97698,
      exe_name: "Spotify.exe",
      exe_readable: true,
      session_count: 1,
      pid: 12345,
      routed_endpoint_id: null,
      active: true,
      session_volume: 0.78,
      session_muted: false,
      multi_out: true,
      active_labels: ["扬声器 (Submixr Virtual Audio 01)", "U34G2G4R3 (NVIDIA)"],
      degraded: false,
      notice: null,
      branch_gains: [
        { index: 0, label: "扬声器 (Submixr Virtual Audio 01)", ratio: 1.0, effective: 0.78, delay_ms: 0 },
        { index: 1, label: "U34G2G4R3 (NVIDIA)", ratio: 0.6, effective: 0.468, delay_ms: 12 },
      ],
    },
    {
      hash: 0x84eb0b2d,
      exe_name: "Discord.exe",
      exe_readable: true,
      session_count: 2,
      pid: 23456,
      routed_endpoint_id: null,
      active: true,
      session_volume: 1.0,
      session_muted: false,
      multi_out: false,
      active_labels: ["扬声器 (Submixr Virtual Audio 02)"],
      degraded: false,
      notice: null,
      branch_gains: [],
    },
    {
      hash: 0x63e374ef,
      exe_name: "chrome.exe",
      exe_readable: true,
      session_count: 1,
      pid: 0, // 读不到 pid 的场景（管理员进程）
      routed_endpoint_id: null,
      active: false,
      session_volume: 0.35,
      session_muted: true,
      multi_out: false,
      active_labels: [],
      degraded: false,
      notice: null,
      branch_gains: [],
    },
  ];
}

function mockOutputs(): EndpointItem[] {
  return [
    { endpoint_id: "{0.0.0.00000000}.{aaa}", friendly_name: "扬声器 (Submixr Virtual Audio 01)" },
    { endpoint_id: "{0.0.0.00000000}.{bbb}", friendly_name: "扬声器 (Submixr Virtual Audio 02)" },
    { endpoint_id: "{0.0.0.00000000}.{ccc}", friendly_name: "U34G2G4R3 (NVIDIA High Definition Audio)" },
    { endpoint_id: "{0.0.0.00000000}.{ddd}", friendly_name: "耳机 (Realtek High Definition Audio)" },
  ];
}

function mockInputs(): EndpointItem[] {
  return [
    { endpoint_id: "{0.0.1.00000000}.{xxx}", friendly_name: "麦克风 (Submixr Virtual Audio 01)" },
    { endpoint_id: "{0.0.1.00000000}.{yyy}", friendly_name: "麦克风阵列 (Realtek High Definition Audio)" },
  ];
}

const MOCK_DSP: DspSettings = {
  denoise_enabled: true,
  denoise_mix: 85,
  eq_enabled: true,
  preamp_db: 2.5,
  band_gains: [4, 3, 1, 0, -1, -2, -1, 1, 3, 5],
  band_freqs: [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
};

const MOCK_PERF: PerfReport = {
  cold_start_ms: 128,
  warm_show_us: 44,
  drawer_expanded: false,
  popover_state: "collapsed",
  telemetry: { frames_sent: 609, frames_taken: 609, frames_overwritten: 0 },
  onboarding_ms: 8.04,
  onboarding_done: true,
  onboarding_step: "Done",
};

const MOCK_ROUTE_SUPPORT: RouteSupport = {
  available: true,
  iid: "ab3d4648-e242-459f-b02f-541c70306324",
  variant: "21H2+",
  reason: null,
  usbip_driver_installed: true,
};

const MOCK_SYS_AUDIO: SystemAudioSupport = { available: true, reason: null };

const MOCK_PROFILES: ProfileSummary[] = [
  { name: "默认（推荐）", is_builtin: true, description: "2 条虚拟线缆，均衡器关闭" },
  { name: "音乐优先", is_builtin: true, description: "高解析，关降噪" },
  { name: "语音会议", is_builtin: true, description: "开降噪，压背景音" },
  { name: "直播分轨", is_builtin: true, description: "3 路独立输出" },
  { name: "我的配置", is_builtin: false, description: "用户保存" },
];

// ---------------------------------------------------------------------------
// Mock invoke
// ---------------------------------------------------------------------------

/** 记录最后一次操作，便于在控制台确认「点了确实发生后端调用」 */
const mockCalls: Array<{ cmd: string; args: unknown }> = [];
(window as unknown as { __mockCalls: typeof mockCalls }).__mockCalls = mockCalls;

/**
 * 模拟 `@tauri-apps/api/core` 的 `invoke`。
 *
 * 返回结构与 Rust 侧 `#[tauri::command]` 的真实返回完全一致。
 */
export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  mockCalls.push({ cmd, args });
  // 加一点延迟模拟真实 IPC（但也别太慢，方便截图）
  await new Promise((r) => setTimeout(r, 8));

  const as = (v: unknown) => v as T;

  switch (cmd) {
    // ---- 性能 / 电平 ----
    case "get_perf":
      return as(MOCK_PERF);
    case "poll_meter": {
      // 16 字节帧：2 个 f32 峰值 + 2 个 u32 保留（按 decodeMeterFrame 的布局）
      const buf = new ArrayBuffer(16);
      const f = new Float32Array(buf);
      f[0] = 0.62; // outputPeak
      f[1] = 0.31; // micPeak
      return as(buf);
    }

    // ---- 窗口 ----
    case "hide_popover":
      return as(undefined);
    case "toggle_drawer":
      MOCK_PERF.drawer_expanded = !MOCK_PERF.drawer_expanded;
      return as(MOCK_PERF.drawer_expanded);

    // ---- 设备 ----
    case "list_output_endpoints":
      return as(mockOutputs());
    case "list_input_endpoints":
      return as(mockInputs());
    case "get_default_output":
      return as("{0.0.0.00000000}.{aaa}");
    case "get_default_input":
      return as("{0.0.1.00000000}.{xxx}");
    case "set_default_output":
      return as(args?.endpointId as string);
    case "set_default_input":
      return as(args?.endpointId as string);
    case "get_endpoint_volume":
      return as(0.78);
    case "set_endpoint_volume":
      return as(args?.volume as number);
    case "get_endpoint_mute":
      return as(false);
    case "set_endpoint_mute":
      return as(args?.mute as boolean);
    case "probe_system_audio":
      return as(MOCK_SYS_AUDIO);

    case "list_devices":
    case "list_devices_cached":
      return as(
        mockOutputs().map((o, i) => ({
          index: i,
          label: o.friendly_name,
          endpoint_id: o.endpoint_id,
          online: true,
        })),
      );
    case "enumerate_outputs":
      return as(
        mockOutputs().map((o) => ({
          endpoint_id: o.endpoint_id,
          friendly_name: o.friendly_name,
          format: "48000 Hz / 2ch / 16-bit",
        })),
      );

    // ---- 应用 ----
    case "list_apps":
      return as(mockApps());
    case "set_session_volume":
    case "set_session_mute":
    case "set_branch_ratio":
    case "set_branch_delay":
    case "set_app_branches":
    case "remember_app_route":
      return as(true);
    case "refresh_sessions":
      return as(3);
    case "effective_gain":
      return as(1.0);

    // ---- 路由 ----
    case "probe_route_support":
      return as(MOCK_ROUTE_SUPPORT);
    case "route_app":
      return as({
        ok: true,
        degraded: false,
        endpoint_id: args?.endpointId as string,
        wanted_label: null,
        notice: "已设置。正在播放的声音不会立刻切换 —— 需重启该应用（或切歌）后才走新设备。",
      } satisfies RouteResult);
    case "restore_app_routing":
    case "clear_all_routing":
      return as(true);
    case "get_app_route":
      return as(null);
    case "list_route_memory":
      return as([]);

    // ---- DSP ----
    case "get_dsp_settings":
      return as({ ...MOCK_DSP });
    case "set_denoise":
      MOCK_DSP.denoise_enabled = args?.enabled as boolean;
      MOCK_DSP.denoise_mix = args?.mix as number;
      return as({ ...MOCK_DSP });
    case "set_eq_enabled":
      MOCK_DSP.eq_enabled = args?.enabled as boolean;
      MOCK_DSP.preamp_db = args?.preampDb as number;
      return as({ ...MOCK_DSP });
    case "set_eq_band":
      MOCK_DSP.band_gains[args?.index as number] = args?.gainDb as number;
      return as({ ...MOCK_DSP });
    case "set_eq_bands":
      MOCK_DSP.band_gains = args?.gains as number[];
      return as({ ...MOCK_DSP });
    case "load_eqapo_config":
      return as([]);

    // ---- 引导 ----
    case "onboarding_completed":
      return as(true); // 截图时跳过引导，直接看主界面
    case "onboarding_begin":
    case "onboarding_step":
      return as(undefined);
    case "onboarding_finish":
      return as(8.04);
    case "enable_multi_out":
      return as([]);

    // ---- 配方 ----
    case "list_profiles":
      return as([...MOCK_PROFILES]);
    case "apply_profile":
      return as(`已应用配方「${args?.name}」`);
    case "save_profile":
    case "delete_profile":
      return as(undefined);

    // ---- 虚拟音频 ----
    case "get_virtual_audio_status":
      return as({
        status: "ready",
        available: true,
        message: "虚拟音频已就绪",
        cable_count: 2,
        port: 3240,
      });

    default:
      console.warn(`[mock] 未实现: ${cmd}`);
      return as(undefined);
  }
}

/** 判断是否处于浏览器调试模式 */
export function isBrowserMock(): boolean {
  // Tauri 会注入 __TAURI_INTERNALS__；没有就是浏览器
  return !(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}
