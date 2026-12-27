/**
 * Mock IPC：设置配置、调试日志、驱动诊断修复、开机自启、快捷键与矩阵状态处理器。
 */
import type {
  AppSettings,
  DebugLogLevel,
  DriverHealth,
  MatrixStatus,
  RunningProcess,
  VirtualAudioStatus,
} from "../../api/types";
import desktopPkg from "../../../../package.json";
import { MOCK_PHYS_DEVICES, PHYS_A_ID, PHYS_B_ID, PHYS_C_ID } from "../fixtures/devices";
import { mockStore, UNHANDLED } from "../state";

export function handleSettingsOpsMock(cmd: string, args?: Record<string, unknown>): unknown {
  switch (cmd) {
    case "get_app_version":
      return desktopPkg.version;
    case "get_app_settings":
      return { ...mockStore.settings };
    case "set_apps_view_mode":
      mockStore.settings.apps_view_mode = args?.mode === "grid" ? "grid" : "list";
      return { ...mockStore.settings };
    case "set_engine_settings":
      mockStore.settings.buffer_profile =
        (args?.bufferProfile as AppSettings["buffer_profile"]) ?? "balanced";
      mockStore.settings.virtual_cable_count = Math.max(
        2,
        Math.min(12, Number(args?.virtualCableCount ?? 4)),
      );
      return { ...mockStore.settings };
    case "set_experimental_bt_sink": {
      const enabled = Boolean(args?.enabled);
      mockStore.settings.experimental_bt_sink = enabled;
      if (!enabled) {
        mockStore.settings.bt_sink_enabled = false;
        mockStore.btSink = {
          ...mockStore.btSink,
          active: false,
          overall_state: "inactive",
          connected_device_id: null,
          connected_device_name: null,
        };
      }
      return { ...mockStore.settings };
    }
    case "set_experimental_audio_devices": {
      mockStore.settings.experimental_audio_devices = Boolean(args?.enabled);
      return { ...mockStore.settings };
    }
    case "get_window_frame_info":
    case "sync_window_backdrop":
      return { ...mockStore.frameInfo };
    case "set_glass_opacity": {
      const val = Number(args?.opacity ?? 0.78);
      mockStore.settings.glass_opacity = Number.isFinite(val)
        ? Math.max(0.35, Math.min(0.95, val))
        : 0.78;
      return { ...mockStore.settings };
    }
    case "get_debug_log_info":
      return { ...mockStore.debugLog };
    case "set_debug_logging": {
      const enabled = Boolean(args?.enabled);
      mockStore.settings.debug_logging = enabled;
      mockStore.debugLog = {
        ...mockStore.debugLog,
        enabled,
        file_count: enabled ? Math.max(1, mockStore.debugLog.file_count) : mockStore.debugLog.file_count,
        total_bytes: enabled
          ? Math.max(256, mockStore.debugLog.total_bytes)
          : mockStore.debugLog.total_bytes,
      };
      return { ...mockStore.debugLog };
    }
    case "set_debug_log_level": {
      const lv = String(args?.level ?? "info").toLowerCase();
      const safeLv: DebugLogLevel =
        lv === "error" || lv === "warn" || lv === "info" || lv === "debug" || lv === "trace"
          ? lv
          : "info";
      mockStore.settings.debug_log_level = safeLv;
      mockStore.debugLog = { ...mockStore.debugLog, level: safeLv };
      return { ...mockStore.debugLog };
    }
    case "export_diagnostic_report":
      return "C:\\Users\\Demo\\AppData\\Roaming\\Submixr\\logs\\submixr-diag-20261124-131500.txt";
    case "get_driver_health":
      return mockStore.mockUdeMissingScenario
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
              "driver_files_present=true, service_registered=false, filter_service_registered=true, 安装标记=已记录（仅驱动包暂存在 DriverStore，尚未注册内核服务并创建虚拟设备节点）",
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
          } satisfies DriverHealth);
    case "retry_virtual_audio":
    case "repair_virtual_driver":
      mockStore.mockUdeMissingScenario = false;
      return {
        status: "ready",
        available: true,
        message: "虚拟音频已就绪",
        detail: null,
        repairable: false,
        cable_count: 1,
        max_cables: mockStore.settings.virtual_cable_count,
        dynamic_mode: true,
        port: 3240,
      } satisfies VirtualAudioStatus;
    case "open_debug_log_dir":
    case "append_frontend_log":
      return undefined;
    case "clear_debug_logs":
      mockStore.debugLog = { ...mockStore.debugLog, file_count: 0, total_bytes: 0 };
      return { ...mockStore.debugLog };
    case "get_matrix_status": {
      const bufferMs =
        mockStore.settings.buffer_profile === "low"
          ? 80
          : mockStore.settings.buffer_profile === "stable"
            ? 250
            : 140;
      if (mockStore.mockUdeMissingScenario) {
        return {
          running: false,
          buffer_ms: bufferMs,
          total_cables: mockStore.settings.virtual_cable_count,
          active_cables: 0,
          outputs: [],
        } satisfies MatrixStatus;
      }
      const activeCables = new Set(
        mockStore.apps.map((a) => a.assigned_cable).filter((c) => c !== null),
      ).size;
      return {
        running: true,
        buffer_ms: bufferMs,
        total_cables: mockStore.settings.virtual_cable_count,
        active_cables: activeCables,
        outputs: [
          { endpoint_id: PHYS_A_ID, label: MOCK_PHYS_DEVICES[0].friendly_name, state: "running", error: null, feed_count: 1, fill_ratio: 0.5, buffer_latency_ms: bufferMs * 0.5, underflows: 0, overflows: 0 },
          { endpoint_id: PHYS_B_ID, label: MOCK_PHYS_DEVICES[1].friendly_name, state: "running", error: null, feed_count: 2, fill_ratio: 0.51, buffer_latency_ms: bufferMs * 0.5, underflows: 0, overflows: 0 },
          { endpoint_id: PHYS_C_ID, label: MOCK_PHYS_DEVICES[2].friendly_name, state: "running", error: null, feed_count: 2, fill_ratio: 0.49, buffer_latency_ms: bufferMs * 0.5, underflows: 0, overflows: 0 },
        ],
      } satisfies MatrixStatus;
    }
    case "get_startup_status":
      return { ...mockStore.startup };
    case "set_startup_config": {
      const enabled = Boolean(args?.enabled);
      const admin = enabled && Boolean(args?.runAsAdmin);
      const delay = [0, 15, 30].includes(Number(args?.delaySecs)) ? Number(args?.delaySecs) : 0;
      mockStore.startup = {
        ...mockStore.startup,
        autostart_enabled: enabled,
        run_as_admin: admin,
        delay_secs: enabled ? delay : 0,
        backend: !enabled ? "none" : admin ? "task_admin" : delay > 0 ? "task_user" : "registry",
      };
      mockStore.settings.startup_delay_secs = mockStore.startup.delay_secs;
      return { ...mockStore.startup };
    }
    case "restart_as_admin":
      mockStore.startup = { ...mockStore.startup, is_elevated: true };
      return undefined;
    case "get_hotkey_status":
      return { ...mockStore.hotkeys };
    case "set_hotkeys": {
      const micMute = String(args?.micMute ?? "").trim();
      const outMute = String(args?.outMute ?? "").trim();
      if (micMute && outMute && micMute.toLowerCase() === outMute.toLowerCase()) {
        throw new Error("麦克风静音与主输出静音不能设置为相同的快捷键");
      }
      mockStore.settings.hotkey_mic_mute = micMute;
      mockStore.settings.hotkey_out_mute = outMute;
      mockStore.hotkeys = {
        mic_mute: micMute,
        out_mute: outMute,
        mic_registered: micMute.length > 0,
        out_registered: outMute.length > 0,
        mic_error: null,
        out_error: null,
      };
      return { ...mockStore.hotkeys };
    }
    case "set_hotkeys_suspended":
      return undefined;
    case "get_virtual_audio_status":
      return mockStore.mockUdeMissingScenario
        ? ({
            status: "driver_missing",
            available: false,
            message:
              "虚拟音频组件尚未完成安装，单设备切换、应用音量与均衡器不受影响。请点击「一键修复」或重新运行安装程序启用多设备支持。",
            detail:
              "driver_files_present=true, service_registered=false, filter_service_registered=true, 安装标记=已记录（仅驱动包暂存在 DriverStore，尚未注册内核服务并创建虚拟设备节点）",
            repairable: true,
            cable_count: 0,
            max_cables: mockStore.settings.virtual_cable_count,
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
            max_cables: mockStore.settings.virtual_cable_count,
            dynamic_mode: true,
            port: 3240,
          } satisfies VirtualAudioStatus);
    case "add_blacklisted_app": {
      const raw = String(args?.exeName ?? "").trim();
      const base = (raw.split(/[\\/]/).pop() ?? raw).trim().toLowerCase();
      if (!base) throw new Error("请输入有效的应用可执行文件名");
      if (base === "submixr.exe" || base === "submixr-desktop.exe") {
        throw new Error("不能将 Submixr 自身加入黑名单");
      }
      if (mockStore.settings.blacklisted_apps.includes(base)) throw new Error("该应用已在黑名单中");
      const matched = mockStore.apps.find((a) => a.exe_name.toLowerCase() === base);
      if (matched?.desired.length && !args?.confirmed) return null;
      const id = mockStore.nextHideId++;
      mockStore.hidden.set(base, {
        id,
        route: matched && structuredClone({
          desired: matched.desired,
          assigned_cable: matched.assigned_cable,
          strategy: matched.strategy,
        }),
      });
      mockStore.settings.blacklisted_apps = [...mockStore.settings.blacklisted_apps, base];
      if (matched) {
        matched.desired = [];
        matched.assigned_cable = null;
      }
      return { settings: { ...mockStore.settings }, undo_id: id };
    }
    case "remove_blacklisted_app": {
      const raw = String(args?.exeName ?? "").trim();
      const base = (raw.split(/[\\/]/).pop() ?? raw).trim().toLowerCase();
      if (args?.undoId != null) {
        const saved = mockStore.hidden.get(base);
        const app = mockStore.apps.find((a) => a.exe_name.toLowerCase() === base);
        if (!saved || saved.id !== args.undoId || app?.desired.length) {
          throw new Error("撤销已失效，路由或黑名单已更改");
        }
        if (app && saved.route) Object.assign(app, saved.route);
      }
      mockStore.hidden.delete(base);
      mockStore.settings.blacklisted_apps = mockStore.settings.blacklisted_apps.filter(
        (x) => x.toLowerCase() !== base,
      );
      return { ...mockStore.settings };
    }
    case "clear_blacklisted_apps":
      mockStore.hidden.clear();
      mockStore.settings.blacklisted_apps = [];
      return { ...mockStore.settings };
    case "list_running_process_names": {
      const bl = new Set(mockStore.settings.blacklisted_apps.map((x) => x.toLowerCase()));
      const candidates = [
        ...mockStore.apps.map((a) => a.exe_name),
        "NahimicSvc64.exe",
        "RtkAudUService64.exe",
        "WavesSvc64.exe",
      ];
      const uniq = Array.from(new Set(candidates)).filter((n) => !bl.has(n.toLowerCase()));
      return uniq.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
    }
    case "list_running_processes": {
      const bl = new Set(mockStore.settings.blacklisted_apps.map((x) => x.toLowerCase()));
      const byKey = new Map<string, RunningProcess>();
      for (const a of mockStore.apps) {
        const key = a.exe_name.toLowerCase();
        if (bl.has(key)) continue;
        byKey.set(key, {
          exe_name: a.exe_name,
          display_name: a.display_name,
          icon_data_url: a.icon_data_url,
          is_audio_active: a.active,
        });
      }
      const systemServices: RunningProcess[] = [
        {
          exe_name: "NahimicSvc64.exe",
          display_name: "NahimicSvc64",
          icon_data_url: null,
          is_audio_active: false,
        },
        {
          exe_name: "RtkAudUService64.exe",
          display_name: "Realtek Audio Universal Service",
          icon_data_url: null,
          is_audio_active: false,
        },
        {
          exe_name: "WavesSvc64.exe",
          display_name: "WavesSvc64",
          icon_data_url: null,
          is_audio_active: false,
        },
      ];
      for (const svc of systemServices) {
        const key = svc.exe_name.toLowerCase();
        if (!bl.has(key) && !byKey.has(key)) {
          byKey.set(key, svc);
        }
      }
      return Array.from(byKey.values()).sort(
        (a, b) =>
          Number(b.is_audio_active) - Number(a.is_audio_active) ||
          a.display_name.toLowerCase().localeCompare(b.display_name.toLowerCase()),
      );
    }
    default:
      return UNHANDLED;
  }
}
