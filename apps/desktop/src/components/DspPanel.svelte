<script lang="ts">
  /**
   * DSP 面板（AI 降噪 + 10 段均衡器 + EqualizerAPO 导入）。
   *
   * 遵循 M3 性能铁律：
   * - 铁律 10：`$effect` 仅监听 `open` 边沿，严禁在 `$effect` 内写入自身读取的 `$state`。
   * - 铁律 11：滑块拖动期间仅发 IPC 并通过非响应式 DOM 引用刷新显示读数，松手 `onchange` 后再同步 `$state`。
   */
  import { tick } from "svelte";
  import { api } from "../lib/api";
  import type { DspSettings, MicChainStatus } from "../lib/api";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    open: boolean;
  }

  let { open }: Props = $props();

  let settings = $state<DspSettings | null>(null);
  let warnings = $state<string[]>([]);
  let loading = $state(false);
  let micStatus = $state<MicChainStatus | null>(null);

  // 替换原生浏览器输入弹窗的内联 EqualizerAPO 配置导入表单状态
  let eqapoFormOpen = $state(false);
  let eqapoDraft = $state("");
  let eqapoApplying = $state(false);
  let eqapoTextareaEl: HTMLTextAreaElement | undefined = $state();

  // 非响应式 DOM 引用：滑块拖动实时显示数字（遵守铁律 11）
  // svelte-ignore non_reactive_update
  let mixValueEl: HTMLSpanElement | undefined;
  // svelte-ignore non_reactive_update
  const bandValueEls: Array<HTMLSpanElement | undefined> = [];

  const PRESETS: Record<string, number[]> = {
    平直: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    流行: [1.5, 2.5, 2, 1, 0, -0.5, 0.5, 1.5, 2, 1.5],
    古典: [2, 2.5, 1.5, 0.5, -0.5, -1, -0.5, 1, 2, 2.5],
    人声: [-2, -1, 0.5, 2, 3, 3, 2.5, 1, 0, -1],
  };

  async function loadMicStatus() {
    try {
      micStatus = await api.getMicChainStatus();
    } catch {
      /* 读不到不阻断主界面 */
    }
  }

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

  let lastOpen = false;
  $effect(() => {
    if (open && !lastOpen) {
      lastOpen = true;
      void load();
      void loadMicStatus();
    } else if (!open && lastOpen) {
      lastOpen = false;
    }
  });

  async function toggleDenoise(enabled: boolean) {
    if (!settings) return;
    settings = await api.setDenoise(enabled, settings.denoise_mix);
    void loadMicStatus();
  }

  function onMixInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    if (mixValueEl) mixValueEl.textContent = `${v}%`;
    void api.setDenoise(settings?.denoise_enabled ?? false, v);
  }

  async function onMixChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    settings = await api.setDenoise(settings?.denoise_enabled ?? false, v);
  }

  async function toggleEq(enabled: boolean) {
    if (!settings) return;
    settings = await api.setEqEnabled(enabled, settings.preamp_db);
  }

  function onBandInput(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    const lbl = bandValueEls[index];
    if (lbl) lbl.textContent = `${v > 0 ? "+" : ""}${v.toFixed(0)}`;
    void api.setEqBand(index, v);
  }

  async function onBandChange(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    settings = await api.setEqBand(index, v);
  }

  async function applyPreset(name: string) {
    const gains = PRESETS[name];
    if (!gains) return;
    settings = await api.setEqBands(gains);
  }

  async function openEqapoForm() {
    eqapoFormOpen = true;
    await tick();
    eqapoTextareaEl?.focus();
  }

  async function submitEqapo() {
    const text = eqapoDraft.trim();
    if (!text || eqapoApplying) return;
    eqapoApplying = true;
    try {
      warnings = await api.loadEqapoConfig(text);
      await load();
      eqapoFormOpen = false;
      eqapoDraft = "";
    } catch (e) {
      warnings = [String(e)];
    } finally {
      eqapoApplying = false;
    }
  }

  function isPresetActive(name: string): boolean {
    if (!settings) return false;
    const target = PRESETS[name];
    if (!target || target.length !== settings.band_gains.length) return false;
    return target.every((v, idx) => Math.abs(v - settings!.band_gains[idx]) < 0.05);
  }

  function barColor(db: number): string {
    return db >= 0 ? "var(--color-warning)" : "var(--color-accent)";
  }

  function barWidth(db: number): string {
    return `${Math.min(Math.abs(db) / 24, 1) * 100}%`;
  }

  function fmtFreq(hz: number): string {
    return hz >= 1000 ? `${hz / 1000}k` : `${hz}`;
  }
