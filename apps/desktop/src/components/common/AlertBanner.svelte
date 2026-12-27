<script lang="ts">
  /**
   * 通用状态与告警提示横幅：支持标准 `.alert-banner` 与紧凑 `.notice-*` 两种外观。
   */
  import type { Snippet } from "svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  export type BannerKind = "info" | "ok" | "warn" | "danger";

  interface Props {
    kind?: BannerKind;
    variant?: "banner" | "notice";
    text: string;
    role?: "status" | "alert";
    testId?: string;
    extraClass?: string;
    clampTwoLines?: boolean;
    dismissLabel?: string;
    onDismiss?: () => void;
    actions?: Snippet;
  }

  let {
    kind = "info",
    variant = "banner",
    text,
    role = "status",
    testId,
    extraClass = "",
    clampTwoLines = false,
    dismissLabel = "关闭提示",
    onDismiss,
    actions,
  }: Props = $props();

  const noticeClass = $derived(
    kind === "ok"
      ? "notice-ok notice-ok-text"
      : kind === "warn"
        ? "notice-warn notice-warn-text"
        : kind === "danger"
          ? "notice-danger notice-danger-text"
          : "notice-info notice-info-text",
  );

  const iconName = $derived(
    kind === "ok" ? "check" : kind === "warn" || kind === "danger" ? "warning" : "info",
  );

  const rootClass = $derived(
    variant === "banner"
      ? `alert-banner alert-banner-${kind} ${extraClass}`
      : `flex items-start justify-between gap-2 rounded-lg border px-2.5 py-2 text-[length:var(--text-xs)] ${noticeClass} ${extraClass}`,
  );
</script>

<div class={rootClass} {role} data-testid={testId}>
  <span class="mt-0.5 inline-flex shrink-0" aria-hidden="true">
    <UiIcon name={iconName} size={13} />
  </span>
  <span class="min-w-0 flex-1 break-words {clampTwoLines ? 'line-clamp-2' : ''}" title={clampTwoLines ? text : undefined}>{text}</span>
  {#if actions}
    <div class="flex shrink-0 items-center gap-1.5">
      {@render actions()}
    </div>
  {/if}
  {#if onDismiss}
    <button
      type="button"
      class="btn btn-ghost btn-icon h-6 w-6 shrink-0 opacity-80 hover:opacity-100"
      aria-label={dismissLabel}
      onclick={onDismiss}
    >
      <UiIcon name="close" size={12} />
    </button>
  {/if}
</div>
