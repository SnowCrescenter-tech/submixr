<script lang="ts">
  /**
   * 顶栏/按钮用极简品牌徽标（无 feDropShadow，小尺寸 16–22px 保持锐利）。
   * 同步支持海洋蓝（default）/ 黑曜石（dark）/ 陶瓷白（light）三种视觉风格。
   */
  import type { BrandIconVariant } from "../../lib/theme";
  import {
    BRAND_BACK_CURVE,
    BRAND_FRONT_CURVE,
    BRAND_ORB,
    BRAND_SQUIRCLE_PATH,
  } from "./brandPaths";
  import { createSvgId } from "./svgId";

  interface Props {
    variant?: BrandIconVariant;
    size?: number;
    class?: string;
  }

  let { variant = "default", size = 18, class: className = "" }: Props = $props();
  const uid = createSvgId("smx-nav");
  const squircle = BRAND_SQUIRCLE_PATH;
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
      <linearGradient id="{uid}-rim" x1="0%" y1="0%" x2="0%" y2="100%">
        <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.34" />
        <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0.12" />
      </linearGradient>
      <linearGradient id="{uid}-back" x1="138" y1="256" x2="375" y2="356" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#0A84FF" stop-opacity="0.52" />
        <stop offset="100%" stop-color="#5E5CE6" stop-opacity="0.92" />
      </linearGradient>
      <linearGradient id="{uid}-front" x1="138" y1="256" x2="375" y2="160" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#5AC8FA" />
        <stop offset="100%" stop-color="#0A84FF" />
      </linearGradient>
    </defs>
    <path d={squircle} fill="url(#{uid}-bg)" stroke="url(#{uid}-rim)" stroke-width="24" />
    <path
      d={BRAND_BACK_CURVE}
      stroke="url(#{uid}-back)"
      stroke-width="58"
      stroke-linecap="round"
    />
    <path
      d={BRAND_FRONT_CURVE}
      stroke="url(#{uid}-front)"
      stroke-width="58"
      stroke-linecap="round"
    />
    <circle cx={BRAND_ORB.cx} cy={BRAND_ORB.cy} r={BRAND_ORB.r} fill="#5AC8FA" />
  {:else if variant === "light"}
    <defs>
      <linearGradient id="{uid}-bg" x1="50%" y1="0%" x2="50%" y2="100%">
        <stop offset="0%" stop-color="#FFFFFF" />
        <stop offset="100%" stop-color="#EEF2F8" />
      </linearGradient>
      <linearGradient id="{uid}-rim" x1="0%" y1="0%" x2="0%" y2="100%">
        <stop offset="0%" stop-color="#C2CEDF" />
        <stop offset="100%" stop-color="#95A4BA" />
      </linearGradient>
      <linearGradient id="{uid}-back" x1="138" y1="256" x2="375" y2="356" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#5AC8FA" stop-opacity="0.62" />
        <stop offset="100%" stop-color="#5856D6" stop-opacity="0.80" />
      </linearGradient>
      <linearGradient id="{uid}-front" x1="138" y1="256" x2="375" y2="160" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#289BFF" />
        <stop offset="100%" stop-color="#0066EE" />
      </linearGradient>
    </defs>
    <!-- 强化小尺寸陶瓷白描边，确保在浅色顶栏下轮廓清晰不隐身 -->
    <path d={squircle} fill="url(#{uid}-bg)" stroke="url(#{uid}-rim)" stroke-width="26" />
    <path
      d={BRAND_BACK_CURVE}
      stroke="url(#{uid}-back)"
      stroke-width="58"
      stroke-linecap="round"
    />
    <path
      d={BRAND_FRONT_CURVE}
      stroke="url(#{uid}-front)"
      stroke-width="58"
      stroke-linecap="round"
    />
    <circle cx={BRAND_ORB.cx} cy={BRAND_ORB.cy} r={BRAND_ORB.r} fill="#007AFF" />
  {:else}
    <defs>
      <linearGradient id="{uid}-bg" x1="12%" y1="4%" x2="88%" y2="96%">
        <stop offset="0%" stop-color="#38A1FF" />
        <stop offset="48%" stop-color="#007AFF" />
        <stop offset="100%" stop-color="#3B42DF" />
      </linearGradient>
    </defs>
    <path d={squircle} fill="url(#{uid}-bg)" />
    <path
      d={BRAND_BACK_CURVE}
      stroke="#FFFFFF"
      stroke-opacity="0.58"
      stroke-width="58"
      stroke-linecap="round"
    />
    <path
      d={BRAND_FRONT_CURVE}
      stroke="#FFFFFF"
      stroke-width="58"
      stroke-linecap="round"
    />
    <circle cx={BRAND_ORB.cx} cy={BRAND_ORB.cy} r={BRAND_ORB.r} fill="#FFFFFF" fill-opacity="0.9" />
  {/if}
</svg>
