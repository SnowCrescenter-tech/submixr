<script lang="ts">
  import { platform } from "../../lib/platform";
  /**
   * 设置中心 · 性能与通道选项卡（缓冲延迟、通道上限、虚拟驱动健康及技术详情）。
   */
  import { api } from "../../lib/api";
  import type {
    AppSettings,
    DriverHealth,
    MatrixStatus,
    VirtualAudioStatus,
  } from "../../lib/api";
  import { summarizeDriverStatus } from "../../lib/domain/driverHealth";
  import { toast } from "../../lib/toast";
  import SelectMenu from "../SelectMenu.svelte";
  import type { SelectOption } from "../SelectMenu.svelte";
  import AlertBanner from "../common/AlertBanner.svelte";
  import type { BannerKind } from "../common/AlertBanner.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    settings: AppSettings;
    matrixStatus: MatrixStatus | null;
    virtualStatus: VirtualAudioStatus | null;
    driverHealth: DriverHealth | null;
    debugBusy: boolean;
    onSettingsUpdated: (s: AppSettings) => void;
    onDriverHealthUpdated: (next: DriverHealth) => void;
    onRefreshEngine: () => void;
    onExportDiagReport: () => Promise<void>;
    onNotify: (kind: BannerKind, text: string) => void;
    onClearNotice: () => void;
  }

  let {
    settings,
    matrixStatus,
    virtualStatus,
    driverHealth,
    debugBusy,
    onSettingsUpdated,
    onDriverHealthUpdated,
    onRefreshEngine,
    onExportDiagReport,
    onNotify,
    onClearNotice,
  }: Props = $props();

  let showDriverDetails = $state(false);
  let engineBusy = $state(false);
  let virtBusy = $state(false);
  let virtActionMsg = $state<{ kind: BannerKind; text: string } | null>(null);
  let detailCopied = $state(false);
  let copiedTimer: number | undefined;

  const CABLE_OPTIONS: SelectOption[] = Array.from({ length: 11 }, (_, i) => {
    const count = i + 2;
    return {
      value: String(count),
      label: `${count} 条虚拟通道`,
      badge: count === 4 ? "推荐" : undefined,
    };
  });

  const BUFFER_PROFILES: Array<{
    id: AppSettings["buffer_profile"];
    name: string;
    latency: string;
    desc: string;
  }> = [
    { id: "low", name: "低延迟", latency: "80 ms", desc: "有线设备优先" },
    { id: "balanced", name: "均衡", latency: "140 ms", desc: "推荐默认" },
    { id: "stable", name: "高稳定", latency: "250 ms", desc: "弱信号抗抖动" },
  ];

  const driverSummary = $derived(summarizeDriverStatus(virtualStatus, driverHealth));
  // 驱动未就绪时屏蔽旧通道数据，防止异常态下误展示活跃多设备通路
  const driverReady = $derived(Boolean(driverSummary.healthy && virtualStatus?.available));
  const failedOutputs = $derived(
    driverReady ? (matrixStatus?.outputs ?? []).filter((out) => out.state === "failed") : [],
  );
  const diagDetailText = $derived.by(() => {
    if (virtualStatus && !virtualStatus.available && virtualStatus.detail) {
      return virtualStatus.detail;
    }
    if (driverHealth && !driverHealth.healthy && driverHealth.detail) {
      return driverHealth.detail;
    }
    return null;
  });

  $effect(() => {
    return () => {
      if (copiedTimer !== undefined) {
        window.clearTimeout(copiedTimer);
      }
    };
  });

  async function saveEngineConfig(
    bufferProfile: AppSettings["buffer_profile"],
    cableCount: number,
  ) {
    if (engineBusy) return;
    engineBusy = true;
    onClearNotice();
    try {
      const next = await api.setEngineSettings(bufferProfile, cableCount);
      onSettingsUpdated(next);
      onRefreshEngine();
      // 常规配置切换静默生效，由选中态与下拉文本直接反馈，不弹出冗余成功横幅
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      engineBusy = false;
    }
  }

  async function handleRestartEngine() {
    if (engineBusy) return;
    engineBusy = true;
    onClearNotice();
    try {
      const n = await api.restartAudioEngine();
      onRefreshEngine();
      onNotify("ok", `已刷新连接 ${n} 台物理输出`);
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      engineBusy = false;
    }
  }

  async function handleRetryFailed() {
    if (engineBusy) return;
    engineBusy = true;
    onClearNotice();
    try {
      const left = await api.retryFailedBranches();
      onRefreshEngine();
      if (left === 0) {
        onNotify("ok", "异常输出设备已恢复");
      } else {
        onNotify("warn", `仍有 ${left} 台设备暂不可用`);
      }
    } catch (e) {
      onNotify("danger", String(e));
    } finally {
      engineBusy = false;
    }
  }

  async function refreshDriverSnapshot() {
    const nextHealth = await api.getDriverHealth().catch(() => driverHealth);
    if (nextHealth) onDriverHealthUpdated(nextHealth);
  }

  async function handleRetryVirtualAudio() {
    if (virtBusy) return;
    virtBusy = true;
    virtActionMsg = null;
    try {
      const next = await api.retryVirtualAudio();
      await refreshDriverSnapshot();
      onRefreshEngine();
      virtActionMsg = next.available
        ? { kind: "ok", text: "多设备音频驱动已重新连接" }
        : { kind: "warn", text: next.message };
    } catch (e) {
      virtActionMsg = { kind: "danger", text: String(e) };
    } finally {
      virtBusy = false;
    }
  }

  async function handleRepairVirtualDriver() {
    if (virtBusy) return;
    virtBusy = true;
    virtActionMsg = null;
    try {
      const next = await api.repairVirtualDriver();
      await refreshDriverSnapshot();
      onRefreshEngine();
      virtActionMsg = next.available
        ? { kind: "ok", text: "多设备音频驱动已修复并恢复可用" }
        : { kind: "warn", text: next.message };
    } catch (e) {
      await refreshDriverSnapshot();
      virtActionMsg = { kind: "danger", text: String(e) };
    } finally {
      virtBusy = false;
    }
  }

  async function copyDriverDetail() {
    if (!diagDetailText) return;
    try {
      await navigator.clipboard.writeText(diagDetailText);
      detailCopied = true;
      if (copiedTimer !== undefined) window.clearTimeout(copiedTimer);
      copiedTimer = window.setTimeout(() => {
        detailCopied = false;
        copiedTimer = undefined;
      }, 1800);
      toast.ok("已复制技术诊断详情");
    } catch {
      toast.error("复制失败，请手动选中文本复制");
    }
  }
