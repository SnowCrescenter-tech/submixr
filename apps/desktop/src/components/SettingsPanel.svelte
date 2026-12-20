<script lang="ts">
  import { platform } from "../lib/platform";
  /**
   * 全局设置中心壳容器：管理二级分类导航、状态通知栏并分派子视图。
   */
  import { api } from "../lib/api";
  import type {
    AppSettings,
    DebugLogInfo,
    DriverHealth,
    HotkeyStatus,
    MatrixStatus,
    StartupStatus,
    VirtualAudioStatus,
  } from "../lib/api";
  import { toast } from "../lib/toast";
  import { basenameOfPath } from "../lib/utils/format";
  import DspPanel from "./DspPanel.svelte";
  import AlertBanner, { type BannerKind } from "./common/AlertBanner.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import SettingsAppearanceTab from "./settings/SettingsAppearanceTab.svelte";
  import SettingsEngineTab from "./settings/SettingsEngineTab.svelte";
  import SettingsGeneralTab from "./settings/SettingsGeneralTab.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  export type SettingsSection = "general" | "denoise" | "engine" | "appearance";

  interface Props {
    onBlacklistApp: (exeName: string) => Promise<boolean>;
    initialSection?: SettingsSection;
    settings: AppSettings;
    matrixStatus: MatrixStatus | null;
    virtualStatus: VirtualAudioStatus | null;
    onSettingsUpdated: (s: AppSettings) => void;
    onRefreshEngine: () => void;
  }

  let {
    onBlacklistApp,
    initialSection = "general",
    settings,
    matrixStatus,
    virtualStatus,
    onSettingsUpdated,
    onRefreshEngine,
  }: Props = $props();

  let section = $state<SettingsSection>("general");
  let startupStatus = $state<StartupStatus | null>(null);
  let hotkeyStatus = $state<HotkeyStatus | null>(null);
  let debugLogInfo = $state<DebugLogInfo | null>(null);
  let driverHealth = $state<DriverHealth | null>(null);
  let debugBusy = $state(false);
  let statusNotice = $state<{ kind: BannerKind; text: string } | null>(null);

  const TABS: Array<{
    id: SettingsSection;
    label: string;
    icon: "sliders-h" | "sparkles" | "cpu" | "sun";
  }> = [
    { id: "general", label: "常规", icon: "sliders-h" },
    { id: "denoise", label: "降噪与均衡器", icon: "sparkles" },
    { id: "engine", label: "性能与通道", icon: "cpu" },
    { id: "appearance", label: "外观", icon: "sun" },
  ];

  $effect(() => {
    section = initialSection;
    clearNotice();
  });

  $effect(() => {
    void loadSystemStates();
  });

  function clearNotice() {
    statusNotice = null;
  }

  function showNotice(kind: BannerKind, text: string) {
    clearNotice();
    // 瞬态成功与常规信息走全局悬浮 Toast（零布局抖动），仅告警与错误留在文档流横幅
    if (kind === "ok") {
      toast.ok(text);
      return;
    }
    if (kind === "info") {
      toast.info(text);
      return;
    }
    statusNotice = { kind, text };
  }

  function selectSection(next: SettingsSection) {
    section = next;
    clearNotice();
  }

  async function loadSystemStates() {
    try {
      const [st, hk, dbg, drv] = await Promise.all([
        api.getStartupStatus().catch(() => null),
        api.getHotkeyStatus().catch(() => null),
        api.getDebugLogInfo().catch(() => null),
        platform.driverTools ? api.getDriverHealth().catch(() => null) : null,
      ]);
      if (st) startupStatus = st;
      if (hk) hotkeyStatus = hk;
      if (dbg) debugLogInfo = dbg;
      if (drv) driverHealth = drv;
    } catch {
      /* ignore */
    }
  }

  async function handleExportDiagReport() {
    if (debugBusy) return;
    debugBusy = true;
    try {
      const path = await api.exportDiagnosticReport();
      showNotice("ok", `已导出诊断报告：${basenameOfPath(path)}`);
    } catch (e) {
      showNotice("danger", String(e));
    } finally {
      debugBusy = false;
    }
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="settings-panel">
  <!-- 设置二级导航（极简下划线标签，避免与顶栏主胶囊导航叠层竞争） -->
  <div class="sub-tabs shrink-0" role="tablist" aria-label="设置分类">
    {#each TABS as tab (tab.id)}
      <button
        type="button"
        role="tab"
        aria-selected={section === tab.id}
        class="sub-tab"
        class:sub-tab-active={section === tab.id}
        data-testid="settings-tab-{tab.id}"
        onclick={() => selectSection(tab.id)}
      >
        <UiIcon name={tab.icon} size={13} />
        <span>{tab.label}</span>
      </button>
    {/each}
  </div>

  {#if statusNotice}
    <AlertBanner
      kind={statusNotice.kind}
      text={statusNotice.text}
      extraClass="shrink-0"
      testId="settings-status-notice"
      onDismiss={clearNotice}
    />
  {/if}

  <!-- 各分类独立挂载滚动容器，避免继承上一页的滚动位置和边缘渐隐。 -->
  {#key section}
    <ScrollFadeArea>
      {#if section === "general"}
        <SettingsGeneralTab
          {onBlacklistApp}
          {settings}
          {startupStatus}
          {hotkeyStatus}
          {debugLogInfo}
          {debugBusy}
          {onSettingsUpdated}
          onStartupUpdated={(next) => (startupStatus = next)}
          onHotkeyUpdated={(next) => (hotkeyStatus = next)}
          onDebugLogUpdated={(info) => (debugLogInfo = info)}
          onReloadSystemStates={loadSystemStates}
          {onRefreshEngine}
          onExportDiagReport={handleExportDiagReport}
          onNotify={showNotice}
          onClearNotice={clearNotice}
        />
      {:else if section === "denoise"}
        <DspPanel open={true} />
      {:else if section === "engine"}
        <SettingsEngineTab
          {settings}
          {matrixStatus}
          {virtualStatus}
          {driverHealth}
          {debugBusy}
          {onSettingsUpdated}
          onDriverHealthUpdated={(next) => (driverHealth = next)}
          {onRefreshEngine}
          onExportDiagReport={handleExportDiagReport}
          onNotify={showNotice}
          onClearNotice={clearNotice}
        />
      {:else}
        <SettingsAppearanceTab />
      {/if}
    </ScrollFadeArea>
  {/key}
</div>
