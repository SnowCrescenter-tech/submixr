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
  import { shortDeviceName } from "../lib/utils/format";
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
  /** 4 台以内完整展示，超出时保留前 3 台并折叠其余数量，兼顾信息量与 380px 浮窗高度 */
  const visibleOutputs = $derived(
    sortedOutputs.length <= 4 ? sortedOutputs : sortedOutputs.slice(0, 3),
  );
  const hiddenOutputCount = $derived(Math.max(0, sortedOutputs.length - visibleOutputs.length));

  const sortedInputs = $derived(
    [...inputs].sort((a, b) => Number(b.is_default) - Number(a.is_default)),
  );
  const primaryInputName = $derived(
    sortedInputs.length > 0 ? shortDeviceName(sortedInputs[0].friendly_name) : "",
  );
  const allInputNamesTitle = $derived(
    sortedInputs.map((d) => d.friendly_name).join("\n"),
  );

  /** 区分加载态与真实就绪态，消除首帧 virtStatus === null 造成的闪烁误报 */
  const driverReady = $derived(!loadingEnv && Boolean(virtStatus?.available));
  const driverNeedsSetup = $derived(!loadingEnv && !virtStatus?.available);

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
      /* ignore */
    } finally {
      saving = false;
      onCancel?.();
    }
  }
</script>

