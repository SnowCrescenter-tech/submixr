<script lang="ts">
  /**
   * 单个音频应用的列表胶囊 / 网格卡片通用条目。
   */
  import type { AppRow } from "../../lib/api";
  import { shortDeviceName } from "../../lib/utils/format";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    app: AppRow;
    viewMode: "list" | "grid";
    onSelectApp: (exeName: string) => void;
    onSessionVolChange: (app: AppRow, v: number) => void;
    onSessionVolCommit: (app: AppRow, v: number) => void;
    onToggleMute: (app: AppRow, e: MouseEvent) => void;
    onBlacklistApp?: (exeName: string) => void;
  }

  let {
    app,
    viewMode,
    onSelectApp,
    onSessionVolChange,
    onSessionVolCommit,
    onToggleMute,
    onBlacklistApp,
  }: Props = $props();

  const routeInfo = $derived.by(() => {
    if (app.route_mode === "fallback") {
      const fullDef = app.effective_targets[0]?.label ?? "系统默认";
      return {
        tag: "回退默认",
        devices: shortDeviceName(fullDef),
        fullTitle: `全断回退默认 · ${fullDef}`,
        tone: "warn" as const,
      };
    }
    if (app.degraded) {
      const fullNames = app.effective_targets.map((t) => t.label).join(" + ");
      const shortNames = app.effective_targets.map((t) => shortDeviceName(t.label)).join(" + ");
      return {
        tag: "部分已断开",
        devices: shortNames,
        fullTitle: `${fullNames}（部分已断开）`,
        tone: "warn" as const,
      };
    }
    if (app.route_mode === "multi" && app.effective_targets.length >= 2) {
      const fullNames = app.effective_targets.map((t) => t.label).join(" + ");
      const shortList = app.effective_targets.map((t) => shortDeviceName(t.label));
      const shortNames =
        shortList.length > 2
          ? `${shortList[0]} + ${shortList[1]} 等 ${shortList.length} 台`
          : shortList.join(" + ");
      return {
        tag: `${app.effective_targets.length} 台同播`,
        devices: shortNames,
        fullTitle: `${app.effective_targets.length} 台同播 · ${fullNames}`,
        tone: "accent" as const,
      };
    }
    if (app.route_mode === "single" && app.effective_targets[0]) {
      const fullDef = app.effective_targets[0].label;
      return {
        tag: "定向",
        devices: shortDeviceName(fullDef),
        fullTitle: `定向 · ${fullDef}`,
        tone: "accent" as const,
      };
    }
    const fullDef = app.effective_targets[0]?.label ?? "跟随系统默认";
    return {
      tag: "系统默认",
      devices: shortDeviceName(fullDef),
      fullTitle: `系统默认 · ${fullDef}`,
      tone: "neutral" as const,
    };
  });

  const chipClass = $derived(
    routeInfo.tone === "warn" ? "chip-warning" : routeInfo.tone === "accent" ? "chip-accent" : "chip-neutral",
  );

  function handleContainerClick(e: MouseEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("[data-stop-detail]")) return;
    onSelectApp(app.exe_name);
  }

  function handleContainerKeyDown(e: KeyboardEvent) {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onSelectApp(app.exe_name);
    }
  }
</script>

