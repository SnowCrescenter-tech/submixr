<script lang="ts">
  /**
   * 单个应用的详细多设备输出配置页。
   * - 勾选任意组合的物理输出设备（如 A+B、B+C、B+C+D 等，或取消全部回归默认）
   * - 调节该应用总输入音量（会话音量）
   * - 调节每个已选输出设备的独立输出音量与独立延迟补偿
   * - 直观展示离线期望设备保留态、部分断开流转与全部离线自动回退状态
   */
  import { api } from "../lib/api";
  import type {
    AppRow,
    AppTargetStatus,
    MatrixStatus,
    PhysicalDevice,
    VirtualAudioStatus,
  } from "../lib/api";
  import MeterSlider from "./MeterSlider.svelte";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    app: AppRow;
    outputs: PhysicalDevice[];
    matrixStatus: MatrixStatus | null;
    virtualStatus?: VirtualAudioStatus | null;
    onBack: () => void;
    onGoEngineSettings: () => void;
    onVirtualUpdated?: (next: VirtualAudioStatus) => void;
    onChanged: () => void;
  }

  let {
    app,
    outputs,
    matrixStatus,
    virtualStatus = null,
    onBack,
    onGoEngineSettings,
    onVirtualUpdated,
    onChanged,
  }: Props = $props();

  let busy = $state(false);
  let virtBusy = $state(false);
  let routeError = $state<string | null>(null);
  let virtNotice = $state<string | null>(null);

  async function handleRepairDriver() {
    if (virtBusy) return;
    virtBusy = true;
    routeError = null;
    virtNotice = null;
    try {
      const next = await api.repairVirtualDriver();
      onVirtualUpdated?.(next);
      virtNotice = next.available ? "虚拟音频驱动节点已修复并就绪，可勾选多设备同时输出" : next.message;
    } catch (e) {
      routeError = String(e);
    } finally {
      virtBusy = false;
    }
  }

  async function handleRetryVirt() {
    if (virtBusy) return;
    virtBusy = true;
    routeError = null;
    virtNotice = null;
    try {
      const next = await api.retryVirtualAudio();
      onVirtualUpdated?.(next);
      virtNotice = next.available ? "虚拟音频通道已成功挂载" : next.message;
    } catch (e) {
      routeError = String(e);
    } finally {
      virtBusy = false;
    }
  }

  async function handleExportDiag() {
    try {
      const p = await api.exportDiagnosticReport();
      const name = p.split(/[\\/]/).pop() ?? p;
      virtNotice = `已导出诊断报告：${name}`;
    } catch (e) {
      routeError = String(e);
    }
  }

  const selectedIds = $derived(new Set(app.desired_targets.map((t) => t.endpoint_id)));

  // 将在线物理设备与该应用保存的已断开离线设备合集列出，方便用户观察热插拔或主动清理不再需要的离线条目
  interface DisplayDeviceRow {
    endpoint_id: string;
    label: string;
    online: boolean;
    isDefault: boolean;
    checked: boolean;
    gain: number;
    delay_ms: number;
    isFallbackActive: boolean;
  }

  const deviceRows: DisplayDeviceRow[] = $derived.by(() => {
    const desiredMap = new Map<string, AppTargetStatus>(
      app.desired_targets.map((t) => [t.endpoint_id, t]),
    );
    const list: DisplayDeviceRow[] = outputs.map((phys) => {
      const want = desiredMap.get(phys.endpoint_id);
      const isFallbackActive =
        app.route_mode === "fallback" &&
        app.effective_targets.some((e) => e.endpoint_id === phys.endpoint_id && e.is_fallback);
      return {
        endpoint_id: phys.endpoint_id,
        label: phys.friendly_name,
        online: true,
        isDefault: phys.is_default,
        checked: Boolean(want),
        gain: want?.gain ?? 1.0,
        delay_ms: want?.delay_ms ?? 0,
        isFallbackActive,
      };
    });

    // 追加已保存但当前断开的离线设备条目
    for (const want of app.desired_targets) {
      if (!want.online && !list.some((r) => r.endpoint_id === want.endpoint_id)) {
        list.push({
          endpoint_id: want.endpoint_id,
          label: want.label,
          online: false,
          isDefault: false,
          checked: true,
          gain: want.gain,
          delay_ms: want.delay_ms,
          isFallbackActive: false,
        });
      }
    }
    return list;
  });

  function initialLetter(name: string): string {
    return name.trim().charAt(0).toUpperCase() || "A";
  }

  async function toggleDevice(epId: string) {
    if (busy || app.pid === 0) return;
    routeError = null;
    const next = new Set(selectedIds);
    if (next.has(epId)) next.delete(epId);
    else next.add(epId);

    busy = true;
    try {
      await api.setAppCustomRoute(app.exe_name, app.pid, [...next]);
      onChanged();
    } catch (e) {
      const msg = String(e);
      const isVirtualBannerActive = Boolean(
        virtualStatus && !virtualStatus.available && virtualStatus.status !== "starting",
      );
      const isVirtualDriverErr = /虚拟|驱动|多设备|UDE|VHCI|usbip/i.test(msg);
      if (!(isVirtualBannerActive && isVirtualDriverErr)) {
        routeError = msg;
      }
    } finally {
      busy = false;
    }
  }

  async function handleResetDefault() {
    if (busy || app.pid === 0) return;
    busy = true;
    routeError = null;
    try {
      await api.resetAppRoute(app.exe_name, app.pid);
      onChanged();
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }

  let sessionVolTimer: number | undefined;
  let pendingSessionVol = 1;
  const targetGainTimers = new Map<string, number>();
  const pendingTargetGains = new Map<string, number>();

  $effect(() => {
    return () => {
      if (sessionVolTimer !== undefined) {
        clearTimeout(sessionVolTimer);
        sessionVolTimer = undefined;
      }
      for (const timer of targetGainTimers.values()) {
        clearTimeout(timer);
      }
      targetGainTimers.clear();
    };
  });

  function onSessionVolInput(v: number) {
    app.session_volume = v;
    pendingSessionVol = v;
    if (sessionVolTimer !== undefined) return;
    sessionVolTimer = window.setTimeout(() => {
      sessionVolTimer = undefined;
      void api.setSessionVolume(app.hash, pendingSessionVol);
    }, 60);
  }

  function onSessionVolCommit(v: number) {
    app.session_volume = v;
    pendingSessionVol = v;
    if (sessionVolTimer !== undefined) {
      clearTimeout(sessionVolTimer);
      sessionVolTimer = undefined;
    }
    void api.setSessionVolume(app.hash, v);
  }

  function onToggleSessionMute() {
    const next = !app.session_muted;
    app.session_muted = next;
    void api.setSessionMute(app.hash, next).then(() => onChanged());
  }

  function onTargetGainInput(epId: string, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.gain = v;
    pendingTargetGains.set(epId, v);
    if (targetGainTimers.has(epId)) return;
    const tid = window.setTimeout(() => {
      targetGainTimers.delete(epId);
      const next = pendingTargetGains.get(epId);
      if (next !== undefined) {
        void api.setAppTargetGain(app.exe_name, epId, next);
      }
    }, 60);
    targetGainTimers.set(epId, tid);
  }

  function onTargetGainCommit(epId: string, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.gain = v;
    pendingTargetGains.set(epId, v);
    const prevTimer = targetGainTimers.get(epId);
    if (prevTimer !== undefined) {
      clearTimeout(prevTimer);
      targetGainTimers.delete(epId);
    }
    void api.setAppTargetGain(app.exe_name, epId, v);
  }

  function stepTargetDelay(epId: string, curDelay: number, delta: number) {
    const next = Math.max(-100, Math.min(100, curDelay + delta));
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.delay_ms = next;
    void api.setAppTargetDelay(app.exe_name, epId, next).then(() => onChanged());
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="app-detail-view">
  <!-- 顶部返回与身份信息头 -->
  <header class="card flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
    <div class="flex min-w-0 items-center gap-2.5">
      <button
        type="button"
        class="btn btn-secondary btn-icon h-8 w-8"
        data-testid="detail-back-btn"
        onclick={onBack}
        aria-label="返回应用列表"
        title="返回应用声音列表"
      >
        <UiIcon name="arrow-left" size={14} />
      </button>

      <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl" style:background="var(--surface-inset)">
        {#if app.icon_data_url}
          <img src={app.icon_data_url} alt={app.display_name} class="h-6 w-6 rounded-md object-contain" />
        {:else}
          <span class="text-[length:var(--text-base)] font-semibold" style:color="var(--text-primary)">
            {initialLetter(app.display_name)}
          </span>
        {/if}
      </div>

      <div class="min-w-0">
        <div class="flex items-center gap-2">
          <h2 class="truncate text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
            {app.display_name}
          </h2>
          {#if app.route_mode === "multi"}
            <span class="chip chip-accent">多设备同播</span>
          {:else if app.route_mode === "single"}
            <span class="chip chip-accent">单设备定向</span>
          {:else if app.route_mode === "fallback"}
            <span class="chip chip-warning">回退默认中</span>
          {:else}
            <span class="chip chip-neutral">跟随系统默认</span>
          {/if}
        </div>
        <div class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {app.exe_name}
        </div>
      </div>
    </div>

    <button
      type="button"
      class="btn btn-secondary btn-sm"
      disabled={busy || app.desired_targets.length === 0 || app.pid === 0}
      data-testid="detail-reset-default"
      onclick={handleResetDefault}
    >
      恢复跟随系统默认
    </button>
  </header>

  <div class="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto pr-1">
    <!-- 状态/热插拔回退提示条 -->
    {#if app.pid === 0}
      <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-warn notice-warn-text">
        <span>该应用以管理员权限运行，切换其输出设备需要以管理员权限启动 Submixr</span>
        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          onclick={() => void api.restartAsAdmin("apps")}
        >
          以管理员重启
        </button>
      </div>
    {/if}

    {#if app.notice}
      <div
        class="rounded-lg px-3 py-2 text-[length:var(--text-xs)] leading-relaxed notice-warn notice-warn-text"
        data-testid="detail-hotplug-notice"
      >
        {app.notice}
      </div>
    {/if}

    {#if virtualStatus && !virtualStatus.available && virtualStatus.status !== "starting"}
      <div
        class="flex flex-wrap items-center justify-between gap-3 rounded-lg px-3 py-2.5 text-[length:var(--text-xs)] leading-relaxed notice-danger notice-danger-text"
        data-testid="detail-virtual-banner"
      >
        <span class="min-w-0 flex-1">
          {virtualStatus.status === "vc_runtime_missing"
            ? "缺少运行库组件，多设备同播暂不可用；单设备切换不受影响。"
            : virtualStatus.status === "vhci_access_denied"
              ? "当前权限受限，多设备同播暂不可用；单设备切换不受影响。"
              : "多设备音频驱动未就绪，单设备切换不受影响。"}
        </span>
        <div class="flex shrink-0 items-center gap-1.5">
          {#if virtualStatus.repairable}
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={virtBusy}
              data-testid="detail-repair-driver-btn"
              onclick={handleRepairDriver}
            >
              {virtBusy ? "修复中…" : "一键修复"}
            </button>
          {:else}
            <button
              type="button"
              class="btn btn-secondary btn-sm"
              disabled={virtBusy}
              data-testid="detail-retry-virt-btn"
              onclick={handleRetryVirt}
            >
              重试连接
            </button>
          {/if}
          <button type="button" class="btn btn-secondary btn-sm" onclick={onGoEngineSettings}>
            前往设置
          </button>
        </div>
      </div>
    {/if}

    {#if virtNotice}
      <div class="rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-ok notice-ok-text">
        {virtNotice}
      </div>
    {/if}

    {#if routeError}
      <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-danger notice-danger-text">
        <span class="min-w-0 flex-1">{routeError}</span>
        <div class="flex shrink-0 items-center gap-1.5">
          {#if routeError.includes("通道")}
            <button type="button" class="btn btn-secondary btn-sm" onclick={onGoEngineSettings}>
              前往扩充通道
            </button>
          {:else if virtualStatus?.repairable}
            <button type="button" class="btn btn-primary btn-sm" disabled={virtBusy} onclick={handleRepairDriver}>
              {virtBusy ? "修复中…" : "一键修复"}
            </button>
          {/if}
        </div>
      </div>
    {/if}

    <!-- 1. 应用音量 -->
    <section class="card p-3.5">
      <div class="flex items-center justify-between gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          应用音量
        </h3>
        <span class="tnum text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          {app.session_muted ? "已静音" : `${Math.round(app.session_volume * 100)}%`}
        </span>
      </div>

      <div class="mt-2.5 flex items-center gap-2.5">
        <button
          type="button"
          class="btn btn-secondary btn-icon h-7 w-7"
          class:mute-btn-on={app.session_muted}
          onclick={onToggleSessionMute}
          aria-label={app.session_muted ? "取消应用静音" : "静音应用"}
        >
          <UiIcon name={app.session_muted ? "volume-off" : "volume-on"} size={13} />
        </button>

        <div class="min-w-0 flex-1">
          <MeterSlider
            source={{ session: app.hash }}
            value={app.session_volume}
            muted={app.session_muted}
            tone="output"
            ariaLabel="应用输入总音量"
            testId="detail-session-volume"
            onInput={onSessionVolInput}
            onCommit={onSessionVolCommit}
          />
        </div>
      </div>
    </section>

    <!-- 2. 勾选任意输出设备 & 独立分路输出音量 -->
    <section class="card p-3.5">
      <div class="mb-2.5 flex flex-wrap items-center justify-between gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          输出设备
        </h3>

        {#if virtualStatus?.available && matrixStatus}
          <span class="tnum chip chip-neutral">
            通道 {matrixStatus.active_cables} / {matrixStatus.total_cables}
          </span>
        {/if}
      </div>

      <div class="flex flex-col gap-2">
        {#each deviceRows as dev (dev.endpoint_id)}
          {@const effectivePct = Math.round((app.session_muted ? 0 : app.session_volume) * dev.gain * 100)}
          <div
            class="target-row"
            class:target-row-selected={dev.checked}
            data-testid="detail-device-{dev.endpoint_id}"
          >
            <label class="flex cursor-pointer items-center justify-between gap-2.5">
              <div class="flex min-w-0 flex-1 items-center gap-2.5">
                <input
                  type="checkbox"
                  class="cbx"
                  checked={dev.checked}
                  disabled={busy || app.pid === 0}
                  onchange={() => toggleDevice(dev.endpoint_id)}
                />
                <DeviceIcon kind={inferDeviceKind(dev.label)} size={14} />
                <span class="truncate text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {dev.label}
                </span>
              </div>

              <div class="flex shrink-0 items-center gap-1.5">
                {#if dev.isDefault}
                  <span class="chip chip-neutral">系统默认</span>
                {/if}
                {#if dev.isFallbackActive}
                  <span class="chip chip-warning">回退生效中</span>
                {/if}
                {#if !dev.online}
                  <span class="chip chip-warning">
                    <UiIcon name="link-off" size={10} />
                    <span>已断开</span>
                  </span>
                {:else if dev.checked}
                  <span class="chip chip-success">输出中</span>
                {/if}
              </div>
            </label>

            {#if dev.checked}
              <div
                class="mt-2.5 flex flex-col gap-1.5 border-t pt-2 pl-6"
                style:border-color="var(--border-subtle)"
              >
                <div class="flex items-center gap-2.5">
                  <span class="w-16 shrink-0 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                    分路音量
                  </span>
                  <input
                    type="range"
                    min="0"
                    max="1"
                    step="0.01"
                    value={dev.gain}
                    disabled={!dev.online && app.desired_targets.length <= 1}
                    oninput={(e) => onTargetGainInput(dev.endpoint_id, e)}
                    onchange={(e) => onTargetGainCommit(dev.endpoint_id, e)}
                    class="rng min-w-0 flex-1"
                    aria-label="{dev.label} 独立输出音量"
                  />
                  <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                    {Math.round(dev.gain * 100)}%
                  </span>
                </div>

                <div class="flex flex-wrap items-center justify-between gap-2 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  <span class="tnum">
                    实际输出：{effectivePct}%
                  </span>

                  {#if app.desired_targets.length >= 2}
                    <div class="flex items-center gap-1">
                      <span>延迟微调</span>
                      <button
                        type="button"
                        class="btn btn-secondary btn-sm h-5 px-1.5"
                        onclick={() => stepTargetDelay(dev.endpoint_id, dev.delay_ms, -5)}
                      >
                        -5ms
                      </button>
                      <span class="tnum w-12 text-center font-medium" style:color="var(--text-secondary)">
                        {dev.delay_ms > 0 ? `+${dev.delay_ms}` : dev.delay_ms} ms
                      </span>
                      <button
                        type="button"
                        class="btn btn-secondary btn-sm h-5 px-1.5"
                        onclick={() => stepTargetDelay(dev.endpoint_id, dev.delay_ms, 5)}
                      >
                        +5ms
                      </button>
                    </div>
                  {/if}
                </div>
              </div>
            {/if}
          </div>
        {/each}
      </div>
    </section>
  </div>
</div>

<style>
  .mute-btn-on {
    background: var(--color-danger-soft);
    border-color: var(--border-danger);
    color: var(--color-danger-text);
  }
</style>
