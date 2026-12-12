<script lang="ts">
  /**
   * 设置中心 · 常规选项卡（启动与权限、全局快捷键、调试日志、重置与清理）。
   */
  import { onMount } from "svelte";
  import { api } from "../../lib/api";
  import type { AppSettings, DebugLogInfo, DebugLogLevel, HotkeyStatus, StartupStatus } from "../../lib/api";
  import { formatBytes } from "../../lib/utils/format";
  import SelectMenu from "../SelectMenu.svelte";
  import type { SelectOption } from "../SelectMenu.svelte";
  import type { BannerKind } from "../common/AlertBanner.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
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
  let blacklistInput = $state("");
  let blacklistBusy = $state(false);
  let confirmClearBlacklist = $state(false);
  let processPickerOpen = $state(false);
  let processPickerLoading = $state(false);
  let processFilter = $state("");
  let runningProcessNames = $state<string[]>([]);
  let expBusy = $state(false);
  let appVersion = $state<string>("");

  const filteredRunningProcesses = $derived.by(() => {
    const q = processFilter.trim().toLowerCase();
    if (!q) return runningProcessNames;
    return runningProcessNames.filter((name) => name.toLowerCase().includes(q));
  });

  onMount(() => {
    void api
      .getAppVersion()
      .then((v) => {
        appVersion = v;
      })
      .catch(() => {});
  });

  const DEBUG_LEVELS: Array<{ id: DebugLogLevel; label: string }> = [
    { id: "error", label: "ERROR" },
    { id: "warn", label: "WARN" },
    { id: "info", label: "INFO" },
    { id: "debug", label: "DEBUG" },
    { id: "trace", label: "TRACE" },
  ];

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

  async function applyStartup(enabled: boolean, runAsAdmin: boolean, delaySecs: number) {
    if (startupBusy) return;
    startupBusy = true;
    startupError = null;
    onClearNotice();
    try {
      const next = await api.setStartupConfig(enabled, runAsAdmin, delaySecs);
      onStartupUpdated(next);
      onSettingsUpdated({ ...settings, startup_delay_secs: next.delay_secs });
      if (!next.autostart_enabled) {
        onNotify("ok", "已关闭开机自启动");
      } else if (next.run_as_admin) {
        onNotify("ok", `已开启管理员权限开机自启（延迟 ${next.delay_secs} 秒）`);
      } else {
        onNotify(
          "ok",
          next.delay_secs > 0 ? `已开启开机自启（延迟 ${next.delay_secs} 秒）` : "已开启开机自启动",
        );
      }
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
      onNotify("ok", info.enabled ? "已开启调试日志记录" : "已关闭调试日志记录");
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
      onNotify("ok", `日志级别已切换为 ${info.level.toUpperCase()}`);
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
      onNotify("ok", "下次打开托盘面板将展示首次引导");
    } catch (e) {
      onNotify("danger", String(e));
    }
  }

  async function handleClearAllRoutes() {
    try {
      await api.clearAllCustomRoutes();
      confirmClearAll = false;
      onRefreshEngine();
      onNotify("ok", "已恢复全部应用为系统默认输出");
    } catch (e) {
      onNotify("danger", String(e));
    }
  }

  async function refreshRunningProcesses() {
    processPickerLoading = true;
    try {
      runningProcessNames = await api.listRunningProcessNames();
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      processPickerLoading = false;
    }
  }

  async function toggleProcessPicker() {
    processPickerOpen = !processPickerOpen;
    if (processPickerOpen) {
      processFilter = "";
      await refreshRunningProcesses();
    }
  }

  async function handleAddBlacklist(targetExe: string) {
    const trimmed = targetExe.trim();
    if (!trimmed || blacklistBusy) return;
    blacklistBusy = true;
    onClearNotice();
    try {
      const next = await api.addBlacklistedApp(trimmed);
      onSettingsUpdated(next);
      blacklistInput = "";
      onRefreshEngine();
      onNotify("ok", `已将 ${trimmed} 加入软件黑名单`);
      if (processPickerOpen) {
        const lower = trimmed.toLowerCase();
        runningProcessNames = runningProcessNames.filter((p) => p.toLowerCase() !== lower);
      }
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      blacklistBusy = false;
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
      if (processPickerOpen) {
        await refreshRunningProcesses();
      }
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
      if (processPickerOpen) {
        await refreshRunningProcesses();
      }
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
      onNotify(
        "ok",
        updated.experimental_bt_sink
          ? "已开启实验性「蓝牙接收」功能，可在窗口顶部标签与托盘菜单访问"
          : "已关闭实验性「蓝牙接收」功能并同步停用接收服务",
      );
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
      onNotify(
        "ok",
        updated.experimental_audio_devices
          ? "已开启实验性「音频设备管理」功能，可在窗口顶部标签与托盘菜单访问"
          : "已关闭实验性「音频设备管理」功能",
      );
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      expBusy = false;
    }
  }
