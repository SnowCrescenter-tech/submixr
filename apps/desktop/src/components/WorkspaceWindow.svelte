<script lang="ts">
  import { platform } from "../lib/platform";
  /**
   * 独立主工作区窗口（780×560 可调节，绝不从托盘浮窗右侧强行展开溢出）。
   *
   * 承载两枚顶层视图：
   * - 多媒体控制（默认核心页：列表胶囊 / 网格卡片 / 设备配方 -> 点击进入每应用详细多设备与独立音量页）
   * - 设置（AI 降噪模型与 VAD 门控参数 / 10 段均衡器 / 延迟缓冲与虚拟通道上限 / 外观品牌图标）
   */
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import type {
    AppRow,
    AppSettings,
    BluetoothSinkStatus,
    MatrixStatus,
    PhysicalDevice,
    VirtualAudioStatus,
  } from "../lib/api";
  import { createWorkspaceRefresh } from "../lib/controllers/workspaceRefresh";
  import { gatedInterval } from "../lib/ticker";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import { toast } from "../lib/toast";
  import {
    subscribeTheme,
    toggleTheme,
    subscribeBrandIcon,
    type ResolvedTheme,
    type BrandIconVariant,
  } from "../lib/theme";
  import AppAudioPanel from "./AppAudioPanel.svelte";
  import HideAppDialog from "./apps/HideAppDialog.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import AppDetailView from "./AppDetailView.svelte";
  import AudioDevicesPanel from "./AudioDevicesPanel.svelte";
  import BluetoothSinkPanel from "./BluetoothSinkPanel.svelte";
  import SettingsPanel from "./SettingsPanel.svelte";
  import type { SettingsSection } from "./SettingsPanel.svelte";
  import BrandMark from "./icons/BrandMark.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  type WorkspaceTab = "apps" | "devices" | "bluetooth" | "settings";

  interface Props {
    initialTab: WorkspaceTab;
    activeTab: WorkspaceTab;
    requestedSection?: SettingsSection | null;
    requestedExe?: string | null;
    routeNonce?: number;
  }

  let {
    initialTab,
    activeTab = $bindable(initialTab),
    requestedSection = null,
    requestedExe = null,
    routeNonce = 0,
  }: Props = $props();

  let apps = $state<AppRow[]>([]);
  let outputs = $state<PhysicalDevice[]>([]);
  let btStatus = $state<BluetoothSinkStatus | null>(null);
  let appSettings = $state<AppSettings>({
    onboarding_completed: true,
    apps_view_mode: "list",
    virtual_cable_count: 4,
    buffer_profile: "balanced",
    denoise_enabled: false,
    denoise_mix: 100,
    denoise_vad_threshold: 0,
    denoise_max_attenuation_db: 24,
    eq_enabled: false,
    preamp_db: 0,
    band_gains: new Array(10).fill(0),
    startup_delay_secs: 0,
    hotkey_mic_mute: "",
    hotkey_out_mute: "",
    glass_opacity: 0.78,
    debug_logging: false,
    debug_log_level: "info",
    blacklisted_apps: [],
    experimental_bt_sink: false,
    experimental_audio_devices: false,
    bt_sink_enabled: false,
    bt_sink_auto_discover: true,
    bt_sink_auto_reconnect: true,
    bt_sink_last_device_id: "",
    bt_sink_cod_preset: "default",
  });
  let matrixStatus = $state<MatrixStatus | null>(null);
  let virtualStatus = $state<VirtualAudioStatus | null>(null);
  let loading = $state(false);
  let settingsLoaded = $state(false);
  let selectedExe = $state<string | null>(null);
  let settingsSection = $state<SettingsSection>("general");
  let settingsSectionNonce = $state(0);
  let viewModeSeq = 0;

  let theme = $state<ResolvedTheme>("dark");
  let brandIcon = $state<BrandIconVariant>("dark");

  let lastAppliedRouteNonce = -1;
  $effect(() => {
    const nonce = routeNonce;
    if (nonce === lastAppliedRouteNonce) return;
    lastAppliedRouteNonce = nonce;
    if (requestedSection) {
      settingsSection = requestedSection;
      settingsSectionNonce = nonce + 1;
    }
    if (requestedExe) {
      selectedExe = requestedExe;
    }
  });

  $effect(() => {
    return subscribeTheme((t) => {
      theme = t;
    });
  });

  $effect(() => {
    return subscribeBrandIcon((v) => {
      brandIcon = v;
    });
  });

  const selectedApp = $derived(
    selectedExe
      ? apps.find((a) => !a.is_bluetooth && a.exe_name.toLowerCase() === selectedExe!.toLowerCase()) ??
          null
      : null,
  );

  // 实验性开关关闭时，若当前停留在对应实验页签，自动切回多媒体控制页（等待设置完成加载后判断，避免冷启动误跳）
  $effect(() => {
    if (!settingsLoaded) return;
    if (
      ((!platform.bluetoothSink || !appSettings.experimental_bt_sink) && activeTab === "bluetooth") ||
      (!appSettings.experimental_audio_devices && activeTab === "devices")
    ) {
      activeTab = "apps";
    }
  });

  function handleAppPatched(updated: AppRow | null) {
    refresh.invalidate("apps");
    if (!updated) {
      void refreshData(false, false);
      return;
    }
    const idx = apps.findIndex(
      (a) => !a.is_bluetooth && a.exe_name.toLowerCase() === updated.exe_name.toLowerCase(),
    );
    if (idx >= 0) {
      apps = apps.map((a, i) => (i === idx ? updated : a));
    } else {
      apps = [...apps, updated];
    }
  }

  let hideDialog: HideAppDialog;
  let hiding = false;

  async function handleBlacklistApp(exeName: string): Promise<boolean> {
    if (hiding) return false;
    hiding = true;
    const lower = exeName.toLowerCase();
    const target = apps.find((a) => a.exe_name.toLowerCase() === lower);
    const label = target?.display_name || exeName.replace(/\.exe$/i, "");
    try {
      let result = await api.addBlacklistedApp(exeName);
      if (!result) {
        if (!(await hideDialog.confirmHide(label))) return false;
        result = await api.addBlacklistedApp(exeName, true);
        if (!result) throw new Error("应用配置已变化，请重新确认");
      }
      const { settings, undo_id } = result;
      patchSettings(settings);
      if (selectedExe?.toLowerCase() === lower) selectedExe = null;
      apps = apps.filter((a) => a.exe_name.toLowerCase() !== lower);
      void refreshData(false, false);
      toast.ok(`已隐藏「${label}」`, {
        action: {
          label: "撤销",
          onClick: async () => {
            try {
              patchSettings(await api.removeBlacklistedApp(exeName, undo_id));
              await refreshData(false);
              toast.info(`已撤销对「${label}」的隐藏`);
            } catch (error) {
              toast.error(`撤销失败：${String(error)}`);
            }
          },
        },
      });
      return true;
    } catch (error) {
      toast.error(`隐藏失败：${String(error)}`);
      return false;
    } finally {
      hiding = false;
    }
  }

  let appsLoaded = $state(false);
  let failedSources = $state<string[]>([]);
  let query = $state("");
  let activeProfile = $state<string | null>(null);
  const listPosition = { scrollTop: 0, exe: "" };

  const refresh = createWorkspaceRefresh(
    (snapshot, failures) => {
      if (snapshot.apps) {
        apps = snapshot.apps;
        appsLoaded = true;
        if (selectedExe && !selectedApp) selectedExe = null;
      }
      if (snapshot.outputs) outputs = snapshot.outputs;
      if (snapshot.settings) {
        appSettings = snapshot.settings;
        settingsLoaded = true;
      }
      if (snapshot.matrix) matrixStatus = snapshot.matrix;
      if (snapshot.virtual) virtualStatus = snapshot.virtual;
      if (snapshot.bluetooth) btStatus = snapshot.bluetooth;
      failedSources = failures.filter((name) => name !== "蓝牙状态" || appSettings.experimental_bt_sink);
    },
    (busy) => (loading = busy),
    () => apps,
  );
  const refreshData = refresh.refresh;

  function patchSettings(next: AppSettings) {
    refresh.invalidate("settings");
    appSettings = next;
  }

  onMount(() => {
    // 浏览器截图或自动化场景允许直接通过查询参数直达某应用详情或设置子区
    if (typeof window !== "undefined") {
      const p = new URLSearchParams(window.location.search);
      const viewModeParam = p.get("appsView");
      const detailParam = p.get("detail");
      const secParam = p.get("section");
      if (
        secParam === "general" ||
        secParam === "engine" ||
        secParam === "appearance" ||
        secParam === "denoise"
      ) {
        settingsSection = secParam;
      }
      if (viewModeParam === "grid" || viewModeParam === "list") {
        void api.setAppsViewMode(viewModeParam);
      }
      if (detailParam) {
        selectedExe = detailParam;
      }
    }

    const onWindowKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || !e.ctrlKey || e.metaKey) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) {
        return;
      }
      const tabs: WorkspaceTab[] = ["apps"];
      if (appSettings.experimental_audio_devices) tabs.push("devices");
      if (platform.bluetoothSink && appSettings.experimental_bt_sink) tabs.push("bluetooth");
      tabs.push("settings");
      const digit = Number.parseInt(e.key, 10);
      if (digit >= 1 && digit <= tabs.length) {
        e.preventDefault();
        handleTabSwitch(tabs[digit - 1]);
      }
    };
    window.addEventListener("keydown", onWindowKeyDown);
    const stopRefresh = refresh.mount();
    return () => {
      window.removeEventListener("keydown", onWindowKeyDown);
      stopRefresh();
    };
  });

  // 20Hz 电平采样（多媒体控制、设备管理与蓝牙接收页启用，设置页与拖动时零高频 IPC 负担）
  $effect(() => {
    if (activeTab !== "apps" && activeTab !== "devices" && activeTab !== "bluetooth") return;
    return gatedInterval(async () => {
      try {
        ingestMeterFrame(await api.pollMeter());
      } catch {
        /* ignore */
      }
    }, POLL_MS);
  });

  async function handleChangeViewMode(mode: "list" | "grid") {
    const prev = appSettings.apps_view_mode;
    if (prev === mode) return;
    const seq = ++viewModeSeq;
    appSettings = { ...appSettings, apps_view_mode: mode };
    try {
      const next = await api.setAppsViewMode(mode);
      if (seq === viewModeSeq) {
        patchSettings(next);
      }
    } catch (e) {
      if (seq === viewModeSeq) {
        appSettings = { ...appSettings, apps_view_mode: prev };
        toast.error(`切换视图失败：${String(e)}`);
      }
    }
  }

  function handleTabSwitch(tab: WorkspaceTab) {
    if (tab === "bluetooth" && (!platform.bluetoothSink || !appSettings.experimental_bt_sink)) {
      return;
    }
    if (tab === "devices" && !appSettings.experimental_audio_devices) {
      return;
    }
    activeTab = tab;
    if (tab === "apps") {
      void refreshData(false);
    } else if (tab === "bluetooth") {
      void refresh.request("outputs", "apps", "bluetooth");
    }
  }
