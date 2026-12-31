<script lang="ts">
  /**
   * 多媒体控制主面板（工作区核心页）：搜索过滤、设备配方管理、列表/网格切换与会话控音。
   */
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import type { AppRow, PhysicalDevice } from "../lib/api";
  import { toast } from "../lib/toast";
  import { createVolumeUpdater, toggleSessionMute } from "../lib/utils/volume";
  import AppAudioItem from "./apps/AppAudioItem.svelte";
  import OutputPicker from "./apps/OutputPicker.svelte";
  import ProfilePopoverMenu from "./apps/ProfilePopoverMenu.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import HarmonicGlyph from "./icons/HarmonicGlyph.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    query: string;
    activeProfile: string | null;
    listPosition: { scrollTop: number; exe: string };
    apps: AppRow[];
    outputs: PhysicalDevice[];
    onAppPatched: (updated: AppRow | null) => void;
    viewMode: "list" | "grid";
    loading: boolean;
    onChangeViewMode: (mode: "list" | "grid") => void;
    onRefresh: () => void;
    onSelectApp: (exeName: string, bluetooth?: boolean) => void;
    onAppMutated: () => void;
    onBlacklistApp?: (exeName: string) => void;
  }

  let {
    query = $bindable(),
    activeProfile = $bindable(),
    listPosition,
    apps,
    outputs,
    onAppPatched,
    viewMode,
    loading,
    onChangeViewMode,
    onRefresh,
    onSelectApp,
    onAppMutated,
    onBlacklistApp,
  }: Props = $props();

  let panel: HTMLDivElement;
  let search: HTMLInputElement;
  let showRefreshSpin = $state(false);
  function listViewport() {
    return panel.querySelector<HTMLElement>('[data-testid="apps-list-view"], [data-testid="apps-grid-view"]');
  }

  // 延迟 280ms 显示刷新旋转，避免 <150ms 的本地 IPC 造成视觉闪烁
  $effect(() => {
    if (!loading) {
      showRefreshSpin = false;
      return;
    }
    const timer = window.setTimeout(() => {
      showRefreshSpin = true;
    }, 280);
    return () => window.clearTimeout(timer);
  });

  function openApp(exe: string, bluetooth?: boolean) {
    listPosition.scrollTop = listViewport()?.scrollTop ?? 0;
    listPosition.exe = exe;
    onSelectApp(exe, bluetooth);
  }

  onMount(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        search?.focus();
        search?.select();
      }
    };
    window.addEventListener("keydown", onKeyDown);

    if (listPosition.exe) {
      const viewport = listViewport();
      if (viewport) viewport.scrollTop = listPosition.scrollTop;
      const prefix = viewMode === "grid" ? "app-tile-" : "app-row-";
      const card = viewport?.querySelector<HTMLElement>(
        `[data-testid="${CSS.escape(prefix + listPosition.exe)}"]`,
      );
      (card ?? search).focus({ preventScroll: true });
      card?.scrollIntoView({ block: "nearest" });
      listPosition.exe = "";
    }

    return () => window.removeEventListener("keydown", onKeyDown);
  });
  let pickerExe = $state<string | null>(null);
  const pickerApp = $derived(pickerExe ? apps.find((a) => !a.is_bluetooth && a.exe_name === pickerExe) : null);
  $effect(() => {
    if (pickerExe && !pickerApp) {
      pickerExe = null;
      toast.warn("应用已离开列表，输出设备选择已关闭");
    }
  });

  const trimmedQuery = $derived(query.trim());

  const filteredApps = $derived.by(() => {
    const q = trimmedQuery.toLowerCase();
    if (!q) return apps;
    return apps.filter(
      (a) =>
        a.display_name.toLowerCase().includes(q) ||
        a.exe_name.toLowerCase().includes(q) ||
        a.active_labels.some((l) => l.toLowerCase().includes(q)) ||
        a.offline_labels.some((l) => l.toLowerCase().includes(q)),
    );
  });

  const sessionVolUpdater = createVolumeUpdater<number>(
    (hash, volume) => api.setSessionVolume(hash, volume),
    (error) => {
      toast.error(`应用音量调整失败：${String(error)}`);
      onAppMutated();
    },
    undefined,
    (hash, volume) => ({ hash, volume }),
  );

  $effect(() => () => sessionVolUpdater.dispose());

  function onSessionVolChange(app: AppRow, v: number) {
    if (!app.has_session || app.hash === 0) return;
    app.session_volume = v;
    sessionVolUpdater.scheduleThrottled(app.hash, v);
  }

  function onSessionVolCommit(app: AppRow, v: number) {
    if (!app.has_session || app.hash === 0) return;
    app.session_volume = v;
    sessionVolUpdater.commitNow(app.hash, v);
  }

  function onToggleMute(app: AppRow, e: MouseEvent) {
    e.stopPropagation();
    void toggleSessionMute(app, api.setSessionMute, (error) => {
      toast.error(`应用静音失败：${String(error)}`);
      onAppMutated();
    });
  }
