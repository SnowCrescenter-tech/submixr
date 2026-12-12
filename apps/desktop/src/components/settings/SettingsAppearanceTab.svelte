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

<div class="flex flex-col gap-3" data-testid="settings-appearance-view">
  <!-- 主题配色模式 -->
  <section class="card p-4">
    <div class="flex items-center justify-between gap-2">
      <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        主题配色
      </h3>
      {#if themePref === "auto"}
        <span class="chip chip-neutral">
          跟随系统（当前{resolvedTheme === "light" ? "浅色" : "深色"}）
        </span>
      {/if}
    </div>

    <div class="mt-2.5 grid grid-cols-3 gap-2">
      {#each THEME_OPTIONS as opt (opt.id)}
        <button
          type="button"
          class="option-card flex items-center justify-center py-2.5 text-center"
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
  <section class="card p-4" data-testid="settings-brand-icons">
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          应用图标
        </h3>
        {#if brandIconPref === "auto"}
          <span class="chip chip-accent">自动跟随主题</span>
        {/if}
      </div>
      <button
        type="button"
        class="btn btn-sm {brandIconPref === 'auto' ? 'btn-primary' : 'btn-secondary'}"
        onclick={() => setBrandIconPreference("auto")}
      >
        跟随主题
      </button>
    </div>

    <div class="mt-2.5 grid grid-cols-3 gap-2">
      {#each BRAND_ICONS as icon (icon.id)}
        {@const isCurrent = resolvedBrandIcon === icon.id}
        <button
          type="button"
          class="option-card flex flex-col items-center py-3 text-center"
          class:option-card-active={isCurrent && brandIconPref !== "auto"}
          data-testid="settings-icon-{icon.id}"
          onclick={() => setBrandIconPreference(icon.id)}
        >
          <span
            class="inline-flex items-center justify-center rounded-[13px] border p-0.5"
            style:border-color="var(--border-default)"
          >
            <BrandIcon variant={icon.id} size={40} />
          </span>
          <div class="mt-2 flex items-center gap-1.5">
            <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
              {icon.title}
            </span>
            {#if isCurrent && brandIconPref === "auto"}
              <span class="chip chip-neutral">当前</span>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  </section>
</div>
