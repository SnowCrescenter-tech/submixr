<script lang="ts">
  /**
   * 多媒体控制主面板（工作区核心页）。
   * - 支持 列表（长条胶囊 `.app-pill`）与 网格（圆角卡片 `.app-tile`）双向切换并持久化
   * - 集成「设备配方」快速切换与保存管理（已由托盘面板迁移至此）
   * - 应用音量滑块融合实时响度显示，点击卡片/胶囊进入详细多设备配置页
   */
  import { tick } from "svelte";
  import { api } from "../lib/api";
  import type { AppRow, ProfileSummary } from "../lib/api";
  import MeterSlider from "./MeterSlider.svelte";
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
  }

  let {
    apps,
    viewMode,
    loading,
    onChangeViewMode,
    onRefresh,
    onSelectApp,
    onAppMutated,
  }: Props = $props();

  let query = $state("");

  // 设备配方（自托盘迁至「多媒体控制」工具栏）
  let profileMenuOpen = $state(false);
  let profiles = $state<ProfileSummary[]>([]);
  let activeProfile = $state<string | null>(null);
  let profileBusy = $state(false);
  let profileNotice = $state<string | null>(null);
  let profileError = $state<string | null>(null);
  let savingFormOpen = $state(false);
  let savingDraftName = $state("");
  let pendingDeleteName = $state<string | null>(null);
  let saveInputEl: HTMLInputElement | undefined = $state();
  let profileWrapEl: HTMLDivElement | undefined = $state();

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

  // 外部点击与 Escape 自动收起设备配方浮层
  $effect(() => {
    if (!profileMenuOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (profileWrapEl && target && !profileWrapEl.contains(target)) {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKey);
    };
  });

  async function toggleProfileMenu() {
    profileMenuOpen = !profileMenuOpen;
    savingFormOpen = false;
    pendingDeleteName = null;
    if (profileMenuOpen) {
      profileError = null;
      try {
        profiles = await api.listProfiles();
      } catch (e) {
        profileError = String(e);
      }
    }
  }

  async function pickProfile(name: string) {
    profileBusy = true;
    profileError = null;
    try {
      const report = await api.applyProfile(name);
      activeProfile = name;
      profileNotice = report;
      profileMenuOpen = false;
      onRefresh();
    } catch (e) {
      profileError = String(e);
    } finally {
      profileBusy = false;
    }
  }

  async function startSaveProfile() {
    savingFormOpen = true;
    savingDraftName = "";
    pendingDeleteName = null;
    await tick();
    saveInputEl?.focus();
  }

  async function submitSaveProfile() {
    const name = savingDraftName.trim();
    if (!name || profileBusy) return;
    profileBusy = true;
    profileError = null;
    try {
      await api.saveProfile(name);
      profiles = await api.listProfiles();
      activeProfile = name;
      savingFormOpen = false;
      savingDraftName = "";
    } catch (e) {
      profileError = String(e);
    } finally {
      profileBusy = false;
    }
  }

  async function confirmDeleteProfile(name: string) {
    profileBusy = true;
    profileError = null;
    try {
      await api.deleteProfile(name);
      profiles = await api.listProfiles();
      if (activeProfile === name) activeProfile = null;
      pendingDeleteName = null;
    } catch (e) {
      profileError = String(e);
    } finally {
      profileBusy = false;
    }
  }

  function initialLetter(name: string): string {
    const ch = name.trim().charAt(0).toUpperCase();
    return ch || "A";
  }

  function shortLabel(full: string): string {
    const idx = full.indexOf("(");
    return idx > 1 ? full.slice(0, idx).trim() : full;
  }

  function routeBadgeSummary(app: AppRow): { text: string; tone: "neutral" | "accent" | "warn" } {
    if (app.route_mode === "fallback") {
      const defName = shortLabel(app.effective_targets[0]?.label ?? "系统默认");
      return { text: `全断回退默认 · ${defName}`, tone: "warn" };
    }
    if (app.degraded) {
      const onlineNames = app.effective_targets.map((t) => shortLabel(t.label)).join(" + ");
      return { text: `${onlineNames}（部分已断开）`, tone: "warn" };
    }
    if (app.route_mode === "multi" && app.effective_targets.length >= 2) {
      return {
        text: `${app.effective_targets.length} 台同播 · ${app.effective_targets.map((t) => shortLabel(t.label)).join(" + ")}`,
        tone: "accent",
      };
    }
    if (app.route_mode === "single" && app.effective_targets[0]) {
      return { text: `定向 · ${shortLabel(app.effective_targets[0].label)}`, tone: "accent" };
    }
    const defName = shortLabel(app.effective_targets[0]?.label ?? "跟随系统默认");
    return { text: `系统默认 · ${defName}`, tone: "neutral" };
  }

  const volTimers = new Map<number, number>();
  const pendingVols = new Map<number, number>();

  $effect(() => {
    return () => {
      for (const tid of volTimers.values()) {
        clearTimeout(tid);
      }
      volTimers.clear();
    };
  });

  function onSessionVolChange(app: AppRow, v: number) {
    app.session_volume = v;
    pendingVols.set(app.hash, v);
    if (volTimers.has(app.hash)) return;
    const tid = window.setTimeout(() => {
      volTimers.delete(app.hash);
      const next = pendingVols.get(app.hash);
      if (next !== undefined) {
        void api.setSessionVolume(app.hash, next);
      }
    }, 60);
    volTimers.set(app.hash, tid);
  }

  function onSessionVolCommit(app: AppRow, v: number) {
    app.session_volume = v;
    pendingVols.set(app.hash, v);
    const tid = volTimers.get(app.hash);
    if (tid !== undefined) {
      clearTimeout(tid);
      volTimers.delete(app.hash);
    }
    void api.setSessionVolume(app.hash, v);
  }

  function onToggleMute(app: AppRow, e: MouseEvent) {
    e.stopPropagation();
    const next = !app.session_muted;
    app.session_muted = next;
    void api.setSessionMute(app.hash, next).then(() => onAppMutated());
  }

  function handleContainerClick(e: MouseEvent, exeName: string) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("[data-stop-detail]")) return;
    onSelectApp(exeName);
  }

  function handleContainerKeyDown(e: KeyboardEvent, exeName: string) {
    const el = e.target as HTMLElement | null;
    if (el !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onSelectApp(exeName);
    }
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="app-audio-panel">
  <!-- 顶部过滤、设备配方与列表/网格视图切换 -->
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="relative min-w-[160px] flex-1 max-w-xs">
      <span
        class="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2"
        style:color="var(--text-tertiary)"
      >
        <UiIcon name="search" size={13} />
      </span>
      <input
        bind:value={query}
        type="text"
        placeholder="搜索应用或设备…"
        class="inpx inpx-search"
        aria-label="搜索音频应用"
        data-testid="apps-search-input"
      />
    </div>

    <div class="flex items-center gap-2">
      <span class="tnum text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
        共 {filteredApps.length} 个应用
      </span>

      <!-- 设备配方（从托盘迁移至多媒体控制核心区） -->
      <div bind:this={profileWrapEl} class="relative">
        <button
          type="button"
          class="btn btn-secondary btn-sm h-7 gap-1 px-2.5"
          data-testid="profile-menu-btn"
          onclick={toggleProfileMenu}
          title="应用或保存设备输出配方"
        >
          <UiIcon name="layers" size={12} />
          <span>{activeProfile ?? "设备配方"}</span>
          <UiIcon name={profileMenuOpen ? "chevron-up" : "chevron-down"} size={11} />
        </button>

        {#if profileMenuOpen}
          <div
            class="profile-popover"
            role="menu"
            data-testid="profile-popover-menu"
          >
            <div class="flex items-center justify-between px-3 py-2">
              <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
                设备配方
              </span>
              {#if !savingFormOpen}
                <button
                  type="button"
                  class="btn btn-ghost btn-sm h-6 px-2 text-[var(--color-accent-text)]"
                  onclick={startSaveProfile}
                >
                  <UiIcon name="plus" size={10} />
                  <span>保存当前</span>
                </button>
              {/if}
            </div>

            {#if savingFormOpen}
              <div class="mx-2 mb-1.5 rounded-lg p-2" style:background="var(--surface-inset)">
                <input
                  bind:this={saveInputEl}
                  bind:value={savingDraftName}
                  type="text"
                  placeholder="配方名称（如 夜间观影）"
                  class="inpx"
                  onkeydown={(e) => {
                    if (e.key === "Enter") void submitSaveProfile();
                    if (e.key === "Escape") savingFormOpen = false;
                  }}
                />
                <div class="mt-1.5 flex justify-end gap-1">
                  <button type="button" class="btn btn-ghost btn-sm" onclick={() => (savingFormOpen = false)}>
                    取消
                  </button>
                  <button
                    type="button"
                    class="btn btn-primary btn-sm"
                    disabled={!savingDraftName.trim() || profileBusy}
                    onclick={submitSaveProfile}
                  >
                    保存
                  </button>
                </div>
              </div>
            {/if}

            <div class="max-h-60 overflow-y-auto px-1 pb-1.5">
              {#each profiles as p (p.name)}
                <div class="profile-item-row">
                  <button
                    type="button"
                    class="flex min-w-0 flex-1 items-center gap-1.5 text-left"
                    disabled={profileBusy}
                    onclick={() => pickProfile(p.name)}
                  >
                    <div class="min-w-0 flex-1">
                      <div class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                        {p.name}
                      </div>
                      <div class="truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                        {p.description}
                      </div>
                    </div>
                    {#if activeProfile === p.name}
                      <UiIcon name="check" size={12} class="shrink-0 text-[var(--color-accent-text)]" />
                    {/if}
                  </button>
                  {#if !p.is_builtin}
                    {#if pendingDeleteName === p.name}
                      <button
                        type="button"
                        class="btn btn-danger btn-sm h-5 px-1.5"
                        onclick={() => confirmDeleteProfile(p.name)}
                      >
                        删除
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="btn btn-ghost btn-icon h-5 w-5"
                        onclick={() => (pendingDeleteName = p.name)}
                        aria-label="删除配方"
                      >
                        <UiIcon name="trash" size={11} />
                      </button>
                    {/if}
                  {/if}
                </div>
              {/each}
            </div>
          </div>
        {/if}
      </div>

      <!-- 列表（长条胶囊）/ 网格（圆角卡片）切换 -->
      <div class="seg-ctrl" role="group" aria-label="视图切换" data-testid="apps-view-switch">
        <button
          type="button"
          class="seg-btn"
          class:seg-btn-active={viewMode === "list"}
          data-testid="view-mode-list"
          onclick={() => onChangeViewMode("list")}
          title="列表胶囊视图"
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
        class="btn btn-secondary btn-icon h-7 w-7"
        disabled={loading}
        onclick={onRefresh}
        title="刷新正在播放的应用与设备"
        aria-label="刷新应用列表"
      >
        <UiIcon name="refresh" size={13} />
      </button>
    </div>
  </div>

  {#if profileNotice}
    <div
      class="flex items-center justify-between gap-2 rounded-lg px-3 py-1.5 text-[length:var(--text-xs)] notice-ok notice-ok-text"
      data-testid="profile-apply-notice"
    >
      <span class="truncate">{profileNotice}</span>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
        onclick={() => (profileNotice = null)}
        aria-label="关闭配方结果"
      >
        <UiIcon name="close" size={10} />
      </button>
    </div>
  {/if}

  {#if profileError}
    <div
      class="flex items-center justify-between gap-2 rounded-lg px-3 py-1.5 text-[length:var(--text-xs)] notice-danger notice-danger-text"
    >
      <span class="truncate">{profileError}</span>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
        onclick={() => (profileError = null)}
        aria-label="关闭错误提示"
      >
        <UiIcon name="close" size={10} />
      </button>
    </div>
  {/if}

  <!-- 应用列表或网格主体 -->
  {#if filteredApps.length === 0}
    <div class="card flex flex-1 flex-col items-center justify-center p-6 text-center" data-testid="apps-empty-state">
      <HarmonicGlyph size={56} class="text-[var(--text-tertiary)]" />
      <p class="mt-3 text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
        {query.trim() ? "没有匹配的应用" : "暂无活跃音频应用"}
      </p>
      <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
        应用播放声音后将自动显示在此处
      </p>
      <button type="button" class="btn btn-secondary mt-3" onclick={onRefresh}>
        <UiIcon name="refresh" size={12} />
        <span>刷新列表</span>
      </button>
    </div>
  {:else if viewMode === "list"}
    <!-- 列表模式：长条胶囊一行展示，滑块直接集成实时响度条 -->
    <div class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto pr-1" data-testid="apps-list-view">
      {#each filteredApps as app (app.exe_name)}
        {@const badge = routeBadgeSummary(app)}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div
          class="app-pill"
          role="button"
          tabindex="0"
          data-testid="app-row-{app.exe_name}"
          onclick={(e) => handleContainerClick(e, app.exe_name)}
          onkeydown={(e) => handleContainerKeyDown(e, app.exe_name)}
        >
          <!-- 真实应用图标 + 活跃点 -->
          <div class="relative flex h-9 w-9 shrink-0 items-center justify-center rounded-full" style:background="var(--surface-inset)">
            {#if app.icon_data_url}
              <img src={app.icon_data_url} alt={app.display_name} class="h-6 w-6 rounded-md object-contain" />
            {:else}
              <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                {initialLetter(app.display_name)}
              </span>
            {/if}
            {#if app.active}
              <span
                class="absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2"
                style:background="var(--color-success)"
                style:border-color="var(--surface-card)"
                title="正在输出音频"
              ></span>
            {/if}
          </div>

          <!-- 名称与当前输出设备摘要 -->
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-2">
              <span class="truncate text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                {app.display_name}
              </span>
              {#if app.session_count > 1}
                <span class="tnum chip chip-neutral">{app.session_count} 会话</span>
              {/if}
            </div>
            <div class="mt-0.5 flex min-w-0 items-center gap-1.5">
              <span
                class="max-w-full chip {badge.tone === 'warn' ? 'chip-warning' : badge.tone === 'accent' ? 'chip-accent' : 'chip-neutral'}"
                title={badge.text}
              >
                <span class="truncate">{badge.text}</span>
              </span>
            </div>
          </div>

          <!-- 响度融合会话音量控制（阻止事件穿透到详情跳转） -->
          <div class="flex w-48 shrink-0 items-center gap-2" data-stop-detail>
            <button
              type="button"
              class="btn btn-secondary btn-icon h-7 w-7"
              class:mute-btn-on={app.session_muted}
              onclick={(e) => onToggleMute(app, e)}
              title={app.session_muted ? "取消静音" : "静音此应用"}
              aria-label="静音 {app.display_name}"
            >
              <UiIcon name={app.session_muted ? "volume-off" : "volume-on"} size={13} />
            </button>

            <div class="min-w-0 flex-1">
              <MeterSlider
                source={{ session: app.hash }}
                value={app.session_volume}
                muted={app.session_muted}
                compact={true}
                ariaLabel="{app.display_name} 会话音量与响度"
                onInput={(v) => onSessionVolChange(app, v)}
                onCommit={(v) => onSessionVolCommit(app, v)}
              />
            </div>

            <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
              {app.session_muted ? "0%" : `${Math.round(app.session_volume * 100)}%`}
            </span>
          </div>

          <span class="shrink-0 pl-1" style:color="var(--text-tertiary)" aria-hidden="true">
            <UiIcon name="chevron-right" size={14} />
          </span>
        </div>
      {/each}
    </div>
  {:else}
    <!-- 网格模式：圆角卡片多列排布 -->
    <div
      class="grid min-h-0 flex-1 grid-cols-2 gap-2.5 overflow-y-auto pr-1 md:grid-cols-3 content-start"
      data-testid="apps-grid-view"
    >
      {#each filteredApps as app (app.exe_name)}
        {@const badge = routeBadgeSummary(app)}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div
          class="app-tile"
          role="button"
          tabindex="0"
          data-testid="app-tile-{app.exe_name}"
          onclick={(e) => handleContainerClick(e, app.exe_name)}
          onkeydown={(e) => handleContainerKeyDown(e, app.exe_name)}
        >
          <div>
            <div class="flex items-start justify-between gap-2">
              <div class="relative flex h-10 w-10 shrink-0 items-center justify-center rounded-xl" style:background="var(--surface-inset)">
                {#if app.icon_data_url}
                  <img src={app.icon_data_url} alt={app.display_name} class="h-7 w-7 rounded-md object-contain" />
                {:else}
                  <span class="text-[length:var(--text-base)] font-semibold" style:color="var(--text-primary)">
                    {initialLetter(app.display_name)}
                  </span>
                {/if}
                {#if app.active}
                  <span
                    class="absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2"
                    style:background="var(--color-success)"
                    style:border-color="var(--surface-card)"
                  ></span>
                {/if}
              </div>

              <span style:color="var(--text-tertiary)" aria-hidden="true">
                <UiIcon name="chevron-right" size={14} />
              </span>
            </div>

            <div class="mt-2 truncate text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
              {app.display_name}
            </div>

            <div class="mt-1 flex min-w-0 flex-wrap gap-1">
              <span
                class="max-w-full chip {badge.tone === 'warn' ? 'chip-warning' : badge.tone === 'accent' ? 'chip-accent' : 'chip-neutral'}"
                title={badge.text}
              >
                <span class="truncate">{badge.text}</span>
              </span>
            </div>
          </div>

          <div class="flex items-center gap-1.5 pt-1" data-stop-detail>
            <button
              type="button"
              class="btn btn-secondary btn-icon h-6 w-6"
              class:mute-btn-on={app.session_muted}
              onclick={(e) => onToggleMute(app, e)}
              aria-label="静音 {app.display_name}"
            >
              <UiIcon name={app.session_muted ? "volume-off" : "volume-on"} size={12} />
            </button>

            <div class="min-w-0 flex-1">
              <MeterSlider
                source={{ session: app.hash }}
                value={app.session_volume}
                muted={app.session_muted}
                compact={true}
                ariaLabel="{app.display_name} 会话音量与响度"
                onInput={(v) => onSessionVolChange(app, v)}
                onCommit={(v) => onSessionVolCommit(app, v)}
              />
            </div>

            <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-2xs)] font-medium" style:color="var(--text-secondary)">
              {app.session_muted ? "0%" : `${Math.round(app.session_volume * 100)}%`}
            </span>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .inpx-search {
    padding-left: 30px;
  }

  .mute-btn-on {
    background: var(--color-danger-soft);
    color: var(--color-danger-text);
  }

  .profile-popover {
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    z-index: 65;
    width: 248px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
  }

  .profile-item-row {
    display: flex;
    align-items: center;
    gap: 6px;
    border-radius: var(--radius-xs);
    padding: 6px 8px;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }
  .profile-item-row:hover {
    background: var(--surface-inset-hover);
  }
</style>
