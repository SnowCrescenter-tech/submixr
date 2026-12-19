<script lang="ts">
  /**
   * 托盘左键音量控制浮窗（380px 定宽）：
   * 直接平铺展示全部在线物理输出设备与下挂应用单行 Logo+音量/电平条，
   * 无需切设备下拉菜单；底部集成极简闭麦快捷按钮、设置入口与多媒体控制入口。
   */
  import { onMount, tick } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    AppRow,
    BluetoothSinkStatus,
    MatrixStatus,
    PhysicalDevice,
    PopoverDeviceGroup as PopoverDeviceGroupDto,
    SystemAudioSupport,
  } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import { subscribeBrandIcon, type BrandIconVariant } from "../lib/theme";
  import { gatedInterval, onVisibilityChange, visible } from "../lib/ticker";
  import { shortDeviceName } from "../lib/utils/format";
  import Onboarding from "./Onboarding.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import BrandMark from "./icons/BrandMark.svelte";
  import UiIcon from "./icons/UiIcon.svelte";
  import PopoverBluetoothCard from "./popover/PopoverBluetoothCard.svelte";
  import PopoverDeviceGroup from "./popover/PopoverDeviceGroup.svelte";

  let brandIcon = $state<BrandIconVariant>("dark");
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

  let customAppCount = $state(0);
  let totalAppCount = $state(0);
  let matrixStatus = $state<MatrixStatus | null>(null);
  let btStatus = $state<BluetoothSinkStatus | null>(null);
  let ungroupedBluetooth = $state<AppRow | null>(null);
  let refreshSeq = 0;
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
    if (!BROWSER_MOCK && !visible()) return;
    if (popScrollRaf !== null) return;
    popScrollRaf = window.requestAnimationFrame(() => {
      popScrollRaf = null;
      measurePopoverScroll();
    });
  }

  $effect(() => {
    return subscribeBrandIcon((v) => {
      brandIcon = v;
    });
  });

  const defaultGroup = $derived(
    deviceGroups.find((g) => g.is_default) ?? null,
  );

  const systemDefaultOutName = $derived(
    allOutputs.find((o) => o.endpoint_id === systemDefaultOutId)?.friendly_name ??
      defaultGroup?.friendly_name ??
      "",
  );

  const isBtStreaming = $derived(
    experimentalBtSink && btStatus?.overall_state === "streaming",
  );
  const bluetoothOutputName = $derived(
    allOutputs.find((o) => o.endpoint_id.toLowerCase() === btStatus?.render_endpoint_id?.toLowerCase())?.friendly_name,
  );

  const hasBtCard = $derived(
    Boolean(experimentalBtSink && btStatus && (btStatus.active || btStatus.overall_state === "streaming")),
  );

  const traySummary = $derived.by(() => {
    const defShort = shortDeviceName(systemDefaultOutName) || "未检测到输出";
    if (defaultGroup?.muted) {
      return { label: `默认输出已静音 · ${defShort}`, tone: "muted" as const };
    }
    if (matrixStatus?.outputs.some((o) => o.state === "failed")) {
      return { label: `部分设备重连中 · ${defShort}`, tone: "warn" as const };
    }
    if (deviceGroups.length > 1) {
      return {
        label: `${deviceGroups.length} 台输出在线 · 默认 ${defShort}`,
        tone: "idle" as const,
      };
    }
    return { label: `默认输出 · ${defShort}`, tone: "idle" as const };
  });

  const micTooltip = $derived.by(() => {
    if (!defaultInId) return "未检测到默认麦克风";
    const name = defaultInName || "默认麦克风";
    return defaultInMuted ? `取消静音：${name}` : `一键闭麦：${name}`;
  });

  const mixerTooltip = $derived.by(() => {
    if (totalAppCount <= 0) return "打开多媒体控制";
    if (customAppCount > 0) {
      return `打开多媒体控制（自定义路由 ${customAppCount} 个 / 活跃应用 ${totalAppCount} 个）`;
    }
    return `打开多媒体控制（活跃应用 ${totalAppCount} 个）`;
  });

  async function flushPopoverHeight() {
    await tick();
    if (!rootPanelEl || BROWSER_MOCK) return;
    let needed = 340;
    if (showOnboarding) {
      needed = Math.max(410, rootPanelEl.scrollHeight + 8);
    } else if (headerEl && contentEl && footerEl) {
      const rootStyle = window.getComputedStyle(rootPanelEl);
      const padY =
        (parseFloat(rootStyle.paddingTop) || 0) + (parseFloat(rootStyle.paddingBottom) || 0);
      const rowGap = parseFloat(rootStyle.rowGap || rootStyle.gap) || 0;
      const contentH = Math.max(
        contentEl.offsetHeight,
        contentEl.scrollHeight,
        contentEl.getBoundingClientRect().height,
      );
      const chromeH =
        headerEl.getBoundingClientRect().height +
        footerEl.getBoundingClientRect().height +
        padY +
        rowGap * 2 +
        4; // 含外框边线与亚像素舍入余量，确保设备全部展开时不出现伪滚动条
      needed = Math.ceil(chromeH + contentH);
    }
    // 不在前端限制最大高度，完整上报所需高度；仅由后端按当前屏幕工作区高度防超屏
    const target = Math.max(200, needed);
    if (Math.abs(target - lastSentHeight) < 1) return;
    lastSentHeight = target;
    void api
      .setPopoverHeight(target)
      .then(() => schedulePopoverScroll())
      .catch(() => {});
  }

  function syncPopoverHeight() {
    if (BROWSER_MOCK) return;
    window.clearTimeout(heightSyncTimer);
    heightSyncTimer = window.setTimeout(() => {
      void flushPopoverHeight();
    }, 55);
  }

  async function refreshAll() {
    const seq = ++refreshSeq;
    try {
      const [snap, sup, mx, bt, cfg] = await Promise.all([
        api.getPopoverMixerSnapshot(),
        api.probeSystemAudio().catch(() => null),
        api.getMatrixStatus().catch(() => null),
        api.getBtSinkStatus().catch(() => null),
        api.getAppSettings().catch(() => null),
      ]);

      if (seq !== refreshSeq) return;
      ungroupedBluetooth = snap.ungrouped_bluetooth ?? null;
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
    void api
      .onboardingCompleted()
      .then((done) => {
        showOnboarding = !done;
        syncPopoverHeight();
      })
      .catch(() => {});

    const ro = new ResizeObserver(() => {
      if (!BROWSER_MOCK && !visible()) return;
      syncPopoverHeight();
      schedulePopoverScroll();
    });
    if (mainScrollEl) ro.observe(mainScrollEl);
    if (contentEl) ro.observe(contentEl);
    if (headerEl) ro.observe(headerEl);
    if (footerEl) ro.observe(footerEl);

    if (BROWSER_MOCK) {
      void refreshAll();
      return () => {
        ro.disconnect();
        if (popScrollRaf !== null) window.cancelAnimationFrame(popScrollRaf);
      };
    }

    if (visible()) {
      void refreshAll();
    }
    schedulePopoverScroll();

    const offEvents = subscribeTauriEvents([
      [
        "routes-updated",
        () => {
          if (!visible()) return;
          void refreshAll();
        },
      ],
      [
        "apps-updated",
        () => {
          if (!visible()) return;
          void refreshAll();
        },
      ],
      [
        "settings-updated",
        () => {
          if (!visible()) return;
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
          if (!visible()) return;
          if (payload && typeof payload === "object" && "adapter" in payload) {
            const previous = btStatus?.connected_device_id;
            btStatus = payload as BluetoothSinkStatus;
            if (previous !== btStatus.connected_device_id) {
              ungroupedBluetooth = null;
              void refreshAll();
            }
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
        // 每次重新弹出时重置缓存高度，确保切换显示器或分辨率后仍按新工作区重算
        lastSentHeight = 0;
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
    return gatedInterval(async () => {
      try {
        ingestMeterFrame(await api.pollMeter());
      } catch {
        /* 跳过单帧异常 */
      }
    }, POLL_MS);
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
    if (ungroupedBluetooth?.hash === hash) ungroupedBluetooth.session_volume = value;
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
    if (ungroupedBluetooth?.hash === hash) ungroupedBluetooth.session_muted = nextMuted;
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
      } else if (btStatus.overall_state === "connecting") {
        const connectingDev = btStatus.devices.find((d) => d.state === "connecting");
        if (connectingDev) {
          btStatus = await api.disconnectBtSinkDevice(connectingDev.id);
        } else {
          btStatus = await api.setBtSinkActive(false);
        }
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
      class="flex w-full shrink-0 items-center justify-between gap-2 px-1 py-0.5"
      data-testid="popover-status-bar"
    >
      <div class="flex min-w-0 flex-1 items-center gap-2 text-[length:var(--text-xs)] font-medium">
        <BrandMark variant={brandIcon} size={16} />
        <span
          class="truncate"
          style:color={traySummary.tone === "warn"
            ? "var(--color-warning-text)"
            : traySummary.tone === "muted"
              ? "var(--text-tertiary)"
              : "var(--text-secondary)"}
        >
          {traySummary.label}
        </span>
      </div>

      {#if isBtStreaming}
        <span
          class="flex shrink-0 items-center gap-1 text-[length:var(--text-2xs)] font-medium"
          style:color="var(--color-success-text)"
          title={`蓝牙音频已连接：${btStatus?.connected_device_name || "已连接设备"}`}
        >
          <span class="h-1.5 w-1.5 rounded-full" style:background="var(--color-success)"></span>
          <UiIcon name="bluetooth" size={11} />
        </span>
      {/if}
    </header>

    <!-- 全设备与应用分组主区：保持 [data-testid="main-panel"] > main 直接子节点结构 -->
    <main class="relative flex min-h-0 flex-1 flex-col overflow-hidden">
      <div
        bind:this={mainScrollEl}
        class="min-h-0 flex-1 overflow-y-auto pb-1.5"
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

            {#if totalAppCount === 0 && !hasBtCard}
              <div
                class="empty-apps-hint flex items-center justify-center gap-1.5 rounded-[var(--radius-md)] px-3 py-2.5 text-[length:var(--text-2xs)] font-medium"
                data-testid="popover-empty-apps"
              >
                <UiIcon name="speaker-wave" size={12} />
                <span>当前暂无活跃的音频应用</span>
              </div>
            {/if}
          {/if}

          {#if hasBtCard && btStatus}
            <PopoverBluetoothCard
              {btStatus}
              {busy}
              outputDeviceName={btStatus.render_endpoint_id ? (bluetoothOutputName ?? "") : systemDefaultOutName}
              session={ungroupedBluetooth}
              onVolume={handleAppVolumeInput}
              onMute={handleToggleAppMute}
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
      class="flex shrink-0 items-center gap-2 border-t pt-2"
      style:border-color="var(--border-subtle)"
      data-testid="popover-footer"
    >
      <button
        type="button"
        class="btn btn-secondary btn-icon-md shrink-0"
        class:mute-btn-solid={defaultInMuted}
        class:mic-btn-live={Boolean(defaultInId && !defaultInMuted)}
        disabled={!defaultInId || busy}
        title={micTooltip}
        aria-label={micTooltip}
        data-testid="popover-quick-mic-mute"
        onclick={() => void handleToggleMicMute()}
      >
        <UiIcon name={defaultInMuted ? "mic-off" : "mic-on"} size={13} />
      </button>

      <button
        type="button"
        class="btn btn-secondary flex-1 justify-center gap-1.5"
        data-testid="btn-open-settings"
        onclick={() => void api.openWorkspace("settings")}
      >
        <UiIcon name="settings" size={13} />
        <span>设置</span>
      </button>

      <button
        type="button"
        class="btn btn-mixer-entry flex-[1.55] justify-center gap-1.5"
        title={mixerTooltip}
        data-testid="btn-open-apps"
        onclick={openAppsWorkspace}
      >
        <UiIcon name="sliders" size={13} />
        <span>多媒体控制</span>
        {#if totalAppCount > 0}
          <span
            class="tnum ml-0.5 rounded-full px-1.5 py-0 text-[length:var(--text-2xs)] font-semibold"
            style:background="var(--color-accent-soft)"
            style:color="var(--color-accent-text)"
          >
            {totalAppCount}
          </span>
        {/if}
      </button>
    </footer>
  {/if}
</div>

<style>
  /* 开麦态用柔和语义绿图标与极轻底色表达，消除紧贴边缘的“未读绿点”歧义 */
  .mic-btn-live {
    color: var(--color-success-text);
  }
  .mic-btn-live:hover:not(:disabled) {
    color: var(--color-success-text);
  }

  /* 底部多媒体控制降权为轻量浅蓝次级入口，避免高饱和实心纯蓝块抢戏 */
  .btn-mixer-entry {
    background: var(--color-accent-softer);
    border-color: var(--border-info);
    color: var(--color-accent-text);
    box-shadow: none;
  }
  .btn-mixer-entry:hover:not(:disabled) {
    background: var(--color-accent-soft);
    border-color: var(--selected-border);
    color: var(--color-accent-text);
  }

  .empty-apps-hint {
    background: var(--surface-inset);
    border: 1px solid var(--border-subtle);
    color: var(--text-tertiary);
  }
</style>
