<script lang="ts">
  /**
   * 单个音频应用的列表胶囊 / 网格卡片通用条目。
   *
   * 静音状态由头像状态点熄灭与音量滑块灰化协同表达，移除冗余红标；
   * 隐藏应用（加入黑名单）收纳至 Hover/聚焦淡入的更多菜单及右键上下文菜单，防高频调音误触。
   */
  import type { AppRow } from "../../lib/api";
  import { shortDeviceName } from "../../lib/utils/format";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
  import DeviceIcon from "../icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    app: AppRow;
    viewMode: "list" | "grid";
    onSelectApp: (exeName: string, bluetooth?: boolean) => void;
    onPickOutputs?: (exeName: string) => void;
    onSessionVolChange: (app: AppRow, v: number) => void;
    onSessionVolCommit: (app: AppRow, v: number) => void;
    onToggleMute: (app: AppRow, e: MouseEvent) => void;
    onBlacklistApp?: (exeName: string) => void;
  }

  let {
    app,
    viewMode,
    onSelectApp,
    onPickOutputs,
    onSessionVolChange,
    onSessionVolCommit,
    onToggleMute,
    onBlacklistApp,
  }: Props = $props();

  let cardEl: HTMLDivElement | undefined = $state();
  let moreBtnEl: HTMLButtonElement | undefined = $state();
  let menuEl: HTMLDivElement | undefined = $state();
  let menuOpen = $state(false);
  let menuX = $state(0);
  let menuY = $state(0);

  const canBlacklist = $derived(Boolean(!app.is_bluetooth && app.exe_readable && onBlacklistApp));
  const nameTitle = $derived(app.session_count > 1
    ? `${app.display_name} · ${app.session_count} 个音频会话`
    : app.display_name);

  const routeInfo = $derived.by(() => {
    if (app.is_bluetooth) {
      const label = app.effective_targets[0]?.label;
      return {
        tag: "蓝牙接收",
        devices: label ? shortDeviceName(label) : "未列出输出",
        fullTitle: label ? `蓝牙接收 · ${label}` : "蓝牙接收",
        tone: "accent" as const,
      };
    }
    if (app.route_mode === "fallback") {
      const fullDef = app.effective_targets[0]?.label ?? "暂无可用设备";
      return {
        tag: app.effective_targets.length
          ? `${app.offline_labels.length} 台断开 · 回退默认`
          : `${app.offline_labels.length} 台断开`,
        devices: shortDeviceName(fullDef),
        fullTitle: `已回退至 ${fullDef}，已断开：${app.offline_labels.join("、")}`,
        tone: "warn" as const,
      };
    }
    if (app.degraded) {
      const fullNames = app.effective_targets.map((t) => t.label).join(" + ");
      const shortNames = app.effective_targets.map((t) => shortDeviceName(t.label)).join(" + ");
      return {
        tag: `${app.desired_targets.length} 台中 ${app.offline_labels.length} 台断开`,
        devices: shortNames,
        fullTitle: `当前输出：${fullNames}，已断开：${app.offline_labels.join("、")}`,
        tone: "warn" as const,
      };
    }
    if (app.route_mode === "multi" && app.effective_targets.length >= 2) {
      const fullNames = app.effective_targets.map((t) => t.label).join(" + ");
      const shortList = app.effective_targets.map((t) => shortDeviceName(t.label));
      const shortNames =
        shortList.length > 2
          ? `${shortList[0]} + ${shortList[1]} 等`
          : shortList.join(" + ");
      return {
        tag: `${app.effective_targets.length} 台同播`,
        devices: shortNames,
        fullTitle: `${app.effective_targets.length} 台同播 · ${fullNames}`,
        tone: "accent" as const,
      };
    }
    // 多设备减到一台时仍可能保留虚拟通道，标签应按实际输出数量显示。
    if ((app.route_mode === "single" || app.route_mode === "multi") && app.effective_targets.length === 1) {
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

  function openMenuAt(clientX: number, clientY: number) {
    const menuWidth = 192;
    const itemCount = 1 + (app.has_session ? 1 : 0) + (canBlacklist ? 1 : 0);
    const estimatedHeight = 24 + itemCount * 34 + (canBlacklist ? 10 : 0);
    const maxX = Math.max(8, window.innerWidth - menuWidth - 8);
    const maxY = Math.max(8, window.innerHeight - estimatedHeight - 8);
    menuX = Math.min(Math.max(8, clientX), maxX);
    menuY = Math.min(Math.max(8, clientY), maxY);
    menuOpen = true;
  }

  function handleMoreBtnClick(e: MouseEvent) {
    e.stopPropagation();
    if (menuOpen) {
      menuOpen = false;
      return;
    }
    const trigger = e.currentTarget as HTMLElement;
    trigger.focus({ preventScroll: true });
    const rect = trigger.getBoundingClientRect();
    openMenuAt(rect.right - 192, rect.bottom + 4);
  }

  function handleCardContextMenu(e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    openMenuAt(e.clientX, e.clientY);
  }

  $effect(() => {
    if (!menuOpen) return;

    const onOutside = (e: PointerEvent | FocusEvent) => {
      const target = e.target as Node | null;
      // 触发器自身由 click 切换，捕获阶段先关闭会使第二次点击重新打开。
      if (target && (menuEl?.contains(target) || moreBtnEl?.contains(target))) return;
      menuOpen = false;
    };
    const onContextMenu = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (target && (menuEl?.contains(target) || cardEl?.contains(target))) return;
      menuOpen = false;
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        menuOpen = false;
      }
    };
    const onScrollOrResize = () => {
      menuOpen = false;
    };

    window.addEventListener("pointerdown", onOutside, true);
    window.addEventListener("focusin", onOutside, true);
    window.addEventListener("contextmenu", onContextMenu, true);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("scroll", onScrollOrResize, true);
    window.addEventListener("resize", onScrollOrResize);
    return () => {
      window.removeEventListener("pointerdown", onOutside, true);
      window.removeEventListener("focusin", onOutside, true);
      window.removeEventListener("contextmenu", onContextMenu, true);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("scroll", onScrollOrResize, true);
      window.removeEventListener("resize", onScrollOrResize);
    };
  });

  function handleContainerClick(e: MouseEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("[data-stop-detail]")) return;
    onSelectApp(app.exe_name, app.is_bluetooth);
  }

  function handleContainerKeyDown(e: KeyboardEvent) {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onSelectApp(app.exe_name, app.is_bluetooth);
    }
  }
