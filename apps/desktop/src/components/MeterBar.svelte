<script lang="ts">
  /**
   * 3px 胶囊电平条。
   *
   * 性能铁律（铁律 11）：
   * - 严禁通过 Svelte `$state` 驱动 60fps 视觉包络。
   * - `onTick` 直接读写 `telemetry.ts` 中的非响应式 `meterStore` 并直接写 DOM `element.style.*`。
   */
  import { onTick } from "../lib/ticker";
  import { outputPeak, micPeak, sessionPeak } from "../lib/telemetry";

  interface Props {
    source?: "output" | "mic" | { session: number };
    height?: number;
    tone?: "output" | "mic";
    peakHoldMs?: number;
  }

  let { source = "output", height = 3, tone = "output", peakHoldMs = 800 }: Props = $props();

  function read(): number {
    const s = source;
    if (s === "output") return outputPeak();
    if (s === "mic") return micPeak();
    return sessionPeak(s.session);
  }

  // 非响应式 DOM 引用（故意不用 $state，避免每帧触发响应式图更新）
  // svelte-ignore non_reactive_update
  let barEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let peakEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let trackEl: HTMLDivElement | undefined;

  let shown = 0;
  let peak = 0;
  let peakAt = 0;

  onTick(() => {
    const target = read();
    shown += (target - shown) * (target > shown ? 0.7 : 0.12);

    if (barEl) {
      barEl.style.width = (Math.max(0, Math.min(1, shown)) * 100).toFixed(1) + "%";
    }

    if (target > peak) {
      peak = target;
      peakAt = performance.now();
    } else if (peakHoldMs > 0 && performance.now() - peakAt > peakHoldMs) {
      peak += (target - peak) * 0.1;
    }

    if (peakEl) {
      peakEl.style.left = (Math.max(0, Math.min(1, peak)) * 100).toFixed(1) + "%";
    }

    if (trackEl) {
      trackEl.setAttribute("aria-valuenow", String(Math.round(Math.max(0, Math.min(1, shown)) * 100)));
    }
  });
</script>

<div
  bind:this={trackEl}
  class="meter-track"
  style="height:{height}px"
  role="meter"
  aria-label={tone === "mic" ? "麦克风电平" : "输出电平"}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow="0"
>
  <div bind:this={barEl} class="meter-fill" class:meter-fill-mic={tone === "mic"} style="width:0%"></div>
  {#if peakHoldMs > 0}
    <div bind:this={peakEl} class="meter-peak" style="left:0%"></div>
  {/if}
</div>

<style>
  .meter-track {
    position: relative;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius-pill);
    background: var(--meter-track-bg);
  }

  .meter-fill {
    height: 100%;
    border-radius: var(--radius-pill);
    background: linear-gradient(
      90deg,
      var(--color-accent) 0%,
      var(--color-accent-grad-from) 100%
    );
  }

  .meter-fill-mic {
    background: linear-gradient(
      90deg,
      var(--color-success) 0%,
      var(--color-info) 100%
    );
  }

  .meter-peak {
    position: absolute;
    top: 0;
    width: 1.5px;
    height: 100%;
    background: var(--meter-peak-color);
  }
</style>
