<script lang="ts">
  /**
   * 极简托盘声音面板（380px 定宽，替代 Windows 原生音量弹出窗）。
   *
   * 层级规范：
   * 1. 顶部精简标题栏：品牌徽章 + 状态指示 + 主题切换
   * 2. 系统输出设备卡：SelectMenu 选物理设备 + 集成“配方”菜单 + 静音/主音量/实时电平
   * 3. 麦克风设备卡：SelectMenu 选物理麦 + 集成“AI 降噪开关” + 静音/输入音量/实时电平
   * 4. 底部主导航栏：左侧“设置”按钮 | 右侧“应用声音设置”按钮（严禁在中间堆砌 FPS/帧数等无用遥测文字）
   */
  import { tick } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    PhysicalDevice,
    ProfileSummary,
    SystemAudioSupport,
    MicChainStatus,
    MatrixStatus,
  } from "../lib/api";
  import { gatedInterval } from "../lib/ticker";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import {
    subscribeTheme,
    toggleTheme,
    subscribeBrandIcon,
    type ResolvedTheme,
    type BrandIconVariant,
  } from "../lib/theme";
  import MeterBar from "./MeterBar.svelte";
  import Onboarding from "./Onboarding.svelte";
  import SelectMenu from "./SelectMenu.svelte";
  import type { SelectOption } from "./SelectMenu.svelte";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import StatusBadgeIcon from "./icons/StatusBadgeIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  let showOnboarding = $state(false);
  let theme = $state<ResolvedTheme>("dark");
  let brandIcon = $state<BrandIconVariant>("dark");

  let outputs = $state<PhysicalDevice[]>([]);
  let inputs = $state<PhysicalDevice[]>([]);
  let defOutId = $state<string | null>(null);
  let defInId = $state<string | null>(null);
  let outVolume = $state(0.8);
  let outMuted = $state(false);
  let inVolume = $state(0.85);
  let inMuted = $state(false);
  let sysAudio = $state<SystemAudioSupport | null>(null);
  let actionError = $state<string | null>(null);
  let busy = $state(false);

  // 麦克风 AI 降噪直连开关状态
  let denoiseOn = $state(false);
  let denoiseMix = $state(100);
  let micChain = $state<MicChainStatus | null>(null);
  let customAppCount = $state(0);
  let totalAppCount = $state(0);
  let matrixStatus = $state<MatrixStatus | null>(null);

  // 设备配方（集成在系统输出卡片内部）
  let profileMenuOpen = $state(false);
  let profiles = $state<ProfileSummary[]>([]);
  let activeProfile = $state<string | null>(null);
  let profileBusy = $state(false);
  let profileResult = $state<string | null>(null);
  let savingFormOpen = $state(false);
  let savingDraftName = $state("");
  let pendingDeleteName = $state<string | null>(null);
  let saveInputEl: HTMLInputElement | undefined = $state();
  let profileWrapEl: HTMLElement | undefined = $state();
  let rootPanelEl: HTMLElement | undefined = $state();

  $effect(() => {
    const off = subscribeTheme((t) => {
      theme = t;
    });
    return off;
  });

  $effect(() => {
    const off = subscribeBrandIcon((resolved) => {
      brandIcon = resolved;
    });
    return off;
  });

  const currentOutLabel = $derived(
    outputs.find((o) => o.endpoint_id === defOutId)?.friendly_name ?? "",
  );

  const outputOptions: SelectOption[] = $derived(
    outputs.map((o) => ({
      value: o.endpoint_id,
      label: o.friendly_name,
      iconKind: inferDeviceKind(o.friendly_name),
      badge: o.is_default ? "默认" : undefined,
    })),
  );

  const inputOptions: SelectOption[] = $derived(
    inputs.map((i) => ({
      value: i.endpoint_id,
      label: i.friendly_name,
      iconKind: inferDeviceKind(i.friendly_name),
      badge: i.is_default ? "默认" : undefined,
    })),
  );

  const traySummary = $derived.by(() => {
    if (outMuted) return { label: "输出已静音", tone: "muted" as const, kind: "muted" as const };
    const failed = matrixStatus?.outputs.some((o) => o.state === "failed");
    if (failed) return { label: "设备异常自愈中", tone: "warn" as const, kind: "heal" as const };
    if (customAppCount > 0 && matrixStatus && matrixStatus.outputs.length > 0) {
      return {
        label: `${customAppCount} 项自定义多路分发`,
        tone: "active" as const,
        kind: "active" as const,
      };
    }
    return { label: "音频通道就绪", tone: "idle" as const, kind: "idle" as const };
  });

  async function syncPopoverHeight() {
    await tick();
    if (!rootPanelEl || BROWSER_MOCK) return;
    const h = Math.max(320, Math.min(520, rootPanelEl.scrollHeight));
    void api.setPopoverHeight(h);
  }

  // 外部点击与 Escape 关闭配方浮层
  $effect(() => {
    if (!profileMenuOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (profileWrapEl && target && !profileWrapEl.contains(target)) {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKey);
    };
  });

  async function refreshAll() {
    try {
      const [outs, ins, defOut, defIn, sup, dsp, appList, mx, micSt] = await Promise.all([
        api.listPhysicalOutputs(),
        api.listPhysicalInputs(),
        api.getDefaultOutput(),
        api.getDefaultInput(),
        api.probeSystemAudio(),
        api.getDspSettings().catch(() => null),
        api.listApps().catch(() => []),
        api.getMatrixStatus().catch(() => null),
        api.getMicChainStatus().catch(() => null),
      ]);

      outputs = outs;
      inputs = ins;
      defOutId = outs.some((o) => o.endpoint_id === defOut) ? defOut : (outs[0]?.endpoint_id ?? null);
      defInId = ins.some((i) => i.endpoint_id === defIn) ? defIn : (ins[0]?.endpoint_id ?? null);
      sysAudio = sup;
      totalAppCount = appList.length;
      customAppCount = appList.filter((a) => a.desired_targets.length > 0).length;
      matrixStatus = mx;
      micChain = micSt;

      if (dsp) {
        denoiseOn = dsp.denoise_enabled;
        denoiseMix = dsp.denoise_mix;
      }

      if (defOutId) {
        outVolume = await api.getEndpointVolume(defOutId).catch(() => outVolume);
        outMuted = await api.getEndpointMute(defOutId).catch(() => outMuted);
      }
      if (defInId) {
        inVolume = await api.getEndpointVolume(defInId).catch(() => inVolume);
        inMuted = await api.getEndpointMute(defInId).catch(() => inMuted);
      }
    } catch (e) {
      actionError = String(e);
    } finally {
      void syncPopoverHeight();
    }
  }

  // 启动加载 & 检查持久化引导标志
  $effect(() => {
    void api
      .onboardingCompleted()
      .then((done) => {
        showOnboarding = !done;
        void syncPopoverHeight();
      })
      .catch(() => {});
    void refreshAll();
  });

  // 20Hz 高效二进制电平采样（隐藏时由 Rust 停 rAF 门控零开销）
  $effect(() => {
    return gatedInterval(async () => {
      try {
        ingestMeterFrame(await api.pollMeter());
      } catch {
        /* 跳过单帧异常 */
      }
    }, POLL_MS);
  });

  // 2s 低频设备与活跃应用计数同步（零 WASAPI 重枚举或低频检测）
  $effect(() => {
    return gatedInterval(async () => {
      if (showOnboarding) return;
      try {
        const [appList, mx, dsp, micSt] = await Promise.all([
          api.listApps(),
          api.getMatrixStatus(),
          api.getDspSettings(),
          api.getMicChainStatus(),
        ]);
        totalAppCount = appList.length;
        customAppCount = appList.filter((a) => a.desired_targets.length > 0).length;
        matrixStatus = mx;
        denoiseOn = dsp.denoise_enabled;
        denoiseMix = dsp.denoise_mix;
        micChain = micSt;
      } catch {
        /* ignore */
      }
    }, 2000);
  });

  async function onPickDefaultOut(id: string) {
    if (!id || busy) return;
    busy = true;
    actionError = null;
    try {
      const actual = await api.setDefaultOutput(id);
      defOutId = actual;
      outVolume = await api.getEndpointVolume(actual).catch(() => outVolume);
      outMuted = await api.getEndpointMute(actual).catch(() => outMuted);
      outputs = await api.listPhysicalOutputs().catch(() => outputs);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  async function onPickDefaultIn(id: string) {
    if (!id || busy) return;
    busy = true;
    actionError = null;
    try {
      const actual = await api.setDefaultInput(id);
      defInId = actual;
      inVolume = await api.getEndpointVolume(actual).catch(() => inVolume);
      inMuted = await api.getEndpointMute(actual).catch(() => inMuted);
      inputs = await api.listPhysicalInputs().catch(() => inputs);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  let outVolTimer: number | undefined;
  let pendingOutVol = 1;
  function onOutVolInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    outVolume = v;
    pendingOutVol = v;
    clearTimeout(outVolTimer);
    outVolTimer = window.setTimeout(async () => {
      if (!defOutId) return;
      try {
        outVolume = await api.setEndpointVolume(defOutId, pendingOutVol);
      } catch (err) {
        actionError = String(err);
      }
    }, 80);
  }

  async function onToggleOutMute() {
    if (!defOutId || busy) return;
    busy = true;
    actionError = null;
    try {
      outMuted = await api.setEndpointMute(defOutId, !outMuted);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  let inVolTimer: number | undefined;
  let pendingInVol = 1;
  function onInVolInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    inVolume = v;
    pendingInVol = v;
    clearTimeout(inVolTimer);
    inVolTimer = window.setTimeout(async () => {
      if (!defInId) return;
      try {
        inVolume = await api.setEndpointVolume(defInId, pendingInVol);
      } catch (err) {
        actionError = String(err);
      }
    }, 80);
  }

  async function onToggleInMute() {
    if (!defInId || busy) return;
    busy = true;
    actionError = null;
    try {
      inMuted = await api.setEndpointMute(defInId, !inMuted);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  async function onToggleDenoise() {
    const next = !denoiseOn;
    denoiseOn = next;
    try {
      const updated = await api.setDenoise(next, denoiseMix > 0 ? denoiseMix : 100);
      denoiseOn = updated.denoise_enabled;
      denoiseMix = updated.denoise_mix;
      micChain = await api.getMicChainStatus().catch(() => null);
    } catch (e) {
      denoiseOn = !next;
      actionError = String(e);
    }
  }

  async function toggleProfileMenu() {
    profileMenuOpen = !profileMenuOpen;
    savingFormOpen = false;
    pendingDeleteName = null;
    if (profileMenuOpen) {
      try {
        profiles = await api.listProfiles();
      } catch (e) {
        actionError = String(e);
      }
    }
  }

  async function pickProfile(name: string) {
    profileBusy = true;
    actionError = null;
    try {
      const report = await api.applyProfile(name);
      activeProfile = name;
      profileResult = report;
      profileMenuOpen = false;
      await refreshAll();
    } catch (e) {
      actionError = String(e);
    } finally {
      profileBusy = false;
      void syncPopoverHeight();
    }
  }

  async function startSaveProfile() {
    savingFormOpen = true;
    savingDraftName = "";
    pendingDeleteName = null;
    await tick();
    saveInputEl?.focus();
  }

  async function submitSaveProfile() {
    const name = savingDraftName.trim();
    if (!name || profileBusy) return;
    profileBusy = true;
    try {
      await api.saveProfile(name);
      profiles = await api.listProfiles();
      activeProfile = name;
      savingFormOpen = false;
      savingDraftName = "";
    } catch (e) {
      actionError = String(e);
    } finally {
      profileBusy = false;
    }
  }

  async function confirmDeleteProfile(name: string) {
    profileBusy = true;
    try {
      await api.deleteProfile(name);
      profiles = await api.listProfiles();
      if (activeProfile === name) activeProfile = null;
      pendingDeleteName = null;
    } catch (e) {
      actionError = String(e);
    } finally {
      profileBusy = false;
    }
  }

  function handleOpenApps() {
    void api.openWorkspace("apps");
  }

  function handleOpenSettings() {
    void api.openWorkspace("settings");
  }
</script>

<div
  bind:this={rootPanelEl}
  class="flex h-full w-full flex-col justify-between px-3.5 py-3 select-none"
  data-testid="main-panel"
>
  {#if showOnboarding}
    <Onboarding
      onDone={(openAppsAfter) => {
        showOnboarding = false;
        void refreshAll();
        if (openAppsAfter) handleOpenApps();
      }}
      onCancel={() => {
        showOnboarding = false;
        void refreshAll();
      }}
    />
  {:else}
    <!-- 顶部极简标题与状态栏 -->
    <header class="flex items-center justify-between gap-2 pb-2">
      <div class="flex min-w-0 items-center gap-2">
        <BrandIcon variant={brandIcon} size={22} />
        <div class="min-w-0">
          <div class="flex items-center gap-1.5">
            <span class="text-[length:var(--text-base)] font-semibold tracking-tight" style:color="var(--text-primary)">
              Submixr
            </span>
            <span
              class="inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[length:var(--text-2xs)] font-medium
                {traySummary.tone === 'active'
                  ? 'notice-ok notice-ok-text'
                  : traySummary.tone === 'warn'
                    ? 'notice-warn notice-warn-text'
                    : 'chip-neutral'}"
            >
              <StatusBadgeIcon status={traySummary.kind} size={9} />
              <span>{traySummary.label}</span>
            </span>
          </div>
        </div>
      </div>

      <button
        type="button"
        class="btn btn-ghost btn-icon h-7 w-7"
        data-testid="theme-toggle"
        onclick={toggleTheme}
        title={theme === "dark" ? "切换到浅色主题" : "切换到深色主题"}
        aria-label={theme === "dark" ? "切换到浅色主题" : "切换到深色主题"}
      >
        <UiIcon name={theme === "dark" ? "sun" : "moon"} size={14} />
      </button>
    </header>

    <!-- 核心双设备卡（与 Windows 原生声音设置对齐） -->
    <main class="flex flex-1 flex-col gap-2.5 overflow-y-auto pr-0.5">
      {#if sysAudio && !sysAudio.available && sysAudio.reason}
        <div
          class="rounded-lg border px-2.5 py-1.5 text-[length:var(--text-2xs)] leading-snug notice-warn notice-warn-text"
        >
          {sysAudio.reason}
        </div>
      {/if}

      <!-- 卡片 1：系统输出设备（含设备配方触发入口） -->
      <section class="card p-2.5" data-testid="popover-output-card">
        <div class="mb-2 flex items-center justify-between gap-2">
          <div class="flex min-w-0 items-center gap-1.5">
            <UiIcon name="volume-on" size={14} class="text-[var(--color-accent-text)]" />
            <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
              系统输出
            </span>
          </div>

          <!-- 配方功能已归位到输出设备卡片内 -->
          <div bind:this={profileWrapEl} class="relative">
            <button
              type="button"
              class="btn btn-secondary btn-sm h-6 gap-1 px-2"
              data-testid="profile-menu-btn"
              onclick={toggleProfileMenu}
              title="应用或保存声卡配方"
            >
              <UiIcon name="layers" size={11} />
              <span>{activeProfile ?? "设备配方"}</span>
              <UiIcon name="chevron-down" size={10} />
            </button>

            {#if profileMenuOpen}
              <div
                class="profile-popover"
                role="menu"
                data-testid="profile-popover-menu"
              >
                <div class="flex items-center justify-between border-b px-2.5 py-1.5" style:border-color="var(--border-subtle)">
                  <span class="text-[length:var(--text-2xs)] font-semibold" style:color="var(--text-secondary)">
                    设备声学配方
                  </span>
                  {#if !savingFormOpen}
                    <button
                      type="button"
                      class="btn btn-ghost btn-sm h-5 px-1.5 text-[var(--color-accent-text)]"
                      onclick={startSaveProfile}
                    >
                      <UiIcon name="plus" size={10} />
                      <span>存当前</span>
                    </button>
                  {/if}
                </div>

                {#if savingFormOpen}
                  <div class="border-b p-2" style:border-color="var(--border-subtle)">
                    <input
                      bind:this={saveInputEl}
                      bind:value={savingDraftName}
                      type="text"
                      placeholder="配方名称（如 夜间观影）"
                      class="inpx"
                      onkeydown={(e) => {
                        if (e.key === "Enter") void submitSaveProfile();
                        if (e.key === "Escape") savingFormOpen = false;
                      }}
                    />
                    <div class="mt-1.5 flex justify-end gap-1">
                      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (savingFormOpen = false)}>
                        取消
                      </button>
                      <button
                        type="button"
                        class="btn btn-primary btn-sm"
                        disabled={!savingDraftName.trim() || profileBusy}
                        onclick={submitSaveProfile}
                      >
                        保存
                      </button>
                    </div>
                  </div>
                {/if}

                <div class="max-h-40 overflow-y-auto py-1">
                  {#each profiles as p (p.name)}
                    <div class="profile-item-row">
                      <button
                        type="button"
                        class="flex min-w-0 flex-1 items-center gap-1.5 text-left"
                        disabled={profileBusy}
                        onclick={() => pickProfile(p.name)}
                      >
                        <span class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                          {p.name}
                        </span>
                        {#if activeProfile === p.name}
                          <UiIcon name="check" size={11} class="shrink-0 text-[var(--color-accent-text)]" />
                        {/if}
                      </button>
                      {#if !p.is_builtin}
                        {#if pendingDeleteName === p.name}
                          <button
                            type="button"
                            class="btn btn-danger btn-sm h-5 px-1.5"
                            onclick={() => confirmDeleteProfile(p.name)}
                          >
                            删除
                          </button>
                        {:else}
                          <button
                            type="button"
                            class="btn btn-ghost btn-icon h-5 w-5"
                            onclick={() => (pendingDeleteName = p.name)}
                            aria-label="删除配方"
                          >
                            <UiIcon name="trash" size={11} />
                          </button>
                        {/if}
                      {/if}
                    </div>
                  {/each}
                </div>
              </div>
            {/if}
          </div>
        </div>

        <SelectMenu
          options={outputOptions}
          value={defOutId}
          disabled={!sysAudio?.available || outputs.length === 0}
          placeholder="未检测到物理输出设备"
          ariaLabel="选择默认物理输出设备"
          testId="output-device-select"
          onSelect={onPickDefaultOut}
        />

        <div class="mt-2.5 flex items-center gap-2">
          <button
            type="button"
            class="btn btn-secondary btn-icon h-7 w-7"
            class:mute-active={outMuted}
            onclick={onToggleOutMute}
            disabled={!defOutId || busy}
            title={outMuted ? "取消静音" : "静音"}
            aria-label={outMuted ? "取消系统输出静音" : "静音系统输出"}
          >
            <UiIcon name={outMuted ? "volume-off" : "volume-on"} size={13} />
          </button>

          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            value={outMuted ? 0 : outVolume}
            disabled={!defOutId}
            oninput={onOutVolInput}
            class="rng min-w-0 flex-1"
            aria-label="系统主音量"
          />

          <span class="tnum w-9 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {outMuted ? "静音" : `${Math.round(outVolume * 100)}%`}
          </span>
        </div>

        <div class="mt-2" class:opacity-45={outMuted} title="{currentOutLabel || '系统输出'}实时电平">
          <MeterBar source="output" tone="output" />
        </div>
      </section>

      <!-- 卡片 2：麦克风输入与集成 AI 降噪开关 -->
      <section class="card p-2.5" data-testid="popover-mic-card">
        <div class="mb-2 flex items-center justify-between gap-2">
          <div class="flex min-w-0 items-center gap-1.5">
            <UiIcon name="mic-on" size={14} class="text-[var(--color-info-text)]" />
            <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
              麦克风输入
            </span>
          </div>

          <!-- 降噪快速开关直接集成进麦克风卡片内 -->
          <div class="flex items-center gap-1.5" data-testid="mic-denoise-control">
            <span
              class="text-[length:var(--text-2xs)] font-medium"
              style:color={denoiseOn ? "var(--color-success-text)" : "var(--text-tertiary)"}
            >
              AI 降噪 {denoiseOn ? `${denoiseMix}%` : "关闭"}
            </span>
            <button
              type="button"
              class="swx swx-glow"
              role="switch"
              aria-checked={denoiseOn}
              aria-label="切换麦克风 AI 降噪"
              data-testid="popover-denoise-switch"
              onclick={onToggleDenoise}
            ></button>
          </div>
        </div>

        <SelectMenu
          options={inputOptions}
          value={defInId}
          disabled={!sysAudio?.available || inputs.length === 0}
          placeholder="未检测到物理麦克风"
          ariaLabel="选择默认物理麦克风"
          testId="mic-device-select"
          onSelect={onPickDefaultIn}
        />

        <div class="mt-2.5 flex items-center gap-2">
          <button
            type="button"
            class="btn btn-secondary btn-icon h-7 w-7"
            class:mute-active={inMuted}
            onclick={onToggleInMute}
            disabled={!defInId || busy}
            title={inMuted ? "取消静音" : "静音麦克风"}
            aria-label={inMuted ? "取消麦克风静音" : "静音麦克风"}
          >
            <UiIcon name={inMuted ? "mic-off" : "mic-on"} size={13} />
          </button>

          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            value={inMuted ? 0 : inVolume}
            disabled={!defInId}
            oninput={onInVolInput}
            class="rng min-w-0 flex-1"
            aria-label="麦克风输入增益"
          />

          <span class="tnum w-9 shrink-0 text-right text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            {inMuted ? "静音" : `${Math.round(inVolume * 100)}%`}
          </span>
        </div>

        <div class="mt-2" class:opacity-45={inMuted} title="麦克风实时电平">
          <MeterBar source="mic" tone="mic" />
        </div>

        {#if denoiseOn && micChain && !micChain.running && micChain.reason}
          <p class="mt-1.5 text-[length:var(--text-2xs)] notice-warn-text">
            {micChain.reason}
          </p>
        {/if}
      </section>

      {#if profileResult}
        <div
          class="flex items-start justify-between gap-2 rounded-lg border px-2.5 py-1.5 text-[length:var(--text-2xs)] notice-ok notice-ok-text"
        >
          <span class="line-clamp-2">{profileResult}</span>
          <button
            type="button"
            class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
            onclick={() => (profileResult = null)}
            aria-label="关闭配方结果"
          >
            <UiIcon name="close" size={10} />
          </button>
        </div>
      {/if}

      {#if actionError}
        <div
          class="flex items-start justify-between gap-2 rounded-lg border px-2.5 py-1.5 text-[length:var(--text-2xs)] notice-danger notice-danger-text"
        >
          <span class="line-clamp-2">{actionError}</span>
          <button
            type="button"
            class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
            onclick={() => (actionError = null)}
            aria-label="关闭错误提示"
          >
            <UiIcon name="close" size={10} />
          </button>
        </div>
      {/if}
    </main>

    <!-- 底部栏：左“设置”，右“应用声音设置”（中间留白，绝不展示帧数/FPS） -->
    <footer
      class="mt-2.5 flex items-center justify-between gap-2 border-t pt-2.5"
      style:border-color="var(--border-subtle)"
      data-testid="popover-footer"
    >
      <button
        type="button"
        class="btn btn-secondary flex-1 justify-center gap-1.5 py-2"
        data-testid="btn-open-settings"
        onclick={handleOpenSettings}
      >
        <UiIcon name="settings" size={13} />
        <span>设置</span>
      </button>

      <button
        type="button"
        class="btn btn-primary flex-[1.45] justify-center gap-1.5 py-2"
        data-testid="btn-open-apps"
        onclick={handleOpenApps}
      >
        <UiIcon name="sliders" size={13} />
        <span>应用声音设置</span>
        {#if totalAppCount > 0}
          <span
            class="tnum ml-0.5 rounded-full px-1.5 py-0 text-[length:var(--text-2xs)] font-semibold"
            style:background="rgb(0 0 0 / 0.24)"
            style:color="#ffffff"
          >
            {customAppCount > 0 ? `${customAppCount}/${totalAppCount}` : totalAppCount}
          </span>
        {/if}
      </button>
    </footer>
  {/if}
</div>

<style>
  .mute-active {
    background: var(--color-danger-soft);
    border-color: var(--border-danger);
    color: var(--color-danger-text);
  }

  .profile-popover {
    position: absolute;
    right: 0;
    top: calc(100% + 5px);
    z-index: 65;
    width: 220px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
  }

  .profile-item-row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 5px 10px;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }
  .profile-item-row:hover {
    background: var(--surface-inset-hover);
  }
</style>
