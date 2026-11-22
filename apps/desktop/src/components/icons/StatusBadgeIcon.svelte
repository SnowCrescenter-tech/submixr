<script lang="ts">
  /**
   * 音频状态微矢量图标（源自 submixr-tray-idle / active / muted / heal 24x24 规范）。
   */
  interface Props {
    status?: "idle" | "active" | "muted" | "heal";
    size?: number;
    class?: string;
  }

  let { status = "idle", size = 15, class: className = "" }: Props = $props();
</script>

<svg
  viewBox="0 0 24 24"
  width={size}
  height={size}
  class="shrink-0 {className}"
  fill="none"
  aria-hidden="true"
>
  {#if status === "active"}
    <path
      d="M 3.5,12 C 9.5,12 10.5,18 19,18"
      stroke="var(--color-accent-hover)"
      stroke-opacity="0.65"
      stroke-width="2.6"
      stroke-linecap="round"
    />
    <path
      d="M 3.5,12 C 9.5,12 10.5,6 19,6"
      stroke="var(--color-accent-hover)"
      stroke-width="2.6"
      stroke-linecap="round"
    />
    <circle cx="19" cy="12" r="2.1" fill="var(--color-success)" />
  {:else if status === "muted"}
    <path
      d="M 3.5,12 C 9.5,12 10.5,18 19,18"
      stroke="currentColor"
      stroke-opacity="0.28"
      stroke-width="2.5"
      stroke-linecap="round"
    />
    <path
      d="M 3.5,12 C 9.5,12 10.5,6 19,6"
      stroke="currentColor"
      stroke-opacity="0.45"
      stroke-width="2.5"
      stroke-linecap="round"
    />
    <circle cx="19" cy="12" r="1.5" fill="currentColor" fill-opacity="0.35" />
    <path d="M 4.5,4.5 L 19.5,19.5" stroke="var(--color-danger)" stroke-width="2.2" stroke-linecap="round" />
  {:else if status === "heal"}
    <path
      d="M 3.5,12 C 9.5,12 10.5,18 18.5,18"
      stroke="currentColor"
      stroke-opacity="0.35"
      stroke-width="2.5"
      stroke-linecap="round"
      stroke-dasharray="2.5 3.5"
    />
    <path
      d="M 3.5,12 C 9.5,12 10.5,6 19,6"
      stroke="currentColor"
      stroke-width="2.6"
      stroke-linecap="round"
    />
    <circle cx="19" cy="12" r="2.2" fill="var(--color-warning)" />
  {:else}
    <path
      d="M 3.5,12 C 9.5,12 10.5,18 19,18"
      stroke="currentColor"
      stroke-opacity="0.48"
      stroke-width="2.6"
      stroke-linecap="round"
    />
    <path
      d="M 3.5,12 C 9.5,12 10.5,6 19,6"
      stroke="currentColor"
      stroke-width="2.6"
      stroke-linecap="round"
    />
    <circle cx="19" cy="12" r="1.65" fill="currentColor" fill-opacity="0.85" />
  {/if}
</svg>
