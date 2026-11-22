<script lang="ts">
  /**
   * 托盘主浮窗（380px 定宽）。
   *
   * 布局节奏（Apple Wayfinding & Grouping）：
   * - 顶部控制甲板：极简品牌标识 + 主题切换 + 引导触发；系统输出 & 麦克风紧凑控制分组
   * - 中部应用流：柔隐边缘滚动列表 + 谐波空状态引导
   * - 底部工具栏：单层高不透明配方菜单（含内联保存与双步删除确认）+ 遥测 + 抽屉开关
   *
   * 严守性能与零回归契约：
   * - 全部轮询走 `gatedInterval`，`poll_meter` 严格维持 20Hz (`POLL_MS = 50`)
   * - 电平条自行 `onTick` 直写 DOM，不在本组件引入高频 `$state`
   * - 主音量拖动维持 80ms 防抖且以读回值为唯一真相
   */
  import { tick } from "svelte";
  import { api } from "../lib/api";
  import type { AppRow, EndpointItem, ProfileSummary, SystemAudioSupport } from "../lib/api";
  import { gatedInterval } from "../lib/ticker";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import {
    subscribeTheme,
    toggleTheme,
    subscribeBrandIcon,
    setBrandIconPreference,
    type ResolvedTheme,
    type BrandIconVariant,
    type BrandIconPreference,
  } from "../lib/theme";
  import AppCard from "./AppCard.svelte";
  import MeterBar from "./MeterBar.svelte";
  import Onboarding from "./Onboarding.svelte";
  import BrandIcon from "./icons/BrandIcon.svelte";
  import BrandMark from "./icons/BrandMark.svelte";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import HarmonicGlyph from "./icons/HarmonicGlyph.svelte";
  import StatusBadgeIcon from "./icons/StatusBadgeIcon.svelte";
  import UiIcon from "./icons/UiIcon.svelte";

  interface Props {
    drawerOpen: boolean;
    onToggleDrawer?: () => void;
  }

  let { drawerOpen, onToggleDrawer }: Props = $props();

  let apps = $state<AppRow[]>([]);
  let showOnboarding = $state(false);
  let manualOnboarding = $state(false);
  let loadError = $state<string | null>(null);
  let perf = $state<string>("");
  let theme = $state<ResolvedTheme>("dark");

  // 系统音频控制面状态
  let outputs = $state<EndpointItem[]>([]);
  let inputs = $state<EndpointItem[]>([]);
  let defOutId = $state<string | null>(null);
  let defInId = $state<string | null>(null);
  let outVolume = $state(1);
  let outMuted = $state(false);
  let inMuted = $state(false);
  let sysAudio = $state<SystemAudioSupport | null>(null);
  let actionError = $state<string | null>(null);
  let busy = $state(false);
  let denoiseOn = $state(false);
  let redetecting = $state(false);

  // 配方状态（含内联新建与双步删除确认，彻底清除原生 prompt / confirm）
  let profileMenuOpen = $state(false);
  let profiles = $state<ProfileSummary[]>([]);
  let activeProfile = $state<string | null>(null);
  let profileBusy = $state(false);
  let profileResult = $state<string | null>(null);
  let savingFormOpen = $state(false);
  let savingDraftName = $state("");
  let pendingDeleteName = $state<string | null>(null);
  let saveInputEl: HTMLInputElement | undefined = $state();
  let profileMenuWrapEl: HTMLElement | undefined = $state();

  // 三款品牌图标风格状态（随主题 / 手动锁定）
  let brandIcon = $state<BrandIconVariant>("dark");
  let brandIconPref = $state<BrandIconPreference>("auto");
  let iconPickerOpen = $state(false);
  let iconPickerWrapEl: HTMLElement | undefined = $state();

  const BRAND_ICON_OPTIONS: Array<{ id: BrandIconVariant; label: string }> = [
    { id: "default", label: "海洋蓝" },
    { id: "dark", label: "黑曜石" },
    { id: "light", label: "陶瓷白" },
  ];

  $effect(() => {
    const off = subscribeTheme((t) => {
      theme = t;
    });
    return off;
  });

  $effect(() => {
    const off = subscribeBrandIcon((resolved, pref) => {
      brandIcon = resolved;
      brandIconPref = pref;
    });
    return off;
  });

  // 外部点击或 Escape 收起品牌图标选择器
  $effect(() => {
    if (!iconPickerOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") iconPickerOpen = false;
    };
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (iconPickerWrapEl && target && !iconPickerWrapEl.contains(target)) {
        iconPickerOpen = false;
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onPointerDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPointerDown);
    };
  });

  // 外部点击或 Escape 收起配方浮层
  $effect(() => {
    if (!profileMenuOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (profileMenuWrapEl && target && !profileMenuWrapEl.contains(target)) {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onPointerDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPointerDown);
    };
  });

  const currentOutLabel = $derived(
    outputs.find((o) => o.endpoint_id === defOutId)?.friendly_name ?? "",
  );
  const currentInLabel = $derived(
    inputs.find((i) => i.endpoint_id === defInId)?.friendly_name ?? "",
  );

  /** 顶部实时总运行态（零额外 IPC 开销，基于已有读回状态派生） */
  const hubStatus = $derived.by((): "idle" | "active" | "muted" | "heal" => {
    if (outMuted) return "muted";
    if (apps.some((a) => a.degraded)) return "heal";
    if (apps.some((a) => a.multi_out || a.branch_gains.length > 0)) return "active";
    return "idle";
  });

  const hubStatusLabel = $derived.by(() => {
    if (hubStatus === "muted") return "已静音";
    if (hubStatus === "heal") return "恢复中";
    if (hubStatus === "active") return "多路同播";
    return "待机";
  });

  async function toggleProfileMenu() {
    profileMenuOpen = !profileMenuOpen;
    if (profileMenuOpen) {
      iconPickerOpen = false;
      profileResult = null;
      savingFormOpen = false;
      pendingDeleteName = null;
      await reloadProfiles();
    }
  }

  async function reloadProfiles() {
    try {
      profiles = await api.listProfiles();
    } catch (e) {
      profileResult = `读取配方失败：${e}`;
    }
  }

  async function applyProfile(name: string) {
    profileBusy = true;
    profileResult = null;
    pendingDeleteName = null;
    try {
      const detail = await api.applyProfile(name);
      profileResult = detail;
      activeProfile = name;
      await reload();
      await api
        .getDspSettings()
        .then((d) => (denoiseOn = d.denoise_enabled))
        .catch(() => {});
    } catch (e) {
      profileResult = `应用失败：${e}`;
    } finally {
      profileBusy = false;
    }
  }

  async function openSaveProfileForm() {
    savingFormOpen = true;
    pendingDeleteName = null;
    await tick();
    saveInputEl?.focus();
  }

  async function submitSaveProfile() {
    const name = savingDraftName.trim();
    if (!name || profileBusy) return;
    profileBusy = true;
    try {
      const path = await api.saveProfile(name);
      profileResult = `已保存到 ${path}`;
      activeProfile = name;
      savingDraftName = "";
      savingFormOpen = false;
      await reloadProfiles();
    } catch (e) {
      profileResult = `保存失败：${e}`;
    } finally {
      profileBusy = false;
    }
  }

  async function confirmRemoveProfile(name: string) {
    profileBusy = true;
    pendingDeleteName = null;
    try {
      await api.deleteProfile(name);
      if (activeProfile === name) activeProfile = null;
      profileResult = `已删除「${name}」`;
      await reloadProfiles();
    } catch (e) {
      profileResult = `删除失败：${e}`;
    } finally {
      profileBusy = false;
    }
  }

  async function syncSystemState() {
    try {
      const [dOut, dIn] = await Promise.all([api.getDefaultOutput(), api.getDefaultInput()]);
      defOutId = dOut;
      defInId = dIn;

      if (dOut) {
        const [v, m] = await Promise.all([
          api.getEndpointVolume(dOut).catch(() => null),
          api.getEndpointMute(dOut).catch(() => null),
        ]);
        if (v !== null && !isDragging) outVolume = v;
        if (m !== null) outMuted = m;
      }
      if (dIn) {
        inMuted = await api.getEndpointMute(dIn).catch(() => false);
      }
    } catch {
      /* 同步失败不打断界面 */
    }
  }

  async function reload() {
    try {
      const a = await api.listApps();
      apps = a;
      loadError = null;
      await syncSystemState();

      api
        .onboardingCompleted()
        .then((done) => {
          if (!manualOnboarding) {
            showOnboarding = !done;
          }
        })
        .catch(() => {});
    } catch (e) {
      loadError = String(e);
    }
  }

  async function refreshEndpoints() {
    try {
      const [o, i] = await Promise.all([api.listOutputEndpoints(), api.listInputEndpoints()]);
      outputs = o;
      inputs = i;
    } catch (e) {
      actionError = `枚举设备失败：${e}`;
    }
  }

  async function redetectApps() {
    if (redetecting) return;
    redetecting = true;
    actionError = null;
    try {
      const n = await api.refreshSessions();
      await reload();
      if (n === 0) {
        actionError = "已重新检测，当前没有应用在发声。播放任意音频后会自动出现。";
      }
    } catch (e) {
      actionError = `重新检测失败：${e}`;
    } finally {
      redetecting = false;
    }
  }

  async function onSelectOutput(e: Event) {
    const id = (e.currentTarget as HTMLSelectElement).value;
    if (!id || id === defOutId) return;
    busy = true;
    actionError = null;
    try {
      defOutId = await api.setDefaultOutput(id);
      await syncSystemState();
    } catch (err) {
      actionError = `切换默认设备失败：${err}`;
    } finally {
      busy = false;
    }
  }

  async function onSelectInput(e: Event) {
    const id = (e.currentTarget as HTMLSelectElement).value;
    if (!id || id === defInId) return;
    busy = true;
    actionError = null;
    try {
      defInId = await api.setDefaultInput(id);
      await syncSystemState();
    } catch (err) {
      actionError = `切换默认麦克风失败：${err}`;
    } finally {
      busy = false;
    }
  }

  let isDragging = false;
  let volTimer: ReturnType<typeof setTimeout> | null = null;

  function onVolumeInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value) / 100;
    outVolume = v;
    isDragging = true;
    if (volTimer) clearTimeout(volTimer);
    volTimer = setTimeout(() => void commitVolume(v), 80);
  }

  function onVolumeCommit() {
    isDragging = false;
    if (volTimer) clearTimeout(volTimer);
    void commitVolume(outVolume);
  }

  async function commitVolume(v: number) {
    if (!defOutId) return;
    try {
      outVolume = await api.setEndpointVolume(defOutId, v);
    } catch (err) {
      actionError = `设置音量失败：${err}`;
    }
  }

  async function toggleMute() {
    if (!defOutId) return;
    try {
      outMuted = await api.setEndpointMute(defOutId, !outMuted);
    } catch (err) {
      actionError = `静音失败：${err}`;
    }
  }

  async function toggleMicMute() {
    if (!defInId) return;
    try {
      inMuted = await api.setEndpointMute(defInId, !inMuted);
    } catch (err) {
      actionError = `闭麦失败：${err}`;
    }
  }

  async function toggleDenoise() {
    try {
      const cur = await api.getDspSettings();
      denoiseOn = (await api.setDenoise(!cur.denoise_enabled, cur.denoise_mix)).denoise_enabled;
    } catch (err) {
      actionError = `降噪开关失败：${err}`;
    }
  }

  // 主状态 1s 受控轮询 + 首屏挂载加载
  $effect(() => {
    void reload();
    void refreshEndpoints();
    api.probeSystemAudio().then((s) => (sysAudio = s)).catch(() => {});
    api.getDspSettings().then((d) => (denoiseOn = d.denoise_enabled)).catch(() => {});
    api.onboardingCompleted().then((done) => {
      showOnboarding = !done;
    });
    const stop = gatedInterval(reload, 1000);
    return stop;
  });

  // 20Hz 二进制电平采样（POLL_MS = 50 锁死契约，不可升至 60Hz）
  $effect(() => {
    const stop = gatedInterval(() => {
      api.pollMeter().then(ingestMeterFrame).catch(() => {});
    }, POLL_MS);
    return stop;
  });

  // 5s 轻量遥测状态自证
  $effect(() => {
    const stop = gatedInterval(async () => {
      try {
        const p = await api.getPerf();
        perf = `${(window as unknown as { __fps?: number }).__fps ?? 0} fps · ${p.telemetry.frames_sent}`;
      } catch {
        /* ignore */
      }
    }, 5000);
    return stop;
  });

  async function onOnboardingDone(ms: number) {
    manualOnboarding = false;
    showOnboarding = false;
    await reload();
    console.info(`[onboarding] 耗时 ${ms}ms`);
  }

  const volPct = $derived(Math.round(outVolume * 100));
