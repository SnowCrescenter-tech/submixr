<script lang="ts">
  /**
   * 极简纯单色谐波分流路径（提取自 submixr-wordmark-mono，不含 <text>）。
   * 适用于空状态插画与品牌装饰。
   */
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
    d="M 10,32 C 28,32 30,50 54,50"
    stroke="currentColor"
    stroke-opacity="0.45"
    stroke-width="7.5"
    stroke-linecap="round"
  />
  <path
    d="M 10,32 C 28,32 30,14 54,14"
    stroke="currentColor"
    stroke-width="7.5"
    stroke-linecap="round"
  />
  <circle cx="54" cy="32" r="4.5" fill="var(--color-success)" />
</svg>
