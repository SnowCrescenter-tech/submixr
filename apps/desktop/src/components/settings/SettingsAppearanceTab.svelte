<script lang="ts">
  /**
   * 设置中心 · 外观选项卡（主题配色迷你窗口预览、主品牌图标四选一样式）。
   */
  import {
    setBrandIconPreference,
    setThemePreference,
    subscribeBrandIcon,
    subscribeTheme,
    type BrandIconPreference,
    type BrandIconVariant,
    type ResolvedTheme,
    type ThemePreference,
  } from "../../lib/theme";
  import UiIcon from "../icons/UiIcon.svelte";
  import BrandIcon from "../icons/BrandIcon.svelte";
  import { createSvgId } from "../icons/svgId";

  let themePref = $state<ThemePreference>("auto");
  let resolvedTheme = $state<ResolvedTheme>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");

  const clipPrefix = createSvgId("theme-preview");

  const THEME_OPTIONS: Array<{ id: ThemePreference; label: string }> = [
    { id: "auto", label: "跟随系统" },
    { id: "dark", label: "深色" },
    { id: "light", label: "浅色" },
  ];

  const BRAND_ICONS: Array<{ id: BrandIconVariant; title: string }> = [
    { id: "default", title: "海洋蓝" },
    { id: "dark", title: "黑曜石" },
    { id: "light", title: "陶瓷白" },
  ];

  $effect(() => subscribeTheme((resolved, pref) => {
    resolvedTheme = resolved;
    themePref = pref;
  }));

  $effect(() => subscribeBrandIcon((_resolved, pref) => {
    brandIconPref = pref;
  }));
</script>

