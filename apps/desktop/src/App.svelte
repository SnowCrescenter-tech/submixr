<script lang="ts">
  /**
   * 双窗口根路由容器（TrayPopover 极简托盘面板 / WorkspaceWindow 独立主工作区）。
   *
   * - `?view=popover`（默认）：380px 定宽托盘浮窗，严格维持单层液态玻璃与零溢出约束
   * - `?view=workspace&tab=apps|settings`：独立 780x560 可调节工作区窗口（应用声音设置 / 详细设置）
   */
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api, BROWSER_MOCK } from "./lib/api";
  import { ensureLoop } from "./lib/ticker";
  import { hydrateGlassOpacity, initTheme } from "./lib/theme";
  import InstallerWizard from "./components/InstallerWizard.svelte";
  import TrayPopover from "./components/TrayPopover.svelte";
  import WorkspaceWindow from "./components/WorkspaceWindow.svelte";

  type ViewMode = "popover" | "workspace" | "installer";
  type WorkspaceTab = "apps" | "settings";

  function parseView(): ViewMode {
    if (typeof window === "undefined") return "popover";
    const p = new URLSearchParams(window.location.search);
    const v = p.get("view");
    if (v === "workspace") return "workspace";
    if (v === "installer") return "installer";
    return "popover";
  }

  function parseTab(): WorkspaceTab {
    if (typeof window === "undefined") return "apps";
    const p = new URLSearchParams(window.location.search);
    const pending = (window as unknown as { __pendingWorkspaceTab?: string }).__pendingWorkspaceTab;
    const raw = p.get("tab") ?? pending;
    return raw === "settings" ? "settings" : "apps";
  }

  const view = $state<ViewMode>(parseView());
  let workspaceTab = $state<WorkspaceTab>(parseTab());

  if (view !== "installer") {
    ensureLoop();
  }

  $effect(() => {
    const stopTheme = initTheme();
    return stopTheme;
  });

  onMount(() => {
    // 识别 Win11 原生 DWM 圆角框并同步持久化毛玻璃透明度 + 全局错误日志转发
    if (!BROWSER_MOCK) {
      api
        .getWindowFrameInfo()
        .then((info) => {
          if (info.native_rounded) {
            document.documentElement.dataset.nativeFrame = "true";
          }
          document.documentElement.dataset.nativeBackdrop = info.native_backdrop ? "true" : "false";
        })
        .catch(() => {});

      if (view !== "installer") {
        api
          .getAppSettings()
          .then((cfg) => {
            if (typeof cfg.glass_opacity === "number") {
              hydrateGlassOpacity(cfg.glass_opacity);
            }
          })
          .catch(() => {});
      }
    }

    const onWindowError = (ev: ErrorEvent) => {
      void api.appendFrontendLog("ERROR", view, ev.message || "未捕获脚本错误").catch(() => {});
    };
    const onUnhandledRejection = (ev: PromiseRejectionEvent) => {
      void api
        .appendFrontendLog("ERROR", view, `UnhandledRejection: ${String(ev.reason)}`)
        .catch(() => {});
    };
    window.addEventListener("error", onWindowError);
    window.addEventListener("unhandledrejection", onUnhandledRejection);

    if (view !== "workspace") {
      return () => {
        window.removeEventListener("error", onWindowError);
        window.removeEventListener("unhandledrejection", onUnhandledRejection);
      };
    }

    const w = window as unknown as {
      __setWorkspaceTab?: (tab: string) => void;
    };
    w.__setWorkspaceTab = (t: string) => {
      workspaceTab = t === "settings" ? "settings" : "apps";
    };

    // 浏览器调试模式下若带 ?tab=... 参数不覆盖，仅 Tauri 真实窗口主动拉取宿主的 pending tab
    if (!BROWSER_MOCK) {
      api
        .getWorkspaceTab()
        .then((t) => {
          workspaceTab = t === "settings" ? "settings" : "apps";
        })
        .catch(() => {});
    }

    let unlisten: (() => void) | undefined;
    if (!BROWSER_MOCK) {
      listen<string>("workspace-tab", (ev) => {
        workspaceTab = ev.payload === "settings" ? "settings" : "apps";
      })
        .then((fn) => {
          unlisten = fn;
        })
        .catch(() => {});
    }

    return () => {
      unlisten?.();
      window.removeEventListener("error", onWindowError);
      window.removeEventListener("unhandledrejection", onUnhandledRejection);
    };
  });
</script>

<div
  class="app-shell flex h-screen w-full overflow-hidden border"
  data-view={view}
>
  {#if view === "workspace"}
    <WorkspaceWindow initialTab={workspaceTab} bind:activeTab={workspaceTab} />
  {:else if view === "installer"}
    <InstallerWizard />
  {:else}
    <TrayPopover />
  {/if}
</div>

<style>
  .app-shell {
    border-radius: var(--radius-window);
    border-color: var(--border-default);
    border-top-color: var(--border-highlight);
    /* 单层液态玻璃，内部卡片与浮层绝不叠加 blur */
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

  /* Win11 DWM 原生承担唯一 8px 抗锯齿圆角与系统阴影时，撤除前端重复圆角/边线/阴影彻底消除双圆角 */
  :global(:root[data-native-frame="true"]) .app-shell {
    border-radius: 0;
    border-width: 0;
    box-shadow: none;
  }

  /* 当系统原生 Mica/Acrylic 材质生效时，取消 WebView2 顶层 CSS 重复全屏模糊，彻底解放拖动与 GPU 合成 */
  :global(:root[data-native-backdrop="true"]) .app-shell {
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
  }

  /* 安装/卸载向导不使用毛玻璃，改用纯净底色搭配简约品牌 SVG 动画背景 */
  .app-shell[data-view="installer"] {
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
    background-image: none;
    background-color: var(--installer-bg);
    border-color: var(--installer-border);
    border-top-color: var(--installer-border);
  }
</style>
