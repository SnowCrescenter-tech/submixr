<script lang="ts">
  import { platform } from "../lib/platform";
  /**
   * 托盘左键音量控制浮窗（380px 定宽）：
   * 直接平铺展示全部在线物理输出设备与下挂应用单行 Logo+音量/电平条，
   * 无需切设备下拉菜单；底部集成极简闭麦快捷按钮、设置入口与多媒体控制入口。
   */
  import { applyTargetVolumeEvent, branchKey, createVolumeUpdater, splitBranchKey } from "../lib/utils/volume";
  import { onDestroy, onMount, tick } from "svelte";
  import { isCurrentSource } from "../lib/domain/bluetoothSource";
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
  const mutingEndpoints = new Set<string>();

  function recoverVolume(error: unknown) {
    actionError = `音量调整失败：${String(error)}`;
    void refreshAll();
  }

  const deviceVolume = createVolumeUpdater<string>(
    (id, value) => api.setEndpointVolume(id, value),
    recoverVolume,
    (id, actual, committed) => {
      const group = deviceGroups.find((item) => item.endpoint_id === id);
      if (!group) return;
      group.volume = actual;
      if (committed && !group.muted && actual > 0.005 && visible()) {
        void api.playVolumePreviewTone(id).catch(() => {});
      }
    },
  );
  const appVolume = createVolumeUpdater<number>(
    (hash, value) => api.setSessionVolume(hash, value),
    recoverVolume,
  );
  const appMute = createVolumeUpdater<number>(
    (hash, value) => api.setSessionMute(hash, Boolean(value)),
    recoverVolume,
  );
  const branchVolume = createVolumeUpdater<string>(
    (key, value) => {
      const [exe, id] = splitBranchKey(key);
      return api.setAppTargetGain(exe, id, value);
    },
    recoverVolume,
  );
  const branchMute = createVolumeUpdater<string>(
    (key, muted) => {
      const [exe, id] = splitBranchKey(key);
      return api.setAppTargetMute(exe, id, Boolean(muted));
    },
    recoverVolume,
  );

  function applyPeerVolume(payload: unknown) {
    if (!payload || typeof payload !== "object") return;
    const { exe, endpoint, gain, muted, hash, volume } = payload as Record<string, unknown>;
    if (typeof exe === "string" && typeof endpoint === "string") {
      const key = branchKey(exe, endpoint);
      if (typeof gain === "number" && !branchVolume.acceptRemote(key, gain)) return;
      if (typeof muted === "boolean" && !branchMute.acceptRemote(key, Number(muted))) return;
    } else if (typeof hash === "number") {
      if (typeof volume === "number" && !appVolume.acceptRemote(hash, volume)) return;
      if (typeof muted === "boolean" && !appMute.acceptRemote(hash, Number(muted))) return;
    }
    for (const group of deviceGroups) applyTargetVolumeEvent(group.apps, payload);
    if (ungroupedBluetooth) applyTargetVolumeEvent([ungroupedBluetooth], payload);
  }

  function updateBranch(exe: string, endpoint: string, gain: number, commit: boolean) {
    const key = branchKey(exe, endpoint);
    for (const group of deviceGroups) applyTargetVolumeEvent(group.apps, { exe, endpoint, gain });
    if (commit) branchVolume.commitNow(key, gain);
    else branchVolume.scheduleThrottled(key, gain);
  }

  function toggleBranch(exe: string, endpoint: string, muted: boolean) {
    for (const group of deviceGroups) applyTargetVolumeEvent(group.apps, { exe, endpoint, muted });
    branchMute.commitNow(branchKey(exe, endpoint), Number(muted));
  }

  onDestroy(() => {
    deviceVolume.dispose();
    appVolume.dispose();
    appMute.dispose();
    branchVolume.dispose();
    branchMute.dispose();
  });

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
    Boolean(experimentalBtSink && btStatus && (btStatus.active || btStatus.overall_state === "streaming"
      || btStatus.overall_state === "error" || btStatus.overall_state === "unavailable")),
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
      const obPanel = rootPanelEl.querySelector<HTMLElement>('[data-testid="onboarding-panel"]');
      const obScroll = obPanel?.querySelector<HTMLElement>(".ob-scroll");
      const rootStyle = window.getComputedStyle(rootPanelEl);
      const padY =
        (parseFloat(rootStyle.paddingTop) || 0) + (parseFloat(rootStyle.paddingBottom) || 0);
      if (obPanel && obScroll) {
        const chromeH = obPanel.offsetHeight - obScroll.clientHeight;
        needed = Math.max(410, Math.ceil(padY + chromeH + obScroll.scrollHeight + 8));
      } else {
        needed = Math.max(410, rootPanelEl.scrollHeight + 8);
      }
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
    const deviceOverride = deviceVolume.beginRead();
    const appOverride = appVolume.beginRead();
    const appMuteOverride = appMute.beginRead();
    const gainOverride = branchVolume.beginRead();
    const muteOverride = branchMute.beginRead();
    try {
      const [snap, sup, mx, bt, cfg] = await Promise.all([
        api.getPopoverMixerSnapshot(),
        api.probeSystemAudio().catch(() => null),
        api.getMatrixStatus().catch(() => null),
        platform.bluetoothSink ? api.getBtSinkStatus().catch(() => null) : null,
        api.getAppSettings().catch(() => null),
      ]);

      if (seq !== refreshSeq) return;
      // 后台刷新可能早于本次拖动写入，保留各自尚未确认的音量。
      for (const group of snap.device_groups) {
        group.apps = group.apps.filter((row) => !row.is_bluetooth || isCurrentSource(row, bt));
        group.volume = deviceOverride(group.endpoint_id) ?? group.volume;
        for (const app of group.apps) {
          app.session_volume = appOverride(app.hash) ?? app.session_volume;
          const sessionMuted = appMuteOverride(app.hash);
          if (sessionMuted !== undefined) app.session_muted = Boolean(sessionMuted);
          for (const target of app.effective_targets) {
            if (!target.independent) continue;
            const key = branchKey(app.exe_name, target.endpoint_id);
            target.gain = gainOverride(key) ?? target.gain;
            const muted = muteOverride(key);
            if (muted !== undefined) target.muted = Boolean(muted);
          }
        }
      }
      const candidate = snap.ungrouped_bluetooth ?? null;
      ungroupedBluetooth = isCurrentSource(candidate, bt) ? candidate : null;
      if (ungroupedBluetooth) {
        ungroupedBluetooth.session_volume =
          appOverride(ungroupedBluetooth.hash) ?? ungroupedBluetooth.session_volume;
        const sessionMuted = appMuteOverride(ungroupedBluetooth.hash);
        if (sessionMuted !== undefined) ungroupedBluetooth.session_muted = Boolean(sessionMuted);
      }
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
      if (cfg) experimentalBtSink = platform.bluetoothSink && cfg.experimental_bt_sink;

      const nextFocus =
        focusedOutId && snap.device_groups.some((g) => g.endpoint_id === focusedOutId)
          ? focusedOutId
          : (snap.default_output_id ?? snap.device_groups[0]?.endpoint_id ?? null);
      if (nextFocus !== focusedOutId) {
        focusedOutId = nextFocus;
      }
      void api.setMeterFocus(nextFocus, null).catch(() => {});
    } catch (e) {
      if (seq === refreshSeq) actionError = String(e);
    } finally {
      if (seq === refreshSeq) {
        deviceVolume.endRead();
        appVolume.endRead();
        appMute.endRead();
        branchVolume.endRead();
        branchMute.endRead();
      }
      syncPopoverHeight();
      schedulePopoverScroll();
    }
  }

  // 响应式绑定 ResizeObserver，确保从引导页切换步骤或切回主面板时均持续观测当前挂载节点
  $effect(() => {
    const targets = [rootPanelEl, mainScrollEl, contentEl, headerEl, footerEl].filter(
      (el): el is HTMLElement => Boolean(el),
    );
    if (targets.length === 0) return;
    const ro = new ResizeObserver(() => {
      if (!BROWSER_MOCK && !visible()) return;
      syncPopoverHeight();
      schedulePopoverScroll();
    });
    for (const el of targets) ro.observe(el);
    return () => ro.disconnect();
  });

  onMount(() => {
    void api
      .onboardingCompleted()
      .then((done) => {
        showOnboarding = !done;
        syncPopoverHeight();
      })
      .catch(() => {});

    if (visible() || BROWSER_MOCK) {
      void refreshAll();
    }
    schedulePopoverScroll();

    // 一次场景切换会连续发出三类通知。快照已包含设置，合并后无需再次查询。
    let refreshTimer: number | undefined;
    let needsSnapshot = false;
    let settingsRevision = 0;
    function queueRefresh(full: boolean) {
      if (!visible() && !BROWSER_MOCK) return;
      needsSnapshot ||= full;
      const revision = ++settingsRevision;
      if (refreshTimer !== undefined) window.clearTimeout(refreshTimer);
      refreshTimer = window.setTimeout(() => {
        refreshTimer = undefined;
        const snapshot = needsSnapshot;
        needsSnapshot = false;
        if (!visible() && !BROWSER_MOCK) return;
        if (snapshot) {
          void refreshAll();
          return;
        }
        const seq = refreshSeq;
        void api.getAppSettings().then((s) => {
          if (revision !== settingsRevision || seq !== refreshSeq) return;
          experimentalBtSink = platform.bluetoothSink && s.experimental_bt_sink;
          syncPopoverHeight();
        }).catch(() => {});
      }, 16);
    }

    const offEvents = subscribeTauriEvents([
      ["target-volume-updated", applyPeerVolume],
      ["routes-updated", () => queueRefresh(true)],
      ["apps-updated", () => queueRefresh(true)],
      ["settings-updated", () => queueRefresh(false)],
      [
        "bt-sink-updated",
        (payload) => {
          if (!platform.bluetoothSink) return;
          if (!visible() && !BROWSER_MOCK) return;
          if (payload && typeof payload === "object" && "adapter" in payload) {
            const previous = btStatus?.connected_device_id;
            const previousOutput = btStatus?.render_endpoint_id;
            btStatus = payload as BluetoothSinkStatus;
            if (previous !== btStatus.connected_device_id || previousOutput !== btStatus.render_endpoint_id) {
              ungroupedBluetooth = null;
              for (const group of deviceGroups) group.apps = group.apps.filter((app) => !app.is_bluetooth);
              void refreshAll();
            }
            syncPopoverHeight();
          } else {
            const seq = refreshSeq;
            void api
              .getBtSinkStatus()
              .then((s) => {
                if (seq !== refreshSeq) return;
                btStatus = s;
                syncPopoverHeight();
              })
              .catch(() => {});
          }
        },
      ],
    ]);

    const offVis = onVisibilityChange((v) => {
      if (!v) {
        deviceVolume.flushAll();
        appVolume.flushAll();
        branchVolume.flushAll();
        branchMute.flushAll();
      } else {
        // 每次重新弹出时重置缓存高度，确保切换显示器或分辨率后仍按新工作区重算
        lastSentHeight = 0;
        void refreshAll();
      }
    });

    return () => {
      settingsRevision++;
      window.clearTimeout(refreshTimer);
      window.clearTimeout(heightSyncTimer);
      if (popScrollRaf !== null) window.cancelAnimationFrame(popScrollRaf);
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
    const group = deviceGroups.find((item) => item.endpoint_id === endpointId);
    if (group) group.volume = value;
    deviceVolume.scheduleThrottled(endpointId, value);
  }

  async function handleToggleDeviceMute(endpointId: string) {
    const target = deviceGroups.find((g) => g.endpoint_id === endpointId);
    if (!target || busy || mutingEndpoints.has(endpointId)) return;
    mutingEndpoints.add(endpointId);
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
    } finally {
      mutingEndpoints.delete(endpointId);
    }
  }

  function handleAppVolumeInput(hash: number, value: number) {
    if (ungroupedBluetooth?.hash === hash) ungroupedBluetooth.session_volume = value;
    for (const group of deviceGroups) {
      const item = group.apps.find((app) => app.hash === hash);
      if (item) item.session_volume = value;
    }
    appVolume.scheduleThrottled(hash, value);
  }

  function handleToggleAppMute(hash: number, nextMuted: boolean) {
    if (ungroupedBluetooth?.hash === hash) ungroupedBluetooth.session_muted = nextMuted;
    for (const group of deviceGroups) {
      applyTargetVolumeEvent(group.apps, { hash, muted: nextMuted });
    }
    appMute.commitNow(hash, Number(nextMuted));
  }

  async function handleToggleMicMute() {
    if (!defaultInId || busy || mutingEndpoints.has(defaultInId)) return;
    const targetId = defaultInId;
    mutingEndpoints.add(targetId);
    const next = !defaultInMuted;
    defaultInMuted = next;
    try {
      defaultInMuted = await api.setEndpointMute(targetId, next);
    } catch (e) {
      defaultInMuted = !next;
      actionError = String(e);
    } finally {
      mutingEndpoints.delete(targetId);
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
      await refreshAll();
      syncPopoverHeight();
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  function openAppsWorkspace(exeName?: string, bluetooth?: boolean) {
    if (bluetooth && experimentalBtSink) {
      void api.openWorkspace("bluetooth");
      return;
    }
    const cleanExe = exeName?.trim();
    void api.openWorkspace(cleanExe ? `apps:${cleanExe}` : "apps");
  }
</script>

<div
  bind:this={rootPanelEl}
  class="flex h-full w-full flex-col gap-2 px-3 py-2.5 select-none"
  data-testid="main-panel"
>
  {#if showOnboarding}
    <Onboarding
      onLayoutChanged={syncPopoverHeight}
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
          title={traySummary.label}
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
                onDeviceVolumeCommit={deviceVolume.commitNow}
                onToggleDeviceMute={(id) => void handleToggleDeviceMute(id)}
                onAppVolumeInput={handleAppVolumeInput}
                onAppVolumeCommit={appVolume.commitNow}
                onBranchVolume={updateBranch}
                onBranchMute={toggleBranch}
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
              onVolumeCommit={appVolume.commitNow}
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
        aria-pressed={defaultInMuted}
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
        onclick={() => openAppsWorkspace()}
      >
        <UiIcon name="sliders" size={13} />
        <span>多媒体控制</span>
        {#if totalAppCount > 0}
          <span
            class="tnum ml-0.5 rounded-full px-1.5 py-0 text-[length:var(--text-2xs)] font-semibold"
            aria-label="当前 {totalAppCount} 个活跃应用"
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
