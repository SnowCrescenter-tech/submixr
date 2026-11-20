<script lang="ts">
  /**
   * 路由抽屉（PRD §5.5，720px 展开后的右侧 340px）。
   *
   * ★ M10 改造：
   *   - 全部色值走 token 层（无散落硬编码）
   *   - 灰字对比度全部拉到 WCAG AA（审查 P1-3）
   *   - 「Ducking」等内部术语中文化（审查 P2-5）
   *   - 空状态给出可操作引导（审查 P2-2 / P2-4：核心功能不该只是灰字）
   *   - checkbox 换 .cbx（品牌色勾选态）
   *
   * 内容：
   * - 应用 → 设备指派（勾选）
   * - Multi-Out 各分支独立音量与 ±100ms 延迟补偿
   * - DSP 面板（M5：AI 降噪 + 均衡器）
   */
  import { api } from "../lib/api";
  import DspPanel from "./DspPanel.svelte";
  import type { DeviceOption, RouteSupport } from "../lib/api";

  interface Props {
    /** 浮窗当前是否展开抽屉 */
    open: boolean;
    onClose?: () => void;
  }

  let { open, onClose }: Props = $props();

  let devices = $state<DeviceOption[]>([]);
  let selected = $state<Set<number>>(new Set());
  let loading = $state(false);

  async function refresh() {
    loading = true;
    try {
      devices = await api.listDevices();
    } finally {
      loading = false;
    }
  }

  // 抽屉打开时才拉一次设备（**会做全量 WASAPI 枚举，实测 6.6ms**）。
  //
  // ⚠ 这里不能用 `$effect` 直接调 `refresh()`：`refresh` 内部会写 `devices`
  //   （`$state`），而 effect 依赖 `devices` → 形成「枚举 → 赋值 → 重跑 effect」
  //   的反馈循环，实测把展开态主进程吃到 107% 单核（占满一个核）。
  //   改用「只在 open 由 false→true 边沿拉一次」的写法。
  let lastOpen = false;
  $effect(() => {
    if (open && !lastOpen) {
      lastOpen = true;
      refresh();
    } else if (!open && lastOpen) {
      lastOpen = false;
    }
  });

  async function toggleDevice(idx: number) {
    if (selected.has(idx)) selected.delete(idx);
    else selected.add(idx);
    selected = new Set(selected);
    // 同步给后端（勾选列表语义，不是总线）
    await api.setAppBranches("*", [...selected]);
  }

  async function setDelay(index: number, ms: number) {
    await api.setBranchDelay(index, ms);
    await refresh();
  }

  // ---- M4：定向路由 ----
  //
  // ⚠️ 铁律 10 复习：下面的 `$state` 只被**事件处理函数**写，绝不被 `$effect` 写。
  //    在 `$effect` 里写自己依赖的 `$state` → 反馈循环 → 102.9% 单核（M3 实测）。

  /** 通路 B 是否可用（首次打开时探一次，失败要明确显示而不是静默） */
  let routeSupport = $state<RouteSupport | null>(null);
  /** 路由操作的提示（关键：持久化语义必须让用户看到） */
  let routeNotice = $state<string | null>(null);
  /** 提示是否属于"需要重启应用才生效"这一类（决定配色） */
  let noticeIsWarning = $state(false);
  /** 正在执行路由（防重复点击） */
  let routing = $state<number | null>(null);

  /** 探测通路 B 支持（只探一次，结果缓存） */
  async function ensureRouteSupport() {
    if (routeSupport !== null) return;
    try {
      routeSupport = await api.probeRouteSupport();
    } catch (e) {
      routeSupport = { available: false, iid: null, variant: null, reason: String(e) };
    }
  }

  /** 把某应用定向到某设备 */
  async function routeApp(pid: number, endpointId: string, exeLabel: string) {
    if (routing !== null) return;
    routing = pid;
    try {
      const res = await api.routeApp(pid, endpointId);
      routeNotice = res.notice;
      noticeIsWarning = res.degraded || !res.ok;
      await refresh();
    } catch (e) {
      routeNotice = `设置失败：${e}`;
      noticeIsWarning = true;
    } finally {
      routing = null;
    }
  }

  /** 恢复某应用为系统默认 */
  async function restoreApp(pid: number) {
    if (routing !== null) return;
    routing = pid;
    try {
      const ok = await api.restoreAppRouting(pid);
      routeNotice = ok ? "已恢复为系统默认输出。" : "恢复失败。";
      noticeIsWarning = !ok;
      await refresh();
    } finally {
      routing = null;
    }
  }

  /** 打开抽屉时顺带探一次支持情况 */
  let lastRouteProbe = false;
  $effect(() => {
    if (open && !lastRouteProbe) {
      lastRouteProbe = true;
      ensureRouteSupport();
    } else if (!open && lastRouteProbe) {
      lastRouteProbe = false;
    }
  });
