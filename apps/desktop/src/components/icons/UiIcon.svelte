<script lang="ts">
  /**
   * 统一线性 UI 矢量图标集（24x24, 1.8px 圆头描边）。
   * 合并设计稿内置图标与音频控制、导航、表单必需图标，彻底清除项目内所有 Emoji 与字符符号。
   */
  export type UiIconName =
    | "multi-split"
    | "auto-heal"
    | "sun"
    | "moon"
    | "close"
    | "check"
    | "copy"
    | "download"
    | "code"
    | "volume-on"
    | "volume-off"
    | "mic-on"
    | "mic-off"
    | "warning"
    | "info"
    | "help"
    | "plus"
    | "chevron-left"
    | "chevron-right"
    | "chevron-down"
    | "sliders"
    | "layers"
    | "trash"
    | "refresh";

  interface Props {
    name: UiIconName;
    size?: number;
    class?: string;
  }

  let { name, size = 14, class: className = "" }: Props = $props();
</script>

<svg
  viewBox="0 0 24 24"
  width={size}
  height={size}
  class="shrink-0 {className}"
  fill="none"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if name === "multi-split"}
    <path d="M 3.5,12 C 9.5,12 10.5,17.5 18.5,17.5" stroke="var(--color-accent-hover)" stroke-opacity="0.65" stroke-width="2.1" />
    <path d="M 3.5,12 C 9.5,12 10.5,6.5 18.5,6.5" stroke="currentColor" stroke-width="2.1" />
    <circle cx="19" cy="6.5" r="2" fill="var(--color-accent-hover)" />
    <circle cx="19" cy="17.5" r="2" fill="var(--color-success)" />
    <circle cx="19" cy="12" r="1.4" fill="currentColor" fill-opacity="0.45" />
  {:else if name === "auto-heal"}
    <path d="M 19.2,9.2 A 7.5,7.5 0 0 0 6.2,7.2 L 4.8,8.6" stroke="currentColor" stroke-width="1.8" />
    <path d="M 4.8,5.2 V 8.6 H 8.2" stroke="currentColor" stroke-width="1.8" />
    <path d="M 4.8,14.8 A 7.5,7.5 0 0 0 17.8,16.8 L 19.2,15.4" stroke="var(--color-accent-hover)" stroke-width="1.8" />
    <path d="M 19.2,18.8 V 15.4 H 15.8" stroke="var(--color-accent-hover)" stroke-width="1.8" />
    <circle cx="12" cy="12" r="2" fill="var(--color-success)" />
  {:else if name === "sun"}
    <circle cx="12" cy="12" r="4" stroke="currentColor" stroke-width="1.9" />
    <path d="M12 2.5v2M12 19.5v2M5.28 5.28l1.42 1.42M17.3 17.3l1.42 1.42M2.5 12h2M19.5 12h2M5.28 18.72l1.42-1.42M17.3 6.7l1.42-1.42" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "moon"}
    <path d="M12 3a6.2 6.2 0 0 0 9 9 9 9 0 1 1-9-9Z" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "close"}
    <path d="M18 6 6 18M6 6l12 12" stroke="currentColor" stroke-width="2" />
  {:else if name === "check"}
    <polyline points="20 6 9 17 4 12" stroke="currentColor" stroke-width="2.2" />
  {:else if name === "copy"}
    <rect x="9" y="9" width="12" height="12" rx="2.2" stroke="currentColor" stroke-width="1.8" />
    <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "download"}
    <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" stroke="currentColor" stroke-width="1.8" />
    <polyline points="7 10 12 15 17 10" stroke="currentColor" stroke-width="1.8" />
    <line x1="12" y1="15" x2="12" y2="3" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "code"}
    <polyline points="16 18 22 12 16 6" stroke="currentColor" stroke-width="1.8" />
    <polyline points="8 6 2 12 8 18" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "volume-on"}
    <polygon points="11 5 6 9 2.5 9 2.5 15 6 15 11 19 11 5" fill="currentColor" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
    <path d="M15.4 8.6a4.8 4.8 0 0 1 0 6.8" stroke="currentColor" stroke-width="1.8" />
    <path d="M18.4 6a8.6 8.6 0 0 1 0 12" stroke="currentColor" stroke-opacity="0.55" stroke-width="1.8" />
  {:else if name === "volume-off"}
    <polygon points="11 5 6 9 2.5 9 2.5 15 6 15 11 19 11 5" fill="currentColor" fill-opacity="0.12" stroke="currentColor" stroke-width="1.8" />
    <path d="M16 9.2 21 14.8M21 9.2 16 14.8" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "mic-on"}
    <rect x="9" y="2.5" width="6" height="11" rx="3" fill="currentColor" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
    <path d="M5 10.5a7 7 0 0 0 14 0" stroke="currentColor" stroke-width="1.8" />
    <path d="M12 17.5v4M8.5 21.5h7" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "mic-off"}
    <path d="M9 9.5v1a3 3 0 0 0 5.1 2.1M15 9.2V5.5a3 3 0 0 0-5.8-1.1" stroke="currentColor" stroke-width="1.8" />
    <path d="M5 10.5a7 7 0 0 0 11.4 5.4M19 10.5a7 7 0 0 1-.5 2.6" stroke="currentColor" stroke-width="1.8" />
    <path d="M12 17.5v4M8.5 21.5h7M3.5 3.5l17 17" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "warning"}
    <path d="M10.3 3.9 2.2 18a2 2 0 0 0 1.7 3h16.2a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.8" />
    <path d="M12 9.5v4.5M12 17.3h.01" stroke="currentColor" stroke-width="2" />
  {:else if name === "info"}
    <circle cx="12" cy="12" r="9.2" fill="currentColor" fill-opacity="0.12" stroke="currentColor" stroke-width="1.8" />
    <path d="M12 11.5v4.5M12 8.2h.01" stroke="currentColor" stroke-width="2" />
  {:else if name === "help"}
    <circle cx="12" cy="12" r="9.2" stroke="currentColor" stroke-width="1.8" />
    <path d="M9.5 9.2a2.7 2.7 0 0 1 5.1 1c0 1.8-2.6 2.3-2.6 3.8M12 17.2h.01" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "plus"}
    <path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="2" />
  {:else if name === "chevron-left"}
    <polyline points="15 18 9 12 15 6" stroke="currentColor" stroke-width="2" />
  {:else if name === "chevron-right"}
    <polyline points="9 18 15 12 9 6" stroke="currentColor" stroke-width="2" />
  {:else if name === "chevron-down"}
    <polyline points="6 9 12 15 18 9" stroke="currentColor" stroke-width="2" />
  {:else if name === "sliders"}
    <path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M2 14h4M10 8h4M18 16h4" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "layers"}
    <polygon points="12 3 3 7.5 12 12 21 7.5 12 3" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.8" />
    <polyline points="3 12 12 16.5 21 12" stroke="currentColor" stroke-width="1.8" />
    <polyline points="3 16.5 12 21 21 16.5" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "trash"}
    <path d="M4 7h16M9 7V4.5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1V7M6.5 7l.8 12a2 2 0 0 0 2 1.8h5.4a2 2 0 0 0 2-1.8l.8-12" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "refresh"}
    <path d="M20 6v5h-5" stroke="currentColor" stroke-width="1.8" />
    <path d="M19.3 14.2A7.5 7.5 0 1 1 17.5 6.8L20 11" stroke="currentColor" stroke-width="1.8" />
  {/if}
</svg>
