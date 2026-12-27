<script lang="ts">
  /**
   * 卸载向导第 3 步：完成状态卡、告警提示与可折叠日志排查区（与安装完成页视觉与操作齐平）。
   */
  import { onDestroy } from "svelte";
  import { isErrorLogLine } from "../../lib/installer-runner";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    finishError: string | null;
    finishWarning: string | null;
    uninstallDriver: boolean;
    logs?: string[];
    onOpenLogDir?: () => void;
  }

  let {
    finishError,
    finishWarning,
    uninstallDriver,
    logs = [],
    onOpenLogDir,
  }: Props = $props();

  let showLogs = $state(false);
  let logsCopied = $state(false);
  let copyResetTimer: ReturnType<typeof setTimeout> | undefined;

  const successDescription = $derived(
    uninstallDriver
      ? "Submixr 主程序及虚拟音频驱动已从您的电脑中安全移除。"
      : "Submixr 主程序已从您的电脑中安全移除。",
  );

  onDestroy(() => {
    if (copyResetTimer) window.clearTimeout(copyResetTimer);
  });

  async function copyLogs() {
    if (logs.length === 0) return;
    try {
      await navigator.clipboard.writeText(logs.join("\n"));
      logsCopied = true;
      if (copyResetTimer) window.clearTimeout(copyResetTimer);
      copyResetTimer = window.setTimeout(() => {
        logsCopied = false;
      }, 2000);
    } catch {
      // 剪贴板权限受限时静默保留文本可选与日志目录入口
    }
  }
</script>

<div class="flex min-h-0 flex-1 flex-col" data-testid="installer-uninstall-done">
  <div class="my-auto flex flex-col gap-2.5 py-1">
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
          <h2 class="text-[19px] font-bold tracking-tight" style:color="var(--text-primary)">
            {finishError ? "卸载遇到异常" : "Submixr 已卸载"}
          </h2>
          <p class="mt-0.5 text-[length:var(--text-xs)] break-words" style:color="var(--text-secondary)">
            {finishError ?? successDescription}
          </p>
        </div>
      </div>
    </section>

    {#if finishWarning}
      <div
        class="wiz-surface flex items-start gap-2.5 px-3.5 py-2.5 text-[length:var(--text-xs)] leading-relaxed notice-warn notice-warn-text"
        role="status"
      >
        <UiIcon name="warning" size={14} class="mt-0.5 shrink-0" />
        <div class="min-w-0 flex-1 break-words">{finishWarning}</div>
      </div>
    {/if}

    {#if logs.length > 0 || finishWarning || finishError}
      <div class="flex flex-col gap-2">
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            aria-expanded={showLogs}
            onclick={() => (showLogs = !showLogs)}
          >
            <UiIcon
              name="chevron-down"
              size={12}
              class="transition-transform duration-150 {showLogs ? 'rotate-180' : ''}"
            />
            <span>{showLogs ? "收起卸载日志" : `查看卸载日志 (${logs.length})`}</span>
          </button>
          {#if logs.length > 0}
            <button type="button" class="btn btn-secondary btn-sm" onclick={copyLogs}>
              <UiIcon name={logsCopied ? "check" : "copy"} size={12} />
              <span>{logsCopied ? "已复制日志" : "复制日志"}</span>
            </button>
          {/if}
          {#if onOpenLogDir}
            <button type="button" class="btn btn-secondary btn-sm" onclick={onOpenLogDir}>
              <UiIcon name="folder" size={12} />
              <span>打开日志文件夹</span>
            </button>
          {/if}
        </div>

        {#if showLogs}
          <div
            class="wiz-surface max-h-[120px] overflow-y-auto px-3.5 py-2 font-mono text-[length:var(--text-2xs)] leading-relaxed select-text"
            style:color="var(--text-secondary)"
          >
            {#if logs.length === 0}
              <div>暂无卸载日志记录</div>
            {:else}
              {#each logs as line, i (i)}
                <div class="break-all" class:wiz-log-error={isErrorLogLine(line)}>{line}</div>
              {/each}
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </div>
</div>
