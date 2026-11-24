<script lang="ts">
  /**
   * 托盘浮窗 · 物理音频输出设备选择、默认输出确认与响度融合控制卡。
   */
  import type { PhysicalDevice, SystemAudioSupport } from "../../lib/api";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
  import SelectMenu, { type SelectOption } from "../SelectMenu.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    outputs: PhysicalDevice[];
    systemDefaultOutId: string | null;
    selectedOutId: string | null;
    outVolume: number;
    outMuted: boolean;
    sysAudio: SystemAudioSupport | null;
    busy: boolean;
    onPreviewSelectOut: (id: string) => void;
    onConfirmSetDefaultOut: () => void;
    onToggleOutMute: () => void;
    onOutVolChange: (v: number) => void;
    onOutVolCommit: (v: number) => void;
  }

  let {
    outputs,
    systemDefaultOutId,
    selectedOutId,
    outVolume,
    outMuted,
    sysAudio,
    busy,
    onPreviewSelectOut,
    onConfirmSetDefaultOut,
    onToggleOutMute,
    onOutVolChange,
    onOutVolCommit,
  }: Props = $props();

  const selectedOutIsSystemDefault = $derived(
    Boolean(selectedOutId && systemDefaultOutId && selectedOutId === systemDefaultOutId),
  );

  const outputOptions: SelectOption[] = $derived(
    outputs.map((o) => ({
      value: o.endpoint_id,
      label: o.friendly_name,
      iconKind: inferDeviceKind(o.friendly_name),
      badge: o.endpoint_id === systemDefaultOutId ? "系统默认" : undefined,
    })),
  );
</script>

<section class="card p-3" data-testid="popover-output-card">
  <div class="mb-2 flex h-7 items-center justify-between gap-2">
    <div class="flex min-w-0 items-center gap-1.5">
      <UiIcon name="volume-on" size={14} class="text-[var(--color-accent-text)]" />
      <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
        音频输出
      </span>
    </div>

    <button
      type="button"
      class="default-action-btn {selectedOutIsSystemDefault ? 'is-default' : 'is-action'}"
      disabled={!selectedOutId || selectedOutIsSystemDefault || busy}
      data-testid="btn-set-default-out"
      onclick={onConfirmSetDefaultOut}
      title={selectedOutIsSystemDefault
        ? "当前展示设备已是系统默认输出"
        : "将该设备设为 Windows 系统默认输出设备"}
    >
      {#if selectedOutIsSystemDefault}
        <UiIcon name="check" size={11} />
        <span>当前默认</span>
      {:else}
        <span>设为默认</span>
      {/if}
    </button>
  </div>

  <SelectMenu
    options={outputOptions}
    value={selectedOutId}
    disabled={!sysAudio?.available || outputs.length === 0}
    placeholder="未检测到物理输出设备"
    ariaLabel="选择要控制或设为默认的输出设备"
    testId="output-device-select"
    onSelect={onPreviewSelectOut}
  />

  <div class="mt-2.5">
    <VolumeMeterRow
      source="output"
      value={outVolume}
      muted={outMuted}
      disabled={!selectedOutId}
      tone="output"
      ariaLabel="设备输出音量与实时响度"
      testId="meter-slider-output"
      muteTitle={outMuted ? "取消静音" : "静音"}
      muteAriaLabel={outMuted ? "取消所选输出静音" : "静音所选输出"}
      onToggleMute={onToggleOutMute}
      onInput={onOutVolChange}
      onCommit={onOutVolCommit}
    />
  </div>
</section>

<style>
  /* 严格锁定「当前默认」与「设为默认」同一 26px 高度与盒子模型，消除切换设备时的布局跳变 */
  .default-action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 26px;
    padding: 0 10px;
    border: 1px solid transparent;
    border-radius: var(--radius-pill);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1;
    white-space: nowrap;
    box-sizing: border-box;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      transform var(--dur-instant) ease-out;
  }

  .default-action-btn.is-default {
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
    cursor: default;
  }

  .default-action-btn.is-action {
    background: var(--color-accent-fill);
    color: var(--text-on-accent);
    cursor: pointer;
  }
  .default-action-btn.is-action:hover:not(:disabled) {
    background: var(--color-accent-fill-hover);
  }
  .default-action-btn.is-action:active:not(:disabled) {
    background: var(--color-accent-fill-pressed);
    transform: scale(0.97);
  }
  .default-action-btn.is-action:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .default-action-btn:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring);
  }
</style>
