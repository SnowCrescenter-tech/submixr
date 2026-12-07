<script lang="ts">
  /**
   * 应用详情页 · 单个物理输出设备勾选行（含离线态标牌、独立分路音量滑块与延迟微调）。
   */
  import DeviceIcon from "../icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";
  import UiIcon from "../icons/UiIcon.svelte";

  export interface DisplayDeviceRow {
    endpoint_id: string;
    label: string;
    online: boolean;
    isDefault: boolean;
    checked: boolean;
    gain: number;
    delay_ms: number;
    isFallbackActive: boolean;
  }

  interface Props {
    dev: DisplayDeviceRow;
    sessionVolume: number;
    sessionMuted: boolean;
    desiredCount: number;
    busy: boolean;
    pidZero: boolean;
    mirrorRole?: "primary" | "secondary" | null;
    onToggleDevice: (epId: string) => void;
    onTargetGainInput: (epId: string, v: number) => void;
    onTargetGainCommit: (epId: string, v: number) => void;
    onStepDelay: (epId: string, curDelay: number, delta: number) => void;
  }

  let {
    dev,
    sessionVolume,
    sessionMuted,
    desiredCount,
    busy,
    pidZero,
    mirrorRole = null,
    onToggleDevice,
    onTargetGainInput,
    onTargetGainCommit,
    onStepDelay,
  }: Props = $props();

  const effectivePct = $derived(Math.round((sessionMuted ? 0 : sessionVolume) * dev.gain * 100));
</script>

<div
  class="target-row"
  class:target-row-selected={dev.checked}
  data-testid="detail-device-{dev.endpoint_id}"
>
  <label class="flex cursor-pointer items-center justify-between gap-2.5">
    <div class="flex min-w-0 flex-1 items-center gap-2.5">
      <input
        type="checkbox"
        class="cbx"
        checked={dev.checked}
        disabled={busy || pidZero}
        onchange={(e) => {
          (e.currentTarget as HTMLInputElement).checked = dev.checked;
          onToggleDevice(dev.endpoint_id);
        }}
      />
      <DeviceIcon kind={inferDeviceKind(dev.label)} size={14} />
      <span class="truncate text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
        {dev.label}
      </span>
    </div>

    <div class="flex shrink-0 items-center gap-1.5">
      {#if dev.isDefault}
        <span class="chip chip-neutral">系统默认</span>
      {/if}
      {#if dev.isFallbackActive}
        <span class="chip chip-warning">回退生效中</span>
      {/if}
      {#if !dev.online}
        <span class="chip chip-warning">
          <UiIcon name="link-off" size={10} />
          <span>已断开</span>
        </span>
      {:else if dev.checked}
        {#if mirrorRole === "primary"}
          <span class="chip chip-accent">原生直出</span>
        {:else if mirrorRole === "secondary"}
          <span class="chip chip-success">镜像输出</span>
        {:else}
          <span class="chip chip-success">输出中</span>
        {/if}
      {/if}
    </div>
  </label>

  {#if dev.checked}
    {#if mirrorRole === "primary"}
      <div
        class="mt-2 border-t pt-2 pl-6 text-[length:var(--text-2xs)]"
        style:border-color="var(--border-subtle)"
        style:color="var(--text-tertiary)"
      >
        正在该设备原生直出（由上方应用总音量直接控制，Submixr 从此设备实时拷贝声音至其余镜像副设备）
      </div>
    {:else}
      <div
        class="mt-2.5 flex flex-col gap-1.5 border-t pt-2 pl-6"
        style:border-color="var(--border-subtle)"
      >
        <div class="flex items-center gap-2.5">
          <span class="w-16 shrink-0 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            分路音量
          </span>
          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            value={dev.gain}
            disabled={!dev.online && desiredCount <= 1}
            oninput={(e) => onTargetGainInput(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            onchange={(e) => onTargetGainCommit(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            class="rng min-w-0 flex-1"
            aria-label="{dev.label} 独立输出音量"
          />
          <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {Math.round(dev.gain * 100)}%
          </span>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          <span class="tnum">实际输出：{effectivePct}%</span>

          {#if desiredCount >= 2}
            <div class="flex items-center gap-1">
              <span>延迟微调</span>
              <button
                type="button"
                class="btn btn-secondary btn-sm h-5 px-1.5"
                onclick={() => onStepDelay(dev.endpoint_id, dev.delay_ms, -5)}
              >
                -5ms
              </button>
              <span class="tnum w-12 text-center font-medium" style:color="var(--text-secondary)">
                {dev.delay_ms > 0 ? `+${dev.delay_ms}` : dev.delay_ms} ms
              </span>
              <button
                type="button"
                class="btn btn-secondary btn-sm h-5 px-1.5"
                onclick={() => onStepDelay(dev.endpoint_id, dev.delay_ms, 5)}
              >
                +5ms
              </button>
            </div>
          {/if}
        </div>
      </div>
    {/if}
  {/if}
</div>
