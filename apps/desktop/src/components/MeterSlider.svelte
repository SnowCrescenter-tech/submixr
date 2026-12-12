<script lang="ts">
  /**
   * 响度与音量一体化滑块（仿 Windows 现代音量合成器视觉，且维持 60fps 零 Svelte 响应式更新）。
   *
   * 视觉层次：
   * - 轨道底层：--msl-track-bg
   * - 设定音量范围：--msl-vol-bg（或 --msl-vol-mic-bg），随拖动滑块实时伸展
   * - 实时响度流：onTick 直接计算 `shown * currentScale` 写入 GPU transform，严格等比例约束在设定音量内
   */
  import { onTick, wakeAnimationLoop } from "../lib/ticker";
  import { outputPeak, micPeak, sessionPeak } from "../lib/telemetry";

  interface Props {
    source?: "output" | "mic" | "none" | { session: number };
    value: number;
    muted?: boolean;
    disabled?: boolean;
    tone?: "output" | "mic";
    compact?: boolean;
    peakHoldMs?: number;
    ariaLabel: string;
    testId?: string;
    onInput: (value: number) => void;
    onCommit?: (value: number) => void;
  }

  let {
    source = "output",
    value,
    muted = false,
    disabled = false,
    tone = "output",
    compact = false,
    peakHoldMs = 750,
    ariaLabel,
    testId,
    onInput,
    onCommit,
  }: Props = $props();

  const effectiveValue = $derived(
    muted ? 0 : Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0)),
  );
  const effectivePct = $derived(Math.round(effectiveValue * 1000) / 10);

  // 非响应式动画基准（60fps rAF 直接读取，绝不触发 Svelte 树更新）
  let currentScale = 1;
  $effect(() => {
    currentScale = muted ? 0 : Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
    if (shown > 0.0005 || peak > 0.0005) {
      wakeAnimationLoop();
    }
  });

  function readPeak(): number {
    const s = source;
    if (s === "none") return 0;
    if (s === "output") return outputPeak();
    if (s === "mic") return micPeak();
    return sessionPeak(s.session);
  }

  // svelte-ignore non_reactive_update
  let levelEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let peakTrackEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let peakEl: HTMLDivElement | undefined;

  let shown = 0;
  let peak = 0;
  let peakAt = 0;
  let lastScaled = -1;
  let lastPeakScaled = -1;
  let lastPeakVisible = false;

  $effect(() => {
    if (source === "none") {
      shown = 0;
      peak = 0;
      lastScaled = 0;
      lastPeakScaled = 0;
      lastPeakVisible = false;
      if (levelEl) levelEl.style.transform = "scaleX(0)";
      if (peakEl) peakEl.style.opacity = "0";
      return;
    }
    return onTick((now) => {
      const raw = currentScale <= 0.002 ? 0 : readPeak();

      // 完全静音且残影与峰值线均已归零时主动返回 false，令受控 rAF 休眠至 0 FPS
      if (raw <= 0.0005 && shown < 0.001 && peak <= 0.008) {
        shown = 0;
        peak = 0;
        if (levelEl && lastScaled !== 0) {
          lastScaled = 0;
          levelEl.style.transform = "scaleX(0)";
        }
        if (peakEl && lastPeakVisible) {
          lastPeakVisible = false;
          peakEl.style.opacity = "0";
        }
        return false;
      }

      shown += (raw - shown) * (raw > shown ? 0.72 : 0.14);
      const scaled = Math.max(0, Math.min(1, shown * currentScale));

      if (levelEl && Math.abs(scaled - lastScaled) >= 0.001) {
        lastScaled = scaled;
        levelEl.style.transform = `scaleX(${scaled.toFixed(4)})`;
      }

      if (raw > peak) {
        peak = raw;
        peakAt = now;
      } else if (peakHoldMs > 0 && now - peakAt > peakHoldMs) {
        peak += (raw - peak) * 0.12;
      }

      if (peakTrackEl && peakEl) {
        const scaledPeak = Math.max(0, Math.min(1, peak * currentScale));
        const visiblePeak = scaledPeak > 0.008;
        if (visiblePeak !== lastPeakVisible) {
          lastPeakVisible = visiblePeak;
          peakEl.style.opacity = visiblePeak ? "1" : "0";
        }
        if (visiblePeak && Math.abs(scaledPeak - lastPeakScaled) >= 0.001) {
          lastPeakScaled = scaledPeak;
          peakTrackEl.style.transform = `translate3d(${(scaledPeak * 100).toFixed(2)}%, 0, 0)`;
        }
      }
      return true;
    });
  });

  function handleRangeInput(e: Event) {
    e.stopPropagation();
    const v = Number((e.currentTarget as HTMLInputElement).value);
    onInput(v);
  }

  function handleRangeCommit(e: Event) {
    e.stopPropagation();
    const v = Number((e.currentTarget as HTMLInputElement).value);
    onCommit?.(v);
  }
