<script lang="ts">
  /**
   * 安装 / 卸载向导专属品牌矢量动画背景（无毛玻璃，纯 GPU transform / opacity / stroke-dashoffset）。
   * 延续 Submixr 谐波分流美学：极简径向渐变光场 + 三股分流声波曲线 + 轻柔行进流光脉冲。
   */
  import { onVisibilityChange, visible } from "../lib/ticker";
  import type { ResolvedTheme } from "../lib/theme";

  interface Props {
    theme: ResolvedTheme;
    active?: boolean;
    welcome?: boolean;
  }

  let { theme, active = false, welcome = false }: Props = $props();
  let pageVisible = $state(visible());

  $effect(() => onVisibilityChange((show) => (pageVisible = show)));
</script>

<div
  class="installer-bg-wrap"
  class:is-light={theme === "light"}
  class:is-active={active || welcome}
  class:is-welcome={welcome}
  class:is-paused={!pageVisible}
  data-testid="installer-svg-backdrop"
  aria-hidden="true"
>
  <svg
    class="installer-bg-svg"
    viewBox="0 0 720 540"
    preserveAspectRatio="xMidYMid slice"
    fill="none"
  >
    <defs>
      <radialGradient id="wiz-glow-sky" cx="50%" cy="50%" r="50%">
        <stop offset="0%" stop-color="#38BDF8" stop-opacity={theme === "light" ? "0.24" : "0.28"} />
        <stop offset="55%" stop-color="#007AFF" stop-opacity={theme === "light" ? "0.09" : "0.12"} />
        <stop offset="100%" stop-color="#007AFF" stop-opacity="0" />
      </radialGradient>

      <radialGradient id="wiz-glow-indigo" cx="50%" cy="50%" r="50%">
        <stop offset="0%" stop-color="#5E5CE6" stop-opacity={theme === "light" ? "0.18" : "0.25"} />
        <stop offset="60%" stop-color="#3E44E0" stop-opacity={theme === "light" ? "0.06" : "0.08"} />
        <stop offset="100%" stop-color="#3E44E0" stop-opacity="0" />
      </radialGradient>

      <linearGradient id="wiz-curve-main" x1="0%" y1="75%" x2="100%" y2="25%">
        <stop offset="0%" stop-color="#3E44E0" stop-opacity="0" />
        <stop offset="30%" stop-color="#007AFF" stop-opacity={theme === "light" ? "0.10" : "0.15"} />
        <stop offset="72%" stop-color="#40B0FF" stop-opacity={theme === "light" ? "0.13" : "0.19"} />
        <stop offset="100%" stop-color="#40B0FF" stop-opacity="0" />
      </linearGradient>

      <linearGradient id="wiz-curve-sub" x1="0%" y1="65%" x2="100%" y2="85%">
        <stop offset="0%" stop-color="#5856D6" stop-opacity="0" />
        <stop offset="35%" stop-color="#5E5CE6" stop-opacity={theme === "light" ? "0.08" : "0.13"} />
        <stop offset="75%" stop-color="#007AFF" stop-opacity={theme === "light" ? "0.10" : "0.14"} />
        <stop offset="100%" stop-color="#007AFF" stop-opacity="0" />
      </linearGradient>

      <linearGradient id="wiz-pulse-grad" x1="0%" y1="0%" x2="100%" y2="0%">
        <stop offset="0%" stop-color="#40B0FF" />
        <stop offset="55%" stop-color={active ? "#34C759" : "#007AFF"} />
        <stop offset="100%" stop-color="#5E5CE6" />
      </linearGradient>
    </defs>

    <!-- 柔和缓慢呼吸的光场（仅 transform/opacity 合成层动画） -->
    <g class="orb-drift-a">
      <circle cx="576" cy="96" r="270" fill="url(#wiz-glow-sky)" />
    </g>
    <g class="orb-drift-b">
      <circle cx="128" cy="468" r="250" fill="url(#wiz-glow-indigo)" />
    </g>

    <!-- 谐波分流曲线基底（静态优雅结构） -->
    <path
      d="M -60,368 C 148,368 232,148 780,148"
      stroke="url(#wiz-curve-main)"
      stroke-width="2"
      stroke-linecap="round"
    />
    <path
      d="M -60,368 C 176,368 286,296 780,296"
      stroke="url(#wiz-curve-main)"
      stroke-width="1.5"
      stroke-opacity="0.72"
      stroke-linecap="round"
    />
    <path
      d="M -60,368 C 188,368 268,452 780,452"
      stroke="url(#wiz-curve-sub)"
      stroke-width="1.6"
      stroke-linecap="round"
    />

    <!-- 沿曲线轻轻流过的品牌谐波微脉冲（stroke-dashoffset 极低消耗） -->
    <path
      class="wave-pulse wave-pulse-1"
      d="M -60,368 C 148,368 232,148 780,148"
      stroke="url(#wiz-pulse-grad)"
      stroke-width="2.4"
      stroke-linecap="round"
    />
    <path
      class="wave-pulse wave-pulse-2"
      d="M -60,368 C 176,368 286,296 780,296"
      stroke="url(#wiz-pulse-grad)"
      stroke-width="1.9"
      stroke-linecap="round"
    />
    <path
      class="wave-pulse wave-pulse-3"
      d="M -60,368 C 188,368 268,452 780,452"
      stroke="url(#wiz-pulse-grad)"
      stroke-width="1.8"
      stroke-linecap="round"
    />
  </svg>
