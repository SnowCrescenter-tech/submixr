<script lang="ts">
  /**
   * 设置中心 · 外观选项卡（主题配色、毛玻璃不透明度、主品牌图标样式）。
   */
  import type { AppSettings } from "../../lib/api";
  import {
    DEFAULT_GLASS_OPACITY,
    MAX_GLASS_OPACITY,
    MIN_GLASS_OPACITY,
    setBrandIconPreference,
    setGlassOpacity,
    setThemePreference,
    subscribeBrandIcon,
    subscribeGlassOpacity,
    subscribeTheme,
    type BrandIconPreference,
    type BrandIconVariant,
    type ResolvedTheme,
    type ThemePreference,
  } from "../../lib/theme";
  import BrandIcon from "../icons/BrandIcon.svelte";

  interface Props {
    settings: AppSettings;
    onSettingsUpdated: (s: AppSettings) => void;
  }

  let { settings, onSettingsUpdated }: Props = $props();

  let themePref = $state<ThemePreference>("auto");
  let resolvedTheme = $state<ResolvedTheme>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");
  let resolvedBrandIcon = $state<BrandIconVariant>("dark");
  let glassOpacity = $state<number>(DEFAULT_GLASS_OPACITY);

  const THEME_OPTIONS: Array<{ id: ThemePreference; label: string }> = [
    { id: "auto", label: "跟随系统" },
    { id: "dark", label: "深色" },
    { id: "light", label: "浅色" },
  ];

  const GLASS_PRESETS: Array<{ value: number; label: string }> = [
    { value: 0.55, label: "通透 55%" },
    { value: 0.78, label: "标准 78%" },
    { value: 0.92, label: "厚重 92%" },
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

  $effect(() => subscribeBrandIcon((resolved, pref) => {
    resolvedBrandIcon = resolved;
    brandIconPref = pref;
  }));

  $effect(() => subscribeGlassOpacity((op) => {
    glassOpacity = op;
  }));

  function handleGlassOpacityChange(next: number) {
    const clamped = setGlassOpacity(next);
    glassOpacity = clamped;
    onSettingsUpdated({ ...settings, glass_opacity: clamped });
  }
</script>

<div class="flex flex-col gap-2.5" data-testid="settings-appearance-view">
  <!-- 主题配色模式 -->
  <section class="card p-3.5">
    <div class="flex items-center justify-between gap-2">
      <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        主题
      </h3>
      <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
        当前：{resolvedTheme === "light" ? "浅色" : "深色"}
      </span>
    </div>

    <div class="mt-2 grid grid-cols-3 gap-2">
      {#each THEME_OPTIONS as opt (opt.id)}
        <button
          type="button"
          class="option-card flex items-center justify-center py-2 text-center"
          class:option-card-active={themePref === opt.id}
          data-testid="settings-theme-{opt.id}"
          onclick={() => setThemePreference(opt.id)}
        >
          <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {opt.label}
          </span>
        </button>
      {/each}
    </div>
  </section>

  <!-- 毛玻璃背景透明度 -->
  <section class="card flex flex-col gap-2.5 p-3.5" data-testid="settings-glass-opacity-card">
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          毛玻璃透明度
        </h3>
        <span class="tnum chip chip-accent">
          {Math.round(glassOpacity * 100)}%
        </span>
      </div>

      <button
        type="button"
        class="btn btn-secondary btn-sm"
        disabled={Math.abs(glassOpacity - DEFAULT_GLASS_OPACITY) < 0.01}
        onclick={() => handleGlassOpacityChange(DEFAULT_GLASS_OPACITY)}
      >
        恢复默认
      </button>
    </div>

    <div class="flex items-center gap-3 rounded-lg px-3 py-2" style:background="var(--surface-inset)">
      <span class="text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
        通透
      </span>
      <input
        type="range"
        min={MIN_GLASS_OPACITY}
        max={MAX_GLASS_OPACITY}
        step="0.01"
        value={glassOpacity}
        aria-label="调节窗口毛玻璃背景不透明度"
        class="rng flex-1"
        data-testid="slider-glass-opacity"
        oninput={(e) => handleGlassOpacityChange(Number((e.currentTarget as HTMLInputElement).value))}
      />
      <span class="text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
        实底
      </span>
    </div>

    <div class="grid grid-cols-3 gap-2">
      {#each GLASS_PRESETS as preset (preset.value)}
        <button
          type="button"
          class="option-card py-1.5 text-center"
          class:option-card-active={Math.abs(glassOpacity - preset.value) < 0.015}
          onclick={() => handleGlassOpacityChange(preset.value)}
        >
          <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {preset.label}
          </span>
        </button>
      {/each}
    </div>
  </section>

  <!-- 三款主品牌图标切换 -->
  <section class="card p-3.5" data-testid="settings-brand-icons">
    <div class="flex items-center justify-between gap-2">
      <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        应用图标
      </h3>
      <button
        type="button"
        class="btn btn-secondary btn-sm"
        class:option-pill-on={brandIconPref === "auto"}
        onclick={() => setBrandIconPreference("auto")}
      >
        跟随主题
      </button>
    </div>

    <div class="mt-2 grid grid-cols-3 gap-2">
      {#each BRAND_ICONS as icon (icon.id)}
        <button
          type="button"
          class="option-card flex flex-col items-center py-2.5 text-center"
          class:option-card-active={resolvedBrandIcon === icon.id && brandIconPref !== "auto"}
          data-testid="settings-icon-{icon.id}"
          onclick={() => setBrandIconPreference(icon.id)}
        >
          <BrandIcon variant={icon.id} size={40} />
          <div class="mt-1.5 text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {icon.title}
          </div>
        </button>
      {/each}
    </div>
  </section>
</div>
