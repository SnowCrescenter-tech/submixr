<script lang="ts">
  import { platform } from "../../lib/platform";
  /**
   * 设置中心 · 常规选项卡（启动与权限、全局快捷键、软件黑名单、实验性功能、调试日志、其他与关于）。
   */
  import { onMount } from "svelte";
  import { api } from "../../lib/api";
  import type {
    AppSettings,
    DebugLogInfo,
    DebugLogLevel,
    HotkeyStatus,
    RunningProcess,
    StartupStatus,
  } from "../../lib/api";
  import { formatBytes } from "../../lib/utils/format";
  import type { BannerKind } from "../common/AlertBanner.svelte";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import UiIcon from "../icons/UiIcon.svelte";
  import HotkeyRecorder from "./HotkeyRecorder.svelte";

  interface Props {
    onBlacklistApp: (exeName: string) => Promise<boolean>;
    settings: AppSettings;
    startupStatus: StartupStatus | null;
    hotkeyStatus: HotkeyStatus | null;
    debugLogInfo: DebugLogInfo | null;
    onSettingsUpdated: (s: AppSettings) => void;
    onStartupUpdated: (s: StartupStatus) => void;
    onHotkeyUpdated: (s: HotkeyStatus) => void;
    onDebugLogUpdated: (info: DebugLogInfo) => void;
    onReloadSystemStates: () => Promise<void>;
    onRefreshEngine: () => void;
    onExportDiagReport: () => Promise<void>;
    debugBusy: boolean;
    onNotify: (kind: BannerKind, text: string) => void;
    onClearNotice: () => void;
  }

  let {
    onBlacklistApp,
    settings,
    startupStatus,
    hotkeyStatus,
    debugLogInfo,
    onSettingsUpdated,
    onStartupUpdated,
    onHotkeyUpdated,
    onDebugLogUpdated,
    onReloadSystemStates,
    onRefreshEngine,
    onExportDiagReport,
    debugBusy,
    onNotify,
    onClearNotice,
  }: Props = $props();

  let startupBusy = $state(false);
  let startupError = $state<string | null>(null);
  let hotkeyBusy = $state(false);
  let hotkeyError = $state<string | null>(null);
  let logBusy = $state(false);
  let confirmClearAll = $state(false);
  let blacklistQuery = $state("");
  let blacklistBusy = $state(false);
  let confirmClearBlacklist = $state(false);
  let processListLoading = $state(false);
  let runningProcesses = $state<RunningProcess[]>([]);
  let expBusy = $state(false);
  let appVersion = $state<string>("");

  const MIC_HOTKEY_PRESETS = ["Ctrl+Shift+M", "Ctrl+Alt+M", "F9"];
  const OUT_HOTKEY_PRESETS = ["Ctrl+Shift+O", "Ctrl+Alt+O", "F10"];

  const DEBUG_LEVELS: Array<{ id: DebugLogLevel; label: string }> = [
    { id: "error", label: "ERROR" },
    { id: "warn", label: "WARN" },
    { id: "info", label: "INFO" },
    { id: "debug", label: "DEBUG" },
    { id: "trace", label: "TRACE" },
  ];

  const DELAY_OPTIONS: Array<{ value: number; label: string }> = [
    { value: 0, label: "立即" },
    { value: 15, label: "15 秒" },
    { value: 30, label: "30 秒" },
  ];

  function normalizeProcessInput(raw: string): string {
    const trimmed = raw.trim();
    if (!trimmed) return "";
    return (trimmed.split(/[\\/]/).pop() ?? trimmed).trim();
  }

  const blacklistedSet = $derived(
    new Set(settings.blacklisted_apps.map((item) => item.toLowerCase())),
  );

  const filteredRunningProcesses = $derived.by(() => {
    const q = blacklistQuery.trim().toLowerCase();
    return runningProcesses.filter((proc) => {
      if (blacklistedSet.has(proc.exe_name.toLowerCase())) return false;
      if (!q) return true;
      return (
        proc.display_name.toLowerCase().includes(q) ||
        proc.exe_name.toLowerCase().includes(q)
      );
    });
  });

  /** 当输入的进程名有效且未在当前运行列表中精确命中时，在列表首行提供一键手动屏蔽入口 */
  const manualAddCandidate = $derived.by(() => {
    const normalized = normalizeProcessInput(blacklistQuery);
    if (!normalized) return null;
    const lower = normalized.toLowerCase();
    if (lower === "submixr.exe" || lower === "submixr-desktop.exe") return null;
    if (blacklistedSet.has(lower)) return null;
    const exactInRunning = runningProcesses.some((p) => p.exe_name.toLowerCase() === lower);
    if (exactInRunning) return null;
    if (filteredRunningProcesses.length === 0 || lower.endsWith(".exe")) {
      return normalized;
    }
    return null;
  });

  onMount(() => {
    void api
      .getAppVersion()
      .then((v) => {
        appVersion = v;
      })
      .catch(() => {});
    void refreshRunningProcesses();
  });

  async function applyStartup(enabled: boolean, runAsAdmin: boolean, delaySecs: number) {
    if (startupBusy) return;
    startupBusy = true;
    startupError = null;
    onClearNotice();
    try {
      const next = await api.setStartupConfig(enabled, runAsAdmin, delaySecs);
      onStartupUpdated(next);
      onSettingsUpdated({ ...settings, startup_delay_secs: next.delay_secs });
    } catch (e) {
      startupError = String(e);
      await onReloadSystemStates();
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
      onHotkeyUpdated(st);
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

  async function handleToggleDebugLogging() {
    if (logBusy) return;
    logBusy = true;
    const next = !(debugLogInfo?.enabled ?? settings.debug_logging);
    try {
      const info = await api.setDebugLogging(next);
      onDebugLogUpdated(info);
      onSettingsUpdated({ ...settings, debug_logging: info.enabled });
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      logBusy = false;
    }
  }

  async function handleChangeDebugLevel(level: DebugLogLevel) {
    if (logBusy) return;
    logBusy = true;
    try {
      const info = await api.setDebugLogLevel(level);
      onDebugLogUpdated(info);
      onSettingsUpdated({ ...settings, debug_log_level: info.level });
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      logBusy = false;
    }
  }

  async function handleClearDebugLogs() {
    if (logBusy) return;
    logBusy = true;
    try {
      const info = await api.clearDebugLogs();
      onDebugLogUpdated(info);
      onNotify("ok", "已清空历史调试日志");
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      logBusy = false;
    }
  }

  function handleOpenLogDir() {
    void api.openDebugLogDir().catch((e) => {
      onNotify("danger", String(e));
    });
  }

  async function handleResetOnboarding() {
    try {
      await api.resetOnboarding();
      onNotify("ok", `下次打开${platform.panel}面板将展示首次引导`);
    } catch (e) {
      onNotify("danger", String(e));
    }
  }

  let clearingAll = $state(false);
  let processSeq = 0;

  async function handleClearAllRoutes() {
    if (clearingAll) return;
    clearingAll = true;
    try {
      await api.clearAllCustomRoutes();
      confirmClearAll = false;
      onRefreshEngine();
      onNotify("ok", "已恢复全部应用为系统默认输出");
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      clearingAll = false;
    }
  }

  async function refreshRunningProcesses() {
    const seq = ++processSeq;
    processListLoading = true;
    try {
      const list = await api.listRunningProcesses();
      if (seq === processSeq) {
        runningProcesses = list;
      }
    } catch (e) {
      if (seq === processSeq) {
        onNotify("danger", String(e));
      }
    } finally {
      if (seq === processSeq) {
        processListLoading = false;
      }
    }
  }

  async function handleAddBlacklist(targetExe: string) {
    const trimmed = normalizeProcessInput(targetExe);
    if (!trimmed || blacklistBusy) return;
    blacklistBusy = true;
    onClearNotice();
    try {
      if (!(await onBlacklistApp(trimmed))) return;
      blacklistQuery = "";
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      blacklistBusy = false;
    }
  }

  function handleBlacklistEnter() {
    if (manualAddCandidate) {
      void handleAddBlacklist(manualAddCandidate);
      return;
    }
    const q = normalizeProcessInput(blacklistQuery).toLowerCase();
    if (!q) return;
    const exact = filteredRunningProcesses.find((p) => p.exe_name.toLowerCase() === q);
    if (exact) {
      void handleAddBlacklist(exact.exe_name);
    } else if (filteredRunningProcesses.length === 1) {
      void handleAddBlacklist(filteredRunningProcesses[0].exe_name);
    }
  }

  async function handleRemoveBlacklist(exeName: string) {
    if (blacklistBusy) return;
    blacklistBusy = true;
    onClearNotice();
    try {
      const next = await api.removeBlacklistedApp(exeName);
      onSettingsUpdated(next);
      onRefreshEngine();
      onNotify("ok", `已将 ${exeName} 移出黑名单`);
      await refreshRunningProcesses();
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      blacklistBusy = false;
    }
  }

  async function handleClearBlacklist() {
    if (blacklistBusy) return;
    blacklistBusy = true;
    onClearNotice();
    try {
      const next = await api.clearBlacklistedApps();
      onSettingsUpdated(next);
      confirmClearBlacklist = false;
      onRefreshEngine();
      onNotify("ok", "已清空软件黑名单");
      await refreshRunningProcesses();
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      blacklistBusy = false;
    }
  }

  async function handleToggleExperimentalBtSink() {
    if (expBusy) return;
    expBusy = true;
    onClearNotice();
    const nextEnabled = !settings.experimental_bt_sink;
    try {
      const updated = await api.setExperimentalBtSink(nextEnabled);
      onSettingsUpdated(updated);
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      expBusy = false;
    }
  }

  async function handleToggleExperimentalAudioDevices() {
    if (expBusy) return;
    expBusy = true;
    onClearNotice();
    const nextEnabled = !settings.experimental_audio_devices;
    try {
      const updated = await api.setExperimentalAudioDevices(nextEnabled);
      onSettingsUpdated(updated);
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      expBusy = false;
    }
  }
</script>

<div class="flex flex-col gap-3" data-testid="settings-general-view">
  <!-- 卡片 1：开机自启与管理员权限 -->
  <section class="card px-4 pt-3.5 pb-1" data-testid="settings-startup-card">
    <div class="flex flex-wrap items-center justify-between gap-2 pb-2.5">
      <div class="flex items-center gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          {platform.elevation ? "启动与权限" : "启动设置"}
        </h3>
        {#if platform.elevation && startupStatus?.is_elevated}
          <span class="chip chip-success" data-testid="privilege-badge-admin">管理员权限</span>
        {:else if platform.elevation}
          <span class="chip chip-neutral" data-testid="privilege-badge-user">标准用户</span>
        {/if}
      </div>

      {#if platform.elevation && startupStatus && !startupStatus.is_elevated}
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

    <div
      class="flex items-center justify-between gap-3 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        开机自启动
      </span>
      <button
        type="button"
        class="swx swx-lg"
        role="switch"
        aria-checked={startupStatus?.autostart_enabled ?? false}
        aria-label="开机自启动"
        disabled={startupBusy}
        data-testid="switch-autostart"
        onclick={() => {
          const next = !(startupStatus?.autostart_enabled ?? false);
          void applyStartup(
            next,
            next ? (platform.elevation && (startupStatus?.run_as_admin ?? false)) : false,
            startupStatus?.delay_secs ?? settings.startup_delay_secs,
          );
        }}
      ></button>
    </div>

    {#if startupStatus?.autostart_enabled}
      <div
        class="flex flex-wrap items-center justify-between gap-2 border-t py-2.5"
        style:border-color="var(--border-subtle)"
      >
        <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
          启动延迟
        </span>
        <div class="seg-ctrl" role="group" aria-label="开机启动延迟" data-testid="startup-delay-select">
          {#each DELAY_OPTIONS as opt (opt.value)}
            <button
              type="button"
              class="seg-btn"
              class:seg-btn-active={(startupStatus?.delay_secs ?? settings.startup_delay_secs) === opt.value}
              aria-pressed={(startupStatus?.delay_secs ?? settings.startup_delay_secs) === opt.value}
              disabled={startupBusy}
              onclick={() => applyStartup(true, platform.elevation && (startupStatus?.run_as_admin ?? false), opt.value)}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </div>
    {/if}

    {#if platform.elevation}
      {@const autostartOn = Boolean(startupStatus?.autostart_enabled)}
      <div
        class="flex items-center justify-between gap-3 border-t py-2.5"
        style:border-color="var(--border-subtle)"
      >
        <div class="min-w-0">
          <div
            class="text-[length:var(--text-xs)] font-medium"
            style:color={autostartOn ? "var(--text-primary)" : "var(--text-secondary)"}
          >
            以管理员权限开机自启
          </div>
          <div class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            {autostartOn
              ? "允许直接控制以管理员身份运行的应用声音"
              : "请先开启上方的「开机自启动」开关"}
          </div>
        </div>
        <button
          type="button"
          class="swx swx-lg shrink-0"
          role="switch"
          aria-checked={autostartOn && (startupStatus?.run_as_admin ?? false)}
          aria-label="以管理员权限开机自启"
          disabled={startupBusy || !autostartOn}
          data-testid="switch-autostart-admin"
          onclick={() => {
            if (!autostartOn) return;
            const nextAdmin = !(startupStatus?.run_as_admin ?? false);
            void applyStartup(
              true,
              nextAdmin,
              startupStatus?.delay_secs ?? settings.startup_delay_secs,
            );
          }}
        ></button>
      </div>
    {/if}

    {#if startupError}
      <div class="mb-2.5 rounded-lg border px-3 py-2 text-[length:var(--text-xs)] notice-danger notice-danger-text" role="alert">
        {startupError}
      </div>
    {/if}
  </section>

  <!-- 卡片 2：全局静音快捷键（行内点击录制） -->
  <section class="card px-4 pt-3.5 pb-1" data-testid="settings-hotkeys-card">
    <div class="flex flex-wrap items-center justify-between gap-2 pb-2.5">
      <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        全局快捷键
      </h3>
      <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
        点击按键框后直接按下组合键录制
      </span>
    </div>

    <div
      class="flex flex-wrap items-center justify-between gap-3 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        静音默认麦克风
      </span>
      <HotkeyRecorder
        value={hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute}
        disabled={hotkeyBusy}
        ariaLabel="静音默认麦克风快捷键"
        testId="hotkey-mic-recorder"
        presets={MIC_HOTKEY_PRESETS}
        onChange={(v) => applyHotkeys(v, hotkeyStatus?.out_mute ?? settings.hotkey_out_mute)}
      />
    </div>

    <div
      class="flex flex-wrap items-center justify-between gap-3 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        静音默认主输出
      </span>
      <HotkeyRecorder
        value={hotkeyStatus?.out_mute ?? settings.hotkey_out_mute}
        disabled={hotkeyBusy}
        ariaLabel="静音默认主输出快捷键"
        testId="hotkey-out-recorder"
        presets={OUT_HOTKEY_PRESETS}
        onChange={(v) => applyHotkeys(hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute, v)}
      />
    </div>

    {#if hotkeyError}
      <div class="mb-2.5 rounded-lg border px-3 py-1.5 text-[length:var(--text-xs)] notice-warn notice-warn-text" role="status">
        {hotkeyError}
      </div>
    {/if}
  </section>

  <!-- 卡片 3：软件黑名单（已屏蔽置顶 + 单一搜索输入框 + 可视化运行进程列表） -->
  <section class="card flex flex-col gap-2.5 px-4 py-3.5" data-testid="settings-blacklist-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          软件黑名单
        </h3>
        <span
          class="tnum chip {settings.blacklisted_apps.length > 0 ? 'chip-accent' : 'chip-neutral'}"
          data-testid="blacklist-count-chip"
        >
          {settings.blacklisted_apps.length} 项
        </span>
      </div>

      {#if settings.blacklisted_apps.length > 0}
        {#if !confirmClearBlacklist}
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            disabled={blacklistBusy}
            data-testid="btn-clear-blacklist"
            onclick={() => (confirmClearBlacklist = true)}
          >
            清空全部
          </button>
        {:else}
          <div class="flex items-center gap-1.5">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={blacklistBusy}
              onclick={() => (confirmClearBlacklist = false)}
            >
              取消
            </button>
            <button
              type="button"
              class="btn btn-danger btn-sm"
              disabled={blacklistBusy}
              data-testid="btn-confirm-clear-blacklist"
              onclick={handleClearBlacklist}
            >
              确认清空
            </button>
          </div>
        {/if}
      {/if}
    </div>

    <p class="text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
      加入黑名单的可执行文件（如声卡伴侣或驱动服务）不会出现在音频控制列表中，其自定义多路路由也会自动恢复系统默认。
    </p>

    <!-- 已隐藏标签置顶并设最大高度防极端多条目挤出搜索框，单胶囊限宽截断防撑破 -->
    {#if settings.blacklisted_apps.length > 0}
      <div class="flex max-h-28 flex-wrap gap-1.5 overflow-y-auto" data-testid="blacklist-items-list">
        {#each settings.blacklisted_apps as item (item)}
          <div
            class="inline-flex max-w-full items-center gap-1 rounded-full border py-0.5 pl-2.5 pr-0.5 text-[length:var(--text-xs)]"
            style:background="var(--surface-chip-neutral)"
            style:border-color="var(--border-subtle)"
          >
            <span
              class="min-w-0 truncate font-mono text-[length:var(--text-2xs)]"
              title={item}
              style:color="var(--text-primary)"
            >
              {item}
            </span>
            <button
              type="button"
              class="btn btn-ghost btn-icon-sm h-6 w-6 shrink-0 rounded-full"
              disabled={blacklistBusy}
              data-testid="remove-blacklist-{item}"
              title="从黑名单移出 {item}"
              aria-label="从黑名单移出 {item}"
              onclick={() => void handleRemoveBlacklist(item)}
            >
              <UiIcon name="close" size={11} />
            </button>
          </div>
        {/each}
      </div>
    {/if}

    <!-- 单一合并搜索/手动输入栏 -->
    <div class="flex items-center gap-2">
      <div class="search-field min-w-0 flex-1">
        <span class="search-field-icon" aria-hidden="true">
          <UiIcon name="search" size={13} />
        </span>
        <input
          type="text"
          maxlength={128}
          class="inpx inpx-search text-[length:var(--text-xs)]"
          placeholder="搜索运行中的应用或输入 .exe 进程名…"
          aria-label="搜索运行中的应用或输入可执行文件名"
          bind:value={blacklistQuery}
          disabled={blacklistBusy}
          data-testid="input-blacklist-exe"
          onkeydown={(e) => {
            if (e.isComposing || e.keyCode === 229) return;
            if (e.key === "Enter") {
              e.preventDefault();
              handleBlacklistEnter();
            }
          }}
        />
        {#if blacklistQuery.length > 0}
          <button
            type="button"
            class="search-field-clear"
            aria-label="清空搜索"
            onclick={() => (blacklistQuery = "")}
          >
            <UiIcon name="close" size={12} />
          </button>
        {/if}
      </div>

      <button
        type="button"
        class="btn btn-secondary shrink-0"
        disabled={processListLoading || blacklistBusy}
        data-testid="btn-refresh-processes"
        onclick={refreshRunningProcesses}
      >
        <UiIcon name="refresh" size={12} />
        <span>刷新</span>
      </button>
    </div>

    <!-- 运行中进程精简可视化列表（无多余嵌套盒，1px 分割线） -->
    <div
      class="flex max-h-44 flex-col overflow-y-auto border-t pt-1"
      style:border-color="var(--border-subtle)"
      data-testid="blacklist-process-list"
    >
      {#if manualAddCandidate}
        <button
          type="button"
          class="flex items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left transition-colors hover:bg-[var(--surface-inset-hover)]"
          disabled={blacklistBusy}
          data-testid="btn-manual-add-blacklist"
          onclick={() => void handleAddBlacklist(manualAddCandidate)}
        >
          <span class="flex min-w-0 items-center gap-2">
            <span
              class="flex h-6 w-6 shrink-0 items-center justify-center rounded-md"
              style:background="var(--color-accent-soft)"
              style:color="var(--color-accent-text)"
            >
              <UiIcon name="plus" size={12} />
            </span>
            <span class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--color-accent-text)">
              + 手动屏蔽 "{manualAddCandidate}"
            </span>
          </span>
          <span class="chip chip-accent shrink-0">添加</span>
        </button>
      {/if}

      {#if processListLoading}
        <div class="py-3 text-center text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          正在读取运行中进程…
        </div>
      {:else if filteredRunningProcesses.length === 0 && !manualAddCandidate}
        <div class="py-3 text-center text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {blacklistedSet.has(normalizeProcessInput(blacklistQuery).toLowerCase())
            ? "该进程已在软件黑名单中"
            : "没有匹配的可选进程"}
        </div>
      {:else}
        {#each filteredRunningProcesses as proc (proc.exe_name)}
          <div class="flex items-center justify-between gap-2 rounded-md px-2 py-1.5 transition-colors hover:bg-[var(--surface-inset-hover)]">
            <div class="flex min-w-0 items-center gap-2.5">
              <AppAvatarBadge
                displayName={proc.display_name || proc.exe_name}
                iconDataUrl={proc.icon_data_url}
                active={proc.is_audio_active}
                size="xs"
              />
              <div class="flex min-w-0 items-baseline gap-1.5">
                <span class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                  {proc.display_name || proc.exe_name}
                </span>
                <span
                  class="max-w-[46%] shrink-0 truncate font-mono text-[length:var(--text-2xs)]"
                  style:color="var(--text-tertiary)"
                >
                  {proc.exe_name}
                </span>
              </div>
            </div>
            <button
              type="button"
              class="btn btn-secondary btn-xs shrink-0"
              disabled={blacklistBusy}
              onclick={() => void handleAddBlacklist(proc.exe_name)}
            >
              隐藏
            </button>
          </div>
        {/each}
      {/if}
    </div>
  </section>

  <!-- 卡片 4：实验性功能 -->
  <section class="card px-4 pt-3.5 pb-1" data-testid="settings-experimental-card">
    <div class="flex flex-wrap items-center justify-between gap-2 pb-2.5">
      <div class="flex items-center gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          实验性功能
        </h3>
        <span class="chip chip-warning">实验性</span>
      </div>
    </div>

    {#if platform.bluetoothSink}
      <div
        class="flex items-center justify-between gap-3 border-t py-2.5"
        style:border-color="var(--border-subtle)"
      >
        <div class="min-w-0">
          <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
            虚拟蓝牙音频接收（A2DP Sink）
          </div>
          <div class="mt-0.5 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
            开启后在顶部导航与{platform.panel}菜单显示「蓝牙接收」入口，支持将手机、平板或游戏机声音经蓝牙传入电脑播放；关闭时自动停用接收。
          </div>
        </div>
        <button
          type="button"
          class="swx swx-lg shrink-0"
          role="switch"
          aria-checked={settings.experimental_bt_sink}
          aria-label="开启实验性虚拟蓝牙音频接收"
          disabled={expBusy}
          data-testid="switch-experimental-bt-sink"
          onclick={handleToggleExperimentalBtSink}
        ></button>
      </div>
    {/if}

    <div
      class="flex items-center justify-between gap-3 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <div class="min-w-0">
        <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
          设备管理与无线电量监测
        </div>
        <div class="mt-0.5 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
          开启后在顶部导航与{platform.panel}菜单显示「设备管理」入口，轻量化管理播放/录音设备默认角色、一键启停、实时电平与蓝牙/无线外设电量（低频按需采集，未开启不占用外设通信）。
        </div>
      </div>
      <button
        type="button"
        class="swx swx-lg shrink-0"
        role="switch"
        aria-checked={settings.experimental_audio_devices}
        aria-label="开启实验性设备管理"
        disabled={expBusy}
        data-testid="switch-experimental-audio-devices"
        onclick={handleToggleExperimentalAudioDevices}
      ></button>
    </div>
  </section>

  <!-- 卡片 5：调试日志 -->
  <section class="card px-4 pt-3.5 pb-1" data-testid="settings-debug-log-card">
    <div class="flex flex-wrap items-center justify-between gap-2 pb-2.5">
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
        class="swx swx-lg"
        role="switch"
        aria-checked={debugLogInfo?.enabled ?? settings.debug_logging}
        aria-label="开关底层调试日志"
        disabled={logBusy}
        data-testid="switch-debug-logging"
        onclick={handleToggleDebugLogging}
      ></button>
    </div>

    <div
      class="flex flex-wrap items-center justify-between gap-2 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        日志级别
      </span>
      <div
        class="seg-ctrl {debugLogInfo?.enabled ?? settings.debug_logging ? '' : 'opacity-75'}"
        role="group"
        aria-label="调试日志记录级别"
        data-testid="debug-log-level-select"
      >
        {#each DEBUG_LEVELS as lv (lv.id)}
          <button
            type="button"
            class="seg-btn tnum"
            class:seg-btn-active={(debugLogInfo?.level ?? settings.debug_log_level ?? "info") === lv.id}
            aria-pressed={(debugLogInfo?.level ?? settings.debug_log_level ?? "info") === lv.id}
            disabled={logBusy}
            data-testid="debug-level-{lv.id}"
            onclick={() => handleChangeDebugLevel(lv.id)}
          >
            {lv.label}
          </button>
        {/each}
      </div>
    </div>

    <div
      class="flex flex-wrap items-center justify-between gap-2 border-t py-2.5"
      style:border-color="var(--border-subtle)"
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
          disabled={logBusy || debugBusy}
          data-testid="btn-export-diag"
          onclick={onExportDiagReport}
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
          disabled={logBusy || (debugLogInfo?.file_count ?? 0) === 0}
          data-testid="btn-clear-logs"
          onclick={handleClearDebugLogs}
        >
          清空日志
        </button>
      </div>
    </div>
  </section>

  <!-- 卡片 6：其他与关于 -->
  <section class="card px-4 pt-3.5 pb-1" data-testid="settings-about-card">
    <div class="flex items-center justify-between gap-2 pb-2.5">
      <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        其他与关于
      </h3>
    </div>

    <div
      class="flex items-center justify-between gap-2 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        首次使用引导
      </span>
      <button type="button" class="btn btn-secondary btn-sm" onclick={handleResetOnboarding}>
        重新查看
      </button>
    </div>

    <div
      class="flex items-center justify-between gap-2 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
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
          <button type="button" class="btn btn-danger btn-sm" disabled={clearingAll} onclick={handleClearAllRoutes}>
            {clearingAll ? "清空中…" : "确认清空"}
          </button>
        </div>
      {/if}
    </div>

    <div
      class="flex items-center justify-between gap-2 border-t py-2.5"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        当前版本
      </span>
      <span class="chip chip-neutral tnum" data-testid="settings-app-version">
        {appVersion ? `v${appVersion}` : "读取中"}
      </span>
    </div>
  </section>
</div>