</div>

<style>
  .installer-bg-wrap {
    position: absolute;
    inset: 0;
    z-index: 0;
    pointer-events: none;
    overflow: hidden;
    background: var(--installer-bg);
  }

  .installer-bg-svg {
    display: block;
    width: 100%;
    height: 100%;
  }

  /* 阅读与配置步骤保持静止矢量美学，仅在安装/卸载执行态启用轻柔流光，避免后台持续重绘 */
  .orb-drift-a {
    transform-origin: 576px 96px;
  }

  .orb-drift-b {
    transform-origin: 128px 468px;
  }

  .is-active .orb-drift-a {
    animation: wiz-orb-a 16s ease-in-out infinite alternate;
  }

  .is-active .orb-drift-b {
    animation: wiz-orb-b 22s ease-in-out infinite alternate;
  }

  .wave-pulse {
    stroke-dasharray: 120 820;
    stroke-dashoffset: 320;
    stroke-opacity: 0.24;
  }
  .wave-pulse-2 {
    stroke-dasharray: 96 840;
    stroke-dashoffset: 540;
    stroke-opacity: 0.18;
  }
  .wave-pulse-3 {
    stroke-dasharray: 84 860;
    stroke-dashoffset: 180;
    stroke-opacity: 0.16;
  }

  .is-light .wave-pulse {
    stroke-opacity: 0.18;
  }
  .is-light .wave-pulse-2 {
    stroke-opacity: 0.14;
  }
  .is-light .wave-pulse-3 {
    stroke-opacity: 0.12;
  }

  .is-active .wave-pulse {
    stroke-opacity: 0.72;
    animation: wiz-flow 4.6s linear infinite;
  }
  .is-active .wave-pulse-2 {
    stroke-opacity: 0.56;
    animation: wiz-flow 5.8s linear -2.1s infinite;
  }
  .is-active .wave-pulse-3 {
    stroke-opacity: 0.5;
    animation: wiz-flow 6.4s linear -3.9s infinite;
  }

  /* 欢迎页保留蓝色声波，与任务运行时的绿色快速脉冲区分。 */
  .is-welcome .wave-pulse {
    stroke-opacity: 0.32;
    animation-duration: 8s;
  }
  .is-welcome .wave-pulse-2 {
    stroke-opacity: 0.25;
    animation-duration: 10s;
  }
  .is-welcome .wave-pulse-3 {
    stroke-opacity: 0.23;
    animation-duration: 11s;
  }

  .is-paused .orb-drift-a,
  .is-paused .orb-drift-b,
  .is-paused .wave-pulse {
    animation-play-state: paused;
  }

  @keyframes wiz-orb-a {
    from {
      transform: translate3d(0, 0, 0) scale(1);
    }
    to {
      transform: translate3d(-24px, 18px, 0) scale(1.07);
    }
  }

  @keyframes wiz-orb-b {
    from {
      transform: translate3d(0, 0, 0) scale(1);
    }
    to {
      transform: translate3d(26px, -16px, 0) scale(1.06);
    }
  }

  @keyframes wiz-flow {
    from {
      stroke-dashoffset: 940;
    }
    to {
      stroke-dashoffset: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .orb-drift-a,
    .orb-drift-b,
    .wave-pulse,
    .wave-pulse-2,
    .wave-pulse-3 {
      animation: none !important;
      transform: none !important;
    }
    .wave-pulse {
      stroke-dashoffset: 320;
    }
  }
</style>
