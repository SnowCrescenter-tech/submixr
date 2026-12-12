<script lang="ts">
  /**
   * 安装向导第 4 步：安装完成页（含驱动状态卡片、异常告警日志折叠区及重新安装触发）。
   */
  import type { InstallerContext } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    ctx: InstallerContext;
    installDir: string;
    finishError: string | null;
    finishWarning: string | null;
    finalDriverInstalled: boolean;
    logs: string[];
    launchAfterInstall: boolean;
    onOpenLogDir: () => void;
    onRetryDriverInstall: () => void;
  }

  let {
    ctx,
    installDir,
    finishError,
    finishWarning,
    finalDriverInstalled,
    logs,
    launchAfterInstall = $bindable(),
    onOpenLogDir,
    onRetryDriverInstall,
  }: Props = $props();

  let showDoneLogs = $state(false);
  const needsReboot = $derived(Boolean(finishWarning && finishWarning.includes("重启")));
</script>

<div class="flex min-h-0 flex-1 flex-col justify-center gap-2.5" data-testid="installer-step-done">
  <section class="wiz-surface p-4">
    <div class="flex items-center gap-3.5">
      <div
        class="flex h-10 w-10 shrink-0 items-center justify-center rounded-full {finishError
          ? 'notice-danger notice-danger-text'
          : finishWarning
            ? 'notice-warn notice-warn-text'
            : 'notice-ok notice-ok-text'}"
      >
        <UiIcon name={finishError || finishWarning ? "warning" : "check"} size={20} />
      </div>
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-2">
          <h2 class="text-[19px] font-bold tracking-tight" style:color="var(--text-primary)">
            {finishError
              ? "安装未能完成"
              : finishWarning
                ? "主程序已安装"
                : "Submixr 安装完成"}
          </h2>
          {#if !finishError && finishWarning}
            <span class="chip chip-warning">驱动未就绪</span>
          {/if}
        </div>
        <p class="mt-0.5 text-[length:var(--text-xs)] break-words" style:color="var(--text-secondary)">
          {finishError ?? `已安装至 ${installDir}`}
        </p>
      </div>
    </div>

    {#if !finishError}
      <div
        class="mt-3 grid grid-cols-2 gap-2.5 border-t pt-3"
        style:border-color="var(--border-subtle)"
      >
        <div class="flex items-center justify-between rounded-lg px-3 py-2" style:background="var(--installer-surface-soft)">
          <span class="text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">主程序</span>
          <span class="text-[length:var(--text-xs)] font-semibold notice-ok-text">已就绪</span>
        </div>
        <div class="flex items-center justify-between rounded-lg px-3 py-2" style:background="var(--installer-surface-soft)">
          <span class="text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">虚拟音频驱动</span>
          <span
            class="text-[length:var(--text-xs)] font-semibold {finalDriverInstalled
              ? 'notice-ok-text'
              : 'notice-warn-text'}"
            data-testid="installer-done-driver-status"
          >
            {finalDriverInstalled ? "已激活" : needsReboot ? "待重启生效" : "未安装"}
          </span>
        </div>
      </div>
    {/if}
  </section>

  {#if finishWarning || finishError}
    <div
      class="wiz-surface flex items-start gap-2.5 px-3.5 py-2.5 text-[length:var(--text-xs)] leading-relaxed {finishError
        ? 'notice-danger notice-danger-text'
        : 'notice-warn notice-warn-text'}"
      data-testid="installer-done-warning"
    >
      <UiIcon name="warning" size={14} class="mt-0.5 shrink-0" />
      <div class="min-w-0 flex-1 space-y-0.5">
        <div>{finishWarning ?? finishError}</div>
        <div>可展开下方日志排查原因，处理后点击「重新安装驱动」。</div>
      </div>
    </div>
  {/if}

  {#if logs.length > 0 || finishWarning || finishError}
    <div class="flex flex-col gap-2">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            aria-expanded={showDoneLogs}
            data-testid="installer-done-toggle-logs"
            onclick={() => (showDoneLogs = !showDoneLogs)}
          >
            <UiIcon name={showDoneLogs ? "chevron-up" : "chevron-down"} size={12} />
            <span>{showDoneLogs ? "收起安装日志" : `查看安装日志 (${logs.length})`}</span>
          </button>
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            data-testid="installer-done-open-log-dir"
            onclick={onOpenLogDir}
          >
            <UiIcon name="folder" size={12} />
            <span>打开日志文件夹</span>
          </button>
        </div>

        {#if (finishWarning || finishError) && ctx.driver_payload_available}
          <button
            type="button"
            class="btn btn-primary btn-sm"
            data-testid="installer-done-retry-btn"
            onclick={onRetryDriverInstall}
          >
            重新安装驱动
          </button>
        {/if}
      </div>

      {#if showDoneLogs}
        <div
          class="wiz-surface max-h-[84px] overflow-y-auto px-3.5 py-2 font-mono text-[length:var(--text-2xs)] leading-relaxed select-text"
          style:color="var(--text-secondary)"
          data-testid="installer-done-logs"
        >
          {#if logs.length === 0}
            <div>暂无安装日志记录</div>
          {:else}
            {#each logs as line, i (i)}
              <div class="break-all">{line}</div>
            {/each}
          {/if}
        </div>
      {/if}
    </div>
  {/if}

  {#if !finishError}
    <label class="wiz-surface flex cursor-pointer items-center gap-2.5 px-3.5 py-2.5">
      <input type="checkbox" class="cbx" bind:checked={launchAfterInstall} />
      <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
        立即启动 Submixr（托盘常驻）
      </span>
    </label>
  {/if}
</div>
