<script lang="ts">
  /**
   * 安装向导第 1 步：欢迎页、系统盘 USB 启动环境安全预检与开源/签名详情。
   */
  import type { InstallerContext, UsbBootCheck } from "../../lib/api";
  import type { BrandIconVariant } from "../../lib/theme";
  import BrandIcon from "../icons/BrandIcon.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
    brandIcon: BrandIconVariant;
    usbCheckLoading: boolean;
    usbCheck: UsbBootCheck | null;
  }

  let { ctx, brandIcon, usbCheckLoading, usbCheck }: Props = $props();
  let showLegalDetails = $state(false);
</script>

<div class="flex flex-1 flex-col justify-center gap-5" data-testid="installer-step-welcome">
  <div class="flex items-center gap-5 px-1">
    <BrandIcon variant={brandIcon} size={64} />
    <div class="min-w-0 flex-1">
      <div class="flex flex-wrap items-center gap-2.5">
        <h1 class="wiz-hero-title">安装 Submixr</h1>
        {#if ctx.version}
          <span class="chip chip-neutral tnum">v{ctx.version}</span>
        {/if}
        {#if ctx.existing_version}
          {#if ctx.version && ctx.existing_version === ctx.version}
            <span class="chip chip-neutral">已安装同版本（覆盖修复）</span>
          {:else}
            <span class="chip chip-accent">升级自 v{ctx.existing_version}</span>
          {/if}
        {/if}
      </div>
      <p class="mt-2 text-[length:var(--text-base)]" style:color="var(--text-secondary)">
        为每个应用自由指定多台音频设备，拔插自动流转。
      </p>
    </div>
  </div>

  <section
    class="wiz-surface flex flex-col gap-3 p-4 {usbCheck && !usbCheckLoading && usbCheck.status !== 'ok' ? 'notice-danger' : ''}"
    data-testid="installer-usb-guard-card"
  >
    <div class="flex items-center justify-between gap-3">
      <div class="flex min-w-0 items-center gap-3">
        <UiIcon
          name={usbCheckLoading || usbCheck?.status === "ok" ? "shield-check" : "warning"}
          size={18}
          class="shrink-0 {usbCheckLoading
            ? 'text-[var(--text-secondary)]'
            : usbCheck?.status === 'ok'
              ? 'notice-ok-text'
              : 'notice-danger-text'}"
        />
        <div class="min-w-0">
          <div
            class="text-[length:var(--text-sm)] font-semibold {usbCheckLoading
              ? 'text-[var(--text-primary)]'
              : usbCheck?.status === 'ok'
                ? 'notice-ok-text'
                : 'notice-danger-text'}"
          >
            {usbCheckLoading
              ? "正在检查系统磁盘环境…"
              : usbCheck?.status === "ok"
                ? "启动介质检查通过，可安全安装"
                : "安装已阻止：不支持 USB 启动系统"}
          </div>
          {#if !usbCheckLoading && usbCheck?.status !== "ok"}
            <p class="mt-0.5 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              {usbCheck?.summary}
            </p>
          {/if}
        </div>
      </div>

      <button
        type="button"
        class="btn btn-secondary btn-sm shrink-0"
        onclick={() => (showLegalDetails = !showLegalDetails)}
      >
        <span>{showLegalDetails ? "收起明细" : "许可与明细"}</span>
      </button>
    </div>

    {#if showLegalDetails}
      <div
        class="wiz-soft-box flex flex-col gap-1.5 p-3 text-[length:var(--text-xs)] leading-relaxed"
        style:color="var(--text-secondary)"
      >
        {#if usbCheck?.details && usbCheck.details.length > 0}
          <div class="font-mono text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            {usbCheck.details.join(" · ")}
          </div>
        {/if}
        <div>主程序基于 GPL-3.0 开源分发；随附 usbip-win2 虚拟音频驱动具备微软 WHQL 硬件签名。</div>
        <div class="font-mono text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          usbip-win2 Copyright (c) 2022-2026 Vadym Hrynchyshyn | Virtual Cables (c) 2026 Tarek Wasfy
        </div>
      </div>
    {/if}
  </section>
</div>
