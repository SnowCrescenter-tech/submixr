/**
 * Mock IPC：应用会话列表、Per-App 自定义多设备路由与数据面分支控制处理器。
 */
import type { AudioEngineStatus, RouteResult } from "../../api/types";
import { MOCK_PHYS_DEVICES, type InternalApp } from "../fixtures/devices";
import { mockStore, resolveAppRow, UNHANDLED } from "../state";

function currentSource(): InternalApp | undefined {
  const bt = mockStore.btSink;
  const id = bt.connected_device_id;
  if (!id || bt.overall_state !== "streaming") return;
  if (!mockStore.btSources.has(id)) {
    mockStore.btSources.set(id, {
      hash: 0x61000000 + mockStore.btSources.size, exe_name: "svchost.exe",
      display_name: bt.connected_device_name || "蓝牙音源",
      exe_path: null, icon_data_url: "", session_count: 1, pid: 0, active: true,
      session_volume: 0.64, session_muted: false, assigned_cable: null, desired: [],
    });
  }
  return mockStore.btSources.get(id);
}

function session(hash: unknown) {
  const source = currentSource();
  return source && source.hash === hash ? source : mockStore.apps.find((a) => a.hash === hash);
}

function visibleRows() {
  if (mockStore.emptyOverride) return [];
  const hidden = new Set(mockStore.settings.blacklisted_apps.map((x) => x.toLowerCase()));
  const rows = mockStore.apps.filter((a) => !hidden.has(a.exe_name.toLowerCase())).map(resolveAppRow);
  const source = currentSource();
  if (source) {
    const row = resolveAppRow(source);
    row.is_bluetooth = true;
    row.bluetooth_device_id = mockStore.btSink.connected_device_id;
    row.active_render_endpoint_id = mockStore.btSink.render_endpoint_id ?? mockStore.defaultOutId;
    rows.push(row);
  }
  return rows;
}

