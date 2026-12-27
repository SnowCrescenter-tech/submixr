<script lang="ts">
  /**
   * 虚拟音频驱动异常告警横幅，内置「一键修复」/「重试连接」与「前往设置」操作。
   */
  import type { VirtualAudioStatus } from "../../lib/api";
  import { summarizeDriverStatus } from "../../lib/domain/driverHealth";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    virtualStatus: VirtualAudioStatus;
    busy?: boolean;
    onRepair: () => void;
    onRetry: () => void;
    onGoSettings: () => void;
  }

  let {
    virtualStatus,
    busy = false,
    onRepair,
    onRetry,
    onGoSettings,
  }: Props = $props();

  const summary = $derived(summarizeDriverStatus(virtualStatus, null));
</script>

<div
  class="flex flex-wrap items-center justify-between gap-2.5 rounded-lg border px-3 py-2 text-[length:var(--text-xs)] leading-relaxed notice-danger notice-danger-text"
  role="alert"
  data-testid="detail-virtual-banner"
>
  <div class="flex min-w-0 flex-1 items-start gap-2">
    <span class="mt-0.5 inline-flex shrink-0" aria-hidden="true">
      <UiIcon name="warning" size={14} />
    </span>
    <span class="min-w-0 flex-1">{summary.compactBannerText}</span>
  </div>
  <div class="flex shrink-0 items-center gap-1.5">
    {#if virtualStatus.repairable}
      <button
        type="button"
        class="btn btn-primary btn-sm"
        disabled={busy}
        data-testid="detail-repair-driver-btn"
        onclick={onRepair}
      >
        {busy ? "修复中…" : "一键修复"}
      </button>
    {:else}
      <button
        type="button"
        class="btn btn-secondary btn-sm"
        disabled={busy}
        data-testid="detail-retry-virt-btn"
        onclick={onRetry}
      >
        重试连接
      </button>
    {/if}
    <button type="button" class="btn btn-secondary btn-sm" onclick={onGoSettings}>
      前往设置
    </button>
  </div>
</div>
