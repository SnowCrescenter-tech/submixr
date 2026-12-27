<script lang="ts">
  /**
   * 极简纯单色谐波分流路径（提取自 submixr-wordmark-mono，不含 <text>）。
   * 适用于空状态插画与品牌装饰。
   */
  import {
    HARMONIC_64_BACK_CURVE,
    HARMONIC_64_FRONT_CURVE,
    HARMONIC_64_ORB,
  } from "./brandPaths";

  interface Props {
    size?: number;
    class?: string;
  }

  let { size = 40, class: className = "" }: Props = $props();
</script>

<svg
  viewBox="0 0 64 64"
  width={size}
  height={size}
  class="shrink-0 {className}"
  fill="none"
  aria-hidden="true"
>
  <path
    d={HARMONIC_64_BACK_CURVE}
    stroke="currentColor"
    stroke-opacity="0.45"
    stroke-width="7.5"
    stroke-linecap="round"
  />
  <path
    d={HARMONIC_64_FRONT_CURVE}
    stroke="currentColor"
    stroke-width="7.5"
    stroke-linecap="round"
  />
  <circle cx={HARMONIC_64_ORB.cx} cy={HARMONIC_64_ORB.cy} r={HARMONIC_64_ORB.r} fill="var(--color-success)" />
</svg>
