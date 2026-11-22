<script lang="ts">
  /**
   * 完整品牌 Squircle 图标（对应设计稿 submixr-icon-default / dark / light）。
   * 使用实例唯一 <defs> ID，确保在引导页与卡片同页多处挂载零冲突。
   */
  import { createSvgId } from "./svgId";

  interface Props {
    variant?: "default" | "dark" | "light";
    size?: number;
    class?: string;
  }

  let { variant = "default", size = 56, class: className = "" }: Props = $props();
  const uid = createSvgId("smx-ico");
  const squircle =
    "M 156,16 L 356,16 C 442,16 496,70 496,156 L 496,356 C 496,442 442,496 356,496 L 156,496 C 70,496 16,442 16,356 L 16,156 C 16,70 70,16 156,16 Z";
</script>

<svg
  viewBox="0 0 512 512"
  width={size}
  height={size}
  class="shrink-0 {className}"
  fill="none"
  aria-hidden="true"
>
  {#if variant === "dark"}
    <defs>
      <linearGradient id="{uid}-bg" x1="50%" y1="0%" x2="50%" y2="100%">
        <stop offset="0%" stop-color="#2C2C32" />
        <stop offset="100%" stop-color="#141418" />
      </linearGradient>
      <radialGradient id="{uid}-ambient" cx="62%" cy="48%" r="55%">
        <stop offset="0%" stop-color="#0A84FF" stop-opacity="0.22" />
        <stop offset="100%" stop-color="#0A84FF" stop-opacity="0" />
      </radialGradient>
      <linearGradient id="{uid}-rim" x1="0%" y1="0%" x2="0%" y2="100%">
        <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.22" />
        <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0.04" />
      </linearGradient>
      <linearGradient id="{uid}-back" x1="138" y1="256" x2="375" y2="356" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#0A84FF" stop-opacity="0.45" />
        <stop offset="100%" stop-color="#5E5CE6" stop-opacity="0.88" />
      </linearGradient>
      <linearGradient id="{uid}-front" x1="138" y1="256" x2="375" y2="160" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#5AC8FA" />
        <stop offset="100%" stop-color="#0A84FF" />
      </linearGradient>
      <radialGradient id="{uid}-orb" cx="35%" cy="30%" r="70%">
        <stop offset="0%" stop-color="#9CE2FF" />
        <stop offset="100%" stop-color="#38BDF8" />
      </radialGradient>
      <filter id="{uid}-shadow" x="-20%" y="-20%" width="140%" height="140%">
        <feDropShadow dx="0" dy="8" stdDeviation="14" flood-color="#000000" flood-opacity="0.55" />
      </filter>
    </defs>
    <path d={squircle} fill="url(#{uid}-bg)" />
    <path d={squircle} fill="url(#{uid}-ambient)" />
    <path d={squircle} stroke="url(#{uid}-rim)" stroke-width="2.5" />
    <path
      d="M 138,256 C 234,256 244,346 368,346"
      stroke="url(#{uid}-back)"
      stroke-width="58"
      stroke-linecap="round"
    />
    <path
      d="M 138,256 C 234,256 244,166 368,166"
      stroke="url(#{uid}-front)"
      stroke-width="58"
      stroke-linecap="round"
      filter="url(#{uid}-shadow)"
    />
    <circle cx="368" cy="256" r="29" fill="url(#{uid}-orb)" filter="url(#{uid}-shadow)" />
  {:else if variant === "light"}
    <defs>
      <linearGradient id="{uid}-bg" x1="50%" y1="0%" x2="50%" y2="100%">
        <stop offset="0%" stop-color="#FFFFFF" />
        <stop offset="100%" stop-color="#F0F3F8" />
      </linearGradient>
      <linearGradient id="{uid}-rim" x1="0%" y1="0%" x2="0%" y2="100%">
        <stop offset="0%" stop-color="#FFFFFF" />
        <stop offset="100%" stop-color="#D5DCE6" />
      </linearGradient>
      <linearGradient id="{uid}-back" x1="138" y1="256" x2="375" y2="356" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#5AC8FA" stop-opacity="0.55" />
        <stop offset="100%" stop-color="#5856D6" stop-opacity="0.72" />
      </linearGradient>
      <linearGradient id="{uid}-front" x1="138" y1="256" x2="375" y2="160" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#289BFF" />
        <stop offset="100%" stop-color="#0066EE" />
      </linearGradient>
      <radialGradient id="{uid}-orb" cx="35%" cy="30%" r="70%">
        <stop offset="0%" stop-color="#5AC8FA" />
        <stop offset="100%" stop-color="#007AFF" />
      </radialGradient>
      <filter id="{uid}-shadow" x="-20%" y="-20%" width="140%" height="140%">
        <feDropShadow dx="0" dy="8" stdDeviation="10" flood-color="#0066EE" flood-opacity="0.22" />
      </filter>
    </defs>
    <path d={squircle} fill="url(#{uid}-bg)" stroke="url(#{uid}-rim)" stroke-width="3" />
    <path
      d="M 138,256 C 234,256 244,346 368,346"
      stroke="url(#{uid}-back)"
      stroke-width="58"
      stroke-linecap="round"
    />
    <path
      d="M 138,256 C 234,256 244,166 368,166"
      stroke="url(#{uid}-front)"
      stroke-width="58"
      stroke-linecap="round"
      filter="url(#{uid}-shadow)"
    />
    <circle cx="368" cy="256" r="29" fill="url(#{uid}-orb)" />
  {:else}
    <defs>
      <linearGradient id="{uid}-bg" x1="12%" y1="4%" x2="88%" y2="96%">
        <stop offset="0%" stop-color="#40B0FF" />
        <stop offset="46%" stop-color="#007AFF" />
        <stop offset="100%" stop-color="#3E44E0" />
      </linearGradient>
      <radialGradient id="{uid}-glow" cx="28%" cy="14%" r="64%">
        <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.34" />
        <stop offset="55%" stop-color="#FFFFFF" stop-opacity="0.06" />
        <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0" />
      </radialGradient>
      <linearGradient id="{uid}-rim" x1="0%" y1="0%" x2="0%" y2="100%">
        <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.48" />
        <stop offset="45%" stop-color="#FFFFFF" stop-opacity="0.10" />
        <stop offset="100%" stop-color="#000000" stop-opacity="0.18" />
      </linearGradient>
      <linearGradient id="{uid}-back" x1="138" y1="256" x2="380" y2="356" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.46" />
        <stop offset="100%" stop-color="#E6F4FF" stop-opacity="0.78" />
      </linearGradient>
      <linearGradient id="{uid}-front" x1="138" y1="256" x2="375" y2="160" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#FFFFFF" />
        <stop offset="100%" stop-color="#F2F8FF" />
      </linearGradient>
      <radialGradient id="{uid}-orb" cx="35%" cy="30%" r="70%">
        <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.98" />
        <stop offset="100%" stop-color="#D7EEFF" stop-opacity="0.78" />
      </radialGradient>
      <filter id="{uid}-shadow" x="-15%" y="-15%" width="130%" height="135%">
        <feDropShadow dx="0" dy="10" stdDeviation="12" flood-color="#002D7A" flood-opacity="0.24" />
      </filter>
      <filter id="{uid}-soft" x="-20%" y="-20%" width="140%" height="140%">
        <feDropShadow dx="0" dy="6" stdDeviation="8" flood-color="#002D7A" flood-opacity="0.18" />
      </filter>
    </defs>
    <path d={squircle} fill="url(#{uid}-bg)" />
    <path d={squircle} fill="url(#{uid}-glow)" />
    <path d={squircle} stroke="url(#{uid}-rim)" stroke-width="2.5" />
    <path
      d="M 138,256 C 234,256 244,346 368,346"
      stroke="url(#{uid}-back)"
      stroke-width="58"
      stroke-linecap="round"
      filter="url(#{uid}-soft)"
    />
    <path
      d="M 138,256 C 234,256 244,166 368,166"
      stroke="url(#{uid}-front)"
      stroke-width="58"
      stroke-linecap="round"
      filter="url(#{uid}-shadow)"
    />
    <circle cx="368" cy="256" r="29" fill="url(#{uid}-orb)" filter="url(#{uid}-soft)" />
  {/if}
</svg>
