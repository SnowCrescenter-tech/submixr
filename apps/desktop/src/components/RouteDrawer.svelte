<script lang="ts">
  /**
   * 路由与 DSP 右侧抽屉（展开后总宽 720px 中的右侧 340px）。
   *
   * 重构重点：
   * - 将原重复的「设备指派」与「延迟补偿」整合为同一张设备映射卡（Apple §16 Grouping & Mapping）。
   * - 真实按 `endpoint_id` 匹配 `engine.branches` 回显当前 `delay_ms`，修复旧代码硬编码 `value="0"` 缺陷。
   * - 保留全部勾选回滚、分支就绪率、失败重试、虚拟音频异常提示、定向路由说明与唯一 DSP 面板。
   * - 收起时严格维持 `w-0 overflow-hidden`，绝不挤压主区域宽度。
   */
  import { api } from "../lib/api";
  import DspPanel from "./DspPanel.svelte";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import UiIcon from "./icons/UiIcon.svelte";
  import type {
    DeviceOption,
    RouteSupport,
    AudioEngineStatus,
    VirtualAudioStatus,
  } from "../lib/api";

  interface Props {
    open: boolean;
    onClose?: () => void;
  }

  let { open, onClose }: Props = $props();

  let devices = $state<DeviceOption[]>([]);
  let selected = $state<Set<number>>(new Set());
  let engine = $state<AudioEngineStatus | null>(null);
  let switching = $state(false);
  let engineNotice = $state<string | null>(null);
  let retrying = $state(false);
  let virtStatus = $state<VirtualAudioStatus | null>(null);
  let loading = $state(false);

  // 本地延迟拖拽预览表（键为 endpoint_id），松手发后端并按后端快照刷新
  let delayOverrides = $state<Record<string, number>>({});

  let routeSupport = $state<RouteSupport | null>(null);
  let routeNotice = $state<string | null>(null);
  let noticeIsWarning = $state(false);

  async function refreshVirtStatus() {
    try {
      virtStatus = await api.getVirtualAudioStatus();
    } catch {
      /* ignore */
    }
  }

  async function refreshEngine() {
    try {
      engine = await api.getAudioEngineStatus();
      if (engine.branches.length > 0 && devices.length > 0) {
        const want = new Set<number>();
        for (const b of engine.branches) {
          if (b.state === "stopped") continue;
          const idx = devices.findIndex((d) => d.endpoint_id === b.endpoint_id);
          if (idx >= 0) want.add(idx);
        }
        if (!switching && want.size > 0) selected = want;
      }
      // 清空已由后端最新状态覆盖的临时拖拽预览
      delayOverrides = {};
    } catch (e) {
      engineNotice = `读取数据面状态失败：${e}`;
    }
  }

  async function retryBranches() {
    if (retrying) return;
    retrying = true;
    engineNotice = null;
    try {
      const n = await api.retryFailedBranches();
      engineNotice = n > 0 ? `已恢复 ${n} 条分支` : "重试完成，但没有分支恢复（设备可能仍被占用）";
      await refreshEngine();
    } catch (e) {
      engineNotice = `重试失败：${e}`;
    } finally {
      retrying = false;
    }
  }

  async function restartEngine() {
    if (switching) return;
    switching = true;
    engineNotice = null;
    try {
      const n = await api.restartAudioEngine();
      engineNotice = `数据面已重启，接 ${n} 条分支`;
      await refreshEngine();
    } catch (e) {
      engineNotice = `重启失败：${e}`;
    } finally {
      switching = false;
    }
  }

  async function refresh() {
    loading = true;
    try {
      devices = await api.listDevices();
    } finally {
      loading = false;
    }
  }

  async function ensureRouteSupport() {
    if (routeSupport !== null) return;
    try {
      routeSupport = await api.probeRouteSupport();
    } catch (e) {
      routeSupport = {
        available: false,
        iid: null,
        variant: null,
        reason: String(e),
        usbip_driver_installed: false,
      };
    }
  }

  // 只在抽屉由关到开边沿刷新一次（严格遵守铁律 10，绝不写死循环）
  let lastOpen = false;
  $effect(() => {
    if (open && !lastOpen) {
      lastOpen = true;
      void (async () => {
        await refresh();
        await Promise.all([refreshEngine(), refreshVirtStatus(), ensureRouteSupport()]);
      })();
    } else if (!open && lastOpen) {
      lastOpen = false;
    }
  });

  async function toggleDevice(idx: number) {
    const before = new Set(selected);
    if (selected.has(idx)) selected.delete(idx);
    else selected.add(idx);
    selected = new Set(selected);

    switching = true;
    engineNotice = null;
    try {
      // ① 真正驱动音频数据面（失败抛异常并回滚）
      await api.setAudioTargets([...selected]);
      // ② 同步更新配置层语义
      try {
        await api.setAppBranches("*", [...selected]);
      } catch {
        /* 配置层失败不阻断已生效的数据面 */
      }
    } catch (e) {
      // 回滚勾选状态，杜绝假成功
      selected = before;
      engineNotice = `勾选未生效：${e}`;
      return;
    } finally {
      switching = false;
    }
    await refreshEngine();
  }

  /** 读取设备真实延迟补偿 ms（优先拖动中的预览，其次引擎当前分支快照） */
  function readDelayMs(endpointId: string): number {
    if (Object.prototype.hasOwnProperty.call(delayOverrides, endpointId)) {
      return delayOverrides[endpointId];
    }
    const branch = engine?.branches.find((b) => b.endpoint_id === endpointId);
    return branch ? branch.delay_ms : 0;
  }

  function findBranchForDevice(endpointId: string) {
    return engine?.branches.find((b) => b.endpoint_id === endpointId) ?? null;
  }

  function onDelayInput(endpointId: string, ms: number) {
    delayOverrides = { ...delayOverrides, [endpointId]: ms };
  }

  async function commitDelay(index: number, endpointId: string, ms: number) {
    delayOverrides = { ...delayOverrides, [endpointId]: ms };
    try {
      await api.setBranchDelay(index, ms);
      await refreshEngine();
    } catch (e) {
      engineNotice = `延迟设置失败：${e}`;
    }
  }
