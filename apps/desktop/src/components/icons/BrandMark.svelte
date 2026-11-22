<script lang="ts">
  /**
   * 顶栏极简品牌徽标（源自 submixr_apple_svg.html 第 110–122 行轻量版，无 feDropShadow）。
   */
  import { createSvgId } from "./svgId";

  interface Props {
    size?: number;
    class?: string;
  }

  let { size = 18, class: className = "" }: Props = $props();
  const uid = createSvgId("smx-nav");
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
  <defs>
    <linearGradient id="{uid}-bg" x1="12%" y1="4%" x2="88%" y2="96%">
      <stop offset="0%" stop-color="#38A1FF" />
      <stop offset="48%" stop-color="#007AFF" />
      <stop offset="100%" stop-color="#3B42DF" />
    </linearGradient>
  </defs>
  <path d={squircle} fill="url(#{uid}-bg)" />
  <path
    d="M 138,256 C 236,256 244,346 368,346"
    stroke="#FFFFFF"
    stroke-opacity="0.58"
    stroke-width="58"
    stroke-linecap="round"
  />
  <path
    d="M 138,256 C 236,256 244,166 368,166"
    stroke="#FFFFFF"
    stroke-width="58"
    stroke-linecap="round"
  />
  <circle cx="368" cy="256" r="29" fill="#FFFFFF" fill-opacity="0.9" />
</svg>
