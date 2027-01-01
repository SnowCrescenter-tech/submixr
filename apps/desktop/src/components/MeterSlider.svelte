<script lang="ts">
  /**
   * 响度与音量一体化滑块。音量输入实时生效，电平跟随采样单独更新。
   *
   * 视觉层次：
   * - 轨道底层：--msl-track-bg
   * - 设定音量范围：--msl-vol-bg（或 --msl-vol-mic-bg），随拖动滑块实时伸展
   * - 实时响度流：onTick 直接计算 `shown * currentScale` 写入 GPU transform，严格等比例约束在设定音量内
   */
  import { createVolumeWheel, wheelStep } from "../lib/utils/volume";
  import { METER_SILENCE_THRESHOLD, onMeterTick } from "../lib/controllers/meter";
  import { wakeAnimationLoop } from "../lib/ticker";
  import { outputPeak, micPeak, sessionPeak } from "../lib/telemetry";

  export type MeterSliderTier = "primary" | "secondary" | "app";

  interface Props {
    source?: "output" | "mic" | "none" | { session: number };
    value: number;
    muted?: boolean;
    disabled?: boolean;
    tone?: "output" | "mic";
    tier?: MeterSliderTier;
    wheelEnabled?: boolean;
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
    tier = "primary",
    wheelEnabled = false,
    compact = false,
    peakHoldMs = 750,
    ariaLabel,
    testId,
    onInput,
    onCommit,
  }: Props = $props();

  // 静音时仍保留原音量位置记忆，不强行归零；通过静音态轨道灰化清晰表达静音
  const effectiveValue = $derived(
    Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0)),
  );
  const ariaValueText = $derived(`${Math.round(effectiveValue * 100)}%${muted ? "，已静音" : ""}`);

  // 跟随系统减弱动态效果偏好，开启时降低电平刷新频次并隐藏峰值跌落动效
  let reducedMotion = false;
  $effect(() => {
    if (typeof window === "undefined" || !window.matchMedia) return;
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
    reducedMotion = mq.matches;
    const onChange = (e: MediaQueryListEvent) => {
      reducedMotion = e.matches;
    };
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  });

  // 拖动与静音不等下一次采样，避免电平条短时超出音量范围。
  let currentScale = 1;
  $effect(() => {
    currentScale = muted ? 0 : Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
    if (shown > METER_SILENCE_THRESHOLD || peak > METER_SILENCE_THRESHOLD) {
      wakeAnimationLoop();
    }
  });

  // 会话列表刷新会替换对象。只在实际音源改变时重新订阅，避免打断唯一电平条的取帧时钟。
  const meterKey = $derived(typeof source === "object" ? source.session : source);

  // svelte-ignore non_reactive_update
  let levelEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let peakTrackEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let peakEl: HTMLDivElement | undefined;

  let shown = 0;
  let peak = 0;
  let peakAt = 0;
  let lastTickAt = 0;
  let lastReducedPaintAt = 0;
  let lastScaled = -1;
  let lastPeakScaled = -1;
  let lastPeakVisible = false;

  $effect(() => {
    const key = meterKey;
    if (key === "none") {
      shown = 0;
      peak = 0;
      lastTickAt = 0;
      lastScaled = 0;
      lastPeakScaled = 0;
      lastPeakVisible = false;
      if (levelEl) {
        levelEl.style.transform = "scaleX(0)";
        levelEl.style.willChange = "";
      }
      if (peakEl) peakEl.style.opacity = "0";
      return;
    }
    const readPeak = key === "output" ? outputPeak : key === "mic" ? micPeak : () => sessionPeak(key);
    const kind = typeof key === "number" ? "sessions" : key;
    return onMeterTick(kind, () => currentScale <= 0.002 ? 0 : readPeak(), (now, raw) => {
      // 完全静音且残影与峰值线均已归零时主动返回 false，令受控 rAF 休眠至 0 FPS
      if (raw <= METER_SILENCE_THRESHOLD && shown < 0.001 && peak <= 0.008) {
        shown = 0;
        peak = 0;
        if (levelEl && lastTickAt) levelEl.style.willChange = "";
        lastTickAt = 0;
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

      // 减弱动态效果模式下将电平滑条降频至约 5Hz 并关闭峰值线跳动
      if (reducedMotion) {
        if (now - lastReducedPaintAt < 200) return true;
        lastReducedPaintAt = now;
        shown = raw;
        peak = 0;
        const scaled = Math.max(0, Math.min(1, shown * currentScale));
        if (levelEl && Math.abs(scaled - lastScaled) >= 0.01) {
          lastScaled = scaled;
          levelEl.style.transform = `scaleX(${scaled.toFixed(3)})`;
        }
        if (peakEl && lastPeakVisible) {
          lastPeakVisible = false;
          peakEl.style.opacity = "0";
        }
        return true;
      }

      // 只为活动中的电平条提示合成，避免长列表里静止的滑块一直占用图层。
      if (levelEl && !lastTickAt) levelEl.style.willChange = "transform";
      // 基于真实帧间隔做指数包络平滑，确保 60Hz/120Hz/240Hz 显示器下落速度一致
      const dt = lastTickAt > 0 ? Math.min(100, Math.max(4, now - lastTickAt)) : 16.67;
      lastTickAt = now;
      const alpha = raw > shown ? 1 - Math.exp(-dt / 13) : 1 - Math.exp(-dt / 110);
      shown += (raw - shown) * alpha;
      const scaled = Math.max(0, Math.min(1, shown * currentScale));

      if (levelEl && Math.abs(scaled - lastScaled) >= 0.001) {
        lastScaled = scaled;
        levelEl.style.transform = `scaleX(${scaled.toFixed(4)})`;
      }

      if (peakHoldMs <= 0) {
        peak = 0;
      } else if (raw > peak) {
        peak = raw;
        peakAt = now;
      } else if (now - peakAt > peakHoldMs) {
        const peakAlpha = 1 - Math.exp(-dt / 130);
        peak += (raw - peak) * peakAlpha;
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

  const readWheel = createVolumeWheel();

  function handleWheel(e: WheelEvent) {
    if (!wheelEnabled || disabled) return;
    const step = wheelStep(e);
    const delta = readWheel(e, step);
    // 横滑与已到上下限时放行列表滚动。其余垂直输入在累积期间也要保持滑块位置。
    if (!step || (step > 0 ? effectiveValue >= 1 : effectiveValue <= 0)) return;
    e.preventDefault();
    e.stopPropagation();
    if (!delta) return;
    const next = Math.round(Math.max(0, Math.min(1, effectiveValue + delta)) * 100) / 100;
    onInput(next);
    onCommit?.(next);
  }
</script>

<div
  class="msl-wrap"
  class:msl-compact={compact}
  class:msl-disabled={disabled}
  class:msl-muted={muted}
  class:msl-tier-primary={tier === "primary"}
  class:msl-tier-secondary={tier === "secondary"}
  class:msl-tier-app={tier === "app"}
  class:msl-tone-mic={tone === "mic"}
  data-testid={testId}
  onwheel={handleWheel}
>
  <div class="msl-bar" aria-hidden="true">
    <div
      class="msl-vol"
      class:msl-vol-mic={tone === "mic"}
      style:transform={`scaleX(${effectiveValue.toFixed(4)})`}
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
    aria-valuetext={ariaValueText}
    class="msl-input"
    oninput={handleRangeInput}
    onchange={handleRangeCommit}
    onpointercancel={handleRangeCommit}
    onclick={(e) => e.stopPropagation()}
    onpointerdown={(e) => e.stopPropagation()}
  />
</div>

<style>
  .msl-wrap {
    --msl-track-h: 6px;
    --msl-thumb-size: 14px;
    --msl-thumb-core-active: var(--msl-thumb-core);
    position: relative;
    display: flex;
    align-items: center;
    width: 100%;
    min-width: 0;
    height: var(--msl-height, 20px);
  }
  .msl-compact {
    height: var(--msl-compact-height, 18px);
    --msl-track-h: 5.5px;
    --msl-thumb-size: 12px;
  }
  /* 三层视觉权重：主设备稍粗主题蓝，非默认设备中等灰蓝，子应用纤细克制且 Hover/拖动时高亮 */
  .msl-tier-secondary {
    --msl-track-h: 5px;
    --msl-thumb-size: 12px;
    --msl-thumb-core-active: var(--msl-thumb-core-secondary);
  }
  .msl-compact.msl-tier-secondary {
    --msl-track-h: 4.5px;
    --msl-thumb-size: 11px;
  }
  .msl-tier-app {
    --msl-track-h: 4px;
    --msl-thumb-size: 11px;
    --msl-thumb-core-active: var(--msl-thumb-core-secondary);
  }
  .msl-compact.msl-tier-app {
    --msl-track-h: 3.5px;
    --msl-thumb-size: 10px;
  }
  .msl-tone-mic {
    --msl-thumb-core-active: var(--msl-thumb-core-mic);
  }
  .msl-muted {
    --msl-thumb-core-active: var(--msl-thumb-core-muted);
  }
  .msl-disabled {
    opacity: 0.45;
  }

  .msl-bar {
    position: relative;
    width: 100%;
    height: var(--msl-track-h);
    border-radius: var(--radius-pill);
    background: var(--msl-track-bg);
    contain: paint;
    overflow: clip;
    pointer-events: none;
  }

  .msl-vol {
    position: absolute;
    inset: 0;
    border-radius: var(--radius-pill);
    transform-origin: left center;
    background: var(--msl-vol-bg);
    transition: background var(--dur-fast) var(--ease-apple);
  }
  .msl-vol-mic {
    background: var(--msl-vol-mic-bg);
  }
  .msl-tier-secondary:not(.msl-tone-mic) .msl-vol {
    background: var(--msl-vol-secondary-bg);
  }
  .msl-tier-app:not(.msl-tone-mic) .msl-vol {
    background: var(--msl-vol-app-bg);
  }
  .msl-tier-app:not(.msl-tone-mic):not(.msl-muted):hover .msl-vol,
  .msl-tier-app:not(.msl-tone-mic):not(.msl-muted):focus-within .msl-vol {
    background: var(--msl-vol-bg);
  }
  .msl-muted .msl-vol {
    background: var(--msl-vol-muted-bg);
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
    left: 0;
    right: 0;
    top: 50%;
    transform: translateY(-50%);
    z-index: 2;
    width: 100%;
    height: 24px;
    margin: 0;
    background: transparent;
    cursor: pointer;
    outline: none;
    touch-action: pan-y;
  }
  .msl-input::-webkit-slider-runnable-track {
    height: var(--msl-track-h);
    background: transparent;
  }
  /* Fluent 精致圆点：纯白外壳搭配居中主题色内芯，仅合成 transform 避免拖动期间样式重算 */
  .msl-input::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: var(--msl-thumb-size);
    height: var(--msl-thumb-size);
    margin-top: calc((var(--msl-track-h) - var(--msl-thumb-size)) / 2);
    border-radius: 50%;
    background: radial-gradient(
      circle,
      var(--msl-thumb-core-active) 0%,
      var(--msl-thumb-core-active) 34%,
      var(--control-thumb) 40%,
      var(--control-thumb) 100%
    );
    border: 1px solid var(--thumb-border);
    box-shadow: var(--shadow-thumb);
    transition: transform var(--dur-instant) var(--ease-apple);
  }
  .msl-tier-app:not(.msl-tone-mic):not(.msl-muted) .msl-input:hover:not(:disabled)::-webkit-slider-thumb,
  .msl-tier-app:not(.msl-tone-mic):not(.msl-muted) .msl-input:focus-visible:not(:disabled)::-webkit-slider-thumb {
    background: radial-gradient(
      circle,
      var(--msl-thumb-core) 0%,
      var(--msl-thumb-core) 34%,
      var(--control-thumb) 40%,
      var(--control-thumb) 100%
    );
  }
  @media (hover: hover) and (pointer: fine) {
    .msl-input:hover:not(:disabled)::-webkit-slider-thumb {
      transform: scale(1.12);
    }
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
