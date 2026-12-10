<script lang="ts">
  /**
   * 应用头像徽章：优先显示进程提取真实图标，回退展示首字母；支持在线发声绿点指示。
   */
  import { initialLetter } from "../../lib/utils/format";

  interface Props {
    displayName: string;
    iconDataUrl?: string | null;
    active?: boolean;
    size?: "xs" | "sm" | "md";
  }

  let {
    displayName,
    iconDataUrl = null,
    active = false,
    size = "sm",
  }: Props = $props();
</script>

<div
  class="relative flex shrink-0 items-center justify-center {size === 'md'
    ? 'h-10 w-10 rounded-xl'
    : size === 'xs'
      ? 'h-6 w-6 rounded-md'
      : 'h-9 w-9 rounded-full'}"
  style:background="var(--surface-inset)"
>
  {#if iconDataUrl}
    <img
      src={iconDataUrl}
      alt={displayName}
      class="{size === 'md' ? 'h-7 w-7' : size === 'xs' ? 'h-4 w-4' : 'h-6 w-6'} rounded-md object-contain"
    />
  {:else}
    <span
      class="font-semibold {size === 'md'
        ? 'text-[length:var(--text-base)]'
        : size === 'xs'
          ? 'text-[10px]'
          : 'text-[length:var(--text-sm)]'}"
      style:color="var(--text-primary)"
    >
      {initialLetter(displayName)}
    </span>
  {/if}
  {#if active}
    <span
      class="absolute -bottom-0.5 -right-0.5 {size === 'xs' ? 'h-2 w-2' : 'h-2.5 w-2.5'} rounded-full border-2"
      style:background="var(--color-success)"
      style:border-color="var(--surface-card)"
      title="正在输出音频"
    ></span>
  {/if}
</div>