{#snippet preview(light: boolean)}
  <rect width="196" height="100" fill={light ? "#F1F3F8" : "#0D1017"} />
  <circle cx="12" cy="12" r="3" fill={light ? "#0066D6" : "#5EB8FF"} />
  <rect x="20" y="10" width="36" height="4" rx="2" fill={light ? "#B5C2D4" : "#545F71"} />
  <rect x="168" y="10" width="18" height="4" rx="2" fill={light ? "#CFD8E5" : "#343D4C"} />
  {#each [24, 62] as y, index}
    <rect x="10" {y} width="176" height="30" rx="6"
      fill={light ? "#FFFFFF" : "#161B25"} stroke={light ? "#D9E1EF" : "#2A3446"} />
    <rect x="18" y={y + 9} width="12" height="12" rx="3" fill={light ? "#E0E7F2" : "#313B4A"} />
    <rect x="40" y={y + 14} width="126" height="3" rx="1.5" fill={light ? "#D3DBE8" : "#3E4857"} />
    <rect x="40" y={y + 14} width={index ? 52 : 75} height="3" rx="1.5"
      fill={index ? (light ? "#1B8A39" : "#24A948") : (light ? "#0066D6" : "#0070E8")} />
  {/each}
{/snippet}

{#snippet optionLabel(label: string, checked: boolean)}
  <span class="flex items-center gap-2 whitespace-nowrap font-medium">
    {label}
    {#if checked}<UiIcon name="check" />{/if}
  </span>
{/snippet}

<div class="appearance flex flex-col gap-3" data-testid="settings-appearance-view">
  <!-- 主题配色模式 -->
  <section class="card p-4">
    <div class="flex items-center justify-between gap-2">
      <h3 class="font-semibold">
        主题配色
      </h3>
      <span class="secondary">
        当前生效　{resolvedTheme === "light" ? "浅色" : "深色"}
      </span>
    </div>

    <div class="mt-3 grid grid-cols-3" role="group" aria-label="主题配色">
      {#each THEME_OPTIONS as opt (opt.id)}
        <button
          type="button"
          class="option-card"
          class:option-card-active={themePref === opt.id}
          aria-pressed={themePref === opt.id}
          data-testid="settings-theme-{opt.id}"
          onclick={() => setThemePreference(opt.id)}
        >
          <div class="theme-thumb-frame" aria-hidden="true">
            <svg viewBox="0 0 196 100" width="100%" height="100%" preserveAspectRatio="none" fill="none">
              {#if opt.id === "auto"}
                <defs>
                  <clipPath id="{clipPrefix}-right"><rect x="98" width="98" height="100" /></clipPath>
                </defs>
                {@render preview(false)}
                <g clip-path="url(#{clipPrefix}-right)">{@render preview(true)}</g>
              {:else}
                {@render preview(opt.id === "light")}
              {/if}
            </svg>
          </div>
          {@render optionLabel(opt.label, themePref === opt.id)}
        </button>
      {/each}
    </div>
  </section>

  <!-- 应用图标样式（四选一：自动跟随主题 + 三款固定图标） -->
  <section class="card p-4" data-testid="settings-brand-icons">
    <div class="flex items-center justify-between gap-2">
      <h3 class="font-semibold">
        应用图标
      </h3>
      {#if brandIconPref === "auto"}
        <span class="secondary">
          当前生效：{resolvedTheme === "light" ? "陶瓷白" : "黑曜石"}
        </span>
      {/if}
    </div>

    <div class="mt-3 grid grid-cols-4" role="group" aria-label="应用图标样式">
      <!-- 自动跟随始终预览两款真实图标，切换主题只影响顶部生效说明。 -->
      <button
        type="button"
        class="option-card"
        class:option-card-active={brandIconPref === "auto"}
        aria-pressed={brandIconPref === "auto"}
        data-testid="settings-icon-auto"
        onclick={() => setBrandIconPreference("auto")}
      >
        <span class="icon-float-wrap icon-split-wrap" aria-hidden="true">
          <span class="icon-split-half icon-split-left">
            <BrandIcon variant="dark" size={40} />
          </span>
          <span class="icon-split-half icon-split-right">
            <BrandIcon variant="light" size={40} />
          </span>
        </span>
        {@render optionLabel("自动跟随主题", brandIconPref === "auto")}
      </button>

      {#each BRAND_ICONS as icon (icon.id)}
        <button
          type="button"
          class="option-card"
          class:option-card-active={brandIconPref === icon.id}
          aria-pressed={brandIconPref === icon.id}
          data-testid="settings-icon-{icon.id}"
          onclick={() => setBrandIconPreference(icon.id)}
        >
          <span class="icon-float-wrap">
            <BrandIcon variant={icon.id} size={40} />
          </span>
          {@render optionLabel(icon.title, brandIconPref === icon.id)}
        </button>
      {/each}
    </div>
  </section>
</div>

<style>
  .appearance {
    font-size: var(--text-sm);
    --inset: clamp(14px, 2.3vw, 18px);
  }

  section.card {
    padding-inline: var(--inset);
    box-shadow: none;
  }

  h3 {
    font-size: calc(var(--text-base) + 1px);
    line-height: var(--leading-heading);
  }

  .secondary { color: var(--text-secondary); }
  .grid { gap: clamp(10px, 1.8vw, 14px); }

  .option-card {
    display: flex;
    min-width: 0;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: clamp(10px, calc(4vw - 15px), 16px);
    background: transparent;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-sm);
  }

  .option-card:hover { background: var(--surface-card-hover); }
  .option-card-active,
  .option-card-active:hover {
    color: var(--color-accent-text);
    border-color: var(--color-accent);
    box-shadow: inset 0 0 0 0.5px var(--color-accent);
  }

  .theme-thumb-frame {
    width: 100%;
    height: 100px;
    overflow: hidden;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border-default);
  }

  .icon-float-wrap {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 40px;
    height: 40px;
  }

  .icon-split-wrap {
    position: relative;
  }

  .icon-split-half {
    position: absolute;
    inset: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .icon-split-left {
    clip-path: inset(0 50% 0 0);
  }

  .icon-split-right {
    clip-path: inset(0 0 0 50%);
  }
</style>
