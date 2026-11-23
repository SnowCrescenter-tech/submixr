<script lang="ts">
  /**
   * 全局设置中心（常规与权限 / 降噪与均衡器 / 性能与通道 / 外观）。
   */
  import { api } from "../lib/api";
  import type {
    AppSettings,
    HotkeyStatus,
    MatrixStatus,
    StartupStatus,
    VirtualAudioStatus,
  } from "../lib/api";
  import {
    subscribeTheme,
    setThemePreference,
    subscribeBrandIcon,
    setBrandIconPreference,
    type ResolvedTheme,
    type ThemePreference,
    type BrandIconPreference,
    type BrandIconVariant,
  } from "../lib/theme";
  import DspPanel from "./DspPanel.svelte";
  import SelectMenu from "./SelectMenu.svelte";
  import type { SelectOption } from "./SelectMenu.svelte";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  export type SettingsSection = "general" | "denoise" | "engine" | "appearance";

  interface Props {
    initialSection?: SettingsSection;
    settings: AppSettings;
    matrixStatus: MatrixStatus | null;
    virtualStatus: VirtualAudioStatus | null;
    onSettingsUpdated: (s: AppSettings) => void;
    onRefreshEngine: () => void;
  }

  let {
    initialSection = "general",
    settings,
    matrixStatus,
    virtualStatus,
    onSettingsUpdated,
    onRefreshEngine,
  }: Props = $props();

  let section = $state<SettingsSection>("general");

  $effect(() => {
    section = initialSection;
  });

  let themePref = $state<ThemePreference>("auto");
  let resolvedTheme = $state<ResolvedTheme>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");
  let resolvedBrandIcon = $state<BrandIconVariant>("dark");

  // 启动与权限 / 全局快捷键状态
  let startupStatus = $state<StartupStatus | null>(null);
  let startupBusy = $state(false);
  let startupError = $state<string | null>(null);
  let hotkeyStatus = $state<HotkeyStatus | null>(null);
  let hotkeyBusy = $state(false);
  let hotkeyError = $state<string | null>(null);

  let engineBusy = $state(false);
  let statusNotice = $state<string | null>(null);
  let confirmClearAll = $state(false);

  $effect(() => {
    return subscribeTheme((resolved, pref) => {
      resolvedTheme = resolved;
      themePref = pref;
    });
  });

  $effect(() => {
    return subscribeBrandIcon((resolved, pref) => {
      resolvedBrandIcon = resolved;
      brandIconPref = pref;
    });
  });

  async function loadSystemStates() {
    try {
      const [st, hk] = await Promise.all([
        api.getStartupStatus().catch(() => null),
        api.getHotkeyStatus().catch(() => null),
      ]);
      if (st) startupStatus = st;
      if (hk) hotkeyStatus = hk;
    } catch {
      /* ignore */
    }
  }

  $effect(() => {
    void loadSystemStates();
  });

  const MIC_HOTKEY_OPTIONS: SelectOption[] = [
    { value: "", label: "关闭" },
    { value: "Ctrl+Shift+M", label: "Ctrl + Shift + M" },
    { value: "Ctrl+Alt+M", label: "Ctrl + Alt + M" },
    { value: "Alt+Shift+M", label: "Alt + Shift + M" },
    { value: "F9", label: "F9" },
  ];

  const OUT_HOTKEY_OPTIONS: SelectOption[] = [
    { value: "", label: "关闭" },
    { value: "Ctrl+Shift+O", label: "Ctrl + Shift + O" },
    { value: "Ctrl+Alt+O", label: "Ctrl + Alt + O" },
    { value: "Alt+Shift+O", label: "Alt + Shift + O" },
    { value: "F10", label: "F10" },
  ];

  const DELAY_OPTIONS: Array<{ value: number; label: string }> = [
    { value: 0, label: "立即" },
    { value: 15, label: "15 秒" },
    { value: 30, label: "30 秒" },
  ];

  const CABLE_OPTIONS: SelectOption[] = Array.from({ length: 11 }, (_, i) => {
    const count = i + 2;
    return {
      value: String(count),
      label: `${count} 条虚拟通道`,
      badge: count === 4 ? "推荐" : undefined,
    };
  });

  const BUFFER_PROFILES: Array<{
    id: AppSettings["buffer_profile"];
    name: string;
    latency: string;
    desc: string;
  }> = [
    { id: "low", name: "低延迟", latency: "80 ms", desc: "有线设备优先" },
    { id: "balanced", name: "均衡", latency: "140 ms", desc: "推荐默认" },
    { id: "stable", name: "高稳定", latency: "250 ms", desc: "弱信号抗抖动" },
  ];

  const THEME_OPTIONS = $derived<Array<{ id: ThemePreference; label: string }>>([
    { id: "auto", label: "跟随系统" },
    { id: "dark", label: "深色" },
    { id: "light", label: "浅色" },
  ]);

  const BRAND_ICONS: Array<{ id: BrandIconVariant; title: string }> = [
    { id: "default", title: "海洋蓝" },
    { id: "dark", title: "黑曜石" },
    { id: "light", title: "陶瓷白" },
  ];

  async function applyStartup(enabled: boolean, runAsAdmin: boolean, delaySecs: number) {
    if (startupBusy) return;
    startupBusy = true;
    startupError = null;
    statusNotice = null;
    try {
      const next = await api.setStartupConfig(enabled, runAsAdmin, delaySecs);
      startupStatus = next;
      onSettingsUpdated({ ...settings, startup_delay_secs: next.delay_secs });
      if (!next.autostart_enabled) {
        statusNotice = "已关闭开机自启动";
      } else if (next.run_as_admin) {
        statusNotice = `已开启管理员免 UAC 自启（延迟 ${next.delay_secs} 秒）`;
      } else {
        statusNotice = next.delay_secs > 0 ? `已开启开机自启（延迟 ${next.delay_secs} 秒）` : "已开启开机自启动";
      }
    } catch (e) {
      startupError = String(e);
      await loadSystemStates();
    } finally {
      startupBusy = false;
    }
  }

  async function handleRestartAsAdmin() {
    if (startupBusy || startupStatus?.is_elevated) return;
    startupBusy = true;
    startupError = null;
    try {
      await api.restartAsAdmin("settings");
    } catch (e) {
      startupError = String(e);
    } finally {
      startupBusy = false;
    }
  }

  async function applyHotkeys(micMute: string, outMute: string) {
    if (hotkeyBusy) return;
    hotkeyBusy = true;
    hotkeyError = null;
    try {
      const st = await api.setHotkeys(micMute, outMute);
      hotkeyStatus = st;
      onSettingsUpdated({
        ...settings,
        hotkey_mic_mute: st.mic_mute,
        hotkey_out_mute: st.out_mute,
      });
      if (st.mic_error || st.out_error) {
        hotkeyError = st.mic_error ?? st.out_error;
      }
    } catch (e) {
      hotkeyError = String(e);
    } finally {
      hotkeyBusy = false;
    }
  }

  async function saveEngineConfig(
    bufferProfile: AppSettings["buffer_profile"],
    cableCount: number,
  ) {
    engineBusy = true;
    statusNotice = null;
    try {
      const next = await api.setEngineSettings(bufferProfile, cableCount);
      onSettingsUpdated(next);
      statusNotice =
        cableCount !== (virtualStatus?.cable_count ?? cableCount)
          ? "已保存；通道数变更将在下次启动时生效"
          : `缓冲策略已更新为 ${next.buffer_profile === "low" ? 80 : next.buffer_profile === "stable" ? 250 : 140} ms`;
    } catch (e) {
      statusNotice = String(e);
    } finally {
      engineBusy = false;
    }
  }

  async function handleRestartEngine() {
    engineBusy = true;
    statusNotice = null;
    try {
      const n = await api.restartAudioEngine();
      onRefreshEngine();
      statusNotice = `已重连 ${n} 台物理输出`;
    } catch (e) {
      statusNotice = String(e);
    } finally {
      engineBusy = false;
    }
  }

  async function handleRetryFailed() {
    engineBusy = true;
    statusNotice = null;
    try {
      const left = await api.retryFailedBranches();
      onRefreshEngine();
      statusNotice = left === 0 ? "异常分支已全部恢复" : `仍有 ${left} 台设备被系统占用`;
    } catch (e) {
      statusNotice = String(e);
    } finally {
      engineBusy = false;
    }
  }

  async function handleResetOnboarding() {
    await api.resetOnboarding();
    statusNotice = "下次打开托盘面板将展示首次引导";
  }

  async function handleClearAllRoutes() {
    await api.clearAllCustomRoutes();
    confirmClearAll = false;
    onRefreshEngine();
    statusNotice = "已恢复全部应用为系统默认输出";
  }
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="settings-panel">
  <!-- 设置二级导航胶囊 -->
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="seg-ctrl" role="tablist" aria-label="设置分类">
      <button
        type="button"
        role="tab"
        aria-selected={section === "general"}
        class="seg-btn"
        class:seg-btn-active={section === "general"}
        data-testid="settings-tab-general"
        onclick={() => (section = "general")}
      >
        <UiIcon name="sliders-h" size={13} />
        <span>常规</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "denoise"}
        class="seg-btn"
        class:seg-btn-active={section === "denoise"}
        data-testid="settings-tab-denoise"
        onclick={() => (section = "denoise")}
      >
        <UiIcon name="sparkles" size={13} />
        <span>降噪与均衡器</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "engine"}
        class="seg-btn"
        class:seg-btn-active={section === "engine"}
        data-testid="settings-tab-engine"
        onclick={() => (section = "engine")}
      >
        <UiIcon name="cpu" size={13} />
        <span>性能与通道</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={section === "appearance"}
        class="seg-btn"
        class:seg-btn-active={section === "appearance"}
        data-testid="settings-tab-appearance"
        onclick={() => (section = "appearance")}
      >
        <UiIcon name="sun" size={13} />
        <span>外观</span>
      </button>
    </div>

    {#if statusNotice}
      <span class="chip chip-info">{statusNotice}</span>
    {/if}
  </div>

  <!-- 设置主体 -->
  <div class="min-h-0 flex-1 overflow-y-auto pr-1">
    {#if section === "general"}
      <div class="flex flex-col gap-3" data-testid="settings-general-view">
        <!-- 卡片 1：开机自启与管理员权限（PRD §5.1） -->
        <section class="card flex flex-col gap-3 p-4" data-testid="settings-startup-card">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                启动与权限
              </h3>
              {#if startupStatus?.is_elevated}
                <span class="chip chip-success" data-testid="privilege-badge-admin">管理员权限</span>
              {:else}
                <span class="chip chip-neutral" data-testid="privilege-badge-user">标准用户</span>
              {/if}
            </div>

            {#if startupStatus && !startupStatus.is_elevated}
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                disabled={startupBusy}
                data-testid="btn-restart-admin"
                onclick={handleRestartAsAdmin}
              >
                <UiIcon name="shield-check" size={12} />
                <span>以管理员重启</span>
              </button>
            {/if}
          </div>

          <!-- 开机自启动开关 -->
          <div class="flex items-center justify-between gap-3 rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              开机自启动
            </span>
            <button
              type="button"
              class="swx swx-lg swx-glow"
              role="switch"
              aria-checked={startupStatus?.autostart_enabled ?? false}
              aria-label="开机自启动"
              disabled={startupBusy}
              data-testid="switch-autostart"
              onclick={() => {
                const next = !(startupStatus?.autostart_enabled ?? false);
                void applyStartup(
                  next,
                  next ? (startupStatus?.run_as_admin ?? false) : false,
                  startupStatus?.delay_secs ?? settings.startup_delay_secs,
                );
              }}
            ></button>
          </div>

          {#if startupStatus?.autostart_enabled}
            <!-- 启动延迟 -->
            <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2" style:background="var(--surface-inset)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                启动延迟
              </span>
              <div class="seg-ctrl" role="group" aria-label="开机启动延迟" data-testid="startup-delay-select">
                {#each DELAY_OPTIONS as opt (opt.value)}
                  <button
                    type="button"
                    class="seg-btn"
                    class:seg-btn-active={(startupStatus?.delay_secs ?? settings.startup_delay_secs) === opt.value}
                    disabled={startupBusy}
                    onclick={() =>
                      applyStartup(true, startupStatus?.run_as_admin ?? false, opt.value)}
                  >
                    {opt.label}
                  </button>
                {/each}
              </div>
            </div>
          {/if}

          <!-- 管理员启动授权（免 UAC 计划任务） -->
          <div class="flex items-center justify-between gap-3 rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
            <div class="min-w-0">
              <div class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                以管理员权限开机自启（免 UAC）
              </div>
              <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                允许直接切换以管理员运行的软件音频输出
              </div>
            </div>
            <button
              type="button"
              class="swx swx-lg swx-glow"
              role="switch"
              aria-checked={startupStatus?.run_as_admin ?? false}
              aria-label="以管理员权限开机自启"
              disabled={startupBusy}
              data-testid="switch-autostart-admin"
              onclick={() => {
                const nextAdmin = !(startupStatus?.run_as_admin ?? false);
                void applyStartup(
                  true,
                  nextAdmin,
                  startupStatus?.delay_secs ?? settings.startup_delay_secs,
                );
              }}
            ></button>
          </div>

          {#if startupError}
            <div class="rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-danger notice-danger-text">
              {startupError}
            </div>
          {/if}
        </section>

        <!-- 卡片 2：全局静音快捷键（PRD §6.2） -->
        <section class="card flex flex-col gap-2.5 p-4" data-testid="settings-hotkeys-card">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            全局快捷键
          </h3>

          <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            <div class="flex flex-col gap-1.5 rounded-lg p-3" style:background="var(--surface-inset)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
                静音默认麦克风
              </span>
              <SelectMenu
                options={MIC_HOTKEY_OPTIONS}
                value={hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute}
                disabled={hotkeyBusy}
                ariaLabel="静音默认麦克风快捷键"
                testId="hotkey-mic-select"
                onSelect={(v) =>
                  applyHotkeys(v, hotkeyStatus?.out_mute ?? settings.hotkey_out_mute)}
              />
            </div>

            <div class="flex flex-col gap-1.5 rounded-lg p-3" style:background="var(--surface-inset)">
              <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
                静音默认主输出
              </span>
              <SelectMenu
                options={OUT_HOTKEY_OPTIONS}
                value={hotkeyStatus?.out_mute ?? settings.hotkey_out_mute}
                disabled={hotkeyBusy}
                ariaLabel="静音默认主输出快捷键"
                testId="hotkey-out-select"
                onSelect={(v) =>
                  applyHotkeys(hotkeyStatus?.mic_mute ?? settings.hotkey_mic_mute, v)}
              />
            </div>
          </div>

          {#if hotkeyError}
            <div class="rounded-lg px-3 py-1.5 text-[length:var(--text-xs)] notice-warn notice-warn-text">
              {hotkeyError}
            </div>
          {/if}
        </section>

        <!-- 卡片 3：重置与清理 -->
        <section class="card flex flex-col gap-2 p-4">
          <div class="flex items-center justify-between gap-2">
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              首次使用引导
            </span>
            <button type="button" class="btn btn-secondary btn-sm" onclick={handleResetOnboarding}>
              重新查看
            </button>
          </div>

          <div class="flex items-center justify-between gap-2 pt-1">
            <span class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
              应用路由记忆
            </span>
            {#if !confirmClearAll}
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                onclick={() => (confirmClearAll = true)}
              >
                清空全部
              </button>
            {:else}
              <div class="flex items-center gap-1.5">
                <button type="button" class="btn btn-ghost btn-sm" onclick={() => (confirmClearAll = false)}>
                  取消
                </button>
                <button type="button" class="btn btn-danger btn-sm" onclick={handleClearAllRoutes}>
                  确认清空
                </button>
              </div>
            {/if}
          </div>
        </section>
      </div>
    {:else if section === "denoise"}
      <DspPanel open={true} />
    {:else if section === "engine"}
      <div class="flex flex-col gap-3" data-testid="settings-engine-view">
        <!-- 缓冲策略 -->
        <section class="card p-4">
          <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
            缓冲延迟
          </h3>

          <div class="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-3">
            {#each BUFFER_PROFILES as bp (bp.id)}
              <button
                type="button"
                class="option-card"
                class:option-card-active={settings.buffer_profile === bp.id}
                disabled={engineBusy}
                onclick={() => saveEngineConfig(bp.id, settings.virtual_cable_count)}
              >
                <div class="flex items-center justify-between gap-1">
                  <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                    {bp.name}
                  </span>
                  <span class="tnum chip {settings.buffer_profile === bp.id ? 'chip-accent' : 'chip-neutral'}">
                    {bp.latency}
                  </span>
                </div>
                <p class="mt-1 text-left text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {bp.desc}
                </p>
              </button>
            {/each}
          </div>
        </section>

        <!-- 虚拟通道数量 -->
        <section class="card flex flex-wrap items-center justify-between gap-3 p-4">
          <div class="flex items-center gap-2">
            <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
              虚拟通道数量
            </h3>
            {#if matrixStatus}
              <span class="tnum chip chip-neutral">
                {matrixStatus.active_cables} / {matrixStatus.total_cables} 占用
              </span>
            {/if}
          </div>

          <div class="w-48">
            <SelectMenu
              options={CABLE_OPTIONS}
              value={String(settings.virtual_cable_count)}
              disabled={engineBusy}
              ariaLabel="选择虚拟通道数量"
              testId="settings-cable-count-select"
              onSelect={(v) => saveEngineConfig(settings.buffer_profile, Number(v))}
            />
          </div>
        </section>

        <!-- 驱动与矩阵状态 -->
        <section class="card p-4">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                引擎与驱动状态
              </h3>
              <p class="mt-0.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                {virtualStatus?.message ?? "正在读取虚拟驱动状态"}
              </p>
            </div>
            <div class="flex items-center gap-1.5">
              <button type="button" class="btn btn-secondary btn-sm" disabled={engineBusy} onclick={handleRetryFailed}>
                重试异常
              </button>
              <button type="button" class="btn btn-secondary btn-sm" disabled={engineBusy} onclick={handleRestartEngine}>
                <UiIcon name="refresh" size={12} />
                <span>重新检测</span>
              </button>
            </div>
          </div>

          {#if matrixStatus && matrixStatus.outputs.length > 0}
            <div class="mt-3 flex flex-col gap-1.5">
              {#each matrixStatus.outputs as out (out.endpoint_id)}
                <div
                  class="flex items-center justify-between gap-2 rounded-lg px-3 py-2"
                  style:background="var(--surface-inset)"
                >
                  <div class="min-w-0">
                    <div class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                      {out.label}
                    </div>
                    <div class="tnum text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                      {out.feed_count} 路 · 水位 {Math.round(out.fill_ratio * 100)}% · 延迟 {out.buffer_latency_ms.toFixed(0)} ms
                    </div>
                  </div>
                  <span
                    class="chip {out.state === 'running' ? 'chip-success' : out.state === 'failed' ? 'chip-danger' : 'chip-neutral'}"
                  >
                    {out.state === "running" ? "正常" : out.state === "failed" ? "失败" : out.state}
                  </span>
                </div>
              {/each}
            </div>
          {:else}
            <p class="mt-2.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              当前无活跃的多设备输出通道
            </p>
          {/if}
        </section>
      </div>
    {:else}
      <div class="flex flex-col gap-3" data-testid="settings-appearance-view">
        <!-- 主题配色模式 -->
        <section class="card p-4">
          <div class="flex items-center justify-between gap-2">
            <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
              主题
            </h3>
            <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              当前：{resolvedTheme === "light" ? "浅色" : "深色"}
            </span>
          </div>

          <div class="mt-2.5 grid grid-cols-3 gap-2.5">
            {#each THEME_OPTIONS as opt (opt.id)}
              <button
                type="button"
                class="option-card flex items-center justify-center py-2.5 text-center"
                class:option-card-active={themePref === opt.id}
                data-testid="settings-theme-{opt.id}"
                onclick={() => setThemePreference(opt.id)}
              >
                <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {opt.label}
                </span>
              </button>
            {/each}
          </div>
        </section>

        <!-- 三款主品牌图标切换（仅展示图标与名称，无冗余文字解释） -->
        <section class="card p-4" data-testid="settings-brand-icons">
          <div class="flex items-center justify-between gap-2">
            <h3 class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
              应用图标
            </h3>
            <button
              type="button"
              class="btn btn-secondary btn-sm"
              class:option-pill-on={brandIconPref === "auto"}
              onclick={() => setBrandIconPreference("auto")}
            >
              跟随主题
            </button>
          </div>

          <div class="mt-3 grid grid-cols-3 gap-2.5">
            {#each BRAND_ICONS as icon (icon.id)}
              <button
                type="button"
                class="option-card flex flex-col items-center py-3.5 text-center"
                class:option-card-active={resolvedBrandIcon === icon.id && brandIconPref !== "auto"}
                data-testid="settings-icon-{icon.id}"
                onclick={() => setBrandIconPreference(icon.id)}
              >
                <BrandIcon variant={icon.id} size={48} />
                <div class="mt-2 text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                  {icon.title}
                </div>
              </button>
            {/each}
          </div>
        </section>
      </div>
    {/if}
  </div>
</div>

<style>
  .option-card {
    padding: 10px 12px;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    background: var(--surface-inset);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .option-card:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    border-color: transparent;
  }
  .option-card-active {
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
  }

  .option-pill-on {
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
  }

  @media (prefers-contrast: more) {
    .option-card-active,
    .option-pill-on {
      border-color: var(--color-accent);
    }
  }
</style>