</script>

<!-- 本组件内不放重复的 h3「DSP」标题，标题由外层 RouteDrawer 统一承载 -->
<section class="flex flex-col gap-2 text-xs">
  {#if loading}
    <p class="px-0.5 py-2 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
      正在读取 DSP 参数…
    </p>
  {:else if !settings}
    <p class="px-0.5 py-2 text-[length:var(--text-xs)]" style:color="var(--text-quaternary)">
      未连接到 DSP 后端
    </p>
  {:else}
    <!-- AI 降噪卡片 -->
    <div class="dsp-card">
      <div class="flex items-center justify-between gap-2">
        <div class="flex min-w-0 items-center gap-1.5">
          <span class="dsp-card-title">AI 降噪</span>
          {#if settings.denoise_enabled}
            <span class="chip chip-success">已开启</span>
          {:else}
            <span class="chip chip-neutral">旁路</span>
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
        <span class="dsp-label w-8 shrink-0">混度</span>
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
        <span bind:this={mixValueEl} class="dsp-value tnum w-9 shrink-0">
          {settings.denoise_mix}%
        </span>
      </div>

      <p class="dsp-hint">
        0% 为原声，100% 为全降噪。关闭时零开销旁路。
      </p>

      {#if settings.denoise_enabled && micStatus}
        <div class="mt-1.5 rounded-md px-2 py-1 text-[length:var(--text-2xs)] leading-snug"
             style:background="var(--surface-inset)">
          {#if micStatus.running}
            <span class="tnum" style:color="var(--color-success-text)">
              链路运行中 · 已处理 {micStatus.denoise_frames} 帧
            </span>
          {:else}
            <span style:color="var(--color-warning-text)">
              降噪未生效：{micStatus.reason ?? "麦克风链路未启动"}
            </span>
          {/if}
        </div>
      {/if}
    </div>

    <!-- 10 段动态均衡器卡片 -->
    <div class="dsp-card">
      <div class="flex items-center justify-between gap-2">
        <div class="flex min-w-0 items-center gap-1.5">
          <span class="dsp-card-title">10 段均衡器</span>
          {#if settings.eq_enabled}
            <span class="chip chip-success">已开启</span>
          {:else}
            <span class="chip chip-neutral">旁路</span>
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
            class:preset-chip-active={settings.eq_enabled && isPresetActive(name)}
          >
            {name}
          </button>
        {/each}
      </div>

      <!-- 10 段增益柱状显示与微调推子 -->
      <div class="mt-2.5 flex items-end justify-between gap-1">
        {#each settings.band_gains as gain, i}
          <div class="flex min-w-0 flex-1 flex-col items-center gap-1">
            <span
              bind:this={bandValueEls[i]}
              class="dsp-db tnum"
            >
              {gain > 0 ? "+" : ""}{Math.round(gain)}
            </span>
            <div class="eq-bar-track">
              <div class="eq-zero-line"></div>
              <div
                class="eq-bar-fill"
                style:background={barColor(gain)}
                style:width="48%"
                style:top={gain >= 0 ? `calc(50% - ${barWidth(gain)} / 2)` : "50%"}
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
            <span class="dsp-freq tnum">{fmtFreq(settings.band_freqs[i])}</span>
          </div>
        {/each}
      </div>

      <div class="mt-2 flex items-center justify-between gap-2 border-t pt-2"
           style:border-color="var(--border-subtle)">
        <span class="dsp-label">预放大（Preamp）</span>
        <span class="dsp-value tnum">{settings.preamp_db.toFixed(1)} dB</span>
      </div>

      <!-- EqualizerAPO 内联导入（替代原生 prompt） -->
      {#if !eqapoFormOpen}
        <button
          type="button"
          onclick={openEqapoForm}
          class="btn btn-secondary btn-sm mt-2 w-full"
          data-testid="eqapo-trigger"
        >
          <UiIcon name="code" size={12} />
          <span>载入 EqualizerAPO 配置</span>
        </button>
      {:else}
        <div class="eqapo-box mt-2">
          <div class="flex items-center justify-between">
            <span class="text-[length:var(--text-2xs)] font-semibold" style:color="var(--text-secondary)">
              粘贴 EqualizerAPO 参数文本
            </span>
            <button
              type="button"
              class="btn btn-ghost btn-icon h-5 w-5"
              onclick={() => {
                eqapoFormOpen = false;
                eqapoDraft = "";
              }}
              aria-label="取消导入"
            >
              <UiIcon name="close" size={11} />
            </button>
          </div>
          <textarea
            bind:this={eqapoTextareaEl}
            bind:value={eqapoDraft}
            rows="3"
            class="inpx mt-1.5 font-mono text-[10px]"
            placeholder="例如：Preamp: -2.0 dB&#10;Filter 1: ON PK Fc 100 Hz Gain 3.0 dB Q 1.41"
            onkeydown={(e) => {
              if (e.key === "Escape") {
                eqapoFormOpen = false;
                eqapoDraft = "";
              }
            }}
          ></textarea>
          <div class="mt-1.5 flex justify-end gap-1.5">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              onclick={() => {
                eqapoFormOpen = false;
                eqapoDraft = "";
              }}
            >
              取消
            </button>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={!eqapoDraft.trim() || eqapoApplying}
              onclick={submitEqapo}
            >
              {eqapoApplying ? "解析中…" : "应用配置"}
            </button>
          </div>
        </div>
      {/if}

      {#if warnings.length > 0}
        <ul class="mt-2 space-y-1 rounded-lg border p-2 notice-warn">
          {#each warnings as w}
            <li class="flex items-start gap-1.5 text-[length:var(--text-2xs)] leading-snug notice-warn-text">
              <UiIcon name="warning" size={11} class="mt-0.5 shrink-0" />
              <span>{w}</span>
            </li>
          {/each}
        </ul>
      {/if}

      <p class="dsp-hint">滤波器系数变更采用 20ms 交叉淡化，切换无爆音。</p>
    </div>
  {/if}
</section>

<style>
  .dsp-card {
    padding: 9px 10px;
    border: 1px solid var(--border-subtle);
    border-top-color: var(--border-highlight);
    border-radius: var(--radius-card);
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
  }

  .dsp-card-title {
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-heading);
    color: var(--text-primary);
  }

  .dsp-label {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .dsp-value {
    font-size: var(--text-xs);
    font-weight: 550;
    text-align: right;
    color: var(--text-secondary);
  }

  .dsp-hint {
    margin-top: 6px;
    font-size: var(--text-2xs);
    line-height: var(--leading-normal);
    color: var(--text-quaternary);
  }

  .dsp-freq {
    font-size: 8.5px;
    color: var(--text-quaternary);
  }

  .dsp-db {
    font-size: 8.5px;
    line-height: 1;
    color: var(--text-tertiary);
  }

  .preset-chip {
    padding: 2px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-tertiary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      transform var(--dur-instant) ease-out;
  }
  .preset-chip:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
    border-color: var(--border-default);
  }
  .preset-chip:active:not(:disabled) {
    transform: scale(0.96);
  }
  .preset-chip-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
    color: var(--color-accent-hover);
    font-weight: 600;
  }
  .preset-chip:disabled {
    opacity: 0.38;
    cursor: not-allowed;
  }

  .eq-bar-track {
    position: relative;
    height: 44px;
    width: 100%;
    overflow: hidden;
    border-radius: 3.5px;
    background: var(--eq-track-bg);
  }

  .eq-zero-line {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 1px;
    transform: translateY(-50%);
    background: var(--eq-zero-line);
  }

  .eq-bar-fill {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    border-radius: 2px;
    transition: height 75ms linear, top 75ms linear;
  }

  .eqapo-box {
    padding: 8px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }
</style>
