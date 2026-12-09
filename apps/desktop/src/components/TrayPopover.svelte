<script lang="ts">
  /**
   * 极简托盘声音面板（380px 定宽，替代 Windows 原生声音控制面板）。
   */
  import { onMount, tick } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    BluetoothSinkStatus,
    MatrixStatus,
    MicChainStatus,
    PhysicalDevice,
    SystemAudioSupport,
  } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import { gatedInterval, onVisibilityChange, visible } from "../lib/ticker";
  import { createLatestUpdater } from "../lib/utils/debounce";
  import { shortDeviceName } from "../lib/utils/format";
  import Onboarding from "./Onboarding.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import StatusBadgeIcon from "./icons/StatusBadgeIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";
  import PopoverBluetoothCard from "./popover/PopoverBluetoothCard.svelte";
  import PopoverMicCard from "./popover/PopoverMicCard.svelte";
  import PopoverOutputCard from "./popover/PopoverOutputCard.svelte";

  let showOnboarding = $state(false);
  let outputs = $state<PhysicalDevice[]>([]);
  let inputs = $state<PhysicalDevice[]>([]);

  let systemDefaultOutId = $state<string | null>(null);
  let selectedOutId = $state<string | null>(null);
  let defInId = $state<string | null>(null);

  let outVolume = $state(0.8);
  let outMuted = $state(false);
  let inVolume = $state(0.85);
  let inMuted = $state(false);
  let sysAudio = $state<SystemAudioSupport | null>(null);
  let actionError = $state<string | null>(null);
  let busy = $state(false);

  let denoiseOn = $state(false);
  let denoiseMix = $state(100);
  let micChain = $state<MicChainStatus | null>(null);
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

  const systemDefaultOutName = $derived(
    outputs.find((o) => o.endpoint_id === systemDefaultOutId)?.friendly_name ?? "",
  );
  const selectedOutIsSystemDefault = $derived(
    Boolean(selectedOutId && systemDefaultOutId && selectedOutId === systemDefaultOutId),
  );

  const traySummary = $derived.by(() => {
    const defShort = systemDefaultOutName ? shortDeviceName(systemDefaultOutName) : "未检测到输出";
    if (outMuted && selectedOutIsSystemDefault) {
      return { label: `当前输出已静音 · ${defShort}`, tone: "muted" as const, kind: "muted" as const };
    }
    if (matrixStatus?.outputs.some((o) => o.state === "failed")) {
      return { label: `部分设备正在重连 · 默认 ${defShort}`, tone: "warn" as const, kind: "heal" as const };
    }
    if (experimentalBtSink && btStatus?.overall_state === "streaming" && btStatus.connected_device_name) {
      return {
        label: `蓝牙播放中 · ${btStatus.connected_device_name}`,
        tone: "active" as const,
        kind: "active" as const,
      };
    }
    if (customAppCount > 0 && matrixStatus && matrixStatus.outputs.length > 0) {
      return { label: `默认 ${defShort} · ${customAppCount} 项独立多路输出`, tone: "active" as const, kind: "active" as const };
    }
    return { label: `默认输出 · ${defShort}`, tone: "idle" as const, kind: "idle" as const };
  });

  let heightSyncTimer: number | undefined;
  let lastSentHeight = 0;

  const outVolUpdater = createLatestUpdater<number>(80, async (v) => {
    if (!selectedOutId) return;
    try {
      outVolume = await api.setEndpointVolume(selectedOutId, v);
    } catch (err) {
      actionError = String(err);
    }
  });

  const inVolUpdater = createLatestUpdater<number>(80, async (v) => {
    if (!defInId) return;
    try {
      inVolume = await api.setEndpointVolume(defInId, v);
    } catch (err) {
      actionError = String(err);
    }
  });

  async function flushPopoverHeight() {
    await tick();
    if (!rootPanelEl || BROWSER_MOCK) return;
    let needed = 380;
    if (showOnboarding) {
      needed = Math.max(410, rootPanelEl.scrollHeight + 8);
    } else if (headerEl && contentEl && footerEl) {
      needed = Math.ceil(headerEl.offsetHeight + contentEl.offsetHeight + footerEl.offsetHeight + 44);
    }
    const target = Math.max(280, Math.min(560, needed));
    if (Math.abs(target - lastSentHeight) < 1) return;
    lastSentHeight = target;
    void api.setPopoverHeight(target);
  }

  function syncPopoverHeight() {
    if (BROWSER_MOCK) return;
    window.clearTimeout(heightSyncTimer);
    heightSyncTimer = window.setTimeout(() => {
      void flushPopoverHeight();
    }, 60);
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
    let dirtyCounts = false;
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
            dirtyCounts = true;
            return;
          }
          void api
            .getPopoverAppCounts()
            .then((c) => {
              totalAppCount = c.total;
              customAppCount = c.custom;
            })
            .catch(() => {});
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
      if (v && dirtyRefresh) {
        dirtyRefresh = false;
        dirtyCounts = false;
        void refreshAll();
      } else if (v && dirtyCounts) {
        dirtyCounts = false;
        void api
          .getPopoverAppCounts()
          .then((c) => {
            totalAppCount = c.total;
            customAppCount = c.custom;
          })
          .catch(() => {});
      } else if (v) {
        syncPopoverHeight();
      }
    });

    return () => {
      ro.disconnect();
      window.clearTimeout(heightSyncTimer);
      if (popScrollRaf !== null) window.cancelAnimationFrame(popScrollRaf);
      outVolUpdater.cancel();
      inVolUpdater.cancel();
      offVis();
      offEvents();
    };
  });

  async function refreshAll() {
    try {
      const [outs, ins, defOut, defIn, sup, dsp, counts, mx, micSt, bt, cfg] = await Promise.all([
        api.listPhysicalOutputs(),
        api.listPhysicalInputs(),
        api.getDefaultOutput(),
        api.getDefaultInput(),
        api.probeSystemAudio(),
        api.getDspSettings().catch(() => null),
        api.getPopoverAppCounts().catch(() => ({ total: 0, custom: 0 })),
        api.getMatrixStatus().catch(() => null),
        api.getMicChainStatus().catch(() => null),
        api.getBtSinkStatus().catch(() => null),
        api.getAppSettings().catch(() => null),
      ]);
      if (bt) btStatus = bt;
      if (cfg) experimentalBtSink = cfg.experimental_bt_sink;

      outputs = outs;
      inputs = ins;
      const resolvedDefOut = outs.some((o) => o.endpoint_id === defOut)
        ? defOut
        : (outs[0]?.endpoint_id ?? null);
      systemDefaultOutId = resolvedDefOut;

      if (!selectedOutId || !outs.some((o) => o.endpoint_id === selectedOutId)) {
        selectedOutId = resolvedDefOut;
      }

      defInId = ins.some((i) => i.endpoint_id === defIn) ? defIn : (ins[0]?.endpoint_id ?? null);
      sysAudio = sup;
      totalAppCount = counts.total;
      customAppCount = counts.custom;
      matrixStatus = mx;
      micChain = micSt;

      if (dsp) {
        denoiseOn = dsp.denoise_enabled;
        denoiseMix = dsp.denoise_mix;
      }

      if (selectedOutId) {
        outVolume = await api.getEndpointVolume(selectedOutId).catch(() => outVolume);
        outMuted = await api.getEndpointMute(selectedOutId).catch(() => outMuted);
      }
      if (defInId) {
        inVolume = await api.getEndpointVolume(defInId).catch(() => inVolume);
        inMuted = await api.getEndpointMute(defInId).catch(() => inMuted);
      }
      void api.setMeterFocus(selectedOutId, defInId).catch(() => {});
    } catch (e) {
      actionError = String(e);
    } finally {
      syncPopoverHeight();
    }
  }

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
      if (showOnboarding) return;
      try {
        const [counts, mx, dsp, micSt, defOut] = await Promise.all([
          api.getPopoverAppCounts(),
          api.getMatrixStatus(),
          api.getDspSettings(),
          api.getMicChainStatus(),
          api.getDefaultOutput().catch(() => systemDefaultOutId),
        ]);
        totalAppCount = counts.total;
        customAppCount = counts.custom;
        matrixStatus = mx;
        denoiseOn = dsp.denoise_enabled;
        denoiseMix = dsp.denoise_mix;
        micChain = micSt;
        if (defOut && outputs.some((o) => o.endpoint_id === defOut)) {
          systemDefaultOutId = defOut;
        }
      } catch {
        /* ignore */
      }
    }, 2000);
  });

  async function onPreviewSelectOut(id: string) {
    if (!id || busy) return;
    selectedOutId = id;
    actionError = null;
    try {
      outVolume = await api.getEndpointVolume(id).catch(() => outVolume);
      outMuted = await api.getEndpointMute(id).catch(() => outMuted);
      await api.setMeterFocus(id, defInId).catch(() => {});
    } catch (e) {
      actionError = String(e);
    }
  }

  async function onConfirmSetDefaultOut() {
    if (!selectedOutId || selectedOutIsSystemDefault || busy) return;
    busy = true;
    actionError = null;
    try {
      const actual = await api.setDefaultOutput(selectedOutId);
      systemDefaultOutId = actual;
      selectedOutId = actual;
      outVolume = await api.getEndpointVolume(actual).catch(() => outVolume);
      outMuted = await api.getEndpointMute(actual).catch(() => outMuted);
      outputs = await api.listPhysicalOutputs().catch(() => outputs);
      await api.setMeterFocus(actual, defInId).catch(() => {});
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  async function onPickDefaultIn(id: string) {
    if (!id || busy) return;
    busy = true;
    actionError = null;
    try {
      const actual = await api.setDefaultInput(id);
      defInId = actual;
      inVolume = await api.getEndpointVolume(actual).catch(() => inVolume);
      inMuted = await api.getEndpointMute(actual).catch(() => inMuted);
      inputs = await api.listPhysicalInputs().catch(() => inputs);
      await api.setMeterFocus(selectedOutId, actual).catch(() => {});
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  function onOutVolChange(v: number) {
    outVolume = v;
    outVolUpdater.scheduleTrailing(v);
  }

  function onOutVolCommit(v: number) {
    outVolume = v;
    outVolUpdater.commitNow(v);
    if (selectedOutId && !outMuted && v > 0.005) {
      void api.playVolumePreviewTone(selectedOutId).catch(() => {});
    }
  }

  async function onToggleOutMute() {
    if (!selectedOutId || busy) return;
    busy = true;
    actionError = null;
    try {
      outMuted = await api.setEndpointMute(selectedOutId, !outMuted);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  function onInVolChange(v: number) {
    inVolume = v;
    inVolUpdater.scheduleTrailing(v);
  }

  async function onToggleInMute() {
    if (!defInId || busy) return;
    busy = true;
    actionError = null;
    try {
      inMuted = await api.setEndpointMute(defInId, !inMuted);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  async function onToggleDenoise() {
    const next = !denoiseOn;
    denoiseOn = next;
    try {
      const updated = await api.setDenoise(next, denoiseMix > 0 ? denoiseMix : 100);
      denoiseOn = updated.denoise_enabled;
      denoiseMix = updated.denoise_mix;
      micChain = await api.getMicChainStatus().catch(() => null);
    } catch (e) {
      denoiseOn = !next;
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
</script>

<div
  bind:this={rootPanelEl}
  class="flex h-full w-full flex-col gap-2.5 px-3.5 py-3 select-none"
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
      class="flex w-full shrink-0 items-center"
      data-testid="popover-status-bar"
    >
      <div
        class="flex w-full min-w-0 items-center gap-2 rounded-full px-3 py-1.5 text-[length:var(--text-xs)] font-medium
          {customAppCount > 0 ? 'justify-between' : 'justify-center'}
          {traySummary.tone === 'active'
            ? 'notice-ok notice-ok-text'
            : traySummary.tone === 'warn'
              ? 'notice-warn notice-warn-text'
              : 'chip-neutral'}"
      >
        <div class="flex min-w-0 items-center gap-1.5">
          <StatusBadgeIcon status={traySummary.kind} size={11} class="shrink-0" />
          <span class="truncate">{traySummary.label}</span>
        </div>

        {#if customAppCount > 0}
          <span class="tnum shrink-0 chip chip-accent">
            {customAppCount} 路分流
          </span>
        {/if}
      </div>
    </header>

    <!-- 核心双设备卡：保持 [data-testid="main-panel"] > main 直接子节点结构 -->
    <main class="relative flex min-h-0 flex-1 flex-col overflow-hidden">
      <div
        bind:this={mainScrollEl}
        class="min-h-0 flex-1 overflow-y-auto"
        onscroll={schedulePopoverScroll}
      >
      <div bind:this={contentEl} class="flex flex-col gap-2.5">
        {#if sysAudio && !sysAudio.available && sysAudio.reason}
          <AlertBanner kind="warn" variant="notice" text={sysAudio.reason} />
        {/if}

        <PopoverOutputCard
          {outputs}
          {systemDefaultOutId}
          {selectedOutId}
          {outVolume}
          {outMuted}
          {sysAudio}
          {busy}
          {onPreviewSelectOut}
          {onConfirmSetDefaultOut}
          {onToggleOutMute}
          {onOutVolChange}
          {onOutVolCommit}
        />

        <PopoverMicCard
          {inputs}
          {defInId}
          {inVolume}
          {inMuted}
          {denoiseOn}
          {denoiseMix}
          {micChain}
          {sysAudio}
          {busy}
          {onPickDefaultIn}
          {onToggleDenoise}
          {onToggleInMute}
          {onInVolChange}
        />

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
      class="flex shrink-0 items-center justify-between gap-2"
      data-testid="popover-footer"
    >
      <button
        type="button"
        class="btn btn-secondary flex-1 justify-center gap-1.5 py-2"
        data-testid="btn-open-settings"
        onclick={() => void api.openWorkspace("settings")}
      >
        <UiIcon name="settings" size={13} />
        <span>设置</span>
      </button>

      <button
        type="button"
        class="btn btn-primary flex-[1.45] justify-center gap-1.5 py-2"
        data-testid="btn-open-apps"
        onclick={() => void api.openWorkspace("apps")}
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
