<script lang="ts">
  /**
   * 首次配置引导（<= 60 秒完成同播设置）。
   * 计时由 Rust 侧单调时钟完成（onboarding_begin / onboarding_finish），前端只负责展示。
   */
  import { api } from "../lib/api";
  import type { OutputDevice } from "../lib/api";
  import {
    subscribeBrandIcon,
    setBrandIconPreference,
    type BrandIconVariant,
  } from "../lib/theme";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import BrandMark from "./icons/BrandMark.svelte";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    onDone?: (elapsedMs: number) => void;
    onCancel?: () => void;
  }

  let { onDone, onCancel }: Props = $props();

  type Step = "ask" | "pick" | "enable" | "done";
  let step = $state<Step>("ask");
  let outputs = $state<OutputDevice[]>([]);
  let picked = $state<Set<number>>(new Set());
  let error = $state<string | null>(null);
  let elapsedMs = $state(0);
  let working = $state(false);
  let brandIcon = $state<BrandIconVariant>("dark");

  const STEPS: Step[] = ["ask", "pick", "enable", "done"];
  const ICON_VARIANTS: Array<{ id: BrandIconVariant; label: string }> = [
    { id: "default", label: "海洋蓝" },
    { id: "dark", label: "黑曜石" },
    { id: "light", label: "陶瓷白" },
  ];

  $effect(() => {
    const off = subscribeBrandIcon((resolved) => {
      brandIcon = resolved;
    });
    return off;
  });

  // 进入引导即开始单调时钟打点并枚举输出设备
  $effect(() => {
    void api.onboardingBegin();
    api
      .enumerateOutputs()
      .then((list) => {
        outputs = list;
        picked = new Set(list.slice(0, 2).map((_, i) => i));
        if (list.length < 2) {
          error = `当前只检测到 ${list.length} 个输出设备。开启多设备同播需要至少 2 个设备。`;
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
        error = "至少需要选择 2 个输出设备才能开启同播。";
        step = "pick";
        working = false;
        return;
      }
      elapsedMs = await api.onboardingFinish();
      step = "done";
      onDone?.(elapsedMs);
    } catch (e) {
      error = String(e);
      step = "pick";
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

<div class="onboarding-root flex h-full flex-col px-4 py-3.5" data-testid="onboarding-panel">
  <!-- 顶部进度分段与关闭按钮 -->
  <div class="flex items-center justify-between gap-2">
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
      <span class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
        第 {Math.min(stepIndex + 1, 4)} 步 / 共 4 步
      </span>
    </div>

    {#if onCancel && step !== "done"}
      <button
        type="button"
        class="btn btn-ghost btn-icon"
        data-testid="onboarding-close"
        onclick={onCancel}
        title="暂不设置，返回主界面"
        aria-label="返回主界面"
      >
        <UiIcon name="close" size={13} />
      </button>
    {/if}
  </div>

  <!-- 主内容区 -->
  <div class="mt-3 flex min-h-0 flex-1 flex-col">
    {#if step === "ask"}
      <div class="ob-hero card flex flex-col items-center px-4 py-3.5 text-center">
        <div class="ob-icon-wrap">
          <BrandIcon variant={brandIcon} size={52} />
        </div>
        <h1 class="ob-title mt-2.5">要让多台设备同时出声吗？</h1>
        <p class="ob-body mt-1">
          已检测到 <span class="ob-emphasis tnum">{outputs.length}</span> 个输出设备。
          开启同播后，同一路声音会实时分流到多副耳机或音箱。
        </p>

        <!-- 三款品牌图标风格同屏即时预览与联动切换 -->
        <div
          class="mt-2.5 flex items-center justify-center gap-1.5"
          data-testid="onboarding-icon-variants"
        >
          {#each ICON_VARIANTS as opt (opt.id)}
            <button
              type="button"
              class="ob-icon-pill"
              class:ob-icon-pill-active={brandIcon === opt.id}
              data-testid="onboarding-icon-opt-{opt.id}"
              onclick={() => setBrandIconPreference(opt.id)}
            >
              <BrandMark variant={opt.id} size={16} />
              <span class="text-[length:var(--text-2xs)] font-medium">{opt.label}</span>
            </button>
          {/each}
        </div>
      </div>

      <div class="ob-feature-grid mt-2.5 grid grid-cols-2 gap-2">
        <div class="ob-feature-item">
          <UiIcon name="multi-split" size={15} class="text-[var(--color-accent-hover)]" />
          <div>
            <div class="ob-feature-title">多设备独立比例</div>
            <div class="ob-feature-desc">分路增益与延迟微调</div>
          </div>
        </div>
        <div class="ob-feature-item">
          <UiIcon name="auto-heal" size={15} class="text-[var(--color-success-text)]" />
          <div>
            <div class="ob-feature-title">热插拔自动流转</div>
            <div class="ob-feature-desc">蓝牙断开重连无缝恢复</div>
          </div>
        </div>
      </div>

      {#if error}
        <p class="ob-error mt-2">{error}</p>
      {/if}
    {:else if step === "pick"}
      <h1 class="ob-title">勾选需要同步出声的设备</h1>
      <p class="ob-subtitle">建议选择 2 个或以上物理音频设备</p>

      <ul class="mt-2 min-h-0 flex-1 space-y-1 overflow-y-auto pr-0.5">
        {#each outputs as d, i (d.endpoint_id)}
          <li>
            <label class="ob-device-row" class:ob-device-picked={picked.has(i)}>
              <input
                type="checkbox"
                class="cbx"
                checked={picked.has(i)}
                onchange={() => toggle(i)}
              />
              <DeviceIcon
                kind={inferDeviceKind(d.friendly_name)}
                size={15}
                class="text-[var(--text-tertiary)]"
              />
              <div class="min-w-0 flex-1">
                <div class="truncate ob-device-name" title={d.friendly_name}>
                  {d.friendly_name}
                </div>
                <div class="truncate text-[length:var(--text-2xs)] tnum" style:color="var(--text-quaternary)">
                  {d.format}
                </div>
              </div>
            </label>
          </li>
        {/each}
      </ul>

      {#if error}
        <p class="ob-error mt-2">{error}</p>
      {/if}
    {:else if step === "enable"}
      <div class="card flex flex-1 flex-col items-center justify-center p-5 text-center">
        <BrandIcon variant={brandIcon} size={48} />
        <h1 class="ob-title mt-3">正在建立同步分路</h1>
        <p class="ob-body mt-1">正在为 {picked.size} 台设备初始化低延迟音频通路</p>
      </div>
    {:else}
      <div class="card flex flex-1 flex-col items-center justify-center px-4 py-5 text-center">
        <div class="ob-done-badge">
          <UiIcon name="check" size={20} />
        </div>
        <h1 class="ob-title ob-title-success mt-2.5">同播分路已就绪</h1>
        <p class="ob-body mt-1.5">
          已将 {picked.size} 台设备接入同播。可在主浮窗随时调节单应用音量与独立分路增益。
        </p>
        <div class="ob-timing mt-3 w-full">
          <span>配置耗时</span>
          <span class="ob-timing-value tnum" class:ob-timing-ok={within60} class:ob-timing-warn={!within60}>
            {(elapsedMs / 1000).toFixed(1)} 秒
          </span>
          <span style:color="var(--text-quaternary)">（目标 60 秒内）</span>
        </div>
      </div>
    {/if}
  </div>

  <!-- 底部主动作区 -->
  <div class="mt-3 flex items-center gap-2">
    {#if step !== "done"}
      {#if step === "pick"}
        <button
          type="button"
          class="btn btn-secondary py-1.5 px-3 text-[length:var(--text-xs)]"
          disabled={working}
          onclick={() => (step = "ask")}
        >
          上一步
        </button>
      {/if}
      <button
        type="button"
        class="btn btn-primary min-w-0 flex-1 py-1.5 text-[length:var(--text-sm)]"
        disabled={!canProceed || working}
        onclick={next}
      >
        {#if working}
          正在启用…
        {:else if step === "ask"}
          开始设置（{outputs.length} 台设备）
        {:else}
          一键启用同播（已选 {picked.size} 台）
        {/if}
      </button>
    {:else}
      <button
        type="button"
        class="btn btn-primary w-full py-1.5 text-[length:var(--text-sm)]"
        onclick={() => {
          if (onCancel) onCancel();
          else void api.hidePopover();
        }}
      >
        开始使用 Submixr
      </button>
    {/if}
  </div>
</div>

<style>
  .step-seg {
    display: block;
    width: 14px;
    height: 4px;
    border-radius: var(--radius-pill);
    background: var(--step-seg-bg);
    transition: background-color var(--dur-normal) var(--ease-apple);
  }
  .step-seg-done {
    background: var(--step-seg-done-bg);
  }
  .step-seg-current {
    width: 22px;
    background: var(--color-accent);
    transition:
      background-color var(--dur-normal) var(--ease-apple),
      width var(--dur-normal) var(--ease-apple);
  }

  .ob-hero {
    box-shadow: var(--shadow-card);
  }

  .ob-icon-wrap {
    filter: drop-shadow(0 8px 16px var(--color-accent-soft));
  }

  .ob-icon-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--surface-inset);
    color: var(--text-tertiary);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple);
  }
  .ob-icon-pill:hover {
    background: var(--surface-card-hover);
    color: var(--text-primary);
  }
  .ob-icon-pill-active {
    border-color: var(--color-accent);
    background: var(--color-accent-softer);
    color: var(--text-primary);
  }

  .ob-title {
    font-size: var(--text-md);
    font-weight: 650;
    line-height: var(--leading-tight);
    letter-spacing: var(--tracking-tight);
    color: var(--text-primary);
  }

  .ob-subtitle {
    margin-top: 2px;
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .ob-title-success {
    color: var(--color-success-text);
  }

  .ob-body {
    font-size: var(--text-xs);
    line-height: var(--leading-normal);
    color: var(--text-secondary);
    max-width: 34ch;
  }

  .ob-emphasis {
    font-weight: 650;
    color: var(--color-accent-hover);
  }

  .ob-feature-grid {
    margin-top: 10px;
  }

  .ob-feature-item {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-card);
  }

  .ob-feature-title {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-primary);
    line-height: 1.3;
  }

  .ob-feature-desc {
    margin-top: 2px;
    font-size: var(--text-2xs);
    color: var(--text-tertiary);
    line-height: 1.35;
  }

  .ob-error {
    padding: 6px 8px;
    border: 1px solid var(--border-warn);
    border-radius: var(--radius-sm);
    background: var(--color-warning-soft);
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--color-warning-text);
  }

  .ob-done-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    border-radius: var(--radius-pill);
    background: var(--color-success-soft);
    color: var(--color-success-text);
  }

  .ob-timing {
    padding: 6px 10px;
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .ob-timing-value {
    font-weight: 650;
    margin: 0 3px;
  }
  .ob-timing-ok {
    color: var(--color-success-text);
  }
  .ob-timing-warn {
    color: var(--color-warning-text);
  }

  .ob-device-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 9px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: var(--surface-card);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .ob-device-row:hover {
    background: var(--surface-card-hover);
    border-color: var(--border-subtle);
  }
  .ob-device-picked {
    border-color: var(--border-default);
  }

  .ob-device-name {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--text-primary);
  }
</style>
