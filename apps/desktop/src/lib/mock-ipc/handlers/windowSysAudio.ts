/**
 * Mock IPC：窗口调度、60Hz 二进制电平采样与系统音频控制处理器。
 */
import type { EndpointItem } from "../../api/types";
import { buildMockInputs, MOCK_PHYS_DEVICES } from "../fixtures/devices";
import { mockStore, UNHANDLED } from "../state";

export function handleWindowAndSysAudioMock(
  cmd: string,
  args?: Record<string, unknown>,
): unknown {
  switch (cmd) {
    case "get_perf":
      return { ...mockStore.perf, onboarding_done: mockStore.settings.onboarding_completed };
    case "poll_meter": {
      const t = performance.now() / 1000;
      const wave = (phase: number) => Math.abs(Math.sin(t * 2.2 + phase)) * 0.82;
      const out = wave(0);
      const mic = wave(1.7) * 0.62;
      const rows = mockStore.emptyOverride
        ? []
        : mockStore.apps.map(
            (a, idx) =>
              [a.hash, a.session_muted || !a.active ? 0 : wave(idx * 0.8)] as [number, number],
          );
      const buf = new ArrayBuffer(16 + 8 * rows.length);
      const dv = new DataView(buf);
      dv.setUint32(0, mockStore.frameSeq++, true);
      dv.setFloat32(4, out, true);
      dv.setFloat32(8, mic, true);
      dv.setUint32(12, rows.length, true);
      rows.forEach(([hash, peak], i) => {
        const off = 16 + 8 * i;
        dv.setUint32(off, hash, true);
        dv.setFloat32(off + 4, peak, true);
      });
      return buf;
    }

    case "hide_popover":
    case "close_workspace":
    case "minimize_workspace":
    case "set_popover_height":
    case "set_meter_focus":
      return undefined;
    case "open_workspace":
      mockStore.workspaceTab =
        (args?.tab as "apps" | "bluetooth" | "settings") ?? "apps";
      return true;
    case "get_workspace_tab":
      return mockStore.workspaceTab;
    case "toggle_drawer":
      mockStore.perf.drawer_expanded = !mockStore.perf.drawer_expanded;
      return mockStore.perf.drawer_expanded;
    case "get_system_theme":
      return (
        mockStore.mockThemeParam ??
        (typeof window !== "undefined" &&
        window.matchMedia &&
        window.matchMedia("(prefers-color-scheme: light)").matches
          ? "light"
          : "dark")
      );

    case "list_physical_outputs":
      return MOCK_PHYS_DEVICES.filter((d) => d.online).map((d) => ({
        ...d,
        is_default: d.endpoint_id === mockStore.defaultOutId,
      }));
    case "list_physical_inputs":
      return buildMockInputs(mockStore.defaultInId);
    case "list_output_endpoints":
      return MOCK_PHYS_DEVICES.filter((d) => d.online).map((d) => ({
        endpoint_id: d.endpoint_id,
        friendly_name: d.friendly_name,
      })) satisfies EndpointItem[];
    case "list_input_endpoints":
      return buildMockInputs(mockStore.defaultInId).map((i) => ({
        endpoint_id: i.endpoint_id,
        friendly_name: i.friendly_name,
      }));
    case "get_default_output":
      return mockStore.defaultOutId;
    case "get_default_input":
      return mockStore.defaultInId;
    case "set_default_output":
      mockStore.defaultOutId = args?.endpointId as string;
      return mockStore.defaultOutId;
    case "set_default_input":
      mockStore.defaultInId = args?.endpointId as string;
      return mockStore.defaultInId;
    case "get_endpoint_volume":
      return mockStore.endpointVols.get(args?.endpointId as string) ?? 0.78;
    case "set_endpoint_volume": {
      const id = args?.endpointId as string;
      const v = Math.max(0, Math.min(1, Number(args?.volume ?? 0.78)));
      mockStore.endpointVols.set(id, v);
      return v;
    }
    case "get_endpoint_mute":
      return mockStore.endpointMutes.get(args?.endpointId as string) ?? false;
    case "set_endpoint_mute": {
      const id = args?.endpointId as string;
      const m = Boolean(args?.mute);
      mockStore.endpointMutes.set(id, m);
      return m;
    }
    case "probe_system_audio":
      return mockStore.sysAudio;
    case "play_volume_preview_tone":
      return true;
    default:
      return UNHANDLED;
  }
}
