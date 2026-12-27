<script lang="ts">
  /**
   * 通用滚动边缘羽化容器：
   * - 上方存在已滚出内容时：呈现渐隐高斯模糊过渡层，替代生硬边界裁切
   * - 下方仍有待滚内容时：呈现平滑底部渐隐提示层，滚到底部自动隐去
   */
  import { onMount, type Snippet } from "svelte";
  import { BROWSER_MOCK } from "../../lib/api";
  import { onVisibilityChange, visible } from "../../lib/ticker";

  interface Props {
    class?: string;
    contentClass?: string;
    testId?: string;
    fadeBg?: string;
    topBlur?: boolean;
    children: Snippet;
  }

  let {
    class: hostClass = "",
    contentClass = "",
    testId,
    fadeBg = "var(--surface-window)",
    topBlur = true,
    children,
  }: Props = $props();

  let viewportEl: HTMLDivElement | undefined = $state();
  let canScrollUp = $state(false);
  let canScrollDown = $state(false);
  let isScrolling = $state(false);
  let rafId: number | null = null;
  let scrollHideTimer: number | null = null;

  function measureEdges() {
    if (!viewportEl) {
      canScrollUp = false;
      canScrollDown = false;
      return;
    }
    const { scrollTop, clientHeight, scrollHeight } = viewportEl;
    const hasOverflow = scrollHeight - clientHeight > 3;
    canScrollUp = hasOverflow && scrollTop > 2;
    canScrollDown = hasOverflow && scrollTop + clientHeight < scrollHeight - 2;
  }

  function scheduleMeasure() {
    if (!BROWSER_MOCK && !visible()) return;
    if (rafId !== null) return;
    rafId = window.requestAnimationFrame(() => {
      rafId = null;
      measureEdges();
    });
  }

  function handleScroll() {
    // 滚动期间短暂淡入极细滚动条，停止滚动 700ms 后自动隐去
    isScrolling = true;
    if (scrollHideTimer !== null) {
      window.clearTimeout(scrollHideTimer);
    }
    scrollHideTimer = window.setTimeout(() => {
      scrollHideTimer = null;
      isScrolling = false;
    }, 700);
    scheduleMeasure();
  }

  onMount(() => {
    if (BROWSER_MOCK || visible()) {
      measureEdges();
    }
    const ro = new ResizeObserver(() => scheduleMeasure());
    const mo = new MutationObserver((changes) => {
      for (const change of changes) {
        for (const node of change.removedNodes) {
          if (node instanceof Element) ro.unobserve(node);
        }
        for (const node of change.addedNodes) {
          if (node instanceof Element) ro.observe(node);
        }
      }
      scheduleMeasure();
    });
    if (viewportEl) {
      ro.observe(viewportEl);
      for (const child of Array.from(viewportEl.children)) ro.observe(child);
      mo.observe(viewportEl, { childList: true });
    }
    const offVis = onVisibilityChange((v) => {
      if (v) scheduleMeasure();
    });
    return () => {
      offVis();
      mo.disconnect();
      ro.disconnect();
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
        rafId = null;
      }
      if (scrollHideTimer !== null) {
        window.clearTimeout(scrollHideTimer);
        scrollHideTimer = null;
      }
    };
  });
</script>

<div
  class="scroll-fade-host relative flex min-h-0 flex-1 flex-col overflow-hidden {hostClass}"
  style:--scroll-fade-bg={fadeBg}
>
  <div
    bind:this={viewportEl}
    class="scroll-fade-viewport min-h-0 flex-1 overflow-y-auto pb-3 {contentClass}"
    class:is-scrolling={isScrolling}
    data-testid={testId}
    onscroll={handleScroll}
  >
    {@render children()}
  </div>

  <!-- 顶部高斯模糊过渡遮罩（上方有已滚出内容时淡入） -->
  <div
    class="scroll-fade-top pointer-events-none"
    class:scroll-fade-top-blur={topBlur}
    class:is-visible={canScrollUp}
    aria-hidden="true"
  ></div>

  <!-- 底部渐隐提示遮罩（下方仍有未滚完内容时淡入） -->
  <div
    class="scroll-fade-bottom-edge pointer-events-none"
    class:is-visible={canScrollDown}
    aria-hidden="true"
  ></div>
</div>