</script>

<aside
  class="drawer flex h-full shrink-0 flex-col transition-opacity duration-150
         {open ? 'w-[340px] border-l' : 'w-0 overflow-hidden border-l-0'}"
  class:pointer-events-none={!open}
  class:opacity-0={!open}
  data-testid="route-drawer"
  aria-hidden={!open}
>
  <header class="drawer-header flex items-center justify-between px-3.5 py-2.5">
    <div class="flex items-center gap-1.5">
      <UiIcon name="sliders" size={14} class="text-[var(--color-accent-hover)]" />
      <h2 class="drawer-title">路由与 DSP</h2>
    </div>
    <div class="flex items-center gap-1">
      <button
        type="button"
        class="btn btn-ghost btn-icon"
        onclick={() => {
          void refresh();
          void refreshEngine();
        }}
        title="刷新设备与数据面状态"
        aria-label="刷新设备列表"
      >
        <UiIcon name="refresh" size={13} />
      </button>
      {#if onClose}
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          onclick={onClose}
          title="收起右侧抽屉"
          aria-label="收起抽屉"
        >
          <UiIcon name="close" size={13} />
        </button>
      {/if}
    </div>
  </header>

  <div class="min-h-0 flex-1 overflow-y-auto px-3.5 py-2.5">
    <!-- 通路 B 不可用告警 -->
    {#if routeSupport && !routeSupport.available}
      <div class="banner banner-warn mb-2.5">
        <div class="flex items-center gap-1.5">
          <UiIcon name="warning" size={13} class="shrink-0 notice-warn-text" />
          <p class="banner-title">定向路由不可用</p>
        </div>
        <p class="banner-body">
          {routeSupport.reason ?? "系统接口未响应"}；其余功能（音量、静音、Multi-Out）不受影响。
        </p>
      </div>
    {/if}

    <!-- USB/IP 驱动未安装降级说明 -->
    {#if routeSupport && !routeSupport.usbip_driver_installed}
      <div class="banner banner-info mb-2.5">
        <div class="flex items-center gap-1.5">
          <UiIcon name="info" size={13} class="shrink-0 notice-info-text" />
          <p class="banner-title-info">虚拟音频驱动未安装</p>
        </div>
        <p class="banner-body-info">以下功能当前不可用：</p>
        <ul class="banner-list">
          <li>同音源多设备输出</li>
          <li>虚拟麦克风降噪</li>
        </ul>
        <p class="banner-body">
          单应用音量/静音、单应用换设备、均衡器均不受影响。请在安装程序中勾选「虚拟音频支持」。
        </p>
      </div>
    {/if}

    <!-- 虚拟音频子系统异常状态（仅异常时显示） -->
    {#if virtStatus && !virtStatus.available && virtStatus.status !== "starting"}
      <div class="banner banner-info mb-2.5">
        <div class="flex items-center gap-1.5">
          <UiIcon name="info" size={13} class="shrink-0 notice-info-text" />
          <p class="banner-title-info">虚拟音频不可用</p>
        </div>
        <p class="banner-body-info">{virtStatus.message}</p>
        <p class="banner-fine tnum">
          状态：{virtStatus.status}
          {#if virtStatus.cable_count > 0}· 已挂载 {virtStatus.cable_count} 条线缆{/if}
        </p>
        <button type="button" class="btn btn-primary btn-sm mt-2 w-full" onclick={refreshVirtStatus}>
          重新检测
        </button>
      </div>
    {/if}

    {#if routeNotice}
      <div
        class="mb-2.5 flex items-start gap-1.5 rounded-lg border px-2.5 py-1.5"
        class:notice-warn={noticeIsWarning}
        class:notice-ok={!noticeIsWarning}
      >
        <UiIcon
          name={noticeIsWarning ? "warning" : "info"}
          size={12}
          class="mt-0.5 shrink-0 {noticeIsWarning ? 'notice-warn-text' : 'notice-ok-text'}"
        />
        <p
          class="flex-1 text-[length:var(--text-2xs)] leading-snug"
          class:notice-warn-text={noticeIsWarning}
          class:notice-ok-text={!noticeIsWarning}
        >
          {routeNotice}
        </p>
        <button
          type="button"
          class="btn btn-ghost btn-sm shrink-0 py-0 px-1"
          onclick={() => (routeNotice = null)}
        >
          知道了
        </button>
      </div>
    {/if}

    <!-- 多设备输出与数据面状态摘要 -->
    <section>
      <div class="flex items-center justify-between">
        <h3 class="section-label">多路输出与延迟补偿</h3>
        {#if engine}
          <span class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            就绪 {engine.ready_branches}/{engine.branches.length}
          </span>
        {/if}
      </div>

      {#if engine}
        <div class="card mt-1.5 p-2.5">
          <div class="flex items-center justify-between gap-2">
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span
                  class="status-dot"
                  class:status-dot-ok={engine.running && engine.failed_branches === 0}
                  class:status-dot-warn={engine.failed_branches > 0 || !engine.running}
                ></span>
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {#if engine.running}
                    正在送往 <span class="tnum">{engine.ready_branches}/{engine.branches.length}</span> 台设备
                  {:else}
                    数据面未运行
                  {/if}
                </span>
              </div>
              <p class="mt-0.5 truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                音源：{engine.source_label}
                <span style:color={engine.source_active ? "var(--color-success-text)" : "var(--text-quaternary)"}>
                  {engine.source_active ? "· 有音频流入" : "· 当前无音频"}
                </span>
              </p>
            </div>

            {#if engine.failed_branches > 0}
              <button
                type="button"
                class="btn btn-primary btn-sm shrink-0"
                disabled={retrying}
                onclick={retryBranches}
                title="重试失败的分支（若设备被占用，请先关闭占用程序）"
              >
                <UiIcon name="auto-heal" size={12} />
                <span>{retrying ? "重试中…" : `重试 ${engine.failed_branches} 条`}</span>
              </button>
            {:else}
              <button
                type="button"
                class="btn btn-secondary btn-sm shrink-0"
                disabled={switching}
                onclick={restartEngine}
                title="重建数据面分支"
              >
                {switching ? "重启中…" : "重启"}
              </button>
            {/if}
          </div>

          {#each engine.branches.filter((b) => b.state === "failed") as b (b.endpoint_id)}
            <p class="mt-1.5 rounded px-1.5 py-1 text-[length:var(--text-2xs)] leading-snug"
               style:background="var(--color-warning-soft)"
               style:color="var(--color-warning-text)">
              {b.label}：{b.error ?? "启动失败"}
            </p>
          {/each}

          {#if engine.default_source !== "system_default" && engine.notice}
            <p class="mt-1.5 text-[length:var(--text-2xs)] leading-snug" style:color="var(--color-warning-text)">
              {engine.notice}
            </p>
          {/if}
        </div>
      {/if}

      {#if engineNotice}
        <div class="mt-2 flex items-start justify-between gap-2 rounded-lg border px-2.5 py-1.5 notice-warn">
          <p class="text-[length:var(--text-2xs)] leading-snug notice-warn-text">{engineNotice}</p>
          <button
            type="button"
            class="btn btn-ghost btn-sm shrink-0 py-0 px-1"
            onclick={() => (engineNotice = null)}
          >
            知道了
          </button>
        </div>
      {/if}

      {#if switching}
        <p class="mt-1.5 text-[length:var(--text-2xs)]" style:color="var(--color-warning-text)">
          正在重建分路，会有一次短暂断音…
        </p>
      {/if}

      {#if loading}
        <p class="empty-hint mt-2">正在加载设备列表…</p>
      {:else if devices.length === 0}
        <div class="empty-card mt-2">
          <p class="empty-card-title">还没有可用的分路设备</p>
          <p class="empty-card-body">
            确认音频设备已接入后点击刷新，或在主界面点击开启多设备同播。
          </p>
          <button type="button" class="btn btn-primary btn-sm mt-2 w-full" onclick={() => refresh()}>
            重新检测设备
          </button>
        </div>
      {:else}
        <!-- 设备勾选 + 同卡内嵌延迟补偿（消除双列表冗余并精准回显 delay_ms） -->
        <ul class="mt-2 space-y-1.5">
          {#each devices as d (d.endpoint_id)}
            {@const branch = findBranchForDevice(d.endpoint_id)}
            {@const delayMs = readDelayMs(d.endpoint_id)}
            <li class="device-card" class:device-card-selected={selected.has(d.index)} class:opacity-55={!d.online}>
              <label class="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  class="cbx"
                  checked={selected.has(d.index)}
                  onchange={() => toggleDevice(d.index)}
                />
                <DeviceIcon
                  kind={inferDeviceKind(d.label)}
                  size={15}
                  class="text-[var(--text-tertiary)]"
                />
                <span class="min-w-0 flex-1 truncate device-name" title={d.label}>
                  {d.label}
                </span>

                {#if !d.online}
                  <span class="chip chip-warning">已断开</span>
                {:else if branch?.state === "failed"}
                  <span class="chip chip-danger">失败</span>
                {:else if branch?.state === "running"}
                  <span class="chip chip-success">输出中</span>
                {/if}
              </label>

              <!-- 单设备内嵌延迟补偿（±100ms），实时回显后端 delay_ms -->
              <div class="mt-1.5 flex items-center gap-2 border-t pt-1.5"
                   style:border-color="var(--border-subtle)">
                <span class="text-[length:var(--text-2xs)] shrink-0" style:color="var(--text-quaternary)">
                  延迟
                </span>
                <input
                  type="range"
                  class="rng rng-compact min-w-0 flex-1"
                  min="-100"
                  max="100"
                  step="1"
                  value={delayMs}
                  disabled={!d.online}
                  oninput={(e) => onDelayInput(d.endpoint_id, Number(e.currentTarget.value))}
                  onchange={(e) => commitDelay(d.index, d.endpoint_id, Number(e.currentTarget.value))}
                  aria-label="延迟补偿 {d.label}"
                />
                <span class="dsp-value tnum w-12 shrink-0 text-right">
                  {delayMs > 0 ? "+" : ""}{delayMs} ms
                </span>
              </div>
            </li>
          {/each}
        </ul>
        <p class="fine-print mt-1.5">
          延迟补偿（±100 ms）用于对齐不同 DAC 或蓝牙设备的物理延时差。
        </p>
      {/if}
    </section>

    <!-- 定向路由持久化语义说明 -->
    <section class="mt-3.5">
      <h3 class="section-label">定向路由说明</h3>
      <div class="inset-row mt-1.5 space-y-1">
        <p class="fine-print">
          按 <span style:color="var(--text-secondary)">应用</span> 记忆输出偏好，写入后对<b style:color="var(--text-primary)">新启动的播放</b>生效。
        </p>
        <div class="flex items-start gap-1 text-[length:var(--text-2xs)] leading-snug"
             style:color="var(--color-warning-text)">
          <UiIcon name="warning" size={11} class="mt-0.5 shrink-0" />
          <span>正在播放的声音不会立即切换，需重启应用或切歌后走新设备。</span>
        </div>
      </div>
      <button
        type="button"
        class="btn btn-secondary btn-sm mt-1.5 w-full"
        onclick={async () => {
          const ok = await api.clearAllRouting();
          routeNotice = ok ? "已清除全部应用的路由偏好，所有应用恢复系统默认。" : "清除失败。";
          noticeIsWarning = !ok;
        }}
      >
        清除全部路由偏好（恢复系统默认）
      </button>
    </section>

    <!-- DSP 唯一标题实例（DspPanel 内不重复渲染） -->
    <section class="mt-3.5 pb-1">
      <h3 class="section-label mb-1.5">DSP</h3>
      <DspPanel {open} />
    </section>
  </div>
</aside>

<style>
  .drawer {
    border-color: var(--border-subtle);
    background: var(--surface-drawer);
    transition:
      background-color var(--dur-theme) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      opacity var(--dur-fast) var(--ease-apple);
  }

  .drawer-header {
    border-bottom: 1px solid var(--border-subtle);
  }

  .drawer-title {
    font-size: var(--text-sm);
    font-weight: 620;
    letter-spacing: var(--tracking-heading);
    color: var(--text-primary);
  }

  .section-label {
    font-size: var(--text-2xs);
    font-weight: 620;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-tertiary);
  }

  .status-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex-shrink: 0;
  }
  .status-dot-ok {
    background: var(--color-success);
  }
  .status-dot-warn {
    background: var(--color-warning);
  }

  .device-card {
    padding: 7px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-card);
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .device-card:hover {
    background: var(--surface-card-hover);
    border-color: var(--border-default);
  }
  .device-card-selected {
    border-color: var(--border-default);
  }

  .device-name {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-primary);
  }

  .dsp-value {
    font-size: var(--text-2xs);
    font-weight: 550;
    color: var(--text-secondary);
  }

  .inset-row {
    padding: 7px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }

  .fine-print {
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--text-quaternary);
  }

  .empty-hint {
    font-size: var(--text-xs);
    color: var(--text-quaternary);
  }

  .empty-card {
    padding: 10px;
    border: 1px dashed var(--border-default);
    border-radius: var(--radius-md);
    background: var(--surface-inset);
  }
  .empty-card-title {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-secondary);
  }
  .empty-card-body {
    margin-top: 3px;
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--text-tertiary);
  }

  .banner {
    padding: 8px 9px;
    border: 1px solid;
    border-radius: var(--radius-md);
  }
  .banner-warn {
    border-color: var(--border-warn);
    background: var(--color-warning-soft);
  }
  .banner-info {
    border-color: var(--border-info);
    background: var(--color-info-soft);
  }
  .banner-title {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--color-warning-text);
  }
  .banner-title-info {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--color-info-text);
  }
  .banner-body {
    margin-top: 3px;
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--text-secondary);
  }
  .banner-body-info {
    margin-top: 3px;
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--color-info-text);
  }
  .banner-list {
    margin: 2px 0 0 14px;
    list-style: disc;
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--text-secondary);
  }
  .banner-fine {
    margin-top: 4px;
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--text-quaternary);
  }
</style>