</script>

<div class="engine flex flex-col gap-3" data-testid="settings-engine-view">
  <!-- 缓冲策略 -->
  <section class="card p-4">
    <h3 class="font-semibold">
      缓冲延迟
    </h3>

    <div class="profiles mt-3 grid grid-cols-3" role="group" aria-label="缓冲延迟档位">
      {#each BUFFER_PROFILES as bp (bp.id)}
        <button
          type="button"
          class="option-card"
          class:option-card-active={settings.buffer_profile === bp.id}
          aria-pressed={settings.buffer_profile === bp.id}
          disabled={engineBusy}
          onclick={() => saveEngineConfig(bp.id, settings.virtual_cable_count)}
        >
          <div class="flex items-center justify-between gap-1">
            <span class="font-semibold">{bp.name}</span>
            <span class="tnum latency">{bp.latency}</span>
          </div>
          <div class="mt-3 flex items-center justify-between">
            <span class="secondary">{bp.desc}</span>
            {#if settings.buffer_profile === bp.id}<UiIcon name="check" />{/if}
          </div>
        </button>
      {/each}
    </div>
  </section>

  {#if platform.driverTools}
  <!-- 多设备通道上限 -->
  <section class="card flex flex-wrap items-center justify-between gap-3 py-3">
    <div class="flex flex-col gap-1">
      <div class="flex items-center gap-2">
        <h3 class="font-semibold">
          多设备通道上限
        </h3>
        {#if driverReady && matrixStatus}
          <span class="tnum secondary">
            已用 {matrixStatus.active_cables} / {settings.virtual_cable_count} 路
          </span>
        {:else if !driverReady}
          <span class="secondary">驱动未就绪</span>
        {/if}
      </div>
      <p class="secondary">
        按需自动分配多路输出通道，闲置后自动释放
      </p>
    </div>

    <div class="w-36">
      <SelectMenu
        options={CABLE_OPTIONS}
        value={String(settings.virtual_cable_count)}
        disabled={engineBusy}
        ariaLabel="选择多设备通道上限"
        testId="settings-cable-count-select"
        onSelect={(v) => saveEngineConfig(settings.buffer_profile, Number(v))}
      />
    </div>
  </section>

  <!-- 多设备音频驱动 -->
  <section class="card py-3" data-testid="settings-driver-health-card">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-2">
          <h3 class="font-semibold">
            多设备音频驱动
          </h3>
          <span class="driver-state chip {driverSummary.badgeCls}" data-testid="driver-status-badge">
            {driverSummary.badgeText}
          </span>
        </div>
        <p class="mt-1 secondary">
          {driverSummary.friendlyDesc}
        </p>
      </div>

      <div class="flex shrink-0 flex-wrap items-center gap-1.5">
        {#if virtualStatus && !virtualStatus.available}
          {#if virtualStatus.repairable || driverHealth?.repairable}
            <button
              type="button"
              class="btn btn-primary"
              disabled={virtBusy || engineBusy}
              data-testid="btn-repair-driver"
              onclick={handleRepairVirtualDriver}
            >
              {virtBusy ? "修复中…" : "一键修复"}
            </button>
          {/if}
          <button
            type="button"
            class="btn btn-secondary"
            disabled={virtBusy || engineBusy}
            data-testid="btn-retry-virt"
            onclick={handleRetryVirtualAudio}
          >
            重试连接
          </button>
        {:else}
          <button
            type="button"
            class="btn btn-secondary"
            disabled={engineBusy || virtBusy}
            onclick={handleRestartEngine}
          >
            <UiIcon name="refresh" size={14} />
            <span>刷新状态</span>
          </button>
        {/if}
      </div>
    </div>

    {#if virtActionMsg}
      <AlertBanner
        kind={virtActionMsg.kind}
        text={virtActionMsg.text}
        extraClass="mt-3"
        dismissLabel="关闭驱动操作提示"
        onDismiss={() => (virtActionMsg = null)}
      />
    {/if}

    {#if failedOutputs.length > 0}
      <div class="mt-3 flex flex-col gap-1.5">
        {#each failedOutputs as out (out.endpoint_id)}
          <div class="alert-banner alert-banner-warn items-center">
            <span class="min-w-0 flex-1 truncate">
              输出设备「{out.label}」暂时无响应
            </span>
            <button
              type="button"
              class="btn btn-secondary shrink-0"
              disabled={engineBusy}
              onclick={handleRetryFailed}
            >
              重试
            </button>
          </div>
        {/each}
      </div>
    {/if}

    <!-- 同级操作统一采用 btn-secondary btn-sm，保持圆角与高度严格一致 -->
    <div class="engine-actions mt-3 flex flex-wrap items-center gap-2.5 pt-3">
      <button
        type="button"
        class="btn btn-secondary"
        aria-expanded={showDriverDetails}
        data-testid="btn-toggle-driver-details"
        onclick={() => (showDriverDetails = !showDriverDetails)}
      >
        <span class="inline-flex transition-transform duration-150" style:transform={showDriverDetails ? "rotate(180deg)" : "rotate(0deg)"}>
          <UiIcon name="chevron-down" size={14} />
        </span>
        <span>{showDriverDetails ? "收起技术详情" : "技术详情"}</span>
      </button>
      <button
        type="button"
        class="btn btn-secondary"
        disabled={debugBusy}
        data-testid="btn-export-driver-diag"
        onclick={onExportDiagReport}
      >
        <UiIcon name="download" />
        <span>导出诊断报告</span>
      </button>
    </div>

    {#if showDriverDetails}
      <div class="mt-3 flex flex-col gap-2.5" data-testid="driver-tech-details">
        {#if driverHealth}
          <div class="flex flex-wrap items-center gap-1.5" data-testid="driver-health-chips">
            <span
              class="chip {driverHealth.service_registered
                ? 'chip-success'
                : driverHealth.driver_files_present
                  ? 'chip-warning'
                  : 'chip-danger'}"
            >
              驱动包：{driverHealth.service_registered
                ? "已注册"
                : driverHealth.driver_files_present
                  ? "仅暂存"
                  : "缺失"}
            </span>
            <span class="chip {driverHealth.vhci_interface_present ? 'chip-success' : 'chip-danger'}">
              UDE 控制器：{driverHealth.vhci_interface_present ? "在线" : "节点缺失"}
            </span>
            <span
              class="chip {driverHealth.vhci_accessible
                ? 'chip-success'
                : driverHealth.vhci_interface_present
                  ? 'chip-warning'
                  : 'chip-neutral'}"
            >
              总线权限：{driverHealth.vhci_accessible
                ? "可读写"
                : driverHealth.vhci_open_error_code
                  ? `受限 (${driverHealth.vhci_open_error_code})`
                  : "未连接"}
            </span>
            <span class="chip {driverHealth.vc_runtime_ok ? 'chip-success' : 'chip-danger'}">
              VC++ 运行库：{driverHealth.vc_runtime_ok ? "完整" : "缺依赖"}
            </span>
          </div>
        {/if}

        {#if diagDetailText}
          <div
            class="surface-well relative rounded-lg px-3 py-2 pr-16 font-mono text-[length:var(--text-2xs)] leading-relaxed whitespace-pre-wrap break-all select-text"
            style:color="var(--text-secondary)"
            data-testid="driver-health-detail"
          >
            <button
              type="button"
              class="btn btn-secondary btn-xs absolute top-1.5 right-1.5"
              aria-label="复制技术诊断详情"
              data-testid="btn-copy-driver-detail"
              onclick={copyDriverDetail}
            >
              <UiIcon name={detailCopied ? "check" : "copy"} size={11} />
              <span>{detailCopied ? "已复制" : "复制"}</span>
            </button>
            {diagDetailText}
          </div>
        {/if}

        {#if !driverReady}
          <div
            class="surface-well flex items-center gap-2 rounded-lg px-3 py-2 text-[length:var(--text-2xs)]"
            style:color="var(--text-tertiary)"
            data-testid="driver-inactive-routes-hint"
          >
            <UiIcon name="info" size={14} class="shrink-0" />
            <span>虚拟驱动未启动，暂无活跃多设备通路</span>
          </div>
        {:else if matrixStatus && matrixStatus.outputs.length > 0}
          <div class="flex flex-col gap-1.5">
            {#each matrixStatus.outputs as out (out.endpoint_id)}
              <div class="surface-well flex items-center justify-between gap-2 rounded-lg px-3 py-2">
                <div class="min-w-0">
                  <div class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                    {out.label}
                  </div>
                  <div class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                    {out.feed_count} 路 · 水位 {Math.round(out.fill_ratio * 100)}% · 延迟 {out.buffer_latency_ms.toFixed(0)} ms
                  </div>
                </div>
                <div class="flex shrink-0 items-center gap-1.5">
                  {#if out.state === "failed"}
                    <button
                      type="button"
                      class="btn btn-secondary"
                      disabled={engineBusy}
                      onclick={handleRetryFailed}
                    >
                      重试
                    </button>
                  {/if}
                  <span
                    class="chip {out.state === 'running' ? 'chip-success' : out.state === 'failed' ? 'chip-danger' : 'chip-neutral'}"
                  >
                    {out.state === "running" ? "正常" : out.state === "failed" ? "异常" : out.state}
                  </span>
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </section>
  {:else}
    <p class="text-[length:var(--text-xs)]" style:color="var(--text-secondary)">当前平台由系统管理音频通道。</p>
  {/if}
</div>

<style>
  .engine { font-size: var(--text-sm); }
  section.card {
    padding-inline: clamp(14px, 2.3vw, 18px);
    box-shadow: none;
  }
  h3 {
    font-size: calc(var(--text-base) + 1px);
    line-height: var(--leading-heading);
  }
  .secondary { color: var(--text-secondary); }
  .profiles { gap: clamp(10px, 1.8vw, 14px); }
  .option-card {
    background: transparent;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-sm);
    padding: clamp(10px, calc(4vw - 15px), 16px);
    color: var(--text-primary);
  }
  .option-card:hover:not(:disabled) { background: var(--surface-card-hover); }
  .option-card-active, .option-card-active:hover:not(:disabled) {
    border-color: var(--color-accent);
    box-shadow: inset 0 0 0 0.5px var(--color-accent);
  }
  .latency, .option-card-active :global(svg) { color: var(--color-accent-text); }
  .driver-state {
    padding: 0;
    background: transparent;
    font-size: var(--text-sm);
    gap: 6px;
  }
  .driver-state::before {
    content: "";
    width: 6px;
    height: 6px;
    background: currentColor;
    border-radius: 50%;
  }
  .btn { font-size: var(--text-sm); gap: 8px; }
  .engine-actions { border-top: 1px solid var(--border-default); }
</style>
