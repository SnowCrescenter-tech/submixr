<script lang="ts">
  /**
   * 全局底部居中悬浮 Toast 宿主：
   * - 采用深色半透明磨砂胶囊承载瞬态提示，避免文档流插入导致的布局跳动
   * - 支持 ok / info / warn / error 四种状态图标与可选操作按钮（如撤销拉黑）
   */
  import {
    dismissToast,
    pauseToastTimer,
    resumeToastTimer,
    subscribeToasts,
    type ToastItem,
    type ToastKind,
  } from "../../lib/toast";
  import UiIcon, { type UiIconName } from "../icons/UiIcon.svelte";

  let items = $state<ToastItem[]>([]);

  $effect(() => {
    return subscribeToasts((next) => {
      items = next;
    });
  });

  function iconForKind(kind: ToastKind): UiIconName {
    if (kind === "ok") return "check";
    if (kind === "info") return "info";
    return "warning";
  }

  function iconColorForKind(kind: ToastKind): string {
    if (kind === "ok") return "#45d469";
    if (kind === "info") return "#5ac8fa";
    if (kind === "warn") return "#ffb340";
    return "#ff6961";
  }

  function handleActionClick(item: ToastItem) {
    try {
      item.action?.onClick();
    } finally {
      dismissToast(item.id);
    }
  }
</script>

{#if items.length > 0}
  <div
    class="toast-host pointer-events-none fixed bottom-4 left-1/2 z-[150] flex max-w-[calc(100%-24px)] -translate-x-1/2 flex-col items-center gap-2"
    aria-live="polite"
    data-testid="toast-host"
  >
    {#each items as item (item.id)}
      <div
        class="toast-pill pointer-events-auto flex max-w-full items-center gap-2 px-3.5 py-2"
        role={item.kind === "error" ? "alert" : "status"}
        data-testid="toast-item"
        data-toast-kind={item.kind}
        onmouseenter={() => pauseToastTimer(item.id)}
        onmouseleave={() => resumeToastTimer(item.id)}
      >
        <span
          class="inline-flex shrink-0 items-center justify-center"
          style:color={iconColorForKind(item.kind)}
          aria-hidden="true"
        >
          <UiIcon name={iconForKind(item.kind)} size={14} />
        </span>

        <span class="min-w-0 truncate text-[length:var(--text-xs)] font-medium text-[#f5f5f7]">
          {item.message}
        </span>

        {#if item.action}
          <button
            type="button"
            class="toast-action-btn shrink-0"
            onclick={() => handleActionClick(item)}
          >
            {item.action.label}
          </button>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .toast-pill {
    border-radius: var(--radius-pill);
    background: rgb(22 26 36 / 0.92);
    border: 1px solid rgb(255 255 255 / 0.14);
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.28);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    animation: toast-in 180ms var(--ease-apple) both;
  }

  .toast-action-btn {
    padding: 2px 8px;
    margin-left: 2px;
    border: none;
    border-radius: var(--radius-pill);
    background: rgb(255 255 255 / 0.14);
    color: #7cc4ff;
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1.4;
    cursor: pointer;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }

  .toast-action-btn:hover {
    background: rgb(255 255 255 / 0.22);
    color: #ffffff;
  }

  .toast-action-btn:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring-soft);
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.97);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .toast-pill {
      animation: none;
    }
  }

  @media (prefers-reduced-transparency: reduce) {
    .toast-pill {
      background: #181c26;
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
    }
  }

  :global(:root[data-reduced-transparency="true"]) .toast-pill {
    background: #181c26;
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
  }
</style>
