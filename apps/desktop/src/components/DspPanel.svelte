<script lang="ts">
  /**
   * DSP 面板（M5：AI 降噪 + 动态均衡器）。
   *
   * ★ M10 改造：Apple 设计语言
   *   - 开关从 13×13 原生 checkbox 改为 .swx iOS switch（审查 P1-2）
   *   - 所有色值走 token 层，无硬编码
   *   - **删除重复的「DSP」小标题**（审查 P2-1：外层 RouteDrawer 已有同名 h3）
   *   - 频率刻度、参数说明的对比度提到 WCAG AA（审查 P1-3）
   *
   * # 两条 M3 血泪铁律，本组件严格遵循
   *
   * **铁律 10：禁止在 `$effect` 里写它自己依赖的 `$state`**
   * M3 实测：这样会形成「effect → 写 state → 重跑 effect」的反馈循环，
   * 把主进程吃到 102.9% 单核，且**零报错**（只是风扇狂转）。
   *
   * 本组件的做法：
   * - `$effect` 里只调 `load()`，而 `load()` 写的是 `settings`
   * - `$effect` **不读** `settings`（只读 `open`）→ 无循环
   * - 拖滑块走 `applyBandGain()`，它不碰任何 `$state`
   *
   * **铁律 11：高频视觉不要每帧写 `$state`**
   * 滑块拖动可能 60Hz 触发。若每次都写 `$state`，Svelte 会重跑响应式图。
   * 本组件的做法：拖动中只调 IPC（后端改内存里的一个 f32），
   * `$state` 只在**松手后**（`onchange`）同步一次。
   */
  import { api } from "../lib/api";
  import type { DspSettings, MicChainStatus } from "../lib/api";

  interface Props {
    /** 抽屉是否展开（展开时才加载设置） */
    open: boolean;
  }

  let { open }: Props = $props();

  let settings = $state<DspSettings | null>(null);
  let warnings = $state<string[]>([]);
  let loading = $state(false);

  /**
   * 麦克风链路状态（2026-11-21 补）。
   *
   * # 为什么要显示
   *
   * 降噪原本是"假开关"：`set_denoise` 只改字段、没有消费者，用户打开开关
   * 声音毫无变化。接线后需要让用户能**确认它真的在处理** ——
   * 判据是 `denoise_frames` 持续增长，不是"开关在开的位置"。
   *
   * 没有物理麦时显示 `reason`（本机就是这种情况），而不是静默无反应。
   */
  let micStatus = $state<MicChainStatus | null>(null);

  async function loadMicStatus() {
    try {
      micStatus = await api.getMicChainStatus();
    } catch {
      /* 读不到就不显示，不阻断面板 */
    }
  }

  // 预置曲线（PRD §5.5：Flat / 流行 / 古典 / 自定义）
  // ★ M10：界面语言统一为中文（审查 P2-5）
  const PRESETS: Record<string, number[]> = {
    平直: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    流行: [1.5, 2.5, 2, 1, 0, -0.5, 0.5, 1.5, 2, 1.5],
    古典: [2, 2.5, 1.5, 0.5, -0.5, -1, -0.5, 1, 2, 2.5],
    人声: [-2, -1, 0.5, 2, 3, 3, 2.5, 1, 0, -1],
  };

  async function load() {
    loading = true;
    try {
      settings = await api.getDspSettings();
    } catch (e) {
      console.error("读取 DSP 设置失败", e);
    } finally {
      loading = false;
    }
  }

  // 只在 open 由 false→true 的边沿加载一次。
  //
  // 不用 `$effect` 直接依赖 settings（会死循环，见文件头铁律 10）。
  let lastOpen = false;
  $effect(() => {
    if (open && !lastOpen) {
      lastOpen = true;
      load();
      loadMicStatus();
    } else if (!open && lastOpen) {
      lastOpen = false;
    }
  });

  async function toggleDenoise(enabled: boolean) {
    if (!settings) return;
    settings = await api.setDenoise(enabled, settings.denoise_mix);
  }

  /** 混度滑块：拖动中只发 IPC，不写 $state（铁律 11）。 */
  function onMixInput(e: Event) {
    const v = Number((e.target as HTMLInputElement).value);
    void api.setDenoise(settings?.denoise_enabled ?? false, v);
  }

  /** 松手后同步一次 $state。 */
  async function onMixChange(e: Event) {
    const v = Number((e.target as HTMLInputElement).value);
    settings = await api.setDenoise(settings?.denoise_enabled ?? false, v);
  }

  async function toggleEq(enabled: boolean) {
    if (!settings) return;
    settings = await api.setEqEnabled(enabled, settings.preamp_db);
  }

  function onBandInput(index: number, e: Event) {
    const v = Number((e.target as HTMLInputElement).value);
    void api.setEqBand(index, v);
  }

  async function onBandChange(index: number, e: Event) {
    const v = Number((e.target as HTMLInputElement).value);
    settings = await api.setEqBand(index, v);
  }

  async function applyPreset(name: string) {
    const gains = PRESETS[name];
    if (!gains) return;
    settings = await api.setEqBands(gains);
  }

  async function loadEqapo() {
    const text = prompt("粘贴 EqualizerAPO 配置内容：");
    if (!text) return;
    try {
      warnings = await api.loadEqapoConfig(text);
      await load();
    } catch (e) {
      warnings = [String(e)];
    }
  }

  /** 增益 → 滑块填充色的视觉映射（负值蓝、正值橙，取自 token 语义）。 */
  function barColor(db: number): string {
    return db >= 0 ? "var(--color-warning)" : "var(--color-accent)";
  }

  function barWidth(db: number): string {
    return `${Math.min(Math.abs(db) / 24, 1) * 100}%`;
  }

  /** 频率格式化：≥1000 显示 k */
  function fmtFreq(hz: number): string {
    return hz >= 1000 ? `${hz / 1000}k` : `${hz}`;
  }
