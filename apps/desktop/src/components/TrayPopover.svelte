<script lang="ts">
  /**
   * 极简托盘声音面板（380px 定宽，替代 Windows 原生声音控制面板）。
   *
   * 设计结构：
   * 1. 顶部精简状态条：仅保留当前输出状态摘要（无冗余品牌标题与主题按钮，全局与设置同步）
   * 2. 输出设备卡：SelectMenu 预览切换物理输出设备 + 「设为默认 / 当前默认」独立控制 + 静音 & 响度融合音量滑块
   * 3. 麦克风卡：SelectMenu 选物理麦 + 集成 AI 降噪开关 + 静音 & 响度融合音量滑块
   * 4. 底部主导航：左「设置」| 右「多媒体控制」
   */
  import { onMount, tick } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    PhysicalDevice,
    SystemAudioSupport,
    MicChainStatus,
    MatrixStatus,
  } from "../lib/api";
  import { gatedInterval, onVisibilityChange, visible } from "../lib/ticker";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import MeterSlider from "./MeterSlider.svelte";
  import Onboarding from "./Onboarding.svelte";
  import SelectMenu from "./SelectMenu.svelte";
  import type { SelectOption } from "./SelectMenu.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import StatusBadgeIcon from "./icons/StatusBadgeIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  let showOnboarding = $state(false);

  let outputs = $state<PhysicalDevice[]>([]);
  let inputs = $state<PhysicalDevice[]>([]);

  // 系统真实默认输出 ID vs 托盘当前预览/调节的输出设备 ID（两者解耦）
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

  // 麦克风 AI 降噪直连开关状态
  let denoiseOn = $state(false);
  let denoiseMix = $state(100);
  let micChain = $state<MicChainStatus | null>(null);
  let customAppCount = $state(0);
  let totalAppCount = $state(0);
  let matrixStatus = $state<MatrixStatus | null>(null);

  let rootPanelEl: HTMLElement | undefined = $state();
  let headerEl: HTMLElement | undefined = $state();
  let mainEl: HTMLElement | undefined = $state();
  let contentEl: HTMLElement | undefined = $state();
  let footerEl: HTMLElement | undefined = $state();

  function shortDeviceName(full: string): string {
    const idx = full.indexOf("(");
    return idx > 1 ? full.slice(0, idx).trim() : full;
  }

  const systemDefaultOutName = $derived(
    outputs.find((o) => o.endpoint_id === systemDefaultOutId)?.friendly_name ?? "",
  );
  const selectedOutIsSystemDefault = $derived(
    Boolean(selectedOutId && systemDefaultOutId && selectedOutId === systemDefaultOutId),
  );

  const outputOptions: SelectOption[] = $derived(
    outputs.map((o) => ({
      value: o.endpoint_id,
      label: o.friendly_name,
      iconKind: inferDeviceKind(o.friendly_name),
      badge: o.endpoint_id === systemDefaultOutId ? "系统默认" : undefined,
    })),
  );

  const inputOptions: SelectOption[] = $derived(
    inputs.map((i) => ({
      value: i.endpoint_id,
      label: i.friendly_name,
      iconKind: inferDeviceKind(i.friendly_name),
      badge: i.is_default ? "系统默认" : undefined,
    })),
  );

  const traySummary = $derived.by(() => {
    const defShort = systemDefaultOutName ? shortDeviceName(systemDefaultOutName) : "未检测到输出";
    if (outMuted && selectedOutIsSystemDefault) {
      return {
        label: `当前输出已静音 · ${defShort}`,
        tone: "muted" as const,
        kind: "muted" as const,
      };
    }
    const failed = matrixStatus?.outputs.some((o) => o.state === "failed");
    if (failed) {
      return {
        label: `部分设备正在重连 · 默认 ${defShort}`,
        tone: "warn" as const,
        kind: "heal" as const,
      };
    }
    if (customAppCount > 0 && matrixStatus && matrixStatus.outputs.length > 0) {
      return {
        label: `默认 ${defShort} · ${customAppCount} 项独立多路输出`,
        tone: "active" as const,
        kind: "active" as const,
      };
    }
    return {
      label: `默认输出 · ${defShort}`,
      tone: "idle" as const,
      kind: "idle" as const,
    };
  });

  let heightSyncTimer: number | undefined;
  let lastSentHeight = 0;

  async function flushPopoverHeight() {
    await tick();
    if (!rootPanelEl || BROWSER_MOCK) return;
    let needed = 380;
    if (showOnboarding) {
      needed = Math.max(410, rootPanelEl.scrollHeight + 8);
    } else if (headerEl && contentEl && footerEl) {
      // 测量非弹性 contentEl 的自然内容高度 + 头部 + 底栏 + 容器上下边距(24)与双gap(20)
      const h =
        headerEl.offsetHeight +
        contentEl.offsetHeight +
        footerEl.offsetHeight +
        44;
      needed = Math.ceil(h);
    }
    const target = Math.max(280, Math.min(560, needed));
    if (Math.abs(target - lastSentHeight) < 1) return;
    lastSentHeight = target;
    void api.setPopoverHeight(target);
  }

  function syncPopoverHeight() {
    if (BROWSER_MOCK) return;
    clearTimeout(heightSyncTimer);
    heightSyncTimer = window.setTimeout(() => {
      void flushPopoverHeight();
    }, 60);
  }

  onMount(() => {
    if (BROWSER_MOCK) return;
    const ro = new ResizeObserver(() => {
      syncPopoverHeight();
    });
    if (contentEl) ro.observe(contentEl);
    if (headerEl) ro.observe(headerEl);
    if (footerEl) ro.observe(footerEl);

    let dirtyRefresh = false;
    let unlistenRoutes: (() => void) | undefined;
    listen("routes-updated", () => {
      if (!visible()) {
        dirtyRefresh = true;
        return;
      }
      void refreshAll();
    })
      .then((fn) => {
        unlistenRoutes = fn;
      })
      .catch(() => {});

    const offVis = onVisibilityChange((v) => {
      if (v && dirtyRefresh) {
        dirtyRefresh = false;
        void refreshAll();
      } else if (v) {
        syncPopoverHeight();
      }
    });

    return () => {
      ro.disconnect();
      clearTimeout(heightSyncTimer);
      clearTimeout(outVolTimer);
      clearTimeout(inVolTimer);
      offVis();
      unlistenRoutes?.();
    };
  });

  async function refreshAll() {
    try {
      const [outs, ins, defOut, defIn, sup, dsp, appList, mx, micSt] = await Promise.all([
        api.listPhysicalOutputs(),
        api.listPhysicalInputs(),
        api.getDefaultOutput(),
        api.getDefaultInput(),
        api.probeSystemAudio(),
        api.getDspSettings().catch(() => null),
        api.listApps().catch(() => []),
        api.getMatrixStatus().catch(() => null),
        api.getMicChainStatus().catch(() => null),
      ]);

      outputs = outs;
      inputs = ins;
      const resolvedDefOut = outs.some((o) => o.endpoint_id === defOut)
        ? defOut
        : (outs[0]?.endpoint_id ?? null);
      systemDefaultOutId = resolvedDefOut;

      // 若之前未选或已离线，回退到系统默认输出；否则保留当前查看的设备以便单独调音或确认设为默认
      if (!selectedOutId || !outs.some((o) => o.endpoint_id === selectedOutId)) {
        selectedOutId = resolvedDefOut;
      }

      defInId = ins.some((i) => i.endpoint_id === defIn) ? defIn : (ins[0]?.endpoint_id ?? null);
      sysAudio = sup;
      totalAppCount = appList.length;
      customAppCount = appList.filter((a) => a.desired_targets.length > 0).length;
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
      void syncPopoverHeight();
    }
  }

  // 启动加载 & 检查持久化引导标志
  $effect(() => {
    void api
      .onboardingCompleted()
      .then((done) => {
        showOnboarding = !done;
        void syncPopoverHeight();
      })
      .catch(() => {});
    void refreshAll();
  });

  // 20Hz 高效二进制电平采样（隐藏时由 Rust 停 rAF 门控零开销）
  $effect(() => {
    return gatedInterval(async () => {
      try {
        ingestMeterFrame(await api.pollMeter());
      } catch {
        /* 跳过单帧异常 */
      }
    }, POLL_MS);
  });

  // 2s 低频设备与活跃应用计数同步（零 WASAPI 重枚举或低频检测）
  $effect(() => {
    return gatedInterval(async () => {
      if (showOnboarding) return;
      try {
        const [appList, mx, dsp, micSt, defOut] = await Promise.all([
          api.listApps(),
          api.getMatrixStatus(),
          api.getDspSettings(),
          api.getMicChainStatus(),
          api.getDefaultOutput().catch(() => systemDefaultOutId),
        ]);
        totalAppCount = appList.length;
        customAppCount = appList.filter((a) => a.desired_targets.length > 0).length;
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

  /** 仅预览/选中该输出设备以调节其音量、静音与观察实时响度，不更改系统默认输出 */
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

  /** 用户主动点击「设为默认」后才将所选设备写为系统默认输出设备 */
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

  let outVolTimer: number | undefined;
  let pendingOutVol = 1;
  function onOutVolChange(v: number) {
    outVolume = v;
    pendingOutVol = v;
    clearTimeout(outVolTimer);
    outVolTimer = window.setTimeout(async () => {
      if (!selectedOutId) return;
      try {
        outVolume = await api.setEndpointVolume(selectedOutId, pendingOutVol);
      } catch (err) {
        actionError = String(err);
      }
    }, 80);
  }

  async function onOutVolCommit(v: number) {
    outVolume = v;
    pendingOutVol = v;
    clearTimeout(outVolTimer);
    if (!selectedOutId) return;
    try {
      outVolume = await api.setEndpointVolume(selectedOutId, v);
    } catch (err) {
      actionError = String(err);
    }
    if (!outMuted && v > 0.005) {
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

  let inVolTimer: number | undefined;
  let pendingInVol = 1;
  function onInVolChange(v: number) {
    inVolume = v;
    pendingInVol = v;
    clearTimeout(inVolTimer);
    inVolTimer = window.setTimeout(async () => {
      if (!defInId) return;
      try {
        inVolume = await api.setEndpointVolume(defInId, pendingInVol);
      } catch (err) {
        actionError = String(err);
      }
    }, 80);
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

  function handleOpenApps() {
    void api.openWorkspace("apps");
  }

  function handleOpenSettings() {
    void api.openWorkspace("settings");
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
        if (openAppsAfter) handleOpenApps();
      }}
      onCancel={() => {
        showOnboarding = false;
        void refreshAll();
      }}
    />
  {:else}
    <!-- 顶部极简全宽状态栏：不再缩在左上角，无分流时舒展居中，有分流时左右呼应 -->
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

    <!-- 核心双设备卡：contentEl 不使用 flex-1，让测高与实际内容严丝合缝 -->
    <main bind:this={mainEl} class="min-h-0 flex-1 overflow-y-auto">
      <div bind:this={contentEl} class="flex flex-col gap-2.5">
      {#if sysAudio && !sysAudio.available && sysAudio.reason}
        <div
          class="rounded-lg px-2.5 py-1.5 text-[length:var(--text-2xs)] leading-snug notice-warn notice-warn-text"
        >
          {sysAudio.reason}
        </div>
      {/if}

      <!-- 卡片 1：音频输出（支持先预览调音，再点「设为默认」切换系统默认输出） -->
      <section class="card p-3" data-testid="popover-output-card">
        <div class="mb-2 flex h-7 items-center justify-between gap-2">
          <div class="flex min-w-0 items-center gap-1.5">
            <UiIcon name="volume-on" size={14} class="text-[var(--color-accent-text)]" />
            <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
              音频输出
            </span>
          </div>

          <button
            type="button"
            class="default-action-btn {selectedOutIsSystemDefault ? 'is-default' : 'is-action'}"
            disabled={!selectedOutId || selectedOutIsSystemDefault || busy}
            data-testid="btn-set-default-out"
            onclick={onConfirmSetDefaultOut}
            title={selectedOutIsSystemDefault
              ? "当前展示设备已是系统默认输出"
              : "将该设备设为 Windows 系统默认输出设备"}
          >
            {#if selectedOutIsSystemDefault}
              <UiIcon name="check" size={11} />
              <span>当前默认</span>
            {:else}
              <span>设为默认</span>
            {/if}
          </button>
        </div>

        <SelectMenu
          options={outputOptions}
          value={selectedOutId}
          disabled={!sysAudio?.available || outputs.length === 0}
          placeholder="未检测到物理输出设备"
          ariaLabel="选择要控制或设为默认的输出设备"
          testId="output-device-select"
          onSelect={onPreviewSelectOut}
        />

        <div class="mt-2.5 flex items-center gap-2">
          <button
            type="button"
            class="btn btn-secondary btn-icon h-7 w-7"
            class:mute-active={outMuted}
            onclick={onToggleOutMute}
            disabled={!selectedOutId || busy}
            title={outMuted ? "取消静音" : "静音"}
            aria-label={outMuted ? "取消所选输出静音" : "静音所选输出"}
          >
            <UiIcon name={outMuted ? "volume-off" : "volume-on"} size={13} />
          </button>

          <div class="min-w-0 flex-1">
            <MeterSlider
              source="output"
              value={outVolume}
              muted={outMuted}
              disabled={!selectedOutId}
              tone="output"
              ariaLabel="设备输出音量与实时响度"
              testId="meter-slider-output"
              onInput={onOutVolChange}
              onCommit={onOutVolCommit}
            />
          </div>

          <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {outMuted ? "静音" : `${Math.round(outVolume * 100)}%`}
          </span>
        </div>
      </section>

      <!-- 卡片 2：麦克风输入与集成 AI 降噪开关 -->
      <section class="card p-3" data-testid="popover-mic-card">
        <div class="mb-2 flex h-7 items-center justify-between gap-2">
          <div class="flex min-w-0 items-center gap-1.5">
            <UiIcon name="mic-on" size={14} class="text-[var(--color-info-text)]" />
            <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
              麦克风输入
            </span>
          </div>

          <div class="flex items-center gap-1.5" data-testid="mic-denoise-control">
            <span
              class="text-[length:var(--text-2xs)] font-medium"
              style:color={denoiseOn ? "var(--color-success-text)" : "var(--text-tertiary)"}
            >
              AI 降噪 {denoiseOn ? `${denoiseMix}%` : "关闭"}
            </span>
            <button
              type="button"
              class="swx swx-glow"
              role="switch"
              aria-checked={denoiseOn}
              aria-label="切换麦克风 AI 降噪"
              data-testid="popover-denoise-switch"
              onclick={onToggleDenoise}
            ></button>
          </div>
        </div>

        <SelectMenu
          options={inputOptions}
          value={defInId}
          disabled={!sysAudio?.available || inputs.length === 0}
          placeholder="未检测到物理麦克风"
          ariaLabel="选择默认物理麦克风"
          testId="mic-device-select"
          onSelect={onPickDefaultIn}
        />

        <div class="mt-2.5 flex items-center gap-2">
          <button
            type="button"
            class="btn btn-secondary btn-icon h-7 w-7"
            class:mute-active={inMuted}
            onclick={onToggleInMute}
            disabled={!defInId || busy}
            title={inMuted ? "取消静音" : "静音麦克风"}
            aria-label={inMuted ? "取消麦克风静音" : "静音麦克风"}
          >
            <UiIcon name={inMuted ? "mic-off" : "mic-on"} size={13} />
          </button>

          <div class="min-w-0 flex-1">
            <MeterSlider
              source="mic"
              value={inVolume}
              muted={inMuted}
              disabled={!defInId}
              tone="mic"
              ariaLabel="麦克风增益与实时响度"
              testId="meter-slider-mic"
              onInput={onInVolChange}
            />
          </div>

          <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {inMuted ? "静音" : `${Math.round(inVolume * 100)}%`}
          </span>
        </div>

        {#if denoiseOn && micChain && !micChain.running && micChain.reason}
          <p class="mt-1.5 text-[length:var(--text-2xs)] notice-warn-text">
            {micChain.reason}
          </p>
        {/if}
      </section>

      {#if actionError}
        <div
          class="flex items-start justify-between gap-2 rounded-lg px-2.5 py-1.5 text-[length:var(--text-2xs)] notice-danger notice-danger-text"
        >
          <span class="line-clamp-2">{actionError}</span>
          <button
            type="button"
            class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
            onclick={() => (actionError = null)}
            aria-label="关闭错误提示"
          >
            <UiIcon name="close" size={10} />
          </button>
        </div>
      {/if}
      </div>
    </main>

    <!-- 底部栏：左“设置”，右“多媒体控制” -->
    <footer
      bind:this={footerEl}
      class="flex shrink-0 items-center justify-between gap-2"
      data-testid="popover-footer"
    >
      <button
        type="button"
        class="btn btn-secondary flex-1 justify-center gap-1.5 py-2"
        data-testid="btn-open-settings"
        onclick={handleOpenSettings}
      >
        <UiIcon name="settings" size={13} />
        <span>设置</span>
      </button>

      <button
        type="button"
        class="btn btn-primary flex-[1.45] justify-center gap-1.5 py-2"
        data-testid="btn-open-apps"
        onclick={handleOpenApps}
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

<style>
  .mute-active {
    background: var(--color-danger-soft);
    color: var(--color-danger-text);
  }

  /* 严格锁定「当前默认」与「设为默认」同一 26px 高度与盒子模型，消除切换设备时的布局跳变 */
  .default-action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 26px;
    padding: 0 10px;
    border: 1px solid transparent;
    border-radius: var(--radius-pill);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1;
    white-space: nowrap;
    box-sizing: border-box;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      transform var(--dur-instant) ease-out;
  }

  .default-action-btn.is-default {
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
    cursor: default;
  }

  .default-action-btn.is-action {
    background: var(--color-accent-fill);
    color: var(--text-on-accent);
    cursor: pointer;
  }
  .default-action-btn.is-action:hover:not(:disabled) {
    background: var(--color-accent-fill-hover);
  }
  .default-action-btn.is-action:active:not(:disabled) {
    background: var(--color-accent-fill-pressed);
    transform: scale(0.97);
  }
  .default-action-btn.is-action:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .default-action-btn:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring);
  }
</style>
