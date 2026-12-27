<script lang="ts">
  /**
   * 安装向导第 2 步：安装路径、虚拟音频开关、桌面快捷方式与 USB 重连确认。
   */
  import type { InstallerContext, RestorePointResult, UsbBootCheck } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
    usbCheck: UsbBootCheck | null;
    driverRestrictedByDisk: boolean;
    installDir: string;
    installDriver: boolean;
    createDesktopShortcut: boolean;
    riskAcknowledged: boolean;
    restoreBusy: boolean;
    restoreResult: RestorePointResult | null;
    submitError: string | null;
    onPickFolder: () => void;
    onToggleDriver: () => void;
    onToggleShortcut: () => void;
    onRestorePoint: () => void;
  }

  let {
    ctx,
    usbCheck,
    driverRestrictedByDisk,
    installDir = $bindable(),
    installDriver,
    createDesktopShortcut,
    riskAcknowledged = $bindable(),
    restoreBusy,
    restoreResult,
    submitError,
    onPickFolder,
    onToggleDriver,
    onToggleShortcut,
    onRestorePoint,
  }: Props = $props();

  const restoreDone = $derived(Boolean(restoreResult?.ok));
  const driverSwitchChecked = $derived(!driverRestrictedByDisk && installDriver);
</script>

<div class="flex flex-1 flex-col" data-testid="installer-step-options">
  <div class="my-auto flex flex-col gap-3.5 py-1">
  <section class="wiz-surface px-4 py-1">
    <div class="flex items-center gap-3 py-3">
      <label
        for="installer-dir-input"
        class="w-20 shrink-0 text-[length:var(--text-sm)] font-medium"
        style:color="var(--text-primary)"
      >
        安装位置
      </label>
      <input
        id="installer-dir-input"
        bind:value={installDir}
        type="text"
        class="inpx flex-1 text-[length:var(--text-xs)]"
        data-testid="installer-dir-input"
      />
      <button
        type="button"
        class="btn btn-secondary shrink-0"
        onclick={onPickFolder}
        data-testid="installer-browse-btn"
      >
        <UiIcon name="folder" size={14} />
        <span>浏览…</span>
      </button>
    </div>

    <div
      class="flex flex-col gap-1.5 border-t py-3"
      style:border-color="var(--border-subtle)"
    >
      <div class="flex items-center justify-between gap-3">
        <div class="flex min-w-0 items-center gap-2">
          <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
            安装虚拟音频支持
          </span>
          {#if driverRestrictedByDisk}
            <span class="chip chip-warning">
              {usbCheck?.status === "usb_boot" ? "USB 启动不可用" : "仅限基础版"}
            </span>
          {:else if ctx.driver_installed}
            <span class="chip chip-success">已检测</span>
          {:else if !ctx.driver_payload_available}
            <span class="chip chip-warning">缺失驱动</span>
          {:else}
            <span class="chip chip-accent">多设备同播与降噪必需</span>
          {/if}
        </div>
        <button
          type="button"
          class="swx shrink-0"
          role="switch"
          aria-checked={driverSwitchChecked}
          disabled={!ctx.driver_payload_available || driverRestrictedByDisk}
          aria-label="安装虚拟音频驱动开关"
          data-testid="installer-driver-switch"
          onclick={onToggleDriver}
        ></button>
      </div>
      {#if driverRestrictedByDisk}
        <p
          class="text-[length:var(--text-xs)] leading-relaxed notice-warn-text"
          data-testid="installer-basic-only-hint"
        >
          当前磁盘环境仅支持安装基础版（支持单应用音量与默认输出切换）
        </p>
      {/if}
    </div>

    <div
      class="flex items-center justify-between gap-3 border-t py-3"
      style:border-color="var(--border-subtle)"
    >
      <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
        创建桌面快捷方式
      </span>
      <button
        type="button"
        class="swx shrink-0"
        role="switch"
        aria-checked={createDesktopShortcut}
        aria-label="创建桌面快捷方式"
        onclick={onToggleShortcut}
      ></button>
    </div>
  </section>

  {#if driverSwitchChecked}
    <section
      class="wiz-surface flex flex-col gap-2.5 p-4 notice-warn"
      data-testid="installer-risk-card"
    >
      <div class="flex items-center justify-between gap-3">
        <div class="flex items-center gap-2.5">
          <UiIcon name="warning" size={16} class="shrink-0 notice-warn-text" />
          <span class="text-[length:var(--text-sm)] font-semibold notice-warn-text">
            安装驱动期间 USB 设备将短暂重连数秒，请避开游戏与通话
          </span>
        </div>

        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          disabled={restoreBusy || restoreDone}
          data-testid="installer-restore-point-btn"
          onclick={onRestorePoint}
        >
          {#if restoreDone}
            <UiIcon name="check" size={12} />
            <span>已创建还原点</span>
          {:else}
            <span>{restoreBusy ? "创建中…" : "创建还原点"}</span>
          {/if}
        </button>
      </div>

      {#if restoreResult && !restoreResult.ok}
        <div class="text-[length:var(--text-xs)] font-medium notice-warn-text">
          {restoreResult.message}
        </div>
      {/if}

      <label
        class="flex cursor-pointer items-center gap-2.5 border-t pt-2.5 transition-colors"
        style:border-color="var(--border-warn)"
        data-testid="installer-risk-checkbox-row"
      >
        <input
          type="checkbox"
          class="cbx"
          bind:checked={riskAcknowledged}
          data-testid="installer-risk-checkbox"
        />
        <span class="text-[length:var(--text-sm)] font-normal" style:color="var(--text-primary)">
          我已了解上述 USB 短暂断开风险，确认开始安装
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
