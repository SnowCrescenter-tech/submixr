<script lang="ts">
  /**
   * 安装 / 卸载共用的进度条与实时滚动日志视图。
   */
  import { tick } from "svelte";
  import { isErrorLogLine } from "../../lib/installer-runner";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    mode: "install" | "uninstall";
    percent: number;
    stepTitle: string;
    currentMsg: string;
    logs: string[];
  }

  let { mode, percent, stepTitle, currentMsg, logs }: Props = $props();
  let logBoxEl: HTMLElement | undefined = $state();
  const safePercent = $derived(
    Math.max(0, Math.min(100, Number.isFinite(percent) ? Math.round(percent) : 0)),
  );

  $effect(() => {
    void logs.length;
    void tick().then(() => {
      if (logBoxEl) logBoxEl.scrollTop = logBoxEl.scrollHeight;
    });
  });
</script>

<div
  class="flex min-h-0 flex-1 flex-col gap-3.5 py-1"
  data-testid={mode === "install" ? "installer-step-progress" : undefined}
>
  <section class="wiz-surface p-5">
    <div class="flex items-center justify-between gap-3">
      <span
        class="min-w-0 truncate text-[length:var(--text-md)] font-semibold"
        style:color="var(--text-primary)"
        title={stepTitle}
        aria-live="polite"
      >
        {stepTitle}
      </span>
      <span class="tnum shrink-0 text-[length:var(--text-lg)] font-bold" style:color="var(--color-accent-text)">
        {safePercent}%
      </span>
    </div>

    <progress class="sr-only" value={safePercent} max="100" aria-label={stepTitle}></progress>
    <div class="progress-track mt-3.5" aria-hidden="true">
      <div class="progress-fill" style:transform={`scaleX(${safePercent / 100})`}></div>
    </div>

    <p
      class="mt-3 truncate text-[length:var(--text-xs)]"
      style:color="var(--text-secondary)"
      title={currentMsg}
    >
      {currentMsg}
    </p>
  </section>

  {#if mode === "install"}
    <section class="wiz-surface flex min-h-0 flex-1 flex-col overflow-hidden p-4">
      <div class="mb-2 flex items-center justify-between">
        <div class="flex items-center gap-2">
          <UiIcon name="terminal" size={14} class="text-[var(--text-tertiary)]" />
          <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
            安装详情
          </span>
        </div>
        <span class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {logs.length} 条
        </span>
      </div>

      <div
        bind:this={logBoxEl}
        class="min-h-0 flex-1 overflow-y-auto rounded-lg p-3 font-mono text-[12px] leading-relaxed"
        style:background="var(--installer-surface-soft)"
        style:color="var(--text-secondary)"
      >
        {#if logs.length === 0}
          <div style:color="var(--text-tertiary)">正在启动安装工作线程…</div>
        {:else}
          {#each logs as line, i (i)}
            <div class="break-all" class:wiz-log-error={isErrorLogLine(line)}>{line}</div>
          {/each}
        {/if}
      </div>
    </section>
  {:else if logs.length > 0}
    <section
      bind:this={logBoxEl}
      class="wiz-surface min-h-0 flex-1 overflow-y-auto p-4 font-mono text-[12px] leading-relaxed"
      style:color="var(--text-secondary)"
    >
      {#each logs as line, i (i)}
        <div class="break-all" class:wiz-log-error={isErrorLogLine(line)}>{line}</div>
      {/each}
    </section>
  {/if}
</div>
