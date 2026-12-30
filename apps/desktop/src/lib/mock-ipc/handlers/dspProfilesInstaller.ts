/**
 * Mock IPC：DSP 降噪/均衡器、设备配方、首次引导与自制安装/卸载向导处理器。
 */
import desktopPkg from "../../../../package.json";
import type {
  InstallerContext,
  InstallerProgressSnapshot,
  RestorePointResult,
  UsbBootCheck,
} from "../../api/types";
import { mockStore, UNHANDLED } from "../state";

export function handleDspProfilesAndInstallerMock(
  cmd: string,
  args?: Record<string, unknown>,
): unknown {
  switch (cmd) {
    case "get_dsp_settings":
      return { ...mockStore.dsp };
    case "set_denoise":
      mockStore.dsp.denoise_enabled = Boolean(args?.enabled);
      mockStore.dsp.denoise_mix = Math.max(0, Math.min(100, Number(args?.mix ?? 100)));
      mockStore.settings.denoise_enabled = mockStore.dsp.denoise_enabled;
      mockStore.settings.denoise_mix = mockStore.dsp.denoise_mix;
      return { ...mockStore.dsp };
    case "set_denoise_advanced":
      mockStore.dsp.vad_threshold = Math.max(0, Math.min(0.95, Number(args?.vadThreshold ?? 0)));
      mockStore.dsp.max_attenuation_db = Math.max(
        0,
        Math.min(40, Number(args?.maxAttenuationDb ?? 24)),
      );
      mockStore.settings.denoise_vad_threshold = mockStore.dsp.vad_threshold;
      mockStore.settings.denoise_max_attenuation_db = mockStore.dsp.max_attenuation_db;
      return { ...mockStore.dsp };
    case "set_eq_enabled":
      mockStore.dsp.eq_enabled = Boolean(args?.enabled);
      mockStore.dsp.preamp_db = Math.max(-20, Math.min(20, Number(args?.preampDb ?? 0)));
      mockStore.settings.eq_enabled = mockStore.dsp.eq_enabled;
      mockStore.settings.preamp_db = mockStore.dsp.preamp_db;
      return { ...mockStore.dsp };
    case "set_eq_preamp": {
      const val = Number(args?.preampDb ?? 0);
      mockStore.dsp.preamp_db = Number.isFinite(val) ? Math.max(-20, Math.min(20, val)) : 0;
      mockStore.settings.preamp_db = mockStore.dsp.preamp_db;
      return { ...mockStore.dsp };
    }
    case "set_eq_band":
      mockStore.dsp.band_gains[Number(args?.index ?? 0)] = Number(args?.gainDb ?? 0);
      return { ...mockStore.dsp };
    case "set_eq_bands":
      mockStore.dsp.band_gains = [...((args?.gains as number[]) ?? mockStore.dsp.band_gains)];
      return { ...mockStore.dsp };
    case "load_eqapo_config":
      return [];
    case "get_mic_chain_status":
      return {
        running: mockStore.dsp.denoise_enabled || mockStore.dsp.eq_enabled,
        reason: null,
        endpoint_id: mockStore.defaultInId,
        endpoint_label: "USB 桌面麦克风 (Shure MV7)",
        captured_frames: 48200,
        written_bytes: 192800,
        denoise_frames: mockStore.dsp.denoise_enabled ? 48200 : 0,
        dropped_frames: 0,
        denoise_enabled: mockStore.dsp.denoise_enabled,
        denoise_mix: mockStore.dsp.denoise_enabled ? mockStore.dsp.denoise_mix : 0,
        last_vad: mockStore.dsp.denoise_enabled ? 0.74 : 0.0,
      };

    case "onboarding_completed":
      return mockStore.settings.onboarding_completed;
    case "onboarding_begin":
    case "onboarding_step":
      return undefined;
    case "onboarding_finish":
    case "skip_onboarding":
      mockStore.settings.onboarding_completed = true;
      mockStore.perf.onboarding_done = true;
      return cmd === "skip_onboarding" ? true : 6.2;
    case "reset_onboarding":
      mockStore.settings.onboarding_completed = false;
      mockStore.perf.onboarding_done = false;
      return true;

    case "list_profiles":
      return [...mockStore.profiles];
    case "apply_profile":
      for (const event of ["routes-updated", "apps-updated", "settings-updated"]) {
        window.dispatchEvent(new CustomEvent(`submixr-mock:${event}`));
      }
      if (mockStore.profiles.find((p) => p.name === args?.name)?.apply_routes) mockStore.hidden.clear();
      return `已切换至场景方案「${args?.name}」：全部路由与音频参数已生效`;
    case "save_profile": {
      const name = String(args?.name ?? "").trim();
      const includeDsp = args?.includeDsp !== false;
      const overwrite = Boolean(args?.overwrite);
      if (!name) throw new Error("场景方案名称不能为空");
      const existing = mockStore.profiles.find((p) => p.name === name);
      if (existing?.is_builtin) throw new Error(`「${name}」为系统内置方案名称`);
      if (existing && !overwrite) throw new Error(`已存在同名场景方案「${name}」`);
      const routeCount = mockStore.apps.filter((a) => a.desired.length > 0).length;
      const next = {
        name,
        is_builtin: false,
        description: `${routeCount} 项应用路由${includeDsp ? ` · 降噪 ${mockStore.dsp.denoise_enabled ? mockStore.dsp.denoise_mix : 0}%` : ""}`,
        rule_count: 0,
        branch_count: routeCount,
        denoise_mix: includeDsp && mockStore.dsp.denoise_enabled ? mockStore.dsp.denoise_mix : 0,
        app_route_count: routeCount,
        apply_routes: true,
        default_output_label: "桌面音箱 A",
        default_input_label: "USB 桌面麦克风",
        include_dsp: includeDsp,
        eq_enabled: includeDsp && mockStore.dsp.eq_enabled,
        updated_at_epoch_ms: Date.now(),
        detail_lines: [
          "默认播放：桌面音箱 A",
          `应用路由：已保存 ${routeCount} 项自定义路由`,
          includeDsp ? `AI 降噪：${mockStore.dsp.denoise_enabled ? `${mockStore.dsp.denoise_mix}%` : "关闭"}` : "降噪与均衡器：保持不变",
        ],
      };
      mockStore.profiles = [next, ...mockStore.profiles.filter((p) => p.name !== name)];
      return name;
    }
    case "rename_profile": {
      const oldName = String(args?.oldName ?? "").trim();
      const newName = String(args?.newName ?? "").trim();
      if (!newName) throw new Error("新名称不能为空");
      const item = mockStore.profiles.find((p) => p.name === oldName);
      if (!item) throw new Error(`找不到场景方案「${oldName}」`);
      if (item.is_builtin) throw new Error("内置方案不可重命名");
      if (mockStore.profiles.some((p) => p.name === newName)) {
        throw new Error(`已存在名为「${newName}」的场景方案`);
      }
      item.name = newName;
      item.updated_at_epoch_ms = Date.now();
      return undefined;
    }
    case "duplicate_profile": {
      const sourceName = String(args?.sourceName ?? "").trim();
      const src = mockStore.profiles.find((p) => p.name === sourceName);
      if (!src) throw new Error(`找不到源场景方案「${sourceName}」`);
      const targetName = String(args?.newName ?? "").trim() || `${src.name}（副本）`;
      const copy = { ...src, name: targetName, is_builtin: false, updated_at_epoch_ms: Date.now() };
      mockStore.profiles = [copy, ...mockStore.profiles];
      return targetName;
    }
    case "export_profile_json": {
      const name = String(args?.name ?? "").trim();
      const src = mockStore.profiles.find((p) => p.name === name);
      if (!src) throw new Error(`找不到场景方案「${name}」`);
      return JSON.stringify(src, null, 2);
    }
    case "import_profile_json": {
      const parsed = JSON.parse(String(args?.jsonText ?? "{}")) as { name?: string };
      const name = `${parsed.name || "导入的场景"} (导入)`;
      mockStore.profiles = [
        {
          name,
          is_builtin: false,
          description: "从 JSON 导入的场景方案",
          rule_count: 0,
          branch_count: 0,
          denoise_mix: 0,
          app_route_count: 0,
          apply_routes: true,
          default_output_label: null,
          default_input_label: null,
          include_dsp: false,
          eq_enabled: false,
          updated_at_epoch_ms: Date.now(),
          detail_lines: ["已从 JSON 导入场景方案"],
        },
        ...mockStore.profiles,
      ];
      return name;
    }
    case "delete_profile":
      mockStore.profiles = mockStore.profiles.filter(
        (p) => p.name !== args?.name || p.is_builtin,
      );
      return undefined;

    case "installer_get_context": {
      const ctx: InstallerContext = {
        mode: mockStore.mockInstallerMode,
        version: desktopPkg.version,
        default_install_dir: "C:\\Program Files\\Submixr",
        existing_install_dir:
          mockStore.mockInstallerMode === "uninstall" ? "C:\\Program Files\\Submixr" : null,
        existing_version: mockStore.mockInstallerMode === "uninstall" ? desktopPkg.version : null,
        driver_payload_available: true,
        driver_installed: mockStore.mockInstallerDriverInstalled,
        is_admin: true,
      };
      return ctx;
    }
    case "installer_check_usb_boot": {
      const check: UsbBootCheck =
        mockStore.mockUsbBootState === "usb_boot"
          ? {
              status: "usb_boot",
              exit_code: 1,
              summary:
                "检测到当前 Windows 从 USB 介质启动：为防止触发系统启动故障，已禁用虚拟音频驱动，仅支持安装基础版。",
              details: ["系统盘检测：USB 外置介质（已禁用虚拟驱动，仅支持基础版）"],
            }
          : mockStore.mockUsbBootState === "unknown"
            ? {
                status: "unknown",
                exit_code: 2,
                summary:
                  "无法可靠确认当前系统盘类型：出于安全原则已禁用虚拟音频驱动，仅支持安装基础版。",
                details: [
                  "系统盘检测：无法确认系统盘总线类型（仅支持安装基础版）",
                  "无法读取系统盘总线属性（WMI / Get-Disk 返回非预期状态）",
                ],
              }
            : {
                status: "ok",
                exit_code: 0,
                summary:
                  "系统磁盘检测通过（非 USB / Windows To Go 启动），可安全安装虚拟音频驱动。",
                details: ["系统盘检测：NVMe 本地磁盘（校验通过）"],
              };
      return check;
    }
    case "installer_pick_directory":
      return String(args?.initialDir ?? "C:\\Program Files\\Submixr");
    case "installer_create_restore_point": {
      const res: RestorePointResult = {
        ok: true,
        message: "已创建系统还原点：Submixr 虚拟音频驱动安装前",
      };
      return res;
    }
    case "installer_start_install":
    case "installer_start_uninstall":
    case "installer_open_log_dir":
    case "installer_launch_app_and_exit":
    case "installer_close":
    case "installer_minimize":
      return undefined;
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
      return snap;
    }
    default:
      return UNHANDLED;
  }
}
