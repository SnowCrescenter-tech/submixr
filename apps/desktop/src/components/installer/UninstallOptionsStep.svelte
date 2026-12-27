<script lang="ts">
  /**
   * 卸载向导第 1 步：卸载驱动、清理个人配置选项与 USB 断连风险确认。
   */
  import type { InstallerContext } from "../../lib/api";
  import type { BrandIconVariant } from "../../lib/theme";
  import BrandIcon from "../icons/BrandIcon.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
    brandIcon: BrandIconVariant;
    uninstallDriver: boolean;
    uninstallRiskAck: boolean;
    purgeConfig: boolean;
    submitError: string | null;
    onToggleDriver: () => void;
    onTogglePurge: () => void;
  }

  let {
    ctx,
    brandIcon,
    uninstallDriver,
    uninstallRiskAck = $bindable(),
    purgeConfig,
    submitError,
    onToggleDriver,
    onTogglePurge,
  }: Props = $props();
</script>

<div class="flex flex-1 flex-col" data-testid="installer-uninstall-options">
  <div class="my-auto flex flex-col gap-3.5 py-1">
  <div class="flex items-center gap-4 px-1">
    <BrandIcon variant={brandIcon} size={48} />
    <div class="min-w-0 flex-1">
      <div class="flex flex-wrap items-center gap-2">
        <h1 class="wiz-hero-title">卸载 Submixr</h1>
        {#if ctx.version}
          <span class="chip chip-neutral tnum">v{ctx.version}</span>
        {/if}
      </div>
      <p class="mt-1 text-[length:var(--text-xs)] break-all" style:color="var(--text-secondary)">
        位置：{ctx.default_install_dir}
      </p>
    </div>
  </div>

  <section class="wiz-surface px-4 py-1">
    <div class="flex items-center justify-between gap-3 py-3">
      <div class="flex min-w-0 items-center gap-2">
        <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
          同时卸载虚拟音频驱动
        </span>
        <span class="chip {ctx.driver_installed ? 'chip-neutral' : 'chip-neutral opacity-75'}">
          {ctx.driver_installed ? "已检测到驱动" : "未安装驱动"}
        </span>
      </div>
      <button
        type="button"
        class="swx shrink-0"
        role="switch"
        aria-checked={ctx.driver_installed && uninstallDriver}
        disabled={!ctx.driver_installed}
        aria-label="同时卸载虚拟音频驱动"
        data-testid="uninstall-driver-switch"
        onclick={onToggleDriver}
      ></button>
    </div>

    <div
      class="flex items-center justify-between gap-3 border-t py-3"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
        清除个人配置（路由记忆与均衡器参数）
      </span>
      <button
        type="button"
        class="swx shrink-0"
        role="switch"
        aria-checked={purgeConfig}
        aria-label="清除个人配置"
        onclick={onTogglePurge}
      ></button>
    </div>
  </section>

  {#if uninstallDriver}
    <section class="wiz-surface flex flex-col gap-2.5 p-4 notice-warn" data-testid="uninstall-risk-card">
      <div class="flex items-center gap-2.5">
        <UiIcon name="warning" size={16} class="shrink-0 notice-warn-text" />
        <span class="text-[length:var(--text-sm)] font-semibold notice-warn-text">
          卸载驱动会导致 USB 设备短暂重连数秒，请勿在通话或传输中使用
        </span>
      </div>

      <label
        class="flex cursor-pointer items-center gap-2.5 border-t pt-2.5 transition-colors"
        style:border-color="var(--border-warn)"
      >
        <input type="checkbox" class="cbx" bind:checked={uninstallRiskAck} />
        <span class="text-[length:var(--text-sm)] font-normal" style:color="var(--text-primary)">
          我确认一并卸载虚拟音频驱动
        </span>
      </label>
    </section>
  {/if}

  {#if submitError}
    <div
      class="wiz-surface px-4 py-2.5 text-[length:var(--text-xs)] break-words notice-danger notice-danger-text"
      role="alert"
    >
      {submitError}
    </div>
  {/if}
  </div>
</div>
