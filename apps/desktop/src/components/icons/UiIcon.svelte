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
    | "sliders-h"
    | "layers"
    | "trash"
    | "refresh"
    | "settings"
    | "grid"
    | "list"
    | "search"
    | "arrow-left"
    | "minimize"
    | "chevron-up"
    | "link-off"
    | "sparkles"
    | "cpu"
    | "folder"
    | "shield-check"
    | "terminal"
    | "eye"
    | "eye-off"
    | "bluetooth"
    | "headphones"
    | "radio"
    | "external-link"
    | "speaker-wave"
    | "phone"
    | "smartphone"
    | "pencil"
    | "more-horizontal"
    | "power"
    | "zap"
    | "play"
    | "mouse"
    | "keyboard"
    | "gamepad";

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
  {:else if name === "sliders-h"}
    <line x1="4" y1="6" x2="20" y2="6" stroke="currentColor" stroke-width="1.8" />
    <line x1="4" y1="12" x2="20" y2="12" stroke="currentColor" stroke-width="1.8" />
    <line x1="4" y1="18" x2="20" y2="18" stroke="currentColor" stroke-width="1.8" />
    <circle cx="9" cy="6" r="2" fill="var(--surface-window, #111)" stroke="currentColor" stroke-width="1.8" />
    <circle cx="15" cy="12" r="2" fill="var(--surface-window, #111)" stroke="currentColor" stroke-width="1.8" />
    <circle cx="11" cy="18" r="2" fill="var(--surface-window, #111)" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "layers"}
    <polygon points="12 3 3 7.5 12 12 21 7.5 12 3" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.8" />
    <polyline points="3 12 12 16.5 21 12" stroke="currentColor" stroke-width="1.8" />
    <polyline points="3 16.5 12 21 21 16.5" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "trash"}
    <path d="M4 7h16M9 7V4.5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1V7M6.5 7l.8 12a2 2 0 0 0 2 1.8h5.4a2 2 0 0 0 2-1.8l.8-12" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "refresh"}
    <path d="M20 6v5h-5" stroke="currentColor" stroke-width="1.8" />
    <path d="M19.3 14.2A7.5 7.5 0 1 1 17.5 6.8L20 11" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "settings"}
    <circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="1.8" />
    <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z" stroke="currentColor" stroke-width="1.65" />
  {:else if name === "grid"}
    <rect x="3.5" y="3.5" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.8" />
    <rect x="13.5" y="3.5" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.8" />
    <rect x="3.5" y="13.5" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.8" />
    <rect x="13.5" y="13.5" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "list"}
    <line x1="8" y1="6.5" x2="20" y2="6.5" stroke="currentColor" stroke-width="1.9" />
    <line x1="8" y1="12" x2="20" y2="12" stroke="currentColor" stroke-width="1.9" />
    <line x1="8" y1="17.5" x2="20" y2="17.5" stroke="currentColor" stroke-width="1.9" />
    <circle cx="4.5" cy="6.5" r="1.2" fill="currentColor" />
    <circle cx="4.5" cy="12" r="1.2" fill="currentColor" />
    <circle cx="4.5" cy="17.5" r="1.2" fill="currentColor" />
  {:else if name === "search"}
    <circle cx="11" cy="11" r="6.8" stroke="currentColor" stroke-width="1.8" />
    <path d="M16 16l4.5 4.5" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "arrow-left"}
    <line x1="19" y1="12" x2="5" y2="12" stroke="currentColor" stroke-width="1.9" />
    <polyline points="11 6 5 12 11 18" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "minimize"}
    <line x1="5" y1="12" x2="19" y2="12" stroke="currentColor" stroke-width="2" />
  {:else if name === "chevron-up"}
    <polyline points="18 15 12 9 6 15" stroke="currentColor" stroke-width="2" />
  {:else if name === "link-off"}
    <path d="M9 15l6-6M11 6.5l1.5-1.5a4.2 4.2 0 0 1 6 6L17 12.5M7 11.5 5.5 13a4.2 4.2 0 0 0 6 6l1.5-1.5" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "sparkles"}
    <path d="m12 3 1.7 4.3L18 9l-4.3 1.7L12 15l-1.7-4.3L6 9l4.3-1.7L12 3Z" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.7" />
    <path d="M19 16v3M17.5 17.5h3M5.5 17v2.5M4.2 18.2h2.6" stroke="currentColor" stroke-width="1.7" />
  {:else if name === "cpu"}
    <rect x="6.5" y="6.5" width="11" height="11" rx="2" stroke="currentColor" stroke-width="1.8" />
    <rect x="9.5" y="9.5" width="5" height="5" rx="0.8" fill="currentColor" fill-opacity="0.2" stroke="currentColor" stroke-width="1.4" />
    <path d="M9 3v3.5M15 3v3.5M9 17.5V21M15 17.5V21M3 9h3.5M3 15h3.5M17.5 9H21M17.5 15H21" stroke="currentColor" stroke-width="1.6" />
  {:else if name === "folder"}
    <path d="M3.5 6.5a2 2 0 0 1 2-2h4.2l1.8 2H18.5a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-11Z" fill="currentColor" fill-opacity="0.12" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "shield-check"}
    <path d="M12 3 4.8 6v5.2c0 4.6 3 8.6 7.2 9.8 4.2-1.2 7.2-5.2 7.2-9.8V6L12 3Z" fill="currentColor" fill-opacity="0.12" stroke="currentColor" stroke-width="1.8" />
    <polyline points="9 12.2 11.2 14.4 15.4 10.2" stroke="currentColor" stroke-width="2" />
  {:else if name === "terminal"}
    <rect x="3" y="4.5" width="18" height="15" rx="2.5" stroke="currentColor" stroke-width="1.8" />
    <polyline points="7.5 9.5 10.5 12 7.5 14.5" stroke="currentColor" stroke-width="1.8" />
    <line x1="12.5" y1="14.5" x2="16.5" y2="14.5" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "eye"}
    <path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Z" stroke="currentColor" stroke-width="1.8" />
    <circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "eye-off"}
    <path d="M17.94 17.94A10.94 10.94 0 0 1 12 20c-7 0-11-8-11-8a21.77 21.77 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a21.72 21.72 0 0 1-2.16 3.19" stroke="currentColor" stroke-width="1.8" />
    <path d="M14.12 14.12a3 3 0 1 1-4.24-4.24" stroke="currentColor" stroke-width="1.8" />
    <line x1="2.5" y1="2.5" x2="21.5" y2="21.5" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "bluetooth"}
    <polyline points="6.5 6.5 17.5 17.5 12 22 12 2 17.5 6.5 6.5 17.5" stroke="currentColor" stroke-width="1.85" />
  {:else if name === "headphones"}
    <path d="M4 18v-5.5a8 8 0 0 1 16 0V18" stroke="currentColor" stroke-width="1.8" />
    <rect x="3" y="13.5" width="4" height="6.5" rx="1.6" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.8" />
    <rect x="17" y="13.5" width="4" height="6.5" rx="1.6" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "radio"}
    <circle cx="12" cy="12" r="2.2" fill="currentColor" />
    <path d="M16.2 7.8a6 6 0 0 1 0 8.4M7.8 16.2a6 6 0 0 1 0-8.4" stroke="currentColor" stroke-width="1.8" />
    <path d="M19.1 4.9a10 10 0 0 1 0 14.2M4.9 19.1a10 10 0 0 1 0-14.2" stroke="currentColor" stroke-opacity="0.6" stroke-width="1.8" />
  {:else if name === "external-link"}
    <path d="M18 13v5.5a2 2 0 0 1-2 2H5.5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2H11" stroke="currentColor" stroke-width="1.8" />
    <polyline points="15 3.5 20.5 3.5 20.5 9" stroke="currentColor" stroke-width="1.8" />
    <line x1="10" y1="14" x2="20.2" y2="3.8" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "speaker-wave"}
    <rect x="4" y="3" width="16" height="18" rx="3.2" fill="currentColor" fill-opacity="0.1" stroke="currentColor" stroke-width="1.8" />
    <circle cx="12" cy="7.5" r="1.2" fill="currentColor" />
    <circle cx="12" cy="14.5" r="3.2" stroke="currentColor" stroke-width="1.8" />
    <circle cx="12" cy="14.5" r="0.9" fill="currentColor" />
  {:else if name === "phone"}
    <path d="M21 16.5v2.6a1.8 1.8 0 0 1-2 1.8 17.5 17.5 0 0 1-7.6-2.7 17.2 17.2 0 0 1-5.3-5.3A17.5 17.5 0 0 1 3.4 5.2a1.8 1.8 0 0 1 1.8-2h2.6a1.8 1.8 0 0 1 1.8 1.5c.1.9.3 1.7.6 2.5a1.8 1.8 0 0 1-.4 1.9l-1.1 1.1a14 14 0 0 0 5.3 5.3l1.1-1.1a1.8 1.8 0 0 1 1.9-.4c.8.3 1.6.5 2.5.6a1.8 1.8 0 0 1 1.5 1.9Z" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "smartphone"}
    <rect x="6" y="2.5" width="12" height="19" rx="2.4" fill="currentColor" fill-opacity="0.08" stroke="currentColor" stroke-width="1.8" />
    <line x1="10.5" y1="18" x2="13.5" y2="18" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "pencil"}
    <path d="M16.86 3.49a2.1 2.1 0 0 1 2.97 2.97L7.5 18.8 3 20l1.2-4.5L16.86 3.49Z" fill="currentColor" fill-opacity="0.1" stroke="currentColor" stroke-width="1.8" />
    <path d="m14.5 5.8 3.7 3.7" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "more-horizontal"}
    <circle cx="5.5" cy="12" r="1.5" fill="currentColor" />
    <circle cx="12" cy="12" r="1.5" fill="currentColor" />
    <circle cx="18.5" cy="12" r="1.5" fill="currentColor" />
  {:else if name === "power"}
    <path d="M12 2.8v8.4" stroke="currentColor" stroke-width="2" />
    <path d="M17.4 6.2a8 8 0 1 1-10.8 0" stroke="currentColor" stroke-width="1.9" />
  {:else if name === "zap"}
    <polygon points="13 2.5 4.8 13.5 11.4 13.5 10.6 21.5 19.2 10.5 12.6 10.5 13 2.5" fill="currentColor" fill-opacity="0.2" stroke="currentColor" stroke-width="1.7" />
  {:else if name === "play"}
    <polygon points="7 4.8 19.5 12 7 19.2 7 4.8" fill="currentColor" fill-opacity="0.16" stroke="currentColor" stroke-width="1.8" />
  {:else if name === "mouse"}
    <rect x="6.5" y="3" width="11" height="18" rx="5.5" fill="currentColor" fill-opacity="0.1" stroke="currentColor" stroke-width="1.8" />
    <line x1="12" y1="7" x2="12" y2="10.5" stroke="currentColor" stroke-width="2" />
  {:else if name === "keyboard"}
    <rect x="2.5" y="6" width="19" height="12" rx="2.4" fill="currentColor" fill-opacity="0.1" stroke="currentColor" stroke-width="1.8" />
    <path d="M6.5 10h.01M10 10h.01M13.5 10h.01M17 10h.01M7.5 14h9" stroke="currentColor" stroke-width="2" />
  {:else if name === "gamepad"}
    <path d="M6.2 8.5h11.6a3.5 3.5 0 0 1 3.4 2.7l.7 3.2a2.6 2.6 0 0 1-4.3 2.5l-1.9-1.7H8.3l-1.9 1.7a2.6 2.6 0 0 1-4.3-2.5l.7-3.2a3.5 3.5 0 0 1 3.4-2.7Z" fill="currentColor" fill-opacity="0.1" stroke="currentColor" stroke-width="1.8" />
    <path d="M7.5 11.2v2.6M6.2 12.5h2.6" stroke="currentColor" stroke-width="1.7" />
    <circle cx="15.8" cy="11.7" r="0.9" fill="currentColor" />
    <circle cx="17.6" cy="13.2" r="0.9" fill="currentColor" />
  {/if}
</svg>