<div class="flex h-full flex-col px-1 py-1" data-testid="onboarding-panel">
  <!-- 顶部 2 步横杠步骤条、返回键与关闭跳过按钮 -->
  <div class="flex shrink-0 items-center justify-between gap-2">
    <div class="flex items-center gap-2">
      {#if step === 2}
        <button
          type="button"
          class="btn btn-ghost btn-xs px-1.5"
          disabled={saving}
          onclick={() => (step = 1)}
          aria-label="返回上一步"
        >
          <UiIcon name="arrow-left" size={12} />
          <span>上一步</span>
        </button>
      {/if}
      <ol
        class="m-0 flex list-none items-center gap-1.5 p-0"
        aria-label="新手引导步骤：第 {step} 步，共 2 步"
      >
        <li aria-current={step === 1 ? "step" : undefined}>
          <span
            class="wiz-step-dot"
            class:wiz-step-done={step > 1}
            class:wiz-step-now={step === 1}
          ></span>
        </li>
        <li aria-current={step === 2 ? "step" : undefined}>
          <span class="wiz-step-dot" class:wiz-step-now={step === 2}></span>
        </li>
      </ol>
    </div>

    <button
      type="button"
      class="btn btn-ghost btn-icon h-6 w-6"
      data-testid="onboarding-close"
      disabled={saving}
      onclick={handleSkip}
      title="跳过引导并记住选择"
      aria-label="跳过引导"
    >
      <UiIcon name="close" size={13} />
    </button>
  </div>

  <!-- 主体：内置弹性滚动容器，高 DPI 或多设备下确保底栏永不被硬裁切 -->
  <div class="ob-scroll min-h-0 flex-1 overflow-y-auto py-2">
    <div class="my-auto flex flex-col gap-2.5">
    {#if step === 1}
      <!-- 核心价值主卡：严格同心圆角 外 20px = 内 8px + 内边距 12px -->
      <div class="card ob-card flex flex-col gap-2.5">
        <div class="flex items-center gap-2.5 px-0.5 pt-0.5">
          <div class="ob-brand-float">
            <BrandIcon variant={brandIcon} size={36} />
          </div>
          <div class="min-w-0">
            <h1
              class="text-[length:var(--text-base)] leading-snug font-semibold tracking-tight"
              style:color="var(--text-primary)"
            >
              每个应用的音频，自由去往任意设备
            </h1>
            <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              无需切换系统默认设备，独立分流并精准控音
            </p>
          </div>
        </div>

        <!-- 极简“应用分流到不同设备”内联矢量示意图（高 116px，双主题 CSS 变量自适应） -->
        <div class="ob-inset-panel ob-diagram-stage" data-testid="onboarding-routing-diagram">
          <svg
            viewBox="0 0 320 116"
            class="block h-[116px] w-full"
            fill="none"
            role="img"
            aria-label="应用音频分流示意图：音乐输出至桌面音箱，通话与游戏输出至头戴耳机"
          >
            <!-- 路由连接曲线：主通路（实线）+ 跨设备多路分流示意（轻虚线） -->
            <path
              d="M 108 32 C 142 32, 174 32, 208 32"
              stroke="var(--color-accent)"
              stroke-width="2"
              stroke-linecap="round"
            />
            <path
              d="M 108 32 C 146 32, 170 84, 208 84"
              stroke="var(--color-accent)"
              stroke-opacity="0.38"
              stroke-width="1.35"
              stroke-dasharray="3.5 3.5"
              stroke-linecap="round"
            />
            <path
              d="M 108 84 C 142 84, 174 84, 208 84"
              stroke="var(--color-success)"
              stroke-width="2"
              stroke-linecap="round"
            />

            <!-- 路由末端方向箭头 -->
            <polyline
              points="204,28.5 208.5,32 204,35.5"
              stroke="var(--color-accent)"
              stroke-width="1.8"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
            <polyline
              points="204,80.5 208.5,84 204,87.5"
              stroke="var(--color-success)"
              stroke-width="1.8"
              stroke-linecap="round"
              stroke-linejoin="round"
            />

            <!-- 中央 Submixr 谐波分流中枢微标 -->
            <circle
              cx="160"
              cy="58"
              r="13.5"
              fill="var(--surface-card)"
              stroke="var(--border-default)"
              stroke-width="1"
            />
            <path
              d="M 152.5 58 C 156.5 58, 157.8 53.2, 164.5 53.2"
              stroke="var(--color-accent)"
              stroke-width="2.1"
              stroke-linecap="round"
            />
            <path
              d="M 152.5 58 C 156.5 58, 157.8 62.8, 164.5 62.8"
              stroke="var(--color-success)"
              stroke-width="2.1"
              stroke-linecap="round"
            />
            <circle cx="165.5" cy="58" r="1.6" fill="var(--color-accent-text)" />

            <!-- 左侧应用节点 1：音乐 -->
            <rect
              x="10"
              y="14"
              width="98"
              height="36"
              rx="8"
              fill="var(--surface-card)"
              stroke="var(--border-default)"
              stroke-width="1"
            />
            <circle cx="27" cy="32" r="9.5" fill="var(--color-accent-soft)" />
            <path
              d="M 25.5 35.5 V 28.2 L 30.8 27 V 34"
              stroke="var(--color-accent-text)"
              stroke-width="1.5"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
            <circle cx="24" cy="35.5" r="1.6" fill="var(--color-accent-text)" />
            <circle cx="29.3" cy="34" r="1.6" fill="var(--color-accent-text)" />
            <text
              x="42"
              y="35.8"
              fill="var(--text-primary)"
              font-size="11"
              font-weight="600"
              font-family="var(--font-sans)"
            >
              音乐播放
            </text>
            <circle cx="108" cy="32" r="2.6" fill="var(--color-accent)" />

            <!-- 左侧应用节点 2：通话 / 游戏 -->
            <rect
              x="10"
              y="66"
              width="98"
              height="36"
              rx="8"
              fill="var(--surface-card)"
              stroke="var(--border-default)"
              stroke-width="1"
            />
            <circle cx="27" cy="84" r="9.5" fill="var(--color-success-soft)" />
            <rect
              x="25.2"
              y="78.8"
              width="3.6"
              height="6.4"
              rx="1.8"
              stroke="var(--color-success-text)"
              stroke-width="1.4"
            />
            <path
              d="M 22.8 84 A 4.2 4.2 0 0 0 31.2 84 M 27 88.2 V 90.2"
              stroke="var(--color-success-text)"
              stroke-width="1.4"
              stroke-linecap="round"
            />
            <text
              x="42"
              y="87.8"
              fill="var(--text-primary)"
              font-size="11"
              font-weight="600"
              font-family="var(--font-sans)"
            >
              通话 / 游戏
            </text>
            <circle cx="108" cy="84" r="2.6" fill="var(--color-success)" />

            <!-- 右侧设备节点 1：桌面音箱 -->
            <rect
              x="212"
              y="14"
              width="98"
              height="36"
              rx="8"
              fill="var(--surface-card)"
              stroke="var(--border-default)"
              stroke-width="1"
            />
            <circle cx="212" cy="32" r="2.6" fill="var(--color-accent)" />
            <circle cx="229" cy="32" r="9.5" fill="var(--color-accent-soft)" />
            <rect
              x="224.8"
              y="26.2"
              width="8.4"
              height="11.6"
              rx="1.8"
              stroke="var(--color-accent-text)"
              stroke-width="1.4"
            />
            <circle cx="229" cy="29.3" r="0.9" fill="var(--color-accent-text)" />
            <circle
              cx="229"
              cy="33.8"
              r="2.1"
              stroke="var(--color-accent-text)"
              stroke-width="1.3"
            />
            <text
              x="244"
              y="35.8"
              fill="var(--text-primary)"
              font-size="11"
              font-weight="600"
              font-family="var(--font-sans)"
            >
              桌面音箱
            </text>

            <!-- 右侧设备节点 2：头戴耳机 -->
            <rect
              x="212"
              y="66"
              width="98"
              height="36"
              rx="8"
              fill="var(--surface-card)"
              stroke="var(--border-default)"
              stroke-width="1"
            />
            <circle cx="212" cy="84" r="2.6" fill="var(--color-success)" />
            <circle cx="229" cy="84" r="9.5" fill="var(--color-success-soft)" />
            <path
              d="M 224 85.8 V 83.2 A 5 5 0 0 1 234 83.2 V 85.8"
              stroke="var(--color-success-text)"
              stroke-width="1.45"
              stroke-linecap="round"
            />
            <rect
              x="223.2"
              y="84.5"
              width="2.4"
              height="4.2"
              rx="1"
              fill="var(--color-success-text)"
            />
            <rect
              x="232.4"
              y="84.5"
              width="2.4"
              height="4.2"
              rx="1"
              fill="var(--color-success-text)"
            />
            <text
              x="244"
              y="87.8"
              fill="var(--text-primary)"
              font-size="11"
              font-weight="600"
              font-family="var(--font-sans)"
            >
              头戴耳机
            </text>
          </svg>
        </div>
      </div>

      <!-- 核心能力摘要卡：同心圆角 外 18px = 内 8px + 内边距 10px -->
      <div class="card ob-feature-card overflow-hidden">
        <div class="ob-item">
          <div class="ob-item-icon">
            <UiIcon name="multi-split" size={15} />
          </div>
          <div class="min-w-0">
            <div class="ob-item-title">按应用自由组合多路输出</div>
            <div class="ob-item-desc">不同应用独立输出到各自勾选的设备并分别调音。</div>
          </div>
        </div>
        <div class="mx-3 h-px" style:background="var(--border-subtle)"></div>
        <div class="ob-item">
          <div class="ob-item-icon">
            <UiIcon name="auto-heal" size={15} />
          </div>
          <div class="min-w-0">
            <div class="ob-item-title">热插拔自动流转与默认回退</div>
            <div class="ob-item-desc">拔掉耳机无缝切换不中断，重新连接自动恢复配置</div>
          </div>
        </div>
      </div>
    {:else}
      <!-- Step 2 主卡：严格同心圆角 外 20px = 内 8px + 内边距 12px，无任何脏内阴影 -->
      <div class="card ob-card flex flex-col gap-2.5">
        <!-- 顶部真实状态标题（区分加载态 / 完整就绪态 / 基础就绪态） -->
        <div class="flex items-center gap-2.5 px-0.5">
          {#if loadingEnv}
            <div class="ob-status-badge ob-status-badge-info">
              <UiIcon name="sliders" size={16} />
            </div>
            <div class="min-w-0">
              <h1
                class="text-[length:var(--text-base)] font-semibold tracking-tight"
                style:color="var(--text-primary)"
              >
                正在检测音频环境
              </h1>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                正在读取当前在线的输出与麦克风设备
              </p>
            </div>
          {:else if driverReady}
            <div class="ob-status-badge ob-status-badge-ok">
              <UiIcon name="check" size={17} />
            </div>
            <div class="min-w-0">
              <h1
                class="text-[length:var(--text-base)] font-semibold tracking-tight"
                style:color="var(--text-primary)"
              >
                音频环境已准备就绪
              </h1>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                独立控音与多设备同步输出均已启用
              </p>
            </div>
          {:else}
            <div class="ob-status-badge ob-status-badge-info">
              <UiIcon name="shield-check" size={16} />
            </div>
            <div class="min-w-0">
              <h1
                class="text-[length:var(--text-base)] font-semibold tracking-tight"
                style:color="var(--text-primary)"
              >
                基础音频控制已就绪
              </h1>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                单应用调音与设备快速切换可直接使用
              </p>
            </div>
          {/if}
        </div>

        <!-- 真实物理输出设备名称清单（无内阴影纯平色块 + 1px 细边框） -->
        <div class="ob-inset-panel flex flex-col gap-1.5 px-2.5 py-2" data-testid="onboarding-device-list">
          <div class="flex items-center justify-between gap-2">
            <span
              class="inline-flex items-center gap-1.5 text-[length:var(--text-2xs)] font-medium"
              style:color="var(--text-tertiary)"
            >
              <UiIcon name="speaker-wave" size={12} />
              <span>物理输出设备</span>
            </span>
            <span
              class="tnum text-[length:var(--text-2xs)] font-medium"
              style:color="var(--text-quaternary)"
            >
              {#if loadingEnv}
                检测中
              {:else}
                {outputs.length} 台在线
              {/if}
            </span>
          </div>

          {#if loadingEnv}
            <div class="py-1 text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
              正在读取已连接的音箱与耳机…
            </div>
          {:else if visibleOutputs.length === 0}
            <div class="py-1 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              暂未检测到可用输出设备，插入音箱或耳机后将自动识别。
            </div>
          {:else}
            <ul class="m-0 flex list-none flex-col gap-1 p-0">
              {#each visibleOutputs as dev (dev.endpoint_id)}
                <li class="flex min-w-0 items-center justify-between gap-2 py-0.5">
                  <div class="flex min-w-0 items-center gap-2">
                    <span
                      class="h-1.5 w-1.5 shrink-0 rounded-full"
                      style:background={dev.is_default ? "var(--color-accent)" : "var(--color-success)"}
                    ></span>
                    <span
                      class="truncate text-[length:var(--text-xs)] font-medium"
                      style:color="var(--text-primary)"
                      title={dev.friendly_name}
                    >
                      {shortDeviceName(dev.friendly_name)}
                    </span>
                  </div>
                  {#if dev.is_default}
                    <span class="ob-default-tag shrink-0">默认</span>
                  {/if}
                </li>
              {/each}
            </ul>
            {#if hiddenOutputCount > 0}
              <div
                class="tnum border-t pt-1 text-[length:var(--text-2xs)]"
                style:border-color="var(--border-subtle)"
                style:color="var(--text-quaternary)"
              >
                另有 {hiddenOutputCount} 台在线输出设备
              </div>
            {/if}
          {/if}
        </div>

        <!-- 物理麦克风摘要块（同心圆角 8px + 纯平无内阴影） -->
        <div class="ob-inset-panel flex items-center justify-between gap-2 px-2.5 py-2">
          <span
            class="inline-flex shrink-0 items-center gap-1.5 text-[length:var(--text-2xs)] font-medium"
            style:color="var(--text-tertiary)"
          >
            <UiIcon name="mic-on" size={12} />
            <span>物理麦克风</span>
          </span>
          {#if loadingEnv}
            <span class="text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
              检测中
            </span>
          {:else if sortedInputs.length === 0}
            <span class="text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
              未检测到可用麦克风
            </span>
          {:else}
            <span
              class="tnum min-w-0 truncate text-right text-[length:var(--text-xs)] font-medium"
              style:color="var(--text-primary)"
              title={allInputNamesTitle}
            >
              {#if sortedInputs.length === 1}
                {primaryInputName}
              {:else}
                {primaryInputName} 等 {sortedInputs.length} 支
              {/if}
            </span>
          {/if}
        </div>

        <!-- 多设备驱动状态卡：严禁暗黄警告与 Toggle 开关，未就绪时用柔和信息卡引导进入设置页 -->
        {#if loadingEnv}
          <div class="ob-driver-panel ob-driver-panel-neutral">
            <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              正在核对多设备虚拟驱动状态…
            </span>
          </div>
        {:else if driverReady}
          <div class="ob-driver-panel ob-driver-panel-ok">
            <UiIcon name="multi-split" size={14} class="mt-0.5 shrink-0" />
            <span class="text-[length:var(--text-2xs)] leading-relaxed">
              多设备输出已就绪，进入「多媒体控制」即可为单个应用勾选多台输出设备。
            </span>
          </div>
        {:else if driverNeedsSetup}
          <div class="ob-driver-panel ob-driver-panel-info">
            <div class="flex items-start gap-2">
              <UiIcon name="info" size={14} class="mt-0.5 shrink-0" />
              <span class="text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-secondary)">
                如需为单个应用同时输出到多台设备，可在独立设置页查看说明并启用虚拟驱动。
              </span>
            </div>
            <button
              type="button"
              class="btn btn-secondary btn-sm w-full justify-center gap-1.5"
              data-testid="onboarding-open-settings"
              disabled={saving}
              onclick={() => void openSettingsForMultiDevice()}
            >
              <UiIcon name="settings" size={12} />
              <span>前往设置启用多设备</span>
              <UiIcon name="chevron-right" size={12} />
            </button>
          </div>
        {/if}
      </div>

      <!-- 极轻辅助注脚：从副标题 C 位移出，不干扰主状态信息 -->
      <p
        class="m-0 px-1 text-center text-[length:var(--text-2xs)]"
        style:color="var(--text-quaternary)"
      >
        此引导仅展示一次，可在「设置」中随时重新打开
      </p>
    {/if}
    </div>
  </div>

  <!-- 底部动作：次要按钮降权为无框纯文字 .btn-ghost，重心完全让给右下角主按钮 -->
  <div
    class="flex shrink-0 items-center justify-between gap-2 border-t pt-2.5"
    style:border-color="var(--border-subtle)"
  >
    {#if step === 1}
      <span class="text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
        第 1 / 2 步
      </span>
      <button
        type="button"
        class="btn btn-primary gap-1"
        data-testid="onboarding-next"
        onclick={() => (step = 2)}
      >
        <span>下一步</span>
        <UiIcon name="chevron-right" size={12} />
      </button>
    {:else}
      <button
        type="button"
        class="btn btn-ghost"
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
        <span>打开多媒体控制</span>
      </button>
    {/if}
  </div>
</div>

<style>
  .ob-scroll {
    display: flex;
    flex-direction: column;
  }

  /* 引导页主卡：统一使用全站标准卡片圆角，不大于无边框外窗圆角 */
  .ob-card {
    padding: 12px;
    border-radius: var(--radius-card);
  }

  /* 特性列表卡：与主卡保持一致圆角尺度 */
  .ob-feature-card {
    border-radius: var(--radius-card);
  }

  /* 品牌图标无套娃细框，仅用干净柔和投影托起 */
  .ob-brand-float {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    filter: drop-shadow(0 5px 12px rgb(0 0 0 / 0.24));
  }
  :global(:root[data-theme="light"]) .ob-brand-float {
    filter: drop-shadow(0 4px 10px rgb(15 23 42 / 0.14));
  }

  /* 无内阴影纯平次级块（浅色自动取 --surface-inset #f4f6fa + 1px 细边，深色取纯平色块） */
  .ob-inset-panel {
    border-radius: 8px;
    border: 1px solid var(--border-subtle);
    background: var(--surface-inset);
    box-shadow: none;
  }

  .ob-diagram-stage {
    overflow: hidden;
    padding: 2px 0;
  }

  .ob-item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 12px;
  }
  .ob-item-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    border-radius: 8px;
    background: var(--color-accent-softer);
    color: var(--color-accent-text);
    flex-shrink: 0;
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

  /* Step 2 顶部状态徽章：按真实状态区分柔和成功绿与柔和信息蓝 */
  .ob-status-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex-shrink: 0;
    border-radius: var(--radius-pill);
  }
  .ob-status-badge-ok {
    background: var(--color-success-soft);
    color: var(--color-success-text);
  }
  .ob-status-badge-info {
    background: var(--color-info-soft);
    color: var(--color-info-text);
  }

  /* 输出设备默认微标签 */
  .ob-default-tag {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: var(--radius-pill);
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1.4;
  }

  /* Step 2 底部多设备驱动状态卡（同心内圆角 8px，彻底杜绝暗黄警告框） */
  .ob-driver-panel {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 9px 10px;
    border-radius: 8px;
    border: 1px solid var(--border-subtle);
    box-shadow: none;
  }
  .ob-driver-panel-neutral {
    background: var(--surface-inset);
    color: var(--text-tertiary);
  }
  .ob-driver-panel-ok {
    border-color: var(--border-success);
    background: var(--color-success-soft);
    color: var(--color-success-text);
  }
  .ob-driver-panel-info {
    flex-direction: column;
    align-items: stretch;
    border-color: var(--border-info);
    background: var(--color-info-soft);
    color: var(--color-info-text);
  }
</style>