</script>

<div class="flex flex-col gap-3" data-testid="settings-general-view">
  <!-- 卡片 1：开机自启与管理员权限 -->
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
              onclick={() => applyStartup(true, startupStatus?.run_as_admin ?? false, opt.value)}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </div>
    {/if}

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

  <!-- 卡片 2：全局静音快捷键 -->
  <section class="card flex flex-col gap-2.5 p-4" data-testid="settings-hotkeys-card">
    <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
      全局快捷键
    </h3>

    <div class="grid-12-tight">
      <div class="g-col-6 flex flex-col gap-1.5 rounded-lg p-3" style:background="var(--surface-inset)">
        <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
          静音默认麦克风
        </span>
        <SelectMenu
          options={MIC_HOTKEY_OPTIONS}
          value={hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute}
          disabled={hotkeyBusy}
          ariaLabel="静音默认麦克风快捷键"
          testId="hotkey-mic-select"
          onSelect={(v) => applyHotkeys(v, hotkeyStatus?.out_mute ?? settings.hotkey_out_mute)}
        />
      </div>

      <div class="g-col-6 flex flex-col gap-1.5 rounded-lg p-3" style:background="var(--surface-inset)">
        <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
          静音默认主输出
        </span>
        <SelectMenu
          options={OUT_HOTKEY_OPTIONS}
          value={hotkeyStatus?.out_mute ?? settings.hotkey_out_mute}
          disabled={hotkeyBusy}
          ariaLabel="静音默认主输出快捷键"
          testId="hotkey-out-select"
          onSelect={(v) => applyHotkeys(hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute, v)}
        />
      </div>
    </div>

    {#if hotkeyError}
      <div class="rounded-lg px-3 py-1.5 text-[length:var(--text-xs)] notice-warn notice-warn-text">
        {hotkeyError}
      </div>
    {/if}
  </section>

  <!-- 卡片 3：软件黑名单 -->
  <section class="card flex flex-col gap-2.5 p-4" data-testid="settings-blacklist-card">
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

    <div class="flex items-center gap-2">
      <input
        type="text"
        class="inpx min-w-0 flex-1 font-mono text-[length:var(--text-xs)]"
        placeholder="输入进程名（例如 NahimicSvc64.exe）"
        bind:value={blacklistInput}
        disabled={blacklistBusy}
        data-testid="input-blacklist-exe"
        onkeydown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void handleAddBlacklist(blacklistInput);
          }
        }}
      />
      <button
        type="button"
        class="btn btn-primary shrink-0"
        disabled={blacklistBusy || blacklistInput.trim().length === 0}
        data-testid="btn-add-blacklist"
        onclick={() => void handleAddBlacklist(blacklistInput)}
      >
        添加
      </button>
      <button
        type="button"
        class="btn btn-secondary shrink-0"
        disabled={blacklistBusy}
        data-testid="btn-toggle-process-picker"
        onclick={toggleProcessPicker}
      >
        {processPickerOpen ? "收起进程列表" : "从运行中进程选择"}
      </button>
    </div>

    {#if processPickerOpen}
      <div
        class="flex flex-col gap-2 rounded-lg p-2.5"
        style:background="var(--surface-inset)"
        data-testid="blacklist-process-picker"
      >
        <div class="grid-12-tight items-center">
          <div class="g-col-9">
            <div class="search-field">
              <span class="search-field-icon" aria-hidden="true">
                <UiIcon name="search" size={12} />
              </span>
              <input
                type="text"
                class="inpx inpx-search text-[length:var(--text-xs)]"
                placeholder="搜索当前运行中的 .exe 进程..."
                bind:value={processFilter}
              />
            </div>
          </div>
          <div class="g-col-3 flex justify-end">
            <button
              type="button"
              class="btn btn-secondary shrink-0"
              disabled={processPickerLoading}
              onclick={refreshRunningProcesses}
            >
              <UiIcon name="refresh" size={12} />
              <span>刷新</span>
            </button>
          </div>
        </div>

        {#if processPickerLoading}
          <div class="py-2 text-center text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            正在读取运行中进程...
          </div>
        {:else if filteredRunningProcesses.length === 0}
          <div class="py-2 text-center text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            没有匹配的可选进程
          </div>
        {:else}
          <div class="flex max-h-40 flex-col gap-1 overflow-y-auto pr-1">
            {#each filteredRunningProcesses as proc (proc)}
              <div class="flex items-center justify-between gap-2 rounded px-2 py-1 transition-colors hover:bg-[var(--surface-inset-hover)]">
                <span class="truncate font-mono text-[length:var(--text-xs)]" style:color="var(--text-primary)">
                  {proc}
                </span>
                <button
                  type="button"
                  class="btn btn-secondary btn-sm shrink-0"
                  disabled={blacklistBusy}
                  onclick={() => void handleAddBlacklist(proc)}
                >
                  屏蔽
                </button>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}

    {#if settings.blacklisted_apps.length > 0}
      <div class="flex flex-wrap gap-1.5 pt-0.5" data-testid="blacklist-items-list">
        {#each settings.blacklisted_apps as item (item)}
          <div
            class="inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[length:var(--text-xs)]"
            style:background="var(--surface-inset)"
          >
            <span class="font-mono" style:color="var(--text-primary)">{item}</span>
            <button
              type="button"
              class="btn btn-ghost btn-icon h-5 w-5"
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
  </section>

  <!-- 卡片 4：实验性功能 -->
  <section class="card flex flex-col gap-2.5 p-4" data-testid="settings-experimental-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          实验性功能
        </h3>
        <span class="chip chip-warning">实验性</span>
      </div>
    </div>

    <div
      class="flex items-center justify-between gap-3 rounded-lg px-3 py-2.5"
      style:background="var(--surface-inset)"
    >
      <div class="min-w-0">
        <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
          虚拟蓝牙音频接收（A2DP Sink）
        </div>
        <div class="mt-0.5 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
          开启后在顶部导航与托盘菜单显示「蓝牙接收」入口，支持将手机、平板或游戏机声音经蓝牙传入电脑播放；关闭时自动停用接收。
        </div>
      </div>
      <button
        type="button"
        class="swx swx-lg swx-glow shrink-0"
        role="switch"
        aria-checked={settings.experimental_bt_sink}
        aria-label="开启实验性虚拟蓝牙音频接收"
        disabled={expBusy}
        data-testid="switch-experimental-bt-sink"
        onclick={handleToggleExperimentalBtSink}
      ></button>
    </div>

    <div
      class="flex items-center justify-between gap-3 rounded-lg px-3 py-2.5"
      style:background="var(--surface-inset)"
    >
      <div class="min-w-0">
        <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
          音频设备管理与无线电量监测
        </div>
        <div class="mt-0.5 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
          开启后在顶部导航与托盘菜单显示「设备管理」入口，轻量化管理播放/录音设备默认角色、一键启停、实时电平与蓝牙/无线外设电量（低频按需采集，未开启不占用外设通信）。
        </div>
      </div>
      <button
        type="button"
        class="swx swx-lg swx-glow shrink-0"
        role="switch"
        aria-checked={settings.experimental_audio_devices}
        aria-label="开启实验性音频设备管理"
        disabled={expBusy}
        data-testid="switch-experimental-audio-devices"
        onclick={handleToggleExperimentalAudioDevices}
      ></button>
    </div>
  </section>

  <!-- 卡片 5：调试日志 -->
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
        disabled={logBusy}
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
        class="seg-ctrl seg-ctrl-sub {debugLogInfo?.enabled ?? settings.debug_logging ? '' : 'opacity-75'}"
        role="group"
        aria-label="调试日志记录级别"
        data-testid="debug-log-level-select"
      >
        {#each DEBUG_LEVELS as lv (lv.id)}
          <button
            type="button"
            class="seg-btn tnum"
            class:seg-btn-active={(debugLogInfo?.level ?? settings.debug_log_level ?? "info") === lv.id}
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

  <!-- 卡片 4：重置与清理 -->
  <section class="card px-4 py-1">
    <div class="flex items-center justify-between gap-2 py-2.5">
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        首次使用引导
      </span>
      <button type="button" class="btn btn-secondary btn-sm" onclick={handleResetOnboarding}>
        重新查看
      </button>
    </div>

    <div class="flex items-center justify-between gap-2 border-t py-2.5" style:border-color="var(--border-subtle)">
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

    <div class="flex items-center justify-between gap-2 border-t py-2.5" style:border-color="var(--border-subtle)">
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        当前版本
      </span>
      <span class="chip chip-neutral tnum" data-testid="settings-app-version">
        {appVersion ? `v${appVersion}` : "读取中"}
      </span>
    </div>
  </section>
</div>
