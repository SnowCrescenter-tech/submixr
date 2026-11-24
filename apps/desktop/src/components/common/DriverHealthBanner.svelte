<script lang="ts">
  /**
   * 虚拟音频驱动异常告警横幅，内置「一键修复」/「重试连接」与「前往设置」操作。
   */
  import type { VirtualAudioStatus } from "../../lib/api";
  import { summarizeDriverStatus } from "../../lib/domain/driverHealth";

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
  class="flex flex-wrap items-center justify-between gap-3 rounded-lg px-3 py-2.5 text-[length:var(--text-xs)] leading-relaxed notice-danger notice-danger-text"
  data-testid="detail-virtual-banner"
>
  <span class="min-w-0 flex-1">{summary.compactBannerText}</span>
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
