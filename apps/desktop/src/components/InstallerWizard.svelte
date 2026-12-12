<script lang="ts">
  /**
   * 自制安装 / 卸载向导主框架容器（负责上下文加载、进度事件/轮询归并与底栏导航）。
   */
  import { onMount } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    InstallerContext,
    InstallerProgressEvent,
    RestorePointResult,
    UsbBootCheck,
  } from "../lib/api";
  import {
    buildMockProgressEvents,
    reduceProgressEvent,
    reduceProgressSnapshot,
    type WizardProgressState,
  } from "../lib/installer-runner";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import {
    subscribeBrandIcon,
    subscribeTheme,
    toggleTheme,
    type BrandIconVariant,
    type ResolvedTheme,
  } from "../lib/theme";
  import InstallerBackdrop from "./InstallerBackdrop.svelte";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";
  import InstallDoneStep from "./installer/InstallDoneStep.svelte";
  import InstallOptionsStep from "./installer/InstallOptionsStep.svelte";
  import InstallWelcomeStep from "./installer/InstallWelcomeStep.svelte";
  import UninstallDoneStep from "./installer/UninstallDoneStep.svelte";
  import UninstallOptionsStep from "./installer/UninstallOptionsStep.svelte";
  import WizardProgressStep from "./installer/WizardProgressStep.svelte";

  type InstallStep = 1 | 2 | 3 | 4;
  type UninstallStep = 1 | 2 | 3;

  let theme = $state<ResolvedTheme>("dark");
  let brandIcon = $state<BrandIconVariant>("dark");

  let ctx = $state<InstallerContext>({
    mode: "install",
    version: "",
    default_install_dir: "C:\\Program Files\\Submixr",
    existing_install_dir: null,
    existing_version: null,
    driver_payload_available: true,
    driver_installed: false,
    is_admin: true,
  });

  let usbCheckLoading = $state(true);
  let usbCheck = $state<UsbBootCheck | null>(null);

  let installStep = $state<InstallStep>(1);
  let installDir = $state("C:\\Program Files\\Submixr");
  let installDriver = $state(true);
  let createDesktopShortcut = $state(true);
  let riskAcknowledged = $state(false);
  let restoreBusy = $state(false);
  let restoreResult = $state<RestorePointResult | null>(null);
  let launchAfterInstall = $state(true);

  let uninstallStep = $state<UninstallStep>(1);
  let uninstallDriver = $state(false);
  let uninstallRiskAck = $state(false);
  let purgeConfig = $state(false);

  let submitError = $state<string | null>(null);
  let lastProgressSeq = 0;
  let progress = $state<WizardProgressState>({
    percent: 0,
    stepTitle: "准备中…",
    currentMsg: "正在准备环境…",
    logs: [],
    finishError: null,
    finishWarning: null,
    finalDriverInstalled: false,
    finished: false,
  });

  const isRunning = $derived(
    (ctx.mode === "install" && installStep === 3) ||
      (ctx.mode === "uninstall" && uninstallStep === 2),
  );
  const currentStepIndex = $derived(ctx.mode === "install" ? installStep : uninstallStep);
  const totalSteps = $derived(ctx.mode === "install" ? 4 : 3);
  const currentStepLabel = $derived.by(() => {
    if (ctx.mode === "install") {
      return ["欢迎", "安装选项", "正在安装", "完成"][installStep - 1] ?? "";
    }
    return ["卸载选项", "正在卸载", "完成"][uninstallStep - 1] ?? "";
  });
  const hasRetryPrimaryCta = $derived(
    ctx.mode === "install" &&
      installStep === 4 &&
      Boolean(progress.finishWarning || progress.finishError) &&
      ctx.driver_payload_available,
  );
  const usbBootBlocked = $derived(usbCheck !== null && usbCheck.status !== "ok");
  const canStartInstall = $derived(
    !usbBootBlocked &&
      installDir.trim().length > 0 &&
      (!installDriver || riskAcknowledged),
  );
  const canStartUninstall = $derived(!uninstallDriver || uninstallRiskAck);

  $effect(() => subscribeTheme((t) => (theme = t)));
  $effect(() => subscribeBrandIcon((v) => (brandIcon = v)));

  function finishTransition() {
    if (ctx.mode === "install") installStep = 4;
    else uninstallStep = 3;
  }

  function applyIncomingEvent(ev: InstallerProgressEvent) {
    progress = reduceProgressEvent(progress, ev);
    if (progress.finished) finishTransition();
  }

  $effect(() => {
    if (BROWSER_MOCK || !isRunning) return;
    let alive = true;
    const poll = () => {
      if (!alive) return;
      api
        .installerGetProgress()
        .then((snap) => {
          if (!alive || snap.kind === "idle" || snap.seq <= lastProgressSeq) return;
          lastProgressSeq = snap.seq;
          progress = reduceProgressSnapshot(progress, snap);
          if (progress.finished) finishTransition();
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
        progress = { ...progress, finalDriverInstalled: info.driver_installed };

        if (BROWSER_MOCK && stepParam) {
          const n = Number(stepParam);
          if (info.mode === "install" && n >= 1 && n <= 4) {
            installStep = n as InstallStep;
            if (n === 3) {
              progress = {
                ...progress,
                percent: 74,
                stepTitle: "正在部署虚拟音频驱动",
                currentMsg: "校验微软 WHQL 数字签名并挂载虚拟声卡…",
                logs: [
                  "[10%] 停止运行中的 Submixr 主程序…",
                  "[32%] 已复制程序文件与驱动验证包",
                  "[58%] 已注册开始菜单快捷方式与卸载条目",
                  "[74%] 校验驱动数字签名通过",
                ],
              };
            } else if (n === 4) {
              progress = {
                ...progress,
                percent: 100,
                stepTitle: mockWarn ? "主程序安装完成" : "安装完成",
                finalDriverInstalled: !mockWarn,
                finishWarning: mockWarn
                  ? "多设备音频驱动未能完成安装，单应用音量与默认切换仍可正常使用。"
                  : null,
                logs: mockWarn
                  ? [
                      "[10%] 正在停止旧版进程: 检查并结束运行中的 Submixr 主程序…",
                      "[42%] 正在复制应用程序文件: 目标路径 C:\\Program Files\\Submixr",
                      "[84%] 校验驱动数字签名: Microsoft WHQL 签名通过",
                      "[94%] 驱动安装脚本返回异常退出码 1（已保留完整日志可供排查）",
                    ]
                  : [],
              };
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

    return subscribeTauriEvents([
      ["installer-progress", (payload) => applyIncomingEvent(payload as InstallerProgressEvent)],
    ]);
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
    buildMockProgressEvents(target, installDir, installDriver).forEach((ev, idx) => {
      window.setTimeout(() => applyIncomingEvent(ev), (idx + 1) * 260);
    });
  }

  async function startInstall() {
    if (!canStartInstall) return;
    submitError = null;
    lastProgressSeq = 0;
    progress = {
      percent: 4,
      stepTitle: "正在初始化安装任务",
      currentMsg: "准备安装环境…",
      logs: [],
      finishError: null,
      finishWarning: null,
      finalDriverInstalled: progress.finalDriverInstalled,
      finished: false,
    };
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

  async function startUninstall() {
    if (!canStartUninstall) return;
    submitError = null;
    lastProgressSeq = 0;
    progress = {
      percent: 6,
      stepTitle: "正在初始化卸载任务",
      currentMsg: "停止运行中的程序实例…",
      logs: [],
      finishError: null,
      finishWarning: null,
      finalDriverInstalled: progress.finalDriverInstalled,
      finished: false,
    };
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
        <span class="tnum ml-1 text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
          {currentStepIndex}/{totalSteps} {currentStepLabel}
        </span>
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

  <main class="relative z-10 flex min-h-0 flex-1 flex-col overflow-y-auto px-6 py-2">
    {#if ctx.mode === "install"}
      {#if installStep === 1}
        <InstallWelcomeStep {ctx} {brandIcon} {usbCheckLoading} {usbCheck} />
      {:else if installStep === 2}
        <InstallOptionsStep
          {ctx}
          bind:installDir
          {installDriver}
          {createDesktopShortcut}
          bind:riskAcknowledged
          {restoreBusy}
          {restoreResult}
          {submitError}
          onPickFolder={pickFolder}
          onToggleDriver={() => {
            installDriver = !installDriver;
            if (!installDriver) riskAcknowledged = false;
          }}
          onToggleShortcut={() => (createDesktopShortcut = !createDesktopShortcut)}
          onRestorePoint={handleRestorePoint}
        />
      {:else if installStep === 3}
        <WizardProgressStep
          mode="install"
          percent={progress.percent}
          stepTitle={progress.stepTitle}
          currentMsg={progress.currentMsg}
          logs={progress.logs}
        />
      {:else}
        <InstallDoneStep
          {ctx}
          {installDir}
          finishError={progress.finishError}
          finishWarning={progress.finishWarning}
          finalDriverInstalled={progress.finalDriverInstalled}
          logs={progress.logs}
          bind:launchAfterInstall
          onOpenLogDir={() => void api.installerOpenLogDir().catch(() => {})}
          onRetryDriverInstall={retryDriverInstall}
        />
      {/if}
    {:else if uninstallStep === 1}
      <UninstallOptionsStep
        {ctx}
        {brandIcon}
        {uninstallDriver}
        bind:uninstallRiskAck
        {purgeConfig}
        {submitError}
        onToggleDriver={() => {
          uninstallDriver = !uninstallDriver;
          if (!uninstallDriver) uninstallRiskAck = false;
        }}
        onTogglePurge={() => (purgeConfig = !purgeConfig)}
      />
    {:else if uninstallStep === 2}
      <WizardProgressStep
        mode="uninstall"
        percent={progress.percent}
        stepTitle={progress.stepTitle}
        currentMsg={progress.currentMsg}
        logs={progress.logs}
      />
    {:else}
      <UninstallDoneStep
        finishError={progress.finishError}
        finishWarning={progress.finishWarning}
        currentMsg={progress.currentMsg}
      />
    {/if}
  </main>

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
        <button type="button" class="btn btn-secondary" onclick={() => (installStep = 1)}>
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
        <span class="tnum chip chip-neutral">
          已完成 {progress.percent}%
        </span>
      {:else}
        <div></div>
        <button
          type="button"
          class="btn {hasRetryPrimaryCta ? 'btn-secondary' : 'btn-primary'}"
          data-testid="installer-finish-btn"
          onclick={() => api.installerLaunchAppAndExit(!progress.finishError && launchAfterInstall)}
        >
          {hasRetryPrimaryCta ? "稍后处理并完成" : "完成"}
        </button>
      {/if}
    {:else if uninstallStep === 1}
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
      <span class="tnum chip chip-neutral">
        已完成 {progress.percent}%
      </span>
    {:else}
      <div></div>
      <button type="button" class="btn btn-primary" onclick={() => api.installerClose()}>
        完成
      </button>
    {/if}
  </footer>
</div>
