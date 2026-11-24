<script lang="ts">
  /**
   * 托盘浮窗 · 物理麦克风选择、集成 AI 降噪直连开关与响度控制卡。
   */
  import type { MicChainStatus, PhysicalDevice, SystemAudioSupport } from "../../lib/api";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
  import SelectMenu, { type SelectOption } from "../SelectMenu.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    inputs: PhysicalDevice[];
    defInId: string | null;
    inVolume: number;
    inMuted: boolean;
    denoiseOn: boolean;
    denoiseMix: number;
    micChain: MicChainStatus | null;
    sysAudio: SystemAudioSupport | null;
    busy: boolean;
    onPickDefaultIn: (id: string) => void;
    onToggleDenoise: () => void;
    onToggleInMute: () => void;
    onInVolChange: (v: number) => void;
  }

  let {
    inputs,
    defInId,
    inVolume,
    inMuted,
    denoiseOn,
    denoiseMix,
    micChain,
    sysAudio,
    busy,
    onPickDefaultIn,
    onToggleDenoise,
    onToggleInMute,
    onInVolChange,
  }: Props = $props();

  const inputOptions: SelectOption[] = $derived(
    inputs.map((i) => ({
      value: i.endpoint_id,
      label: i.friendly_name,
      iconKind: inferDeviceKind(i.friendly_name),
      badge: i.is_default ? "系统默认" : undefined,
    })),
  );
</script>

<section class="card p-3" data-testid="popover-mic-card">
  <div class="mb-2 flex h-7 items-center justify-between gap-2">
    <div class="flex min-w-0 items-center gap-1.5">
      <UiIcon name="mic-on" size={14} class="text-[var(--color-info-text)]" />
      <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
        麦克风输入
      </span>
    </div>

    <div class="flex items-center gap-1.5" data-testid="mic-denoise-control">
      <span
        class="text-[length:var(--text-2xs)] font-medium"
        style:color={denoiseOn ? "var(--color-success-text)" : "var(--text-tertiary)"}
      >
        AI 降噪 {denoiseOn ? `${denoiseMix}%` : "关闭"}
      </span>
      <button
        type="button"
        class="swx swx-glow"
        role="switch"
        aria-checked={denoiseOn}
        aria-label="切换麦克风 AI 降噪"
        data-testid="popover-denoise-switch"
        onclick={onToggleDenoise}
      ></button>
    </div>
  </div>

  <SelectMenu
    options={inputOptions}
    value={defInId}
    disabled={!sysAudio?.available || inputs.length === 0}
    placeholder="未检测到物理麦克风"
    ariaLabel="选择默认物理麦克风"
    testId="mic-device-select"
    onSelect={onPickDefaultIn}
  />

  <div class="mt-2.5">
    <VolumeMeterRow
      source="mic"
      iconKind="mic"
      value={inVolume}
      muted={inMuted}
      disabled={!defInId || busy}
      tone="mic"
      ariaLabel="麦克风增益与实时响度"
      testId="meter-slider-mic"
      muteTitle={inMuted ? "取消静音" : "静音麦克风"}
      muteAriaLabel={inMuted ? "取消麦克风静音" : "静音麦克风"}
      onToggleMute={onToggleInMute}
      onInput={onInVolChange}
    />
  </div>

  {#if denoiseOn && micChain && !micChain.running && micChain.reason}
    <p class="mt-1.5 text-[length:var(--text-2xs)] notice-warn-text">
      {micChain.reason}
    </p>
  {/if}
</section>