</script>

<div class="flex h-full w-full overflow-hidden">
  <!-- 主浮窗固定 380px 栏 -->
  <div class="flex w-[380px] shrink-0 flex-col" data-testid="main-panel">
    {#if showOnboarding}
      <Onboarding
        onDone={onOnboardingDone}
        onCancel={() => {
          manualOnboarding = false;
          showOnboarding = false;
          void reload();
        }}
      />
    {:else}
      <!-- 顶部控制甲板：极简品牌身份行 + 系统输出/麦克风控制 -->
      <header class="popover-header px-3 pt-2 pb-1.5">
        <!-- 品牌识别行（Wayfinding + 三款品牌图标切换器） -->
        <div class="mb-1.5 flex items-center justify-between gap-2">
          <div class="flex min-w-0 items-center gap-2">
            <div class="relative flex items-center" bind:this={iconPickerWrapEl}>
              <button
                type="button"
                class="brand-trigger -ml-1 flex items-center gap-2 rounded-lg px-1 py-0.5"
                data-testid="brand-icon-trigger"
                aria-expanded={iconPickerOpen}
                aria-haspopup="menu"
                title="切换品牌图标风格（海洋蓝 / 黑曜石 / 陶瓷白）"
                onclick={() => {
                  iconPickerOpen = !iconPickerOpen;
                  if (iconPickerOpen) profileMenuOpen = false;
                }}
              >
                <BrandMark variant={brandIcon} size={20} />
                <span class="brand-name">Submixr</span>
              </button>

              {#if iconPickerOpen}
                <div
                  class="brand-icon-popover absolute left-0 top-full z-30 mt-1.5 w-[264px]"
                  data-testid="brand-icon-popover"
                  role="menu"
                  aria-label="选择品牌图标风格"
                >
                  <div class="mb-2 flex items-center justify-between gap-2 px-0.5">
                    <span
                      class="text-[length:var(--text-xs)] font-semibold"
                      style:color="var(--text-primary)"
                    >
                      品牌图标
                    </span>
                    <button
                      type="button"
                      class="brand-auto-chip"
                      class:brand-auto-chip-active={brandIconPref === "auto"}
                      data-testid="brand-icon-auto"
                      onclick={() => setBrandIconPreference("auto")}
                      title="跟随浅色/深色主题自动切换图标"
                    >
                      随主题
                    </button>
                  </div>
                  <div class="grid grid-cols-3 gap-1.5">
                    {#each BRAND_ICON_OPTIONS as opt (opt.id)}
                      {@const selected = brandIcon === opt.id}
                      <button
                        type="button"
                        class="brand-icon-card"
                        class:brand-icon-card-active={selected}
                        data-testid="brand-icon-opt-{opt.id}"
                        onclick={() => setBrandIconPreference(opt.id)}
                      >
                        <BrandIcon variant={opt.id} size={40} />
                        <span class="text-[length:var(--text-2xs)] font-medium">{opt.label}</span>
                      </button>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
            <span
              class="chip"
              class:chip-success={hubStatus === "active"}
              class:chip-danger={hubStatus === "muted"}
              class:chip-warning={hubStatus === "heal"}
              class:chip-neutral={hubStatus === "idle"}
            >
              <StatusBadgeIcon status={hubStatus} size={11} />
              <span>{hubStatusLabel}</span>
            </span>
          </div>

          <div class="flex items-center gap-1">
            <button
              type="button"
              class="btn btn-ghost btn-icon"
              data-testid="theme-toggle"
              onclick={() => toggleTheme()}
              title={theme === "dark" ? "切换为浅色主题" : "切换为深色主题"}
              aria-label="切换浅色或深色主题"
            >
              <UiIcon name={theme === "dark" ? "sun" : "moon"} size={14} />
            </button>
            <button
              type="button"
              class="btn btn-ghost btn-icon"
              data-testid="onboarding-trigger"
              onclick={() => {
                manualOnboarding = true;
                showOnboarding = true;
              }}
              title="重新进入快速配置引导"
              aria-label="重新进入引导"
            >
              <UiIcon name="help" size={14} />
            </button>
          </div>
        </div>

        <!-- 系统控制面不可用提示 -->
        {#if sysAudio && !sysAudio.available}
          <div class="mb-1.5 rounded-lg border px-2.5 py-1.5 notice-warn">
            <p class="text-[length:var(--text-2xs)] leading-snug notice-warn-text">
              默认设备切换不可用：{sysAudio.reason ?? "系统接口未响应"}；应用音量、分路增益与 EQ 不受影响。
            </p>
          </div>
        {/if}

        <!-- 操作错误信息（不静默吞掉） -->
        {#if actionError}
          <div class="mb-1.5 flex items-start gap-1.5 rounded-lg border px-2.5 py-1.5 notice-danger">
            <UiIcon name="warning" size={12} class="mt-0.5 shrink-0 notice-danger-text" />
            <p class="flex-1 text-[length:var(--text-2xs)] leading-snug notice-danger-text">
              {actionError}
            </p>
            <button
              type="button"
              class="btn btn-ghost btn-icon h-4 w-4 shrink-0"
              onclick={() => (actionError = null)}
              aria-label="关闭错误提示"
            >
              <UiIcon name="close" size={11} />
            </button>
          </div>
        {/if}

        <!-- 系统默认输出分组卡片 -->
        <div class="deck-group">
          <div class="flex items-center gap-1.5">
            <DeviceIcon
              kind={inferDeviceKind(currentOutLabel)}
              size={15}
              class="text-[var(--color-accent-hover)]"
            />
            <select
              class="selx"
              aria-label="系统默认输出设备"
              value={defOutId ?? ""}
              disabled={busy || (sysAudio !== null && !sysAudio.available)}
              onchange={onSelectOutput}
            >
              {#if !defOutId}
                <option value="">（无输出设备）</option>
              {/if}
              {#each outputs as o (o.endpoint_id)}
                <option value={o.endpoint_id}>{o.friendly_name}</option>
              {/each}
            </select>

            <button
              type="button"
              class="btn btn-ghost btn-icon shrink-0"
              class:mute-on={outMuted}
              onclick={toggleMute}
              disabled={!defOutId}
              title={outMuted ? "取消静音" : "全局静音"}
              aria-label={outMuted ? "取消静音" : "静音"}
            >
              <UiIcon name={outMuted ? "volume-off" : "volume-on"} size={14} />
            </button>
          </div>

          <div class="mt-1.5 flex items-center gap-2">
            <input
              type="range"
              class="rng min-w-0 flex-1"
              min="0"
              max="100"
              value={volPct}
              disabled={!defOutId || outMuted}
              oninput={onVolumeInput}
              onchange={onVolumeCommit}
              aria-label="系统主音量"
            />
            <span class="tnum w-8 shrink-0 text-right text-[length:var(--text-xs)] font-medium"
                  style:color="var(--text-secondary)">
              {volPct}%
            </span>
          </div>

          <div class="mt-1.5">
            <MeterBar source="output" height={3} tone="output" />
          </div>
        </div>

        <!-- 系统默认麦克风 + AI 降噪分组卡片 -->
        <div class="deck-group mt-1.5">
          <div class="flex items-center gap-1.5">
            <DeviceIcon
              kind={inferDeviceKind(currentInLabel)}
              size={15}
              class="text-[var(--color-success-text)]"
            />
            <select
              class="selx"
              aria-label="系统默认麦克风"
              value={defInId ?? ""}
              disabled={busy || (sysAudio !== null && !sysAudio.available)}
              onchange={onSelectInput}
            >
              {#if !defInId}
                <option value="">（无输入设备）</option>
              {/if}
              {#each inputs as i (i.endpoint_id)}
                <option value={i.endpoint_id}>{i.friendly_name}</option>
              {/each}
            </select>

            <button
              type="button"
              class="btn btn-ghost btn-icon shrink-0"
              class:mute-on={inMuted}
              onclick={toggleMicMute}
              disabled={!defInId}
              title={inMuted ? "取消闭麦" : "闭麦"}
              aria-label={inMuted ? "取消闭麦" : "闭麦"}
            >
              <UiIcon name={inMuted ? "mic-off" : "mic-on"} size={14} />
            </button>

            <div class="flex shrink-0 items-center gap-1.5 pl-0.5" title="AI 降噪（虚拟麦克风链路）">
              <span class="text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
                降噪
              </span>
              <button
                type="button"
                class="swx"
                role="switch"
                aria-checked={denoiseOn}
                aria-label="AI 降噪"
                onclick={toggleDenoise}
              ></button>
            </div>
          </div>

          <div class="mt-1.5">
            <MeterBar source="mic" height={3} tone="mic" />
          </div>
        </div>
      </header>

      <!-- 中部应用会话流（带柔隐边缘遮罩） -->
      <main class="scroll-fade-bottom min-h-0 flex-1 overflow-y-auto px-3 pt-2 pb-3">
        {#if loadError}
          <p class="rounded-lg border px-2.5 py-2 text-[length:var(--text-2xs)] notice-warn notice-warn-text">
            {loadError}
          </p>
        {:else if apps.length === 0}
          <div class="empty-state card" data-testid="empty-state">
            <div class="empty-state-glyph">
              <HarmonicGlyph size={32} />
            </div>
            <p class="empty-state-title">还没有应用在发声</p>
            <p class="empty-state-body">
              打开音乐播放器、游戏或网页视频，音频流会在数秒内自动出现在此处。
            </p>

            <div class="mt-2.5 flex w-full flex-col gap-1.5">
              {#if outputs.length >= 2}
                <button
                  type="button"
                  class="btn btn-primary w-full"
                  onclick={onToggleDrawer}
                  title="选择需要同时同步出声的多台设备"
                >
                  <UiIcon name="multi-split" size={14} />
                  <span>开启多设备同播</span>
                </button>
              {/if}
              <button
                type="button"
                class="btn btn-secondary w-full"
                onclick={redetectApps}
                disabled={redetecting}
              >
                <UiIcon name="refresh" size={13} />
                <span>{redetecting ? "检测中…" : "重新检测应用"}</span>
              </button>
            </div>
          </div>
        {:else}
          <div class="mb-1.5 flex items-center justify-between px-0.5">
            <span class="text-[length:var(--text-2xs)] font-semibold uppercase tracking-wider"
                  style:color="var(--text-tertiary)">
              活跃应用（<span class="tnum">{apps.length}</span>）
            </span>
            <button
              type="button"
              class="btn btn-ghost btn-sm py-0.5 px-1.5"
              onclick={redetectApps}
              disabled={redetecting}
              title="主动刷新活跃音频会话"
            >
              <UiIcon name="refresh" size={11} />
              <span>{redetecting ? "检测中" : "刷新"}</span>
            </button>
          </div>
          <div class="space-y-2">
            {#each apps as row (row.hash)}
              <AppCard
                {row}
                {outputs}
                defaultOutputId={defOutId}
                onChanged={reload}
                onOpenDrawer={onToggleDrawer}
              />
            {/each}
          </div>
        {/if}
      </main>

      <!-- 底部工具栏 -->
      <footer class="footer-bar relative flex items-center gap-1.5 px-3 py-1.5"
              bind:this={profileMenuWrapEl}>
        <button
          type="button"
          class="btn btn-secondary btn-sm max-w-[138px]"
          class:is-on={profileMenuOpen}
          data-testid="profile-trigger"
          onclick={toggleProfileMenu}
          title="快速切换或保存音频配方"
          aria-expanded={profileMenuOpen}
        >
          <UiIcon name="layers" size={12} />
          <span class="truncate">配方{activeProfile ? ` · ${activeProfile}` : ""}</span>
        </button>

        <span class="tnum min-w-0 flex-1 truncate text-center text-[length:var(--text-2xs)]"
              style:color="var(--text-quaternary)">
          {perf}
        </span>

        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          data-testid="drawer-toggle"
          onclick={onToggleDrawer}
          title={drawerOpen ? "收起路由与 DSP 抽屉" : "展开路由与 DSP 抽屉"}
          aria-expanded={drawerOpen}
        >
          <span>{drawerOpen ? "收起" : "路由与 DSP"}</span>
          <UiIcon name={drawerOpen ? "chevron-left" : "chevron-right"} size={12} />
        </button>

        <!-- 单层高不透明配方菜单（已清除第二层 backdrop-filter，锚定左下角弹出） -->
        {#if profileMenuOpen}
          <div class="profile-menu absolute bottom-full left-3 z-20 mb-1.5 w-[316px]"
               data-testid="profile-menu">
            <div class="mb-1.5 flex shrink-0 items-center justify-between px-1">
              <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
                场景配方
              </span>
              <button
                type="button"
                class="btn btn-ghost btn-icon h-5 w-5"
                onclick={() => (profileMenuOpen = false)}
                aria-label="关闭配方菜单"
              >
                <UiIcon name="close" size={11} />
              </button>
            </div>

            {#if profileBusy}
              <p class="px-1 py-2 text-center text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
                正在应用配置…
              </p>
            {:else if profiles.length === 0}
              <p class="px-1 py-2 text-center text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">
                没有可用配方
              </p>
            {:else}
              <div class="min-h-0 flex-1 space-y-0.5 overflow-y-auto pr-0.5">
                {#each profiles as p (p.name)}
                  <div class="profile-item group flex items-center gap-1.5 rounded-lg px-2 py-1.5"
                       class:profile-item-active={activeProfile === p.name}>
                    <button
                      type="button"
                      class="min-w-0 flex-1 text-left"
                      data-testid="profile-item"
                      onclick={() => applyProfile(p.name)}
                      title={p.description}
                    >
                      <div class="flex items-center gap-1.5">
                        <span
                          class="truncate text-[length:var(--text-xs)] font-medium"
                          style:color={activeProfile === p.name ? "var(--color-accent-hover)" : "var(--text-primary)"}
                        >
                          {p.name}
                        </span>
                        {#if activeProfile === p.name}
                          <UiIcon name="check" size={12} class="shrink-0 text-[var(--color-accent-hover)]" />
                        {/if}
                      </div>
                      <span class="block truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                        {p.description}
                      </span>
                    </button>

                    <!-- 自定义配方双步内联确认删除（内建配方禁止删除） -->
                    {#if !p.is_builtin}
                      {#if pendingDeleteName === p.name}
                        <div class="flex shrink-0 items-center gap-1">
                          <button
                            type="button"
                            class="btn btn-danger btn-sm py-0.5 px-1.5"
                            onclick={() => confirmRemoveProfile(p.name)}
                          >
                            确认
                          </button>
                          <button
                            type="button"
                            class="btn btn-ghost btn-sm py-0.5 px-1.5"
                            onclick={() => (pendingDeleteName = null)}
                          >
                            取消
                          </button>
                        </div>
                      {:else}
                        <button
                          type="button"
                          class="btn btn-ghost btn-icon h-6 w-6 shrink-0 opacity-65 hover:opacity-100"
                          onclick={() => (pendingDeleteName = p.name)}
                          title="删除此自定义配方"
                          aria-label="删除配方 {p.name}"
                        >
                          <UiIcon name="trash" size={12} />
                        </button>
                      {/if}
                    {/if}
                  </div>
                {/each}
              </div>
            {/if}

            <!-- 原地内联保存配方表单（替代原生 prompt） -->
            <div class="mt-1.5 shrink-0 border-t pt-1.5" style:border-color="var(--border-subtle)">
              {#if !savingFormOpen}
                <button
                  type="button"
                  class="btn btn-ghost btn-sm w-full justify-start"
                  onclick={openSaveProfileForm}
                  data-testid="profile-save-trigger"
                >
                  <UiIcon name="plus" size={12} />
                  <span>保存当前状态为新配方…</span>
                </button>
              {:else}
                <div class="flex items-center gap-1.5 px-0.5">
                  <input
                    bind:this={saveInputEl}
                    bind:value={savingDraftName}
                    type="text"
                    class="inpx min-w-0 flex-1 py-1"
                    placeholder="输入配方名称"
                    onkeydown={(e) => {
                      if (e.key === "Enter") void submitSaveProfile();
                      else if (e.key === "Escape") {
                        savingFormOpen = false;
                        savingDraftName = "";
                      }
                    }}
                  />
                  <button
                    type="button"
                    class="btn btn-primary btn-sm shrink-0"
                    disabled={!savingDraftName.trim() || profileBusy}
                    onclick={submitSaveProfile}
                  >
                    保存
                  </button>
                  <button
                    type="button"
                    class="btn btn-ghost btn-sm shrink-0"
                    onclick={() => {
                      savingFormOpen = false;
                      savingDraftName = "";
                    }}
                  >
                    取消
                  </button>
                </div>
              {/if}
            </div>

            <!-- 应用结果：逐项读回多行文本完整展示 -->
            {#if profileResult}
              <pre
                class="tnum mt-1.5 max-h-[78px] shrink-0 overflow-y-auto whitespace-pre-wrap rounded-lg p-2 text-[length:var(--text-2xs)] leading-snug"
                style:background="var(--surface-inset)"
                style:color="var(--text-secondary)"
              >{profileResult}</pre>
            {/if}
          </div>
        {/if}
      </footer>
    {/if}
  </div>
</div>

<style>
  .popover-header {
    border-bottom: 1px solid var(--border-subtle);
  }

  .brand-name {
    font-size: var(--text-base);
    font-weight: 660;
    letter-spacing: var(--tracking-tight);
    color: var(--text-primary);
  }

  .brand-trigger {
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-apple);
  }
  .brand-trigger:hover {
    background: var(--surface-card-hover);
  }

  /* 单层高不透明品牌图标浮层（严禁添加 backdrop-filter，保证单层玻璃断言通过） */
  @keyframes iconPopIn {
    from {
      opacity: 0;
      transform: translateY(-4px) scale(0.97);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .brand-icon-popover {
    padding: 9px;
    border: 1px solid var(--border-default);
    border-top-color: var(--border-highlight);
    border-radius: var(--radius-card);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
    transform-origin: top left;
    animation: iconPopIn var(--dur-normal) var(--ease-apple) both;
  }

  .brand-auto-chip {
    padding: 2px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--surface-card);
    color: var(--text-tertiary);
    font-size: var(--text-2xs);
    font-weight: 550;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple);
  }
  .brand-auto-chip:hover {
    background: var(--surface-card-hover);
    color: var(--text-primary);
  }
  .brand-auto-chip-active {
    border-color: var(--color-accent);
    background: var(--color-accent-softer);
    color: var(--color-accent-hover);
  }

  .brand-icon-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
    padding: 7px 4px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-card);
    color: var(--text-secondary);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple);
  }
  .brand-icon-card:hover {
    background: var(--surface-card-hover);
    color: var(--text-primary);
  }
  .brand-icon-card-active {
    border-color: var(--color-accent);
    background: var(--color-accent-softer);
    color: var(--text-primary);
  }

  .deck-group {
    padding: 5.5px 8px;
    border: 1px solid var(--border-subtle);
    border-top-color: var(--border-highlight);
    border-radius: var(--radius-card);
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
  }

  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 16px 14px 13px;
    text-align: center;
  }

  .empty-state-glyph {
    color: var(--color-accent-hover);
    margin-bottom: 7px;
  }

  .empty-state-title {
    font-size: var(--text-md);
    font-weight: 620;
    letter-spacing: var(--tracking-tight);
    color: var(--text-primary);
  }

  .empty-state-body {
    margin-top: 5px;
    font-size: var(--text-xs);
    line-height: var(--leading-normal);
    color: var(--text-tertiary);
    max-width: 30ch;
  }

  .footer-bar {
    border-top: 1px solid var(--border-subtle);
  }

  /* 单层高不透明浮起菜单（遵循 Apple §12：不叠加第二层 backdrop-filter，锚定左下角入场） */
  @keyframes menuPopIn {
    from {
      opacity: 0;
      transform: translateY(6px) scale(0.97);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .profile-menu {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 52px);
    padding: 8px;
    border: 1px solid var(--border-default);
    border-top-color: var(--border-highlight);
    border-radius: var(--radius-card);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
    transform-origin: bottom left;
    animation: menuPopIn var(--dur-normal) var(--ease-apple) both;
  }

  .profile-item {
    transition: background-color var(--dur-fast) var(--ease-apple);
  }
  .profile-item:hover {
    background: var(--surface-inset);
  }
  .profile-item-active {
    background: var(--color-accent-softer);
  }

  .mute-on {
    color: var(--color-danger-text);
    background: var(--color-danger-soft);
  }
  .mute-on:hover:not(:disabled) {
    color: var(--color-danger-text);
    background: var(--color-danger-soft);
  }
</style>
