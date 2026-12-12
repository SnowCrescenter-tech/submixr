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
  // svelte-ignore non_reactive_update
  const bandFillEls: Array<HTMLDivElement | undefined> = [];

  const PRESETS: Record<string, number[]> = {
    平直: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    流行: [1.5, 2.5, 2, 1, 0, -0.5, 0.5, 1.5, 2, 1.5],
    古典: [2, 2.5, 1.5, 0.5, -0.5, -1, -0.5, 1, 2, 2.5],
    人声: [-2, -1, 0.5, 2, 3, 3, 2.5, 1, 0, -1],
  };

  const anyPresetActive = $derived(
    Object.keys(PRESETS).some((name) => isPresetActive(name)),
  );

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

  function barHalfPct(db: number): number {
    // 严格锚定至旋转后 112px 轨道与 8px 推子帽的真实物理中心位移，绝不穿出推子帽外侧
    if (Math.abs(db) < 0.05) return 0;
    const norm = Math.min(Math.abs(db) / 24, 1);
    return Number((norm * 46.43).toFixed(2));
  }

  function onBandInput(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    const lbl = bandValueEls[index];
    if (lbl) lbl.textContent = formatSignedDb(v);
    const fill = bandFillEls[index];
    if (fill) {
      const pct = barHalfPct(v);
      fill.style.background = barColor(v);
      fill.style.top = v >= 0 ? `${50 - pct}%` : "50%";
      fill.style.height = `${pct}%`;
    }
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

  function fmtFreq(hz: number): string {
    return hz >= 1000 ? `${hz / 1000}k` : `${hz}`;
  }
</script>

<section class="card p-4">
  <div class="flex items-center justify-between gap-2">
    <div class="flex min-w-0 items-center gap-2">
      <h3 class="dsp-card-title">10 段均衡器</h3>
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

  <div class="mt-2.5 flex flex-wrap items-center gap-1.5">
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
    {#if settings.eq_enabled && !anyPresetActive}
      <span class="chip chip-accent">自定义曲线</span>
    {/if}
  </div>

  <!-- 标准 10 段纵向专业推子矩阵（带贯穿 0 dB 基准线与双向着色增益填充） -->
  <div
    class="mt-3 rounded-xl px-2.5 py-3"
    style:background="var(--surface-inset)"
  >
    <div class="relative grid grid-cols-10 gap-1">
      <!-- 贯穿 10 段的 0 dB 水平基准参考线 -->
      <div class="eq-matrix-zero-line" aria-hidden="true"></div>

      {#each settings.band_gains as gain, i}
        {@const halfPct = barHalfPct(gain)}
        <div class="relative z-[1] flex min-w-0 flex-col items-center gap-2">
          <span
            bind:this={bandValueEls[i]}
            class="dsp-db tnum"
            style:color={gain > 0.05
              ? "var(--color-warning-text)"
              : gain < -0.05
                ? "var(--color-accent-text)"
                : "var(--text-secondary)"}
          >
            {formatSignedDb(gain)}
          </span>

          <div class="eq-fader-stage" class:is-disabled={!settings.eq_enabled}>
            <div class="eq-vtrack" aria-hidden="true">
              <div class="eq-vzero"></div>
              <div
                bind:this={bandFillEls[i]}
                class="eq-vfill"
                style:background={barColor(gain)}
                style:top={gain >= 0 ? `${50 - halfPct}%` : "50%"}
                style:height={`${halfPct}%`}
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
              class="eq-vrange"
              class:is-boost={gain > 0.05}
              class:is-cut={gain < -0.05}
              aria-label="{fmtFreq(settings.band_freqs[i])} Hz 增益"
            />
          </div>

          <span class="dsp-freq tnum">{fmtFreq(settings.band_freqs[i])}</span>
        </div>
      {/each}
    </div>
  </div>

  <div
    class="mt-3 flex flex-wrap items-center justify-between gap-2 border-t pt-2.5"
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
    {:else}
      <button
        type="button"
        onclick={() => {
          eqapoFormOpen = false;
          eqapoDraft = "";
        }}
        class="btn btn-secondary btn-sm"
      >
        <UiIcon name="chevron-up" size={12} />
        <span>收起导入面板</span>
      </button>
    {/if}
  </div>

  {#if eqapoFormOpen}
    <div class="eqapo-box mt-2.5">
      <div class="flex items-center justify-between">
        <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
          粘贴 EqualizerAPO 配置文本
        </span>
        <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          输入有效配置后可点击应用
        </span>
      </div>
      <textarea
        bind:this={eqapoTextareaEl}
        bind:value={eqapoDraft}
        rows="4"
        class="inpx mt-2 min-h-[112px] font-mono text-[length:var(--text-xs)]"
        placeholder="示例：Preamp: -2.0 dB&#10;Filter 1: ON PK Fc 100 Hz Gain 3.0 dB Q 1.41"
        onkeydown={(e) => {
          if (e.key === "Escape") {
            eqapoFormOpen = false;
            eqapoDraft = "";
          }
        }}
      ></textarea>
      <div class="mt-2 flex justify-end gap-1.5">
        <button
          type="button"
          class="btn btn-secondary btn-sm"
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
</section>

<style>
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
    font-size: var(--text-2xs);
    color: var(--text-tertiary);
    line-height: 1.1;
  }
  .dsp-db {
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1.1;
  }
  .preset-chip {
    padding: 4px 11px;
    border: 1px solid var(--border-subtle);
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

  .eq-matrix-zero-line {
    position: absolute;
    left: 6px;
    right: 6px;
    /* 12px(顶部读数) + 8px(gap) + 56px(推子半高) = 76px 精准穿过 0 dB 中位 */
    top: 76px;
    height: 1px;
    border-top: 1px dashed var(--eq-zero-line);
    pointer-events: none;
    z-index: 0;
  }

  .eq-fader-stage {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 112px;
  }
  .eq-fader-stage.is-disabled {
    opacity: 0.42;
  }
  .eq-vtrack {
    position: relative;
    width: 6px;
    height: 100%;
    border-radius: var(--radius-pill);
    background: var(--eq-track-bg);
    overflow: hidden;
    pointer-events: none;
  }
  .eq-vzero {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 1.5px;
    transform: translateY(-50%);
    background: var(--eq-zero-line);
  }
  .eq-vfill {
    position: absolute;
    left: 0;
    right: 0;
    border-radius: var(--radius-pill);
  }

  .eq-vrange {
    -webkit-appearance: none;
    appearance: none;
    position: absolute;
    width: 112px;
    height: 22px;
    margin: 0;
    background: transparent;
    transform: rotate(-90deg);
    cursor: pointer;
    outline: none;
  }
  .eq-vrange::-webkit-slider-runnable-track {
    height: 6px;
    background: transparent;
  }
  /* 专业调音台风格胶囊推子帽（旋转 -90deg：宽 8px=垂直高，高 15px=水平宽，内嵌极细中心刻度线） */
  .eq-vrange::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 8px;
    height: 15px;
    margin-top: -4.5px;
    border-radius: 3px;
    background: linear-gradient(
      90deg,
      var(--control-thumb) 0%,
      var(--control-thumb) 38%,
      var(--border-strong) 38%,
      var(--border-strong) 62%,
      var(--control-thumb) 62%,
      var(--control-thumb) 100%
    );
    box-shadow: var(--shadow-thumb);
    transition:
      transform var(--dur-instant) var(--ease-apple),
      box-shadow var(--dur-fast) var(--ease-apple);
  }
  .eq-vrange.is-boost::-webkit-slider-thumb {
    background: linear-gradient(
      90deg,
      var(--control-thumb) 0%,
      var(--control-thumb) 38%,
      var(--color-warning) 38%,
      var(--color-warning) 62%,
      var(--control-thumb) 62%,
      var(--control-thumb) 100%
    );
  }
  .eq-vrange.is-cut::-webkit-slider-thumb {
    background: linear-gradient(
      90deg,
      var(--control-thumb) 0%,
      var(--control-thumb) 38%,
      var(--color-accent) 38%,
      var(--color-accent) 62%,
      var(--control-thumb) 62%,
      var(--control-thumb) 100%
    );
  }
  .eq-vrange:hover:not(:disabled)::-webkit-slider-thumb {
    transform: scale(1.14);
  }
  .eq-vrange:active:not(:disabled)::-webkit-slider-thumb {
    transform: scale(1.18);
    box-shadow: var(--shadow-thumb-active);
  }
  .eq-vrange:focus-visible::-webkit-slider-thumb {
    box-shadow: var(--focus-ring-soft);
  }
  .eq-vrange:disabled {
    cursor: not-allowed;
  }

  .eqapo-box {
    padding: 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-inset);
  }
</style>
