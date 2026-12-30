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
  type SettingsSection = "general" | "denoise" | "engine" | "appearance";

  interface ParsedWorkspaceRoute {
    tab: WorkspaceTab;
    section: SettingsSection | null;
    detailExe: string | null;
  }

  function parseWorkspaceRoute(raw: string | null | undefined): ParsedWorkspaceRoute {
    const value = raw?.trim() ?? "";
    if (value === "settings") return { tab: "settings", section: null, detailExe: null };
    if (value.startsWith("settings:")) {
      const sec = value.slice("settings:".length);
      const validSec =
        sec === "general" || sec === "denoise" || sec === "engine" || sec === "appearance"
          ? sec
          : null;
      return { tab: "settings", section: validSec, detailExe: null };
    }
    if (value === "bluetooth") return { tab: "bluetooth", section: null, detailExe: null };
    if (value === "devices") return { tab: "devices", section: null, detailExe: null };
    if (value.startsWith("apps:")) {
      const exe = value.slice("apps:".length).trim();
      return { tab: "apps", section: null, detailExe: exe || null };
    }
    return { tab: "apps", section: null, detailExe: null };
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

  function parseInitialRoute(): ParsedWorkspaceRoute {
    if (typeof window === "undefined") {
      return { tab: "apps", section: null, detailExe: null };
    }
    const p = new URLSearchParams(window.location.search);
    const pending = (window as unknown as { __pendingWorkspaceTab?: string }).__pendingWorkspaceTab;
    const base = parseWorkspaceRoute(p.get("tab") ?? pending);
    const secParam = p.get("section");
    if (
      !base.section &&
      (secParam === "general" ||
        secParam === "denoise" ||
        secParam === "engine" ||
        secParam === "appearance")
    ) {
      base.section = secParam;
    }
    const detailParam = p.get("detail")?.trim();
    if (!base.detailExe && detailParam) {
      base.detailExe = detailParam;
    }
    return base;
  }

  const initialRoute = parseInitialRoute();
  const view = $state<ViewMode>(parseView());
  let workspaceTab = $state<WorkspaceTab>(initialRoute.tab);
  let workspaceSection = $state<SettingsSection | null>(initialRoute.section);
  let workspaceDetailExe = $state<string | null>(initialRoute.detailExe);
  let workspaceRouteNonce = $state(0);

  function applyWorkspaceRoute(raw: string | null | undefined) {
    const next = parseWorkspaceRoute(raw);
    workspaceTab = next.tab;
    workspaceSection = next.section;
    workspaceDetailExe = next.detailExe;
    workspaceRouteNonce += 1;
  }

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
      applyWorkspaceRoute(t);
    };

    // 浏览器调试模式下若带 ?tab=... 参数不覆盖，仅 Tauri 真实窗口主动拉取宿主的 pending tab
    if (!BROWSER_MOCK) {
      api
        .getWorkspaceTab()
        .then((t) => {
          applyWorkspaceRoute(t);
        })
        .catch(() => {});
    }

    const offTab = subscribeTauriEvents([
      [
        "workspace-tab",
        (payload) => {
          applyWorkspaceRoute(typeof payload === "string" ? payload : null);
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
    <WorkspaceWindow
      initialTab={workspaceTab}
      bind:activeTab={workspaceTab}
      requestedSection={workspaceSection}
      requestedExe={workspaceDetailExe}
      routeNonce={workspaceRouteNonce}
    />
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
    /* 纯净不透明分层实底，不依赖透明混合与 DWM 毛玻璃 */
    background-color: var(--surface-window);
    transition: border-color var(--dur-fast) var(--ease-apple);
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
    background-color: var(--installer-bg);
    border-color: var(--installer-border);
  }

  /* 自定义托盘右键菜单采用纯净卡片实底与细腻轮廓 */
  .app-shell[data-view="tray-menu"] {
    background-color: var(--surface-card);
    border-color: var(--border-default);
  }

  /* 两个托盘窗口共用紧凑版排印，避免更改工作区和安装向导的字号。 */
  .app-shell:is([data-view="popover"], [data-view="tray-menu"]) {
    --font-sans: -apple-system, BlinkMacSystemFont, "SF Pro Display", "SF Pro Text",
      "Inter", "PingFang SC", "Microsoft YaHei", "Segoe UI", sans-serif;
    --text-xs: 12.5px;
    --text-sm: 13.5px;
    --text-base: 14.5px;
    --text-md: 16.5px;
    font-family: var(--font-sans);
  }

  /* 系统要求增强对比度或减弱透明度时继续使用全局无障碍配色。 */
  @media (prefers-contrast: no-preference) and (prefers-reduced-transparency: no-preference) {
    /* 仅在音量浮窗恢复底色和音量刻度的渐变，其他窗口的选中态仍用纯色。 */
    .app-shell[data-view="popover"] {
      --msl-vol-bg: linear-gradient(90deg, #0070e8, #2494ff);
      --msl-level-overlay: linear-gradient(90deg, rgb(125 216 255 / 0.72), rgb(190 238 255 / 0.92));
      --popover-glow: rgb(0 122 255 / 0.07);
      background-image: radial-gradient(120% 90% at 0% 0%, var(--popover-glow), transparent 62%);
    }

    :global(:root[data-theme="light"]) .app-shell[data-view="popover"] {
      --msl-vol-bg: linear-gradient(90deg, #0066d6, #1a84ff);
      --msl-level-overlay: linear-gradient(90deg, rgb(158 222 255 / 0.62), rgb(255 255 255 / 0.72));
      --popover-glow: rgb(0 122 255 / 0.045);
    }

    :global(:root:not([data-theme="light"])) .app-shell:is([data-view="popover"], [data-view="tray-menu"]) {
      --surface-window: #0e1015;
      --surface-card: #191d26;
      --surface-card-hover: #1f242f;
      --surface-inset: #13171f;
      --surface-inset-hover: #1b202b;
      --surface-control: #1f2430;
      --surface-control-hover: #262c3a;
      --surface-float: #222731;
      --border-subtle: rgb(255 255 255 / 0.07);
      --border-card: var(--border-subtle);
      --border-default: rgb(255 255 255 / 0.11);
      --border-float: rgb(255 255 255 / 0.14);
      --text-tertiary: #b2b2bc;
      --text-quaternary: #a6a6b0;
      --shadow-card: 0 2px 10px -2px rgb(0 0 0 / 0.36);
      --shadow-control: 0 1px 2px rgb(0 0 0 / 0.24);
      --shadow-float: 0 12px 32px rgb(0 0 0 / 0.45);
    }

    :global(:root[data-theme="light"]) .app-shell:is([data-view="popover"], [data-view="tray-menu"]) {
      --text-secondary: #3a3a40;
      --text-tertiary: #43434a;
      --text-quaternary: #4b4b52;
      --shadow-card: 0 1px 3px rgb(15 23 42 / 0.04);
      --shadow-float: 0 8px 24px rgb(0 0 0 / 0.12);
    }
  }
</style>
