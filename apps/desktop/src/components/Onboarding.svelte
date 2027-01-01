<script lang="ts">
  /**
   * 首次使用引导（简洁 2 步完成并永久持久化，彻底去除旧版强制全局同步设备的流程）。
   * - 第 1 步：聚焦核心产品价值（应用音频分流示意图 + 多路输出与热插拔自动流转说明）
   * - 第 2 步：真实物理输出/麦克风硬件清单与多设备驱动就绪态（驱动缺失时安全引导至设置页执行修复）
   */
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import type { PhysicalDevice, VirtualAudioStatus } from "../lib/api";
  import { subscribeBrandIcon, type BrandIconVariant } from "../lib/theme";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import { splitDeviceName } from "../lib/utils/format";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    onDone?: (openAppsAfter?: boolean) => void;
    onCancel?: () => void;
    onLayoutChanged?: () => void;
  }

  let { onDone, onCancel, onLayoutChanged }: Props = $props();

  let step = $state<1 | 2>(1);
  let outputs = $state<PhysicalDevice[]>([]);
  let inputs = $state<PhysicalDevice[]>([]);
  let virtStatus = $state<VirtualAudioStatus | null>(null);
  let loadingEnv = $state(true);
  let saving = $state(false);
  let brandIcon = $state<BrandIconVariant>("dark");

  /** 默认设备置顶，便于新用户第一时间核对当前主力播放设备 */
  const sortedOutputs = $derived(
    [...outputs].sort((a, b) => Number(b.is_default) - Number(a.is_default)),
  );

  const sortedInputs = $derived(
    [...inputs].sort((a, b) => Number(b.is_default) - Number(a.is_default)),
  );
  const allInputNamesTitle = $derived(
    sortedInputs.map((d) => d.friendly_name).join("\n"),
  );

  /** 区分加载态与真实就绪态，消除首帧 virtStatus === null 造成的闪烁误报 */
  const driverReady = $derived(!loadingEnv && Boolean(virtStatus?.available));

  $effect(() => {
    const off = subscribeBrandIcon((resolved) => {
      brandIcon = resolved;
    });
    return off;
  });

  $effect(() => {
    void step;
    void loadingEnv;
    void outputs.length;
    onLayoutChanged?.();
  });

  onMount(() => {
    void api.onboardingBegin();
    Promise.all([
      api.listPhysicalOutputs().catch(() => []),
      api.listPhysicalInputs().catch(() => []),
      api.getVirtualAudioStatus().catch(() => null),
    ])
      .then(([outs, ins, virt]) => {
        outputs = outs;
        inputs = ins;
        virtStatus = virt;
      })
      .finally(() => {
        loadingEnv = false;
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

  /**
   * 虚拟驱动启用涉及 UAC 提权与 USB Root Hub 重启，严禁在 380px 托盘浮窗内直接触发；
   * 改为持久化完成引导后安全跳转至独立工作区设置页执行带风险说明的一键修复。
   */
  async function openSettingsForMultiDevice() {
    if (saving) return;
    saving = true;
    try {
      await api.onboardingFinish();
    } catch {
      /* 即使异常也退出引导并打开设置，避免阻塞用户 */
    } finally {
      saving = false;
      onDone?.(false);
      void api.openWorkspace("settings:engine");
    }
  }

  async function handleSkip() {
    if (saving) return;
    saving = true;
    try {
      await api.skipOnboarding();
    } catch {
      /* 跳过状态持久化失败时，仍允许用户离开引导。 */
    } finally {
      saving = false;
      onCancel?.();
    }
  }
</script>

<div class="ob-panel flex h-full min-h-0 flex-col gap-3 px-1 py-0.5" data-testid="onboarding-panel">
  <div class="flex h-[30px] shrink-0 items-center justify-between">
    <ol class="flex items-center gap-1.5" aria-label="新手引导第 {step} 步，共 2 步">
      {#each [1, 2] as n}
        <li aria-current={step === n ? "step" : undefined}>
          <span class="wiz-step-dot" class:wiz-step-done={step > n} class:wiz-step-now={step === n}></span>
        </li>
      {/each}
    </ol>
    <button type="button" class="btn btn-ghost btn-sm" disabled={saving}
      data-testid="onboarding-close" onclick={handleSkip} title="跳过引导并记住选择" aria-label="跳过引导">
      {#if step === 1}<UiIcon name="close" size={15} />{:else}跳过{/if}
    </button>
  </div>

  {#if step === 1}
    <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto">
      <section class="card flex flex-col gap-3 p-3.5">
        <div class="flex items-center gap-2.5">
          <BrandIcon variant={brandIcon} size={36} />
          <div>
            <h1 class="text-[length:var(--text-base)] font-semibold">每个应用的声音，各去其处</h1>
            <p>保留系统默认输出，单独分配应用声音。</p>
          </div>
        </div>
        <div class="ob-route" data-testid="onboarding-routing-diagram" role="img"
          aria-label="音乐播放到桌面音箱，也可同时播放到头戴耳机。语音通话单独使用耳机。">
          <div class="ob-node">
            <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" aria-hidden="true">
              <path d="M8 17V6l12-3v12M8 10l12-3" />
              <ellipse cx="5" cy="17.5" rx="3" ry="2.5" />
              <ellipse cx="17" cy="15.5" rx="3" ry="2.5" />
            </svg>
            音乐播放
          </div>
          <div class="ob-links">
            <svg viewBox="0 0 108 60" preserveAspectRatio="none" fill="none" stroke-width="1.6" aria-hidden="true">
              <path d="M1 3H104m-5-3 5 3-5 3" stroke="var(--color-accent-text)" />
              <path d="M1 3C51 3 54 57 105 57" stroke="var(--color-accent-text)" stroke-dasharray="3 4" />
              <path d="M1 57H104m-5-3 5 3-5 3" stroke="var(--color-success-text)" />
              <circle cx="2" cy="3" r="2.5" fill="var(--color-accent-text)" />
              <circle cx="2" cy="57" r="2.5" fill="var(--color-success-text)" />
            </svg>
            <span><UiIcon name="multi-split" size={18} /></span>
          </div>
          <div class="ob-node"><DeviceIcon kind="speaker" size={19} />桌面音箱</div>
          <div class="ob-node"><UiIcon name="mic-on" size={19} />语音通话</div>
          <div class="ob-node"><DeviceIcon kind="headphones" size={19} />头戴耳机</div>
        </div>
      </section>
      <section class="card px-3.5">
        <div class="ob-feature">
          <span><UiIcon name="multi-split" size={19} /></span>
          <div>
            <h2>一个应用，多个输出</h2>
            <p>同一应用可以在多台设备上分别调节音量。</p>
          </div>
        </div>
        <div class="ob-feature">
          <span><UiIcon name="auto-heal" size={19} /></span>
          <div>
            <h2>断开时回退，重连后恢复</h2>
            <p>耳机断开后回到默认输出，重连后恢复配置。</p>
          </div>
        </div>
      </section>
    </div>
  {:else}
    <div class="flex min-h-0 flex-1 flex-col gap-4">
      <div class="flex items-center gap-2.5">
        <BrandIcon variant={brandIcon} size={33} />
        <h1 class="text-[length:var(--text-md)] font-semibold">
          {loadingEnv ? "正在检测音频环境" : "检查你的音频设备"}
        </h1>
        {#if sortedOutputs.length > 3}
          <span class="ml-auto text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
            共 {sortedOutputs.length} 台输出
          </span>
        {/if}
      </div>
      <ul class="card min-h-0 overflow-y-auto px-3.5" class:many-outputs={sortedOutputs.length > 3} data-testid="onboarding-device-list" aria-busy={loadingEnv}>
        {#if loadingEnv}
          <li class="py-4">正在读取音箱、耳机与麦克风…</li>
        {:else}
          {#each sortedOutputs as dev (dev.endpoint_id)}
            {@render device(dev, false)}
          {:else}
            <li class="py-4">暂无可用输出设备，请连接音箱或耳机。</li>
          {/each}
          {#if sortedInputs.length}
            {@render device(sortedInputs[0], true)}
          {:else}
            <li class="py-4">未检测到可用麦克风</li>
          {/if}
        {/if}
      </ul>
      <div class="flex shrink-0 items-center gap-2.5" data-testid="onboarding-driver" role="status">
        <span class="flex w-[33px] justify-center"><UiIcon name="shield-check" size={18} /></span>
        <span class="flex-1">虚拟音频驱动</span>
        {#if loadingEnv}
          <span>检测中</span>
        {:else if driverReady}
          <span class="flex items-center gap-1.5" style:color="var(--color-success-text)">
            <span class="h-1.5 w-1.5 rounded-full bg-current"></span>已就绪
          </span>
        {:else}
          <button type="button" class="btn btn-secondary btn-sm" data-testid="onboarding-open-settings"
            title="多设备同播需要虚拟音频驱动，在设置中查看说明和启用方式"
            disabled={saving} onclick={() => void openSettingsForMultiDevice()}>
            前往设置启用 <UiIcon name="chevron-right" size={12} />
          </button>
        {/if}
      </div>
    </div>
  {/if}

  <footer class="flex shrink-0 items-center gap-2 border-t pt-3" style:border-color="var(--border-card)">
    {#if step === 1}
      <span class="mr-auto" style:color="var(--text-secondary)">第 1 / 2 步</span>
      <button type="button" class="btn btn-primary" data-testid="onboarding-next" onclick={() => (step = 2)}>
        下一步 <UiIcon name="chevron-right" size={14} />
      </button>
    {:else}
      <button type="button" class="btn btn-ghost mr-auto" disabled={saving}
        aria-label="返回上一步" onclick={() => (step = 1)}>上一步</button>
      <button type="button" class="btn btn-secondary" disabled={saving}
        data-testid="onboarding-finish-popover" onclick={() => finish(false)}>留在面板</button>
      <button type="button" class="btn btn-primary" disabled={saving}
        data-testid="onboarding-finish-apps" onclick={() => finish(true)}>打开多媒体控制</button>
    {/if}
  </footer>
</div>

{#snippet device(dev: PhysicalDevice, mic: boolean)}
  {@const name = splitDeviceName(dev.friendly_name)}
  <li class="flex min-h-16 items-center gap-2.5 py-2"
    title={mic ? allInputNamesTitle : dev.friendly_name}>
    <DeviceIcon kind={mic ? "microphone" : inferDeviceKind(dev.friendly_name)} size={18} />
    <div class="min-w-0 flex-1">
      <h2 class="truncate">{name.primary}</h2>
      <p class="truncate">
        {name.detail ?? (mic ? "录音设备" : "播放设备")}{mic && sortedInputs.length > 1 ? ` · 共 ${sortedInputs.length} 支` : ""}
      </p>
    </div>
    {#if dev.is_default}<span class="chip chip-accent">默认</span>{/if}
  </li>
{/snippet}

<style>
  .ob-panel {
    font-size: var(--text-sm);
    line-height: 1.45;
  }

  .ob-panel h2 {
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .ob-panel p {
    margin-top: 3px;
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .ob-feature {
    display: flex;
    align-items: center;
    gap: 10px;
    padding-block: 12px;
  }

  /* 输出较多时保留默认麦克风行，让用户无需滚动即可核对两种默认设备。 */
  .many-outputs {
    height: calc(4 * 4rem + 2px);
    margin-block: auto;
    scroll-padding-bottom: 4rem;
  }

  .many-outputs li:last-child {
    position: sticky;
    bottom: 0;
    background: var(--surface-card);
  }

  .ob-feature + .ob-feature,
  .ob-panel ul li + li {
    border-top: 1px solid var(--border-default);
  }

  .ob-feature > span,
  .ob-links > span {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--radius-sm);
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
  }

  .ob-route {
    display: grid;
    align-items: center;
    grid-template-columns: 98px 1fr 98px;
    grid-template-rows: 38px 38px;
    row-gap: 16px;
    padding: 14px 8px;
    background: var(--surface-window);
    border: 1px solid var(--border-card);
    border-radius: var(--radius-md);
  }

  .ob-node {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 100%;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-sm);
    background: var(--surface-card);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .ob-node :global(svg) {
    color: var(--color-accent-text);
  }

  .ob-node:nth-last-child(-n+2) :global(svg) {
    color: var(--color-success-text);
  }

  .ob-links {
    grid-area: 1 / 2 / 3 / 3;
    display: grid;
    place-items: center;
    min-width: 0;
  }

  .ob-links > svg,
  .ob-links > span {
    grid-area: 1 / 1;
  }

  .ob-links > svg {
    width: 100%;
    height: 60px;
  }

  .ob-links > span {
    width: 28px;
    height: 28px;
    border: 1px solid var(--border-default);
    background: var(--surface-card);
    border-radius: var(--radius-pill);
  }

  footer button {
    padding-inline: 10px;
  }
</style>
