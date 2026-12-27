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

    <div class="mt-3 grid grid-cols-3 gap-2.5" role="group" aria-label="主题配色">
      {#each THEME_OPTIONS as opt (opt.id)}
        <button
          type="button"
          class="option-card flex flex-col items-center gap-2.5 p-2.5 text-center"
          class:option-card-active={themePref === opt.id}
          aria-pressed={themePref === opt.id}
          data-testid="settings-theme-{opt.id}"
          onclick={() => setThemePreference(opt.id)}
        >
          <!-- 迷你窗口缩略图：真实映射 Submixr 无边框顶栏（左品牌点 + 中分段胶囊 + 右窗口控制微标） -->
          <div class="theme-thumb-frame" aria-hidden="true">
            <svg viewBox="0 0 144 86" class="block h-full w-full" fill="none">
              {#if opt.id === "dark"}
                <rect width="144" height="86" fill="#0E1015" />
                <rect x="0" y="0" width="144" height="17" fill="#14171F" />
                <rect x="8" y="5.5" width="6" height="6" rx="2" fill="#0A84FF" />
                <rect x="17" y="7" width="16" height="3" rx="1.5" fill="#E5E7EB" fill-opacity="0.55" />
                <rect x="48" y="4.5" width="48" height="8" rx="4" fill="#1F2430" />
                <rect x="50" y="5.8" width="22" height="5.4" rx="2.7" fill="#2F3646" />
                <rect x="122" y="8" width="5" height="1.4" rx="0.7" fill="#6B7280" />
                <path d="M131.5 6.5L135.5 10.5M135.5 6.5L131.5 10.5" stroke="#6B7280" stroke-width="1.2" stroke-linecap="round" />
                <line x1="0" y1="17" x2="144" y2="17" stroke="#FFFFFF" stroke-opacity="0.08" />

                <rect x="10" y="25" width="124" height="23" rx="6" fill="#191D26" stroke="#FFFFFF" stroke-opacity="0.08" />
                <rect x="17" y="31.5" width="10" height="10" rx="3" fill="#2A3140" />
                <rect x="32" y="33" width="32" height="3" rx="1.5" fill="#E5E7EB" fill-opacity="0.72" />
                <rect x="32" y="39" width="84" height="3" rx="1.5" fill="#FFFFFF" fill-opacity="0.14" />
                <rect x="32" y="39" width="54" height="3" rx="1.5" fill="#0A84FF" />
                <circle cx="86" cy="40.5" r="3" fill="#FFFFFF" />

                <rect x="10" y="54" width="124" height="23" rx="6" fill="#191D26" stroke="#FFFFFF" stroke-opacity="0.08" />
                <rect x="17" y="60.5" width="10" height="10" rx="3" fill="#2A3140" />
                <rect x="32" y="62" width="26" height="3" rx="1.5" fill="#E5E7EB" fill-opacity="0.6" />
                <rect x="32" y="68" width="84" height="3" rx="1.5" fill="#FFFFFF" fill-opacity="0.14" />
                <rect x="32" y="68" width="38" height="3" rx="1.5" fill="#34C759" />
                <circle cx="70" cy="69.5" r="3" fill="#FFFFFF" />
              {:else if opt.id === "light"}
                <rect width="144" height="86" fill="#F2F4F8" />
                <rect x="0" y="0" width="144" height="17" fill="#FFFFFF" />
                <rect x="8" y="5.5" width="6" height="6" rx="2" fill="#0066D6" />
                <rect x="17" y="7" width="16" height="3" rx="1.5" fill="#1E293B" fill-opacity="0.45" />
                <rect x="48" y="4.5" width="48" height="8" rx="4" fill="#ECEFF5" />
                <rect x="50" y="5.8" width="22" height="5.4" rx="2.7" fill="#FFFFFF" />
                <rect x="122" y="8" width="5" height="1.4" rx="0.7" fill="#94A3B8" />
                <path d="M131.5 6.5L135.5 10.5M135.5 6.5L131.5 10.5" stroke="#94A3B8" stroke-width="1.2" stroke-linecap="round" />
                <line x1="0" y1="17" x2="144" y2="17" stroke="#0F172A" stroke-opacity="0.08" />

                <rect x="10" y="25" width="124" height="23" rx="6" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.08" />
                <rect x="17" y="31.5" width="10" height="10" rx="3" fill="#E6ECF5" />
                <rect x="32" y="33" width="32" height="3" rx="1.5" fill="#1E293B" fill-opacity="0.72" />
                <rect x="32" y="39" width="84" height="3" rx="1.5" fill="#0F172A" fill-opacity="0.12" />
                <rect x="32" y="39" width="54" height="3" rx="1.5" fill="#007AFF" />
                <circle cx="86" cy="40.5" r="3" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.16" />

                <rect x="10" y="54" width="124" height="23" rx="6" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.08" />
                <rect x="17" y="60.5" width="10" height="10" rx="3" fill="#E6ECF5" />
                <rect x="32" y="62" width="26" height="3" rx="1.5" fill="#1E293B" fill-opacity="0.58" />
                <rect x="32" y="68" width="84" height="3" rx="1.5" fill="#0F172A" fill-opacity="0.12" />
                <rect x="32" y="68" width="38" height="3" rx="1.5" fill="#28B44D" />
                <circle cx="70" cy="69.5" r="3" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.16" />
              {:else}
                <defs>
                  <clipPath id="{clipPrefix}-left">
                    <rect x="0" y="0" width="72" height="86" />
                  </clipPath>
                  <clipPath id="{clipPrefix}-right">
                    <rect x="72" y="0" width="72" height="86" />
                  </clipPath>
                </defs>
                <!-- 左半深色 -->
                <g clip-path="url(#{clipPrefix}-left)">
                  <rect width="144" height="86" fill="#0E1015" />
                  <rect x="0" y="0" width="144" height="17" fill="#14171F" />
                  <rect x="8" y="5.5" width="6" height="6" rx="2" fill="#0A84FF" />
                  <rect x="17" y="7" width="16" height="3" rx="1.5" fill="#E5E7EB" fill-opacity="0.55" />
                  <rect x="48" y="4.5" width="48" height="8" rx="4" fill="#1F2430" />
                  <rect x="50" y="5.8" width="22" height="5.4" rx="2.7" fill="#2F3646" />
                  <line x1="0" y1="17" x2="144" y2="17" stroke="#FFFFFF" stroke-opacity="0.08" />

                  <rect x="10" y="25" width="124" height="23" rx="6" fill="#191D26" stroke="#FFFFFF" stroke-opacity="0.08" />
                  <rect x="17" y="31.5" width="10" height="10" rx="3" fill="#2A3140" />
                  <rect x="32" y="33" width="32" height="3" rx="1.5" fill="#E5E7EB" fill-opacity="0.72" />
                  <rect x="32" y="39" width="84" height="3" rx="1.5" fill="#FFFFFF" fill-opacity="0.14" />
                  <rect x="32" y="39" width="54" height="3" rx="1.5" fill="#0A84FF" />

                  <rect x="10" y="54" width="124" height="23" rx="6" fill="#191D26" stroke="#FFFFFF" stroke-opacity="0.08" />
                  <rect x="17" y="60.5" width="10" height="10" rx="3" fill="#2A3140" />
                  <rect x="32" y="62" width="26" height="3" rx="1.5" fill="#E5E7EB" fill-opacity="0.6" />
                  <rect x="32" y="68" width="84" height="3" rx="1.5" fill="#FFFFFF" fill-opacity="0.14" />
                  <rect x="32" y="68" width="38" height="3" rx="1.5" fill="#34C759" />
                  <circle cx="70" cy="69.5" r="3" fill="#FFFFFF" />
                </g>
                <!-- 右半浅色 -->
                <g clip-path="url(#{clipPrefix}-right)">
                  <rect width="144" height="86" fill="#F2F4F8" />
                  <rect x="0" y="0" width="144" height="17" fill="#FFFFFF" />
                  <rect x="48" y="4.5" width="48" height="8" rx="4" fill="#ECEFF5" />
                  <rect x="72" y="5.8" width="22" height="5.4" rx="2.7" fill="#FFFFFF" />
                  <rect x="122" y="8" width="5" height="1.4" rx="0.7" fill="#94A3B8" />
                  <path d="M131.5 6.5L135.5 10.5M135.5 6.5L131.5 10.5" stroke="#94A3B8" stroke-width="1.2" stroke-linecap="round" />
                  <line x1="0" y1="17" x2="144" y2="17" stroke="#0F172A" stroke-opacity="0.08" />

                  <rect x="10" y="25" width="124" height="23" rx="6" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.08" />
                  <rect x="32" y="39" width="84" height="3" rx="1.5" fill="#0F172A" fill-opacity="0.12" />
                  <rect x="32" y="39" width="54" height="3" rx="1.5" fill="#007AFF" />
                  <circle cx="86" cy="40.5" r="3" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.16" />

                  <rect x="10" y="54" width="124" height="23" rx="6" fill="#FFFFFF" stroke="#0F172A" stroke-opacity="0.08" />
                  <rect x="32" y="68" width="84" height="3" rx="1.5" fill="#0F172A" fill-opacity="0.12" />
                </g>
                <line x1="72" y1="0" x2="72" y2="86" stroke="#64748B" stroke-opacity="0.35" stroke-width="1" />
              {/if}
            </svg>
          </div>

          <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {opt.label}
          </span>
        </button>
      {/each}
    </div>
  </section>

  <!-- 应用图标样式（四选一：自动跟随主题 + 三款固定图标） -->
  <section class="card p-4" data-testid="settings-brand-icons">
    <div class="flex items-center justify-between gap-2">
      <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        应用图标
      </h3>
      {#if brandIconPref === "auto"}
        <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          当前生效：{resolvedTheme === "light" ? "陶瓷白" : "黑曜石"}
        </span>
      {/if}
    </div>

    <div class="mt-3 grid grid-cols-2 gap-2 sm:grid-cols-4" role="group" aria-label="应用图标样式">
      <!-- 第 4 语义选项：自动跟随主题（左右对半深浅图标） -->
      <button
        type="button"
        class="option-card flex flex-col items-center py-3 text-center"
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
        <span class="mt-2.5 whitespace-nowrap text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
          自动跟随主题
        </span>
      </button>

      {#each BRAND_ICONS as icon (icon.id)}
        <button
          type="button"
          class="option-card flex flex-col items-center py-3 text-center"
          class:option-card-active={brandIconPref === icon.id}
          aria-pressed={brandIconPref === icon.id}
          data-testid="settings-icon-{icon.id}"
          onclick={() => setBrandIconPreference(icon.id)}
        >
          <span class="icon-float-wrap">
            <BrandIcon variant={icon.id} size={40} />
          </span>
          <span class="mt-2.5 whitespace-nowrap text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {icon.title}
          </span>
        </button>
      {/each}
    </div>
  </section>
</div>

<style>
  .theme-thumb-frame {
    width: 100%;
    max-width: 164px;
    aspect-ratio: 144 / 86;
    overflow: hidden;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-default);
    box-shadow: 0 3px 10px -4px rgb(0 0 0 / 0.28);
  }

  /* 去掉外层灰框，仅用柔和轮廓投影托起圆角品牌图标 */
  .icon-float-wrap {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 40px;
    height: 40px;
    filter: drop-shadow(0 4px 10px rgb(15 23 42 / 0.2));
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
