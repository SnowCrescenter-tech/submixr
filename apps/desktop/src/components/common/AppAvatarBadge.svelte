<script lang="ts">
  /**
   * 应用头像徽章：优先显示进程提取真实图标，回退展示首字母；支持在线发声绿点指示。
   */
  import { initialLetter } from "../../lib/utils/format";

  interface Props {
    displayName: string;
    iconDataUrl?: string | null;
    active?: boolean;
    muted?: boolean;
    size?: "xs" | "sm" | "md";
  }

  let {
    displayName,
    iconDataUrl = null,
    active = false,
    muted = false,
    size = "sm",
  }: Props = $props();

  let imgFailed = $state(false);
  $effect(() => {
    void iconDataUrl;
    imgFailed = false;
  });
</script>

<div
  class="relative flex shrink-0 items-center justify-center {size === 'md'
    ? 'h-10 w-10 rounded-xl'
    : size === 'xs'
      ? 'h-6 w-6 rounded-md'
      : 'h-9 w-9 rounded-xl'}"
  style:background="var(--surface-inset)"
  aria-hidden="true"
>
  {#if iconDataUrl && !imgFailed}
    <img
      src={iconDataUrl}
      alt=""
      onerror={() => (imgFailed = true)}
      class="{size === 'md' ? 'h-7 w-7' : size === 'xs' ? 'h-4 w-4' : 'h-6 w-6'} rounded-md object-contain"
    />
  {:else}
    <span
      class="font-semibold {size === 'md'
        ? 'text-[length:var(--text-base)]'
        : size === 'xs'
          ? 'text-[length:var(--text-2xs)]'
          : 'text-[length:var(--text-sm)]'}"
      style:color="var(--text-primary)"
    >
      {initialLetter(displayName)}
    </span>
  {/if}
  {#if active}
    <span
      class="pointer-events-none absolute -bottom-0.5 -right-0.5 box-content {size === 'xs' ? 'h-1.5 w-1.5' : 'h-2 w-2'} rounded-full border-2"
      style:background={muted ? "var(--text-disabled)" : "var(--color-success)"}
      style:border-color="var(--surface-card)"
      title={muted ? "应用已静音" : "正在输出音频"}
    ></span>
  {/if}
</div>
