<script lang="ts">
  /**
   * 单应用音频卡片（单应用控音 + 设备定向 + 分路增益）。
   *
   * 语义隔离约束（不可合并）：
   * - 第一组：端点级「原设备音量」（ISimpleAudioVolume，支持滚轮微调：±2%、Shift ±1%、Ctrl ±5%）
   * - 第二组：引擎级「分路增益」（仅 Multi-Out 模式下呈现，按分支独立比例调节，提示会话音量会同时影响所有分路）
   * - 铁律 13：SetPersistedDefaultAudioEndpoint 仅对新流生效，必须原样展示 `RouteResult.notice`。
   */
  import { api, wheelStep } from "../lib/api";
  import type { AppRow, EndpointItem, RouteResult } from "../lib/api";
  import MeterBar from "./MeterBar.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    row: AppRow;
    outputs: EndpointItem[];
    defaultOutputId?: string | null;
    onChanged?: () => void;
    onOpenDrawer?: () => void;
  }

  let { row, outputs, defaultOutputId = null, onChanged, onOpenDrawer }: Props = $props();

  let expanded = $state(false);
  let busy = $state(false);
  let routeNotice = $state<string | null>(null);
  let noticeIsWarn = $state(false);

  let volPct = $derived(Math.round(row.session_volume * 100));
  let routeValue = $derived(row.routed_endpoint_id ?? "");
  const isMultiOut = $derived(row.multi_out || row.branch_gains.length > 0);
  const appGlyphText = $derived.by(() => {
    const clean = (row.exe_name || "?").replace(/\.exe$/i, "");
    return clean.slice(0, 1).toUpperCase();
  });

  async function setVolume(next01: number) {
    const v = Math.max(0, Math.min(1, next01));
    busy = true;
    try {
      await api.setSessionVolume(row.hash, v);
      onChanged?.();
    } finally {
      busy = false;
    }
  }

  async function setMute(m: boolean) {
    busy = true;
    try {
      await api.setSessionMute(row.hash, m);
      onChanged?.();
    } finally {
      busy = false;
    }
  }

  async function setRatio(index: number, ratio: number) {
    busy = true;
    try {
      await api.setBranchRatio(index, Math.max(0, Math.min(1, ratio)));
      onChanged?.();
    } finally {
      busy = false;
    }
  }

  async function routeTo(endpointId: string) {
    if (busy) return;
    if (row.pid <= 0) {
      routeNotice =
        "读不到该应用的进程 ID（可能是管理员权限运行的程序），无法单独换设备。请以普通权限重启该应用后重试。";
      noticeIsWarn = true;
      return;
    }

    busy = true;
    routeNotice = null;
    try {
      if (!endpointId) {
        const ok = await api.restoreAppRouting(row.pid);
        routeNotice = ok ? "已恢复为系统默认输出。" : "恢复失败。";
        noticeIsWarn = !ok;
      } else {
        const res: RouteResult = await api.routeApp(row.pid, endpointId);
        routeNotice = res.notice;
        noticeIsWarn = res.degraded || !res.ok;
        if (res.ok) {
          await api.rememberAppRoute(row.exe_name, res.endpoint_id).catch(() => {});
        }
      }
      onChanged?.();
    } catch (e) {
      routeNotice = `设置失败：${e}`;
      noticeIsWarn = true;
    } finally {
      busy = false;
    }
  }

  function onWheel(e: WheelEvent) {
    e.preventDefault();
    void setVolume(row.session_volume + wheelStep(e));
  }

  const defaultLabel = $derived.by(() => {
    if (!defaultOutputId) return "跟随系统默认";
    const found = outputs.find((o) => o.endpoint_id === defaultOutputId);
    return found ? `跟随默认（${found.friendly_name}）` : "跟随系统默认";
  });
</script>

<article
  class="app-card"
  class:app-card-idle={!row.active}
  data-testid="app-card"
