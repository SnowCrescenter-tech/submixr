<script lang="ts">
  import type { BeginBlacklistEdit } from "./BlacklistDialog.svelte";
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
    StartupStatus,
  } from "../../lib/api";
  import { formatBytes } from "../../lib/utils/format";
  import type { BannerKind } from "../common/AlertBanner.svelte";
  import BlacklistDialog from "./BlacklistDialog.svelte";
  import UiIcon from "../icons/UiIcon.svelte";
  import HotkeyRecorder from "./HotkeyRecorder.svelte";

  interface Props {
    beginBlacklistEdit: BeginBlacklistEdit;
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
    beginBlacklistEdit,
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
  let managingBlacklist = $state(false);
  let expandBlacklist = $state(false);
  let blacklistBusy = $state(false);
  let confirmClearBlacklist = $state(false);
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

  onMount(() => {
    void api
      .getAppVersion()
      .then((v) => {
        appVersion = v;
      })
      .catch(() => {});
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

  async function removeBlacklistEntry(exeName: string) {
    const next = await api.removeBlacklistedApp(exeName);
    onSettingsUpdated(next);
    onRefreshEngine();
  }

  async function handleRemoveBlacklist(exeName: string) {
    if (blacklistBusy) return;
    confirmClearBlacklist = false;
    blacklistBusy = true;
    onClearNotice();
    try {
      await removeBlacklistEntry(exeName);
      onNotify("ok", `已将 ${exeName} 移出黑名单`);
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      blacklistBusy = false;
    }
  }

  async function handleClearBlacklist() {
    if (blacklistBusy || !confirmClearBlacklist || !settings.blacklisted_apps.length) return;
    blacklistBusy = true;
    onClearNotice();
    try {
      const next = await api.clearBlacklistedApps();
      onSettingsUpdated(next);
      confirmClearBlacklist = false;
      onRefreshEngine();
      onNotify("ok", "已清空软件黑名单");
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

<div class="general flex flex-col gap-3" data-testid="settings-general-view">
  <!-- 卡片 1：开机自启与管理员权限 -->
  <section class="card" data-testid="settings-startup-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="font-semibold" style:color="var(--text-primary)">
          {platform.elevation ? "启动与权限" : "启动设置"}
        </h3>
        {#if platform.elevation && startupStatus?.is_elevated}
          <span class="chip chip-success" data-testid="privilege-badge-admin">管理员权限</span>
        {:else if platform.elevation}
          <span class="secondary" data-testid="privilege-badge-user">标准用户</span>
        {/if}
      </div>

      {#if platform.elevation && startupStatus && !startupStatus.is_elevated}
        <button
          type="button"
          class="btn btn-secondary"
          disabled={startupBusy}
          data-testid="btn-restart-admin"
          onclick={handleRestartAsAdmin}
        >
          <UiIcon name="shield-check" size={14} />
          <span>以管理员重启</span>
        </button>
      {/if}
    </div>

    <div
      class="flex items-center justify-between gap-3 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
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
        class="flex flex-wrap items-center justify-between gap-2 border-t"
        style:border-color="var(--border-subtle)"
      >
        <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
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
        class="flex items-center justify-between gap-3 border-t"
        style:border-color="var(--border-subtle)"
      >
        <div class="min-w-0">
          <div
            class="text-[length:var(--text-base)] font-medium"
            style:color={autostartOn ? "var(--text-primary)" : "var(--text-secondary)"}
          >
            以管理员权限开机自启
          </div>
          <div class="mt-0.5 text-[length:var(--text-sm)]" style:color="var(--text-secondary)">
            {autostartOn
              ? "允许直接控制以管理员身份运行的应用声音"
              : "开启「开机自启动」后可用"}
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
      <div class="mb-2.5 rounded-lg border px-3 py-2 text-[length:var(--text-base)] notice-danger notice-danger-text" role="alert">
        {startupError}
      </div>
    {/if}
  </section>

  <!-- 卡片 2：全局静音快捷键（行内点击录制） -->
  <section class="card" data-testid="settings-hotkeys-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h3 class="font-semibold" style:color="var(--text-primary)">
        全局快捷键
      </h3>
      <span class="text-[length:var(--text-sm)]" style:color="var(--text-secondary)">
        点击后按下组合键录制
      </span>
    </div>

    <div
      class="flex flex-wrap items-center justify-between gap-3 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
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
      class="flex flex-wrap items-center justify-between gap-3 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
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
      <div class="mb-2.5 rounded-lg border px-3 py-1.5 text-[length:var(--text-base)] notice-warn notice-warn-text" role="status">
        {hotkeyError}
      </div>
    {/if}
  </section>

  <section class="card" data-testid="settings-blacklist-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="min-w-0">
        <div class="flex items-center gap-2">
          <h3 class="font-semibold">软件黑名单</h3>
          <span class="secondary tnum" data-testid="blacklist-count-chip">{settings.blacklisted_apps.length} 项</span>
        </div>
        <p class="secondary mt-1">屏蔽的应用不再显示在多媒体控制中，输出恢复为系统默认。</p>
      </div>
      <div class="ml-auto flex items-center gap-2">
        {#if confirmClearBlacklist && settings.blacklisted_apps.length}
          <button type="button" class="btn btn-ghost" disabled={blacklistBusy}
            onclick={() => (confirmClearBlacklist = false)}>取消</button>
          <button type="button" class="btn btn-danger" disabled={blacklistBusy}
            data-testid="btn-confirm-clear-blacklist" onclick={handleClearBlacklist}>确认清空</button>
        {:else}
          <button type="button" class="btn btn-secondary" disabled={blacklistBusy}
            data-testid="btn-manage-blacklist" aria-haspopup="dialog"
            onclick={() => { onClearNotice(); confirmClearBlacklist = false; managingBlacklist = true; }}>
            <UiIcon name="sliders-h" />管理
          </button>
          <button type="button" class="btn btn-secondary" disabled={blacklistBusy || !settings.blacklisted_apps.length}
            data-testid="btn-clear-blacklist" onclick={() => (confirmClearBlacklist = true)}>清空全部</button>
        {/if}
      </div>
    </div>

    {#if settings.blacklisted_apps.length}
      <div class="summary-list" data-testid="blacklist-items-list">
        {#each settings.blacklisted_apps.slice(0, expandBlacklist ? undefined : 2) as item (item)}
          <div class="summary-item flex items-center gap-3">
            <UiIcon name="layers" size={16} />
            <span class="min-w-0 flex-1 truncate" title={item}>{item}</span>
            <button type="button" class="btn btn-ghost btn-icon-sm" disabled={blacklistBusy}
              data-testid="remove-blacklist-{item}" title="从黑名单移出 {item}"
              aria-label="从黑名单移出 {item}" onclick={() => handleRemoveBlacklist(item)}>
              <UiIcon name="close" size={15} />
            </button>
          </div>
        {/each}
        {#if settings.blacklisted_apps.length > 2}
          <button type="button" class="btn btn-ghost w-full" aria-expanded={expandBlacklist}
            onclick={() => (expandBlacklist = !expandBlacklist)}>
            {expandBlacklist ? "收起其余应用" : "查看其余 " + (settings.blacklisted_apps.length - 2) + " 项"}
            <UiIcon name={expandBlacklist ? "chevron-up" : "chevron-down"} />
          </button>
        {/if}
      </div>
    {/if}
  </section>

  {#if managingBlacklist}
    <BlacklistDialog
      entries={settings.blacklisted_apps}
      {beginBlacklistEdit}
      onRemove={removeBlacklistEntry}
      onDismiss={() => (managingBlacklist = false)}
    />
  {/if}

  <!-- 卡片 4：实验性功能 -->
  <section class="card" data-testid="settings-experimental-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="font-semibold" style:color="var(--text-primary)">
          实验性功能
        </h3>
        <span class="chip chip-warning">实验性</span>
      </div>
    </div>

    {#if platform.bluetoothSink}
      <div
        class="flex items-center justify-between gap-3 border-t"
        style:border-color="var(--border-subtle)"
      >
        <div class="min-w-0">
          <div class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
            虚拟蓝牙音频接收（A2DP Sink）
          </div>
          <div class="mt-0.5 text-[length:var(--text-sm)] leading-relaxed" style:color="var(--text-secondary)">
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
      class="flex items-center justify-between gap-3 border-t"
      style:border-color="var(--border-subtle)"
    >
      <div class="min-w-0">
        <div class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
          设备管理与无线电量监测
        </div>
        <div class="mt-0.5 text-[length:var(--text-sm)] leading-relaxed" style:color="var(--text-secondary)">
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
  <section class="card" data-testid="settings-debug-log-card">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="font-semibold" style:color="var(--text-primary)">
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
      class="flex flex-wrap items-center justify-between gap-2 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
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
      class="flex flex-wrap items-center justify-between gap-2 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span
        class="min-w-0 flex-1 truncate text-[length:var(--text-sm)]"
        style:color="var(--text-secondary)"
        title={debugLogInfo?.log_dir ?? ""}
      >
        日志文件：{debugLogInfo?.file_count ?? 0} 个{debugLogInfo && debugLogInfo.total_bytes > 0 ? ` · ${formatBytes(debugLogInfo.total_bytes)}` : ""}
      </span>
      <div class="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          class="btn btn-secondary"
          disabled={logBusy || debugBusy}
          data-testid="btn-export-diag"
          onclick={onExportDiagReport}
        >
          导出诊断报告
        </button>
        <button
          type="button"
          class="btn btn-secondary"
          title={debugLogInfo?.log_dir ?? "打开日志文件夹"}
          data-testid="btn-open-log-dir"
          onclick={handleOpenLogDir}
        >
          打开日志目录
        </button>
        <button
          type="button"
          class="btn btn-secondary"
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
  <section class="card" data-testid="settings-about-card">
    <div class="flex items-center justify-between gap-2">
      <h3 class="font-semibold" style:color="var(--text-primary)">
        其他与关于
      </h3>
    </div>

    <div
      class="flex items-center justify-between gap-2 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
        首次使用引导
      </span>
      <button type="button" class="btn btn-secondary" onclick={handleResetOnboarding}>
        重新查看
      </button>
    </div>

    <div
      class="flex items-center justify-between gap-2 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
        应用路由记忆
      </span>
      {#if !confirmClearAll}
        <button
          type="button"
          class="btn btn-secondary"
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
      class="flex items-center justify-between gap-2 border-t"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
        当前版本
      </span>
      <span class="chip chip-neutral tnum" data-testid="settings-app-version">
        {appVersion ? `v${appVersion}` : "读取中"}
      </span>
    </div>
  </section>
</div>

<style>
  .general { font-size: var(--text-base); }
  section.card {
    padding-inline: clamp(14px, 2.3vw, 18px);
    box-shadow: none;
  }
  section > .flex {
    min-height: 50px;
    padding-block: 11px;
  }
  h3 {
    font-size: calc(var(--text-base) + 1px);
    line-height: var(--leading-heading);
  }
  .secondary { color: var(--text-secondary); font-size: var(--text-sm); }
  .btn { font-size: var(--text-sm); gap: 8px; }
  .summary-list {
    border-top: 1px solid var(--border-default);
    padding-block: 4px;
  }
  .summary-item { min-height: 40px; }
  .summary-item .btn { padding: 0; }
</style>
