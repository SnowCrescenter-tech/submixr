<script lang="ts">
  /**
   * 全局设置中心（常规与权限 / 降噪与均衡器 / 性能与通道 / 外观）。
   */
  import { api } from "../lib/api";
  import type {
    AppSettings,
    DebugLogInfo,
    DebugLogLevel,
    DriverHealth,
    HotkeyStatus,
    MatrixStatus,
    StartupStatus,
    VirtualAudioStatus,
  } from "../lib/api";
  import {
    subscribeTheme,
    setThemePreference,
    subscribeBrandIcon,
    setBrandIconPreference,
    subscribeGlassOpacity,
    setGlassOpacity,
    DEFAULT_GLASS_OPACITY,
    MIN_GLASS_OPACITY,
    MAX_GLASS_OPACITY,
    type ResolvedTheme,
    type ThemePreference,
    type BrandIconPreference,
    type BrandIconVariant,
  } from "../lib/theme";
  import DspPanel from "./DspPanel.svelte";
  import SelectMenu from "./SelectMenu.svelte";
  import type { SelectOption } from "./SelectMenu.svelte";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  export type SettingsSection = "general" | "denoise" | "engine" | "appearance";

  interface Props {
    initialSection?: SettingsSection;
    settings: AppSettings;
    matrixStatus: MatrixStatus | null;
    virtualStatus: VirtualAudioStatus | null;
    onSettingsUpdated: (s: AppSettings) => void;
    onRefreshEngine: () => void;
  }

  let {
    initialSection = "general",
    settings,
    matrixStatus,
    virtualStatus,
    onSettingsUpdated,
    onRefreshEngine,
  }: Props = $props();

  let section = $state<SettingsSection>("general");
  let showDriverDetails = $state(false);

  $effect(() => {
    section = initialSection;
    statusNotice = null;
  });

  type NoticeKind = "info" | "ok" | "warn" | "danger";
  interface StatusNotice {
    kind: NoticeKind;
    text: string;
  }

  let themePref = $state<ThemePreference>("auto");
  let resolvedTheme = $state<ResolvedTheme>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");
  let resolvedBrandIcon = $state<BrandIconVariant>("dark");
  let glassOpacity = $state<number>(DEFAULT_GLASS_OPACITY);

  // 启动与权限 / 全局快捷键 / 调试日志状态
  let startupStatus = $state<StartupStatus | null>(null);
  let startupBusy = $state(false);
  let startupError = $state<string | null>(null);
  let hotkeyStatus = $state<HotkeyStatus | null>(null);
  let hotkeyBusy = $state(false);
  let hotkeyError = $state<string | null>(null);
  let debugLogInfo = $state<DebugLogInfo | null>(null);
  let debugBusy = $state(false);
  let driverHealth = $state<DriverHealth | null>(null);
  let virtBusy = $state(false);
  let virtActionMsg = $state<{ kind: NoticeKind; text: string } | null>(null);

  const DEBUG_LEVELS: Array<{ id: DebugLogLevel; label: string }> = [
    { id: "error", label: "ERROR" },
    { id: "warn", label: "WARN" },
    { id: "info", label: "INFO" },
    { id: "debug", label: "DEBUG" },
    { id: "trace", label: "TRACE" },
  ];

  let engineBusy = $state(false);
  let statusNotice = $state<StatusNotice | null>(null);
  let confirmClearAll = $state(false);
  let noticeTimer: number | undefined;

  function clearNotice() {
    if (noticeTimer !== undefined) {
      window.clearTimeout(noticeTimer);
      noticeTimer = undefined;
    }
    statusNotice = null;
  }

  function showNotice(kind: NoticeKind, text: string) {
    if (noticeTimer !== undefined) {
      window.clearTimeout(noticeTimer);
      noticeTimer = undefined;
    }
    statusNotice = { kind, text };
    if (kind === "ok" || kind === "info") {
      noticeTimer = window.setTimeout(() => {
        statusNotice = null;
        noticeTimer = undefined;
      }, 4500);
    }
  }

  function selectSection(next: SettingsSection) {
    section = next;
    clearNotice();
  }

  $effect(() => {
    return () => {
      if (noticeTimer !== undefined) window.clearTimeout(noticeTimer);
    };
  });

  $effect(() => {
    return subscribeTheme((resolved, pref) => {
      resolvedTheme = resolved;
      themePref = pref;
    });
  });

  $effect(() => {
    return subscribeBrandIcon((resolved, pref) => {
      resolvedBrandIcon = resolved;
      brandIconPref = pref;
    });
  });

  $effect(() => {
    return subscribeGlassOpacity((op) => {
      glassOpacity = op;
    });
  });

  async function loadSystemStates() {
    try {
      const [st, hk, dbg, drv] = await Promise.all([
        api.getStartupStatus().catch(() => null),
        api.getHotkeyStatus().catch(() => null),
        api.getDebugLogInfo().catch(() => null),
        api.getDriverHealth().catch(() => null),
      ]);
      if (st) startupStatus = st;
      if (hk) hotkeyStatus = hk;
      if (dbg) debugLogInfo = dbg;
      if (drv) driverHealth = drv;
    } catch {
      /* ignore */
    }
  }

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }

  async function handleToggleDebugLogging() {
    if (debugBusy) return;
    debugBusy = true;
    const next = !(debugLogInfo?.enabled ?? settings.debug_logging);
    try {
      const info = await api.setDebugLogging(next);
      debugLogInfo = info;
      onSettingsUpdated({ ...settings, debug_logging: info.enabled });
      showNotice("ok", info.enabled ? "已开启调试日志记录" : "已关闭调试日志记录");
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      debugBusy = false;
    }
  }

  async function handleChangeDebugLevel(level: DebugLogLevel) {
    if (debugBusy) return;
    debugBusy = true;
    try {
      const info = await api.setDebugLogLevel(level);
      debugLogInfo = info;
      onSettingsUpdated({ ...settings, debug_log_level: info.level });
      showNotice("ok", `日志级别已切换为 ${info.level.toUpperCase()}`);
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      debugBusy = false;
    }
  }

  async function handleExportDiagReport() {
    if (debugBusy) return;
    debugBusy = true;
    try {
      const path = await api.exportDiagnosticReport();
      const fileName = path.split(/[\\/]/).pop() ?? path;
      showNotice("ok", `已导出诊断报告：${fileName}`);
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      debugBusy = false;
    }
  }

  async function handleRetryVirtualAudio() {
    if (virtBusy) return;
    virtBusy = true;
    virtActionMsg = null;
    try {
      const next = await api.retryVirtualAudio();
      driverHealth = await api.getDriverHealth().catch(() => driverHealth);
      onRefreshEngine();
      virtActionMsg = next.available
        ? { kind: "ok", text: "多设备音频驱动已重新连接" }
        : { kind: "warn", text: next.message };
    } catch (e) {
      virtActionMsg = { kind: "danger", text: String(e) };
    } finally {
      virtBusy = false;
    }
  }

  async function handleRepairVirtualDriver() {
    if (virtBusy) return;
    virtBusy = true;
    virtActionMsg = null;
    try {
      const next = await api.repairVirtualDriver();
      driverHealth = await api.getDriverHealth().catch(() => driverHealth);
      onRefreshEngine();
      virtActionMsg = next.available
        ? { kind: "ok", text: "多设备音频驱动已修复并恢复可用" }
        : { kind: "warn", text: next.message };
    } catch (e) {
      driverHealth = await api.getDriverHealth().catch(() => driverHealth);
      virtActionMsg = { kind: "danger", text: String(e) };
    } finally {
      virtBusy = false;
    }
  }

  async function handleClearDebugLogs() {
    if (debugBusy) return;
    debugBusy = true;
    try {
      debugLogInfo = await api.clearDebugLogs();
      showNotice("ok", "已清空历史调试日志");
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      debugBusy = false;
    }
  }

  function handleOpenLogDir() {
    void api.openDebugLogDir().catch((e) => {
      showNotice("danger", String(e));
    });
  }

  const GLASS_PRESETS: Array<{ value: number; label: string }> = [
    { value: 0.55, label: "通透 55%" },
    { value: 0.78, label: "标准 78%" },
    { value: 0.92, label: "厚重 92%" },
  ];

  function handleGlassOpacityChange(next: number) {
    const clamped = setGlassOpacity(next);
    glassOpacity = clamped;
    onSettingsUpdated({ ...settings, glass_opacity: clamped });
  }

  $effect(() => {
    void loadSystemStates();
  });

  const MIC_HOTKEY_OPTIONS: SelectOption[] = [
    { value: "", label: "关闭" },
    { value: "Ctrl+Shift+M", label: "Ctrl + Shift + M" },
    { value: "Ctrl+Alt+M", label: "Ctrl + Alt + M" },
    { value: "Alt+Shift+M", label: "Alt + Shift + M" },
    { value: "F9", label: "F9" },
  ];

  const OUT_HOTKEY_OPTIONS: SelectOption[] = [
    { value: "", label: "关闭" },
    { value: "Ctrl+Shift+O", label: "Ctrl + Shift + O" },
    { value: "Ctrl+Alt+O", label: "Ctrl + Alt + O" },
    { value: "Alt+Shift+O", label: "Alt + Shift + O" },
    { value: "F10", label: "F10" },
  ];

  const DELAY_OPTIONS: Array<{ value: number; label: string }> = [
    { value: 0, label: "立即" },
    { value: 15, label: "15 秒" },
    { value: 30, label: "30 秒" },
  ];

  const CABLE_OPTIONS: SelectOption[] = Array.from({ length: 11 }, (_, i) => {
    const count = i + 2;
    return {
      value: String(count),
      label: `${count} 条虚拟通道`,
      badge: count === 4 ? "推荐" : undefined,
    };
  });

  const BUFFER_PROFILES: Array<{
    id: AppSettings["buffer_profile"];
    name: string;
    latency: string;
    desc: string;
  }> = [
    { id: "low", name: "低延迟", latency: "80 ms", desc: "有线设备优先" },
    { id: "balanced", name: "均衡", latency: "140 ms", desc: "推荐默认" },
    { id: "stable", name: "高稳定", latency: "250 ms", desc: "弱信号抗抖动" },
  ];

  const THEME_OPTIONS = $derived<Array<{ id: ThemePreference; label: string }>>([
    { id: "auto", label: "跟随系统" },
    { id: "dark", label: "深色" },
    { id: "light", label: "浅色" },
  ]);

  const BRAND_ICONS: Array<{ id: BrandIconVariant; title: string }> = [
    { id: "default", title: "海洋蓝" },
    { id: "dark", title: "黑曜石" },
    { id: "light", title: "陶瓷白" },
  ];

  async function applyStartup(enabled: boolean, runAsAdmin: boolean, delaySecs: number) {
    if (startupBusy) return;
    startupBusy = true;
    startupError = null;
    clearNotice();
    try {
      const next = await api.setStartupConfig(enabled, runAsAdmin, delaySecs);
      startupStatus = next;
      onSettingsUpdated({ ...settings, startup_delay_secs: next.delay_secs });
      if (!next.autostart_enabled) {
        showNotice("ok", "已关闭开机自启动");
      } else if (next.run_as_admin) {
        showNotice("ok", `已开启管理员权限开机自启（延迟 ${next.delay_secs} 秒）`);
      } else {
        showNotice(
          "ok",
          next.delay_secs > 0 ? `已开启开机自启（延迟 ${next.delay_secs} 秒）` : "已开启开机自启动",
        );
      }
    } catch (e) {
      startupError = String(e);
      await loadSystemStates();
    } finally {
      startupBusy = false;
    }
  }

  async function handleRestartAsAdmin() {
    if (startupBusy || startupStatus?.is_elevated) return;
    startupBusy = true;
    startupError = null;
    try {
      await api.restartAsAdmin("settings");
    } catch (e) {
      startupError = String(e);
    } finally {
      startupBusy = false;
    }
  }

  async function applyHotkeys(micMute: string, outMute: string) {
    if (hotkeyBusy) return;
    hotkeyBusy = true;
    hotkeyError = null;
    try {
      const st = await api.setHotkeys(micMute, outMute);
      hotkeyStatus = st;
      onSettingsUpdated({
        ...settings,
        hotkey_mic_mute: st.mic_mute,
        hotkey_out_mute: st.out_mute,
      });
      if (st.mic_error || st.out_error) {
        hotkeyError = st.mic_error ?? st.out_error;
      }
    } catch (e) {
      hotkeyError = String(e);
    } finally {
      hotkeyBusy = false;
    }
  }

  async function saveEngineConfig(
    bufferProfile: AppSettings["buffer_profile"],
    cableCount: number,
  ) {
    engineBusy = true;
    clearNotice();
    try {
      const next = await api.setEngineSettings(bufferProfile, cableCount);
      onSettingsUpdated(next);
      onRefreshEngine();
      showNotice(
        "ok",
        cableCount !== settings.virtual_cable_count
          ? `多设备通道上限已更新为 ${cableCount} 条`
          : `缓冲策略已更新为 ${next.buffer_profile === "low" ? 80 : next.buffer_profile === "stable" ? 250 : 140} ms`,
      );
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      engineBusy = false;
    }
  }

  async function handleRestartEngine() {
    engineBusy = true;
    clearNotice();
    try {
      const n = await api.restartAudioEngine();
      onRefreshEngine();
      showNotice("ok", `已刷新连接 ${n} 台物理输出`);
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      engineBusy = false;
    }
  }

  async function handleRetryFailed() {
    engineBusy = true;
    clearNotice();
    try {
      const left = await api.retryFailedBranches();
      onRefreshEngine();
      if (left === 0) {
        showNotice("ok", "异常输出设备已恢复");
      } else {
        showNotice("warn", `仍有 ${left} 台设备暂不可用`);
      }
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      engineBusy = false;
    }
  }

  async function handleResetOnboarding() {
    await api.resetOnboarding();
    showNotice("ok", "下次打开托盘面板将展示首次引导");
  }

  async function handleClearAllRoutes() {
    await api.clearAllCustomRoutes();
    confirmClearAll = false;
    onRefreshEngine();
    showNotice("ok", "已恢复全部应用为系统默认输出");
  }

  const isDriverHealthy = $derived(Boolean(virtualStatus?.available || driverHealth?.healthy));

  const driverBadge = $derived.by(() => {
    if (isDriverHealthy) return { cls: "chip-success", text: "运行正常" };
    if (virtualStatus?.status === "starting") return { cls: "chip-info", text: "正在启动" };
    if (
      virtualStatus?.status === "vc_runtime_missing" ||
      driverHealth?.state === "vc_runtime_missing"
    ) {
      return { cls: "chip-danger", text: "缺少运行库" };
    }
    if (
      virtualStatus?.status === "vhci_access_denied" ||
      driverHealth?.state === "vhci_access_denied"
    ) {
      return { cls: "chip-warning", text: "需要管理员权限" };
    }
    return { cls: "chip-warning", text: "需要修复" };
  });

  const driverFriendlyDesc = $derived.by(() => {
    if (isDriverHealthy) {
      return "支持将单个应用的声音同时发送到多台输出设备。";
    }
    if (virtualStatus?.status === "starting") {
      return "正在初始化多设备音频支持，请稍候…";
    }
    if (
      virtualStatus?.status === "vc_runtime_missing" ||
      driverHealth?.state === "vc_runtime_missing"
    ) {
      return "系统缺少必需的运行库组件，补充安装后即可启用多设备输出；单设备控音不受影响。";
    }
    if (
      virtualStatus?.status === "vhci_access_denied" ||
      driverHealth?.state === "vhci_access_denied"
    ) {
      return "当前权限无法访问多设备驱动，请以管理员身份运行或点击「一键修复」重试。";
    }
    if (
      virtualStatus?.status === "driver_missing" ||
      virtualStatus?.status === "ude_node_missing" ||
      virtualStatus?.status === "usbip_tools_missing" ||
      driverHealth?.state === "driver_missing" ||
      driverHealth?.state === "ude_node_missing" ||
      driverHealth?.state === "usbip_tools_missing"
    ) {
      return "多设备音频驱动未就绪，单设备切换与音量控制不受影响。";
    }
    return virtualStatus?.message || "多设备输出暂不可用，单设备切换与音量控制不受影响。";
  });

  const failedOutputs = $derived(
    (matrixStatus?.outputs ?? []).filter((out) => out.state === "failed"),
  );
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="settings-panel">
  <!-- 设置二级导航胶囊 -->
  <div class="flex shrink-0 flex-wrap items-center justify-between gap-2">
    <div class="seg-ctrl" role="tablist" aria-label="设置分类">
      <button
        type="button"
        role="tab"
        aria-selected={section === "general"}
        class="seg-btn"
        class:seg-btn-active={section === "general"}
        data-testid="settings-tab-general"
        onclick={() => selectSection("general")}
      >
        <UiIcon name="sliders-h" size={13} />
        <span>常规</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "denoise"}
        class="seg-btn"
        class:seg-btn-active={section === "denoise"}
        data-testid="settings-tab-denoise"
        onclick={() => selectSection("denoise")}
      >
        <UiIcon name="sparkles" size={13} />
        <span>降噪与均衡器</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "engine"}
        class="seg-btn"
        class:seg-btn-active={section === "engine"}
        data-testid="settings-tab-engine"
        onclick={() => selectSection("engine")}
      >
        <UiIcon name="cpu" size={13} />
        <span>性能与通道</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "appearance"}
        class="seg-btn"
        class:seg-btn-active={section === "appearance"}
        data-testid="settings-tab-appearance"
        onclick={() => selectSection("appearance")}
      >
        <UiIcon name="sun" size={13} />
        <span>外观</span>
      </button>
    </div>
  </div>

  {#if statusNotice}
    <div
      class="shrink-0 alert-banner alert-banner-{statusNotice.kind}"
      role="status"
      data-testid="settings-status-notice"
    >
      <span class="min-w-0 flex-1">{statusNotice.text}</span>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-5 w-5 shrink-0 opacity-75 hover:opacity-100"
        aria-label="关闭提示"
        onclick={clearNotice}
      >
        <UiIcon name="close" size={12} />
      </button>
    </div>
  {/if}

  <!-- 设置主体 -->
  <div class="min-h-0 flex-1 overflow-y-auto pr-1">
    {#if section === "general"}
      <div class="flex flex-col gap-3" data-testid="settings-general-view">
        <!-- 卡片 1：开机自启与管理员权限（PRD §5.1） -->
        <section class="card flex flex-col gap-3 p-4" data-testid="settings-startup-card">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                启动与权限
              </h3>
              {#if startupStatus?.is_elevated}
                <span class="chip chip-success" data-testid="privilege-badge-admin">管理员权限</span>
              {:else}
                <span class="chip chip-neutral" data-testid="privilege-badge-user">标准用户</span>
              {/if}
            </div>

            {#if startupStatus && !startupStatus.is_elevated}
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                disabled={startupBusy}
                data-testid="btn-restart-admin"
                onclick={handleRestartAsAdmin}
              >
                <UiIcon name="shield-check" size={12} />
                <span>以管理员重启</span>
              </button>
            {/if}
          </div>

          <!-- 开机自启动开关 -->
          <div class="flex items-center justify-between gap-3 rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              开机自启动
            </span>
            <button
              type="button"
              class="swx swx-lg swx-glow"
              role="switch"
              aria-checked={startupStatus?.autostart_enabled ?? false}
              aria-label="开机自启动"
              disabled={startupBusy}
              data-testid="switch-autostart"
              onclick={() => {
                const next = !(startupStatus?.autostart_enabled ?? false);
                void applyStartup(
                  next,
                  next ? (startupStatus?.run_as_admin ?? false) : false,
                  startupStatus?.delay_secs ?? settings.startup_delay_secs,
                );
              }}
            ></button>
          </div>

          {#if startupStatus?.autostart_enabled}
            <!-- 启动延迟 -->
            <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2" style:background="var(--surface-inset)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                启动延迟
              </span>
              <div class="seg-ctrl" role="group" aria-label="开机启动延迟" data-testid="startup-delay-select">
                {#each DELAY_OPTIONS as opt (opt.value)}
                  <button
                    type="button"
                    class="seg-btn"
                    class:seg-btn-active={(startupStatus?.delay_secs ?? settings.startup_delay_secs) === opt.value}
                    disabled={startupBusy}
                    onclick={() =>
                      applyStartup(true, startupStatus?.run_as_admin ?? false, opt.value)}
                  >
                    {opt.label}
                  </button>
                {/each}
              </div>
            </div>
          {/if}

          <!-- 管理员启动授权（任务计划程序） -->
          <div class="flex items-center justify-between gap-3 rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
            <div class="min-w-0">
              <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                以管理员权限开机自启
              </div>
              <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                允许直接控制以管理员身份运行的应用声音
              </div>
            </div>
            <button
              type="button"
              class="swx swx-lg swx-glow"
              role="switch"
              aria-checked={startupStatus?.run_as_admin ?? false}
              aria-label="以管理员权限开机自启"
              disabled={startupBusy}
              data-testid="switch-autostart-admin"
              onclick={() => {
                const nextAdmin = !(startupStatus?.run_as_admin ?? false);
                void applyStartup(
                  true,
                  nextAdmin,
                  startupStatus?.delay_secs ?? settings.startup_delay_secs,
                );
              }}
            ></button>
          </div>

          {#if startupError}
            <div class="rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-danger notice-danger-text">
              {startupError}
            </div>
          {/if}
        </section>

        <!-- 卡片 2：全局静音快捷键（PRD §6.2） -->
        <section class="card flex flex-col gap-2.5 p-4" data-testid="settings-hotkeys-card">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            全局快捷键
          </h3>

          <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <div class="flex flex-col gap-1.5 rounded-lg p-3" style:background="var(--surface-inset)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
                静音默认麦克风
              </span>
              <SelectMenu
                options={MIC_HOTKEY_OPTIONS}
                value={hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute}
                disabled={hotkeyBusy}
                ariaLabel="静音默认麦克风快捷键"
                testId="hotkey-mic-select"
                onSelect={(v) =>
                  applyHotkeys(v, hotkeyStatus?.out_mute ?? settings.hotkey_out_mute)}
              />
            </div>

            <div class="flex flex-col gap-1.5 rounded-lg p-3" style:background="var(--surface-inset)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
                静音默认主输出
              </span>
              <SelectMenu
                options={OUT_HOTKEY_OPTIONS}
                value={hotkeyStatus?.out_mute ?? settings.hotkey_out_mute}
                disabled={hotkeyBusy}
                ariaLabel="静音默认主输出快捷键"
                testId="hotkey-out-select"
                onSelect={(v) =>
                  applyHotkeys(hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute, v)}
              />
            </div>
          </div>

          {#if hotkeyError}
            <div class="rounded-lg px-3 py-1.5 text-[length:var(--text-xs)] notice-warn notice-warn-text">
              {hotkeyError}
            </div>
          {/if}
        </section>

        <!-- 卡片 3：调试日志（支持 5 档级别过滤、内存启动期缓冲自动补刷与一键诊断报告导出） -->
        <section class="card flex flex-col gap-2.5 p-4" data-testid="settings-debug-log-card">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                调试日志
              </h3>
              {#if debugLogInfo?.enabled ?? settings.debug_logging}
                <span class="tnum chip chip-success">
                  记录中 · {(debugLogInfo?.level ?? settings.debug_log_level ?? "info").toUpperCase()}{debugLogInfo && debugLogInfo.total_bytes > 0 ? ` · ${formatBytes(debugLogInfo.total_bytes)}` : ""}
                </span>
              {:else}
                <span class="tnum chip chip-neutral">
                  已关闭{debugLogInfo && debugLogInfo.buffered_count > 0 ? ` · 缓冲 ${debugLogInfo.buffered_count} 条` : ""}
                </span>
              {/if}
            </div>

            <button
              type="button"
              class="swx swx-lg swx-glow"
              role="switch"
              aria-checked={debugLogInfo?.enabled ?? settings.debug_logging}
              aria-label="开关底层调试日志"
              disabled={debugBusy}
              data-testid="switch-debug-logging"
              onclick={handleToggleDebugLogging}
            ></button>
          </div>

          <div
            class="flex flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2"
            style:background="var(--surface-inset)"
          >
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
              日志级别
            </span>
            <div
              class="seg-ctrl"
              role="group"
              aria-label="调试日志记录级别"
              data-testid="debug-log-level-select"
            >
              {#each DEBUG_LEVELS as lv (lv.id)}
                <button
                  type="button"
                  class="seg-btn tnum"
                  class:seg-btn-active={(debugLogInfo?.level ?? settings.debug_log_level ?? "info") === lv.id}
                  disabled={debugBusy}
                  data-testid="debug-level-{lv.id}"
                  onclick={() => handleChangeDebugLevel(lv.id)}
                >
                  {lv.label}
                </button>
              {/each}
            </div>
          </div>

          <div
            class="flex flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2"
            style:background="var(--surface-inset)"
          >
            <span
              class="min-w-0 flex-1 truncate text-[length:var(--text-2xs)]"
              style:color="var(--text-tertiary)"
              title={debugLogInfo?.log_dir ?? ""}
            >
              日志文件：{debugLogInfo?.file_count ?? 0} 个{debugLogInfo && debugLogInfo.total_bytes > 0 ? ` · ${formatBytes(debugLogInfo.total_bytes)}` : ""}
            </span>
            <div class="flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                disabled={debugBusy}
                data-testid="btn-export-diag"
                onclick={handleExportDiagReport}
              >
                导出诊断报告
              </button>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                title={debugLogInfo?.log_dir ?? "打开日志文件夹"}
                data-testid="btn-open-log-dir"
                onclick={handleOpenLogDir}
              >
                打开日志目录
              </button>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                disabled={debugBusy || (debugLogInfo?.file_count ?? 0) === 0}
                data-testid="btn-clear-logs"
                onclick={handleClearDebugLogs}
              >
                清空日志
              </button>
            </div>
          </div>
        </section>

        <!-- 卡片 4：重置与清理 -->
        <section class="card flex flex-col gap-2 p-4">
          <div class="flex items-center justify-between gap-2">
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              首次使用引导
            </span>
            <button type="button" class="btn btn-secondary btn-sm" onclick={handleResetOnboarding}>
              重新查看
            </button>
          </div>

          <div class="flex items-center justify-between gap-2 pt-1">
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              应用路由记忆
            </span>
            {#if !confirmClearAll}
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                onclick={() => (confirmClearAll = true)}
              >
                清空全部
              </button>
            {:else}
              <div class="flex items-center gap-1.5">
                <button type="button" class="btn btn-ghost btn-sm" onclick={() => (confirmClearAll = false)}>
                  取消
                </button>
                <button type="button" class="btn btn-danger btn-sm" onclick={handleClearAllRoutes}>
                  确认清空
                </button>
              </div>
            {/if}
          </div>
        </section>
      </div>
    {:else if section === "denoise"}
      <DspPanel open={true} />
    {:else if section === "engine"}
      <div class="flex flex-col gap-3" data-testid="settings-engine-view">
        <!-- 缓冲策略 -->
        <section class="card p-4">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            缓冲延迟
          </h3>

          <div class="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-3">
            {#each BUFFER_PROFILES as bp (bp.id)}
              <button
                type="button"
                class="option-card"
                class:option-card-active={settings.buffer_profile === bp.id}
                disabled={engineBusy}
                onclick={() => saveEngineConfig(bp.id, settings.virtual_cable_count)}
              >
                <div class="flex items-center justify-between gap-1">
                  <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                    {bp.name}
                  </span>
                  <span class="tnum chip {settings.buffer_profile === bp.id ? 'chip-accent' : 'chip-neutral'}">
                    {bp.latency}
                  </span>
                </div>
                <p class="mt-1 text-left text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {bp.desc}
                </p>
              </button>
            {/each}
          </div>
        </section>

        <!-- 多设备通道上限 -->
        <section class="card flex flex-wrap items-center justify-between gap-3 p-4">
          <div class="flex flex-col gap-1">
            <div class="flex items-center gap-2">
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                多设备通道上限
              </h3>
              {#if matrixStatus}
                <span class="tnum chip chip-neutral">
                  已用 {matrixStatus.active_cables} / {settings.virtual_cable_count} 路
                </span>
              {/if}
            </div>
            <p class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              按需自动分配多路输出通道，闲置后自动释放
            </p>
          </div>

          <div class="w-48">
            <SelectMenu
              options={CABLE_OPTIONS}
              value={String(settings.virtual_cable_count)}
              disabled={engineBusy}
              ariaLabel="选择多设备通道上限"
              testId="settings-cable-count-select"
              onSelect={(v) => saveEngineConfig(settings.buffer_profile, Number(v))}
            />
          </div>
        </section>

        <!-- 多设备音频驱动 -->
        <section class="card p-4" data-testid="settings-driver-health-card">
          <div class="flex flex-wrap items-start justify-between gap-3">
            <div class="min-w-0 flex-1">
              <div class="flex flex-wrap items-center gap-2">
                <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                  多设备音频驱动
                </h3>
                <span class="chip {driverBadge.cls}" data-testid="driver-status-badge">
                  {driverBadge.text}
                </span>
              </div>
              <p class="mt-1 text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-secondary)">
                {driverFriendlyDesc}
              </p>
            </div>

            <div class="flex shrink-0 flex-wrap items-center gap-1.5">
              {#if virtualStatus && !virtualStatus.available}
                {#if virtualStatus.repairable || driverHealth?.repairable}
                  <button
                    type="button"
                    class="btn btn-primary btn-sm"
                    disabled={virtBusy || engineBusy}
                    data-testid="btn-repair-driver"
                    onclick={handleRepairVirtualDriver}
                  >
                    {virtBusy ? "修复中…" : "一键修复"}
                  </button>
                {/if}
                <button
                  type="button"
                  class="btn btn-secondary btn-sm"
                  disabled={virtBusy || engineBusy}
                  data-testid="btn-retry-virt"
                  onclick={handleRetryVirtualAudio}
                >
                  重试连接
                </button>
              {:else}
                <button
                  type="button"
                  class="btn btn-secondary btn-sm"
                  disabled={engineBusy || virtBusy}
                  onclick={handleRestartEngine}
                >
                  <UiIcon name="refresh" size={12} />
                  <span>刷新状态</span>
                </button>
              {/if}
            </div>
          </div>

          {#if virtActionMsg}
            <div class="mt-3 alert-banner alert-banner-{virtActionMsg.kind}">
              <span class="min-w-0 flex-1">{virtActionMsg.text}</span>
              <button
                type="button"
                class="btn btn-ghost btn-icon h-5 w-5 shrink-0 opacity-75 hover:opacity-100"
                aria-label="关闭驱动操作提示"
                onclick={() => (virtActionMsg = null)}
              >
                <UiIcon name="close" size={12} />
              </button>
            </div>
          {/if}

          {#if failedOutputs.length > 0}
            <div class="mt-3 flex flex-col gap-1.5">
              {#each failedOutputs as out (out.endpoint_id)}
                <div class="alert-banner alert-banner-warn items-center">
                  <span class="min-w-0 flex-1 truncate">
                    输出设备「{out.label}」暂时无响应
                  </span>
                  <button
                    type="button"
                    class="btn btn-secondary btn-sm shrink-0"
                    disabled={engineBusy}
                    onclick={handleRetryFailed}
                  >
                    重试
                  </button>
                </div>
              {/each}
            </div>
          {/if}

          <div class="mt-3 flex flex-wrap items-center gap-2">
            <button
              type="button"
              class="disclosure-btn"
              aria-expanded={showDriverDetails}
              data-testid="btn-toggle-driver-details"
              onclick={() => (showDriverDetails = !showDriverDetails)}
            >
              <UiIcon name={showDriverDetails ? "chevron-up" : "chevron-down"} size={12} />
              <span>{showDriverDetails ? "收起技术详情" : "技术详情"}</span>
            </button>
            <button
              type="button"
              class="disclosure-btn"
              disabled={debugBusy}
              data-testid="btn-export-driver-diag"
              onclick={handleExportDiagReport}
            >
              <span>导出诊断报告</span>
            </button>
          </div>

          {#if showDriverDetails}
            <div class="mt-3 flex flex-col gap-2.5" data-testid="driver-tech-details">
              {#if driverHealth}
                <div class="flex flex-wrap items-center gap-1.5" data-testid="driver-health-chips">
                  <span
                    class="chip {driverHealth.service_registered
                      ? 'chip-success'
                      : driverHealth.driver_files_present
                        ? 'chip-warning'
                        : 'chip-danger'}"
                  >
                    驱动包：{driverHealth.service_registered
                      ? "已注册"
                      : driverHealth.driver_files_present
                        ? "仅暂存"
                        : "缺失"}
                  </span>
                  <span class="chip {driverHealth.vhci_interface_present ? 'chip-success' : 'chip-danger'}">
                    UDE 控制器：{driverHealth.vhci_interface_present ? "在线" : "节点缺失"}
                  </span>
                  <span
                    class="chip {driverHealth.vhci_accessible
                      ? 'chip-success'
                      : driverHealth.vhci_interface_present
                        ? 'chip-warning'
                        : 'chip-neutral'}"
                  >
                    总线权限：{driverHealth.vhci_accessible
                      ? "可读写"
                      : driverHealth.vhci_open_error_code
                        ? `受限 (${driverHealth.vhci_open_error_code})`
                        : "未连接"}
                  </span>
                  <span class="chip {driverHealth.vc_runtime_ok ? 'chip-success' : 'chip-danger'}">
                    VC++ 运行库：{driverHealth.vc_runtime_ok ? "完整" : "缺依赖"}
                  </span>
                </div>
              {/if}

              {#if (virtualStatus && !virtualStatus.available && virtualStatus.detail) || (driverHealth && !driverHealth.healthy && driverHealth.detail)}
                <div
                  class="rounded-lg px-3 py-2 font-mono text-[length:var(--text-2xs)] whitespace-pre-wrap break-all"
                  style:background="var(--surface-inset)"
                  style:color="var(--text-secondary)"
                  data-testid="driver-health-detail"
                >
                  {virtualStatus?.detail ?? driverHealth?.detail}
                </div>
              {/if}

              {#if matrixStatus && matrixStatus.outputs.length > 0}
                <div class="flex flex-col gap-1.5">
                  {#each matrixStatus.outputs as out (out.endpoint_id)}
                    <div
                      class="flex items-center justify-between gap-2 rounded-lg px-3 py-2"
                      style:background="var(--surface-inset)"
                    >
                      <div class="min-w-0">
                        <div class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                          {out.label}
                        </div>
                        <div class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                          {out.feed_count} 路 · 水位 {Math.round(out.fill_ratio * 100)}% · 延迟 {out.buffer_latency_ms.toFixed(0)} ms
                        </div>
                      </div>
                      <div class="flex shrink-0 items-center gap-1.5">
                        {#if out.state === "failed"}
                          <button
                            type="button"
                            class="btn btn-secondary btn-sm"
                            disabled={engineBusy}
                            onclick={handleRetryFailed}
                          >
                            重试
                          </button>
                        {/if}
                        <span
                          class="chip {out.state === 'running' ? 'chip-success' : out.state === 'failed' ? 'chip-danger' : 'chip-neutral'}"
                        >
                          {out.state === "running" ? "正常" : out.state === "failed" ? "异常" : out.state}
                        </span>
                      </div>
                    </div>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
        </section>
      </div>
    {:else}
      <div class="flex flex-col gap-2.5" data-testid="settings-appearance-view">
        <!-- 主题配色模式 -->
        <section class="card p-3.5">
          <div class="flex items-center justify-between gap-2">
            <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
              主题
            </h3>
            <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              当前：{resolvedTheme === "light" ? "浅色" : "深色"}
            </span>
          </div>

          <div class="mt-2 grid grid-cols-3 gap-2">
            {#each THEME_OPTIONS as opt (opt.id)}
              <button
                type="button"
                class="option-card flex items-center justify-center py-2 text-center"
                class:option-card-active={themePref === opt.id}
                data-testid="settings-theme-{opt.id}"
                onclick={() => setThemePreference(opt.id)}
              >
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {opt.label}
                </span>
              </button>
            {/each}
          </div>
        </section>

        <!-- 毛玻璃背景透明度调节（Windows 11 DWM Acrylic 真模糊 + CSS 着色透明度同步） -->
        <section class="card flex flex-col gap-2.5 p-3.5" data-testid="settings-glass-opacity-card">
          <div class="flex items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                毛玻璃透明度
              </h3>
              <span class="tnum chip chip-accent">
                {Math.round(glassOpacity * 100)}%
              </span>
            </div>

            <button
              type="button"
              class="btn btn-secondary btn-sm"
              disabled={Math.abs(glassOpacity - DEFAULT_GLASS_OPACITY) < 0.01}
              onclick={() => handleGlassOpacityChange(DEFAULT_GLASS_OPACITY)}
            >
              恢复默认
            </button>
          </div>

          <div class="flex items-center gap-3 rounded-lg px-3 py-2" style:background="var(--surface-inset)">
            <span class="text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
              通透
            </span>
            <input
              type="range"
              min={MIN_GLASS_OPACITY}
              max={MAX_GLASS_OPACITY}
              step="0.01"
              value={glassOpacity}
              aria-label="调节窗口毛玻璃背景不透明度"
              class="rng flex-1"
              data-testid="slider-glass-opacity"
              oninput={(e) => handleGlassOpacityChange(Number((e.currentTarget as HTMLInputElement).value))}
            />
            <span class="text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
              实底
            </span>
          </div>

          <div class="grid grid-cols-3 gap-2">
            {#each GLASS_PRESETS as preset (preset.value)}
              <button
                type="button"
                class="option-card py-1.5 text-center"
                class:option-card-active={Math.abs(glassOpacity - preset.value) < 0.015}
                onclick={() => handleGlassOpacityChange(preset.value)}
              >
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {preset.label}
                </span>
              </button>
            {/each}
          </div>
        </section>

        <!-- 三款主品牌图标切换（仅展示图标与名称，无冗余文字解释） -->
        <section class="card p-3.5" data-testid="settings-brand-icons">
          <div class="flex items-center justify-between gap-2">
            <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
              应用图标
            </h3>
            <button
              type="button"
              class="btn btn-secondary btn-sm"
              class:option-pill-on={brandIconPref === "auto"}
              onclick={() => setBrandIconPreference("auto")}
            >
              跟随主题
            </button>
          </div>

          <div class="mt-2 grid grid-cols-3 gap-2">
            {#each BRAND_ICONS as icon (icon.id)}
              <button
                type="button"
                class="option-card flex flex-col items-center py-2.5 text-center"
                class:option-card-active={resolvedBrandIcon === icon.id && brandIconPref !== "auto"}
                data-testid="settings-icon-{icon.id}"
                onclick={() => setBrandIconPreference(icon.id)}
              >
                <BrandIcon variant={icon.id} size={40} />
                <div class="mt-1.5 text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {icon.title}
                </div>
              </button>
            {/each}
          </div>
        </section>
      </div>
    {/if}
  </div>
</div>

<style>
  .option-card {
    padding: 10px 12px;
    border: 1.5px solid transparent;
    border-radius: var(--radius-md);
    background: var(--surface-inset);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      box-shadow var(--dur-fast) var(--ease-apple);
  }
  .option-card:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    border-color: var(--border-default);
  }
  .option-card-active {
    background: var(--selected-surface);
    border-color: var(--selected-border);
    box-shadow: var(--shadow-accent-glow);
    color: var(--color-accent-text);
  }

  .option-pill-on {
    background: var(--seg-active-bg);
    color: var(--seg-active-text);
    box-shadow: var(--seg-active-shadow);
  }

  @media (prefers-contrast: more) {
    .option-card-active,
    .option-pill-on {
      border-color: var(--color-accent);
    }
  }
</style>
