<script lang="ts">
  /**
   * 安装向导第 2 步：安装路径、虚拟音频开关、桌面快捷方式与 USB 重连确认。
   */
  import type { InstallerContext, RestorePointResult } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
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
</script>

<div class="flex flex-1 flex-col justify-center gap-3.5" data-testid="installer-step-options">
  <section class="wiz-surface flex flex-col gap-3 p-4">
    <div class="flex items-center gap-3">
      <span class="w-20 shrink-0 text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
        安装位置
      </span>
      <input
        bind:value={installDir}
        type="text"
        class="inpx flex-1 text-[length:var(--text-xs)]"
        aria-label="安装路径"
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
      class="flex items-center justify-between gap-3 rounded-xl px-3.5 py-2.5"
      style:background="var(--installer-surface-soft)"
    >
      <div class="flex min-w-0 items-center gap-2">
        <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          安装虚拟音频支持
        </span>
        {#if ctx.driver_installed}
          <span class="chip chip-success">已检测</span>
        {:else if !ctx.driver_payload_available}
          <span class="chip chip-warning">缺失驱动</span>
        {:else}
          <span class="chip chip-accent">多设备同播与降噪必需</span>
        {/if}
      </div>
      <button
        type="button"
        class="swx swx-lg swx-glow"
        role="switch"
        aria-checked={installDriver}
        disabled={!ctx.driver_payload_available}
        aria-label="安装虚拟音频驱动开关"
        data-testid="installer-driver-switch"
        onclick={onToggleDriver}
      ></button>
    </div>

    <div class="flex items-center justify-between gap-3 px-1">
      <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
        创建桌面快捷方式
      </span>
      <button
        type="button"
        class="swx"
        role="switch"
        aria-checked={createDesktopShortcut}
        aria-label="创建桌面快捷方式"
        onclick={onToggleShortcut}
      ></button>
    </div>
  </section>

  {#if installDriver}
    <section
      class="wiz-surface flex flex-col gap-3 p-4 notice-warn"
      data-testid="installer-risk-card"
    >
      <div class="flex items-center justify-between gap-3">
        <div class="flex items-center gap-2.5">
          <UiIcon name="warning" size={18} class="shrink-0 notice-warn-text" />
          <span class="text-[length:var(--text-sm)] font-semibold notice-warn-text">
            安装驱动期间 USB 设备将短暂重连数秒，请避开游戏与通话
          </span>
        </div>

        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          disabled={restoreBusy}
          data-testid="installer-restore-point-btn"
          onclick={onRestorePoint}
        >
          {restoreBusy ? "创建中…" : "创建还原点"}
        </button>
      </div>

      {#if restoreResult}
        <div
          class="text-[length:var(--text-xs)] font-medium {restoreResult.ok ? 'notice-ok-text' : 'notice-warn-text'}"
        >
          {restoreResult.message}
        </div>
      {/if}

      <label
        class="flex cursor-pointer items-center gap-3 rounded-xl px-3.5 py-2.5 transition-colors"
        style:background={riskAcknowledged ? "var(--color-accent-soft)" : "var(--installer-surface)"}
        data-testid="installer-risk-checkbox-row"
      >
        <input
          type="checkbox"
          class="cbx"
          bind:checked={riskAcknowledged}
          data-testid="installer-risk-checkbox"
        />
        <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
          我已了解上述 USB 短暂断开风险，确认开始安装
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
