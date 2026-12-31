import { tick } from "svelte";

/** 主导航和设置页签共用。切换时回弹，窗口缩放与实验入口增减时直接归位。 */
export function underline(node: HTMLElement, value: string) {
  const ink = node.querySelector<HTMLElement>(".tab-ink")!;
  let current = value;
  let motion: Animation | undefined;
  let labelMotion: Animation | undefined;

  function place(animate = false) {
    const target = node.querySelector<HTMLElement>('[aria-current="page"], [aria-selected="true"]');
    if (!target) {
      ink.hidden = true;
      return;
    }
    const left = target.offsetLeft + 8;
    const width = target.offsetWidth - 16;
    const previous = ink.getBoundingClientRect();
    const delta = previous.left + previous.width / 2 - node.getBoundingClientRect().left - left - width / 2;
    ink.hidden = false;
    motion?.cancel();
    labelMotion?.cancel();
    ink.style.left = left + "px";
    ink.style.width = width + "px";
    if (!animate || !previous.width || matchMedia("(prefers-reduced-motion: reduce)").matches) return;

    // 取当前可见位置作起点，连续快速切换时指示线也不会跳回上一个终点。
    motion = ink.animate([
      { transform: `translateX(${delta}px) scaleX(${previous.width / width})` },
      { offset: 0.43, transform: `translateX(${delta * 0.32}px) scale(1.16, 0.91)` },
      { offset: 0.72, transform: `translateX(${-Math.sign(delta) * 3}px) scale(0.96, 1.05)` },
      { transform: "none" },
    ], { duration: 340, easing: "cubic-bezier(.25,.65,.35,1)" });
    labelMotion = target.animate(
      [{ transform: "scale(.94)" }, { transform: "scale(1.045)" }, { transform: "none" }],
      { duration: 340 },
    );
  }

  const observer = new ResizeObserver(() => place());
  observer.observe(node);
  return {
    async update(next: string) {
      current = next;
      await tick();
      if (node.isConnected && current === next) place(true);
    },
    destroy() {
      observer.disconnect();
      motion?.cancel();
      labelMotion?.cancel();
    },
  };
}