</script>

{#if viewMode === "list"}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    bind:this={cardEl}
    class="app-pill app-card-host"
    role="button"
    tabindex="0"
    data-testid="app-row-{app.exe_name}"
    onclick={handleContainerClick}
    onkeydown={handleContainerKeyDown}
    oncontextmenu={handleCardContextMenu}
  >
    <AppAvatarBadge
      displayName={app.display_name}
      iconDataUrl={app.icon_data_url}
      active={app.active}
      muted={app.session_muted}
      size="sm"
    />

    <div class="min-w-0 flex-1">
      <div class="flex min-w-0 items-center gap-1.5">
        <span class="truncate text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)" title={nameTitle}>
          {app.display_name}
        </span>
        {#if app.session_state === "inactive"}
          <span class="app-idle-tag shrink-0" title="当前无音频输出，处于待机状态">待机</span>
        {:else if !app.has_session}
          <span class="chip chip-info shrink-0">已选设备</span>
        {/if}
      </div>
      <div class="mt-1 flex min-w-0 items-center gap-1.5" title={routeInfo.fullTitle}>
        <span class="chip shrink-0 {chipClass}">{routeInfo.tag}</span>
        <span
          class="min-w-0 truncate text-[length:var(--text-xs)]"
          style:color="var(--text-secondary)"
        >
          {routeInfo.devices}
        </span>
      </div>
    </div>

    <div class="app-list-vol shrink-0" data-stop-detail>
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

    <div class="flex shrink-0 items-center gap-0.5">
      <button
        type="button"
        class="app-more-trigger btn btn-ghost btn-icon h-7 w-7 shrink-0"
        bind:this={moreBtnEl}
        class:is-open={menuOpen}
        data-stop-detail
        data-testid="app-more-btn-{app.exe_name}"
        title="更多操作（右键卡片也可打开）"
        aria-label="更多操作：{app.display_name}"
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={handleMoreBtnClick}
      >
        <UiIcon name="more-horizontal" size={14} />
      </button>

      <span class="shrink-0 pl-0.5" style:color="var(--text-secondary)" aria-hidden="true">
        <UiIcon name="chevron-right" size={14} />
      </span>
    </div>
  </div>
{:else}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    bind:this={cardEl}
    class="app-tile app-card-host"
    role="button"
    tabindex="0"
    data-testid="app-tile-{app.exe_name}"
    onclick={handleContainerClick}
    onkeydown={handleContainerKeyDown}
    oncontextmenu={handleCardContextMenu}
  >
    <div class="flex flex-col gap-2">
      <div class="flex items-start justify-between gap-2">
        <div class="flex min-w-0 flex-1 items-start gap-2.5">
          <AppAvatarBadge
            displayName={app.display_name}
            iconDataUrl={app.icon_data_url}
            active={app.active}
            muted={app.session_muted}
            size="sm"
          />
          <div class="min-w-0 flex-1">
            <div class="flex min-w-0 items-center gap-1.5">
              <span
                class="truncate text-[length:var(--text-sm)] font-semibold leading-snug"
                style:color="var(--text-primary)"
                title={nameTitle}
              >
                {app.display_name}
              </span>
            </div>
            <div class="mt-1 flex flex-wrap items-center gap-1.5">
              <span class="chip shrink-0 {chipClass}">{routeInfo.tag}</span>
              {#if app.session_state === "inactive"}
                <span class="app-idle-tag shrink-0" title="当前无音频输出，处于待机状态">待机</span>
              {:else if !app.has_session}
                <span class="chip chip-info shrink-0">已选设备</span>
              {/if}
            </div>
          </div>
        </div>

        <div class="flex shrink-0 items-center gap-0.5">
          <button
            type="button"
            class="app-more-trigger btn btn-ghost btn-icon h-6 w-6"
            bind:this={moreBtnEl}
            class:is-open={menuOpen}
            data-stop-detail
            data-testid="app-more-btn-{app.exe_name}"
            title="更多操作（右键卡片也可打开）"
            aria-label="更多操作：{app.display_name}"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            onclick={handleMoreBtnClick}
          >
            <UiIcon name="more-horizontal" size={13} />
          </button>
          <span style:color="var(--text-secondary)" aria-hidden="true">
            <UiIcon name="chevron-right" size={14} />
          </span>
        </div>
      </div>

      {#if onPickOutputs && !app.is_bluetooth && app.pid !== 0}
        <button
          type="button"
          class="tile-outputs"
          data-stop-detail
          data-testid="grid-output-trigger-{app.exe_name}"
          aria-haspopup="dialog"
          aria-label="选择 {app.display_name} 的输出设备，{routeInfo.fullTitle}"
          title="选择输出设备 · {routeInfo.fullTitle}"
          onclick={() => onPickOutputs?.(app.exe_name)}
        >
          <span class="min-w-0 flex-1">
            {#each app.effective_targets.slice(0, 2) as target, index (target.endpoint_id)}
              <span class="flex items-center gap-1.5">
                <DeviceIcon kind={inferDeviceKind(target.label)} size={13} />
                <span class="min-w-0 truncate">{shortDeviceName(target.label)}</span>
                {#if index === 1 && app.effective_targets.length > 2}
                  <span class="shrink-0 tnum" style:color="var(--text-tertiary)">
                    +{app.effective_targets.length - 2}
                  </span>
                {/if}
              </span>
            {:else}
              {routeInfo.devices}
            {/each}
          </span>
          <UiIcon name="chevron-down" size={12} />
        </button>
      {:else}
        <div class="truncate text-[length:var(--text-xs)]" style:color="var(--text-secondary)" title={routeInfo.fullTitle}>
          {routeInfo.devices}
        </div>
      {/if}
    </div>

    <div data-stop-detail>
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

{#if menuOpen}
  <div
    bind:this={menuEl}
    class="app-ctx-menu"
    role="menu"
    aria-label="{app.display_name} 更多操作"
    data-stop-detail
    data-testid="app-context-menu-{app.exe_name}"
    style:left={`${menuX}px`}
    style:top={`${menuY}px`}
  >
    <button
      type="button"
      class="app-ctx-item"
      role="menuitem"
      onclick={(e) => {
        e.stopPropagation();
        menuOpen = false;
        onSelectApp(app.exe_name, app.is_bluetooth);
      }}
    >
      <UiIcon name="sliders" size={12} />
      <span>{app.is_bluetooth ? "管理蓝牙接收" : "配置输出与路由"}</span>
    </button>

    {#if app.has_session}
      <button
        type="button"
        class="app-ctx-item"
        role="menuitem"
        onclick={(e) => {
          e.stopPropagation();
          menuOpen = false;
          onToggleMute(app, e);
        }}
      >
        <UiIcon name={app.session_muted ? "volume-on" : "volume-off"} size={12} />
        <span>{app.session_muted ? "取消静音" : "静音此应用"}</span>
      </button>
    {/if}

    {#if canBlacklist && onBlacklistApp}
      <div class="app-ctx-sep"></div>
      <button
        type="button"
        class="app-ctx-item app-ctx-danger"
        role="menuitem"
        data-testid="blacklist-app-btn-{app.exe_name}"
        onclick={(e) => {
          e.stopPropagation();
          menuOpen = false;
          onBlacklistApp(app.exe_name);
        }}
      >
        <UiIcon name="eye-off" size={12} />
        <span>隐藏应用（加入黑名单）</span>
      </button>
    {/if}
  </div>
{/if}

<style>
  /* 同一列等宽，窄窗将更多空间让给设备名，不依赖最小窗口以下的断点。 */
  .app-list-vol {
    width: clamp(11.5rem, calc(50% - 6.5rem), 18rem);
  }
  .tile-outputs {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 7px;
    min-height: 40px;
    line-height: 16px;
    color: var(--text-secondary);
    background: var(--surface-inset);
    border-radius: var(--radius-sm);
    text-align: left;
    font-size: var(--text-xs);
    cursor: pointer;
  }
  .tile-outputs:hover {
    color: var(--text-primary);
    background: var(--surface-inset-hover);
  }

  /* 轻量运行态标签（无实底胶囊），与实底路由标签 [系统默认] 明确分层 */
  .app-idle-tag {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--text-2xs);
    font-weight: 450;
    line-height: 1.3;
    color: var(--text-tertiary);
    white-space: nowrap;
  }
  .app-idle-tag::before {
    content: "";
    width: 5px;
    height: 5px;
    border-radius: var(--radius-pill);
    background: var(--text-disabled);
    flex-shrink: 0;
  }

  /* 更多操作图标默认淡隐，仅在悬停、键盘聚焦或菜单展开时显现，消除常驻误触风险 */
  .app-more-trigger {
    opacity: 0;
    transition:
      opacity var(--dur-fast) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple);
  }
  .app-card-host:hover .app-more-trigger,
  .app-card-host:focus-within .app-more-trigger,
  .app-more-trigger.is-open {
    opacity: 1;
  }
  .app-more-trigger.is-open {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }

  .app-ctx-menu {
    position: fixed;
    z-index: 130;
    width: 192px;
    padding: 4px;
    border: 1px solid var(--border-float);
    border-radius: var(--radius-md);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .app-ctx-sep {
    height: 1px;
    margin: 3px 6px;
    background: var(--border-subtle);
  }

  .app-ctx-item {
    display: flex;
    width: 100%;
    align-items: center;
    gap: 8px;
    border: none;
    border-radius: var(--radius-xs);
    padding: 6px 9px;
    font-family: var(--font-sans);
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-primary);
    background: transparent;
    cursor: pointer;
    text-align: left;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }
  .app-ctx-item:hover {
    background: var(--surface-inset-hover);
  }
  .app-ctx-item:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring-soft);
  }
  .app-ctx-danger {
    color: var(--color-danger-text);
  }
  .app-ctx-danger:hover {
    background: var(--color-danger-soft);
  }

  @media (prefers-reduced-motion: reduce) {
    .app-more-trigger {
      transition-duration: 0.01ms !important;
    }
  }
</style>
