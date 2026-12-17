<script lang="ts">
  /**
   * 双窗口根路由容器（TrayPopover 极简托盘面板 / WorkspaceWindow 独立主工作区）。
   *
   * - `?view=popover`（默认）：380px 定宽托盘浮窗，严格维持单层液态玻璃与零溢出约束
   * - `?view=workspace&tab=apps|settings`：独立 780x560 可调节工作区窗口（应用声音设置 / 详细设置）
   */
  import { onMount } from "svelte";
  import { api, BROWSER_MOCK } from "./lib/api";
  import { subscribeTauriEvents } from "./lib/tauri-events";
  import { ensureLoop } from "./lib/ticker";
  import { initTheme } from "./lib/theme";
  import InstallerWizard from "./components/InstallerWizard.svelte";
  import TrayContextMenu from "./components/TrayContextMenu.svelte";
  import TrayPopover from "./components/TrayPopover.svelte";
  import WorkspaceWindow from "./components/WorkspaceWindow.svelte";
  import ToastHost from "./components/common/ToastHost.svelte";

  type ViewMode = "popover" | "workspace" | "installer" | "tray-menu";
  type WorkspaceTab = "apps" | "devices" | "bluetooth" | "settings";

  function normalizeWorkspaceTab(raw: string | null | undefined): WorkspaceTab {
    if (raw === "settings") return "settings";
    if (raw === "bluetooth") return "bluetooth";
    if (raw === "devices") return "devices";
    return "apps";
  }

  function parseView(): ViewMode {
    if (typeof window === "undefined") return "popover";
    const p = new URLSearchParams(window.location.search);
    const v = p.get("view");
    if (v === "workspace") return "workspace";
    if (v === "installer") return "installer";
    if (v === "tray-menu") return "tray-menu";
    return "popover";
  }

  function parseTab(): WorkspaceTab {
    if (typeof window === "undefined") return "apps";
    const p = new URLSearchParams(window.location.search);
    const pending = (window as unknown as { __pendingWorkspaceTab?: string }).__pendingWorkspaceTab;
    return normalizeWorkspaceTab(p.get("tab") ?? pending);
  }

  const view = $state<ViewMode>(parseView());
  let workspaceTab = $state<WorkspaceTab>(parseTab());

  if (view !== "installer" && view !== "tray-menu") {
    ensureLoop();
  }

  $effect(() => {
    const stopTheme = initTheme();
    return stopTheme;
  });

  onMount(() => {
    // 识别 Win11 原生硬件圆角或 Win10 软件抗锯齿圆角并启用全局错误日志转发
    if (!BROWSER_MOCK) {
      api
        .getWindowFrameInfo()
        .then((info) => {
          document.documentElement.dataset.nativeFrame = info.native_rounded ? "true" : "false";
          document.documentElement.dataset.nativeBackdrop = info.native_backdrop ? "true" : "false";
        })
        .catch(() => {});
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
      workspaceTab = normalizeWorkspaceTab(t);
    };

    // 浏览器调试模式下若带 ?tab=... 参数不覆盖，仅 Tauri 真实窗口主动拉取宿主的 pending tab
    if (!BROWSER_MOCK) {
      api
        .getWorkspaceTab()
        .then((t) => {
          workspaceTab = normalizeWorkspaceTab(t);
        })
        .catch(() => {});
    }

    const offTab = subscribeTauriEvents([
      [
        "workspace-tab",
        (payload) => {
          workspaceTab = normalizeWorkspaceTab(typeof payload === "string" ? payload : null);
        },
      ],
    ]);

    return () => {
      offTab();
      window.removeEventListener("error", onWindowError);
      window.removeEventListener("unhandledrejection", onUnhandledRejection);
    };
  });
</script>

<div
  class="app-shell flex w-full overflow-hidden border {view === 'tray-menu' ? 'min-h-screen' : 'h-screen'}"
  data-view={view}
>
  {#if view === "workspace"}
    <WorkspaceWindow initialTab={workspaceTab} bind:activeTab={workspaceTab} />
  {:else if view === "installer"}
    <InstallerWizard />
  {:else if view === "tray-menu"}
    <TrayContextMenu />
  {:else}
    <TrayPopover />
  {/if}
  {#if view !== "tray-menu"}
    <ToastHost />
  {/if}
</div>

<style>
  .app-shell {
    border-radius: 0;
    border-color: var(--border-default);
    border-top-color: var(--border-highlight);
    /* 纯净不透明分层实底，不依赖透明混合与 DWM 毛玻璃 */
    background-color: var(--surface-window);
    background-image: radial-gradient(
      120% 90% at 0% 0%,
      var(--window-ambient-glow) 0%,
      transparent 62%
    );
    transition:
      background-color var(--dur-theme) var(--ease-apple),
      color var(--dur-theme) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }

  /* Win11 由系统原生承担 8px 硬件圆角与阴影时，撤除前端外边框线 */
  :global(:root[data-native-frame="true"]) .app-shell {
    border-width: 0;
  }

  /* Win10 通过按需透明合成配合前端 10px 抗锯齿圆角与 1px 细边框呈现清晰轮廓 */
  :global(:root[data-native-frame="false"]) .app-shell {
    border-radius: 10px;
  }

  /* 安装/卸载向导使用纯净底色搭配简约品牌 SVG 动画背景 */
  .app-shell[data-view="installer"] {
    background-image: none;
    background-color: var(--installer-bg);
    border-color: var(--installer-border);
    border-top-color: var(--installer-border);
  }

  /* 自定义托盘右键菜单采用纯净卡片实底与细腻轮廓 */
  .app-shell[data-view="tray-menu"] {
    background-image: none;
    background-color: var(--surface-card);
    border-color: var(--border-default);
  }
</style>
