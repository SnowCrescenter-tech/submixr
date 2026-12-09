<script lang="ts">
  /**
   * SF 柔和双色调设备图标（来自 submixr_apple_svg.html ui-headphones/speaker/earbuds/usb-dac/display/virtual-stream）。
   * 填充与强调色均绑定设计令牌以自适应双色主题。
   */
  import type { DeviceKind } from "./deviceKind";

  interface Props {
    kind?: DeviceKind;
    size?: number;
    class?: string;
  }

  let { kind = "speaker", size = 16, class: className = "" }: Props = $props();
</script>

<svg
  viewBox="0 0 24 24"
  width={size}
  height={size}
  class="shrink-0 {className}"
  fill="none"
  aria-hidden="true"
>
  {#if kind === "headphones"}
    <rect x="3" y="13" width="4.2" height="7" rx="2.1" fill="var(--color-accent)" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
    <rect x="16.8" y="13" width="4.2" height="7" rx="2.1" fill="var(--color-accent)" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
    <path d="M 4.5,13.5 V 12 A 7.5,7.5 0 0 1 19.5,12 V 13.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
  {:else if kind === "earbuds"}
    <path
      d="M 6.5,5.5 A 3.5,3.5 0 0 1 10,9 V 17.5 A 1.5,1.5 0 0 1 8.5,19 H 8 A 1.5,1.5 0 0 1 6.5,17.5 V 12.2 A 3.5,3.5 0 0 1 6.5,5.5 Z"
      fill="var(--color-accent)"
      fill-opacity="0.15"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linejoin="round"
    />
    <path
      d="M 17.5,5.5 A 3.5,3.5 0 0 0 14,9 V 17.5 A 1.5,1.5 0 0 0 15.5,19 H 16 A 1.5,1.5 0 0 0 17.5,17.5 V 12.2 A 3.5,3.5 0 0 0 17.5,5.5 Z"
      fill="var(--color-accent)"
      fill-opacity="0.15"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linejoin="round"
    />
  {:else if kind === "usb-dac"}
    <rect x="3" y="7" width="18" height="10" rx="3" fill="var(--color-accent)" fill-opacity="0.13" stroke="currentColor" stroke-width="1.8" />
    <circle cx="15.5" cy="12" r="2.2" stroke="currentColor" stroke-width="1.8" />
    <circle cx="8" cy="12" r="1.2" fill="var(--color-success)" />
    <path d="M 7,17 V 18.8 M 17,17 V 18.8" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
  {:else if kind === "display"}
    <rect x="2.8" y="4" width="18.4" height="12.5" rx="2.8" fill="var(--color-accent)" fill-opacity="0.13" stroke="currentColor" stroke-width="1.8" />
    <path d="M 9,20 H 15 M 12,16.5 V 20" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
    <path d="M 9.8,10.2 C 10.6,9.2 11.4,11.2 12.2,10.2 C 13,9.2 13.8,11.2 14.4,10.2" stroke="var(--color-accent-hover)" stroke-width="1.7" stroke-linecap="round" />
  {:else if kind === "virtual-stream"}
    <rect x="3.5" y="4.5" width="17" height="15" rx="3.5" fill="var(--color-indigo)" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
    <circle cx="12" cy="12" r="2.2" fill="var(--color-accent-hover)" />
    <path d="M 8.2,9.2 A 4.8,4.8 0 0 0 8.2,14.8 M 15.8,9.2 A 4.8,4.8 0 0 1 15.8,14.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
  {:else if kind === "microphone"}
    <rect x="8.8" y="3" width="6.4" height="11" rx="3.2" fill="var(--color-success)" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
    <path d="M 5.5,11 A 6.5,6.5 0 0 0 18.5,11" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
    <path d="M 12,17.5 V 21 M 8.5,21 H 15.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
  {:else}
    <rect x="5" y="2.8" width="14" height="18.4" rx="3.5" fill="var(--color-accent)" fill-opacity="0.13" stroke="currentColor" stroke-width="1.8" />
    <circle cx="12" cy="7.5" r="1.35" fill="currentColor" />
    <circle cx="12" cy="14.6" r="3.4" stroke="currentColor" stroke-width="1.8" />
    <circle cx="12" cy="14.6" r="1" fill="var(--color-accent-hover)" />
  {/if}
</svg>
