<script lang="ts">
  /**
   * 安装向导第 1 步：欢迎页、系统盘 USB 启动环境安全预检与开源/签名详情。
   */
  import type { InstallerContext, UsbBootCheck } from "../../lib/api";
  import { formatUsbBootDetails } from "../../lib/installer-runner";
  import type { BrandIconVariant } from "../../lib/theme";
  import BrandIcon from "../icons/BrandIcon.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
    brandIcon: BrandIconVariant;
    usbCheckLoading: boolean;
    usbCheck: UsbBootCheck | null;
    submitError?: string | null;
    onRetryUsbCheck: () => void;
  }

  let { ctx, brandIcon, usbCheckLoading, usbCheck, submitError = null, onRetryUsbCheck }: Props =
    $props();
  let showLegalDetails = $state(false);

  const isRestricted = $derived(
    !usbCheckLoading && usbCheck !== null && usbCheck.status !== "ok",
  );
  const isUsbBoot = $derived(!usbCheckLoading && usbCheck?.status === "usb_boot");
  const isUnknownDisk = $derived(!usbCheckLoading && usbCheck?.status === "unknown");
  const guardTitle = $derived.by(() => {
    if (usbCheckLoading) return "正在检查系统磁盘环境…";
    if (usbCheck?.status === "ok") {
      return ctx.driver_payload_available
        ? "启动介质检查通过，可以安装虚拟音频驱动。"
        : "启动介质检查通过，可以安装基础版。";
    }
    if (isUsbBoot) return "检测到 USB 启动环境，仅支持安装基础版";
    return "无法确认系统盘类型";
  });
  const guardDescription = $derived.by(() => {
    if (!isRestricted) return "";
    if (isUsbBoot) {
      return (
        usbCheck?.summary ||
        "为保障系统启动安全，当前环境无法安装虚拟音频驱动，仅支持安装基础版。"
      );
    }
    return (
      usbCheck?.summary ||
      "出于安全原则，当前环境已禁用虚拟音频驱动，仅支持安装基础版；您可重试检测或继续安装基础版。"
    );
  });
  const formattedDetails = $derived(
    usbCheck?.details ? formatUsbBootDetails(usbCheck.details, usbCheck.status) : [],
  );
</script>

<div class="flex flex-1 flex-col" data-testid="installer-step-welcome">
  <div class="my-auto flex flex-col gap-5 py-2">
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
        为每个应用指定输出设备，支持多设备同播与自动切换。
      </p>
    </div>
  </div>

  <section
    class="wiz-surface flex flex-col gap-3 p-4 {isRestricted ? 'notice-warn' : ''}"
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
              : 'notice-warn-text'}"
        />
        <div class="min-w-0">
          <div
            class="text-[length:var(--text-sm)] font-semibold {usbCheckLoading
              ? 'text-[var(--text-primary)]'
              : usbCheck?.status === 'ok'
                ? 'notice-ok-text'
                : 'notice-warn-text'}"
          >
            {guardTitle}
          </div>
          {#if isRestricted}
            <p class="mt-0.5 text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-secondary)">
              {guardDescription}
            </p>
          {/if}
        </div>
      </div>

      <div class="flex shrink-0 items-center gap-2">
        {#if isUnknownDisk}
          <button
            type="button"
            class="btn btn-secondary btn-sm shrink-0"
            data-testid="installer-usb-recheck-btn"
            onclick={onRetryUsbCheck}
          >
            <UiIcon name="refresh" size={12} />
            <span>重新检测</span>
          </button>
        {/if}
        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          aria-expanded={showLegalDetails}
          onclick={() => (showLegalDetails = !showLegalDetails)}
        >
          <span>{showLegalDetails ? "收起明细" : "许可与明细"}</span>
        </button>
      </div>
    </div>

    {#if showLegalDetails}
      <div
        class="wiz-soft-box flex flex-col gap-1.5 p-3 text-[length:var(--text-xs)] leading-relaxed"
        style:color="var(--text-secondary)"
      >
        {#if formattedDetails.length > 0}
          <div class="flex flex-col gap-0.5 text-[length:var(--text-xs)]" style:color="var(--text-primary)">
            {#each formattedDetails as item, idx (idx)}
              <div>{item}</div>
            {/each}
          </div>
        {/if}
        <div>主程序基于 GPL-3.0 开源分发；随附 usbip-win2 虚拟音频驱动具备微软 WHQL 硬件签名。</div>
        <div class="font-mono text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          usbip-win2 Copyright (c) 2022-2026 Vadym Hrynchyshyn | Virtual Cables (c) 2026 Tarek Wasfy
        </div>
      </div>
    {/if}
  </section>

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
