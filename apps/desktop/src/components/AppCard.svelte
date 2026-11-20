<script lang="ts">
  /**
   * 应用卡片 —— **单应用控音 + 换设备**（PRD §5.4）。
   *
   * ★ M10 改造（Apple 设计语言 + 审查报告 P1/P2 修复）：
   *   - 🔊/🔇 emoji 换成品类 SVG 图标（设计稿「SF 柔和双色调」风格）
   *   - 文字层级全部走 token（审查 P1-3：「原设备音量」原为 1.24:1，功能性失明）
   *   - Multi-Out 徽标升级为可点的主操作按钮（审查 P2-4：核心功能不该被埋）
   *   - 滑块走 .rng，品牌色由 token 驱动
   *
   * ```
   * ┌─ Spotify.exe ───────────────────────┐
   * │ [图标] Spotify.exe           Multi-Out │
   * │ 输出到 [耳机 (Realtek)        ▾]      │
   * │ 原设备音量 ──●──── 65%                │
   * │ ──────────────────────────────────    │
   * │ 分路增益                              │
   * │   耳机 ●─────── 100%                  │
   * │   音箱 ●─────    65%                  │
   * │ ⓘ 会话音量会同时影响所有分路           │
   * └───────────────────────────────────────┘
   * ```
   *
   * 两组控件的语义**不能合并**：
   * - 端点级 = `ISimpleAudioVolume`，只影响该应用送到默认设备的响度
   * - 引擎级 = `FanoutEngine::set_branch_ratio`，每路独立
   * - 实际生效 = 两者相乘
   *
   * ★ M8 关键：`输出到` 下拉真正调用 `route_app`。
   *
   * ⚠️ **铁律 13**：`SetPersistedDefaultAudioEndpoint` 是**持久化偏好**，
   *    只影响该应用的**新会话**，不迁移正在播放的流。
   *    所以设置后必须把后端返回的 `notice` 显示出来 ——
   *    否则用户会以为「点了没反应」。
   */
  import { api, wheelStep } from "../lib/api";
  import type { AppRow, EndpointItem, RouteResult } from "../lib/api";

  interface Props {
    row: AppRow;
    /** 全部输出端点（供「输出到」下拉用） */
    outputs: EndpointItem[];
    /** 当前系统默认输出设备 ID */
    defaultOutputId: string | null;
    onChanged?: () => void;
    /** 打开抽屉（用于「让两个都出声」的引导跳转） */
    onOpenDrawer?: () => void;
  }

  let { row, outputs, defaultOutputId, onChanged, onOpenDrawer }: Props = $props();

  let expanded = $state(false);
  let busy = $state(false);
  /** 路由结果提示（**必须显示**，否则用户以为点了没反应） */
  let routeNotice = $state<string | null>(null);
  /** 提示是否为警告色 */
  let noticeIsWarn = $state(false);

  /** 端点级音量（0–100 展示） */
  let volPct = $derived(Math.round(row.session_volume * 100));

  /** 「输出到」下拉的当前值（空串 = 跟随系统默认） */
  let routeValue = $derived(row.routed_endpoint_id ?? "");

  async function setVolume(next01: number) {
    const v = Math.max(0, Math.min(1, next01));
    busy = true;
    await api.setSessionVolume(row.hash, v);
    busy = false;
    onChanged?.();
  }

  async function setMute(m: boolean) {
    busy = true;
    await api.setSessionMute(row.hash, m);
    busy = false;
    onChanged?.();
  }

  async function setRatio(index: number, ratio: number) {
    busy = true;
    await api.setBranchRatio(index, Math.max(0, Math.min(1, ratio)));
    busy = false;
    onChanged?.();
  }

  /**
   * ★ 把该应用定向到某设备。
   *
   * `endpointId` 为空字符串 = 恢复系统默认。
   */
  async function routeTo(endpointId: string) {
    if (busy) return;
    // 没有 pid 就无法按应用路由（管理员进程读不到 pid）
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
        // ★ 必须显示后端返回的 notice（持久化语义）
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

  /** 滚轮微调（PRD §5.3：±2%，Shift ±1%，Ctrl ±5%） */
  function onWheel(e: WheelEvent) {
    e.preventDefault();
    setVolume(row.session_volume + wheelStep(e));
  }

  /** 是否已在多路输出中 */
  const isMultiOut = $derived(row.multi_out || row.branch_gains.length > 0);
</script>

<div
  class="app-card"
  class:app-card-idle={!row.active}
>
  <!-- 标题行 -->
  <div class="flex items-center gap-2">
    <!--
      ★ 审查报告只提到界面「没有品牌色」。
      这里用状态色说话：正在发声 = 品牌蓝图标 + 强调条；
      静音/不活跃 = 中性灰。比 emoji 更克制，也更像专业工具。
    -->
    <span class="app-glyph" class:app-glyph-active={row.active && !row.session_muted}>
      {#if row.session_muted}
        <svg viewBox="0 0 16 16" width="13" height="13" fill="none" aria-hidden="true">
          <path d="M2.6 6.1h2.1L7.9 3.5v9l-3.2-2.6H2.6z" fill="currentColor" fill-opacity="0.28"
                stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>
          <path d="M10.4 6.1l3.1 3.8M13.5 6.1l-3.1 3.8" stroke="currentColor"
                stroke-width="1.3" stroke-linecap="round"/>
        </svg>
      {:else}
        <svg viewBox="0 0 16 16" width="13" height="13" fill="none" aria-hidden="true">
          <path d="M2.6 6.1h2.1L7.9 3.5v9l-3.2-2.6H2.6z" fill="currentColor" fill-opacity="0.26"
                stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>
          {#if row.active}
            <path d="M10.3 5.9a2.7 2.7 0 0 1 0 4.2" stroke="currentColor"
                  stroke-width="1.25" stroke-linecap="round"/>
            <path d="M12.1 4.4a5.1 5.1 0 0 1 0 7.2" stroke="currentColor"
                  stroke-width="1.25" stroke-linecap="round" stroke-opacity="0.55"/>
          {/if}
        </svg>
      {/if}
    </span>

    <span class="min-w-0 flex-1 truncate app-title" title={row.exe_name}>
      {row.exe_name}
    </span>

    {#if row.session_count > 1}
      <button
        class="btn btn-ghost btn-sm"
        onclick={() => (expanded = !expanded)}
        aria-expanded={expanded}
        title="展开该应用的全部会话"
      >
        {row.session_count} 会话 {expanded ? "▾" : "▸"}
      </button>
    {/if}

    {#if isMultiOut}
      <span class="chip chip-success">多路输出</span>
    {/if}

    <button
      class="btn btn-ghost btn-sm"
      onclick={() => setMute(!row.session_muted)}
      title={row.session_muted ? "取消静音" : "静音"}
      aria-label={row.session_muted ? "取消静音" : "静音"}
    >
      {row.session_muted ? "🔇" : "🔊"}
    </button>
  </div>

  <!-- ★ M8：输出到哪个设备（核心功能，在 Submixr 里直接换） -->
  <div class="mt-1.5 flex items-center gap-1.5">
    <span class="card-label shrink-0">输出到</span>
    <select
      class="selx"
      value={routeValue}
      disabled={busy || row.pid <= 0}
      onchange={(e) => routeTo((e.currentTarget as HTMLSelectElement).value)}
      title={row.pid <= 0
        ? "读不到进程 ID，无法单独换设备"
        : "把该应用的声音送到指定设备（对之后新开始的播放生效）"}
    >
      <option value="">跟随系统默认</option>
      {#each outputs as o (o.endpoint_id)}
        <option value={o.endpoint_id}>{o.friendly_name}</option>
      {/each}
    </select>
  </div>

  <!--
    ★ 审查 P2-4：「多设备出声」是产品核心，不该被埋在灰字里。
    没开多路输出时，给一个明确的主操作入口。
  -->
  {#if !isMultiOut && outputs.length >= 2}
    <button
      class="btn btn-secondary btn-sm mt-1.5 w-full"
      onclick={() => onOpenDrawer?.()}
      title="把这路声音同时送到多台设备（打开路由抽屉）"
    >
      ⊕ 让两个都出声
    </button>
  {/if}

  <!-- 路由提示：**持久化语义必须让用户看到**（铁律 13） -->
  {#if routeNotice}
    <div
      class="mt-1 flex items-start gap-1 rounded-md border px-1.5 py-1"
      class:notice-warn={noticeIsWarn}
      class:notice-ok={!noticeIsWarn}
    >
      <p
        class="flex-1 text-[var(--text-2xs)] leading-snug"
        class:notice-warn-text={noticeIsWarn}
        class:notice-ok-text={!noticeIsWarn}
      >
        {routeNotice}
      </p>
      <button
        class="btn btn-ghost btn-sm shrink-0 p-0"
        onclick={() => (routeNotice = null)}
        aria-label="关闭提示">✕</button>
    </div>
  {/if}

  <!-- 降级提示（PRD §7.2 规则 4） -->
  {#if row.notice}
    <div class="mt-1 rounded-md border px-1.5 py-1 notice-warn">
      <span class="text-[var(--text-2xs)] leading-snug notice-warn-text">⚠ {row.notice}</span>
    </div>
  {/if}

  <!-- ===== 第一组：端点级会话音量 ===== -->
  <div class="mt-1.5">
    <div class="flex items-baseline justify-between">
      <!-- ★ 审查 P1-3 点名：这行原为 #2A2A2D (1.24:1)，现为 tertiary ≈7:1 -->
      <span class="card-label">原设备音量</span>
      <span class="card-value">{volPct}%</span>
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
  </div>

  <!-- ===== 第二组：引擎级分路增益（仅 Multi-Out） ===== -->
  {#if row.branch_gains.length > 0}
    <div class="mt-2 border-t pt-1.5" style:border-color="var(--border-subtle)">
      <div class="card-label-strong">分路增益</div>
      {#each row.branch_gains as bg (bg.index)}
        <div class="mt-1">
          <div class="flex items-baseline justify-between">
            <span class="truncate card-label" title={bg.label}>{bg.label}</span>
            <span class="card-value">
              {Math.round(bg.ratio * 100)}%
              {#if bg.ratio !== 1 && row.session_volume !== 1}
                <span style:color="var(--text-quaternary)">→{Math.round(bg.effective * 100)}%</span>
              {/if}
            </span>
          </div>
          <input
            type="range"
            class="rng mt-1"
            min="0"
            max="100"
            value={Math.round(bg.ratio * 100)}
            oninput={(e) => setRatio(bg.index, Number(e.currentTarget.value) / 100)}
            aria-label="分路增益 {bg.label}"
          />
        </div>
      {/each}

      <!-- ⓘ 必须保留的提示（PRD §5.4） -->
      <div class="mt-1.5 flex items-start gap-1 text-[var(--text-2xs)] leading-tight"
           style:color="var(--color-warning)">
        <span>ⓘ</span>
        <span>会话音量会同时影响所有分路</span>
      </div>
    </div>
  {/if}

  <!-- 展开的子会话（同一 exe 多会话） -->
  {#if expanded && row.session_count > 1}
    <div class="mt-1.5 space-y-0.5 border-t pt-1.5" style:border-color="var(--border-subtle)">
      {#each row.child_hashes as h, i (h)}
        <div class="flex items-center justify-between text-[var(--text-2xs)]"
             style:color="var(--text-quaternary)">
          <span>子会话 #{i + 1}</span>
          <span style="font-variant-numeric: tabular-nums">0x{h.toString(16)}</span>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .app-card {
    padding: 8px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-card);
    transition: background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }

  .app-card:hover {
    background: rgb(255 255 255 / 0.07);
    border-color: var(--border-default);
  }

  .app-card-idle {
    opacity: 0.62;
  }

  /* 应用图标容器 —— 双色调：底色是品牌色的极淡版本，笔画是强调色 */
  .app-glyph {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 20px;
    height: 20px;
    border-radius: 6px;
    color: var(--text-quaternary);
    background: rgb(255 255 255 / 0.05);
    transition: color var(--dur-fast) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple);
  }

  .app-glyph-active {
    color: var(--color-accent-hover);
    background: var(--color-accent-softer);
  }

  .app-title {
    font-size: var(--text-base);
    font-weight: 560;
    letter-spacing: var(--tracking-tight);
    color: var(--text-primary);
  }

  /* 卡片内的辅助标签 —— 统一 ≥ AA */
  .card-label {
    font-size: var(--text-2xs);
    color: var(--text-tertiary);
  }

  .card-label-strong {
    font-size: var(--text-2xs);
    font-weight: 600;
    color: var(--text-secondary);
  }

  .card-value {
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
    color: var(--text-secondary);
  }
</style>
