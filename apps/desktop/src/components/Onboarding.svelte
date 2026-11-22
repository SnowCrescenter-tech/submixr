<script lang="ts">
  /**
   * 首次使用引导（简洁 2 步完成并永久持久化，彻底去除旧版强制全局同步设备的流程）。
   * - 第 1 步：阐明设计理念（托盘极简控音 + 每应用独立自由组合多设备 + 热插拔自动流转）与 3 款品牌图标风格预览
   * - 第 2 步：硬件就绪摘要与一键进入应用声音设置 / 完成
   */
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import type { PhysicalDevice, VirtualAudioStatus } from "../lib/api";
  import {
    subscribeBrandIcon,
    setBrandIconPreference,
    type BrandIconVariant,
  } from "../lib/theme";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import BrandMark from "./icons/BrandMark.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    onDone?: (openAppsAfter?: boolean) => void;
    onCancel?: () => void;
  }

  let { onDone, onCancel }: Props = $props();

  let step = $state<1 | 2>(1);
  let outputs = $state<PhysicalDevice[]>([]);
  let inputs = $state<PhysicalDevice[]>([]);
  let virtStatus = $state<VirtualAudioStatus | null>(null);
  let saving = $state(false);
  let brandIcon = $state<BrandIconVariant>("dark");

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

  onMount(() => {
    void api.onboardingBegin();
    Promise.all([
      api.listPhysicalOutputs().catch(() => []),
      api.listPhysicalInputs().catch(() => []),
      api.getVirtualAudioStatus().catch(() => null),
    ]).then(([outs, ins, virt]) => {
      outputs = outs;
      inputs = ins;
      virtStatus = virt;
    });
  });

  async function finish(openAppsAfter: boolean) {
    if (saving) return;
    saving = true;
    try {
      await api.onboardingFinish();
    } catch {
      /* 即使异常也退出引导，避免卡死主界面 */
    } finally {
      saving = false;
      onDone?.(openAppsAfter);
    }
  }

  async function handleSkip() {
    if (saving) return;
    saving = true;
    try {
      await api.skipOnboarding();
    } catch {
      /* ignore */
    } finally {
      saving = false;
      onCancel?.();
    }
  }
</script>

