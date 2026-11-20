<script lang="ts">
  /**
   * 首次配置引导（M3 核心验收：**≤ 60 秒完成第一个同播配置**）。
   *
   * 流程（主动问，而不是让用户找设置）：
   *   1. 检测到 ≥2 个输出设备
   *   2. 主动提示「要让两个都出声吗？」
   *   3. 勾选设备 → 一键启用
   *   4. 显示「已就绪」，并给出实测耗时
   *
   * 计时由 Rust 侧 `onboarding_begin/finish` 打点（`Instant` 单调时钟），
   * 前端只负责展示，**不在前端伪造数字**。
   *
   * ★ M10：Apple 设计语言改造
   *   - 进度点改为分段胶囊（当前段品牌色）+ 文字标签「第 N 步 / 共 4 步」
   *   - 主按钮走 .btn-primary（品牌蓝）
   *   - 复选框走 .cbx
   *   - 所有色值 token 化
   */
  import { api } from "../lib/api";
  import type { OutputDevice } from "../lib/api";

  interface Props {
    onDone?: (elapsedMs: number) => void;
  }

  let { onDone }: Props = $props();

  type Step = "ask" | "pick" | "enable" | "done";
  let step = $state<Step>("ask");
  let outputs = $state<OutputDevice[]>([]);
  let picked = $state<Set<number>>(new Set());
  let error = $state<string | null>(null);
  let elapsedMs = $state(0);
  let working = $state(false);

  const STEPS: Step[] = ["ask", "pick", "enable", "done"];

  // 进入即开始计时（与 Rust 侧 onboarding_begin 配对）
  $effect(() => {
    api.onboardingBegin();
    api
      .enumerateOutputs()
      .then((list) => {
        outputs = list;
        // 默认勾选前两个 —— 这正是"要让两个都出声吗"的默认答案
        picked = new Set(list.slice(0, 2).map((_, i) => i));
        if (list.length < 2) {
          error = `只检测到 ${list.length} 个输出设备。同播需要至少 2 个。`;
        }
      })
      .catch((e) => (error = String(e)));
  });

  async function next() {
    if (step === "ask") {
      step = "pick";
      await api.onboardingStep("pick");
    } else if (step === "pick") {
      step = "enable";
      await api.onboardingStep("enable");
      await enable();
    }
  }

  async function enable() {
    working = true;
    error = null;
    try {
      const labels = await api.enableMultiOut([...picked]);
      if (labels.length < 2) {
        error = "至少需要 2 个设备才能开启同播。";
        step = "pick";
        working = false;
        return;
      }
      elapsedMs = await api.onboardingFinish();
      step = "done";
      onDone?.(elapsedMs);
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }

  function toggle(i: number) {
    if (picked.has(i)) picked.delete(i);
    else picked.add(i);
    picked = new Set(picked);
  }

  const canProceed = $derived(
    step === "ask" ? outputs.length >= 2 : picked.size >= 2,
  );

  const within60 = $derived(elapsedMs <= 60_000);
  const stepIndex = $derived(STEPS.indexOf(step));
</script>

<div class="flex h-full flex-col px-4 py-3.5">
  <!-- 进度：分段胶囊 + 文字标签（比原来的小圆点更易读） -->
  <div class="flex items-center gap-2">
    <div class="flex items-center gap-1">
      {#each STEPS as s, i (s)}
        <span
          class="step-seg"
          class:step-seg-done={i < stepIndex}
          class:step-seg-current={i === stepIndex}
        ></span>
      {/each}
    </div>
    <span class="text-[var(--text-2xs)] tabular-nums" style:color="var(--text-tertiary)">
      第 {Math.min(stepIndex + 1, 4)} 步 / 共 4 步
    </span>
  </div>

  {#if step === "ask"}
    <h1 class="ob-title">要让两个都出声吗？</h1>
    <p class="ob-body">
      检测到 <span class="ob-emphasis">{outputs.length}</span> 个输出设备。
      开启同播后，同一个音源会同时送到多台设备。
    </p>
    {#if error}
      <p class="ob-error">{error}</p>
    {/if}
  {:else if step === "pick"}
    <h1 class="ob-title">勾选要出声的设备</h1>
    <ul class="mt-1.5 min-h-0 flex-1 space-y-0.5 overflow-y-auto">
      {#each outputs as d, i (d.endpoint_id)}
        <li>
          <label class="ob-device-row">
            <input
              type="checkbox"
              class="cbx"
              checked={picked.has(i)}
              onchange={() => toggle(i)}
            />
            <span class="min-w-0 flex-1 truncate ob-device-name" title={d.friendly_name}>
              {d.friendly_name}
            </span>
          </label>
        </li>
      {/each}
    </ul>
    {#if error}
      <p class="ob-error">{error}</p>
    {/if}
  {:else if step === "enable"}
    <h1 class="ob-title">正在启用…</h1>
    <p class="ob-body">为 {picked.size} 个分路建立路由</p>
  {:else}
    <h1 class="ob-title ob-title-success">已就绪</h1>
    <p class="ob-body">
      已为 {picked.size} 个设备开启同播。之后可随时在浮窗里单独调每个应用的音量。
    </p>
    <p class="ob-timing">
      首次配置耗时
      <span class="ob-timing-value" class:ob-timing-ok={within60} class:ob-timing-warn={!within60}>
        {(elapsedMs / 1000).toFixed(1)} 秒
      </span>
      <span style:color="var(--text-quaternary)">（目标 ≤ 60 秒）</span>
    </p>
  {/if}

  <!-- 底部按钮 -->
  <div class="mt-2.5 flex items-center gap-2">
    {#if step !== "done"}
      <button
        class="btn btn-primary w-full py-1.5 text-[var(--text-sm)]"
        disabled={!canProceed || working}
        onclick={next}
      >
        {#if working}启用中…{:else if step === "ask"}要，开始设置{:else}一键启用同播{/if}
      </button>
    {:else}
      <button
        class="btn btn-secondary w-full py-1.5 text-[var(--text-sm)]"
        onclick={() => api.hidePopover()}
      >
        开始使用
      </button>
    {/if}
  </div>
</div>

<style>
  /* 进度分段：每个 14×4 圆角胶囊，已完成/当前用品牌色 */
  .step-seg {
    display: block;
    width: 14px;
    height: 4px;
    border-radius: var(--radius-pill);
    background: rgb(255 255 255 / 0.14);
    transition: background-color var(--dur-normal) var(--ease-apple);
  }
  .step-seg-done {
    background: rgb(0 122 255 / 0.45);
  }
  .step-seg-current {
    background: var(--color-accent);
    /* 当前段略长，视线自然落在"现在在哪" */
    width: 20px;
    transition: background-color var(--dur-normal) var(--ease-apple),
      width var(--dur-normal) var(--ease-apple);
  }

  .ob-title {
    margin-top: 10px;
    font-size: var(--text-md);
    font-weight: 620;
    line-height: 1.3;
    letter-spacing: var(--tracking-tight);
    color: var(--text-primary);
  }

  .ob-title-success {
    color: var(--color-success);
  }

  .ob-body {
    margin-top: 6px;
    font-size: var(--text-xs);
    line-height: 1.55;
    color: var(--text-secondary);
  }

  .ob-emphasis {
    font-weight: 620;
    color: var(--color-accent-hover);
  }

  .ob-error {
    margin-top: 6px;
    padding: 5px 8px;
    border: 1px solid rgb(255 159 10 / 0.3);
    border-radius: var(--radius-sm);
    background: var(--color-warning-soft);
    font-size: var(--text-2xs);
    color: var(--color-warning);
  }

  .ob-timing {
    margin-top: 8px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    color: var(--text-secondary);
  }

  .ob-timing-value {
    font-weight: 620;
  }
  .ob-timing-ok {
    color: var(--color-success);
  }
  .ob-timing-warn {
    color: var(--color-warning);
  }

  .ob-device-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 8px;
    border-radius: var(--radius-sm);
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple);
  }
  .ob-device-row:hover {
    background: var(--surface-inset);
  }

  .ob-device-name {
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }
</style>
