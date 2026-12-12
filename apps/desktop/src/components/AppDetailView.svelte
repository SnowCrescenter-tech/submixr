<script lang="ts">
  /**
   * 单个应用的详细多设备输出配置页。
   */
  import { api } from "../lib/api";
  import type {
    AppRow,
    AppTargetStatus,
    MatrixStatus,
    MultiOutStrategy,
    PhysicalDevice,
    VirtualAudioStatus,
  } from "../lib/api";
  import { isDuplicateVirtualDriverError } from "../lib/domain/driverHealth";
  import { createKeyedUpdater, createLatestUpdater } from "../lib/utils/debounce";
  import MeterSlider from "./MeterSlider.svelte";
  import DetailDeviceRow, { type DisplayDeviceRow } from "./apps/DetailDeviceRow.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import AppAvatarBadge from "./common/AppAvatarBadge.svelte";
  import DriverHealthBanner from "./common/DriverHealthBanner.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    app: AppRow;
    outputs: PhysicalDevice[];
    matrixStatus: MatrixStatus | null;
    virtualStatus?: VirtualAudioStatus | null;
    onBack: () => void;
    onGoEngineSettings: () => void;
    onVirtualUpdated?: (next: VirtualAudioStatus) => void;
    onAppPatched?: (updated: AppRow | null) => void;
    onBlacklistApp?: (exeName: string) => Promise<void> | void;
    onChanged: () => Promise<void> | void;
  }

  let {
    app,
    outputs,
    matrixStatus,
    virtualStatus = null,
    onBack,
    onGoEngineSettings,
    onVirtualUpdated,
    onAppPatched,
    onBlacklistApp,
    onChanged,
  }: Props = $props();

  let busy = $state(false);
  let virtBusy = $state(false);
  let confirmBlacklist = $state(false);
  let routeError = $state<string | null>(null);
  let virtNotice = $state<string | null>(null);
  const pendingToggleQueue: string[] = [];
  let toggleDrainRunning = false;

  const selectedIds = $derived(new Set(app.desired_targets.map((t) => t.endpoint_id)));
  const isMirrorMode = $derived(app.multi_out_strategy === "loopback_mirror");
  const mirrorPrimaryId = $derived.by(() => {
    if (!isMirrorMode) return null;
    if (
      app.active_render_endpoint_id &&
      outputs.some((o) => o.endpoint_id === app.active_render_endpoint_id)
    ) {
      return app.active_render_endpoint_id;
    }
    const def = outputs.find((o) => o.is_default);
    return def?.endpoint_id ?? app.effective_targets[0]?.endpoint_id ?? null;
  });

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
        online: want ? want.online : true,
        isDefault: phys.is_default,
        checked: Boolean(want),
        gain: want?.gain ?? 1.0,
        delay_ms: want?.delay_ms ?? 0,
        isFallbackActive,
      };
    });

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

  const sessionVolUpdater = createLatestUpdater<number>(60, (v) => {
    void api.setSessionVolume(app.hash, v);
  });

  const targetGainUpdater = createKeyedUpdater<string, number>(60, (epId, gain) => {
    void api.setAppTargetGain(app.exe_name, epId, gain);
  });

  $effect(() => {
    return () => {
      sessionVolUpdater.cancel();
      targetGainUpdater.cancelAll();
    };
  });

  async function runVirtAction(
    action: () => Promise<VirtualAudioStatus>,
    okMsg: string,
  ) {
    if (virtBusy) return;
    virtBusy = true;
    routeError = null;
    virtNotice = null;
    try {
      const next = await action();
      onVirtualUpdated?.(next);
      virtNotice = next.available ? okMsg : next.message;
    } catch (e) {
      routeError = String(e);
    } finally {
      virtBusy = false;
    }
  }

  async function toggleDevice(epId: string) {
    if (app.pid === 0) return;
    pendingToggleQueue.push(epId);
    if (toggleDrainRunning) return;

    toggleDrainRunning = true;
    busy = true;
    routeError = null;
    try {
      let currentIds = new Set(selectedIds);
      while (pendingToggleQueue.length > 0) {
        // 合并当前批次所有连续点击，确保任意勾选顺序均基于最新状态累加而非覆写
        const batch = pendingToggleQueue.splice(0, pendingToggleQueue.length);
        for (const id of batch) {
          if (currentIds.has(id)) currentIds.delete(id);
          else currentIds.add(id);
        }
        const updated = await api.setAppCustomRoute(app.exe_name, app.pid, [...currentIds]);
        onAppPatched?.(updated);
        if (updated) {
          currentIds = new Set(updated.desired_targets.map((t) => t.endpoint_id));
        }
      }
      await onChanged();
    } catch (e) {
      pendingToggleQueue.length = 0;
      const msg = String(e);
      if (!isDuplicateVirtualDriverError(msg, virtualStatus)) {
        routeError = msg;
      }
    } finally {
      toggleDrainRunning = false;
      busy = false;
    }
  }

  async function handleResetDefault() {
    if (busy || app.pid === 0) return;
    busy = true;
    routeError = null;
    try {
      await api.resetAppRoute(app.exe_name, app.pid);
      await onChanged();
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }

  function onSessionVolInput(v: number) {
    if (!app.has_session || app.hash === 0) return;
    app.session_volume = v;
    sessionVolUpdater.scheduleThrottled(v);
  }

  function onSessionVolCommit(v: number) {
    if (!app.has_session || app.hash === 0) return;
    app.session_volume = v;
    sessionVolUpdater.commitNow(v);
  }

  function onToggleSessionMute() {
    if (!app.has_session || app.hash === 0) return;
    const next = !app.session_muted;
    app.session_muted = next;
    void api.setSessionMute(app.hash, next).then(() => onChanged());
  }

  function onTargetGainInput(epId: string, v: number) {
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.gain = v;
    targetGainUpdater.scheduleThrottled(epId, v);
  }

  function onTargetGainCommit(epId: string, v: number) {
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.gain = v;
    targetGainUpdater.commitNow(epId, v);
  }

  async function handleBlacklistClick() {
    if (!onBlacklistApp || busy) return;
    if (app.desired_targets.length > 0 && !confirmBlacklist) {
      confirmBlacklist = true;
      return;
    }
    busy = true;
    routeError = null;
    try {
      await onBlacklistApp(app.exe_name);
      confirmBlacklist = false;
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }

  function stepTargetDelay(epId: string, curDelay: number, delta: number) {
    const next = Math.max(-100, Math.min(100, curDelay + delta));
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.delay_ms = next;
    void api.setAppTargetDelay(app.exe_name, epId, next).then(() => onChanged());
  }

  async function handleStrategyChange(next: MultiOutStrategy) {
    if (busy || app.multi_out_strategy === next) return;
    busy = true;
    routeError = null;
    try {
      const updated = await api.setAppRouteStrategy(app.exe_name, app.pid, next);
      onAppPatched?.(updated);
      await onChanged();
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="app-detail-view">
  <header class="card flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
    <div class="flex min-w-0 items-center gap-2.5">
      <button
        type="button"
        class="btn btn-secondary btn-icon-md"
        data-testid="detail-back-btn"
        onclick={onBack}
        aria-label="返回应用列表"
        title="返回应用声音列表"
      >
        <UiIcon name="arrow-left" size={14} />
      </button>

      <AppAvatarBadge displayName={app.display_name} iconDataUrl={app.icon_data_url} size="md" />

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

    <div class="flex flex-wrap items-center gap-2">
      {#if app.exe_readable && onBlacklistApp}
        {#if !confirmBlacklist}
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            disabled={busy}
            data-testid="detail-blacklist-btn"
            title="将 {app.exe_name} 加入软件黑名单并释放自定义路由"
            onclick={handleBlacklistClick}
          >
            <UiIcon name="eye-off" size={13} />
            <span>屏蔽此应用</span>
          </button>
        {:else}
          <div class="flex items-center gap-1.5">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={busy}
              onclick={() => (confirmBlacklist = false)}
            >
              取消
            </button>
            <button
              type="button"
              class="btn btn-danger btn-sm"
              disabled={busy}
              data-testid="detail-confirm-blacklist-btn"
              onclick={handleBlacklistClick}
            >
              确认屏蔽并释放路由
            </button>
          </div>
        {/if}
      {/if}

      <button
        type="button"
        class="btn btn-secondary btn-sm"
        disabled={busy || app.desired_targets.length === 0 || app.pid === 0}
        data-testid="detail-reset-default"
        onclick={handleResetDefault}
      >
        恢复跟随系统默认
      </button>
    </div>
  </header>

  <ScrollFadeArea contentClass="flex flex-col gap-2.5">
    {#if app.pid === 0}
      <AlertBanner
        kind="warn"
        variant="notice"
        text="该应用以管理员权限运行，切换其输出设备需要以管理员权限启动 Submixr"
      >
        {#snippet actions()}
          <button
            type="button"
            class="btn btn-secondary btn-sm shrink-0"
            onclick={() => void api.restartAsAdmin("apps")}
          >
            以管理员重启
          </button>
        {/snippet}
      </AlertBanner>
    {/if}

    {#if app.notice}
      <AlertBanner
        kind="warn"
        variant="notice"
        text={app.notice}
        testId="detail-hotplug-notice"
        extraClass="leading-relaxed"
      />
    {/if}

    {#if virtualStatus && !virtualStatus.available && virtualStatus.status !== "starting" && !isMirrorMode}
      <DriverHealthBanner
        {virtualStatus}
        busy={virtBusy}
        onRepair={() =>
          runVirtAction(api.repairVirtualDriver, "虚拟音频驱动节点已修复并就绪，可勾选多设备同时输出")}
        onRetry={() => runVirtAction(api.retryVirtualAudio, "虚拟音频通道已成功挂载")}
        onGoSettings={onGoEngineSettings}
      />
    {/if}

    {#if virtNotice}
      <AlertBanner kind="ok" variant="notice" text={virtNotice} />
    {/if}

    {#if routeError}
      <AlertBanner kind="danger" variant="notice" role="alert" text={routeError}>
        {#snippet actions()}
          {#if routeError?.includes("通道")}
            <button type="button" class="btn btn-secondary btn-sm" onclick={onGoEngineSettings}>
              前往扩充通道
            </button>
          {:else if virtualStatus?.repairable}
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={virtBusy}
              onclick={() =>
                runVirtAction(
                  api.repairVirtualDriver,
                  "虚拟音频驱动节点已修复并就绪，可勾选多设备同时输出",
                )}
            >
              {virtBusy ? "修复中…" : "一键修复"}
            </button>
          {/if}
        {/snippet}
      </AlertBanner>
    {/if}

    <!-- 1. 应用音量（紧凑单行布局，为下方输出设备列表留足首屏空间） -->
    <section class="card px-3.5 py-2.5">
      <div class="flex items-center gap-2.5">
        <h3 class="shrink-0 text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
          应用音量
        </h3>

        <button
          type="button"
          class="btn btn-ghost btn-icon h-7 w-7 shrink-0"
          class:mute-active={app.has_session && app.session_muted}
          disabled={!app.has_session}
          onclick={onToggleSessionMute}
          aria-label={app.session_muted ? "取消应用静音" : "静音应用"}
        >
          <UiIcon name={app.session_muted ? "volume-off" : "volume-on"} size={14} />
        </button>

        <div class="min-w-0 flex-1">
          <MeterSlider
            source={{ session: app.hash }}
            value={app.session_volume}
            muted={app.session_muted}
            disabled={!app.has_session}
            tone="output"
            ariaLabel="应用输入总音量"
            testId="detail-session-volume"
            onInput={onSessionVolInput}
            onCommit={onSessionVolCommit}
          />
        </div>

        <span
          class="tnum w-11 shrink-0 text-right text-[length:var(--text-xs)] font-semibold"
          style:color={app.session_muted ? "var(--color-danger-text)" : "var(--text-primary)"}
        >
          {#if !app.has_session}
            待发声
          {:else}
            {app.session_muted ? "已静音" : `${Math.round(app.session_volume * 100)}%`}
          {/if}
        </span>
      </div>

      {#if !app.has_session}
        <p class="mt-1.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          该应用当前在后台尚未建立音频流，现在即可预先勾选下方输出设备；开始播放或暂停后将自动开放音量调节。
        </p>
      {/if}
    </section>

    <!-- 2. 输出设备与分路音量 -->
    <section class="card p-3.5">
      <div class="mb-2.5 flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-2">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            输出设备
          </h3>
          <div
            class="seg-ctrl seg-ctrl-sub"
            role="group"
            aria-label="多设备输出模式"
            data-testid="detail-strategy-switch"
          >
            <button
              type="button"
              class="seg-btn"
              class:seg-btn-active={!isMirrorMode}
              disabled={busy}
              title="虚拟线缆：通过独立虚拟通道隔离输出，各分支可精细分路控音"
              data-testid="strategy-virtual-cable"
              onclick={() => handleStrategyChange("virtual_cable")}
            >
              虚拟线缆
            </button>
            <button
              type="button"
              class="seg-btn"
              class:seg-btn-active={isMirrorMode}
              disabled={busy}
              title="拷贝镜像：通过环回抓取声音并镜像至副设备，兼容锁死输出设备的应用"
              data-testid="strategy-loopback-mirror"
              onclick={() => handleStrategyChange("loopback_mirror")}
            >
              拷贝镜像
            </button>
          </div>
        </div>

        {#if !isMirrorMode && virtualStatus?.available && matrixStatus}
          <span class="tnum chip chip-neutral">
            通道 {matrixStatus.active_cables} / {matrixStatus.total_cables}
          </span>
        {:else if isMirrorMode}
          <span class="chip chip-accent">
            {app.loopback_backend === "process_loopback" || (app.process_loopback_supported && !app.loopback_backend)
              ? "进程级精准镜像"
              : "主设备环回镜像"}
          </span>
        {/if}
      </div>

      {#if isMirrorMode}
        <p class="mb-2.5 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
          {#if app.loopback_backend === "process_loopback" || (app.process_loopback_supported && !app.loopback_backend)}
            拷贝镜像模式不会改写该应用的 Windows 端点绑定，直接通过进程级精准环回（Process Loopback）抓取其音频流并镜像到其余勾选副设备；即使软件内部锁死了输出设备也能同步出声。
          {:else}
            当前系统版本将通过主设备环回（Device Loopback）实时抓取主输出设备的混合音频并拷贝到其余勾选副设备，不劫持或改变该应用自身的设备选择。
          {/if}
        </p>
      {/if}

      <div class="flex flex-col gap-2">
        {#each deviceRows as dev (dev.endpoint_id)}
          <DetailDeviceRow
            {dev}
            sessionVolume={app.session_volume}
            sessionMuted={app.session_muted}
            desiredCount={app.desired_targets.length}
            {busy}
            pidZero={app.pid === 0}
            mirrorRole={isMirrorMode && dev.checked
              ? dev.endpoint_id === mirrorPrimaryId
                ? "primary"
                : "secondary"
              : null}
            onToggleDevice={toggleDevice}
            {onTargetGainInput}
            {onTargetGainCommit}
            onStepDelay={stepTargetDelay}
          />
        {/each}
      </div>
    </section>
  </ScrollFadeArea>
</div>
