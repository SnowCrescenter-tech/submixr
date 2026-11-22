<script lang="ts">
  /**
   * 应用根组件。
   *
   * 关键契约：
   * - 抽屉展开时窗口宽度由 Rust 侧做 180ms 线性动画（单次/阶段 set_size），前端仅切换布局与透明度。
   * - 根容器使用 `w-full` 而非 `w-screen`（防 125% DPI + 透明窗口宽度塌缩）。
   * - 仅在 `.app-shell` 使用唯一一层 `backdrop-filter`（单层液态玻璃原则）。
   */
  import { api } from "./lib/api";
  import { ensureLoop, gatedInterval } from "./lib/ticker";
  import { initTheme } from "./lib/theme";
  import RouteDrawer from "./components/RouteDrawer.svelte";
  import TrayPopover from "./components/TrayPopover.svelte";

  // 兜底：browser 调试模式未由宿主注入循环时自装受控循环
  ensureLoop();

  let drawerOpen = $state(false);

  async function toggleDrawer() {
    drawerOpen = await api.toggleDrawer();
  }

  // 初始化双色主题并监听系统 AppsUseLightTheme / prefers-color-scheme
  $effect(() => {
    const stopTheme = initTheme();
    return stopTheme;
  });

  // 与 Rust 侧状态对齐（受可见性门控，隐藏时停表）
  $effect(() => {
    const stop = gatedInterval(async () => {
      try {
        const p = await api.getPerf();
        if (p.drawer_expanded !== drawerOpen && p.popover_state !== "hidden") {
          drawerOpen = p.drawer_expanded;
        }
      } catch {
        /* 轮询异常不阻断界面 */
      }
    }, 1000);
    return stop;
  });
</script>

<div
  class="app-shell flex h-screen w-full overflow-hidden border transition-[width,background-color,color,border-color]
         duration-[180ms] ease-out"
>
  <TrayPopover {drawerOpen} onToggleDrawer={toggleDrawer} />
  <RouteDrawer open={drawerOpen} onClose={toggleDrawer} />
</div>

<style>
  .app-shell {
    border-radius: var(--radius-window);
    border-color: var(--border-default);
    border-top-color: var(--border-highlight);
    /* 单层液态玻璃，内部卡片不再嵌套 blur */
    background-color: var(--surface-window);
    backdrop-filter: saturate(var(--saturate-glass)) blur(var(--blur-glass));
    -webkit-backdrop-filter: saturate(var(--saturate-glass)) blur(var(--blur-glass));
    background-image: radial-gradient(
      120% 90% at 0% 0%,
      var(--window-ambient-glow) 0%,
      transparent 62%
    );
    box-shadow: var(--shadow-float);
    transition:
      background-color var(--dur-theme) var(--ease-apple),
      color var(--dur-theme) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
</style>
