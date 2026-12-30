<script lang="ts">
  /**
   * 静音按钮 + 响度融合滑块 + 百分比数值标准控制行。
   */
  import MeterSlider, { type MeterSliderTier } from "../MeterSlider.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    source: "output" | "mic" | "none" | { session: number };
    value: number;
    muted: boolean;
    disabled?: boolean;
    tone?: "output" | "mic";
    tier?: MeterSliderTier;
    wheelEnabled?: boolean;
    iconKind?: "volume" | "mic";
    compact?: boolean;
    small?: boolean;
    mutedLabel?: string;
    disabledLabel?: string;
    labelSecondary?: boolean;
    ariaLabel: string;
    testId?: string;
    muteTitle?: string;
    muteAriaLabel: string;
    onToggleMute: (e: MouseEvent) => void;
    onInput: (value: number) => void;
    onCommit?: (value: number) => void;
  }

  let {
    source,
    value,
    muted,
    disabled = false,
    tone = "output",
    tier = "primary",
    wheelEnabled = false,
    iconKind = "volume",
    compact = false,
    small = false,
    mutedLabel = "静音",
    disabledLabel,
    labelSecondary = false,
    ariaLabel,
    testId,
    muteTitle,
    muteAriaLabel,
    onToggleMute,
    onInput,
    onCommit,
  }: Props = $props();

  const iconName = $derived(
    iconKind === "mic" ? (muted ? "mic-off" : "mic-on") : muted ? "volume-off" : "volume-on",
  );
  const safePct = $derived(
    Math.round(Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0)) * 100),
  );
</script>

<div class="flex items-center {small ? 'gap-1.5' : 'gap-2'}">
  <button
    type="button"
    class="btn btn-ghost btn-icon {small ? 'h-6 w-6' : 'h-7 w-7'}"
    class:mute-active={!disabled && muted}
    onclick={onToggleMute}
    {disabled}
    title={muteTitle}
    aria-label={muteAriaLabel}
    aria-pressed={muted}
  >
    <UiIcon name={iconName} size={small ? 12 : 14} />
  </button>

  <div class="min-w-0 flex-1">
    <MeterSlider
      {source}
      {value}
      {muted}
      {disabled}
      {tone}
      {tier}
      {wheelEnabled}
      {compact}
      {ariaLabel}
      {testId}
      {onInput}
      {onCommit}
    />
  </div>

  <span
    class="tnum w-[var(--volume-value-width,2.75rem)] shrink-0 text-right {labelSecondary ? 'font-medium' : 'font-semibold'} {small
      ? 'text-[length:var(--text-2xs)]'
      : 'text-[length:var(--text-xs)]'}"
    style:color={disabled
      ? "var(--text-tertiary)"
      : muted
        ? "var(--text-tertiary)"
        : labelSecondary
          ? "var(--text-secondary)"
          : "var(--text-primary)"}
  >
    {disabled && disabledLabel ? disabledLabel : muted ? mutedLabel : `${safePct}%`}
  </span>
</div>