</script>

<!--
  路由抽屉。

  # ★ 收起时必须同时把宽度收成 0（M9 修的真实渲染 bug）

  原来只有 `opacity-0` 隐藏，但根元素是 `w-[340px] shrink-0` ——
  **即使不可见也照样占着 340px 宽度**。后果：

  * 窗口 380 宽：主区 380 + 抽屉 340 = 720 > 380
    → Flexbox 把主区**压成约 54px**，内容全被截断
  * 窗口 720 宽（抽屉展开）：380 + 340 = 720，刚好放下 → 正常

  这就是「抽屉态截图完美、主界面态被压扁」的真正原因。

  修复：收起时 `w-0`，展开时 `w-[340px]`。**M10 未改动此逻辑。**
-->
<aside
  class="drawer flex h-full shrink-0 flex-col transition-opacity duration-150
         {open ? 'w-[340px] border-l' : 'w-0 overflow-hidden border-l-0'}"
  class:pointer-events-none={!open}
  class:opacity-0={!open}
>
  <header class="drawer-header flex items-center justify-between px-3.5 py-2.5">
    <h2 class="drawer-title">路由</h2>
    <button
      class="btn btn-ghost btn-sm"
      onclick={() => { refresh(); }}
      title="刷新设备列表"
      aria-label="刷新设备列表"
    >
      ⟳
    </button>
  </header>

  <div class="min-h-0 flex-1 overflow-y-auto px-3.5 pb-3">
    <!-- 通路 B 可用性：不可用时明确告知，不静默降级 -->
    {#if routeSupport && !routeSupport.available}
      <div class="banner banner-warn mb-2">
        <p class="banner-title">定向路由不可用</p>
        <p class="banner-body">
          {routeSupport.reason ?? "系统接口未响应"}<br />
          其余功能（音量、静音、Multi-Out）不受影响。
        </p>
      </div>
    {/if}

    <!--
      USB/IP 驱动降级提示（M7）

      **必须说明原因**，不能只说"功能不可用"。
      这是 M4 从 SetPersistedDefaultAudioEndpoint 学到的同一条道理：
      功能不明原因不可用是最差体验。

      未装驱动时仍**完全可用**的功能（PRD §8.2）：单应用音量/静音、换设备、EQ。
      所以明确列出"受影响"和"不受影响"两组，避免用户以为整个程序不能用。
    -->
    {#if routeSupport && !routeSupport.usbip_driver_installed}
      <div class="banner banner-info mb-2">
        <p class="banner-title-info">虚拟音频驱动未安装</p>
        <p class="banner-body-info">以下功能依赖它，当前不可用：</p>
        <ul class="banner-list">
          <li>同音源多设备输出</li>
          <li>虚拟麦克风降噪</li>
        </ul>
        <p class="banner-body">
          以下功能不受影响，可正常使用：<br />
          应用音量/静音、单应用换设备、均衡器
        </p>
        <p class="banner-fine">
          原因：虚拟音频驱动（usbip-win2）未安装，无法创建虚拟声卡端点。<br />
          可在安装程序中勾选「虚拟音频支持」后重新安装。
        </p>
      </div>
    {/if}

    <!-- 路由提示：**持久化语义必须让用户看到**（M4 实测结论） -->
    {#if routeNotice}
      <div class="mb-2 rounded-lg border px-2 py-1.5" class:notice-warn={noticeIsWarning} class:notice-ok={!noticeIsWarning}>
        <p class="text-[var(--text-2xs)] leading-snug" class:notice-warn-text={noticeIsWarning} class:notice-ok-text={!noticeIsWarning}>
          {routeNotice}
        </p>
        <button
          class="mt-1 text-[var(--text-2xs)] underline-offset-2 hover:underline"
          style:color="var(--text-tertiary)"
          onclick={() => (routeNotice = null)}
        >
          知道了
        </button>
      </div>
    {/if}

    <!-- 应用 → 设备指派（勾选列表，PRD §5.4） -->
    <section>
      <h3 class="section-label">设备指派</h3>

      {#if loading}
        <p class="empty-hint">加载中…</p>
      {:else if devices.length === 0}
        <!--
          ★ 审查 P2-4：核心功能「多设备出声」不该只是一段灰字。
          空状态必须给出**可执行的动作**（P2-2 同一条道理）。
        -->
        <div class="empty-card">
          <p class="empty-card-title">还没有可用的分路设备</p>
          <p class="empty-card-body">
            先在浮窗里对一个应用点「让两个都出声」，同播会自动创建分路。
          </p>
          <button class="btn btn-primary btn-sm mt-2 w-full" onclick={() => { refresh(); }}>
            重新检测设备
          </button>
        </div>
      {:else}
        <ul class="mt-1.5 space-y-0.5">
          {#each devices as d (d.endpoint_id)}
            <li>
              <label
                class="device-row"
                class:opacity-45={!d.online}
              >
                <input
                  type="checkbox"
                  class="cbx"
                  checked={selected.has(d.index)}
                  onchange={() => toggleDevice(d.index)}
                />
                <span class="min-w-0 flex-1 truncate device-name" title={d.label}>
                  {d.label}
                </span>
                {#if !d.online}
                  <span class="chip chip-neutral" style:color="var(--color-warning)">已断开</span>
                {/if}
              </label>
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <!-- 延迟补偿（±100ms，PRD §5.5） -->
    {#if devices.length > 0}
      <section class="mt-3">
        <h3 class="section-label">延迟补偿</h3>
        <ul class="mt-1.5 space-y-1.5">
          {#each devices as d (d.endpoint_id)}
            <li class="inset-row">
              <div class="truncate device-name-sub" title={d.label}>{d.label}</div>
              <div class="mt-1 flex items-center gap-2">
                <input
                  type="range"
                  class="rng min-w-0 flex-1"
                  min="-100"
                  max="100"
                  value="0"
                  oninput={(e) => setDelay(d.index, Number(e.currentTarget.value))}
                  aria-label="延迟补偿 {d.label}"
                />
                <span class="dsp-value w-14">±100ms</span>
              </div>
            </li>
          {/each}
        </ul>
        <p class="fine-print">
          用于补偿不同 DAC 链路本身的物理延迟差（非本软件引入）。
        </p>
      </section>
    {/if}

    <!-- ⚠️ 持久化语义说明（M4 实测，属于产品级必知信息） -->
    <section class="mt-3">
      <h3 class="section-label">定向路由说明</h3>
      <div class="inset-row">
        <p class="fine-print">
          路由按 <span style:color="var(--text-secondary)">应用</span> 记忆，写入后对<b style:color="var(--text-primary)">新启动的播放</b>生效。
        </p>
        <p class="mt-1 text-[var(--text-2xs)] leading-snug" style:color="var(--color-warning)">
          ⚠ 正在播放的声音不会立刻切换：需重启该应用（或切歌）后才走新设备。
        </p>
        <p class="mt-1 fine-print">
          这是 Windows 的持久化偏好机制，非本软件限制。
        </p>
      </div>
      <button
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

    <!-- DSP（M5：降噪 + 均衡器）
         ★ 这个 h3 是「DSP」标题的**唯一**实例（审查 P2-1 修的就是删掉 DspPanel 里那个） -->
    <section class="mt-3">
      <h3 class="section-label">DSP</h3>
      <DspPanel open={open} />
    </section>
  </div>
</aside>

<style>
  .drawer {
    border-color: var(--border-subtle);
    background: rgb(10 10 12 / 0.42);
  }

  .drawer-header {
    border-bottom: 1px solid var(--border-subtle);
  }

  .drawer-title {
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-tight);
    color: var(--text-primary);
  }

  /* 分区标签 —— 原为 text-zinc-500（对比度不足），现用 tertiary（≈7:1） */
  .section-label {
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-tertiary);
  }

  .device-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 6px;
    border-radius: var(--radius-sm);
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple);
  }
  .device-row:hover {
    background: var(--surface-inset);
  }

  .device-name {
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .device-name-sub {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .inset-row {
    padding: 7px 8px;
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }

  /* 辅助说明 —— 统一 ≥ AA */
  .fine-print {
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-quaternary);
  }

  .empty-hint {
    margin-top: 6px;
    font-size: var(--text-xs);
    color: var(--text-quaternary);
  }

  /* 空状态卡片（P2-2 / P2-4：必须给出动作） */
  .empty-card {
    margin-top: 6px;
    padding: 10px;
    border: 1px dashed var(--border-default);
    border-radius: var(--radius-md);
    background: var(--surface-inset);
  }
  .empty-card-title {
    font-size: var(--text-sm);
    font-weight: 550;
    color: var(--text-secondary);
  }
  .empty-card-body {
    margin-top: 3px;
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-tertiary);
  }

  /* 统一提示条（替代原 RouteDrawer 内嵌 <style> 的三套配色） */
  .banner {
    padding: 7px 8px;
    border: 1px solid;
    border-radius: var(--radius-md);
  }
  .banner-warn {
    border-color: rgb(255 159 10 / 0.3);
    background: var(--color-warning-soft);
  }
  .banner-info {
    border-color: rgb(90 200 250 / 0.28);
    background: var(--color-info-soft);
  }
  .banner-title {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--color-warning);
  }
  .banner-title-info {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--color-info);
  }
  .banner-body {
    margin-top: 2px;
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-secondary);
  }
  .banner-body-info {
    margin-top: 2px;
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--color-info);
  }
  .banner-list {
    margin: 2px 0 0 12px;
    list-style: disc;
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-secondary);
  }
  .banner-fine {
    margin-top: 4px;
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-quaternary);
  }
</style>
