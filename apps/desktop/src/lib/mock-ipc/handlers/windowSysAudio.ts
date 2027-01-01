/**
 * 模拟窗口调度、20Hz 二进制电平采样与系统音频控制。
 */
import type {
  AudioDefaultRole,
  AudioDeviceFlow,
  BluetoothAudioSnapshot,
  EndpointItem,
  ManagedAudioDevice,
  ManagedAudioDevicesResponse,
  WirelessBatteryInfo,
} from "../../api/types";
import { BT_MIC_ID, BT_SPEAKER_ID, buildMockInputs, MOCK_PHYS_DEVICES, PHYS_A_ID, PHYS_C_ID } from "../fixtures/devices";
import { mockStore, UNHANDLED } from "../state";

// 仅供开发预览。断开后保留配对数据，播放与通话端点跟随同一台耳机切换。
const paired = [
  { id: "bt-headset", name: "WH-1000XM5", is_headset: true, endpoint_ids: [PHYS_C_ID, BT_MIC_ID], connected: true },
  { id: "bt-speaker", name: "JBL Charge 5", is_headset: false, endpoint_ids: [BT_SPEAKER_ID], connected: false },
];

function mockBluetoothSnapshot(): BluetoothAudioSnapshot {
  return {
    radio_available: true,
    devices: paired.map((item) => ({
      ...item,
      container_id: MOCK_PHYS_DEVICES.find((dev) => item.endpoint_ids.includes(dev.endpoint_id))!.container_id,
      can_connect: true,
      can_disconnect: true,
    }))
      .sort((a, b) => Number(b.connected) - Number(a.connected)),
  };
}

async function changeBluetoothConnection(id: string, connected: boolean): Promise<void> {
  const target = paired.find((item) => item.id === id);
  if (!target) throw new Error("找不到已配对的蓝牙音频设备");
  await new Promise((resolve) => setTimeout(resolve, 180));
  target.connected = connected;
  for (const endpoint of target.endpoint_ids) {
    if (mockStore.endpointStates.get(endpoint) !== "disabled") {
      mockStore.endpointStates.set(endpoint, connected ? "active" : "unplugged");
      const output = MOCK_PHYS_DEVICES.find((d) => d.endpoint_id === endpoint);
      if (output) output.online = connected;
    }
    if (!connected && mockStore.defaultOutId === endpoint) mockStore.defaultOutId = PHYS_A_ID;
    if (!connected && mockStore.defaultOutCommId === endpoint) mockStore.defaultOutCommId = PHYS_A_ID;
    if (!connected && mockStore.defaultInId === endpoint) mockStore.defaultInId = "{0.0.1.00000000}.{mic-usb}";
    if (!connected && mockStore.defaultInCommId === endpoint) mockStore.defaultInCommId = "{0.0.1.00000000}.{mic-usb}";
  }
  window.dispatchEvent(new CustomEvent("submixr-mock:routes-updated"));
}

