<script lang="ts">
  /**
   * 托盘浮窗 · 蓝牙接收精简状态卡（仅在蓝牙接收激活或存在活跃连接时按需展示）。
   */
  import type { BluetoothSinkStatus } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    btStatus: BluetoothSinkStatus;
    busy: boolean;
    onDisconnectOrStop: () => void;
    onOpenBluetoothPage: () => void;
  }

  let { btStatus, busy, onDisconnectOrStop, onOpenBluetoothPage }: Props = $props();

  const isStreaming = $derived(btStatus.overall_state === "streaming");
  const isConnecting = $derived(btStatus.overall_state === "connecting");
</script>

<section class="card p-3" data-testid="popover-bluetooth-card">
  <div class="flex items-center justify-between gap-2">
    <div class="flex min-w-0 items-center gap-2">
      <span
        class="flex h-6 w-6 shrink-0 items-center justify-center rounded-md"
        style:background={isStreaming ? "var(--color-success-soft, var(--color-accent-softer))" : "var(--color-accent-softer)"}
        style:color={isStreaming ? "var(--color-success)" : "var(--color-accent-text)"}
      >
        <UiIcon name="bluetooth" size={13} />
      </span>
      <div class="min-w-0">
        <div class="flex items-center gap-1.5">
          <span class="truncate text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {#if isStreaming && btStatus.connected_device_name}
              {btStatus.connected_device_name}
            {:else if isConnecting}
              正在连接蓝牙设备...
            {:else}
              蓝牙接收待命
            {/if}
          </span>
          {#if isStreaming}
            <span class="chip chip-success">播放中</span>
          {:else if btStatus.adapter.discoverable_remaining_secs > 0}
            <span class="tnum chip chip-accent">{btStatus.adapter.discoverable_remaining_secs}s</span>
          {/if}
        </div>
        <p class="truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {isStreaming ? "正通过电脑默认输出播放" : `本机：${btStatus.adapter.local_name || "等待设备连入"}`}
        </p>
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-1">
      <button
        type="button"
        class="btn btn-ghost px-2 py-1 text-[length:var(--text-2xs)]"
        disabled={busy}
        data-testid="popover-bt-action-btn"
        onclick={onDisconnectOrStop}
      >
        {isStreaming ? "断开" : "停用"}
      </button>
      <button
        type="button"
        class="btn btn-secondary px-2 py-1 text-[length:var(--text-2xs)]"
        data-testid="popover-bt-open-btn"
        onclick={onOpenBluetoothPage}
      >
        管理
      </button>
    </div>
  </div>
</section>