<div class="flex h-full flex-col px-4 py-3.5" data-testid="onboarding-panel">
  <!-- 顶部 2 步进度与永久关闭按钮 -->
  <div class="flex items-center justify-between gap-2">
    <div class="flex items-center gap-2">
      <div class="flex items-center gap-1">
        <span class="step-seg" class:step-seg-done={step > 1} class:step-seg-current={step === 1}></span>
        <span class="step-seg" class:step-seg-current={step === 2}></span>
      </div>
      <span class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
        第 {step} 步 / 共 2 步
      </span>
    </div>

    <button
      type="button"
      class="btn btn-ghost btn-icon"
      data-testid="onboarding-close"
      disabled={saving}
      onclick={handleSkip}
      title="跳过引导并记住选择"
      aria-label="跳过引导"
    >
      <UiIcon name="close" size={13} />
    </button>
  </div>

  <!-- 主体 -->
  <div class="mt-2.5 flex min-h-0 flex-1 flex-col">
    {#if step === 1}
      <div class="card flex flex-col items-center px-3.5 py-3 text-center">
        <BrandIcon variant={brandIcon} size={46} />
        <h1 class="mt-2 text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
          每个软件的声音，各自去往任意设备
        </h1>
        <p class="mt-1 text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-secondary)">
          Submixr 用极简托盘替换系统音量控制，并在后台为不同软件按需分发多台设备。
        </p>

        <!-- 三款品牌图标即时对比选择 -->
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
              <BrandMark variant={opt.id} size={15} />
              <span class="text-[length:var(--text-2xs)] font-medium">{opt.label}</span>
            </button>
          {/each}
        </div>
      </div>

      <div class="mt-2.5 flex flex-col gap-1.5">
        <div class="ob-item">
          <UiIcon name="sliders" size={14} class="mt-0.5 shrink-0 text-[var(--color-accent-text)]" />
          <div>
            <div class="ob-item-title">按应用自由组合多路输出</div>
            <div class="ob-item-desc">例如应用 1 输出至 A+B，应用 2 同时输出至 B+C，互不干扰。</div>
          </div>
        </div>
        <div class="ob-item">
          <UiIcon name="auto-heal" size={14} class="mt-0.5 shrink-0 text-[var(--color-success-text)]" />
          <div>
            <div class="ob-item-title">热插拔自动流转与默认回退</div>
            <div class="ob-item-desc">部分设备断开保持在线设备出声；全部断开自动回退系统默认，插回即复原。</div>
          </div>
        </div>
      </div>
    {:else}
      <div class="card flex flex-col gap-2.5 px-3.5 py-3">
        <div class="flex items-center gap-2.5">
          <div class="ob-ready-badge">
            <UiIcon name="check" size={17} />
          </div>
          <div>
            <h1 class="text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
              音频环境已准备就绪
            </h1>
            <p class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              此引导仅展示一次，可在「设置」中随时重新打开。
            </p>
          </div>
        </div>

        <div class="grid grid-cols-2 gap-2">
          <div class="rounded-lg px-2.5 py-2" style:background="var(--surface-inset)">
            <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">物理输出设备</div>
            <div class="tnum mt-0.5 text-[length:var(--text-base)] font-semibold" style:color="var(--text-primary)">
              {outputs.length} 台在线
            </div>
          </div>
          <div class="rounded-lg px-2.5 py-2" style:background="var(--surface-inset)">
            <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">物理麦克风</div>
            <div class="tnum mt-0.5 text-[length:var(--text-base)] font-semibold" style:color="var(--text-primary)">
              {inputs.length} 支可用
            </div>
          </div>
        </div>

        <div
          class="rounded-lg border px-2.5 py-2 text-[length:var(--text-2xs)] leading-relaxed {virtStatus?.available ? 'notice-ok notice-ok-text' : 'notice-warn notice-warn-text'}"
        >
          {#if virtStatus?.available}
            多设备矩阵通道已就绪（{virtStatus.cable_count} 条独立通道），打开「应用声音设置」即可勾选组合。
          {:else}
            {virtStatus?.message ?? "虚拟多路驱动未就绪；单设备切换与默认回退仍完整可用。"}
          {/if}
        </div>
      </div>
    {/if}
  </div>

  <!-- 底部动作 -->
  <div class="mt-2.5 flex items-center justify-between gap-2">
    {#if step === 1}
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        disabled={saving}
        onclick={handleSkip}
      >
        跳过
      </button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="onboarding-next"
        onclick={() => (step = 2)}
      >
        <span>下一步</span>
        <UiIcon name="chevron-right" size={13} />
      </button>
    {:else}
      <button
        type="button"
        class="btn btn-secondary"
        disabled={saving}
        onclick={() => finish(false)}
        data-testid="onboarding-finish-popover"
      >
        留在本面板
      </button>
      <button
        type="button"
        class="btn btn-primary"
        disabled={saving}
        onclick={() => finish(true)}
        data-testid="onboarding-finish-apps"
      >
        <UiIcon name="sliders" size={13} />
        <span>配置应用声音</span>
      </button>
    {/if}
  </div>
</div>

<style>
  .step-seg {
    display: inline-block;
    height: 3.5px;
    width: 18px;
    border-radius: var(--radius-pill);
    background: var(--step-seg-bg);
    transition: width var(--dur-normal) var(--ease-apple), background-color var(--dur-fast) var(--ease-apple);
  }
  .step-seg-done {
    background: var(--step-seg-done-bg);
  }
  .step-seg-current {
    width: 30px;
    background: var(--color-accent);
  }

  .ob-icon-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--surface-inset);
    color: var(--text-secondary);
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple);
  }
  .ob-icon-pill:hover {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }
  .ob-icon-pill-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
    color: var(--color-accent-text);
  }

  .ob-item {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-card);
  }
  .ob-item-title {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-primary);
    line-height: 1.3;
  }
  .ob-item-desc {
    margin-top: 2px;
    font-size: var(--text-2xs);
    color: var(--text-tertiary);
    line-height: 1.4;
  }

  .ob-ready-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    border-radius: var(--radius-pill);
    background: var(--color-success-soft);
    color: var(--color-success-text);
  }
</style>