</script>

<div
  class="msl-wrap"
  class:msl-compact={compact}
  class:msl-disabled={disabled}
  data-testid={testId}
>
  <div class="msl-bar" aria-hidden="true">
    <div
      class="msl-vol"
      class:msl-vol-mic={tone === "mic"}
      style:width={`${effectivePct}%`}
    ></div>
    <div
      bind:this={levelEl}
      class="msl-level"
      class:msl-level-mic={tone === "mic"}
      style:transform="scaleX(0)"
    ></div>
    {#if peakHoldMs > 0}
      <div bind:this={peakTrackEl} class="msl-peak-track" style:transform="translate3d(0, 0, 0)">
        <div bind:this={peakEl} class="msl-peak" style:opacity="0"></div>
      </div>
    {/if}
  </div>

  <input
    type="range"
    min="0"
    max="1"
    step="0.01"
    value={effectiveValue}
    {disabled}
    aria-label={ariaLabel}
    class="msl-input"
    oninput={handleRangeInput}
    onchange={handleRangeCommit}
    onclick={(e) => e.stopPropagation()}
    onpointerdown={(e) => e.stopPropagation()}
  />
</div>

<style>
  .msl-wrap {
    position: relative;
    display: flex;
    align-items: center;
    width: 100%;
    min-width: 0;
    height: 18px;
  }
  .msl-compact {
    height: 16px;
  }
  .msl-disabled {
    opacity: 0.45;
  }

  .msl-bar {
    position: relative;
    width: 100%;
    height: 6px;
    border-radius: var(--radius-pill);
    background: var(--msl-track-bg);
    overflow: hidden;
    pointer-events: none;
  }
  .msl-compact .msl-bar {
    height: 5px;
  }

  .msl-vol {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: var(--radius-pill);
    background: var(--msl-vol-bg);
    transition: width 40ms linear;
  }
  .msl-vol-mic {
    background: var(--msl-vol-mic-bg);
  }

  .msl-level {
    position: absolute;
    inset: 0;
    border-radius: var(--radius-pill);
    transform-origin: left center;
    background: var(--msl-level-overlay);
  }
  .msl-level-mic {
    background: var(--msl-level-mic-overlay);
  }

  .msl-peak-track {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .msl-peak {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 1.5px;
    background: var(--meter-peak-color);
    transition: opacity 120ms linear;
  }

  .msl-input {
    -webkit-appearance: none;
    appearance: none;
    position: absolute;
    inset: 0;
    z-index: 2;
    width: 100%;
    height: 18px;
    margin: 0;
    background: transparent;
    cursor: pointer;
    outline: none;
  }
  .msl-compact .msl-input {
    height: 16px;
  }
  .msl-input::-webkit-slider-runnable-track {
    height: 6px;
    background: transparent;
  }
  .msl-compact .msl-input::-webkit-slider-runnable-track {
    height: 5px;
  }
  .msl-input::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 12px;
    height: 12px;
    margin-top: -3px;
    border-radius: 50%;
    background: var(--control-thumb);
    box-shadow: var(--shadow-thumb);
    transition:
      transform var(--dur-instant) var(--ease-apple),
      box-shadow var(--dur-fast) var(--ease-apple);
  }
  .msl-compact .msl-input::-webkit-slider-thumb {
    width: 11px;
    height: 11px;
    margin-top: -2.5px;
  }
  .msl-input:hover:not(:disabled)::-webkit-slider-thumb {
    transform: scale(1.12);
  }
  .msl-input:active:not(:disabled)::-webkit-slider-thumb {
    transform: scale(1.16);
    box-shadow: var(--shadow-thumb-active);
  }
  .msl-input:focus-visible::-webkit-slider-thumb {
    box-shadow: var(--focus-ring-soft);
  }
  .msl-input:disabled {
    cursor: not-allowed;
  }

  @media (prefers-contrast: more) {
    .msl-bar {
      outline: 1px solid var(--border-default);
    }
    .msl-input::-webkit-slider-thumb {
      outline: 1.5px solid var(--surface-window);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .msl-vol,
    .msl-input::-webkit-slider-thumb {
      transition-duration: 0.01ms !important;
    }
    .msl-input:hover:not(:disabled)::-webkit-slider-thumb,
    .msl-input:active:not(:disabled)::-webkit-slider-thumb {
      transform: none !important;
    }
  }
</style>
