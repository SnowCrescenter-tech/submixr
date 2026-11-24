<script lang="ts">
  /**
   * 卸载向导第 1 步：卸载驱动、清理个人配置选项与 USB 断连风险确认。
   */
  import type { InstallerContext } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
    uninstallDriver: boolean;
    uninstallRiskAck: boolean;
    purgeConfig: boolean;
    submitError: string | null;
    onToggleDriver: () => void;
    onTogglePurge: () => void;
  }

  let {
    ctx,
    uninstallDriver,
    uninstallRiskAck = $bindable(),
    purgeConfig,
    submitError,
    onToggleDriver,
    onTogglePurge,
  }: Props = $props();
</script>

<div class="flex flex-1 flex-col justify-center gap-4" data-testid="installer-uninstall-options">
  <div class="px-1">
    <h1 class="wiz-hero-title">卸载 Submixr {ctx.version}</h1>
    <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
      位置：{ctx.default_install_dir}
    </p>
  </div>

  <section class="wiz-surface flex flex-col gap-2.5 p-4">
    <div
      class="flex items-center justify-between gap-3 rounded-xl px-3.5 py-2.5"
      style:background="var(--installer-surface-soft)"
    >
      <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        同时卸载虚拟音频驱动
      </span>
      <button
        type="button"
        class="swx swx-lg swx-glow"
        role="switch"
        aria-checked={uninstallDriver}
        aria-label="同时卸载虚拟音频驱动"
        data-testid="uninstall-driver-switch"
        onclick={onToggleDriver}
      ></button>
    </div>

    <div class="flex items-center justify-between gap-3 px-1">
      <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
        清除个人配置（路由记忆与均衡器参数）
      </span>
      <button
        type="button"
        class="swx"
        role="switch"
        aria-checked={purgeConfig}
        aria-label="清除个人配置"
        onclick={onTogglePurge}
      ></button>
    </div>
  </section>

  {#if uninstallDriver}
    <section class="wiz-surface flex flex-col gap-3 p-4 notice-warn" data-testid="uninstall-risk-card">
      <div class="flex items-center gap-2.5">
        <UiIcon name="warning" size={18} class="shrink-0 notice-warn-text" />
        <span class="text-[length:var(--text-sm)] font-semibold notice-warn-text">
          卸载驱动会导致 USB 设备短暂重连数秒，请勿在通话或传输中使用
        </span>
      </div>

      <label
        class="flex cursor-pointer items-center gap-3 rounded-xl px-3.5 py-2.5 transition-colors"
        style:background={uninstallRiskAck ? "var(--color-accent-soft)" : "var(--installer-surface)"}
      >
        <input type="checkbox" class="cbx" bind:checked={uninstallRiskAck} />
        <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          我确认一并卸载虚拟音频驱动
        </span>
      </label>
    </section>
  {/if}

  {#if submitError}
    <div class="rounded-xl px-4 py-2.5 text-[length:var(--text-xs)] notice-danger notice-danger-text">
      {submitError}
    </div>
  {/if}
</div>
