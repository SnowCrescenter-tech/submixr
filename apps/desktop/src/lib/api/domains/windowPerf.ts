/**
 * 窗口控制、性能采样、系统主题与毛玻璃效果 IPC 调用。
 */
import { Channel } from "@tauri-apps/api/core";
import { BROWSER_MOCK, invoke } from "../transport";
import type { AppSettings, PerfReport, WindowFrameInfo } from "../types";

export type WorkspaceSettingsSection = "general" | "denoise" | "engine" | "appearance";
export type WorkspaceRoute =
  | "apps"
  | "devices"
  | "bluetooth"
  | "settings"
  | `settings:${WorkspaceSettingsSection}`
  | `apps:${string}`;

// 每个窗口独立保存监测端点。重复刷新混音快照时，复用已发出的相同请求。
let meterFocus: {
  outputId: string | null;
  inputId: string | null;
  request: Promise<void>;
} | undefined;

function setMeterFocus(outputId: string | null, inputId: string | null): Promise<void> {
  if (meterFocus?.outputId === outputId && meterFocus.inputId === inputId) {
    return meterFocus.request;
  }
  const request = invoke<void>("set_meter_focus", { outputId, inputId }).catch((error) => {
    // 允许下次刷新重试，较早请求的失败不能覆盖更新的选择。
    if (meterFocus?.request === request) meterFocus = undefined;
    throw error;
  });
  meterFocus = { outputId, inputId, request };
  return request;
}

export const windowPerfApi = {
  getPerf: () => invoke<PerfReport>("get_perf"),

  /** 仅可见且有电平条时订阅，收帧确认使慢窗口的未处理消息有上限。 */
  streamMeter(
    receive: (frame: ArrayBuffer) => void,
    disconnected: () => void,
    idle: () => boolean,
    sources: { output: boolean; mic: boolean; sessions: boolean },
  ) {
    if (BROWSER_MOCK) return;
    let active = true;
    let count = 0;
    const frames = new Channel<ArrayBuffer>((frame) => {
      if (!active) return;
      receive(frame);
      // 每五帧确认一次，与宿主 ACK_FRAMES 对齐。
      if (active && ++count % 5 === 0) {
        void invoke("update_meter_stream", { id: frames.id, active: true, idle: idle() }).catch(() => {});
      }
    });
    const ended = () => {
      if (active) disconnected();
    };
    void invoke("stream_meter", { frames, sources }).then(ended, ended);
    return () => {
      active = false;
      void invoke("update_meter_stream", { id: frames.id, active: false, idle: false }).catch(() => {});
    };
  },

  /** 每次恢复读取时首帧要求重新采样，后续允许双窗复用同一周期的样本。 */
  pollMeter: async (fresh = false): Promise<ArrayBuffer> => {
    const res = await invoke<ArrayBuffer | number[]>("poll_meter", { fresh });
    if (res instanceof ArrayBuffer) return res;
    if (Array.isArray(res)) return new Uint8Array(res).buffer as ArrayBuffer;
    return new ArrayBuffer(0);
  },

  hidePopover: () => invoke<void>("hide_popover"),
  hideTrayMenu: () => invoke<void>("hide_tray_menu"),
  setTrayMenuHeight: (height: number) => invoke<void>("set_tray_menu_height", { height }),
  trayMenuAction: (
    action: "show" | "apps" | "devices" | "bluetooth" | "settings" | "hide" | "quit",
  ) => invoke<void>("tray_menu_action", { action }),
  openWorkspace: (tab?: WorkspaceRoute) =>
    invoke<boolean>("open_workspace", { tab: tab ?? "apps" }),
  getWorkspaceTab: () => invoke<string>("get_workspace_tab"),
  closeWorkspace: () => invoke<void>("close_workspace"),
  minimizeWorkspace: () => invoke<void>("minimize_workspace"),
  setPopoverHeight: (height: number) => invoke<void>("set_popover_height", { height }),
  setMeterFocus,
  toggleDrawer: () => invoke<boolean>("toggle_drawer"),
  /** 读取操作系统应用主题："light" | "dark" */
  getSystemTheme: () => invoke<"light" | "dark">("get_system_theme"),
  /** 读取窗口 DWM 原生圆角与毛玻璃材质能力 */
  getWindowFrameInfo: () => invoke<WindowFrameInfo>("get_window_frame_info"),
  /** 切换主题时同步 DWM 沉浸色 */
  syncWindowBackdrop: (theme: "dark" | "light") =>
    invoke<WindowFrameInfo>("sync_window_backdrop", { theme }),
  /** 调整并持久化毛玻璃背景不透明度（0.35..=0.95） */
  setGlassOpacity: (opacity: number) => invoke<AppSettings>("set_glass_opacity", { opacity }),
};