function activeInputs() {
  return buildMockInputs(mockStore.defaultInId)
    .filter((d) => mockStore.endpointStates.get(d.endpoint_id) === "active");
}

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
      // 蓝牙会话与普通应用分开保存。只为当前音源生成电平，断开后不复用旧会话。
      const bt = mockStore.btSink;
      if (!mockStore.emptyOverride && bt.overall_state === "streaming" && bt.connected_device_id) {
        const source = mockStore.btSources.get(bt.connected_device_id);
        if (source?.active) rows.push([source.hash, source.session_muted ? 0 : wave(2.6)]);
      }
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
    case "hide_tray_menu":
    case "set_tray_menu_height":
    case "tray_menu_action":
    case "close_workspace":
    case "minimize_workspace":
    case "set_popover_height":
    case "set_meter_focus":
      return undefined;
    case "open_workspace":
      mockStore.workspaceTab = typeof args?.tab === "string" && args.tab.trim() ? args.tab : "apps";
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
      return activeInputs();
    case "list_output_endpoints":
      return MOCK_PHYS_DEVICES.filter((d) => d.online).map((d) => ({
        endpoint_id: d.endpoint_id,
        friendly_name: d.friendly_name,
      })) satisfies EndpointItem[];
    case "list_input_endpoints":
      return activeInputs().map((i) => ({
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
    case "list_bluetooth_audio_devices":
      return mockBluetoothSnapshot();
    case "set_bluetooth_audio_connected":
      return changeBluetoothConnection(String(args?.deviceId), Boolean(args?.connected));
    case "list_managed_audio_devices": {
      const flow: AudioDeviceFlow = args?.flow === "capture" ? "capture" : "render";
      const includeInactive = Boolean(args?.includeInactive);
      const mockHeadsetBattery: WirelessBatteryInfo = {
        key: "bt:wh-1000xm5",
        name: "WH-1000XM5",
        via: "Bluetooth",
        kind: "headset",
        percent: 82,
        detail: "",
        level_text: "",
        charging: false,
        full: false,
        asleep: false,
        vid: 0x054c,
        updated_at_epoch_ms: Date.now() - 45_000,
        batteries: [],
      };
      const otherBatteries: WirelessBatteryInfo[] = [
        {
          key: "hid:gpx-superlight",
          name: "Logitech G Pro X Superlight",
          via: "2.4GHz HID",
          kind: "mouse",
          percent: 68,
          detail: "",
          level_text: "",
          charging: false,
          full: false,
          asleep: false,
          vid: 0x046d,
          updated_at_epoch_ms: Date.now() - 120_000,
          batteries: [],
        },
      ];
      const baseList =
        flow === "capture"
          ? buildMockInputs(mockStore.defaultInId).map((d) => ({
              endpoint_id: d.endpoint_id,
              friendly_name: d.friendly_name,
              format: "48kHz / 24bit",
              container_id: d.container_id,
            }))
          : MOCK_PHYS_DEVICES.map((d) => ({
              endpoint_id: d.endpoint_id,
              friendly_name: d.friendly_name,
              format: "48kHz / 32bit",
              container_id: d.container_id,
            }));

      const devices: ManagedAudioDevice[] = baseList
        .map((d) => {
          const st = mockStore.endpointStates.get(d.endpoint_id) ?? "active";
          return {
            endpoint_id: d.endpoint_id,
            flow,
            friendly_name: d.friendly_name,
            device_desc: d.friendly_name,
            container_id: d.container_id,
            state: st,
            format: st === "active" ? d.format : "",
            volume: mockStore.endpointVols.get(d.endpoint_id) ?? 0.78,
            muted: mockStore.endpointMutes.get(d.endpoint_id) ?? false,
            is_default:
              flow === "capture"
                ? d.endpoint_id === mockStore.defaultInId
                : d.endpoint_id === mockStore.defaultOutId,
            is_default_comm:
              flow === "capture"
                ? d.endpoint_id === mockStore.defaultInCommId
                : d.endpoint_id === mockStore.defaultOutCommId,
            battery: [BT_MIC_ID, PHYS_C_ID].includes(d.endpoint_id) && st === "active" ? mockHeadsetBattery : null,
          };
        })
        .filter((d) => includeInactive || d.state === "active");

      return {
        flow,
        devices,
        other_batteries: otherBatteries,
        battery_updated_at_ms: Date.now(),
        policy_config_available: true,
      } satisfies ManagedAudioDevicesResponse;
    }
    case "set_device_default_role": {
      const id = String(args?.endpointId ?? "");
      const flow: AudioDeviceFlow = args?.flow === "capture" ? "capture" : "render";
      const role = String(args?.role ?? "all") as AudioDefaultRole;
      if (flow === "capture") {
        if (role === "default" || role === "all") mockStore.defaultInId = id;
        if (role === "communications" || role === "all") mockStore.defaultInCommId = id;
      } else {
        if (role === "default" || role === "all") mockStore.defaultOutId = id;
        if (role === "communications" || role === "all") mockStore.defaultOutCommId = id;
      }
      return id;
    }
    case "set_audio_device_enabled": {
      const id = String(args?.endpointId ?? "");
      const enabled = Boolean(args?.enabled);
      const owner = paired.find((d) => d.endpoint_ids.includes(id));
      const next = enabled ? (owner && !owner.connected ? "unplugged" : "active") : "disabled";
      mockStore.endpointStates.set(id, next);
      const output = MOCK_PHYS_DEVICES.find((item) => item.endpoint_id === id);
      if (output) output.online = next === "active";
      return next;
    }
    case "open_windows_sound_panel":
      return undefined;
    default:
      return UNHANDLED;
  }
}
