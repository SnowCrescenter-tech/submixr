<script lang="ts">
  /**
   * 应用根组件。
   *
   * 关键点：抽屉展开时窗口宽度由 **Rust 侧**做 180ms 线性动画
   * （window.rs 的 animate_width），前端只负责切布局。
   *
   * 为什么动画在 host 侧：
   * - DWM 透明窗口的 CSS transition 在改变 OS 窗口尺寸时不可靠（会闪烁）
   * - host 侧 set_size 是同步的，能保证 380→720 与内容切换对齐
   *
   * 前端这里用 150ms 的透明度过渡配合（不参与宽度计算）。
   */
  import { api } from "./lib/api";
  import { ensureLoop, gatedInterval } from "./lib/ticker";
  import RouteDrawer from "./components/RouteDrawer.svelte";
  import TrayPopover from "./components/TrayPopover.svelte";

  // 兜底：host 未安装循环时（dev 浏览器直开）自己装一个
  ensureLoop();

  let drawerOpen = $state(false);

  async function toggleDrawer() {
    // Rust 侧负责窗口宽度动画，返回新的展开态
    drawerOpen = await api.toggleDrawer();
  }

  // 与 Rust 状态对齐（托盘菜单也能切抽屉，所以需要同步）
  $effect(() => {
    // 同样必须门控：隐藏时停表
    const stop = gatedInterval(async () => {
      try {
        const p = await api.getPerf();
        if (p.drawer_expanded !== drawerOpen && p.popover_state !== "hidden") {
          drawerOpen = p.drawer_expanded;
        }
      } catch {
        /* ignore */
      }
    }, 1000);
    return stop;
  });
</script>

<!--
  根容器宽度：`w-full` 而非 `w-screen`（M9 修的真实渲染 bug）

  # 为什么不能用 `w-screen`

  `w-screen` 展开为 `width: 100vw`。`100vw` 是**视口**宽度，
  在 WebView2 + 透明窗口（WS_EX_LAYERED）+ 125% 缩放的组合下
  会算出与 `innerWidth` 不一致的值。

  实测：DOM 报告 `innerWidth=380 / appW=380 / mainW=380` 全部正常，
  但渲染出来的内容只占约 60px 宽，右侧大片空白、文字被截断
  （「PAT」应为更长的文字、「输出」「原设」都不完整）。

  改为 `w-full`（= `width:100%`，相对 `#app`）后宽度链路变成
  纯百分比：`#app(380) → 根 div(380) → TrayPopover(380)`，
  不再依赖 `vw` 的视口计算。

  视觉结果与用户期望一致：铺满整个 380px 浮窗。
-->
<!--
  M10：外观改为 Apple 液态玻璃语言。

  - 只有**这一层**做 backdrop-filter（tokens 里的 --blur-glass / --saturate-glass）。
    Apple 原则 §12：毛玻璃不要叠加两层半透明，否则会发灰、失去通透感。
    内部卡片一律用不透明度分层，不再各自 blur。
  - 品牌主色 #007AFF 的极淡染色让窗口本身带一点冷调，不是死灰。
-->
<div
  class="app-shell flex h-screen w-full overflow-hidden border transition-[width]
         duration-[180ms] ease-out"
>
  <TrayPopover drawerOpen={drawerOpen} onToggleDrawer={toggleDrawer} />
  <RouteDrawer open={drawerOpen} />
</div>

<style>
  .app-shell {
    border-radius: var(--radius-window);
    border-color: var(--border-default);
    /* 液态玻璃：一层，不叠 */
    background: var(--surface-window);
    backdrop-filter: saturate(var(--saturate-glass)) blur(var(--blur-glass));
    -webkit-backdrop-filter: saturate(var(--saturate-glass)) blur(var(--blur-glass));
    /* 极轻的品牌色氛围（左上角），让平面玻璃有一点纵深 */
    background-image: radial-gradient(
      120% 90% at 0% 0%,
      rgb(0 122 255 / 0.07) 0%,
      transparent 62%
    );
    box-shadow: var(--shadow-float);
  }
</style>