</script>

<div bind:this={panel} class="flex h-full min-h-0 flex-col gap-3" data-testid="app-audio-panel">
  <!-- 顶部弹性工具栏：支持 640px 高缩放安全换行，防止右侧按钮被挤出视口 -->
  <div class="apps-toolbar flex min-h-[var(--ctrl-h-md)] shrink-0 flex-wrap items-center gap-2">
    <div class="apps-search-wrap min-w-[136px] flex-1">
      <div class="search-field">
        <span class="search-field-icon" aria-hidden="true">
          <UiIcon name="search" size={16} />
        </span>
        <input
          bind:this={search}
          bind:value={query}
          type="text"
          placeholder="搜索应用或设备"
          class="inpx inpx-search"
          class:apps-search-has-count={!query}
          aria-label="搜索音频应用"
          data-testid="apps-search-input"
        />
        {#if query}
          <button
            type="button"
            class="search-field-clear"
            aria-label="清空搜索"
            onclick={() => (query = "")}
          >
            <UiIcon name="close" size={11} />
          </button>
        {:else}
          <span class="apps-search-count tnum" aria-live="polite">
            共 {filteredApps.length} 个应用
          </span>
        {/if}
      </div>
    </div>

    <div class="ml-auto flex shrink-0 items-center gap-2">
      <ProfilePopoverMenu
        bind:activeProfile
        onApplied={(_, report) => {
          toast.ok(report);
          onRefresh();
        }}
      />

      <div class="seg-ctrl seg-ctrl-sub shrink-0" role="group" aria-label="视图切换" data-testid="apps-view-switch">
        <button
          type="button"
          class="seg-btn"
          class:seg-btn-active={viewMode === "list"}
          data-testid="view-mode-list"
          onclick={() => onChangeViewMode("list")}
          title="列表视图"
          aria-pressed={viewMode === "list"}
        >
          <UiIcon name="list" size={15} />
          <span>列表</span>
        </button>
        <button
          type="button"
          class="seg-btn"
          class:seg-btn-active={viewMode === "grid"}
          data-testid="view-mode-grid"
          onclick={() => onChangeViewMode("grid")}
          title="网格卡片视图"
          aria-pressed={viewMode === "grid"}
        >
          <UiIcon name="grid" size={15} />
          <span>网格</span>
        </button>
      </div>

      <button
        type="button"
        class="btn btn-ghost btn-icon-md shrink-0"
        disabled={loading}
        onclick={onRefresh}
        title="刷新正在播放的应用与设备"
        aria-label="刷新应用列表"
      >
        <UiIcon name="refresh" size={14} class={showRefreshSpin ? "animate-spin" : ""} />
      </button>
    </div>
  </div>

  {#if filteredApps.length === 0}
    <div class="flex flex-1 flex-col items-center justify-center p-6 text-center" data-testid="apps-empty-state">
      <HarmonicGlyph size={56} class="text-[var(--text-tertiary)]" />
      {#if trimmedQuery}
        <p class="mt-3 max-w-full break-all text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
          未找到包含 “{trimmedQuery}” 的应用或设备
        </p>
        <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          请尝试更换关键词，或清空搜索查看全部音频应用
        </p>
        <button
          type="button"
          class="btn btn-secondary mt-3"
          data-testid="apps-clear-search-btn"
          onclick={() => (query = "")}
        >
          <UiIcon name="close" size={12} />
          <span>清空搜索</span>
        </button>
      {:else}
        <p class="mt-3 text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
          暂无已检测到的音频应用
        </p>
        <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          应用发声、静音待机或在后台选定输出设备后将显示在此处
        </p>
        <button type="button" class="btn btn-secondary mt-3" onclick={onRefresh}>
          <UiIcon name="refresh" size={12} />
          <span>刷新列表</span>
        </button>
      {/if}
    </div>
  {:else if viewMode === "list"}
    <ScrollFadeArea contentClass="flex flex-col gap-2" testId="apps-list-view">
      {#each filteredApps as app (app.is_bluetooth ? "bluetooth:a2dp" : app.exe_name)}
        <AppAudioItem
          {app}
          viewMode="list"
          onPickOutputs={(exe) => (pickerExe = exe)}
          onSelectApp={openApp}
          {onSessionVolChange}
          {onSessionVolCommit}
          {onToggleMute}
          {onBlacklistApp}
        />
      {/each}
    </ScrollFadeArea>
  {:else}
    <ScrollFadeArea
      contentClass="apps-grid content-start"
      testId="apps-grid-view"
    >
      {#each filteredApps as app (app.is_bluetooth ? "bluetooth:a2dp" : app.exe_name)}
        <AppAudioItem
          {app}
          viewMode="grid"
          onPickOutputs={(exe) => (pickerExe = exe)}
          onSelectApp={openApp}
          {onSessionVolChange}
          {onSessionVolCommit}
          {onToggleMute}
          {onBlacklistApp}
        />
      {/each}
    </ScrollFadeArea>
  {/if}
  {#if pickerApp}
    <OutputPicker
      app={pickerApp}
      {outputs}
      {onAppPatched}
      onClose={() => (pickerExe = null)}
    />
  {/if}
</div>

<style>
  .apps-search-wrap {
    container-type: inline-size;
  }

  .apps-toolbar .inpx-search,
  .apps-toolbar .seg-ctrl {
    background: var(--surface-card);
    border-color: var(--border-card);
    font-size: var(--text-sm);
  }

  .apps-toolbar .seg-btn {
    min-width: 66px;
    padding-inline: 8px;
    font-size: var(--text-sm);
  }

  .apps-toolbar .seg-btn.seg-btn-active {
    background: var(--surface-control);
    border-color: var(--border-default);
    color: var(--color-accent-text);
  }

  @media (max-width: 740px) {
    .apps-toolbar .seg-btn {
      min-width: 62px;
      padding-inline: 6px;
    }
  }

  .apps-search-has-count {
    padding-right: 84px;
  }
  @container (max-width: 320px) {
    .apps-search-count { display: none; }
    .apps-search-has-count { padding-right: 10px; }
  }

  .apps-search-count {
    position: absolute;
    right: 10px;
    top: 50%;
    transform: translateY(-50%);
    pointer-events: none;
    font-size: var(--text-sm);
    color: var(--text-secondary);
    white-space: nowrap;
  }

  /* 浅色模式工具栏控件统一使用令牌边框并提高与窗口底色的边界清晰度 */
  :global(:root[data-theme="light"]) .apps-toolbar :global(.btn-secondary) {
    box-shadow: none;
    border-color: var(--border-default);
  }
  :global(:root[data-theme="light"]) .apps-toolbar :global(.btn-secondary:hover:not(:disabled)) {
    border-color: var(--border-strong);
  }
  :global(:root[data-theme="light"]) .apps-toolbar :global(.inpx-search) {
    background: var(--surface-card);
    box-shadow: none;
    border-color: var(--border-default);
  }
  :global(:root[data-theme="light"]) .apps-toolbar :global(.seg-ctrl) {
    border-color: var(--border-default);
  }

  /* 按实际可用宽度分列，扣除滚动条后仍为名称、输出入口和音量条保留空间。 */
  :global(.apps-grid) {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 234px), 1fr));
    gap: var(--space-4);
  }
  @media (min-width: 1100px) {
    :global(.apps-grid) {
      grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    }
  }
</style>
