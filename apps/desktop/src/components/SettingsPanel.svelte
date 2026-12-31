<script lang="ts">
  import type { BeginBlacklistEdit } from "./settings/BlacklistDialog.svelte";
  import { platform } from "../lib/platform";
  /**
   * 全局设置中心壳容器：管理二级分类导航、状态通知栏并分派子视图。
   */
  import { underline } from "../lib/underline";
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
    beginBlacklistEdit: BeginBlacklistEdit;
    initialSection?: SettingsSection;
    sectionNonce?: number;
    settings: AppSettings;
    matrixStatus: MatrixStatus | null;
    virtualStatus: VirtualAudioStatus | null;
    onSettingsUpdated: (s: AppSettings) => void;
    onRefreshEngine: () => void;
  }

  let {
    beginBlacklistEdit,
    initialSection = "general",
    sectionNonce = 0,
    settings,
    matrixStatus,
    virtualStatus,
    onSettingsUpdated,
    onRefreshEngine,
  }: Props = $props();

  const tabIdPrefix = $props.id();
  let tabButtons: Array<HTMLButtonElement | undefined> = $state([]);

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
    icon: "sliders-h" | "sparkles" | "cpu" | "palette";
  }> = [
    { id: "general", label: "常规", icon: "sliders-h" },
    { id: "denoise", label: "降噪与均衡器", icon: "sparkles" },
    { id: "engine", label: "性能与通道", icon: "cpu" },
    { id: "appearance", label: "外观", icon: "palette" },
  ];

  let lastSectionNonce = -1;
  $effect(() => {
    const nonce = sectionNonce;
    if (nonce === lastSectionNonce) return;
    lastSectionNonce = nonce;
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

  function handleTabKeyDown(e: KeyboardEvent, index: number) {
    let nextIndex = -1;
    if (e.key === "ArrowRight") nextIndex = (index + 1) % TABS.length;
    else if (e.key === "ArrowLeft") nextIndex = (index - 1 + TABS.length) % TABS.length;
    else if (e.key === "Home") nextIndex = 0;
    else if (e.key === "End") nextIndex = TABS.length - 1;
    else return;
    e.preventDefault();
    selectSection(TABS[nextIndex].id);
    tabButtons[nextIndex]?.focus();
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
  <!-- 设置二级导航（WAI-ARIA Tablist + 方向键循环切换） -->
  <div class="tab-strip settings-tabs shrink-0" use:underline={section} role="tablist" aria-label="设置分类">
    {#each TABS as tab, idx (tab.id)}
      <button
        bind:this={tabButtons[idx]}
        type="button"
        id="{tabIdPrefix}-tab-{tab.id}"
        role="tab"
        aria-selected={section === tab.id}
        aria-controls="{tabIdPrefix}-panel-{tab.id}"
        tabindex={section === tab.id ? 0 : -1}
        data-testid="settings-tab-{tab.id}"
        onclick={() => selectSection(tab.id)}
        onkeydown={(e) => handleTabKeyDown(e, idx)}
      >
        <UiIcon name={tab.icon} size={15} />
        <span>{tab.label}</span>
      </button>
    {/each}
    <span class="tab-ink" aria-hidden="true"></span>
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

  {#key section}
    <div
      id="{tabIdPrefix}-panel-{section}"
      role="tabpanel"
      aria-labelledby="{tabIdPrefix}-tab-{section}"
      class="flex min-h-0 flex-1 flex-col"
    >
      <ScrollFadeArea contentClass="settings-content">
        {#if section === "general"}
          <SettingsGeneralTab
            {beginBlacklistEdit}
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
    </div>
  {/key}
</div>

<style>
  .settings-tabs {
    height: 40px;
    margin-top: -8px;
    justify-content: center;
    border-bottom: 1px solid var(--border-card);
    --tab-active-size: 15px;
  }

  .settings-tabs button {
    width: 100px;
  }

  .settings-tabs button:nth-child(2) {
    width: 156px;
  }

  .settings-tabs button:nth-child(3) {
    width: 140px;
  }

  [role="tabpanel"] :global(.settings-content) {
    padding-bottom: 0;
  }
</style>
