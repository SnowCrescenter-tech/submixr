<script lang="ts">
  /**
   * 麦克风 AI 降噪高级参数、10 段均衡器与 EqualizerAPO 导入（位于「设置 -> AI 降噪与均衡器」）。
   */
  import { tick } from "svelte";
  import { api } from "../lib/api";
  import type { DspSettings, MicChainStatus } from "../lib/api";
  import { gatedInterval } from "../lib/ticker";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    open: boolean;
  }

  let { open }: Props = $props();

  let settings = $state<DspSettings | null>(null);
  let warnings = $state<string[]>([]);
  let loading = $state(false);
  let micStatus = $state<MicChainStatus | null>(null);

  let eqapoFormOpen = $state(false);
  let eqapoDraft = $state("");
  let eqapoApplying = $state(false);
  let eqapoTextareaEl: HTMLTextAreaElement | undefined = $state();

  // 非响应式 DOM 引用，防止滑块拖动高频重建状态
  // svelte-ignore non_reactive_update
  let mixValueEl: HTMLSpanElement | undefined;
  // svelte-ignore non_reactive_update
  let vadValueEl: HTMLSpanElement | undefined;
  // svelte-ignore non_reactive_update
  let attenValueEl: HTMLSpanElement | undefined;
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
      /* ignore */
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

  // 打开降噪设置面板时定时轮询 VAD 与已处理帧计数
  $effect(() => {
    if (!open) return;
    return gatedInterval(() => {
      void loadMicStatus();
    }, 600);
  });

  let mixTimer: number | undefined;
  let pendingMix = 100;
  let vadTimer: number | undefined;
  let pendingVad = 0;
  let attenTimer: number | undefined;
  let pendingAtten = 24;
  const bandTimers = new Map<number, number>();
  const pendingBands = new Map<number, number>();

  $effect(() => {
    return () => {
      if (mixTimer !== undefined) clearTimeout(mixTimer);
      if (vadTimer !== undefined) clearTimeout(vadTimer);
      if (attenTimer !== undefined) clearTimeout(attenTimer);
      for (const timer of bandTimers.values()) clearTimeout(timer);
      bandTimers.clear();
    };
  });

  async function toggleDenoise(enabled: boolean) {
    if (!settings) return;
    settings = await api.setDenoise(enabled, settings.denoise_mix);
    void loadMicStatus();
  }

  function onMixInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    if (mixValueEl) mixValueEl.textContent = `${v}%`;
    pendingMix = v;
    if (mixTimer !== undefined) return;
    mixTimer = window.setTimeout(() => {
      mixTimer = undefined;
      void api.setDenoise(settings?.denoise_enabled ?? false, pendingMix);
    }, 80);
  }

  async function onMixChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    pendingMix = v;
    if (mixTimer !== undefined) {
      clearTimeout(mixTimer);
      mixTimer = undefined;
    }
    settings = await api.setDenoise(settings?.denoise_enabled ?? false, v);
  }

  function onVadInput(e: Event) {
    if (!settings) return;
    const v = Number((e.currentTarget as HTMLInputElement).value);
    if (vadValueEl) vadValueEl.textContent = v <= 0.001 ? "关闭" : `${Math.round(v * 100)}%`;
    pendingVad = v;
    if (vadTimer !== undefined) return;
    vadTimer = window.setTimeout(() => {
      vadTimer = undefined;
      if (!settings) return;
      void api.setDenoiseAdvanced(pendingVad, settings.max_attenuation_db);
    }, 80);
  }

  async function onVadChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    pendingVad = v;
    if (vadTimer !== undefined) {
      clearTimeout(vadTimer);
      vadTimer = undefined;
    }
    settings = await api.setDenoiseAdvanced(v, settings?.max_attenuation_db ?? 24);
  }

  function onAttenInput(e: Event) {
    if (!settings) return;
    const v = Number((e.currentTarget as HTMLInputElement).value);
    if (attenValueEl) attenValueEl.textContent = `${v.toFixed(0)} dB`;
    pendingAtten = v;
    if (attenTimer !== undefined) return;
    attenTimer = window.setTimeout(() => {
      attenTimer = undefined;
      if (!settings) return;
      void api.setDenoiseAdvanced(settings.vad_threshold, pendingAtten);
    }, 80);
  }

  async function onAttenChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    pendingAtten = v;
    if (attenTimer !== undefined) {
      clearTimeout(attenTimer);
      attenTimer = undefined;
    }
    settings = await api.setDenoiseAdvanced(settings?.vad_threshold ?? 0, v);
  }

  async function toggleEq(enabled: boolean) {
    if (!settings) return;
    settings = await api.setEqEnabled(enabled, settings.preamp_db);
  }

  function onBandInput(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    const lbl = bandValueEls[index];
    if (lbl) lbl.textContent = `${v > 0 ? "+" : ""}${v.toFixed(0)}`;
    pendingBands.set(index, v);
    if (bandTimers.has(index)) return;
    const tid = window.setTimeout(() => {
      bandTimers.delete(index);
      const next = pendingBands.get(index);
      if (next !== undefined) {
        void api.setEqBand(index, next);
      }
    }, 80);
    bandTimers.set(index, tid);
  }

  async function onBandChange(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    pendingBands.set(index, v);
    const prevTimer = bandTimers.get(index);
    if (prevTimer !== undefined) {
      clearTimeout(prevTimer);
      bandTimers.delete(index);
    }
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

<section class="flex flex-col gap-3 text-xs" data-testid="dsp-panel">
  {#if loading}
    <p class="px-1 py-2 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
      正在读取降噪与均衡器参数…
    </p>
  {:else if !settings}
    <p class="px-1 py-2 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
      降噪服务暂未就绪
    </p>
  {:else}
    <!-- AI 降噪与 VAD 门控高级设置卡片 -->
    <div class="dsp-card">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex min-w-0 items-center gap-2">
          <UiIcon name="sparkles" size={14} class="text-[var(--color-accent-text)]" />
          <span class="dsp-card-title">AI 降噪</span>
          {#if settings.denoise_enabled}
            <span class="chip chip-success">运行中</span>
          {:else}
            <span class="chip chip-neutral">已关闭</span>
          {/if}
        </div>
        <button
          type="button"
          class="swx swx-lg swx-glow"
          role="switch"
          aria-checked={settings.denoise_enabled}
          aria-label="AI 降噪总开关"
          data-testid="settings-denoise-switch"
          onclick={() => toggleDenoise(!settings!.denoise_enabled)}
        ></button>
      </div>

      <div class="mt-3 grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <!-- 降噪强度 -->
        <div class="rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
          <div class="flex items-center justify-between gap-2">
            <span class="dsp-label">降噪强度</span>
            <span bind:this={mixValueEl} class="dsp-value tnum">
              {settings.denoise_mix}%
            </span>
          </div>
          <input
            type="range"
            min="0"
            max="100"
            value={settings.denoise_mix}
            disabled={!settings.denoise_enabled}
            oninput={onMixInput}
            onchange={onMixChange}
            class="rng mt-2.5 w-full"
            aria-label="降噪强度"
          />
        </div>

        <!-- VAD 语音门控阈值 -->
        <div class="rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
          <div class="flex items-center justify-between gap-2">
            <span class="dsp-label">语音门控 (VAD)</span>
            <span bind:this={vadValueEl} class="dsp-value tnum">
              {settings.vad_threshold <= 0.001 ? "关闭" : `${Math.round(settings.vad_threshold * 100)}%`}
            </span>
          </div>
          <input
            type="range"
            min="0"
            max="0.95"
            step="0.05"
            value={settings.vad_threshold}
            disabled={!settings.denoise_enabled}
            oninput={onVadInput}
            onchange={onVadChange}
            class="rng mt-2.5 w-full"
            aria-label="语音门控阈值"
          />
        </div>

        <!-- 门控最大衰减 -->
        <div class="rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
          <div class="flex items-center justify-between gap-2">
            <span class="dsp-label">静音衰减</span>
            <span bind:this={attenValueEl} class="dsp-value tnum">
              {Math.round(settings.max_attenuation_db)} dB
            </span>
          </div>
          <input
            type="range"
            min="0"
            max="40"
            step="1"
            value={settings.max_attenuation_db}
            disabled={!settings.denoise_enabled || settings.vad_threshold <= 0.001}
            oninput={onAttenInput}
            onchange={onAttenChange}
            class="rng mt-2.5 w-full"
            aria-label="静音衰减 dB"
          />
        </div>

        <!-- 实时 VAD 语音活动度与帧处理状态 -->
        <div class="flex flex-col justify-between rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
          <div class="flex items-center justify-between gap-2">
            <span class="dsp-label">实时语音检测</span>
            <span class="dsp-value tnum">
              {micStatus ? `${Math.round(micStatus.last_vad * 100)}%` : "0%"}
            </span>
          </div>

          <div class="vad-track mt-2" aria-label="实时语音检测概率指示条">
            <div
              class="vad-fill"
              style:width={`${Math.round((micStatus?.last_vad ?? 0) * 100)}%`}
            ></div>
            {#if settings.vad_threshold > 0.001}
              <div
                class="vad-marker"
                style:left={`${Math.round(settings.vad_threshold * 100)}%`}
                title="门控触发线"
              ></div>
            {/if}
          </div>

          <div class="mt-1.5 text-[length:var(--text-2xs)]">
            {#if settings.denoise_enabled && micStatus?.running}
              <span class="tnum" style:color="var(--color-success-text)">
                延迟 ≈ 10 ms
              </span>
            {:else if settings.denoise_enabled && micStatus && !micStatus.running}
              <span style:color="var(--color-warning-text)">
                {micStatus.reason ?? "麦克风链路未启动"}
              </span>
            {:else}
              <span style:color="var(--text-tertiary)">关闭时零延迟直通</span>
            {/if}
          </div>
        </div>
      </div>
    </div>

    <!-- 10 段动态均衡器卡片 -->
    <div class="dsp-card">
      <div class="flex items-center justify-between gap-2">
        <div class="flex min-w-0 items-center gap-2">
          <UiIcon name="sliders" size={14} class="text-[var(--color-info-text)]" />
          <span class="dsp-card-title">10 段均衡器</span>
          {#if settings.eq_enabled}
            <span class="chip chip-success">已开启</span>
          {:else}
            <span class="chip chip-neutral">已关闭</span>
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

      <div class="mt-2.5 flex flex-wrap gap-1.5">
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

      <div class="mt-3 flex items-end justify-between gap-1.5">
        {#each settings.band_gains as gain, i}
          <div class="flex min-w-0 flex-1 flex-col items-center gap-1">
            <span bind:this={bandValueEls[i]} class="dsp-db tnum">
              {gain > 0 ? "+" : ""}{Math.round(gain)}
            </span>
            <div class="eq-bar-track">
              <div class="eq-zero-line"></div>
              <div
                class="eq-bar-fill"
                style:background={barColor(gain)}
                style:width="46%"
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

      <div
        class="mt-2.5 flex flex-wrap items-center justify-between gap-2 border-t pt-2"
        style:border-color="var(--border-subtle)"
      >
        <div class="flex items-center gap-2">
          <span class="dsp-label">预放大 (Preamp)</span>
          <span class="dsp-value tnum">{settings.preamp_db.toFixed(1)} dB</span>
        </div>

        {#if !eqapoFormOpen}
          <button
            type="button"
            onclick={openEqapoForm}
            class="btn btn-secondary btn-sm"
            data-testid="eqapo-trigger"
          >
            <UiIcon name="code" size={12} />
            <span>导入 EqualizerAPO 配置</span>
          </button>
        {/if}
      </div>

      {#if eqapoFormOpen}
        <div class="eqapo-box mt-2">
          <div class="flex items-center justify-between">
            <span class="text-[length:var(--text-2xs)] font-semibold" style:color="var(--text-secondary)">
              粘贴 EqualizerAPO 配置文本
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
            placeholder="Preamp: -2.0 dB&#10;Filter 1: ON PK Fc 100 Hz Gain 3.0 dB Q 1.41"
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
    </div>
  {/if}
</section>

<style>
  .dsp-card {
    padding: 12px 13px;
    border: none;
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
    font-weight: 500;
    color: var(--text-secondary);
  }

  .dsp-value {
    font-size: var(--text-xs);
    font-weight: 600;
    text-align: right;
    color: var(--text-primary);
  }

  .dsp-freq {
    font-size: 10.5px;
    color: var(--text-tertiary);
  }

  .dsp-db {
    font-size: 10.5px;
    line-height: 1;
    color: var(--text-secondary);
  }

  .vad-track {
    position: relative;
    height: 7px;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius-pill);
    background: var(--meter-track-bg);
  }
  .vad-fill {
    height: 100%;
    border-radius: var(--radius-pill);
    background: var(--color-success);
    transition: width 120ms ease-out;
  }
  .vad-marker {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--color-warning);
  }

  .preset-chip {
    padding: 3px 10px;
    border: 1px solid transparent;
    border-radius: var(--radius-pill);
    background: var(--surface-inset);
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .preset-chip:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }
  .preset-chip-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
    color: var(--color-accent-text);
    font-weight: 600;
  }
  .preset-chip:disabled {
    opacity: 0.42;
    cursor: not-allowed;
  }

  .eq-bar-track {
    position: relative;
    height: 46px;
    width: 100%;
    overflow: hidden;
    border-radius: 4px;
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
    padding: 9px;
    border: none;
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }
</style>
