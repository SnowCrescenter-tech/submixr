<script lang="ts">
  /**
   * 现代自制安装 / 卸载向导（680×520 无边框液态玻璃窗体，深浅主题自适应）。
   *
   * 彻底解决旧版 NSIS 向导的三处痛点：
   * 1. 页面散乱与高 DPI 挤占 -> 清晰 4 步结构，底栏固定操作栏，关键确认区免滚动一屏可见
   * 2. USB 断开确认框藏在角落无法勾选 -> 仅在开启驱动安装/卸载时展开醒目风险卡与整行可点复选框
   * 3. 后台全异步流式进度（不弹黑框），安装完毕以标准非提权身份拉起主程序
   */
  import { onMount, tick } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    InstallerContext,
    InstallerProgressEvent,
    InstallerProgressSnapshot,
    RestorePointResult,
    UsbBootCheck,
  } from "../lib/api";
  import {
    subscribeTheme,
    toggleTheme,
    subscribeBrandIcon,
    type ResolvedTheme,
    type BrandIconVariant,
  } from "../lib/theme";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  type InstallStep = 1 | 2 | 3 | 4;
  type UninstallStep = 1 | 2 | 3;

  let theme = $state<ResolvedTheme>("dark");
  let brandIcon = $state<BrandIconVariant>("dark");

  let ctx = $state<InstallerContext>({
    mode: "install",
    version: "0.1.0",
    default_install_dir: "C:\\Program Files\\Submixr",
    existing_install_dir: null,
    existing_version: null,
    driver_payload_available: true,
    driver_installed: false,
    is_admin: true,
  });

  // 预检与许可
  let usbCheckLoading = $state(true);
  let usbCheck = $state<UsbBootCheck | null>(null);
  let showUsbDetails = $state(false);
  let showLicenseNotes = $state(false);

  // 安装选项
  let installStep = $state<InstallStep>(1);
  let installDir = $state("C:\\Program Files\\Submixr");
  let installDriver = $state(true);
  let createDesktopShortcut = $state(true);
  let riskAcknowledged = $state(false);
  let restoreBusy = $state(false);
  let restoreResult = $state<RestorePointResult | null>(null);
  let launchAfterInstall = $state(true);

  // 卸载选项
  let uninstallStep = $state<UninstallStep>(1);
  let uninstallDriver = $state(false);
  let uninstallRiskAck = $state(false);
  let purgeConfig = $state(false);

  // 进度与日志
  let percent = $state(0);
  let stepTitle = $state("准备中…");
  let currentMsg = $state("正在准备环境…");
  let logs = $state<string[]>([]);
  let showLogs = $state(false);
  let finishError = $state<string | null>(null);
  let finishWarning = $state<string | null>(null);
  let finalDriverInstalled = $state(false);
  let submitError = $state<string | null>(null);
  let logBoxEl: HTMLDivElement | undefined = $state();
  let lastProgressSeq = 0;

  const isRunning = $derived(
    (ctx.mode === "install" && installStep === 3) ||
      (ctx.mode === "uninstall" && uninstallStep === 2),
  );
  const usbBootBlocked = $derived(usbCheck !== null && usbCheck.status !== "ok");
  const canStartInstall = $derived(
    !usbBootBlocked &&
      installDir.trim().length > 0 &&
      (!installDriver || riskAcknowledged),
  );
  const canStartUninstall = $derived(!uninstallDriver || uninstallRiskAck);

  $effect(() => {
    return subscribeTheme((t) => (theme = t));
  });
  $effect(() => {
    return subscribeBrandIcon((v) => (brandIcon = v));
  });

  function scrollLogToBottom() {
    void tick().then(() => {
      if (logBoxEl) logBoxEl.scrollTop = logBoxEl.scrollHeight;
    });
  }

  function pushProgressEvent(ev: InstallerProgressEvent) {
    percent = ev.percent;
    stepTitle = ev.step_title;
    currentMsg = ev.message;
    if (ev.driver_installed !== null) {
      finalDriverInstalled = ev.driver_installed;
    }
    if (ev.warning) {
      finishWarning = ev.warning;
    }
    if (ev.message && ev.kind !== "done") {
      logs = [...logs.slice(-199), `[${ev.percent}%] ${ev.message}`];
      scrollLogToBottom();
    }
    if (ev.kind === "done") {
      if (ctx.mode === "install") installStep = 4;
      else uninstallStep = 3;
    } else if (ev.kind === "error") {
      finishError = ev.message;
      if (ctx.mode === "install") installStep = 4;
      else uninstallStep = 3;
    }
  }

  function applyProgressSnapshot(snap: InstallerProgressSnapshot) {
    if (snap.kind === "idle" || snap.seq <= lastProgressSeq) return;
    lastProgressSeq = snap.seq;
    percent = snap.percent;
    stepTitle = snap.step_title;
    currentMsg = snap.message;
    if (snap.driver_installed !== null) {
      finalDriverInstalled = snap.driver_installed;
    }
    if (snap.warning) {
      finishWarning = snap.warning;
    }
    if (snap.logs.length > 0 && snap.logs.length >= logs.length) {
      logs = snap.logs;
      scrollLogToBottom();
    }
    if (snap.kind === "done") {
      if (ctx.mode === "install") installStep = 4;
      else uninstallStep = 3;
    } else if (snap.kind === "error") {
      finishError = snap.message;
      if (ctx.mode === "install") installStep = 4;
      else uninstallStep = 3;
    }
  }

  // 双保险轮询兜底：即便事件信道在极端环境被延迟/阻断，也能每 350ms 从后端同步最新进度与日志
  $effect(() => {
    if (BROWSER_MOCK || !isRunning) return;
    let alive = true;
    const poll = () => {
      if (!alive) return;
      api
        .installerGetProgress()
        .then((snap) => {
          if (alive) applyProgressSnapshot(snap);
        })
        .catch(() => {});
    };
    poll();
    const timer = window.setInterval(poll, 350);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  });

  onMount(() => {
    const sp =
      typeof window !== "undefined" ? new URLSearchParams(window.location.search) : null;
    const stepParam = sp?.get("step");

    void (async () => {
      try {
        const info = await api.installerGetContext();
        ctx = info;
        installDir = info.default_install_dir;
        installDriver = info.driver_payload_available;
        finalDriverInstalled = info.driver_installed;

        if (BROWSER_MOCK && stepParam) {
          const n = Number(stepParam);
          if (info.mode === "install" && n >= 1 && n <= 4) {
            installStep = n as InstallStep;
            if (n === 3) {
              percent = 74;
              stepTitle = "正在安装虚拟音频驱动";
              currentMsg = "正在核对驱动 SHA256 与微软 WHQL 数字签名…";
              logs = [
                "[10%] 停止运行中的 Submixr 主程序…",
                "[30%] 已部署应用程序与驱动验签包",
                "[55%] 已注册开始菜单快捷方式与 64 位卸载条目",
                "[74%] 校验 usbip2_ude.cat / usbip2_filter.cat 通过，正在执行 pnputil",
              ];
            } else if (n === 4) {
              percent = 100;
              stepTitle = "安装已完成";
              finalDriverInstalled = true;
            }
          } else if (info.mode === "uninstall" && n >= 1 && n <= 3) {
            uninstallStep = n as UninstallStep;
          }
        }
      } catch (e) {
        submitError = String(e);
      }
    })();

    void (async () => {
      usbCheckLoading = true;
      try {
        usbCheck = await api.installerCheckUsbBoot();
      } catch (e) {
        usbCheck = {
          status: "unknown",
          exit_code: 2,
          summary: `无法完成启动盘预检：${String(e)}`,
          details: [],
        };
      } finally {
        usbCheckLoading = false;
      }
    })();

    let unlisten: (() => void) | undefined;
    if (!BROWSER_MOCK) {
      listen<InstallerProgressEvent>("installer-progress", (ev) => {
        pushProgressEvent(ev.payload);
      })
        .then((fn) => (unlisten = fn))
        .catch((err) => {
          console.warn("[installer] 实时事件监听初始化失败，自动切入状态轮询：", err);
        });
    }
    return () => unlisten?.();
  });

  async function pickFolder() {
    const picked = await api.installerPickDirectory(installDir);
    if (picked) installDir = picked;
  }

  async function handleRestorePoint() {
    if (restoreBusy) return;
    restoreBusy = true;
    try {
      restoreResult = await api.installerCreateRestorePoint();
    } finally {
      restoreBusy = false;
    }
  }

  function simulateMockProgress(target: "install" | "uninstall") {
    const steps: InstallerProgressEvent[] =
      target === "install"
        ? [
            { kind: "running", percent: 25, step_title: "正在复制程序文件", message: `写入目标目录 ${installDir}`, driver_installed: null, warning: null },
            { kind: "running", percent: 60, step_title: "正在配置快捷方式", message: "创建开始菜单与桌面快捷方式…", driver_installed: null, warning: null },
            { kind: "running", percent: 85, step_title: installDriver ? "正在安装虚拟音频驱动" : "收尾配置", message: installDriver ? "Microsoft WHQL 签名验证通过，挂载完成" : "已跳过虚拟驱动", driver_installed: installDriver, warning: null },
            { kind: "done", percent: 100, step_title: "安装已完成", message: "Submixr 已成功安装并就绪。", driver_installed: installDriver, warning: null },
          ]
        : [
            { kind: "running", percent: 45, step_title: "正在清理组件与快捷方式", message: "移除快捷方式与系统卸载记录…", driver_installed: null, warning: null },
            { kind: "done", percent: 100, step_title: "卸载已完成", message: "Submixr 已从当前计算机移除。", driver_installed: false, warning: null },
          ];
    steps.forEach((ev, idx) => {
      setTimeout(() => pushProgressEvent(ev), (idx + 1) * 260);
    });
  }

  async function startInstall() {
    if (!canStartInstall) return;
    submitError = null;
    finishError = null;
    finishWarning = null;
    logs = [];
    lastProgressSeq = 0;
    percent = 4;
    stepTitle = "正在初始化安装任务";
    currentMsg = "校验目标路径与权限状态…";
    installStep = 3;

    try {
      await api.installerStartInstall({
        install_dir: installDir,
        install_driver: installDriver,
        risk_acknowledged: riskAcknowledged,
        create_desktop_shortcut: createDesktopShortcut,
      });
      if (BROWSER_MOCK) simulateMockProgress("install");
    } catch (e) {
      installStep = 2;
      submitError = String(e);
    }
  }

  async function startUninstall() {
    if (!canStartUninstall) return;
    submitError = null;
    finishError = null;
    finishWarning = null;
    logs = [];
    lastProgressSeq = 0;
    percent = 6;
    stepTitle = "正在初始化卸载任务";
    currentMsg = "准备停止运行实例…";
    uninstallStep = 2;

    try {
      await api.installerStartUninstall({
        uninstall_driver: uninstallDriver,
        risk_acknowledged: uninstallRiskAck,
        purge_config: purgeConfig,
      });
      if (BROWSER_MOCK) simulateMockProgress("uninstall");
    } catch (e) {
      uninstallStep = 1;
      submitError = String(e);
    }
  }