export function handleRoutingMock(cmd: string, args?: Record<string, unknown>): unknown {
  switch (cmd) {
    case "list_devices":
    case "list_devices_cached":
      return MOCK_PHYS_DEVICES.map((d, index) => ({
        index,
        label: d.friendly_name,
        endpoint_id: d.endpoint_id,
        online: d.online,
      }));
    case "enumerate_outputs":
      return MOCK_PHYS_DEVICES.filter((d) => d.online).map((d) => ({
        endpoint_id: d.endpoint_id,
        friendly_name: d.friendly_name,
        format: d.format,
      }));
    case "get_popover_app_counts": {
      if (mockStore.emptyOverride) return { total: 0, custom: 0 };
      const bl = new Set(mockStore.settings.blacklisted_apps.map((x) => x.toLowerCase()));
      const visible = mockStore.apps.filter((a) => !bl.has(a.exe_name.toLowerCase()));
      const custom = visible.filter((a) => a.desired.length > 0).length;
      return { total: visible.length, custom };
    }
    case "get_popover_mixer_snapshot": {
      const rows = visibleRows();
      const all_outputs = MOCK_PHYS_DEVICES.filter((d) => d.online).map((d) => ({
        endpoint_id: d.endpoint_id,
        friendly_name: d.friendly_name,
        format: d.format,
        container_id: d.container_id,
        is_default: d.endpoint_id === mockStore.defaultOutId,
      }));
      const grouped = new Map<string, ReturnType<typeof resolveAppRow>[]>();
      let ungrouped_bluetooth = null;
      for (const app of rows) {
        if (!app.has_session) continue;
        if (app.is_bluetooth) {
          const id = app.active_render_endpoint_id;
          if (id && all_outputs.some((out) => out.endpoint_id === id)) {
            grouped.set(id, [...(grouped.get(id) ?? []), app]);
          } else {
            ungrouped_bluetooth = app;
          }
          continue;
        }
        if (!app.is_bluetooth && app.route_mode === "multi") {
          for (const target of app.effective_targets) {
            target.independent = app.multi_out_strategy === "loopback_mirror"
              ? app.active_render_endpoint_id !== target.endpoint_id
              : app.assigned_cable !== null && app.driver_ready;
          }
        }
        const targets = app.effective_targets.filter((t) => t.online).map((t) => t.endpoint_id);
        const ids = targets.length > 0 ? targets : [mockStore.defaultOutId];
        for (const epId of new Set(ids)) {
          const list = grouped.get(epId) ?? [];
          list.push(app);
          grouped.set(epId, list);
        }
      }
      const device_groups = all_outputs
        .filter((d) => d.is_default || (grouped.get(d.endpoint_id)?.length ?? 0) > 0)
        .map((d) => ({
          endpoint_id: d.endpoint_id,
          friendly_name: d.friendly_name,
          is_default: d.is_default,
          volume: mockStore.endpointVols.get(d.endpoint_id) ?? 0.8,
          muted: mockStore.endpointMutes.get(d.endpoint_id) ?? false,
          apps: grouped.get(d.endpoint_id) ?? [],
        }))
        .sort((a, b) => Number(b.is_default) - Number(a.is_default) || b.apps.length - a.apps.length);
      return {
        default_output_id: mockStore.defaultOutId,
        ungrouped_bluetooth,
        all_outputs,
        device_groups,
        default_input_id: mockStore.defaultInId,
        default_input_name: "USB 桌面麦克风 (Shure MV7)",
        default_input_muted: mockStore.endpointMutes.get(mockStore.defaultInId) ?? false,
        total_app_count: rows.length,
        custom_app_count: rows.filter((a) => a.route_mode !== "default").length,
      };
    }
    case "list_apps":
      if (mockStore.failFirstAppRead) {
        mockStore.failFirstAppRead = false;
        throw new Error("模拟首次应用读取失败");
      }
      return visibleRows();
    case "set_session_volume": {
      const a = session(args?.hash);
      if (a) a.session_volume = Math.max(0, Math.min(1, Number(args?.volume ?? 1)));
      return Boolean(a);
    }
    case "set_session_mute": {
      const a = session(args?.hash);
      if (a) a.session_muted = Boolean(args?.mute);
      return Boolean(a);
    }
    case "set_app_custom_route": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      if (mockStore.settings.blacklisted_apps.some((x) => x.toLowerCase() === exeName)) {
        throw new Error(`应用 ${exeName} 已加入软件黑名单，请先在设置中移除后再配置路由`);
      }
      const ids = (args?.endpointIds as string[]) ?? [];
      const app = mockStore.apps.find((x) => x.exe_name.toLowerCase() === exeName);
      if (!app) return null;
      const expected = args?.expectedEndpointIds as string[] | undefined;
      if (expected && (expected.length !== app.desired.length ||
        expected.some((id, i) => id !== app.desired[i].endpoint_id))) {
        throw new Error("输出配置已更改，请关闭后重新选择");
      }
      if (ids.some((id) => !app.desired.some((t) => t.endpoint_id === id)
        && !MOCK_PHYS_DEVICES.some((d) => d.endpoint_id === id && d.online))) {
        throw new Error("所选输出设备已离线或不可用");
      }
      // 与生产后端一致：虚拟驱动未就绪且非拷贝镜像策略时，拦截多设备同播提交
      if (
        ids.length >= 2 &&
        (app.strategy ?? "virtual_cable") === "virtual_cable" &&
        mockStore.mockUdeMissingScenario
      ) {
        throw new Error(
          "多设备同时输出暂不可用，请修复虚拟音频驱动或切换为「拷贝镜像」模式",
        );
      }
      if (ids.length === 0) {
        app.desired = [];
        app.assigned_cable = null;
      } else {
        const prevMap = new Map(app.desired.map((t) => [t.endpoint_id, t]));
        app.desired = ids.map((id) => {
          const prev = prevMap.get(id);
          const phys = MOCK_PHYS_DEVICES.find((d) => d.endpoint_id === id);
          return {
            endpoint_id: id,
            label: prev?.label ?? phys?.friendly_name ?? id,
            gain: prev?.gain ?? 1.0,
            muted: prev?.muted ?? false,
            delay_ms: prev?.delay_ms ?? 0,
            forceOffline: prev?.forceOffline,
          };
        });
        if (ids.length >= 2 && (app.strategy ?? "virtual_cable") === "virtual_cable" && app.assigned_cable === null) {
          app.assigned_cable = 3;
        }
      }
      return resolveAppRow(app);
    }
    case "set_app_route_strategy": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const strategy =
        String(args?.strategy ?? "virtual_cable") === "loopback_mirror"
          ? "loopback_mirror"
          : "virtual_cable";
      const app = mockStore.apps.find((x) => x.exe_name.toLowerCase() === exeName);
      if (!app) return null;
      if (
        strategy === "virtual_cable" &&
        app.desired.length >= 2 &&
        mockStore.mockUdeMissingScenario
      ) {
        throw new Error(
          "虚拟音频组件尚未完成安装，无法切回虚拟线缆多设备模式，请先修复驱动",
        );
      }
      app.strategy = strategy;
      if (strategy === "loopback_mirror") {
        app.assigned_cable = null;
      } else if (app.desired.length >= 2 && app.assigned_cable === null) {
        app.assigned_cable = 3;
      }
      return resolveAppRow(app);
    }
    case "set_app_target_mute":
    case "set_app_target_gain": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const epId = String(args?.endpointId ?? "");
      const gain = Math.max(0, Math.min(1, Number(args?.gain ?? 1)));
      const app = mockStore.apps.find((x) => x.exe_name.toLowerCase() === exeName);
      const t = app?.desired.find((x) => x.endpoint_id === epId);
      if (t && cmd === "set_app_target_mute") t.muted = Boolean(args?.muted);
      else if (t) t.gain = gain;
      return Boolean(t);
    }
    case "set_app_target_delay": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const epId = String(args?.endpointId ?? "");
      const delay = Math.max(-150, Math.min(150, Number(args?.delayMs ?? 0)));
      const app = mockStore.apps.find((x) => x.exe_name.toLowerCase() === exeName);
      const t = app?.desired.find((x) => x.endpoint_id === epId);
      if (t) t.delay_ms = delay;
      return Boolean(t);
    }
    case "reset_app_route": {
      const exeName = String(args?.exeName ?? "").toLowerCase();
      const app = mockStore.apps.find((x) => x.exe_name.toLowerCase() === exeName);
      if (app) {
        app.desired = [];
        app.assigned_cable = null;
      }
      return true;
    }
    case "clear_all_custom_routes":
      mockStore.hidden.clear();
      for (const a of mockStore.apps) {
        a.desired = [];
        a.assigned_cable = null;
      }
      return true;
    case "refresh_sessions":
      return mockStore.emptyOverride ? 0 : mockStore.apps.length;
    case "probe_route_support":
      return mockStore.routeSupport;
    case "route_app":
      return {
        ok: true,
        degraded: false,
        endpoint_id: String(args?.endpointId ?? ""),
        wanted_label: null,
        notice: "已更新定向策略",
      } satisfies RouteResult;
    case "restore_app_routing":
    case "clear_all_routing":
    case "set_branch_ratio":
    case "set_branch_delay":
    case "set_app_branches":
    case "remember_app_route":
      return true;
    case "get_app_route":
      return null;
    case "list_route_memory":
      return [];
    case "effective_gain":
      return 1.0;
    case "enable_multi_out": {
      const indices = (args?.deviceIndices as number[]) ?? [];
      return indices
        .map((idx) => MOCK_PHYS_DEVICES[idx]?.friendly_name)
        .filter((name): name is string => Boolean(name));
    }
    case "set_audio_targets": {
      mockStore.audioEngineTargets = ((args?.deviceIndices as number[]) ?? []).filter(
        (i) => i >= 0 && i < MOCK_PHYS_DEVICES.length,
      );
      return true;
    }
    case "get_audio_engine_status": {
      const branches = mockStore.audioEngineTargets.map((idx, branchIdx) => {
        const dev = MOCK_PHYS_DEVICES[idx] ?? MOCK_PHYS_DEVICES[0];
        return {
          index: branchIdx,
          label: dev.friendly_name,
          endpoint_id: dev.endpoint_id,
          state: "running" as const,
          error: null,
          attempts: 1,
          is_default_derived: false,
          format: dev.format,
          fill_ratio: 0.5,
          underflows: 0,
          overflows: 0,
          written_bytes: 192000,
          consumed_bytes: 192000,
          gain: 1.0,
          delay_ms: 0,
          capacity_bytes: 38400,
          buffer_latency_ms: 70,
          running: true,
        };
      });
      return {
        running: !mockStore.mockUdeMissingScenario && branches.length > 0,
        available: !mockStore.mockUdeMissingScenario,
        reason: mockStore.mockUdeMissingScenario ? "虚拟音频驱动未就绪" : null,
        source_label: "Submixr Virtual Audio 01",
        source_active: true,
        source_buffered: 3840,
        source_bytes_read: 576000,
        source_underruns: 0,
        uptime_secs: 42,
        branches,
        ready_branches: branches.length,
        failed_branches: 0,
        default_source: "system_default",
        notice: null,
        drift_ratios: branches.map(() => 1.0),
        excluded_own: 1,
        unsupported_format: 0,
        over_capacity: 0,
      } satisfies AudioEngineStatus;
    }
    case "restart_audio_engine":
    case "retry_failed_branches":
      return 0;
    default:
      return UNHANDLED;
  }
}
