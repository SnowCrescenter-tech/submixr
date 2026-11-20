<script lang="ts">
  /**
   * 电平条（PRD §5.3：3px 电平条）。
   *
   * # 性能要点（本里程碑踩到的坑，务必保留）
   *
   * **绝不能用 Svelte `$state` 驱动 60fps 的电平值**。
   * 每帧写 `$state` 会让 Svelte 重算 `$derived` 并对整棵组件树做 DOM diff；
   * 60fps × 2~N 个电平条时实测把主进程吃到 **104% 单核**（占满一个核）。
   *
   * 正确做法：`onTick` 里**直接写 element.style.width**，
   * 完全不进入 Svelte 响应式系统 → 每帧只有一次原子 DOM 属性赋值。
   *
   * ★ M10：配色改为 token 驱动。
   *   输出电平 = 品牌蓝（Ocean Blue），麦克风 = Active Mint 绿。
   *   这样界面上一定有品牌色，且语义清楚：蓝=主输出通路，绿=输入通路正常。
   */
  import { onTick } from "../lib/ticker";

  interface Props {
    /** 0.0–1.0 线性峰值 */
    value: number;
    height?: number;
    tone?: "output" | "mic";
    peakHoldMs?: number;
  }

  let { value = 0, height = 3, tone = "output", peakHoldMs = 800 }: Props = $props();

  // 普通变量（非 $state）：bind:this 赋值不触发重渲染
  //
  // 这两个 ref 只被 `onTick` 的 DOM-direct 路径使用，**故意**不做响应式：
  // 若改成 $state，每帧赋值会触发组件重渲染，正是本文件头警告的 104% 单核问题。
  // svelte-ignore non_reactive_update
  let barEl: HTMLDivElement | undefined;
  // svelte-ignore non_reactive_update
  let peakEl: HTMLDivElement | undefined;

  // 本地平滑值 —— 普通变量，**不是 $state**，不触发重渲染
  let shown = 0;
  let peak = 0;
  let peakAt = 0;

  onTick(() => {
    const target = value;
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
  });
</script>

<div
  class="meter-track"
  style="height:{height}px"
  role="meter"
  aria-label={tone === "mic" ? "麦克风电平" : "输出电平"}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.round(Math.max(0, Math.min(1, value)) * 100)}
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
    background: rgb(255 255 255 / 0.1);
  }

  .meter-fill {
    height: 100%;
    border-radius: var(--radius-pill);
    /* 品牌蓝 → 更亮的蓝，产生"电流"感 */
    background: linear-gradient(
      90deg,
      var(--color-accent) 0%,
      #40b0ff 100%
    );
  }

  /* 麦克风通路：绿色 = 输入正常（Active Mint 语义） */
  .meter-fill-mic {
    background: linear-gradient(
      90deg,
      var(--color-success) 0%,
      #5ac8fa 100%
    );
  }

  .meter-peak {
    position: absolute;
    top: 0;
    width: 1px;
    height: 100%;
    background: rgb(255 255 255 / 0.75);
  }
</style>