>
  <!-- 顶部标题与状态动作行 -->
  <div class="flex items-center gap-2">
    <span
      class="app-glyph"
      class:app-glyph-active={row.active && !row.session_muted}
      class:app-glyph-muted={row.session_muted}
      aria-hidden="true"
    >
      {appGlyphText}
    </span>

    <div class="min-w-0 flex-1">
      <div class="flex items-center gap-1.5">
        <span class="truncate app-title" title={row.exe_name}>
          {row.exe_readable ? row.exe_name : `${row.exe_name}（系统会话）`}
        </span>
        {#if isMultiOut}
          <span class="chip chip-success shrink-0">多路输出</span>
        {/if}
      </div>
    </div>

    {#if row.session_count > 1}
      <button
        type="button"
        class="btn btn-ghost btn-sm tnum"
        onclick={() => (expanded = !expanded)}
        aria-expanded={expanded}
        title="查看合并会话信息"
      >
        <span>{row.session_count} 会话</span>
        <UiIcon name={expanded ? "chevron-down" : "chevron-right"} size={11} />
      </button>
    {/if}

    <button
      type="button"
      class="btn btn-ghost btn-icon"
      class:mute-btn-on={row.session_muted}
      onclick={() => setMute(!row.session_muted)}
      title={row.session_muted ? "取消静音" : "静音"}
      aria-label={row.session_muted ? "取消静音" : "静音"}
    >
      <UiIcon name={row.session_muted ? "volume-off" : "volume-on"} size={14} />
    </button>
  </div>

  <!-- 定向输出选择器 -->
  <div class="mt-2 flex items-center gap-1.5">
    <span class="card-label shrink-0">输出到</span>
    <select
      class="selx"
      value={routeValue}
      disabled={busy || row.pid <= 0}
      onchange={(e) => routeTo((e.currentTarget as HTMLSelectElement).value)}
      title={row.pid <= 0
        ? "读不到进程 ID（管理员权限或系统进程），无法单独定向"
        : "把该应用的声音送到指定设备（对新启动的播放生效）"}
    >
      <option value="">{defaultLabel}</option>
      {#each outputs as o (o.endpoint_id)}
        <option value={o.endpoint_id}>{o.friendly_name}</option>
      {/each}
    </select>
  </div>

  {#if !row.exe_readable || row.pid <= 0}
    <p class="mt-1 text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
      当前应用受系统权限隔离，仅支持调节音量，不可单独切换输出设备。
    </p>
  {/if}

  {#if !isMultiOut && outputs.length >= 2}
    <button
      type="button"
      class="btn btn-secondary btn-sm mt-1.5 w-full justify-center"
      onclick={() => onOpenDrawer?.()}
      title="展开路由抽屉，为应用开启多设备同步输出"
    >
      <UiIcon name="multi-split" size={13} />
      <span>开启多设备同播</span>
    </button>
  {/if}

  <!-- 持久化路由结果反馈（铁律 13） -->
  {#if routeNotice}
    <div
      class="mt-1.5 flex items-start gap-1.5 rounded-lg border px-2 py-1"
      class:notice-warn={noticeIsWarn}
      class:notice-ok={!noticeIsWarn}
    >
      <UiIcon
        name={noticeIsWarn ? "warning" : "info"}
        size={12}
        class="mt-0.5 shrink-0 {noticeIsWarn ? 'notice-warn-text' : 'notice-ok-text'}"
      />
      <p
        class="flex-1 text-[length:var(--text-2xs)] leading-snug"
        class:notice-warn-text={noticeIsWarn}
        class:notice-ok-text={!noticeIsWarn}
      >
        {routeNotice}
      </p>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
        onclick={() => (routeNotice = null)}
        aria-label="关闭提示"
      >
        <UiIcon name="close" size={11} />
      </button>
    </div>
  {/if}

  <!-- 降级提示 -->
  {#if row.notice}
    <div class="mt-1.5 flex items-start gap-1.5 rounded-lg border px-2 py-1 notice-warn">
      <UiIcon name="warning" size={12} class="mt-0.5 shrink-0 notice-warn-text" />
      <span class="text-[length:var(--text-2xs)] leading-snug notice-warn-text">{row.notice}</span>
    </div>
  {/if}

  <!-- 第一组：端点级「原设备音量」 + 会话电平 -->
  <div class="mt-2">
    <div class="flex items-baseline justify-between">
      <span class="card-label">原设备音量</span>
      <span class="card-value tnum">{volPct}%</span>
    </div>
    <input
      type="range"
      class="rng mt-1"
      min="0"
      max="100"
      value={volPct}
      oninput={(e) => setVolume(Number(e.currentTarget.value) / 100)}
      onwheel={onWheel}
      aria-label="原设备音量"
    />
    <div class="mt-1.5">
      <MeterBar source={{ session: row.hash }} height={2} tone="output" peakHoldMs={0} />
    </div>
  </div>

  <!-- 第二组：引擎级「分路增益」（仅 Multi-Out，与原设备音量保持清晰分区） -->
  {#if row.branch_gains.length > 0}
    <div class="branch-zone mt-2.5">
      <div class="flex items-center justify-between">
        <span class="card-label-strong">分路增益</span>
        <span class="text-[length:var(--text-2xs)] tnum" style:color="var(--text-quaternary)">
          {row.branch_gains.length} 路独立比例
        </span>
      </div>

      <div class="mt-1.5 space-y-1.5">
        {#each row.branch_gains as bg (bg.index)}
          <div>
            <div class="flex items-baseline justify-between gap-2">
              <span class="truncate card-label" title={bg.label}>{bg.label}</span>
              <span class="card-value tnum shrink-0">
                {Math.round(bg.ratio * 100)}%
                {#if bg.ratio !== 1 && row.session_volume !== 1}
                  <span style:color="var(--text-quaternary)">· 实际 {Math.round(bg.effective * 100)}%</span>
                {/if}
              </span>
            </div>
            <input
              type="range"
              class="rng rng-compact mt-1"
              min="0"
              max="100"
              value={Math.round(bg.ratio * 100)}
              oninput={(e) => setRatio(bg.index, Number(e.currentTarget.value) / 100)}
              aria-label="分路增益 {bg.label}"
            />
          </div>
        {/each}
      </div>

      <div class="mt-1.5 flex items-center gap-1 text-[length:var(--text-2xs)] leading-tight"
           style:color="var(--color-warning-text)">
        <UiIcon name="info" size={11} class="shrink-0" />
        <span>会话音量会同时影响所有分路</span>
      </div>
    </div>
  {/if}

  {#if expanded && row.session_count > 1}
    <div class="mt-2 flex items-center justify-between border-t pt-1.5 text-[length:var(--text-2xs)]"
         style:border-color="var(--border-subtle)"
         style:color="var(--text-quaternary)">
      <span>已合并 {row.session_count} 个音频会话（主会话）</span>
      <span class="tnum font-mono">0x{row.hash.toString(16)}</span>
    </div>
  {/if}
</article>

<style>
  .app-card {
    padding: 9px 10px;
    border: 1px solid var(--border-subtle);
    border-top-color: var(--border-highlight);
    border-radius: var(--radius-card);
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }

  .app-card:hover {
    background: var(--surface-card-hover);
    border-color: var(--border-default);
  }

  .app-card-idle {
    opacity: 0.72;
  }

  .app-glyph {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 22px;
    height: 22px;
    border-radius: 6.5px;
    font-size: var(--text-xs);
    font-weight: 650;
    color: var(--text-tertiary);
    background: var(--surface-inset);
    transition:
      color var(--dur-fast) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple);
  }

  .app-glyph-active {
    color: var(--color-accent-hover);
    background: var(--color-accent-soft);
  }

  .app-glyph-muted {
    color: var(--color-danger-text);
    background: var(--color-danger-soft);
  }

  .app-title {
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-heading);
    line-height: var(--leading-heading);
    color: var(--text-primary);
  }

  .card-label {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .card-label-strong {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-secondary);
  }

  .card-value {
    font-size: var(--text-xs);
    font-weight: 550;
    color: var(--text-secondary);
  }

  .branch-zone {
    padding: 7px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }

  .mute-btn-on {
    color: var(--color-danger-text);
    background: var(--color-danger-soft);
  }
  .mute-btn-on:hover:not(:disabled) {
    color: var(--color-danger-text);
    background: var(--color-danger-soft);
  }
</style>
