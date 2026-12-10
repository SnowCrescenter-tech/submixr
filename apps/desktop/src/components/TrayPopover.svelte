<script lang="ts">
  /**
   * 托盘左键音量控制浮窗（380px 定宽）：
   * 展示活跃输出设备分组与下挂应用独立音量/60fps 实时电平条，
   * 底部集成极简闭麦快捷按钮、设置入口与多媒体控制入口。
   */
  import { onMount, tick } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    BluetoothSinkStatus,
    MatrixStatus,
    PhysicalDevice,
    PopoverDeviceGroup as PopoverDeviceGroupDto,
    SystemAudioSupport,
  } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import { gatedInterval, onVisibilityChange, visible } from "../lib/ticker";
  import { shortDeviceName } from "../lib/utils/format";
  import Onboarding from "./Onboarding.svelte";
  import SelectMenu, { type SelectOption } from "./SelectMenu.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import StatusBadgeIcon from "./icons/StatusBadgeIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";
  import PopoverBluetoothCard from "./popover/PopoverBluetoothCard.svelte";
  import PopoverDeviceGroup from "./popover/PopoverDeviceGroup.svelte";

  let showOnboarding = $state(false);
  let allOutputs = $state<PhysicalDevice[]>([]);
  let deviceGroups = $state<PopoverDeviceGroupDto[]>([]);
  let systemDefaultOutId = $state<string | null>(null);
  let focusedOutId = $state<string | null>(null);

  let defaultInId = $state<string | null>(null);
  let defaultInName = $state<string | null>(null);
  let defaultInMuted = $state(false);

  let sysAudio = $state<SystemAudioSupport | null>(null);
  let actionError = $state<string | null>(null);
  let busy = $state(false);
  let switcherOpen = $state(false);

  let customAppCount = $state(0);
  let totalAppCount = $state(0);
  let matrixStatus = $state<MatrixStatus | null>(null);
  let btStatus = $state<BluetoothSinkStatus | null>(null);
  let experimentalBtSink = $state(false);

  let rootPanelEl: HTMLElement | undefined = $state();
  let headerEl: HTMLElement | undefined = $state();
  let mainScrollEl: HTMLElement | undefined = $state();
  let contentEl: HTMLElement | undefined = $state();
  let footerEl: HTMLElement | undefined = $state();
  let popCanScrollUp = $state(false);
  let popCanScrollDown = $state(false);
  let popScrollRaf: number | null = null;

  let heightSyncTimer: number | undefined;
  let lastSentHeight = 0;

  // 为每台设备与每个应用会话分别做尾部防抖，避免连拖多条滑块互相覆盖
  const deviceVolTimers = new Map<string, number>();
  const appVolTimers = new Map<number, number>();

  function clearVolumeTimers() {
    for (const t of deviceVolTimers.values()) window.clearTimeout(t);
    deviceVolTimers.clear();
    for (const t of appVolTimers.values()) window.clearTimeout(t);
    appVolTimers.clear();
  }

  function measurePopoverScroll() {
    if (!mainScrollEl) {
      popCanScrollUp = false;
      popCanScrollDown = false;
      return;
    }
    const { scrollTop, clientHeight, scrollHeight } = mainScrollEl;
    const hasOverflow = scrollHeight - clientHeight > 3;
    popCanScrollUp = hasOverflow && scrollTop > 2;
    popCanScrollDown = hasOverflow && scrollTop + clientHeight < scrollHeight - 2;
  }

  function schedulePopoverScroll() {
    if (popScrollRaf !== null) return;
    popScrollRaf = window.requestAnimationFrame(() => {
      popScrollRaf = null;
      measurePopoverScroll();
    });
  }

  const defaultGroup = $derived(
    deviceGroups.find((g) => g.is_default) ?? deviceGroups[0] ?? null,
  );

  const systemDefaultOutName = $derived(
    allOutputs.find((o) => o.endpoint_id === systemDefaultOutId)?.friendly_name ??
      defaultGroup?.friendly_name ??
      "",
  );

  const outputOptions: SelectOption[] = $derived(
    allOutputs.map((o) => ({
      value: o.endpoint_id,
      label: o.friendly_name,
      iconKind: inferDeviceKind(o.friendly_name),
      badge: o.endpoint_id === systemDefaultOutId ? "当前默认" : undefined,
    })),
  );

  const traySummary = $derived.by(() => {
    const defShort = systemDefaultOutName ? shortDeviceName(systemDefaultOutName) : "未检测到输出";
    if (defaultGroup?.muted) {
      return { label: `默认输出已静音 · ${defShort}`, tone: "muted" as const, kind: "muted" as const };
    }
    if (matrixStatus?.outputs.some((o) => o.state === "failed")) {
      return { label: `部分设备重连中 · ${defShort}`, tone: "warn" as const, kind: "heal" as const };
    }
    if (
      experimentalBtSink &&
      btStatus?.overall_state === "streaming" &&
      btStatus.connected_device_name
    ) {
      return {
        label: `蓝牙播放中 · ${btStatus.connected_device_name}`,
        tone: "active" as const,
        kind: "active" as const,
      };
    }
    if (deviceGroups.length > 1) {
      return {
        label: `${deviceGroups.length} 台活跃输出 · 默认 ${defShort}`,
        tone: "active" as const,
        kind: "active" as const,
      };
    }
    return { label: `默认输出 · ${defShort}`, tone: "idle" as const, kind: "idle" as const };
  });

  const micTooltip = $derived.by(() => {
    if (!defaultInId) return "未检测到默认麦克风";
    const name = defaultInName ? shortDeviceName(defaultInName) : "默认麦克风";
    return defaultInMuted ? `取消静音：${name}` : `一键闭麦：${name}`;
  });

  async function flushPopoverHeight() {
    await tick();
    if (!rootPanelEl || BROWSER_MOCK) return;
    let needed = 340;
    if (showOnboarding) {
      needed = Math.max(410, rootPanelEl.scrollHeight + 8);
    } else if (headerEl && contentEl && footerEl) {
      needed = Math.ceil(
        headerEl.offsetHeight + contentEl.offsetHeight + footerEl.offsetHeight + 44,
      );
    }
    const target = Math.max(240, Math.min(560, needed));
    if (Math.abs(target - lastSentHeight) < 1) return;
    lastSentHeight = target;
    void api.setPopoverHeight(target);
  }

  function syncPopoverHeight() {
    if (BROWSER_MOCK) return;
    window.clearTimeout(heightSyncTimer);
    heightSyncTimer = window.setTimeout(() => {
      void flushPopoverHeight();
    }, 55);
  }

  async function refreshAll() {
    try {
      const [snap, sup, mx, bt, cfg] = await Promise.all([
        api.getPopoverMixerSnapshot(),
        api.probeSystemAudio().catch(() => null),
        api.getMatrixStatus().catch(() => null),
        api.getBtSinkStatus().catch(() => null),
        api.getAppSettings().catch(() => null),
      ]);

      allOutputs = snap.all_outputs;
      deviceGroups = snap.device_groups;
      systemDefaultOutId = snap.default_output_id;
      defaultInId = snap.default_input_id;
      defaultInName = snap.default_input_name;
      defaultInMuted = snap.default_input_muted;
      totalAppCount = snap.total_app_count;
      customAppCount = snap.custom_app_count;

      if (sup) sysAudio = sup;
      if (mx) matrixStatus = mx;
      if (bt) btStatus = bt;
      if (cfg) experimentalBtSink = cfg.experimental_bt_sink;

      const nextFocus =
        focusedOutId && snap.device_groups.some((g) => g.endpoint_id === focusedOutId)
          ? focusedOutId
          : (snap.default_output_id ?? snap.device_groups[0]?.endpoint_id ?? null);
      if (nextFocus !== focusedOutId) {
        focusedOutId = nextFocus;
      }
      void api.setMeterFocus(nextFocus, null).catch(() => {});
    } catch (e) {
      actionError = String(e);
    } finally {
      syncPopoverHeight();
      schedulePopoverScroll();
    }
  }

  onMount(() => {
    if (BROWSER_MOCK) return;
    const ro = new ResizeObserver(() => {
      syncPopoverHeight();
      schedulePopoverScroll();
    });
    if (mainScrollEl) ro.observe(mainScrollEl);
    if (contentEl) ro.observe(contentEl);
    if (headerEl) ro.observe(headerEl);
    if (footerEl) ro.observe(footerEl);
    schedulePopoverScroll();

    let dirtyRefresh = false;
    const offEvents = subscribeTauriEvents([
      [
        "routes-updated",
        () => {
          if (!visible()) {
            dirtyRefresh = true;
            return;
          }
          void refreshAll();
        },
      ],
      [
        "apps-updated",
        () => {
          if (!visible()) {
            dirtyRefresh = true;
            return;
          }
          void refreshAll();
        },
      ],
      [
        "settings-updated",
        () => {
          void api
            .getAppSettings()
            .then((s) => {
              experimentalBtSink = s.experimental_bt_sink;
              syncPopoverHeight();
            })
            .catch(() => {});
        },
      ],
      [
        "bt-sink-updated",
        (payload) => {
          if (payload && typeof payload === "object" && "adapter" in payload) {
            btStatus = payload as BluetoothSinkStatus;
            syncPopoverHeight();
          } else {
            void api
              .getBtSinkStatus()
              .then((s) => {
                btStatus = s;
                syncPopoverHeight();
              })
              .catch(() => {});
          }
        },
      ],
    ]);

    const offVis = onVisibilityChange((v) => {
      if (v) {
        dirtyRefresh = false;
        void refreshAll();
      }
    });

    return () => {
      ro.disconnect();
      window.clearTimeout(heightSyncTimer);
      if (popScrollRaf !== null) window.cancelAnimationFrame(popScrollRaf);
      clearVolumeTimers();
      offVis();
      offEvents();
    };
  });

  $effect(() => {
    void api
      .onboardingCompleted()
      .then((done) => {
        showOnboarding = !done;
        syncPopoverHeight();
      })
      .catch(() => {});
    void refreshAll();
  });

  $effect(() => {
    return gatedInterval(async () => {
      try {
        ingestMeterFrame(await api.pollMeter());
      } catch {
        /* 跳过单帧异常 */
      }
    }, POLL_MS);
  });

  $effect(() => {
    return gatedInterval(async () => {
      if (showOnboarding || busy || deviceVolTimers.size > 0 || appVolTimers.size > 0) return;
      await refreshAll();
    }, 2500);
  });

  function handleFocusDevice(endpointId: string) {
    if (!endpointId || focusedOutId === endpointId) return;
    focusedOutId = endpointId;
    void api.setMeterFocus(endpointId, null).catch(() => {});
  }

  async function handleSetDefaultOutput(endpointId: string) {
    if (!endpointId || busy || endpointId === systemDefaultOutId) return;
    busy = true;
    actionError = null;
    try {
      await api.setDefaultOutput(endpointId);
      switcherOpen = false;
      focusedOutId = endpointId;
      await refreshAll();
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  function handleDeviceVolumeInput(endpointId: string, value: number) {
    deviceGroups = deviceGroups.map((g) =>
      g.endpoint_id === endpointId ? { ...g, volume: value } : g,
    );
    const old = deviceVolTimers.get(endpointId);
    if (old !== undefined) window.clearTimeout(old);
    const tid = window.setTimeout(async () => {
      deviceVolTimers.delete(endpointId);
      try {
        const actual = await api.setEndpointVolume(endpointId, value);
        deviceGroups = deviceGroups.map((g) =>
          g.endpoint_id === endpointId ? { ...g, volume: actual } : g,
        );
      } catch (e) {
        actionError = String(e);
      }
    }, 65);
    deviceVolTimers.set(endpointId, tid);
  }

  async function handleDeviceVolumeCommit(endpointId: string, value: number) {
    const old = deviceVolTimers.get(endpointId);
    if (old !== undefined) {
      window.clearTimeout(old);
      deviceVolTimers.delete(endpointId);
    }
    const targetGroup = deviceGroups.find((g) => g.endpoint_id === endpointId);
    try {
      const actual = await api.setEndpointVolume(endpointId, value);
      deviceGroups = deviceGroups.map((g) =>
        g.endpoint_id === endpointId ? { ...g, volume: actual } : g,
      );
      if (targetGroup && !targetGroup.muted && actual > 0.005) {
        void api.playVolumePreviewTone(endpointId).catch(() => {});
      }
    } catch (e) {
      actionError = String(e);
    }
  }

  async function handleToggleDeviceMute(endpointId: string) {
    const target = deviceGroups.find((g) => g.endpoint_id === endpointId);
    if (!target || busy) return;
    const nextMuted = !target.muted;
    deviceGroups = deviceGroups.map((g) =>
      g.endpoint_id === endpointId ? { ...g, muted: nextMuted } : g,
    );
    try {
      const actual = await api.setEndpointMute(endpointId, nextMuted);
      deviceGroups = deviceGroups.map((g) =>
        g.endpoint_id === endpointId ? { ...g, muted: actual } : g,
      );
    } catch (e) {
      actionError = String(e);
      await refreshAll();
    }
  }

  function handleAppVolumeInput(hash: number, value: number) {
    deviceGroups = deviceGroups.map((g) => ({
      ...g,
      apps: g.apps.map((a) => (a.hash === hash ? { ...a, session_volume: value } : a)),
    }));
    const old = appVolTimers.get(hash);
    if (old !== undefined) window.clearTimeout(old);
    const tid = window.setTimeout(async () => {
      appVolTimers.delete(hash);
      try {
        await api.setSessionVolume(hash, value);
      } catch (e) {
        actionError = String(e);
      }
    }, 55);
    appVolTimers.set(hash, tid);
  }

  async function handleToggleAppMute(hash: number, nextMuted: boolean) {
    deviceGroups = deviceGroups.map((g) => ({
      ...g,
      apps: g.apps.map((a) => (a.hash === hash ? { ...a, session_muted: nextMuted } : a)),
    }));
    try {
      await api.setSessionMute(hash, nextMuted);
    } catch (e) {
      actionError = String(e);
      await refreshAll();
    }
  }

  async function handleToggleMicMute() {
    if (!defaultInId || busy) return;
    const next = !defaultInMuted;
    defaultInMuted = next;
    try {
      defaultInMuted = await api.setEndpointMute(defaultInId, next);
    } catch (e) {
      defaultInMuted = !next;
      actionError = String(e);
    }
  }

  async function onBtQuickAction() {
    if (!btStatus || busy) return;
    busy = true;
    actionError = null;
    try {
      if (btStatus.overall_state === "streaming" && btStatus.connected_device_id) {
        btStatus = await api.disconnectBtSinkDevice(btStatus.connected_device_id);
      } else {
        btStatus = await api.setBtSinkActive(false);
      }
      syncPopoverHeight();
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  function openAppsWorkspace() {
    void api.openWorkspace("apps");
  }
</script>

<div
  bind:this={rootPanelEl}
  class="flex h-full w-full flex-col gap-2 px-3 py-2.5 select-none"
  data-testid="main-panel"
>
  {#if showOnboarding}
    <Onboarding
      onDone={(openAppsAfter) => {
        showOnboarding = false;
        void refreshAll();
        if (openAppsAfter) void api.openWorkspace("apps");
      }}
      onCancel={() => {
        showOnboarding = false;
        void refreshAll();
      }}
    />
  {:else}
    <header
      bind:this={headerEl}
      class="flex w-full shrink-0 flex-col gap-2"
      data-testid="popover-status-bar"
    >
      <div class="flex items-center gap-1.5">
        <div
          class="flex min-w-0 flex-1 items-center gap-1.5 rounded-full px-3 py-1.5 text-[length:var(--text-xs)] font-medium
            {traySummary.tone === 'active'
              ? 'notice-ok notice-ok-text'
              : traySummary.tone === 'warn'
                ? 'notice-warn notice-warn-text'
                : 'chip-neutral'}"
        >
          <StatusBadgeIcon status={traySummary.kind} size={11} class="shrink-0" />
          <span class="truncate">{traySummary.label}</span>
        </div>

        {#if allOutputs.length > 1 && sysAudio?.available !== false}
          <button
            type="button"
            class="btn btn-secondary btn-sm h-[30px] shrink-0 gap-1 px-2"
            aria-expanded={switcherOpen}
            title="快速切换 Windows 默认播放设备"
            data-testid="popover-switch-default-btn"
            onclick={() => {
              switcherOpen = !switcherOpen;
              syncPopoverHeight();
            }}
          >
            <UiIcon name="chevron-down" size={11} />
            <span>切设备</span>
          </button>
        {/if}
      </div>

      {#if switcherOpen && allOutputs.length > 1}
        <div class="surface-well rounded-xl p-2" data-testid="popover-default-switcher">
          <div class="mb-1.5 text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
            切换系统默认播放设备（其余空闲设备收纳于此）
          </div>
          <SelectMenu
            options={outputOptions}
            value={systemDefaultOutId}
            disabled={busy}
            placeholder="选择默认输出设备"
            ariaLabel="切换系统默认播放设备"
            onSelect={(id) => void handleSetDefaultOutput(id)}
          />
        </div>
      {/if}
    </header>

    <!-- 活跃设备与应用分组主区：保持 [data-testid="main-panel"] > main 直接子节点结构 -->
    <main class="relative flex min-h-0 flex-1 flex-col overflow-hidden">
      <div
        bind:this={mainScrollEl}
        class="min-h-0 flex-1 overflow-y-auto"
        onscroll={schedulePopoverScroll}
      >
        <div bind:this={contentEl} class="flex flex-col gap-2">
          {#if sysAudio && !sysAudio.available && sysAudio.reason}
            <AlertBanner kind="warn" variant="notice" text={sysAudio.reason} />
          {/if}

          {#if deviceGroups.length === 0}
            <section class="card p-4 text-center">
              <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
                未检测到可用的物理播放设备
              </div>
            </section>
          {:else}
            {#each deviceGroups as group (group.endpoint_id)}
              <PopoverDeviceGroup
                {group}
                focused={focusedOutId === group.endpoint_id}
                canSetDefault={sysAudio?.available !== false}
                {busy}
                onFocusDevice={handleFocusDevice}
                onSetDefault={(id) => void handleSetDefaultOutput(id)}
                onDeviceVolumeInput={handleDeviceVolumeInput}
                onDeviceVolumeCommit={(id, v) => void handleDeviceVolumeCommit(id, v)}
                onToggleDeviceMute={(id) => void handleToggleDeviceMute(id)}
                onAppVolumeInput={handleAppVolumeInput}
                onToggleAppMute={(h, m) => void handleToggleAppMute(h, m)}
                onOpenAppsWorkspace={openAppsWorkspace}
                onLayoutChanged={syncPopoverHeight}
              />
            {/each}
          {/if}

          {#if experimentalBtSink && btStatus && (btStatus.active || btStatus.overall_state === "streaming")}
            <PopoverBluetoothCard
              {btStatus}
              {busy}
              onDisconnectOrStop={onBtQuickAction}
              onOpenBluetoothPage={() => void api.openWorkspace("bluetooth")}
            />
          {/if}

          {#if actionError}
            <AlertBanner
              kind="danger"
              variant="notice"
              role="alert"
              clampTwoLines={true}
              text={actionError}
              dismissLabel="关闭错误提示"
              onDismiss={() => (actionError = null)}
            />
          {/if}
        </div>
      </div>
      <div
        class="scroll-fade-top scroll-fade-top-blur pointer-events-none"
        class:is-visible={popCanScrollUp}
        aria-hidden="true"
      ></div>
      <div
        class="scroll-fade-bottom-edge pointer-events-none"
        class:is-visible={popCanScrollDown}
        aria-hidden="true"
      ></div>
    </main>

    <footer
      bind:this={footerEl}
      class="flex shrink-0 items-center gap-2"
      data-testid="popover-footer"
    >
      <button
        type="button"
        class="btn btn-secondary btn-icon h-8 w-8 shrink-0"
        class:mute-active={defaultInMuted}
        disabled={!defaultInId || busy}
        title={micTooltip}
        aria-label={micTooltip}
        data-testid="popover-quick-mic-mute"
        onclick={() => void handleToggleMicMute()}
      >
        <UiIcon name={defaultInMuted ? "mic-off" : "mic-on"} size={14} />
      </button>

      <button
        type="button"
        class="btn btn-secondary h-8 flex-1 justify-center gap-1.5"
        data-testid="btn-open-settings"
        onclick={() => void api.openWorkspace("settings")}
      >
        <UiIcon name="settings" size={13} />
        <span>设置</span>
      </button>

      <button
        type="button"
        class="btn btn-primary h-8 flex-[1.55] justify-center gap-1.5"
        data-testid="btn-open-apps"
        onclick={openAppsWorkspace}
      >
        <UiIcon name="sliders" size={13} />
        <span>多媒体控制</span>
        {#if totalAppCount > 0}
          <span
            class="tnum ml-0.5 rounded-full px-1.5 py-0 text-[length:var(--text-2xs)] font-semibold"
            style:background="rgb(0 0 0 / 0.24)"
            style:color="#ffffff"
          >
            {customAppCount > 0 ? `${customAppCount}/${totalAppCount}` : totalAppCount}
          </span>
        {/if}
      </button>
    </footer>
  {/if}
</div>
