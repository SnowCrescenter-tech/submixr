<script lang="ts">
  /**
   * 设置中心 · 外观选项卡（主题配色、主品牌图标样式）。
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
  import BrandIcon from "../icons/BrandIcon.svelte";

  let themePref = $state<ThemePreference>("auto");
  let resolvedTheme = $state<ResolvedTheme>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");
  let resolvedBrandIcon = $state<BrandIconVariant>("dark");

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

  $effect(() => subscribeBrandIcon((resolved, pref) => {
    resolvedBrandIcon = resolved;
    brandIconPref = pref;
  }));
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
