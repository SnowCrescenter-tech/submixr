<script lang="ts">
  /**
   * 托盘浮窗 · 蓝牙接收精简状态卡（仅在蓝牙接收激活或存在活跃连接时按需展示）。
   */
  import type { AppRow, BluetoothSinkStatus } from "../../lib/api";
  import { bluetoothIssue, isCurrentSource } from "../../lib/domain/bluetoothSource";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    btStatus: BluetoothSinkStatus;
    busy: boolean;
    outputDeviceName?: string;
    session: AppRow | null;
    onVolume: (hash: number, value: number) => void;
    onVolumeCommit: (hash: number, value: number) => void;
    onMute: (hash: number, muted: boolean) => void;
    onDisconnectOrStop: () => void;
    onOpenBluetoothPage: () => void;
  }

  let {
    btStatus,
    busy,
    outputDeviceName = "",
    session,
    onVolume,
    onVolumeCommit,
    onMute,
    onDisconnectOrStop,
    onOpenBluetoothPage,
  }: Props = $props();

  const isStreaming = $derived(btStatus.overall_state === "streaming");
  const isConnecting = $derived(btStatus.overall_state === "connecting");
  const isUnavailable = $derived(btStatus.overall_state === "unavailable");
  const isError = $derived(btStatus.overall_state === "error");
  const issue = $derived(bluetoothIssue(btStatus));
  const outputLabel = $derived(btStatus.render_endpoint_id
    ? session ? "实际输出未列入物理设备" : `实际输出：${outputDeviceName || "未列出"}`
    : `系统默认：${outputDeviceName || "未列出"}`);
</script>

<section class="card p-3" data-testid="popover-bluetooth-card">
  <div class="flex items-center justify-between gap-2">
    <div class="flex min-w-0 items-center gap-2">
      <span
        class="flex h-6 w-6 shrink-0 items-center justify-center rounded-md"
        style:background={isStreaming
          ? "var(--color-success-soft, var(--color-accent-softer))"
          : isUnavailable || isError
            ? "var(--color-warning-soft)"
            : "var(--color-accent-softer)"}
        style:color={isStreaming
          ? "var(--color-success-text)"
          : isUnavailable || isError
            ? "var(--color-warning-text)"
            : "var(--color-accent-text)"}
      >
        <UiIcon name="bluetooth" size={13} />
      </span>
      <div class="min-w-0">
        <div class="flex items-center gap-1.5">
          <span
            class="truncate text-[length:var(--text-xs)] font-semibold"
            style:color="var(--text-primary)"
            title={isStreaming && btStatus.connected_device_name ? btStatus.connected_device_name : undefined}
          >
            {#if isStreaming && btStatus.connected_device_name}
              {btStatus.connected_device_name}
            {:else if isConnecting}
              正在连接蓝牙设备…
            {:else if isUnavailable}
              蓝牙适配器离线
            {:else if isError}
              蓝牙接收异常
            {:else}
              蓝牙接收待命
            {/if}
          </span>
          {#if isStreaming}
            <span class="chip chip-success shrink-0">已连接</span>
          {:else if btStatus.adapter.discoverable && btStatus.adapter.discoverable_remaining_secs > 0}
            <span class="tnum chip chip-accent shrink-0">可发现 {btStatus.adapter.discoverable_remaining_secs}s</span>
          {/if}
        </div>
        <p
          class="truncate text-[length:var(--text-2xs)]"
          style:color="var(--text-tertiary)"
          title={isStreaming ? outputLabel : issue || btStatus.last_error || undefined}
        >
          {#if isStreaming}
            {outputLabel}
          {:else if isUnavailable || isError || (!isConnecting && btStatus.last_error)}
            {issue || btStatus.last_error}
          {:else}
            本机：{btStatus.adapter.local_name || "等待设备连入"}
          {/if}
        </p>
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-1">
      {#if btStatus.active || isStreaming || isConnecting}
      <button
        type="button"
        class="btn btn-ghost btn-xs"
        disabled={busy}
        data-testid="popover-bt-action-btn"
        onclick={onDisconnectOrStop}
      >
        {isStreaming ? "断开" : isConnecting ? "取消" : "停用"}
      </button>
      {/if}
      <button
        type="button"
        class="btn btn-secondary btn-xs"
        data-testid="popover-bt-open-btn"
        onclick={onOpenBluetoothPage}
      >
        管理
      </button>
    </div>
  </div>
  {#if isCurrentSource(session, btStatus)}
    {@const source = session}
    <div class="mt-2">
      <VolumeMeterRow
        source={{ session: source.hash }}
        value={source.session_volume}
        muted={source.session_muted}
        compact small tier="app"
        ariaLabel={`${source.display_name} 蓝牙音量`}
        muteAriaLabel={source.session_muted ? "取消蓝牙静音" : "蓝牙静音"}
        onInput={(v) => onVolume(source.hash, v)}
        onCommit={(v) => onVolumeCommit(source.hash, v)}
        onToggleMute={() => onMute(source.hash, !source.session_muted)}
      />
    </div>
  {/if}
</section>
