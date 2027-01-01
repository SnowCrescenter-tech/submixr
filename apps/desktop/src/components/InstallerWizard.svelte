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
  import BrandMark from "./icons/BrandMark.svelte";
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
  let userToggledDriver = $state(false);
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
  const driverRestrictedByDisk = $derived(
    usbCheckLoading || usbCheck === null || usbCheck.status !== "ok",
  );
  const canRetryDriver = $derived(!driverRestrictedByDisk && ctx.driver_payload_available);
  const hasInstallError = $derived(
    ctx.mode === "install" && installStep === 4 && Boolean(progress.finishError),
  );
  const hasDriverRetryCta = $derived(
    ctx.mode === "install" &&
      installStep === 4 &&
      !progress.finishError &&
      Boolean(progress.finishWarning) &&
      canRetryDriver,
  );
  const effectiveInstallDriver = $derived(
    !driverRestrictedByDisk && ctx.driver_payload_available && installDriver,
  );
  const canStartInstall = $derived(
    !usbCheckLoading &&
      installDir.trim().length > 0 &&
      (!effectiveInstallDriver || riskAcknowledged),
  );
  const canStartUninstall = $derived(!ctx.driver_installed || !uninstallDriver || uninstallRiskAck);

  $effect(() => subscribeTheme((t) => (theme = t)));
  $effect(() => subscribeBrandIcon((v) => (brandIcon = v)));
  // 磁盘环境未通过校验时强制关闭虚拟驱动并同步清理确认勾选；重新检测通过且用户未手动改过时自动恢复默认
  $effect(() => {
    if (usbCheck !== null && usbCheck.status !== "ok") {
      if (installDriver) installDriver = false;
      if (riskAcknowledged) riskAcknowledged = false;
    } else if (usbCheck?.status === "ok" && !userToggledDriver && installStep === 1) {
      installDriver = ctx.driver_payload_available;
    }
  });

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

  async function runUsbBootCheck() {
    usbCheckLoading = true;
    try {
      usbCheck = await api.installerCheckUsbBoot();
    } catch (e) {
      usbCheck = {
        status: "unknown",
        exit_code: 2,
        summary: `无法完成系统盘类型检测，出于安全原则已禁用虚拟音频驱动，仅支持安装基础版：${String(e)}`,
        details: ["系统盘检测：无法完成系统盘类型检测（仅支持安装基础版）"],
      };
    } finally {
      usbCheckLoading = false;
    }
  }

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
        if (!userToggledDriver) {
          installDriver =
            info.driver_payload_available && (usbCheck === null || usbCheck.status === "ok");
        }
        if (!info.driver_installed) {
          uninstallDriver = false;
          uninstallRiskAck = false;
        }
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
            if (n === 2) {
              progress = {
                ...progress,
                percent: 62,
                stepTitle: "正在移除组件与快捷方式",
                currentMsg: "清理快捷方式、自启项与卸载注册表…",
                logs: [
                  "[15%] 停止运行中的 Submixr 主程序…",
                  "[40%] 移除桌面与开始菜单快捷方式",
                  "[62%] 清理系统卸载注册表项…",
                ],
              };
            } else if (n === 3) {
              progress = {
                ...progress,
                percent: 100,
                stepTitle: "卸载完成",
                currentMsg: uninstallDriver
                  ? "Submixr 主程序及虚拟音频驱动已从您的电脑中安全移除。"
                  : "Submixr 主程序已从您的电脑中安全移除。",
                finished: true,
              };
            }
          }
        }
      } catch (e) {
        submitError = String(e);
      }
    })();

    void runUsbBootCheck();

    return subscribeTauriEvents([
      ["installer-progress", (payload) => applyIncomingEvent(payload as InstallerProgressEvent)],
    ]);
  });

  async function pickFolder() {
    const picked = await api.installerPickDirectory(installDir);
    if (picked) installDir = picked;
  }

  async function handleRestorePoint() {
    if (restoreBusy || restoreResult?.ok) return;
    restoreBusy = true;
    try {
      restoreResult = await api.installerCreateRestorePoint();
    } finally {
      restoreBusy = false;
    }
  }

  function simulateMockProgress(target: "install" | "uninstall", withDriver: boolean) {
    buildMockProgressEvents(target, installDir, withDriver).forEach((ev, idx) => {
      window.setTimeout(() => applyIncomingEvent(ev), (idx + 1) * 260);
    });
  }

  async function startInstall() {
    if (!canStartInstall) return;
    const requestedDriver = effectiveInstallDriver;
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
        install_driver: requestedDriver,
        risk_acknowledged: requestedDriver ? riskAcknowledged : false,
        create_desktop_shortcut: createDesktopShortcut,
      });
      if (BROWSER_MOCK) simulateMockProgress("install", requestedDriver);
    } catch (e) {
      installStep = 2;
      submitError = String(e);
    }
  }

  async function retryDriverInstall() {
    if (!canRetryDriver) return;
    userToggledDriver = true;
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
      if (BROWSER_MOCK) simulateMockProgress("uninstall", uninstallDriver);
    } catch (e) {
      uninstallStep = 1;
      submitError = String(e);
    }
  }
</script>

