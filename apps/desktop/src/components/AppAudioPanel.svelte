<script lang="ts">
  /**
   * 多媒体控制主面板（工作区核心页）：搜索过滤、设备配方管理、列表/网格切换与会话控音。
   */
  import { api } from "../lib/api";
  import type { AppRow } from "../lib/api";
  import { createKeyedUpdater } from "../lib/utils/debounce";
  import AppAudioItem from "./apps/AppAudioItem.svelte";
  import ProfilePopoverMenu from "./apps/ProfilePopoverMenu.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import HarmonicGlyph from "./icons/HarmonicGlyph.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    apps: AppRow[];
    viewMode: "list" | "grid";
    loading: boolean;
    onChangeViewMode: (mode: "list" | "grid") => void;
    onRefresh: () => void;
    onSelectApp: (exeName: string) => void;
    onAppMutated: () => void;
    onBlacklistApp?: (exeName: string) => void;
  }

  let {
    apps,
    viewMode,
    loading,
    onChangeViewMode,
    onRefresh,
    onSelectApp,
    onAppMutated,
    onBlacklistApp,
  }: Props = $props();

  let query = $state("");
  let activeProfile = $state<string | null>(null);
  let profileNotice = $state<string | null>(null);
  let profileError = $state<string | null>(null);

  const filteredApps = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return apps;
    return apps.filter(
      (a) =>
        a.display_name.toLowerCase().includes(q) ||
        a.exe_name.toLowerCase().includes(q) ||
        a.active_labels.some((l) => l.toLowerCase().includes(q)),
    );
  });

  const sessionVolUpdater = createKeyedUpdater<number, number>(60, (hash, vol) => {
    void api.setSessionVolume(hash, vol);
  });

  $effect(() => {
    return () => {
      sessionVolUpdater.cancelAll();
    };
  });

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
    if (!app.has_session || app.hash === 0) return;
    const next = !app.session_muted;
    app.session_muted = next;
    void api.setSessionMute(app.hash, next).then(() => onAppMutated());
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="app-audio-panel">
  <!-- 顶部弹性工具栏：全员严格 32px 等高对齐，窄窗自动缩放搜索框防吃字 -->
  <div class="flex min-h-[var(--ctrl-h-md)] shrink-0 items-center gap-2">
    <div class="min-w-[136px] flex-1">
      <div class="search-field">
        <span class="search-field-icon" aria-hidden="true">
          <UiIcon name="search" size={13} />
        </span>
        <input
          bind:value={query}
          type="text"
          placeholder="搜索应用或设备..."
          class="inpx inpx-search"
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
        {/if}
      </div>
    </div>

    <span
      class="tnum hidden shrink-0 text-[length:var(--text-xs)] sm:inline"
      style:color="var(--text-tertiary)"
    >
      共 {filteredApps.length} 个应用
    </span>
    <span
      class="tnum inline shrink-0 text-[length:var(--text-xs)] sm:hidden"
      style:color="var(--text-tertiary)"
    >
      {filteredApps.length} 项
    </span>

    <div class="flex shrink-0 items-center gap-1.5">
      <ProfilePopoverMenu
        bind:activeProfile
        onApplied={(_, report) => {
          profileNotice = report;
          onRefresh();
        }}
        onError={(err) => (profileError = err)}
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
          <UiIcon name="list" size={12} />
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
          <UiIcon name="grid" size={12} />
          <span>网格</span>
        </button>
      </div>

      <button
        type="button"
        class="btn btn-secondary btn-icon-md shrink-0"
        disabled={loading}
        onclick={onRefresh}
        title="刷新正在播放的应用与设备"
        aria-label="刷新应用列表"
      >
        <UiIcon name="refresh" size={13} class={loading ? "animate-spin" : ""} />
      </button>
    </div>
  </div>

  {#if profileNotice}
    <AlertBanner
      kind="ok"
      variant="notice"
      text={profileNotice}
      testId="profile-apply-notice"
      dismissLabel="关闭配方结果"
      onDismiss={() => (profileNotice = null)}
    />
  {/if}

  {#if profileError}
    <AlertBanner
      kind="danger"
      variant="notice"
      role="alert"
      text={profileError}
      dismissLabel="关闭错误提示"
      onDismiss={() => (profileError = null)}
    />
  {/if}

  {#if filteredApps.length === 0}
    <div class="card flex flex-1 flex-col items-center justify-center p-6 text-center" data-testid="apps-empty-state">
      <HarmonicGlyph size={56} class="text-[var(--text-tertiary)]" />
      <p class="mt-3 text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
        {query.trim() ? "没有匹配的应用" : "暂无已检测到的音频应用"}
      </p>
      <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
        应用发声、静音待机或在后台选定输出设备后将显示在此处
      </p>
      <button type="button" class="btn btn-secondary mt-3" onclick={onRefresh}>
        <UiIcon name="refresh" size={12} />
        <span>刷新列表</span>
      </button>
    </div>
  {:else if viewMode === "list"}
    <ScrollFadeArea contentClass="flex flex-col gap-2" testId="apps-list-view">
      {#each filteredApps as app (app.exe_name)}
        <AppAudioItem
          {app}
          viewMode="list"
          {onSelectApp}
          {onSessionVolChange}
          {onSessionVolCommit}
          {onToggleMute}
          {onBlacklistApp}
        />
      {/each}
    </ScrollFadeArea>
  {:else}
    <ScrollFadeArea
      contentClass="grid grid-cols-2 gap-2.5 md:grid-cols-3 content-start"
      testId="apps-grid-view"
    >
      {#each filteredApps as app (app.exe_name)}
        <AppAudioItem
          {app}
          viewMode="grid"
          {onSelectApp}
          {onSessionVolChange}
          {onSessionVolCommit}
          {onToggleMute}
          {onBlacklistApp}
        />
      {/each}
    </ScrollFadeArea>
  {/if}
</div>
