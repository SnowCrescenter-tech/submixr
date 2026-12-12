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
  const gainPct = $derived(Math.round(Math.max(0, Math.min(1, dev.gain)) * 100));
</script>

<div
  class="target-row"
  class:target-row-selected={dev.checked && dev.online}
  class:target-row-offline={dev.checked && !dev.online}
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
          <span>已断开 · 等待重连</span>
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
            style:--range-pct={`${gainPct}%`}
            oninput={(e) => onTargetGainInput(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            onchange={(e) => onTargetGainCommit(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            class="rng min-w-0 flex-1"
            aria-label="{dev.label} 独立输出音量"
          />
          <span class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {gainPct}%
          </span>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          <span class="tnum">实际输出：{dev.online ? `${effectivePct}%` : "已断开"}</span>

          {#if desiredCount >= 2}
            <div class="flex items-center gap-1.5">
              <span>延迟微调</span>
              <div class="delay-stepper">
                <button
                  type="button"
                  class="delay-step-btn"
                  onclick={() => onStepDelay(dev.endpoint_id, dev.delay_ms, -5)}
                >
                  -5ms
                </button>
                <span class="delay-step-val tnum">
                  {dev.delay_ms > 0 ? `+${dev.delay_ms}ms` : `${dev.delay_ms}ms`}
                </span>
                <button
                  type="button"
                  class="delay-step-btn"
                  onclick={() => onStepDelay(dev.endpoint_id, dev.delay_ms, 5)}
                >
                  +5ms
                </button>
              </div>
            </div>
          {/if}
        </div>
      </div>
    {/if}
  {/if}
</div>

<style>
  .target-row-offline {
    border-color: var(--border-warn);
    background: var(--color-warning-soft);
    box-shadow: none;
  }

  .delay-stepper {
    display: inline-flex;
    align-items: center;
    height: 24px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-xs);
    background: var(--surface-control);
    overflow: hidden;
  }

  .delay-step-btn {
    height: 100%;
    padding: 0 7px;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple);
  }
  .delay-step-btn:hover {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }
  .delay-step-val {
    min-width: 44px;
    padding: 0 6px;
    border-left: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
    text-align: center;
    font-size: var(--text-2xs);
    font-weight: 600;
    color: var(--text-primary);
    line-height: 22px;
  }
</style>
