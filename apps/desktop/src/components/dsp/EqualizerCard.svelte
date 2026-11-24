<script lang="ts">
  /**
   * 10 段动态均衡器、预设曲线与 EqualizerAPO 配置导入卡片。
   */
  import { tick } from "svelte";
  import { api } from "../../lib/api";
  import type { DspSettings } from "../../lib/api";
  import { createKeyedUpdater } from "../../lib/utils/debounce";
  import { formatSignedDb } from "../../lib/utils/format";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    settings: DspSettings;
    onSettingsUpdated: (next: DspSettings) => void;
    onReloadSettings: () => Promise<void>;
    onError: (msg: string) => void;
  }

  let { settings, onSettingsUpdated, onReloadSettings, onError }: Props = $props();

  let eqapoFormOpen = $state(false);
  let eqapoDraft = $state("");
  let eqapoApplying = $state(false);
  let warnings = $state<string[]>([]);
  let eqapoTextareaEl: HTMLTextAreaElement | undefined = $state();

  // svelte-ignore non_reactive_update
  const bandValueEls: Array<HTMLSpanElement | undefined> = [];

  const PRESETS: Record<string, number[]> = {
    平直: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    流行: [1.5, 2.5, 2, 1, 0, -0.5, 0.5, 1.5, 2, 1.5],
    古典: [2, 2.5, 1.5, 0.5, -0.5, -1, -0.5, 1, 2, 2.5],
    人声: [-2, -1, 0.5, 2, 3, 3, 2.5, 1, 0, -1],
  };

  const bandUpdater = createKeyedUpdater<number, number>(80, async (index, gainDb) => {
    try {
      onSettingsUpdated(await api.setEqBand(index, gainDb));
    } catch (e) {
      onError(String(e));
    }
  });

  $effect(() => {
    return () => {
      bandUpdater.cancelAll();
    };
  });

  async function toggleEq(enabled: boolean) {
    try {
      onSettingsUpdated(await api.setEqEnabled(enabled, settings.preamp_db));
    } catch (e) {
      onError(String(e));
    }
  }

  function onBandInput(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    const lbl = bandValueEls[index];
    if (lbl) lbl.textContent = formatSignedDb(v);
    bandUpdater.scheduleThrottled(index, v);
  }

  function onBandChange(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    bandUpdater.commitNow(index, v);
  }

  async function applyPreset(name: string) {
    const gains = PRESETS[name];
    if (!gains) return;
    try {
      onSettingsUpdated(await api.setEqBands(gains));
    } catch (e) {
      onError(String(e));
    }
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
      await onReloadSettings();
      eqapoFormOpen = false;
      eqapoDraft = "";
    } catch (e) {
      warnings = [String(e)];
    } finally {
      eqapoApplying = false;
    }
  }

  function isPresetActive(name: string): boolean {
    const target = PRESETS[name];
    if (!target || target.length !== settings.band_gains.length) return false;
    return target.every((v, idx) => Math.abs(v - settings.band_gains[idx]) < 0.05);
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
      onclick={() => toggleEq(!settings.eq_enabled)}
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
          {formatSignedDb(gain)}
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
          aria-label="{fmtFreq(settings.band_freqs[i])} Hz 增益"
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