{#if viewMode === "list"}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="app-pill"
    role="button"
    tabindex="0"
    data-testid="app-row-{app.exe_name}"
    onclick={handleContainerClick}
    onkeydown={handleContainerKeyDown}
  >
    <AppAvatarBadge
      displayName={app.display_name}
      iconDataUrl={app.icon_data_url}
      active={app.active}
      size="sm"
    />

    <div class="min-w-0 flex-1">
      <div class="flex items-center gap-2">
        <span class="truncate text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          {app.display_name}
        </span>
        {#if app.has_session && app.session_muted}
          <span class="chip chip-danger shrink-0">已静音</span>
        {:else if app.session_state === "inactive"}
          <span class="chip chip-neutral shrink-0">待机</span>
        {:else if !app.has_session}
          <span class="chip chip-info shrink-0">已选设备</span>
        {/if}
        {#if app.session_count > 1}
          <span class="tnum chip chip-neutral shrink-0">{app.session_count} 会话</span>
        {/if}
      </div>
      <div class="mt-1 flex min-w-0 items-center gap-1.5" title={routeInfo.fullTitle}>
        <span class="chip shrink-0 {chipClass}">{routeInfo.tag}</span>
        <span
          class="min-w-0 truncate text-[length:var(--text-xs)]"
          style:color="var(--text-tertiary)"
        >
          {routeInfo.devices}
        </span>
      </div>
    </div>

    <div class="w-40 shrink-0 sm:w-44" data-stop-detail>
      <VolumeMeterRow
        source={{ session: app.hash }}
        value={app.session_volume}
        muted={app.session_muted}
        disabled={!app.has_session}
        compact={true}
        mutedLabel="静音"
        labelSecondary={true}
        ariaLabel="{app.display_name} 会话音量与响度"
        muteTitle={!app.has_session
          ? "应用暂未发声，可点击卡片预先切换输出设备"
          : app.session_muted
            ? "取消静音"
            : "静音此应用"}
        muteAriaLabel="静音 {app.display_name}"
        onToggleMute={(e) => onToggleMute(app, e)}
        onInput={(v) => onSessionVolChange(app, v)}
        onCommit={(v) => onSessionVolCommit(app, v)}
      />
    </div>

    {#if app.exe_readable && onBlacklistApp}
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7 shrink-0"
        data-stop-detail
        data-testid="blacklist-app-btn-{app.exe_name}"
        title="加入软件黑名单（不再显示于此列表）"
        aria-label="将 {app.display_name} 加入软件黑名单"
        onclick={(e) => {
          e.stopPropagation();
          onBlacklistApp(app.exe_name);
        }}
      >
        <UiIcon name="eye-off" size={14} />
      </button>
    {/if}

    <span class="shrink-0 pl-0.5" style:color="var(--text-secondary)" aria-hidden="true">
      <UiIcon name="chevron-right" size={14} />
    </span>
  </div>
{:else}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="app-tile"
    role="button"
    tabindex="0"
    data-testid="app-tile-{app.exe_name}"
    onclick={handleContainerClick}
    onkeydown={handleContainerKeyDown}
  >
    <div class="flex flex-col gap-2">
      <div class="flex items-start justify-between gap-2">
        <div class="flex min-w-0 flex-1 items-start gap-2.5">
          <AppAvatarBadge
            displayName={app.display_name}
            iconDataUrl={app.icon_data_url}
            active={app.active}
            size="sm"
          />
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-1.5">
              <span class="truncate text-[length:var(--text-sm)] font-semibold leading-snug" style:color="var(--text-primary)">
                {app.display_name}
              </span>
              {#if app.has_session && app.session_muted}
                <span class="chip chip-danger shrink-0">已静音</span>
              {:else if app.session_state === "inactive"}
                <span class="chip chip-neutral shrink-0">待机</span>
              {:else if !app.has_session}
                <span class="chip chip-info shrink-0">已选设备</span>
              {/if}
              {#if app.session_count > 1}
                <span class="tnum chip chip-neutral shrink-0">{app.session_count} 会话</span>
              {/if}
            </div>
            <div class="mt-1 flex items-center gap-1">
              <span class="chip shrink-0 {chipClass}">{routeInfo.tag}</span>
            </div>
          </div>
        </div>

        <div class="flex shrink-0 items-center gap-0.5">
          {#if app.exe_readable && onBlacklistApp}
            <button
              type="button"
              class="btn btn-ghost btn-icon h-6 w-6"
              data-stop-detail
              data-testid="blacklist-app-tile-btn-{app.exe_name}"
              title="加入软件黑名单（不再显示于此列表）"
              aria-label="将 {app.display_name} 加入软件黑名单"
              onclick={(e) => {
                e.stopPropagation();
                onBlacklistApp(app.exe_name);
              }}
            >
              <UiIcon name="eye-off" size={13} />
            </button>
          {/if}
          <span style:color="var(--text-secondary)" aria-hidden="true">
            <UiIcon name="chevron-right" size={14} />
          </span>
        </div>
      </div>

      <div
        class="truncate text-[length:var(--text-xs)]"
        style:color="var(--text-tertiary)"
        title={routeInfo.fullTitle}
      >
        {routeInfo.devices}
      </div>
    </div>

    <div class="pt-1" data-stop-detail>
      <VolumeMeterRow
        source={{ session: app.hash }}
        value={app.session_volume}
        muted={app.session_muted}
        disabled={!app.has_session}
        compact={true}
        small={true}
        mutedLabel="静音"
        labelSecondary={true}
        ariaLabel="{app.display_name} 会话音量与响度"
        muteTitle={!app.has_session
          ? "应用暂未发声，可点击卡片预先切换输出设备"
          : app.session_muted
            ? "取消静音"
            : "静音此应用"}
        muteAriaLabel="静音 {app.display_name}"
        onToggleMute={(e) => onToggleMute(app, e)}
        onInput={(v) => onSessionVolChange(app, v)}
        onCommit={(v) => onSessionVolCommit(app, v)}
      />
    </div>
  </div>
{/if}
