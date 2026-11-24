<script lang="ts">
  /**
   * 现代自制安装 / 卸载向导（720×540 无边框窗体，无毛玻璃，搭简约品牌 SVG 动画背景）。
   *
   * 设计要点：
   * 1. 去多层嵌套边框：header / footer 零硬分割线，主区用纯净无框悬浮面，信息清晰呼吸感强
   * 2. 放大可读字号：正文 13.5px，主标题 22px，关键操作与确认区一目了然
   * 3. 精简流程让安装更省心：欢迎（带安全预检与可收起许可） -> 选项（带一屏完整可见的 USB 重连确认） -> 进度 -> 完成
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
  import InstallerBackdrop from "./InstallerBackdrop.svelte";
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
  let showLegalDetails = $state(false);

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
  let finishError = $state<string | null>(null);
  let finishWarning = $state<string | null>(null);
  let finalDriverInstalled = $state(false);
  let showDoneLogs = $state(false);
  let submitError = $state<string | null>(null);
  let logBoxEl: HTMLDivElement | undefined = $state();
  let lastProgressSeq = 0;

  const isRunning = $derived(
    (ctx.mode === "install" && installStep === 3) ||
      (ctx.mode === "uninstall" && uninstallStep === 2),
  );
  const currentStepIndex = $derived(ctx.mode === "install" ? installStep : uninstallStep);
  const totalSteps = $derived(ctx.mode === "install" ? 4 : 3);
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

  // 双保险轮询兜底：每 350ms 从后端同步最新进度与日志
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
    const mockWarn = sp?.get("mockWarn") === "1";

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
              stepTitle = "正在部署虚拟音频驱动";
              currentMsg = "校验微软 WHQL 数字签名并挂载虚拟声卡…";
              logs = [
                "[10%] 停止运行中的 Submixr 主程序…",
                "[32%] 已复制程序文件与驱动验证包",
                "[58%] 已注册开始菜单快捷方式与卸载条目",
                "[74%] 校验驱动数字签名通过",
              ];
            } else if (n === 4) {
              percent = 100;
              if (mockWarn) {
                stepTitle = "主程序安装完成";
                finalDriverInstalled = false;
                finishWarning =
                  "多设备音频驱动未能完成安装，单应用音量与默认切换仍可正常使用。";
                logs = [
                  "[10%] 正在停止旧版进程: 检查并结束运行中的 Submixr 主程序…",
                  "[42%] 正在复制应用程序文件: 目标路径 C:\\Program Files\\Submixr",
                  "[84%] 校验驱动数字签名: Microsoft WHQL 签名通过",
                  "[94%] 驱动安装脚本返回异常退出码 1（已保留完整日志可供排查）",
                ];
              } else {
                stepTitle = "安装完成";
                finalDriverInstalled = true;
              }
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
          summary: `无法完成启动盘检测：${String(e)}`,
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
        .catch(() => {});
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
            { kind: "running", percent: 85, step_title: installDriver ? "正在部署虚拟音频驱动" : "收尾配置", message: installDriver ? "Microsoft WHQL 签名验证通过，挂载完成" : "已跳过虚拟驱动", driver_installed: installDriver, warning: null },
            { kind: "done", percent: 100, step_title: "安装完成", message: "Submixr 已准备就绪。", driver_installed: installDriver, warning: null },
          ]
        : [
            { kind: "running", percent: 45, step_title: "正在移除组件与快捷方式", message: "清理快捷方式、自启项与卸载注册表…", driver_installed: null, warning: null },
            { kind: "done", percent: 100, step_title: "卸载完成", message: "Submixr 已从当前计算机移除。", driver_installed: false, warning: null },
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
    showDoneLogs = false;
    logs = [];
    lastProgressSeq = 0;
    percent = 4;
    stepTitle = "正在初始化安装任务";
    currentMsg = "准备安装环境…";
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

  async function retryDriverInstall() {
    installDriver = true;
    riskAcknowledged = true;
    await startInstall();
  }

  function handleOpenLogDir() {
    void api.installerOpenLogDir().catch(() => {});
  }

  async function startUninstall() {
    if (!canStartUninstall) return;
    submitError = null;
    finishError = null;
    finishWarning = null;
    showDoneLogs = false;
    logs = [];
    lastProgressSeq = 0;
    percent = 6;
    stepTitle = "正在初始化卸载任务";
    currentMsg = "停止运行中的程序实例…";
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

<div class="relative flex h-full w-full flex-col overflow-hidden select-none" data-testid="installer-wizard">
  <InstallerBackdrop {theme} active={isRunning} />

  <!-- 顶部无边框拖拽标题栏与步骤胶囊 -->
  <header
    class="relative z-10 flex h-12 shrink-0 items-center justify-between gap-3 px-6"
    data-tauri-drag-region
  >
    <div class="flex items-center gap-3" data-tauri-drag-region>
      <BrandIcon variant={brandIcon} size={22} />
      <span class="text-[length:var(--text-base)] font-semibold tracking-tight" style:color="var(--text-primary)">
        Submixr
      </span>
      <div class="flex items-center gap-1.5 pl-1" aria-label="向导进度">
        {#each Array.from({ length: totalSteps }, (_, i) => i + 1) as stepNum (stepNum)}
          <span
            class="wiz-step-dot"
            class:wiz-step-done={stepNum < currentStepIndex}
            class:wiz-step-now={stepNum === currentStepIndex}
          ></span>
        {/each}
      </div>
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

  <!-- 中部主体（单层无边框容器浮于 SVG 背景之上） -->
  <main class="relative z-10 flex min-h-0 flex-1 flex-col overflow-y-auto px-6 py-2">
    {#if ctx.mode === "install"}
      {#if installStep === 1}
        <!-- 安装第 1 步：简洁欢迎与系统盘预检 -->
        <div class="flex flex-1 flex-col justify-center gap-5" data-testid="installer-step-welcome">
          <div class="flex items-center gap-5 px-1">
            <BrandIcon variant={brandIcon} size={64} />
            <div class="min-w-0 flex-1">
              <div class="flex flex-wrap items-center gap-2.5">
                <h1 class="wiz-hero-title">安装 Submixr</h1>
                <span class="chip chip-neutral tnum">v{ctx.version}</span>
                {#if ctx.existing_version}
                  <span class="chip chip-accent">升级自 v{ctx.existing_version}</span>
                {/if}
              </div>
              <p class="mt-2 text-[length:var(--text-base)]" style:color="var(--text-secondary)">
                为每个应用自由指定多台音频设备，拔插自动流转。
              </p>
            </div>
          </div>

          <section
            class="wiz-surface flex flex-col gap-3 p-4 {usbCheck && !usbCheckLoading && usbCheck.status !== 'ok' ? 'notice-danger' : ''}"
            data-testid="installer-usb-guard-card"
          >
            <div class="flex items-center justify-between gap-3">
              <div class="flex min-w-0 items-center gap-3">
                <UiIcon
                  name={usbCheckLoading || usbCheck?.status === "ok" ? "shield-check" : "warning"}
                  size={18}
                  class="shrink-0 {usbCheckLoading
                    ? 'text-[var(--text-secondary)]'
                    : usbCheck?.status === 'ok'
                      ? 'notice-ok-text'
                      : 'notice-danger-text'}"
                />
                <div class="min-w-0">
                  <div
                    class="text-[length:var(--text-sm)] font-semibold {usbCheckLoading
                      ? 'text-[var(--text-primary)]'
                      : usbCheck?.status === 'ok'
                        ? 'notice-ok-text'
                        : 'notice-danger-text'}"
                  >
                    {usbCheckLoading
                      ? "正在检查系统磁盘环境…"
                      : usbCheck?.status === "ok"
                        ? "启动介质检查通过，可安全安装"
                        : "安装已阻止：不支持 USB 启动系统"}
                  </div>
                  {#if !usbCheckLoading && usbCheck?.status !== "ok"}
                    <p class="mt-0.5 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
                      {usbCheck?.summary}
                    </p>
                  {/if}
                </div>
              </div>

              <button
                type="button"
                class="btn btn-secondary btn-sm shrink-0"
                onclick={() => (showLegalDetails = !showLegalDetails)}
              >
                <span>{showLegalDetails ? "收起明细" : "许可与明细"}</span>
              </button>
            </div>

            {#if showLegalDetails}
              <div class="wiz-soft-box flex flex-col gap-1.5 p-3 text-[length:var(--text-xs)] leading-relaxed" style:color="var(--text-secondary)">
                {#if usbCheck?.details && usbCheck.details.length > 0}
                  <div class="font-mono text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                    {usbCheck.details.join(" · ")}
                  </div>
                {/if}
                <div>主程序基于 GPL-3.0 开源分发；随附 usbip-win2 虚拟音频驱动具备微软 WHQL 硬件签名。</div>
                <div class="font-mono text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  usbip-win2 Copyright (c) 2022-2026 Vadym Hrynchyshyn | Virtual Cables (c) 2026 Tarek Wasfy
                </div>
              </div>
            {/if}
          </section>
        </div>
      {:else if installStep === 2}
        <!-- 安装第 2 步：极简配置卡片 + 醒目 USB 重连确认（零嵌套边框，一屏完整可见） -->
        <div class="flex flex-1 flex-col justify-center gap-3.5" data-testid="installer-step-options">
          <section class="wiz-surface flex flex-col gap-3 p-4">
            <div class="flex items-center gap-3">
              <span class="w-20 shrink-0 text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                安装位置
              </span>
              <input
                bind:value={installDir}
                type="text"
                class="inpx flex-1 text-[length:var(--text-xs)]"
                aria-label="安装路径"
                data-testid="installer-dir-input"
              />
              <button
                type="button"
                class="btn btn-secondary shrink-0"
                onclick={pickFolder}
                data-testid="installer-browse-btn"
              >
                <UiIcon name="folder" size={14} />
                <span>浏览…</span>
              </button>
            </div>

            <div class="flex items-center justify-between gap-3 rounded-xl px-3.5 py-2.5" style:background="var(--installer-surface-soft)">
              <div class="flex min-w-0 items-center gap-2">
                <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                  安装虚拟音频支持
                </span>
                {#if ctx.driver_installed}
                  <span class="chip chip-success">已检测</span>
                {:else if !ctx.driver_payload_available}
                  <span class="chip chip-warning">缺失驱动</span>
                {:else}
                  <span class="chip chip-accent">多设备同播与降噪必需</span>
                {/if}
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

            <div class="flex items-center justify-between gap-3 px-1">
              <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
                创建桌面快捷方式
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

          {#if installDriver}
            <section
              class="wiz-surface flex flex-col gap-3 p-4 notice-warn"
              data-testid="installer-risk-card"
            >
              <div class="flex items-center justify-between gap-3">
                <div class="flex items-center gap-2.5">
                  <UiIcon name="warning" size={18} class="shrink-0 notice-warn-text" />
                  <span class="text-[length:var(--text-sm)] font-semibold notice-warn-text">
                    安装驱动期间 USB 设备将短暂重连数秒，请避开游戏与通话
                  </span>
                </div>

                <button
                  type="button"
                  class="btn btn-secondary btn-sm shrink-0"
                  disabled={restoreBusy}
                  data-testid="installer-restore-point-btn"
                  onclick={handleRestorePoint}
                >
                  {restoreBusy ? "创建中…" : "创建还原点"}
                </button>
              </div>

              {#if restoreResult}
                <div
                  class="text-[length:var(--text-xs)] font-medium {restoreResult.ok ? 'notice-ok-text' : 'notice-warn-text'}"
                >
                  {restoreResult.message}
                </div>
              {/if}

              <label
                class="flex cursor-pointer items-center gap-3 rounded-xl px-3.5 py-2.5 transition-colors"
                style:background={riskAcknowledged ? "var(--color-accent-soft)" : "var(--installer-surface)"}
                data-testid="installer-risk-checkbox-row"
              >
                <input
                  type="checkbox"
                  class="cbx"
                  bind:checked={riskAcknowledged}
                  data-testid="installer-risk-checkbox"
                />
                <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                  我已了解上述 USB 短暂断开风险，确认开始安装
                </span>
              </label>
            </section>
          {/if}

          {#if submitError}
            <div class="rounded-xl px-4 py-2.5 text-[length:var(--text-xs)] notice-danger notice-danger-text">
              {submitError}
            </div>
          {/if}
        </div>
      {:else if installStep === 3}
        <!-- 安装第 3 步：流畅进度展示与单层日志卡 -->
        <div class="flex min-h-0 flex-1 flex-col gap-3.5 py-1" data-testid="installer-step-progress">
          <section class="wiz-surface p-5">
            <div class="flex items-center justify-between gap-3">
              <span class="text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
                {stepTitle}
              </span>
              <span class="tnum text-[length:var(--text-lg)] font-bold" style:color="var(--color-accent-text)">
                {percent}%
              </span>
            </div>

            <div class="progress-track mt-3.5">
              <div class="progress-fill" style:width={`${percent}%`}></div>
            </div>

            <p class="mt-3 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              {currentMsg}
            </p>
          </section>

          <section class="wiz-surface flex min-h-0 flex-1 flex-col overflow-hidden p-4">
            <div class="mb-2 flex items-center justify-between">
              <div class="flex items-center gap-2">
                <UiIcon name="terminal" size={14} class="text-[var(--text-tertiary)]" />
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
                  安装详情
                </span>
              </div>
              <span class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                {logs.length} 条
              </span>
            </div>

            <div
              bind:this={logBoxEl}
              class="min-h-0 flex-1 overflow-y-auto rounded-lg p-3 font-mono text-[12px] leading-relaxed"
              style:background="var(--installer-surface-soft)"
              style:color="var(--text-secondary)"
            >
              {#if logs.length === 0}
                <div style:color="var(--text-tertiary)">正在启动安装工作线程…</div>
              {:else}
                {#each logs as line, i (i)}
                  <div class="break-all">{line}</div>
                {/each}
              {/if}
            </div>
          </section>
        </div>
      {:else}
        <!-- 安装第 4 步：完成页 -->
        {@const needsReboot = Boolean(finishWarning && finishWarning.includes("重启"))}
        <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto py-1" data-testid="installer-step-done">
          <div class="my-auto flex flex-col gap-3">
            <section class="wiz-surface p-5">
              <div class="flex items-center gap-4">
                <div
                  class="flex h-12 w-12 shrink-0 items-center justify-center rounded-full {finishError
                    ? 'notice-danger notice-danger-text'
                    : finishWarning
                      ? 'notice-warn notice-warn-text'
                      : 'notice-ok notice-ok-text'}"
                >
                  <UiIcon name={finishError || finishWarning ? "warning" : "check"} size={24} />
                </div>
                <div class="min-w-0 flex-1">
                  <h2 class="wiz-hero-title">
                    {finishError ? "安装未能完成" : finishWarning ? "主程序安装完成（驱动未就绪）" : "Submixr 安装完成"}
                  </h2>
                  <p class="mt-1 text-[length:var(--text-sm)] break-words" style:color="var(--text-secondary)">
                    {finishError ?? `已安装至 ${installDir}`}
                  </p>
                </div>
              </div>

              {#if !finishError}
                <div class="mt-4 grid grid-cols-2 gap-3">
                  <div class="rounded-xl px-3.5 py-2.5" style:background="var(--installer-surface-soft)">
                    <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">主程序</div>
                    <div class="mt-0.5 text-[length:var(--text-sm)] font-semibold notice-ok-text">已就绪</div>
                  </div>
                  <div class="rounded-xl px-3.5 py-2.5" style:background="var(--installer-surface-soft)">
                    <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">虚拟音频驱动</div>
                    <div
                      class="mt-0.5 text-[length:var(--text-sm)] font-semibold {finalDriverInstalled
                        ? 'notice-ok-text'
                        : 'notice-warn-text'}"
                      data-testid="installer-done-driver-status"
                    >
                      {finalDriverInstalled ? "已激活" : needsReboot ? "待重启生效" : "未安装"}
                    </div>
                  </div>
                </div>
              {/if}
            </section>

            {#if finishWarning || finishError}
              <div
                class="wiz-surface px-4 py-3 text-[length:var(--text-xs)] leading-relaxed {finishError
                  ? 'notice-danger notice-danger-text'
                  : 'notice-warn notice-warn-text'}"
                data-testid="installer-done-warning"
              >
                <div>{finishWarning ?? finishError}</div>
                <div class="mt-1">
                  可展开下方安装日志或打开日志文件夹排查原因，处理后点击「重新安装驱动」。
                </div>
              </div>
            {/if}

            {#if logs.length > 0 || finishWarning || finishError}
              <div class="flex flex-col gap-2">
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <div class="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      class="disclosure-btn"
                      aria-expanded={showDoneLogs}
                      data-testid="installer-done-toggle-logs"
                      onclick={() => (showDoneLogs = !showDoneLogs)}
                    >
                      <UiIcon name={showDoneLogs ? "chevron-up" : "chevron-down"} size={12} />
                      <span>{showDoneLogs ? "收起安装日志" : `查看安装日志 (${logs.length})`}</span>
                    </button>
                    <button
                      type="button"
                      class="disclosure-btn"
                      data-testid="installer-done-open-log-dir"
                      onclick={handleOpenLogDir}
                    >
                      <UiIcon name="folder" size={12} />
                      <span>打开日志文件夹</span>
                    </button>
                  </div>

                  {#if (finishWarning || finishError) && ctx.driver_payload_available}
                    <button
                      type="button"
                      class="btn btn-primary btn-sm"
                      data-testid="installer-done-retry-btn"
                      onclick={retryDriverInstall}
                    >
                      重新安装驱动
                    </button>
                  {/if}
                </div>

                {#if showDoneLogs}
                  <div
                    class="wiz-surface max-h-24 overflow-y-auto px-3.5 py-2 font-mono text-[length:var(--text-2xs)] leading-relaxed select-text"
                    style:color="var(--text-secondary)"
                    data-testid="installer-done-logs"
                  >
                    {#if logs.length === 0}
                      <div>暂无安装日志记录</div>
                    {:else}
                      {#each logs as line, i (i)}
                        <div class="break-all">{line}</div>
                      {/each}
                    {/if}
                  </div>
                {/if}
              </div>
            {/if}

            {#if !finishError}
              <label class="wiz-surface flex cursor-pointer items-center gap-3 px-4 py-3">
                <input type="checkbox" class="cbx" bind:checked={launchAfterInstall} />
                <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
                  立即启动 Submixr（托盘常驻）
                </span>
              </label>
            {/if}
          </div>
        </div>
      {/if}
    {:else}
      <!-- 卸载模式（3 步） -->
      {#if uninstallStep === 1}
        <div class="flex flex-1 flex-col justify-center gap-4" data-testid="installer-uninstall-options">
          <div class="px-1">
            <h1 class="wiz-hero-title">卸载 Submixr {ctx.version}</h1>
            <p class="mt-1 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              位置：{ctx.default_install_dir}
            </p>
          </div>

          <section class="wiz-surface flex flex-col gap-2.5 p-4">
            <div class="flex items-center justify-between gap-3 rounded-xl px-3.5 py-2.5" style:background="var(--installer-surface-soft)">
              <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                同时卸载虚拟音频驱动
              </span>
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

            <div class="flex items-center justify-between gap-3 px-1">
              <span class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-primary)">
                清除个人配置（路由记忆与均衡器参数）
              </span>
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
            <section class="wiz-surface flex flex-col gap-3 p-4 notice-warn" data-testid="uninstall-risk-card">
              <div class="flex items-center gap-2.5">
                <UiIcon name="warning" size={18} class="shrink-0 notice-warn-text" />
                <span class="text-[length:var(--text-sm)] font-semibold notice-warn-text">
                  卸载驱动会导致 USB 设备短暂重连数秒，请勿在通话或传输中使用
                </span>
              </div>

              <label
                class="flex cursor-pointer items-center gap-3 rounded-xl px-3.5 py-2.5 transition-colors"
                style:background={uninstallRiskAck ? "var(--color-accent-soft)" : "var(--installer-surface)"}
              >
                <input type="checkbox" class="cbx" bind:checked={uninstallRiskAck} />
                <span class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                  我确认一并卸载虚拟音频驱动
                </span>
              </label>
            </section>
          {/if}

          {#if submitError}
            <div class="rounded-xl px-4 py-2.5 text-[length:var(--text-xs)] notice-danger notice-danger-text">
              {submitError}
            </div>
          {/if}
        </div>
      {:else if uninstallStep === 2}
        <div class="flex min-h-0 flex-1 flex-col gap-3.5 py-2">
          <section class="wiz-surface p-5">
            <div class="flex items-center justify-between gap-2">
              <span class="text-[length:var(--text-md)] font-semibold" style:color="var(--text-primary)">
                {stepTitle}
              </span>
              <span class="tnum text-[length:var(--text-lg)] font-bold" style:color="var(--color-accent-text)">
                {percent}%
              </span>
            </div>
            <div class="progress-track mt-3.5">
              <div class="progress-fill" style:width={`${percent}%`}></div>
            </div>
            <p class="mt-3 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
              {currentMsg}
            </p>
          </section>
          {#if logs.length > 0}
            <section class="wiz-surface min-h-0 flex-1 overflow-y-auto p-4 font-mono text-[12px]" style:color="var(--text-secondary)">
              {#each logs as line, i (i)}
                <div class="break-all">{line}</div>
              {/each}
            </section>
          {/if}
        </div>
      {:else}
        <div class="flex flex-1 flex-col justify-center gap-4">
          <section class="wiz-surface p-5">
            <h2 class="wiz-hero-title">
              {finishError ? "卸载遇到异常" : "Submixr 已卸载"}
            </h2>
            <p class="mt-1.5 text-[length:var(--text-sm)]" style:color="var(--text-secondary)">
              {finishError ?? currentMsg}
            </p>
          </section>
          {#if finishWarning}
            <div class="wiz-surface px-4 py-3 text-[length:var(--text-xs)] notice-warn notice-warn-text">
              {finishWarning}
            </div>
          {/if}
        </div>
      {/if}
    {/if}
  </main>

  <!-- 底部无边框悬浮操作栏 -->
  <footer
    class="relative z-10 flex shrink-0 items-center justify-between gap-3 px-6 py-4"
    data-testid="installer-footer"
  >
    {#if ctx.mode === "install"}
      {#if installStep === 1}
        <button type="button" class="btn btn-secondary" onclick={() => api.installerClose()}>
          取消
        </button>
        <div class="flex items-center gap-3">
          {#if usbBootBlocked}
            <span class="text-[length:var(--text-xs)] notice-danger-text">
              {usbCheckLoading ? "检查中…" : "已阻止 USB 启动安装"}
            </span>
          {/if}
          <button
            type="button"
            class="btn btn-primary"
            disabled={usbCheckLoading || usbBootBlocked}
            data-testid="installer-next-btn"
            onclick={() => (installStep = 2)}
          >
            <span>继续</span>
            <UiIcon name="chevron-right" size={14} />
          </button>
        </div>
      {:else if installStep === 2}
        <button
          type="button"
          class="btn btn-secondary"
          onclick={() => (installStep = 1)}
        >
          <UiIcon name="arrow-left" size={14} />
          <span>返回</span>
        </button>
        <div class="flex items-center gap-3">
          {#if installDriver && !riskAcknowledged}
            <span class="text-[length:var(--text-xs)] font-medium notice-warn-text">
              请先勾选确认上方风险提示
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
          正在后台部署，请稍候…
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
        <div class="flex items-center gap-3">
          {#if uninstallDriver && !uninstallRiskAck}
            <span class="text-[length:var(--text-xs)] font-medium notice-warn-text">
              请先勾选确认框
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
          正在移除文件与系统配置…
        </span>
        <button type="button" class="btn btn-secondary" disabled>
          卸载进行中
        </button>
      {:else}
        <div></div>
        <button type="button" class="btn btn-primary" onclick={() => api.installerClose()}>
          完成
        </button>
      {/if}
    {/if}
  </footer>
</div>

<style>
  .wiz-hero-title {
    font-size: 22px;
    font-weight: 700;
    letter-spacing: var(--tracking-tight);
    line-height: 1.25;
    color: var(--text-primary);
  }

  /* 无多层边框嵌套的单层干净悬浮容器，仅靠色值明度与阴影分离背景 */
  .wiz-surface {
    border: 1px solid transparent;
    border-radius: var(--radius-lg);
    background: var(--installer-surface);
    box-shadow: var(--installer-shadow);
    transition: background-color var(--dur-theme) var(--ease-apple);
  }
  .wiz-surface.notice-warn {
    background-color: var(--color-warning-soft);
  }
  .wiz-surface.notice-danger {
    background-color: var(--color-danger-soft);
  }

  .wiz-soft-box {
    border-radius: var(--radius-md);
    background: var(--installer-surface-soft);
  }

  .wiz-step-dot {
    display: inline-block;
    height: 4px;
    width: 14px;
    border-radius: var(--radius-pill);
    background: var(--step-seg-bg);
    transition: width var(--dur-normal) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple);
  }
  .wiz-step-done {
    background: var(--step-seg-done-bg);
  }
  .wiz-step-now {
    width: 28px;
    background: var(--color-accent);
  }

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

  @media (prefers-contrast: more) {
    .wiz-surface {
      border-color: var(--border-default);
    }
  }
</style>