</script>

<div class="flex h-full w-full flex-col overflow-hidden select-none" data-testid="installer-wizard">
  <!-- 顶部无边框拖拽标题栏 -->
  <header
    class="flex h-11 shrink-0 items-center justify-between gap-3 border-b px-4"
    style:border-color="var(--border-subtle)"
    data-tauri-drag-region
  >
    <div class="flex items-center gap-2.5" data-tauri-drag-region>
      <BrandIcon variant={brandIcon} size={20} />
      <span class="text-[length:var(--text-sm)] font-semibold tracking-tight" style:color="var(--text-primary)">
        Submixr {ctx.version} {ctx.mode === "uninstall" ? "卸载向导" : "安装向导"}
      </span>
      <span class="chip chip-neutral tnum">
        {#if ctx.mode === "install"}
          步骤 {installStep} / 4
        {:else}
          步骤 {uninstallStep} / 3
        {/if}
      </span>
    </div>

    <div class="flex items-center gap-1">
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        data-testid="installer-theme-toggle"
        onclick={toggleTheme}
        title={theme === "dark" ? "切换到浅色主题" : "切换到深色主题"}
        aria-label={theme === "dark" ? "切换到浅色主题" : "切换到深色主题"}
      >
        <UiIcon name={theme === "dark" ? "sun" : "moon"} size={14} />
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        onclick={() => api.installerMinimize()}
        title="最小化"
        aria-label="最小化向导窗口"
      >
        <UiIcon name="minimize" size={13} />
      </button>
      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        disabled={isRunning}
        onclick={() => api.installerClose()}
        title={isRunning ? "操作进行中暂不可退出" : "退出向导"}
        aria-label="关闭向导"
      >
        <UiIcon name="close" size={13} />
      </button>
    </div>
  </header>

  <!-- 中部主体内容区 -->
  <main class="min-h-0 flex-1 overflow-y-auto px-5 py-3">
    {#if ctx.mode === "install"}
      {#if installStep === 1}
        <!-- 安装第 1 步：欢迎 + USB 启动预检 + 第三方许可 -->
        <div class="flex flex-col gap-3" data-testid="installer-step-welcome">
          <section class="card flex items-center gap-4 px-4 py-3.5">
            <BrandIcon variant={brandIcon} size={52} />
            <div class="min-w-0 flex-1">
              <div class="flex flex-wrap items-center gap-2">
                <h1 class="text-[length:var(--text-lg)] font-semibold tracking-tight" style:color="var(--text-primary)">
                  欢迎使用 Submixr
                </h1>
                {#if ctx.existing_version}
                  <span class="chip chip-accent">检测到已安装 v{ctx.existing_version}（将平滑覆盖升级）</span>
                {/if}
              </div>
              <p class="mt-1 text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-secondary)">
                以极简托盘替代系统常规音量面板，支持为每个应用自由指定多台输出设备、独立分路音量，并在拔插耳机或蓝牙断连时自动流转与回退。
              </p>
            </div>
          </section>

          <!-- USB 启动安全预检卡 -->
          <section
            class="rounded-xl border px-3.5 py-2.5 {usbCheckLoading
              ? 'border-[var(--border-subtle)] bg-[var(--surface-card)]'
              : usbCheck?.status === 'ok'
                ? 'notice-ok'
                : 'notice-danger'}"
            data-testid="installer-usb-guard-card"
          >
            <div class="flex items-start justify-between gap-2">
              <div class="flex items-start gap-2.5">
                <UiIcon
                  name={usbCheckLoading || usbCheck?.status === "ok" ? "shield-check" : "warning"}
                  size={16}
                  class="mt-0.5 shrink-0 {usbCheckLoading
                    ? 'text-[var(--text-secondary)]'
                    : usbCheck?.status === 'ok'
                      ? 'notice-ok-text'
                      : 'notice-danger-text'}"
                />
                <div class="min-w-0">
                  <div
                    class="text-[length:var(--text-xs)] font-semibold {usbCheckLoading
                      ? 'text-[var(--text-primary)]'
                      : usbCheck?.status === 'ok'
                        ? 'notice-ok-text'
                        : 'notice-danger-text'}"
                  >
                    {usbCheckLoading
                      ? "正在执行系统盘安全预检…"
                      : usbCheck?.status === "ok"
                        ? "启动介质安全检测通过"
                        : "安装已阻止：系统盘安全风险（Issue #201 防护）"}
                  </div>
                  <p class="mt-0.5 text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-secondary)">
                    {usbCheckLoading
                      ? "检查系统是否运行在 USB / Windows To Go 设备上，防止安装驱动引起引导失败。"
                      : usbCheck?.summary}
                  </p>
                </div>
              </div>

              {#if usbCheck && usbCheck.details.length > 0}
                <button
                  type="button"
                  class="btn btn-secondary btn-sm shrink-0"
                  onclick={() => (showUsbDetails = !showUsbDetails)}
                >
                  {showUsbDetails ? "收起明细" : "检测明细"}
                </button>
              {/if}
            </div>

            {#if showUsbDetails && usbCheck}
              <pre
                class="mt-2 max-h-24 overflow-y-auto rounded-lg p-2 font-mono text-[10px] leading-snug"
                style:background="var(--surface-inset)"
                style:color="var(--text-secondary)"
              >{usbCheck.details.join("\n")}</pre>
            {/if}
          </section>

          <!-- 可展开的第三方版权声明与签名说明 -->
          <section class="card px-3.5 py-2.5">
            <button
              type="button"
              class="flex w-full items-center justify-between text-left"
              onclick={() => (showLicenseNotes = !showLicenseNotes)}
            >
              <div>
                <div class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  许可协议与数字签名说明（GPL-3.0 / BSD-2-Clause）
                </div>
                <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  含 usbip-win2 WHQL 签名驱动与版权声明；点击可展开完整版权行
                </div>
              </div>
              <UiIcon name={showLicenseNotes ? "chevron-up" : "chevron-down"} size={14} class="text-[var(--text-tertiary)]" />
            </button>

            {#if showLicenseNotes}
              <div
                class="mt-2.5 flex flex-col gap-1.5 border-t pt-2.5 text-[length:var(--text-2xs)] leading-relaxed"
                style:border-color="var(--border-subtle)"
                style:color="var(--text-secondary)"
              >
                <div class="font-mono">usbip-win2 Copyright (c) 2022-2026 Vadym Hrynchyshyn &lt;vadimgrn@gmail.com&gt;</div>
                <div class="font-mono">Virtual Cables Copyright (c) 2026 Tarek Wasfy and AI</div>
                <div>
                  Submixr 主程序本体采用 GPL-3.0 协议开源分发；所包含的虚拟声卡驱动未经修改并带有微软 WHQL 官方硬件签名，二者签名状态相互独立。
                </div>
              </div>
            {/if}
          </section>
        </div>
      {:else if installStep === 2}
        <!-- 安装第 2 步：路径、驱动组件与清晰可见的 USB 瞬断确认 -->
        <div class="flex flex-col gap-2.5" data-testid="installer-step-options">
          <!-- 安装位置 -->
          <section class="card p-3">
            <div class="mb-1.5 flex items-center justify-between">
              <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                目标安装文件夹
              </span>
              <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                建议保留系统盘默认目录
              </span>
            </div>
            <div class="flex items-center gap-2">
              <input
                bind:value={installDir}
                type="text"
                class="inpx flex-1"
                aria-label="安装路径"
                data-testid="installer-dir-input"
              />
              <button
                type="button"
                class="btn btn-secondary shrink-0"
                onclick={pickFolder}
                data-testid="installer-browse-btn"
              >
                <UiIcon name="folder" size={13} />
                <span>浏览…</span>
              </button>
            </div>
          </section>

          <!-- 组件开关 -->
          <section class="card flex flex-col px-3 py-1">
            <div class="flex items-center justify-between gap-3 border-b py-2" style:border-color="var(--border-subtle)">
              <div class="min-w-0">
                <div class="flex items-center gap-1.5">
                  <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                    安装虚拟音频支持（usbip-win2 驱动）
                  </span>
                  {#if ctx.driver_installed}
                    <span class="chip chip-success">本机已检测</span>
                  {:else if !ctx.driver_payload_available}
                    <span class="chip chip-warning">未附带驱动包</span>
                  {:else}
                    <span class="chip chip-accent">推荐</span>
                  {/if}
                </div>
                <p class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  开启后支持单应用多设备同播与麦克风 AI 降噪；关闭仅使用单应用设备切换与音量控制。
                </p>
              </div>
              <button
                type="button"
                class="swx swx-lg swx-glow"
                role="switch"
                aria-checked={installDriver}
                disabled={!ctx.driver_payload_available}
                aria-label="安装虚拟音频驱动开关"
                data-testid="installer-driver-switch"
                onclick={() => {
                  installDriver = !installDriver;
                  if (!installDriver) riskAcknowledged = false;
                }}
              ></button>
            </div>

            <div class="flex items-center justify-between gap-3 py-2" style:border-color="var(--border-subtle)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                在桌面创建 Submixr 快捷方式
              </span>
              <button
                type="button"
                class="swx"
                role="switch"
                aria-checked={createDesktopShortcut}
                aria-label="创建桌面快捷方式"
                onclick={() => (createDesktopShortcut = !createDesktopShortcut)}
              ></button>
            </div>
          </section>

          <!-- USB 瞬断显眼提示与大热区复选框（仅当选择安装驱动时展示，无需滚动即完整可见） -->
          {#if installDriver}
            <section
              class="rounded-xl border p-3 notice-warn"
              data-testid="installer-risk-card"
            >
              <div class="flex items-start justify-between gap-2">
                <div class="flex items-start gap-2">
                  <UiIcon name="warning" size={16} class="mt-0.5 shrink-0 notice-warn-text" />
                  <div>
                    <div class="text-[length:var(--text-xs)] font-semibold notice-warn-text">
                      安装驱动期间所有 USB 设备将短暂断开重连
                    </div>
                    <p class="mt-0.5 text-[length:var(--text-2xs)] leading-snug" style:color="var(--text-secondary)">
                      usbip-win2 会重启 USB 3.0 Hub：鼠标、键盘、USB 声卡与移动硬盘将短暂失联数秒后自动恢复。请勿在游戏、通话或传输大文件时执行。
                    </p>
                  </div>
                </div>

                <button
                  type="button"
                  class="btn btn-secondary btn-sm shrink-0"
                  disabled={restoreBusy}
                  data-testid="installer-restore-point-btn"
                  onclick={handleRestorePoint}
                >
                  {restoreBusy ? "创建中…" : "创建系统恢复点"}
                </button>
              </div>

              {#if restoreResult}
                <div
                  class="mt-1.5 text-[length:var(--text-2xs)] font-medium {restoreResult.ok ? 'notice-ok-text' : 'notice-warn-text'}"
                >
                  {restoreResult.message}
                </div>
              {/if}

              <!-- 整行可点的独立确认框，彻底避免“看不到/点不中” -->
              <label
                class="mt-2.5 flex cursor-pointer items-center gap-2.5 rounded-lg border px-3 py-2 transition-colors"
                style:background="var(--surface-card)"
                style:border-color={riskAcknowledged ? "var(--color-accent)" : "var(--border-strong)"}
                data-testid="installer-risk-checkbox-row"
              >
                <input
                  type="checkbox"
                  class="cbx"
                  bind:checked={riskAcknowledged}
                  data-testid="installer-risk-checkbox"
                />
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  我已了解上述 USB 短暂断开风险，并确认当前未在进行重要操作
                </span>
              </label>
            </section>
          {/if}

          {#if submitError}
            <div class="rounded-lg border px-3 py-2 text-[length:var(--text-xs)] notice-danger notice-danger-text">
              {submitError}
            </div>
          {/if}
        </div>
      {:else if installStep === 3}
        <!-- 安装第 3 步：后台流式进度 -->
        <div class="flex h-full flex-col gap-3" data-testid="installer-step-progress">
          <section class="card p-4">
            <div class="flex items-center justify-between gap-2">
              <span class="text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
                {stepTitle}
              </span>
              <span class="tnum text-[length:var(--text-md)] font-semibold" style:color="var(--color-accent-text)">
                {percent}%
              </span>
            </div>

            <div class="progress-track mt-3">
              <div class="progress-fill" style:width={`${percent}%`}></div>
            </div>

            <p class="mt-2.5 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              {currentMsg}
            </p>
          </section>

          <section class="card flex min-h-0 flex-1 flex-col overflow-hidden p-3">
            <div class="mb-2 flex items-center justify-between">
              <div class="flex items-center gap-1.5">
                <UiIcon name="terminal" size={13} class="text-[var(--text-tertiary)]" />
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
                  实时安装日志
                </span>
              </div>
              <span class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                {logs.length} 条记录
              </span>
            </div>

            <div
              bind:this={logBoxEl}
              class="min-h-0 flex-1 overflow-y-auto rounded-lg p-2.5 font-mono text-[11px] leading-relaxed"
              style:background="var(--surface-inset)"
              style:color="var(--text-secondary)"
            >
              {#if logs.length === 0}
                <div style:color="var(--text-tertiary)">等待后台工作线程输出…</div>
              {:else}
                {#each logs as line, i (i)}
                  <div class="break-all">{line}</div>
                {/each}
              {/if}
            </div>
          </section>
        </div>
      {:else}
        <!-- 安装第 4 步：完成结果页 -->
        <div class="flex flex-col gap-3" data-testid="installer-step-done">
          <section class="card p-4">
            <div class="flex items-start gap-3">
              <div
                class="flex h-10 w-10 shrink-0 items-center justify-center rounded-full {finishError
                  ? 'notice-danger notice-danger-text'
                  : 'notice-ok notice-ok-text'}"
              >
                <UiIcon name={finishError ? "warning" : "check"} size={20} />
              </div>
              <div class="min-w-0 flex-1">
                <h2 class="text-[length:var(--text-lg)] font-semibold" style:color="var(--text-primary)">
                  {finishError ? "安装未能完成" : "Submixr 安装完成"}
                </h2>
                <p class="mt-1 text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-secondary)">
                  {#if finishError}
                    {finishError}
                  {:else}
                    已成功安装到 {installDir}，程序将以系统托盘极简控制面板常驻运行。
                  {/if}
                </p>
              </div>
            </div>

            {#if !finishError}
              <div class="mt-3 grid grid-cols-2 gap-2.5">
                <div class="rounded-lg px-3 py-2" style:background="var(--surface-inset)">
                  <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">主程序与路由组件</div>
                  <div class="mt-0.5 text-[length:var(--text-xs)] font-semibold notice-ok-text">
                    就绪（含 64 位注册表卸载入口）
                  </div>
                </div>
                <div class="rounded-lg px-3 py-2" style:background="var(--surface-inset)">
                  <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">虚拟音频多路支持</div>
                  <div
                    class="mt-0.5 text-[length:var(--text-xs)] font-semibold {finalDriverInstalled
                      ? 'notice-ok-text'
                      : 'notice-warn-text'}"
                  >
                    {finalDriverInstalled ? "已安装并激活" : "未安装（仅单设备控音可用）"}
                  </div>
                </div>
              </div>
            {/if}
          </section>

          {#if finishWarning}
            <div class="rounded-xl border px-3.5 py-2.5 text-[length:var(--text-xs)] leading-relaxed notice-warn notice-warn-text">
              {finishWarning}
            </div>
          {/if}

          {#if !finishError}
            <label
              class="card flex cursor-pointer items-center gap-2.5 px-3.5 py-2.5"
              style:border-color="var(--border-default)"
            >
              <input type="checkbox" class="cbx" bind:checked={launchAfterInstall} />
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                立即启动 Submixr（标准用户权限启动，支持跨所有桌面软件控音）
              </span>
            </label>
          {/if}
        </div>
      {/if}
    {:else}
      <!-- 卸载模式（3 步） -->
      {#if uninstallStep === 1}
        <div class="flex flex-col gap-3" data-testid="installer-uninstall-options">
          <section class="card p-3.5">
            <div class="text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
              准备卸载 Submixr {ctx.version}
            </div>
            <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              目标安装路径：{ctx.default_install_dir}
            </p>
          </section>

          <section class="card flex flex-col px-3.5 py-1">
            <div class="flex items-center justify-between gap-3 border-b py-2.5" style:border-color="var(--border-subtle)">
              <div>
                <div class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  同时卸载 usbip-win2 虚拟音频驱动
                </div>
                <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  仅移除本应用并保留驱动时，不会触发 USB 设备断开；卸载驱动则会触发 USB 瞬断一次。
                </div>
              </div>
              <button
                type="button"
                class="swx swx-lg swx-glow"
                role="switch"
                aria-checked={uninstallDriver}
                aria-label="同时卸载虚拟音频驱动"
                data-testid="uninstall-driver-switch"
                onclick={() => {
                  uninstallDriver = !uninstallDriver;
                  if (!uninstallDriver) uninstallRiskAck = false;
                }}
              ></button>
            </div>

            <div class="flex items-center justify-between gap-3 py-2.5" style:border-color="var(--border-subtle)">
              <div>
                <div class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  清除个人配置（路由记忆、均衡器与通道偏好）
                </div>
                <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  默认保留配置以便重装后延续习惯；开启后将彻底移除 %APPDATA%\Submixr 目录。
                </div>
              </div>
              <button
                type="button"
                class="swx"
                role="switch"
                aria-checked={purgeConfig}
                aria-label="清除个人配置"
                onclick={() => (purgeConfig = !purgeConfig)}
              ></button>
            </div>
          </section>

          {#if uninstallDriver}
            <section class="rounded-xl border p-3 notice-warn" data-testid="uninstall-risk-card">
              <div class="flex items-start gap-2">
                <UiIcon name="warning" size={16} class="mt-0.5 shrink-0 notice-warn-text" />
                <div>
                  <div class="text-[length:var(--text-xs)] font-semibold notice-warn-text">
                    卸载驱动将导致 USB 设备短暂断开重连
                  </div>
                  <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-secondary)">
                    建议在空闲时执行，请勿在语音通话、录制或拷贝文件途中卸载驱动。
                  </p>
                </div>
              </div>

              <label
                class="mt-2.5 flex cursor-pointer items-center gap-2.5 rounded-lg border px-3 py-2"
                style:background="var(--surface-card)"
                style:border-color={uninstallRiskAck ? "var(--color-accent)" : "var(--border-strong)"}
              >
                <input type="checkbox" class="cbx" bind:checked={uninstallRiskAck} />
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  我确认要一并卸载虚拟音频驱动并知晓 USB 会短暂断开
                </span>
              </label>
            </section>
          {/if}

          {#if submitError}
            <div class="rounded-lg border px-3 py-2 text-[length:var(--text-xs)] notice-danger notice-danger-text">
              {submitError}
            </div>
          {/if}
        </div>
      {:else if uninstallStep === 2}
        <div class="flex h-full flex-col gap-3">
          <section class="card p-4">
            <div class="flex items-center justify-between gap-2">
              <span class="text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
                {stepTitle}
              </span>
              <span class="tnum text-[length:var(--text-md)] font-semibold" style:color="var(--color-accent-text)">
                {percent}%
              </span>
            </div>
            <div class="progress-track mt-3">
              <div class="progress-fill" style:width={`${percent}%`}></div>
            </div>
            <p class="mt-2.5 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              {currentMsg}
            </p>
          </section>
          {#if logs.length > 0 || showLogs}
            <section class="card min-h-0 flex-1 overflow-y-auto p-3 font-mono text-[11px]" style:color="var(--text-secondary)">
              {#each logs as line, i (i)}
                <div class="break-all">{line}</div>
              {/each}
            </section>
          {/if}
        </div>
      {:else}
        <div class="flex flex-col gap-3">
          <section class="card p-4">
            <h2 class="text-[length:var(--text-lg)] font-semibold" style:color="var(--text-primary)">
              {finishError ? "卸载遇到异常" : "Submixr 已卸载"}
            </h2>
            <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              {finishError ?? currentMsg}
            </p>
          </section>
          {#if finishWarning}
            <div class="rounded-xl border px-3.5 py-2.5 text-[length:var(--text-xs)] notice-warn notice-warn-text">
              {finishWarning}
            </div>
          {/if}
        </div>
      {/if}
    {/if}
  </main>

  <!-- 底部固定操作栏（永远不会掉出视口） -->
  <footer
    class="flex shrink-0 items-center justify-between gap-3 border-t px-5 py-2.5"
    style:border-color="var(--border-subtle)"
    data-testid="installer-footer"
  >
    {#if ctx.mode === "install"}
      {#if installStep === 1}
        <button type="button" class="btn btn-secondary" onclick={() => api.installerClose()}>
          取消
        </button>
        <div class="flex items-center gap-2.5">
          {#if usbBootBlocked}
            <span class="text-[length:var(--text-2xs)] notice-danger-text">
              {usbCheckLoading ? "预检中…" : "已阻止 USB 启动系统继续安装"}
            </span>
          {/if}
          <button
            type="button"
            class="btn btn-primary"
            disabled={usbCheckLoading || usbBootBlocked}
            data-testid="installer-next-btn"
            onclick={() => (installStep = 2)}
          >
            <span>下一步：配置选项</span>
            <UiIcon name="chevron-right" size={13} />
          </button>
        </div>
      {:else if installStep === 2}
        <button
          type="button"
          class="btn btn-secondary"
          onclick={() => (installStep = 1)}
        >
          <UiIcon name="arrow-left" size={13} />
          <span>上一步</span>
        </button>
        <div class="flex items-center gap-2.5">
          {#if installDriver && !riskAcknowledged}
            <span class="text-[length:var(--text-2xs)] font-medium notice-warn-text">
              请先勾选上方 USB 断开确认框
            </span>
          {/if}
          <button
            type="button"
            class="btn btn-primary"
            disabled={!canStartInstall}
            data-testid="installer-start-btn"
            onclick={startInstall}
          >
            开始安装
          </button>
        </div>
      {:else if installStep === 3}
        <span class="text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          请等待安装与驱动部署完成…
        </span>
        <button type="button" class="btn btn-secondary" disabled>
          安装进行中
        </button>
      {:else}
        <div></div>
        <button
          type="button"
          class="btn btn-primary"
          data-testid="installer-finish-btn"
          onclick={() => api.installerLaunchAppAndExit(!finishError && launchAfterInstall)}
        >
          完成
        </button>
      {/if}
    {:else}
      {#if uninstallStep === 1}
        <button type="button" class="btn btn-secondary" onclick={() => api.installerClose()}>
          取消
        </button>
        <div class="flex items-center gap-2.5">
          {#if uninstallDriver && !uninstallRiskAck}
            <span class="text-[length:var(--text-2xs)] font-medium notice-warn-text">
              请先勾选 USB 断开确认框
            </span>
          {/if}
          <button
            type="button"
            class="btn btn-danger"
            disabled={!canStartUninstall}
            data-testid="uninstall-start-btn"
            onclick={startUninstall}
          >
            开始卸载
          </button>
        </div>
      {:else if uninstallStep === 2}
        <span class="text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          正在移除文件与系统注册…
        </span>
        <button type="button" class="btn btn-secondary" disabled>
          卸载进行中
        </button>
      {:else}
        <div></div>
        <button type="button" class="btn btn-primary" onclick={() => api.installerClose()}>
          关闭
        </button>
      {/if}
    {/if}
  </footer>
</div>

<style>
  .progress-track {
    height: 8px;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius-pill);
    background: var(--control-range-track);
  }
  .progress-fill {
    height: 100%;
    border-radius: var(--radius-pill);
    background: linear-gradient(90deg, var(--color-accent-grad-from), var(--color-accent-grad-mid));
    transition: width 220ms var(--ease-apple);
  }
</style>
