<script lang="ts">
  import { platform } from "../lib/platform";
  /**
   * 单个应用的详细多设备输出配置页。
   */
  import { untrack } from "svelte";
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
  import { toast } from "../lib/toast";
  import { createVolumeUpdater, toggleSessionMute } from "../lib/utils/volume";
  import { shortDeviceName } from "../lib/utils/format";
  import MeterSlider from "./MeterSlider.svelte";
  import DetailDeviceRow, { type DisplayDeviceRow } from "./apps/DetailDeviceRow.svelte";
  import AlertBanner from "./common/AlertBanner.svelte";
  import AppAvatarBadge from "./common/AppAvatarBadge.svelte";
  import DriverHealthBanner from "./common/DriverHealthBanner.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  const DELAY_LIMIT_MS = 150;
  const DELAY_DEBOUNCE_MS = 150;

  interface Props {
    app: AppRow;
    outputs: PhysicalDevice[];
    matrixStatus: MatrixStatus | null;
    virtualStatus?: VirtualAudioStatus | null;
    onBack: () => void;
    onGoEngineSettings: () => void;
    onVirtualUpdated?: (next: VirtualAudioStatus) => void;
    onAppPatched?: (updated: AppRow | null) => void;
    onBlacklistApp?: (exeName: string) => Promise<boolean>;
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
  let routeError = $state<string | null>(null);
  const pendingToggleQueue: string[] = [];
  let toggleDrainRunning = false;

  const selectedIds = $derived(new Set(app.desired_targets.map((t) => t.endpoint_id)));
  const isMirrorMode = $derived(app.multi_out_strategy === "loopback_mirror");
  const driverReady = $derived(virtualStatus ? virtualStatus.available : app.driver_ready);
  const waitingDriver = $derived(
    app.waiting_driver || (!driverReady && !isMirrorMode && app.desired_targets.length >= 2),
  );
  const useProcessLoopback = $derived(
    app.loopback_backend === "process_loopback" ||
      (app.process_loopback_supported && !app.loopback_backend),
  );
  const mirrorTechTooltip = $derived(
    useProcessLoopback
      ? "技术原理：通过进程级精准环回（Process Loopback）直接抓取该应用音频流并镜像至其余已勾选副设备，不改写应用在系统中的默认端点绑定。"
      : "技术原理：当前系统版本通过主设备环回（Device Loopback）实时抓取主输出设备音频并拷贝至其余已勾选副设备，不改写应用自身的设备选择。",
  );
  const cableTooltip = $derived(
    matrixStatus
      ? `虚拟音频通道占用情况，最多支持 ${matrixStatus.total_cables} 路独立分流`
      : "",
  );

  function formatShortGroup(labels: string[], emptyFallback: string, joinPair: boolean): string {
    const shorts = labels.map((l) => shortDeviceName(l).trim()).filter(Boolean);
    if (shorts.length === 0) return emptyFallback;
    if (shorts.length === 1) return `「${shorts[0]}」`;
    if (joinPair && shorts.length === 2) return `「${shorts[0]}」与「${shorts[1]}」`;
    return `「${shorts[0]}」等 ${shorts.length} 台设备`;
  }

  /** 优先基于结构化离线设备信息生成去括号短文案，避免窄屏下驱动型号折断 */
  const hotplugNoticeText = $derived.by(() => {
    if (app.offline_labels.length > 0) {
      const offlineSummary = formatShortGroup(app.offline_labels, "目标设备", false);
      if (app.route_mode === "fallback") {
        const defaultLabel =
          app.effective_targets[0]?.label ??
          outputs.find((o) => o.is_default)?.friendly_name ??
          "";
        const shortDefault = defaultLabel ? shortDeviceName(defaultLabel).trim() : "";
        return shortDefault
          ? `${offlineSummary}已断开，已暂切至默认输出「${shortDefault}」，重连后自动恢复`
          : `${offlineSummary}已断开，已暂切至默认音箱，重连后自动恢复`;
      }
      const onlineLabels = app.effective_targets.filter((t) => t.online).map((t) => t.label);
      const activeSummary = formatShortGroup(onlineLabels, "当前在线设备", true);
      return `${offlineSummary}已断开，当前输出至${activeSummary}，重连后自动恢复`;
    }
    return app.notice;
  });

  /** 完整设备名称收纳至悬停提示，便于需要排查驱动型号时查看 */
  const hotplugNoticeTitle = $derived.by(() => {
    if (app.offline_labels.length > 0) {
      return `已断开设备：${app.offline_labels.join("、")}`;
    }
    return app.notice ?? undefined;
  });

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

  // 进入详情时排一次，之后只更新状态，避免勾选、键盘调节和设备重连时行跳动。
  const initialOrder = untrack(() => {
    const ids = [
      ...app.effective_targets.filter((t) => t.online).map((t) => t.endpoint_id),
      ...app.desired_targets.map((t) => t.endpoint_id),
      ...outputs.map((o) => o.endpoint_id),
    ];
    return new Map([...new Set(ids)].map((id, i) => [id, i]));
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
        muted: want?.muted,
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
          muted: want.muted,
          delay_ms: want.delay_ms,
          isFallbackActive: false,
        });
      }
    }
    return list.sort((a, b) =>
      (initialOrder.get(a.endpoint_id) ?? initialOrder.size) -
      (initialOrder.get(b.endpoint_id) ?? initialOrder.size));
  });

  function recoverVolume(error: unknown) {
    toast.error(`音量调整失败：${String(error)}`);
    void onChanged();
  }

  const sessionVolUpdater = createVolumeUpdater<number>(
    (hash, volume) => api.setSessionVolume(hash, volume),
    recoverVolume,
    undefined,
    (hash, volume) => ({ hash, volume }),
  );

  // 离开详情时父组件会清空所选应用，尾部写入仍属于打开本页的应用。
  const gainOwner = untrack(() => app.exe_name);
  const targetGainUpdater = createVolumeUpdater<string>(
    (epId, gain) => api.setAppTargetGain(gainOwner, epId, gain),
    recoverVolume,
    undefined,
    (endpoint, gain) => ({ exe: gainOwner, endpoint, gain }),
  );

  // 延迟微调按设备独立 150ms 尾部防抖 + 松手立即提交，防止高频重建后端 FeedDelayLine 产生爆音
  const pendingDelays = new Map<string, { exe: string; value: number; timer: number }>();

  async function flushTargetDelay(epId: string, exe: string, delayMs: number) {
    window.clearTimeout(pendingDelays.get(epId)?.timer);
    pendingDelays.delete(epId);
    try {
      if (!(await api.setAppTargetDelay(exe, epId, delayMs))) {
        toast.error("延迟未保存，请检查设备是否仍在输出列表中");
      }
    } catch (error) {
      toast.error(`延迟保存失败：${String(error)}`);
    } finally {
      if (pendingDelays.size === 0) await onChanged();
    }
  }

  $effect(() => {
    return () => {
      sessionVolUpdater.dispose();
      targetGainUpdater.dispose();
      // 快速离页也要提交末次短点。此时父组件可能已清空所选应用，使用输入时的标识。
      for (const [epId, pending] of pendingDelays) {
        void flushTargetDelay(epId, pending.exe, pending.value);
      }
    };
  });

  async function runVirtAction(
    action: () => Promise<VirtualAudioStatus>,
    okMsg: string,
  ) {
    if (virtBusy) return;
    virtBusy = true;
    routeError = null;
    try {
      const next = await action();
      onVirtualUpdated?.(next);
      if (next.available) {
        toast.ok(okMsg);
      } else if (next.message) {
        toast.warn(next.message, { durationMs: 3600 });
      }
    } catch (e) {
      routeError = String(e);
    } finally {
      virtBusy = false;
    }
  }

  async function toggleDevice(epId: string) {
    if (app.pid === 0) return;

    // 虚拟驱动未就绪且非拷贝镜像模式时，在前端提前拦截累加多选并提供平滑单选切换或引导
    if (!isMirrorMode && !driverReady) {
      const alreadySelected = selectedIds.has(epId);
      if (!alreadySelected && selectedIds.size >= 2) {
        toast.warn("虚拟音频驱动未就绪，暂无法新增多设备；请修复驱动或切换为「拷贝镜像」模式", {
          durationMs: 3600,
        });
        return;
      }
      if (alreadySelected && selectedIds.size >= 3) {
        toast.warn("虚拟音频驱动未就绪，暂无法维持多设备组合；可先「恢复跟随系统默认」或切换为「拷贝镜像」模式", {
          durationMs: 3600,
        });
        return;
      }
    }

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
        let switchedSingleWhileNoDriver = false;
        for (const id of batch) {
          if (currentIds.has(id)) {
            currentIds.delete(id);
          } else if (!isMirrorMode && !driverReady && currentIds.size >= 1) {
            // 仅选 1 台且驱动未就绪时，点击另一台设备平滑切换为单设备定向，避免累加触发多路报错
            currentIds = new Set([id]);
            switchedSingleWhileNoDriver = true;
          } else {
            currentIds.add(id);
          }
        }
        const updated = await api.setAppCustomRoute(app.exe_name, app.pid, [...currentIds]);
        onAppPatched?.(updated);
        if (updated) {
          currentIds = new Set(updated.desired_targets.map((t) => t.endpoint_id));
        }
        if (switchedSingleWhileNoDriver) {
          toast.info("虚拟音频驱动未就绪，已切换为单设备定向输出；如需多设备同播请修复驱动或切为「拷贝镜像」模式", {
            durationMs: 3800,
          });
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
      toast.ok("已恢复跟随系统默认输出");
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }

  function onSessionVolInput(v: number) {
    if (!app.has_session || app.hash === 0) return;
    app.session_volume = v;
    sessionVolUpdater.scheduleThrottled(app.hash, v);
  }

  function onSessionVolCommit(v: number) {
    if (!app.has_session || app.hash === 0) return;
    app.session_volume = v;
    sessionVolUpdater.commitNow(app.hash, v);
  }

  function onToggleSessionMute() {
    void toggleSessionMute(app, api.setSessionMute, (error) => {
      toast.error(`应用静音失败：${String(error)}`);
      void onChanged();
    });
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

  function onTargetDelayInput(epId: string, delayMs: number) {
    const next = Math.max(-DELAY_LIMIT_MS, Math.min(DELAY_LIMIT_MS, Math.round(delayMs)));
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    if (t) t.delay_ms = next;
    window.clearTimeout(pendingDelays.get(epId)?.timer);
    const exe = app.exe_name;
    const timer = window.setTimeout(() => void flushTargetDelay(epId, exe, next), DELAY_DEBOUNCE_MS);
    pendingDelays.set(epId, { exe, value: next, timer });
  }

  function onTargetDelayCommit(epId: string, delayMs: number) {
    const next = Math.max(-DELAY_LIMIT_MS, Math.min(DELAY_LIMIT_MS, Math.round(delayMs)));
    const t = app.desired_targets.find((x) => x.endpoint_id === epId);
    const prev = t?.delay_ms;
    if (t) t.delay_ms = next;
    // 仅当存在未提交改动或值发生变化时立即触发 IPC，避免与刚落盘的防抖重复提交
    if (pendingDelays.has(epId) || prev !== next) {
      void flushTargetDelay(epId, app.exe_name, next);
    }
  }

  async function handleBlacklistClick() {
    if (!onBlacklistApp || busy) return;
    busy = true;
    routeError = null;
    try {
      await Promise.all(Array.from(pendingDelays, ([id, pending]) =>
        flushTargetDelay(id, pending.exe, pending.value),
      ));
      await onBlacklistApp(app.exe_name);
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }

  async function handleStrategyChange(next: MultiOutStrategy) {
    if (busy || app.multi_out_strategy === next) return;
    busy = true;
    routeError = null;
    try {
      const updated = await api.setAppRouteStrategy(app.exe_name, app.pid, next);
      onAppPatched?.(updated);
      await onChanged();
      toast.ok(next === "loopback_mirror" ? "已切换为拷贝镜像模式" : "已切换为虚拟线缆模式");
    } catch (e) {
      routeError = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-2" data-testid="app-detail-view">
  <!-- 无外框 Page Header：返回按钮直接铺在画布上，与 App 信息保持清晰呼吸间距 -->
  <header class="detail-page-header flex flex-wrap items-center justify-between gap-2.5">
    <div class="flex min-w-0 flex-1 items-center gap-3">
      <button
        type="button"
        class="btn btn-ghost btn-icon-md detail-back-btn shrink-0"
        data-testid="detail-back-btn"
        onclick={onBack}
        aria-label="返回应用列表"
        title="返回应用声音列表"
      >
        <UiIcon name="arrow-left" size={15} />
      </button>

      <div class="flex min-w-0 items-center gap-2.5">
        <AppAvatarBadge displayName={app.display_name} iconDataUrl={app.icon_data_url} size="md" />

        <div class="min-w-0">
          <div class="flex items-center gap-2">
            <h2 class="truncate text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
              {app.display_name}
            </h2>
            {#if waitingDriver}
              <span class="chip chip-warning">待驱动就绪</span>
            {:else if app.route_mode === "multi"}
              <span class="chip chip-accent">多设备同播</span>
            {:else if app.route_mode === "single"}
              <span class="chip chip-accent">单设备定向</span>
            {:else if app.route_mode === "fallback"}
              <span class="chip chip-warning">回退默认中</span>
            {:else}
              <span class="chip chip-neutral">跟随系统默认</span>
            {/if}
          </div>
          <div class="tnum truncate text-[length:var(--text-2xs)]" title={app.exe_name} style:color="var(--text-tertiary)">
            {app.exe_name}
          </div>
        </div>
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      {#if app.exe_readable && onBlacklistApp}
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

  <ScrollFadeArea contentClass="flex flex-col gap-2">
    {#if platform.elevation && app.pid === 0}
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

    {#if hotplugNoticeText}
      <div title={hotplugNoticeTitle}>
        <AlertBanner
          kind="warn"
          variant="notice"
          text={hotplugNoticeText}
          testId="detail-hotplug-notice"
          extraClass="leading-relaxed"
        />
      </div>
    {/if}

    {#if platform.driverTools && virtualStatus && !virtualStatus.available && virtualStatus.status !== "starting" && !isMirrorMode}
      <DriverHealthBanner
        {virtualStatus}
        busy={virtBusy}
        onRepair={() =>
          runVirtAction(api.repairVirtualDriver, "虚拟音频驱动节点已修复并就绪，可勾选多设备同时输出")}
        onRetry={() => runVirtAction(api.retryVirtualAudio, "虚拟音频通道已成功挂载")}
        onGoSettings={onGoEngineSettings}
      />
    {/if}

    {#if routeError}
      <AlertBanner kind="danger" variant="notice" role="alert" text={routeError}>
        {#snippet actions()}
          {#if routeError?.includes("通道")}
            <button type="button" class="btn btn-secondary btn-sm" onclick={onGoEngineSettings}>
              前往扩充通道
            </button>
          {:else if platform.driverTools && virtualStatus?.repairable}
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

    <!-- 1. 应用音量（紧凑单行布局，静音按钮无红框） -->
    <section class="card px-3 py-1.5">
      <div class="flex items-center gap-2.5">
        <h3 class="shrink-0 text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
          应用总音量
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
          style:color={app.session_muted ? "var(--mute-icon-active)" : "var(--text-primary)"}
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
    <section class="card p-3">
      <div class="mb-2 flex flex-wrap items-center justify-between gap-2">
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
              aria-pressed={!isMirrorMode}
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
              aria-pressed={isMirrorMode}
              disabled={busy}
              title="拷贝镜像：无需切换软件默认输出，同步复制声音至其他设备"
              data-testid="strategy-loopback-mirror"
              onclick={() => handleStrategyChange("loopback_mirror")}
            >
              拷贝镜像
            </button>
          </div>
        </div>

        {#if !isMirrorMode && virtualStatus?.available && matrixStatus}
          <div class="flex items-center gap-1">
            <span class="tnum chip chip-neutral">
              通道 {matrixStatus.active_cables} / {matrixStatus.total_cables}
            </span>
            <button
              type="button"
              class="info-hint info-hint-right"
              aria-label={cableTooltip}
              title={cableTooltip}
            >
              <UiIcon name="info" size={12} />
              <span class="info-tooltip">{cableTooltip}</span>
            </button>
          </div>
        {:else if isMirrorMode}
          <span class="chip chip-accent" title={mirrorTechTooltip}>
            {useProcessLoopback ? "进程级精准镜像" : "主设备环回镜像"}
          </span>
        {/if}
      </div>

      {#if isMirrorMode}
        <p class="mirror-note mb-2.5 flex flex-wrap items-center gap-1 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
          <span>兼容模式：无需切换软件默认输出，同步复制声音至其他设备（适用于锁定输出的游戏/软件）。</span>
          <button
            type="button"
            class="info-hint info-hint-mirror"
            aria-label={mirrorTechTooltip}
            title={mirrorTechTooltip}
          >
            <UiIcon name="info" size={12} />
            <span class="info-tooltip">{mirrorTechTooltip}</span>
          </button>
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
            {driverReady}
            {waitingDriver}
            mirrorRole={isMirrorMode && dev.checked
              ? dev.endpoint_id === mirrorPrimaryId
                ? "primary"
                : "secondary"
              : null}
            onToggleDevice={toggleDevice}
            {onTargetGainInput}
            {onTargetGainCommit}
            {onTargetDelayInput}
            {onTargetDelayCommit}
          />
        {/each}
      </div>
    </section>
  </ScrollFadeArea>
</div>

<style>
  /* 无外框页面头部：直接平铺于画布，减少卡片套娃并保留充足纵向内容空间 */
  .detail-page-header {
    padding-inline: 2px;
  }

  .detail-back-btn {
    color: var(--text-secondary);
    border-radius: var(--radius-sm);
  }

  .detail-back-btn:hover:not(:disabled) {
    background: var(--surface-control);
    color: var(--text-primary);
  }

  /* 轻量化技术说明悬停提示图标与气泡 */
  .info-hint {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-tertiary);
    cursor: help;
    outline: none;
    transition:
      color var(--dur-instant) var(--ease-apple),
      background-color var(--dur-instant) var(--ease-apple);
  }

  .info-hint:hover,
  .info-hint:focus-visible {
    color: var(--text-primary);
    background: var(--surface-inset-hover);
  }

  .info-tooltip {
    position: absolute;
    left: 50%;
    top: calc(100% + 6px);
    transform: translateX(-50%);
    z-index: 40;
    width: max-content;
    max-width: 260px;
    padding: 6px 9px;
    border: 1px solid var(--border-float);
    border-radius: var(--radius-sm);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 400;
    line-height: 1.45;
    white-space: normal;
    pointer-events: none;
    opacity: 0;
    visibility: hidden;
    transition:
      opacity var(--dur-fast) var(--ease-apple),
      visibility var(--dur-fast) var(--ease-apple);
  }

  .mirror-note {
    position: relative;
  }

  .info-hint-mirror {
    position: static;
  }

  .info-hint-mirror .info-tooltip {
    left: 0;
    right: auto;
    transform: none;
    max-width: min(320px, 100%);
  }

  .info-hint-right .info-tooltip {
    left: auto;
    right: 0;
    transform: none;
  }

  .info-hint:hover .info-tooltip,
  .info-hint:focus-visible .info-tooltip {
    opacity: 1;
    visibility: visible;
  }
</style>