</script>

<div class="flex h-full w-full flex-col overflow-hidden select-none" data-testid="workspace-window">
  <!-- 可拖拽无边框顶栏（三栏对称，窄窗自动收紧导航避免挤出右侧窗口控制键） -->
  <header
    data-control-side={platform.controls}
    class="ws-header grid shrink-0 grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 border-b px-3.5 py-2.5"
    style:border-color="var(--border-subtle)"
    data-tauri-drag-region
  >
    <div class="flex min-w-0 items-center gap-2 justify-self-start" data-tauri-drag-region>
      <BrandMark variant={brandIcon} size={20} />
      <span class="ws-brand-name truncate text-[length:var(--text-base)] font-semibold tracking-tight" style:color="var(--text-primary)">
        Submixr
      </span>
    </div>

    <!-- 主导航分段：居中放置 + 宽裕左右留白呼吸感 + 中性提亮激活态 -->
    <nav class="seg-ctrl seg-ctrl-nav justify-self-center" aria-label="主工作区导航" data-testid="ws-top-nav">
      <button
        type="button"
        class="seg-btn seg-btn-nav"
        class:seg-btn-active={activeTab === "apps"}
        aria-current={activeTab === "apps" ? "page" : undefined}
        data-testid="ws-nav-apps"
        onclick={() => handleTabSwitch("apps")}
      >
        <UiIcon name="sliders" size={13} />
        <span>多媒体控制</span>
      </button>
      {#if appSettings.experimental_audio_devices}
        <button
          type="button"
          class="seg-btn seg-btn-nav"
          class:seg-btn-active={activeTab === "devices"}
          aria-current={activeTab === "devices" ? "page" : undefined}
          data-testid="ws-nav-devices"
          onclick={() => handleTabSwitch("devices")}
        >
          <UiIcon name="speaker-wave" size={13} />
          <span>设备管理</span>
        </button>
      {/if}
      {#if platform.bluetoothSink && appSettings.experimental_bt_sink}
        <button
          type="button"
          class="seg-btn seg-btn-nav relative"
          class:seg-btn-active={activeTab === "bluetooth"}
          aria-current={activeTab === "bluetooth" ? "page" : undefined}
          data-testid="ws-nav-bluetooth"
          onclick={() => handleTabSwitch("bluetooth")}
        >
          <UiIcon name="bluetooth" size={13} />
          <span>蓝牙接收</span>
          {#if btStatus?.overall_state === "streaming"}
            <span
              class="bt-nav-dot bt-nav-dot-streaming"
              title="蓝牙音频已连接"
              aria-hidden="true"
            ></span>
          {:else if btStatus?.active}
            <span
              class="bt-nav-dot bt-nav-dot-active"
              title="蓝牙接收已开启"
              aria-hidden="true"
            ></span>
          {/if}
        </button>
      {/if}
      <button
        type="button"
        class="seg-btn seg-btn-nav"
        class:seg-btn-active={activeTab === "settings"}
        aria-current={activeTab === "settings" ? "page" : undefined}
        data-testid="ws-nav-settings"
        onclick={() => handleTabSwitch("settings")}
      >
        <UiIcon name="settings" size={13} />
        <span>设置</span>
      </button>
    </nav>

    <div class="flex shrink-0 items-center gap-1 justify-self-end">
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        data-testid="ws-theme-toggle"
        onclick={toggleTheme}
        title={theme === "dark" ? "切换到浅色主题" : "切换到深色主题"}
        aria-label={theme === "dark" ? "切换到浅色主题" : "切换到深色主题"}
      >
        <UiIcon name={theme === "dark" ? "sun" : "moon"} size={14} />
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        onclick={() => api.minimizeWorkspace()}
        title="最小化窗口"
        aria-label="最小化窗口"
      >
        <UiIcon name="minimize" size={13} />
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        onclick={() => api.closeWorkspace()}
        title={`隐藏到${platform.panel}`}
        aria-label={`关闭窗口并保持${platform.panel}常驻`}
      >
        <UiIcon name="close" size={13} />
      </button>
    </div>
  </header>

  <!-- 主工作区内容 -->
  <HideAppDialog bind:this={hideDialog} />
  {#if failedSources.length}
    <AlertBanner
      kind="warn"
      role="alert"
      testId="workspace-load-error"
      extraClass="mx-4 mt-3 shrink-0"
      text={`${failedSources.join("、")}读取失败，请重试`}
    >
      {#snippet actions()}
        <button type="button" class="btn btn-secondary btn-sm" disabled={loading} onclick={() => void refreshData(true)}>重试</button>
      {/snippet}
    </AlertBanner>
  {/if}
  <main class="min-h-0 flex-1 overflow-hidden p-4">
    {#if activeTab === "apps"}
      {#if !appsLoaded || (apps.length === 0 && failedSources.includes("应用列表"))}
        {#if loading || !failedSources.length}
          <div
            class="flex h-full flex-col gap-2.5"
            role="status"
            aria-label="正在读取音频应用"
            data-testid="apps-load-state"
          >
            <div class="ws-skeleton-bar"></div>
            {#each [0, 1, 2] as idx (idx)}
              <div class="ws-skeleton-row card">
                <div class="ws-skeleton-avatar"></div>
                <div class="flex min-w-0 flex-1 flex-col gap-1.5">
                  <div class="ws-skeleton-line w-32"></div>
                  <div class="ws-skeleton-line w-48 opacity-65"></div>
                </div>
                <div class="ws-skeleton-slider"></div>
              </div>
            {/each}
          </div>
        {:else}
          <div
            class="flex h-full flex-col items-center justify-center gap-3 text-center"
            role="status"
            data-testid="apps-load-state"
          >
            <p class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-secondary)">
              暂时无法读取音频应用列表
            </p>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={loading}
              onclick={() => void refreshData(true)}
            >
              重新加载
            </button>
          </div>
        {/if}
      {:else if selectedApp}
        <AppDetailView
          app={selectedApp}
          {outputs}
          {matrixStatus}
          {virtualStatus}
          onBack={() => (selectedExe = null)}
          onGoEngineSettings={() => {
            settingsSection = "engine";
            settingsSectionNonce += 1;
            activeTab = "settings";
          }}
          onVirtualUpdated={(nextVirt) => {
            virtualStatus = nextVirt;
            void refreshData(true);
          }}
          onAppPatched={handleAppPatched}
          onBlacklistApp={handleBlacklistApp}
          onChanged={() => refreshData(false, false)}
        />
      {:else}
        <AppAudioPanel
          {apps}
          {outputs}
          onAppPatched={handleAppPatched}
          bind:query
          bind:activeProfile
          {listPosition}
          viewMode={appSettings.apps_view_mode}
          {loading}
          onChangeViewMode={handleChangeViewMode}
          onRefresh={() => void refreshData(true)}
          onSelectApp={(exe, bluetooth) => {
            if (bluetooth) handleTabSwitch("bluetooth");
            else selectedExe = exe;
          }}
          onAppMutated={() => void refresh.request("apps")}
          onBlacklistApp={handleBlacklistApp}
        />
      {/if}
    {:else if activeTab === "devices" && appSettings.experimental_audio_devices}
      <AudioDevicesPanel
        onDevicesChanged={() => {
          void refreshData(false);
        }}
      />
    {:else if activeTab === "bluetooth" && platform.bluetoothSink && appSettings.experimental_bt_sink}
      <BluetoothSinkPanel
        {btStatus}
        sourceApp={apps.find((a) => a.is_bluetooth) ?? null}
        onSourceRefresh={() => void refreshData(false, false)}
        settings={appSettings}
        {outputs}
        onBtStatusUpdated={(next) => (btStatus = next)}
        onSettingsUpdated={patchSettings}
        onRefreshOutputs={() => refresh.request("outputs")}
      />
    {:else if activeTab === "settings"}
      <SettingsPanel
        onBlacklistApp={handleBlacklistApp}
        initialSection={settingsSection}
        sectionNonce={settingsSectionNonce}
        settings={appSettings}
        {matrixStatus}
        {virtualStatus}
        onSettingsUpdated={patchSettings}
        onRefreshEngine={() => void refreshData(true)}
      />
    {/if}
  </main>
</div>

<style>
  .ws-header[data-control-side="left"] > :first-child {
    grid-area: 1 / 3;
    justify-self: end;
  }

  .ws-header[data-control-side="left"] > :last-child {
    grid-area: 1 / 1;
    justify-self: start;
    flex-direction: row-reverse;
  }

  /* 蓝牙接收 Tab 右上角状态指示点（常驻语义绿，浅色激活白底仍保持清晰辨识） */
  .bt-nav-dot {
    position: absolute;
    top: 4px;
    right: 5px;
    width: 6px;
    height: 6px;
    border-radius: var(--radius-pill);
    pointer-events: none;
  }

  .bt-nav-dot-streaming {
    background: var(--color-success);
  }

  .bt-nav-dot-active {
    background: var(--color-accent);
  }

  @media (max-width: 720px) {
    .bt-nav-dot {
      top: 3px;
      right: 3px;
    }
  }

  .ws-skeleton-bar {
    height: var(--ctrl-h-md);
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }
  .ws-skeleton-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
  }
  .ws-skeleton-avatar {
    width: 32px;
    height: 32px;
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
    flex-shrink: 0;
  }
  .ws-skeleton-line {
    height: 10px;
    border-radius: var(--radius-pill);
    background: var(--surface-inset);
  }
  .ws-skeleton-slider {
    width: 140px;
    height: 8px;
    border-radius: var(--radius-pill);
    background: var(--surface-inset);
    flex-shrink: 0;
  }
</style>
