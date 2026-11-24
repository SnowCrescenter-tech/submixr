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
  }

  let {
    app,
    viewMode,
    onSelectApp,
    onSessionVolChange,
    onSessionVolCommit,
    onToggleMute,
  }: Props = $props();

  const badge = $derived.by(() => {
    if (app.route_mode === "fallback") {
      const defName = shortDeviceName(app.effective_targets[0]?.label ?? "系统默认");
      return { text: `全断回退默认 · ${defName}`, tone: "warn" as const };
    }
    if (app.degraded) {
      const onlineNames = app.effective_targets.map((t) => shortDeviceName(t.label)).join(" + ");
      return { text: `${onlineNames}（部分已断开）`, tone: "warn" as const };
    }
    if (app.route_mode === "multi" && app.effective_targets.length >= 2) {
      return {
        text: `${app.effective_targets.length} 台同播 · ${app.effective_targets
          .map((t) => shortDeviceName(t.label))
          .join(" + ")}`,
        tone: "accent" as const,
      };
    }
    if (app.route_mode === "single" && app.effective_targets[0]) {
      return { text: `定向 · ${shortDeviceName(app.effective_targets[0].label)}`, tone: "accent" as const };
    }
    const defName = shortDeviceName(app.effective_targets[0]?.label ?? "跟随系统默认");
    return { text: `系统默认 · ${defName}`, tone: "neutral" as const };
  });

  const chipClass = $derived(
    badge.tone === "warn" ? "chip-warning" : badge.tone === "accent" ? "chip-accent" : "chip-neutral",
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
        {#if app.session_count > 1}
          <span class="tnum chip chip-neutral">{app.session_count} 会话</span>
        {/if}
      </div>
      <div class="mt-0.5 flex min-w-0 items-center gap-1.5">
        <span class="max-w-full chip {chipClass}" title={badge.text}>
          <span class="truncate">{badge.text}</span>
        </span>
      </div>
    </div>

    <div class="w-48 shrink-0" data-stop-detail>
      <VolumeMeterRow
        source={{ session: app.hash }}
        value={app.session_volume}
        muted={app.session_muted}
        compact={true}
        mutedLabel="0%"
        labelSecondary={true}
        ariaLabel="{app.display_name} 会话音量与响度"
        muteTitle={app.session_muted ? "取消静音" : "静音此应用"}
        muteAriaLabel="静音 {app.display_name}"
        onToggleMute={(e) => onToggleMute(app, e)}
        onInput={(v) => onSessionVolChange(app, v)}
        onCommit={(v) => onSessionVolCommit(app, v)}
      />
    </div>

    <span class="shrink-0 pl-1" style:color="var(--text-tertiary)" aria-hidden="true">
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
    <div>
      <div class="flex items-start justify-between gap-2">
        <AppAvatarBadge
          displayName={app.display_name}
          iconDataUrl={app.icon_data_url}
          active={app.active}
          size="md"
        />
        <span style:color="var(--text-tertiary)" aria-hidden="true">
          <UiIcon name="chevron-right" size={14} />
        </span>
      </div>

      <div class="mt-2 truncate text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        {app.display_name}
      </div>

      <div class="mt-1 flex min-w-0 flex-wrap gap-1">
        <span class="max-w-full chip {chipClass}" title={badge.text}>
          <span class="truncate">{badge.text}</span>
        </span>
      </div>
    </div>

    <div class="pt-1" data-stop-detail>
      <VolumeMeterRow
        source={{ session: app.hash }}
        value={app.session_volume}
        muted={app.session_muted}
        compact={true}
        small={true}
        mutedLabel="0%"
        labelSecondary={true}
        ariaLabel="{app.display_name} 会话音量与响度"
        muteAriaLabel="静音 {app.display_name}"
        onToggleMute={(e) => onToggleMute(app, e)}
        onInput={(v) => onSessionVolChange(app, v)}
        onCommit={(v) => onSessionVolCommit(app, v)}
      />
    </div>
  </div>
{/if}
