<script lang="ts">
  /**
   * 全局设置中心（AI 降噪与均衡器 / 性能与通道 / 外观与通用）。
   */
  import { api } from "../lib/api";
  import type { AppSettings, MatrixStatus, VirtualAudioStatus } from "../lib/api";
  import {
    subscribeTheme,
    setThemePreference,
    subscribeBrandIcon,
    setBrandIconPreference,
    type ResolvedTheme,
    type ThemePreference,
    type BrandIconPreference,
    type BrandIconVariant,
  } from "../lib/theme";
  import DspPanel from "./DspPanel.svelte";
  import SelectMenu from "./SelectMenu.svelte";
  import type { SelectOption } from "./SelectMenu.svelte";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  export type SettingsSection = "denoise" | "engine" | "appearance";

  interface Props {
    initialSection?: SettingsSection;
    settings: AppSettings;
    matrixStatus: MatrixStatus | null;
    virtualStatus: VirtualAudioStatus | null;
    onSettingsUpdated: (s: AppSettings) => void;
    onRefreshEngine: () => void;
  }

  let {
    initialSection = "denoise",
    settings,
    matrixStatus,
    virtualStatus,
    onSettingsUpdated,
    onRefreshEngine,
  }: Props = $props();

  let section = $state<SettingsSection>("denoise");

  // 允许通过属性变化/外部脚本跳转子页签
  $effect(() => {
    section = initialSection;
  });

  let themePref = $state<ThemePreference>("auto");
  let resolvedTheme = $state<ResolvedTheme>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");
  let resolvedBrandIcon = $state<BrandIconVariant>("dark");

  let engineBusy = $state(false);
  let statusNotice = $state<string | null>(null);
  let confirmClearAll = $state(false);

  $effect(() => {
    return subscribeTheme((resolved, pref) => {
      resolvedTheme = resolved;
      themePref = pref;
    });
  });

  $effect(() => {
    return subscribeBrandIcon((resolved, pref) => {
      resolvedBrandIcon = resolved;
      brandIconPref = pref;
    });
  });

  const CABLE_OPTIONS: SelectOption[] = Array.from({ length: 11 }, (_, i) => {
    const count = i + 2;
    return {
      value: String(count),
      label: `预创建 ${count} 条虚拟多路通道`,
      sublabel: count === 4 ? "推荐默认：同时支持 4 个应用各自独立多设备输出" : `最多支持 ${count} 个并发多路应用`,
      badge: count === 4 ? "默认" : undefined,
    };
  });

  const BUFFER_PROFILES: Array<{
    id: AppSettings["buffer_profile"];
    name: string;
    latency: string;
    desc: string;
  }> = [
    { id: "low", name: "低延迟模式", latency: "80 ms", desc: "响应迅速，适合声卡与有线耳机直连" },
    { id: "balanced", name: "均衡推荐", latency: "140 ms", desc: "兼顾实时性与蓝牙耳机抗抖动能力" },
    { id: "stable", name: "高稳抗抖动", latency: "250 ms", desc: "弱无线信号或高 CPU 负载下绝不断音" },
  ];

  const THEME_OPTIONS = $derived<Array<{ id: ThemePreference; label: string; desc: string }>>([
    { id: "auto", label: "跟随系统", desc: `当前系统为${resolvedTheme === "light" ? "浅色" : "深色"}` },
    { id: "dark", label: "深色墨黑", desc: "柔和半透明暗色玻璃" },
    { id: "light", label: "浅色陶瓷", desc: "95% 高不透明纯洁陶瓷白" },
  ]);

  const BRAND_ICONS: Array<{ id: BrandIconVariant; title: string; desc: string }> = [
    { id: "default", title: "海洋蓝", desc: "经典渐变品牌色标" },
    { id: "dark", title: "黑曜石", desc: "深邃炭黑金属亮环" },
    { id: "light", title: "陶瓷白", desc: "洁白立体瓷釉光泽" },
  ];

  async function saveEngineConfig(
    bufferProfile: AppSettings["buffer_profile"],
    cableCount: number,
  ) {
    engineBusy = true;
    statusNotice = null;
    try {
      const next = await api.setEngineSettings(bufferProfile, cableCount);
      onSettingsUpdated(next);
      statusNotice =
        cableCount !== (virtualStatus?.cable_count ?? cableCount)
          ? "配置已保存；虚拟通道数量变更将在下次启动 Submixr 时随 USB 虚拟声卡重新挂载生效。"
          : `缓冲档位与通道配置已生效（目标缓冲 ${next.buffer_profile === "low" ? 80 : next.buffer_profile === "stable" ? 250 : 140}ms）。`;
    } catch (e) {
      statusNotice = String(e);
    } finally {
      engineBusy = false;
    }
  }

  async function handleRestartEngine() {
    engineBusy = true;
    statusNotice = null;
    try {
      const n = await api.restartAudioEngine();
      onRefreshEngine();
      statusNotice = `已重新扫描设备并连接 ${n} 台物理输出。`;
    } catch (e) {
      statusNotice = String(e);
    } finally {
      engineBusy = false;
    }
  }

  async function handleRetryFailed() {
    engineBusy = true;
    statusNotice = null;
    try {
      const left = await api.retryFailedBranches();
      onRefreshEngine();
      statusNotice = left === 0 ? "此前异常设备均已恢复出声。" : `仍有 ${left} 台设备被系统占用或断开。`;
    } catch (e) {
      statusNotice = String(e);
    } finally {
      engineBusy = false;
    }
  }

  async function handleResetOnboarding() {
    await api.resetOnboarding();
    statusNotice = "已重置首次引导标志，下次打开托盘面板将展示简洁引导。";
  }

  async function handleClearAllRoutes() {
    await api.clearAllCustomRoutes();
    confirmClearAll = false;
    onRefreshEngine();
    statusNotice = "已清空全部应用的自定义设备记忆，所有应用恢复跟随系统默认输出。";
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="settings-panel">
  <!-- 设置二级导航胶囊 -->
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="seg-ctrl" role="tablist" aria-label="设置分类">
      <button
        type="button"
        role="tab"
        aria-selected={section === "denoise"}
        class="seg-btn"
        class:seg-btn-active={section === "denoise"}
        data-testid="settings-tab-denoise"
        onclick={() => (section = "denoise")}
      >
        <UiIcon name="sparkles" size={12} />
        <span>降噪与均衡器</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "engine"}
        class="seg-btn"
        class:seg-btn-active={section === "engine"}
        data-testid="settings-tab-engine"
        onclick={() => (section = "engine")}
      >
        <UiIcon name="cpu" size={12} />
        <span>性能与多路通道</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "appearance"}
        class="seg-btn"
        class:seg-btn-active={section === "appearance"}
        data-testid="settings-tab-appearance"
        onclick={() => (section = "appearance")}
      >
        <UiIcon name="sliders-h" size={12} />
        <span>外观与通用</span>
      </button>
    </div>

    {#if statusNotice}
      <span class="chip chip-info">{statusNotice}</span>
    {/if}
  </div>

  <!-- 设置主体 -->
  <div class="min-h-0 flex-1 overflow-y-auto pr-1">
    {#if section === "denoise"}
      <DspPanel open={true} />
    {:else if section === "engine"}
      <div class="flex flex-col gap-3" data-testid="settings-engine-view">
        <!-- 缓冲与延迟档位 -->
        <section class="card p-3.5">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            矩阵混音缓冲与延迟策略
          </h3>
          <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            控制虚拟通道分流至物理设备之间的缓冲深度；所有通道均配备 PI 时钟漂移闭环同步。
          </p>

          <div class="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-3">
            {#each BUFFER_PROFILES as bp (bp.id)}
              <button
                type="button"
                class="option-card"
                class:option-card-active={settings.buffer_profile === bp.id}
                disabled={engineBusy}
                onclick={() => saveEngineConfig(bp.id, settings.virtual_cable_count)}
              >
                <div class="flex items-center justify-between gap-1">
                  <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                    {bp.name}
                  </span>
                  <span class="tnum chip {settings.buffer_profile === bp.id ? 'chip-accent' : 'chip-neutral'}">
                    {bp.latency}
                  </span>
                </div>
                <p class="mt-1 text-left text-[length:var(--text-2xs)] leading-snug" style:color="var(--text-tertiary)">
                  {bp.desc}
                </p>
              </button>
            {/each}
          </div>
        </section>

        <!-- 虚拟多路通道上限 -->
        <section class="card p-3.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                并发虚拟多路通道上限
              </h3>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                单设备直连不消耗虚拟通道；每增加一个“同时输出多设备”的应用会占用 1 条独立虚拟通道。
              </p>
            </div>
            {#if matrixStatus}
              <span class="tnum chip chip-neutral">
                当前占用 {matrixStatus.active_cables} / {matrixStatus.total_cables}
              </span>
            {/if}
          </div>

          <div class="mt-2.5 max-w-sm">
            <SelectMenu
              options={CABLE_OPTIONS}
              value={String(settings.virtual_cable_count)}
              disabled={engineBusy}
              ariaLabel="选择虚拟通道数量"
              testId="settings-cable-count-select"
              onSelect={(v) => saveEngineConfig(settings.buffer_profile, Number(v))}
            />
          </div>
        </section>

        <!-- 虚拟驱动与矩阵运行时健康状态 -->
        <section class="card p-3.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                驱动与矩阵数据面状态
              </h3>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                {virtualStatus?.message ?? "正在读取虚拟驱动状态"}
              </p>
            </div>
            <div class="flex items-center gap-1.5">
              <button type="button" class="btn btn-secondary btn-sm" disabled={engineBusy} onclick={handleRetryFailed}>
                重试异常分支
              </button>
              <button type="button" class="btn btn-secondary btn-sm" disabled={engineBusy} onclick={handleRestartEngine}>
                <UiIcon name="refresh" size={11} />
                <span>重新检测</span>
              </button>
            </div>
          </div>

          {#if matrixStatus && matrixStatus.outputs.length > 0}
            <div class="mt-2.5 flex flex-col gap-1.5">
              {#each matrixStatus.outputs as out (out.endpoint_id)}
                <div
                  class="flex items-center justify-between gap-2 rounded-lg px-2.5 py-2"
                  style:background="var(--surface-inset)"
                >
                  <div class="min-w-0">
                    <div class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                      {out.label}
                    </div>
                    <div class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                      混音输入 {out.feed_count} 路 · 水位 {Math.round(out.fill_ratio * 100)}% · 延迟 {out.buffer_latency_ms.toFixed(0)}ms · 欠载 {out.underflows}
                    </div>
                  </div>
                  <span
                    class="chip {out.state === 'running' ? 'chip-success' : out.state === 'failed' ? 'chip-danger' : 'chip-neutral'}"
                  >
                    {out.state === "running" ? "正常" : out.state === "failed" ? "失败" : out.state}
                  </span>
                </div>
              {/each}
            </div>
          {:else}
            <p class="mt-2.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              当前无正在同时分发多台设备的活跃矩阵通道，数据面处于零负载待机。
            </p>
          {/if}
        </section>
      </div>
    {:else}
      <div class="flex flex-col gap-3" data-testid="settings-appearance-view">
        <!-- 主题配色模式 -->
        <section class="card p-3.5">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            界面主题配色
          </h3>
          <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            双主题均经过最恶劣壁纸工况 WCAG AA 对比度实测验证，下拉与浮窗全透明可控。
          </p>

          <div class="mt-2.5 grid grid-cols-3 gap-2">
            {#each THEME_OPTIONS as opt (opt.id)}
              <button
                type="button"
                class="option-card"
                class:option-card-active={themePref === opt.id}
                data-testid="settings-theme-{opt.id}"
                onclick={() => setThemePreference(opt.id)}
              >
                <div class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {opt.label}
                </div>
                <div class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {opt.desc}
                </div>
              </button>
            {/each}
          </div>
        </section>

        <!-- 三款主品牌图标曝光与自由切换 -->
        <section class="card p-3.5" data-testid="settings-brand-icons">
          <div class="flex items-center justify-between gap-2">
            <div>
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                谐波分流主图标风格
              </h3>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                选择海洋蓝、黑曜石或陶瓷白作为应用标牌；亦可恢复自动跟随深浅主题切换。
              </p>
            </div>
            <button
              type="button"
              class="btn btn-secondary btn-sm"
              class:option-pill-on={brandIconPref === "auto"}
              onclick={() => setBrandIconPreference("auto")}
            >
              自动跟随主题
            </button>
          </div>

          <div class="mt-3 grid grid-cols-3 gap-2.5">
            {#each BRAND_ICONS as icon (icon.id)}
              <button
                type="button"
                class="option-card flex flex-col items-center py-3 text-center"
                class:option-card-active={resolvedBrandIcon === icon.id && brandIconPref !== "auto"}
                data-testid="settings-icon-{icon.id}"
                onclick={() => setBrandIconPreference(icon.id)}
              >
                <BrandIcon variant={icon.id} size={48} />
                <div class="mt-2 text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {icon.title}
                </div>
                <div class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {icon.desc}
                </div>
              </button>
            {/each}
          </div>
        </section>

        <!-- 引导与路由重置 -->
        <section class="card flex flex-col gap-2.5 p-3.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                首次使用引导
              </h3>
              <p class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                引导已在完成或跳过后永久保存，如需再次查看可点击右侧重置。
              </p>
            </div>
            <button type="button" class="btn btn-secondary btn-sm" onclick={handleResetOnboarding}>
              重置并再次展示引导
            </button>
          </div>

          <div
            class="flex flex-wrap items-center justify-between gap-2 border-t pt-2.5"
            style:border-color="var(--border-subtle)"
          >
            <div>
              <h3 class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                清空全部应用自定义输出记忆
              </h3>
              <p class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                移除所有应用的独立多设备配置与热插拔记忆，统一回归跟随系统默认设备。
              </p>
            </div>
            {#if !confirmClearAll}
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                onclick={() => (confirmClearAll = true)}
              >
                清空全部设置
              </button>
            {:else}
              <div class="flex items-center gap-1.5">
                <button type="button" class="btn btn-ghost btn-sm" onclick={() => (confirmClearAll = false)}>
                  取消
                </button>
                <button type="button" class="btn btn-danger btn-sm" onclick={handleClearAllRoutes}>
                  确认清空
                </button>
              </div>
            {/if}
          </div>
        </section>
      </div>
    {/if}
  </div>
</div>

<style>
  .option-card {
    padding: 9px 11px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-inset);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .option-card:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    border-color: var(--border-default);
  }
  .option-card-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
  }

  .option-pill-on {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
    color: var(--color-accent-text);
  }
</style>
