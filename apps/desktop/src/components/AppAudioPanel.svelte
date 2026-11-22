<script lang="ts">
  /**
   * 应用声音设置主面板（工作区核心页）。
   * - 支持 列表（长条胶囊 `.app-pill`）与 网格（圆角卡片 `.app-tile`）双向切换并持久化
   * - 显示应用真实图标、友好名称、当前输出设备群、独立应用会话音量
   * - 点击任意应用卡片/胶囊即可进入该应用的“详细多设备配置页”
   */
  import { api } from "../lib/api";
  import type { AppRow } from "../lib/api";
  import MeterBar from "./MeterBar.svelte";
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

  function onSessionVolInput(app: AppRow, e: Event) {
    e.stopPropagation();
    const v = Number((e.currentTarget as HTMLInputElement).value);
    app.session_volume = v;
    void api.setSessionVolume(app.hash, v).then(() => onAppMutated());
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
  <!-- 顶部过滤、列表/网格切换与刷新条 -->
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="relative min-w-[180px] flex-1 max-w-xs">
      <span
        class="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2"
        style:color="var(--text-tertiary)"
      >
        <UiIcon name="search" size={13} />
      </span>
      <input
        bind:value={query}
        type="text"
        placeholder="搜索应用名称或当前输出设备…"
        class="inpx inpx-search"
        aria-label="搜索音频应用"
        data-testid="apps-search-input"
      />
    </div>

    <div class="flex items-center gap-2">
      <span class="tnum text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
        共 {filteredApps.length} 个应用
      </span>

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

  <!-- 应用列表或网格主体 -->
  {#if filteredApps.length === 0}
    <div class="card flex flex-1 flex-col items-center justify-center p-6 text-center" data-testid="apps-empty-state">
      <HarmonicGlyph size={56} class="text-[var(--text-tertiary)]" />
      <p class="mt-3 text-[length:var(--text-base)] font-medium" style:color="var(--text-primary)">
        {query.trim() ? "没有匹配当前搜索词的应用" : "当前暂无活跃的音频应用"}
      </p>
      <p class="mt-1 max-w-sm text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-tertiary)">
        任意播放器、浏览器或语音软件开始出声后，会自动出现在此处供你独立指定输出设备与音量。
      </p>
      <button type="button" class="btn btn-secondary mt-3" onclick={onRefresh}>
        <UiIcon name="refresh" size={12} />
        <span>立即扫描会话</span>
      </button>
    </div>
  {:else if viewMode === "list"}
    <!-- 列表模式：长条胶囊一行展示，信息一目了然 -->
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
            <div class="mt-0.5 flex items-center gap-1.5 min-w-0">
              <span
                class="max-w-full chip {badge.tone === 'warn' ? 'chip-warning' : badge.tone === 'accent' ? 'chip-accent' : 'chip-neutral'}"
                title={badge.text}
              >
                <span class="truncate">{badge.text}</span>
              </span>
            </div>
            <div class="mt-1 w-40 max-w-full" class:opacity-45={app.session_muted}>
              <MeterBar source={{ session: app.hash }} />
            </div>
          </div>

          <!-- 独立会话音量控制（阻止事件穿透到详情跳转） -->
          <div class="flex w-44 shrink-0 items-center gap-2" data-stop-detail>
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

            <input
              type="range"
              min="0"
              max="1"
              step="0.01"
              value={app.session_muted ? 0 : app.session_volume}
              oninput={(e) => onSessionVolInput(app, e)}
              class="rng min-w-0 flex-1"
              aria-label="{app.display_name} 会话音量"
            />

            <span class="tnum w-8 shrink-0 text-right text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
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

              <span class="text-[length:var(--text-2xs)] font-medium" style:color="var(--color-accent-text)">
                配置输出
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

          <div class="flex flex-col gap-1.5 pt-1" data-stop-detail>
            <div class:opacity-45={app.session_muted}>
              <MeterBar source={{ session: app.hash }} />
            </div>
            <div class="flex items-center gap-1.5">
              <button
                type="button"
                class="btn btn-secondary btn-icon h-6 w-6"
                class:mute-btn-on={app.session_muted}
                onclick={(e) => onToggleMute(app, e)}
                aria-label="静音 {app.display_name}"
              >
                <UiIcon name={app.session_muted ? "volume-off" : "volume-on"} size={12} />
              </button>
              <input
                type="range"
                min="0"
                max="1"
                step="0.01"
                value={app.session_muted ? 0 : app.session_volume}
                oninput={(e) => onSessionVolInput(app, e)}
                class="rng min-w-0 flex-1"
                aria-label="{app.display_name} 会话音量"
              />
              <span class="tnum w-8 shrink-0 text-right text-[length:var(--text-2xs)] font-medium" style:color="var(--text-secondary)">
                {app.session_muted ? "0%" : `${Math.round(app.session_volume * 100)}%`}
              </span>
            </div>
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
    border-color: var(--border-danger);
    color: var(--color-danger-text);
  }
</style>
