/**
 * 浏览器开发预览专用 Mock IPC：蓝牙接收状态处理（仅无 Tauri 宿主时启用）。
 */
import type { CodProfilePreset } from "../../api/types";
import { mockStore, UNHANDLED } from "../state";

export function handleBluetoothSinkMock(
  cmd: string,
  args?: Record<string, unknown>,
): unknown {
  switch (cmd) {
    case "get_bt_sink_status":
    case "refresh_bt_sink_devices":
      return { ...mockStore.btSink };

    case "set_bt_sink_active": {
      const active = Boolean(args?.active);
      mockStore.settings = { ...mockStore.settings, bt_sink_enabled: active };
      mockStore.btSink = {
        ...mockStore.btSink,
        active,
        overall_state: active ? "listening" : "inactive",
        adapter: {
          ...mockStore.btSink.adapter,
          discoverable: active && mockStore.settings.bt_sink_auto_discover,
          discoverable_remaining_secs:
            active && mockStore.settings.bt_sink_auto_discover ? 120 : 0,
        },
      };
      return { ...mockStore.btSink };
    }

    case "set_bt_discoverable": {
      const discoverable = Boolean(args?.discoverable);
      const dur = Number(args?.durationSecs ?? 120);
      mockStore.btSink = {
        ...mockStore.btSink,
        adapter: {
          ...mockStore.btSink.adapter,
          discoverable,
          discoverable_remaining_secs: discoverable ? dur : 0,
        },
      };
      return { ...mockStore.btSink };
    }

    case "set_bt_sink_preferences": {
      mockStore.settings = {
        ...mockStore.settings,
        bt_sink_auto_discover: Boolean(args?.autoDiscover),
        bt_sink_auto_reconnect: Boolean(args?.autoReconnect),
      };
      return { ...mockStore.settings };
    }

    case "connect_bt_sink_device": {
      const devId = String(args?.deviceId ?? "");
      const target = mockStore.btSink.devices.find((d) => d.id === devId);
      if (target) {
        mockStore.btSink = {
          ...mockStore.btSink,
          active: true,
          overall_state: "streaming",
          connected_device_id: target.id,
          connected_device_name: target.name,
          devices: mockStore.btSink.devices.map((d) => ({
            ...d,
            state: d.id === target.id ? "connected" : "idle",
            is_last_connected: d.id === target.id,
          })),
        };
      }
      return { ...mockStore.btSink };
    }
    case "disconnect_bt_sink_device": {
      const devId = String(args?.deviceId ?? "");
      mockStore.btSink = {
        ...mockStore.btSink,
        overall_state: mockStore.btSink.active ? "listening" : "inactive",
        connected_device_id:
          mockStore.btSink.connected_device_id === devId
            ? null
            : mockStore.btSink.connected_device_id,
        connected_device_name:
          mockStore.btSink.connected_device_id === devId
            ? null
            : mockStore.btSink.connected_device_name,
        devices: mockStore.btSink.devices.map((d) =>
          d.id === devId ? { ...d, state: "ready" } : d,
        ),
      };
      return { ...mockStore.btSink };
    }
    case "reconnect_bt_sink_stream":
    case "open_bt_system_settings":
    case "open_bt_about_settings":
      return { ...mockStore.btSink };

    case "apply_bt_cod_preset": {
      const preset = (args?.preset as CodProfilePreset) ?? "default";
      const reloadAdapter = Boolean(args?.reloadAdapter);
      mockStore.settings = { ...mockStore.settings, bt_sink_cod_preset: preset };
      mockStore.btSink = {
        ...mockStore.btSink,
        cod: {
          ...mockStore.btSink.cod,
          configured_preset: preset,
          pending_reload: !reloadAdapter && preset !== "default",
        },
      };
      return { ...mockStore.btSink };
    }

    case "recover_bt_adapter": {
      mockStore.settings = { ...mockStore.settings, bt_sink_cod_preset: "default" };
      mockStore.btSink = {
        ...mockStore.btSink,
        adapter: {
          ...mockStore.btSink.adapter,
          has_adapter: true,
          radio_state: "on",
          adapter_error: null,
        },
        cod: {
          ...mockStore.btSink.cod,
          configured_preset: "default",
          pending_reload: false,
          has_backup: false,
        },
      };
      return { ...mockStore.btSink };
    }

    default:
      return UNHANDLED;
  }
}