<div class="relative flex h-full w-full flex-col overflow-hidden select-none" data-testid="installer-wizard">
  <InstallerBackdrop {theme} active={isRunning} welcome={ctx.mode === "install" && installStep === 1} />

  <header
    class="relative z-10 flex h-12 shrink-0 items-center justify-between gap-3 px-6"
    data-tauri-drag-region
  >
    <div class="flex items-center gap-3" data-tauri-drag-region>
      <BrandMark variant={brandIcon} size={22} />
      <span class="text-[length:var(--text-base)] font-semibold tracking-tight" style:color="var(--text-primary)">
        Submixr
      </span>
      <ol class="m-0 flex list-none items-center gap-1.5 p-0 pl-1" aria-label="向导步骤">
        {#each Array.from({ length: totalSteps }, (_, i) => i + 1) as stepNum (stepNum)}
          <li
            class="flex items-center"
            aria-current={stepNum === currentStepIndex ? "step" : undefined}
          >
            <span
              class="wiz-step-dot"
              class:wiz-step-done={stepNum < currentStepIndex}
              class:wiz-step-now={stepNum === currentStepIndex}
            ></span>
          </li>
        {/each}
        <li class="tnum ml-1 text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
          {currentStepIndex}/{totalSteps} {currentStepLabel}
        </li>
      </ol>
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
        <InstallWelcomeStep
          {ctx}
          {brandIcon}
          {usbCheckLoading}
          {usbCheck}
          {submitError}
          onRetryUsbCheck={runUsbBootCheck}
        />
      {:else if installStep === 2}
        <InstallOptionsStep
          {ctx}
          {usbCheck}
          {driverRestrictedByDisk}
          bind:installDir
          installDriver={effectiveInstallDriver}
          {createDesktopShortcut}
          bind:riskAcknowledged
          {restoreBusy}
          {restoreResult}
          {submitError}
          onPickFolder={pickFolder}
          onToggleDriver={() => {
            if (driverRestrictedByDisk || !ctx.driver_payload_available) return;
            userToggledDriver = true;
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
          {installDir}
          finishError={progress.finishError}
          finishWarning={progress.finishWarning}
          finalDriverInstalled={progress.finalDriverInstalled}
          logs={progress.logs}
          {canRetryDriver}
          onOpenLogDir={() => void api.installerOpenLogDir().catch(() => {})}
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
          if (!ctx.driver_installed) return;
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
        {uninstallDriver}
        logs={progress.logs}
        onOpenLogDir={() => void api.installerOpenLogDir().catch(() => {})}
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
          {#if !usbCheckLoading && driverRestrictedByDisk}
            <span class="text-[length:var(--text-xs)] notice-warn-text">
              当前磁盘环境仅支持安装基础版
            </span>
          {/if}
          <button
            type="button"
            class="btn btn-primary"
            disabled={usbCheckLoading}
            data-testid="installer-next-btn"
            onclick={() => (installStep = 2)}
          >
            <span>{!usbCheckLoading && driverRestrictedByDisk ? "安装基础版" : "继续"}</span>
            <UiIcon name="chevron-right" size={14} />
          </button>
        </div>
      {:else if installStep === 2}
        <button type="button" class="btn btn-secondary" onclick={() => (installStep = 1)}>
          <UiIcon name="arrow-left" size={14} />
          <span>返回</span>
        </button>
        <div class="flex items-center gap-3">
          {#if effectiveInstallDriver && !riskAcknowledged}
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
      {:else}
        {#if !progress.finishError}
          <label
            class="flex shrink-0 cursor-pointer items-center gap-2"
            data-testid="installer-done-launch-checkbox"
          >
            <input type="checkbox" class="cbx" bind:checked={launchAfterInstall} />
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              立即启动 Submixr
            </span>
          </label>
        {:else}
          <button
            type="button"
            class="btn btn-secondary shrink-0"
            onclick={() => {
              submitError = null;
              installStep = 2;
            }}
          >
            <UiIcon name="arrow-left" size={14} />
            <span>返回修改选项</span>
          </button>
        {/if}
        <div class="flex shrink-0 items-center gap-2.5">
          <button
            type="button"
            class="btn {hasInstallError || hasDriverRetryCta ? 'btn-secondary' : 'btn-primary'}"
            data-testid="installer-finish-btn"
            onclick={() => api.installerLaunchAppAndExit(!progress.finishError && launchAfterInstall)}
          >
            {hasInstallError ? "关闭" : hasDriverRetryCta ? "稍后处理并完成" : "完成"}
          </button>
          {#if hasInstallError}
            <button
              type="button"
              class="btn btn-primary"
              data-testid="installer-done-retry-btn"
              onclick={startInstall}
            >
              重试安装
            </button>
          {:else if hasDriverRetryCta}
            <button
              type="button"
              class="btn btn-primary"
              data-testid="installer-done-retry-btn"
              onclick={retryDriverInstall}
            >
              重新安装驱动
            </button>
          {/if}
        </div>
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
    {:else}
      <div></div>
      <button type="button" class="btn btn-primary" onclick={() => api.installerClose()}>
        完成
      </button>
    {/if}
  </footer>
</div>