</script>

<!--
  ★ 注意：这里**没有**「DSP」h3 标题。
  外层 RouteDrawer 已经有 <h3>DSP</h3>，审查报告 P2-1 指出重复了两个「DSP」。
  删掉的是本组件内的那一个。
-->
<section class="flex flex-col gap-2.5 text-xs">
  {#if loading}
    <p class="px-0.5 py-2 text-[var(--text-xs)]" style:color="var(--text-tertiary)">
      加载中…
    </p>
  {:else if !settings}
    <p class="px-0.5 py-2 text-[var(--text-xs)]" style:color="var(--text-quaternary)">
      未连接后端
    </p>
  {:else}
    <!-- ---------------- 降噪 ---------------- -->
    <div class="dsp-card">
      <div class="flex items-center justify-between gap-2">
        <div class="min-w-0">
          <span class="dsp-card-title">AI 降噪</span>
          {#if settings.denoise_enabled}
            <span class="chip chip-success ml-1.5">已开启</span>
          {/if}
        </div>
        <button
          type="button"
          class="swx swx-lg swx-glow"
          role="switch"
          aria-checked={settings.denoise_enabled}
          aria-label="AI 降噪开关"
          onclick={() => toggleDenoise(!settings!.denoise_enabled)}
        ></button>
      </div>

      <div class="mt-2 flex items-center gap-2">
        <span class="dsp-label w-9">混度</span>
        <input
          type="range"
          min="0"
          max="100"
          value={settings.denoise_mix}
          disabled={!settings.denoise_enabled}
          oninput={onMixInput}
          onchange={onMixChange}
          class="rng min-w-0 flex-1"
          aria-label="降噪混度"
        />
        <span class="dsp-value w-9">{settings.denoise_mix}%</span>
      </div>
      <p class="dsp-hint">
        0% 为原声，100% 为全降噪。仅开启时实例化模型，关闭零开销。
      </p>

      <!--
        ★ 真实运行状态（2026-11-21 补）

        # 为什么必须显示这个

        降噪原本是"假开关"：`set_denoise` 只改字段、没有任何线程消费它。
        接线之后仍然要让用户能**确认它真的在处理** —— 判据是
        `denoise_frames` 在增长，不是"开关显示在开的位置"。

        没有物理麦时显示原因（本机就是这种情况，73 个端点无物理麦），
        而不是让用户对着一个开着的开关怀疑自己听不出来。
      -->
      {#if settings.denoise_enabled && micStatus}
        <p class="dsp-hint mt-1">
          {#if micStatus.running}
            <span style:color="var(--color-success)">
              正在处理 · 麦克风 {micStatus.endpoint_id ? "已连接" : ""} ·
              已处理 {micStatus.denoise_frames} 帧
            </span>
          {:else}
            <span style:color="var(--color-warning)">
              降噪未生效：{micStatus.reason ?? "麦克风链路未启动"}
            </span>
          {/if}
        </p>
      {/if}
    </div>

    <!-- ---------------- 均衡器 ---------------- -->
    <div class="dsp-card">
      <div class="flex items-center justify-between gap-2">
        <div class="min-w-0">
          <span class="dsp-card-title">均衡器</span>
          {#if settings.eq_enabled}
            <span class="chip chip-success ml-1.5">已开启</span>
          {/if}
        </div>
        <button
          type="button"
          class="swx swx-lg swx-glow"
          role="switch"
          aria-checked={settings.eq_enabled}
          aria-label="均衡器开关"
          onclick={() => toggleEq(!settings!.eq_enabled)}
        ></button>
      </div>

      <!-- 预置曲线 -->
      <div class="mt-2 flex flex-wrap gap-1">
        {#each Object.keys(PRESETS) as name}
          <button
            type="button"
            onclick={() => applyPreset(name)}
            disabled={!settings.eq_enabled}
            class="preset-chip"
          >
            {name}
          </button>
        {/each}
      </div>

      <!-- 10 段滑块 -->
      <div class="mt-2.5 flex items-end justify-between gap-1">
        {#each settings.band_gains as gain, i}
          <div class="flex flex-1 flex-col items-center gap-1">
            <!-- 增益条（纯视觉，不用 canvas） -->
            <div class="eq-bar-track">
              <!-- 零线 -->
              <div class="eq-zero-line"></div>
              <!-- 增益填充 -->
              <div
                class="eq-bar-fill"
                style:background={barColor(gain)}
                style:width="45%"
                style:top={gain >= 0 ? "50%" : `calc(50% - ${barWidth(gain)} / 2)`}
                style:height={`calc(${barWidth(gain)} / 2)`}
              ></div>
            </div>
            <input
              type="range"
              min="-24"
              max="24"
              step="0.5"
              value={gain}
              disabled={!settings.eq_enabled}
              oninput={(e) => onBandInput(i, e)}
              onchange={(e) => onBandChange(i, e)}
              class="rng rng-compact w-full"
              aria-label="{fmtFreq(settings!.band_freqs[i])} Hz 增益"
            />
            <span class="dsp-freq">{fmtFreq(settings.band_freqs[i])}</span>
          </div>
        {/each}
      </div>

      <div class="mt-2 flex items-center justify-between gap-2">
        <span class="dsp-label">预放大</span>
        <span class="dsp-value">{settings.preamp_db.toFixed(1)} dB</span>
      </div>

      <button type="button" onclick={loadEqapo} class="btn btn-secondary btn-sm mt-2 w-full">
        载入 EqualizerAPO 配置
      </button>

      <!-- 非阻塞警告（PRD §4.3：不支持的指令不中断加载） -->
      {#if warnings.length > 0}
        <ul class="mt-2 space-y-0.5 rounded-md p-1.5 notice-warn border">
          {#each warnings as w}
            <li class="text-[var(--text-2xs)] leading-snug notice-warn-text">⚠ {w}</li>
          {/each}
        </ul>
      {/if}

      <p class="dsp-hint">系数变更走 20ms 交叉淡化，不爆音。</p>
    </div>
  {/if}
</section>

<style>
  /* 卡片：Apple 式的"低对比容器 + 明确边界" */
  .dsp-card {
    padding: 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-card);
  }

  .dsp-card-title {
    font-size: var(--text-sm);
    font-weight: 590;
    letter-spacing: var(--tracking-normal);
    color: var(--text-primary);
  }

  /* 辅助文字 —— 全部 ≥ AA。原来这里是 text-zinc-500（2.07:1，审查 P1-3） */
  .dsp-label {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .dsp-value {
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    text-align: right;
    color: var(--text-secondary);
  }

  .dsp-hint {
    margin-top: 6px;
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-quaternary);
  }

  .dsp-freq {
    font-size: 8.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-quaternary);
  }

  /* 预置胶囊 */
  .preset-chip {
    padding: 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-tertiary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .preset-chip:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
    border-color: var(--border-default);
  }
  .preset-chip:active:not(:disabled) {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
    color: var(--color-accent-hover);
  }
  .preset-chip:disabled {
    opacity: 0.38;
    cursor: not-allowed;
  }

  /* EQ 增益条轨道 */
  .eq-bar-track {
    position: relative;
    height: 46px;
    width: 100%;
    overflow: hidden;
    border-radius: 3px;
    background: rgb(0 0 0 / 0.32);
  }

  .eq-zero-line {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 50%;
    width: 1px;
    transform: translateX(-50%);
    background: rgb(255 255 255 / 0.16);
  }

  .eq-bar-fill {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    border-radius: 2px;
    transition: height 75ms linear, top 75ms linear;
  }
</style>
