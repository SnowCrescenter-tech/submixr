<script lang="ts">
  /**
   * 全局底部居中悬浮 Toast 宿主：
   * - 使用原生 popover="manual" 进入浏览器 Top Layer，绝不被 <dialog>.showModal() 遮挡
   * - 常驻独立 polite / assertive 读屏播报槽，避免动态挂载导致无障碍漏报
   * - 纯实底高对比表面（零 backdrop-filter），支持悬停/聚焦暂停计时与可中断进出过渡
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
  let hostEl: HTMLDivElement | undefined = $state();

  const politeAnnouncement = $derived(
    items
      .filter((item) => !item.exiting && item.kind !== "error")
      .map((item) => item.message)
      .at(-1) ?? "",
  );
  const assertiveAnnouncement = $derived(
    items
      .filter((item) => !item.exiting && item.kind === "error")
      .map((item) => item.message)
      .at(-1) ?? "",
  );

  $effect(() => {
    return subscribeToasts((next) => {
      items = next;
    });
  });

  // 使用原生 Top Layer 托管，确保模态 <dialog> 开启时 Toast 与撤销按钮仍可清晰可见与点击
  $effect(() => {
    if (!hostEl) return;
    const hasItems = items.length > 0;
    try {
      if (hasItems && !hostEl.matches(":popover-open")) {
        hostEl.showPopover?.();
      } else if (!hasItems && hostEl.matches(":popover-open")) {
        hostEl.hidePopover?.();
      }
    } catch {
      /* 降级环境下保留 fixed z-[160] 展示 */
    }
  });

  function iconForKind(kind: ToastKind): UiIconName {
    if (kind === "ok") return "check";
    if (kind === "info") return "info";
    return "warning";
  }

  function iconColorForKind(kind: ToastKind): string {
    if (kind === "ok") return "var(--color-success-text)";
    if (kind === "info") return "var(--color-info-text)";
    if (kind === "warn") return "var(--color-warning-text)";
    return "var(--color-danger-text)";
  }

  function handleActionClick(item: ToastItem) {
    try {
      item.action?.onClick();
    } finally {
      dismissToast(item.id);
    }
  }
</script>

<!-- 常驻语义播报槽，确保动态插入的提示稳定触发屏幕阅读器播报 -->
<div class="sr-only" role="status" aria-live="polite" aria-atomic="true">
  {politeAnnouncement}
</div>
<div class="sr-only" role="alert" aria-live="assertive" aria-atomic="true">
  {assertiveAnnouncement}
</div>

<div
  bind:this={hostEl}
  popover="manual"
  class="toast-host"
  class:is-empty={items.length === 0}
  data-testid="toast-host"
>
  {#each items as item (item.id)}
    <div
      role="group"
      aria-label="通知提示"
      class="toast-pill pointer-events-auto flex max-w-full items-center gap-2 px-3.5 py-2"
      class:is-exiting={Boolean(item.exiting)}
      data-testid="toast-item"
      data-toast-kind={item.kind}
      onmouseenter={() => pauseToastTimer(item.id)}
      onmouseleave={() => resumeToastTimer(item.id)}
      onfocusin={() => pauseToastTimer(item.id)}
      onfocusout={(e) => {
        const next = e.relatedTarget as Node | null;
        if (!next || !e.currentTarget.contains(next)) {
          resumeToastTimer(item.id);
        }
      }}
    >
      <span
        class="inline-flex shrink-0 items-center justify-center"
        style:color={iconColorForKind(item.kind)}
        aria-hidden="true"
      >
        <UiIcon name={iconForKind(item.kind)} size={14} />
      </span>

      <span
        class="toast-msg min-w-0 text-[length:var(--text-xs)] font-medium"
        title={item.message}
      >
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

<style>
  .toast-host {
    position: fixed;
    inset: auto 12px 16px 12px;
    z-index: 160;
    margin: 0 auto;
    padding: 0;
    border: 0;
    background: transparent;
    overflow: visible;
    pointer-events: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    max-width: min(460px, calc(100vw - 24px));
    width: max-content;
  }

  .toast-host.is-empty {
    display: none;
  }

  .toast-pill {
    max-width: 100%;
    border-radius: var(--radius-lg);
    background: var(--surface-float);
    border: 1px solid var(--border-float);
    box-shadow: var(--shadow-float);
    color: var(--text-primary);
    opacity: 1;
    transform: translateY(0) scale(1);
    transition:
      transform 200ms var(--ease-out-expo),
      opacity 180ms var(--ease-out-expo);
  }

  @starting-style {
    .toast-pill {
      opacity: 0;
      transform: translateY(8px) scale(0.96);
    }
  }

  .toast-pill.is-exiting {
    opacity: 0;
    transform: translateY(6px) scale(0.97);
    pointer-events: none;
    transition:
      transform 140ms var(--ease-out-expo),
      opacity 130ms var(--ease-out-expo);
  }

  .toast-msg {
    color: var(--text-primary);
    line-height: 1.45;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .toast-action-btn {
    min-height: 24px;
    padding: 2px 9px;
    margin-left: 2px;
    border: 1px solid var(--border-info);
    border-radius: var(--radius-pill);
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1.3;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-out-expo),
      transform var(--dur-instant) var(--ease-out-expo);
  }

  .toast-action-btn:hover {
    background: var(--color-accent-fill);
    color: var(--text-on-accent);
  }

  .toast-action-btn:active {
    transform: scale(0.97);
  }

  .toast-action-btn:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: 2px;
  }

  @media (prefers-reduced-motion: reduce) {
    .toast-pill,
    .toast-pill.is-exiting {
      transform: none;
      transition: opacity 120ms ease;
    }
  }
</style>
