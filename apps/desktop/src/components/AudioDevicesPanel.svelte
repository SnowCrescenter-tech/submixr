<script lang="ts">
  /**
   * 实验性「音频设备管理」页面：对齐多媒体控制网格卡片体系 + 原地双向丝滑手风琴展开。
   *
   * 交互与视觉规范：
   * - 副导航栏采用自适应弹性布局，全员严格 32px 等高、小分辨率保持清晰间距；
   * - 分段切换动态简写：「播放设备 (N) / 录音」与「播放 / 录音设备 (N)」；
   * - 音频设备与其他无线外设统一采用 16px 圆角卡片（与多媒体控制网格一致），
   *   点击卡片在原列宽内平滑向下展开/收起控制区，不跨列变形、不撞飞相邻卡片；
   * - 展开后呈现实时电平滑块、角色切换、1.5s 柔和测试音、一键启停与单设备独立电量更新时间。
   */
  import { onDestroy, onMount } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    AudioDefaultRole,
    AudioDeviceFlow,
    ManagedAudioDevice,
    WirelessBatteryInfo,
  } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { onVisibilityChange, visible } from "../lib/ticker";
  import { splitDeviceName } from "../lib/utils/format";
  import AlertBanner from "./common/AlertBanner.svelte";
  import type { BannerKind } from "./common/AlertBanner.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import VolumeMeterRow from "./common/VolumeMeterRow.svelte";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import UiIcon from "./icons/UiIcon.svelte";
  import type { UiIconName } from "./icons/UiIcon.svelte";

  interface Props {
    onDevicesChanged?: () => void;
  }

  let { onDevicesChanged }: Props = $props();

  let flow = $state<AudioDeviceFlow>("render");
  let includeInactive = $state(false);
  let searchQuery = $state("");
  let loading = $state(false);
  let busyEndpointId = $state<string | null>(null);
  let testingEndpointId = $state<string | null>(null);
  let focusedEndpointId = $state<string | null>(null);

  let pinnedEndpointId = $state<string | null>(null);
  let draggingEndpointId = $state<string | null>(null);

  let otherSectionOpen = $state(false);
  let pinnedOtherKey = $state<string | null>(null);

  let devices = $state<ManagedAudioDevice[]>([]);
  let otherBatteries = $state<WirelessBatteryInfo[]>([]);
  let batteryUpdatedAtMs = $state(0);
  let policyConfigAvailable = $state(true);
  let banner = $state<{ kind: BannerKind; text: string } | null>(null);

  let loadSeq = 0;
  let volTimer: ReturnType<typeof setTimeout> | null = null;
  let testToneTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingVol: { endpointId: string; volume: number } | null = null;

  const filteredDevices = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return devices;
    return devices.filter(
      (d) =>
        d.friendly_name.toLowerCase().includes(q) ||
        d.device_desc.toLowerCase().includes(q) ||
        (d.battery?.name.toLowerCase().includes(q) ?? false),
    );
  });

  const activeCount = $derived(devices.filter((d) => d.state === "active").length);

  function isCardExpanded(endpointId: string): boolean {
    return pinnedEndpointId === endpointId || draggingEndpointId === endpointId;
  }

  function isOtherExpanded(key: string): boolean {
    return pinnedOtherKey === key;
  }

  function handleCardTogglePin(dev: ManagedAudioDevice, e: MouseEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("[data-stop-toggle]")) return;
    const closing = pinnedEndpointId === dev.endpoint_id;
    pinnedEndpointId = closing ? null : dev.endpoint_id;
    if (!closing) {
      focusDeviceMeter(dev);
    }
  }

  function handleCardKeyDown(dev: ManagedAudioDevice, e: KeyboardEvent) {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      const closing = pinnedEndpointId === dev.endpoint_id;
      pinnedEndpointId = closing ? null : dev.endpoint_id;
      if (!closing) focusDeviceMeter(dev);
    }
  }

  function handleOtherTogglePin(key: string) {
    const closing = pinnedOtherKey === key;
    pinnedOtherKey = closing ? null : key;
  }

  function notify(kind: BannerKind, text: string) {
    banner = { kind, text };
  }

  function clearNotice() {
    banner = null;
  }

  function syncFocusForList(list: ManagedAudioDevice[], targetFlow: AudioDeviceFlow) {
    const activeList = list.filter((d) => d.state === "active");
    const keep = activeList.find((d) => d.endpoint_id === focusedEndpointId);
    const next =
      keep ??
      activeList.find((d) => d.is_default) ??
      activeList.find((d) => d.is_default_comm) ??
      activeList[0] ??
      null;
    focusedEndpointId = next?.endpoint_id ?? null;
    if (next) {
      void api
        .setMeterFocus(
          targetFlow === "render" ? next.endpoint_id : null,
          targetFlow === "capture" ? next.endpoint_id : null,
        )
        .catch(() => {});
    } else {
      void api.setMeterFocus(null, null).catch(() => {});
    }
  }

  function focusDeviceMeter(dev: ManagedAudioDevice) {
    if (dev.state !== "active" || focusedEndpointId === dev.endpoint_id) return;
    focusedEndpointId = dev.endpoint_id;
    void api
      .setMeterFocus(
        flow === "render" ? dev.endpoint_id : null,
        flow === "capture" ? dev.endpoint_id : null,
      )
      .catch(() => {});
  }

  async function loadDevices(refreshBattery = false) {
    const seq = ++loadSeq;
    const reqFlow = flow;
    const reqInactive = includeInactive;
    loading = true;
    try {
      const resp = await api.listManagedAudioDevices(reqFlow, reqInactive, refreshBattery);
      if (seq !== loadSeq) return;
      devices = resp.devices;
      otherBatteries = resp.other_batteries;
      batteryUpdatedAtMs = resp.battery_updated_at_ms;
      policyConfigAvailable = resp.policy_config_available;
      if (pinnedEndpointId && !resp.devices.some((d) => d.endpoint_id === pinnedEndpointId)) {
        pinnedEndpointId = null;
      }
      if (pinnedOtherKey && !resp.other_batteries.some((b) => b.key === pinnedOtherKey)) {
        pinnedOtherKey = null;
      }
      syncFocusForList(resp.devices, reqFlow);
    } catch (e) {
      if (seq === loadSeq) {
        notify("danger", `加载音频设备失败：${String(e)}`);
      }
    } finally {
      if (seq === loadSeq) {
        loading = false;
      }
    }
  }

  function switchFlow(nextFlow: AudioDeviceFlow) {
    if (flow === nextFlow) return;
    flow = nextFlow;
    focusedEndpointId = null;
    pinnedEndpointId = null;
    clearNotice();
    void loadDevices(false);
  }

  function toggleIncludeInactive() {
    includeInactive = !includeInactive;
    void loadDevices(false);
  }

  function scheduleVolumeWrite(endpointId: string, volume: number) {
    pendingVol = { endpointId, volume };
    if (volTimer) return;
    volTimer = setTimeout(() => {
      volTimer = null;
      const item = pendingVol;
      pendingVol = null;
      if (!item) return;
      void api.setEndpointVolume(item.endpointId, item.volume).catch(() => {});
    }, 32);
  }

  function handleVolumeInput(dev: ManagedAudioDevice, nextVal: number) {
    draggingEndpointId = dev.endpoint_id;
    focusDeviceMeter(dev);
    const clamped = Math.max(0, Math.min(1, nextVal));
    devices = devices.map((d) =>
      d.endpoint_id === dev.endpoint_id ? { ...d, volume: clamped } : d,
    );
    scheduleVolumeWrite(dev.endpoint_id, clamped);
  }

  async function handleVolumeCommit(dev: ManagedAudioDevice, nextVal: number) {
    if (draggingEndpointId === dev.endpoint_id) {
      draggingEndpointId = null;
    }
    if (volTimer) {
      clearTimeout(volTimer);
      volTimer = null;
    }
    pendingVol = null;
    const clamped = Math.max(0, Math.min(1, nextVal));
    try {
      const actual = await api.setEndpointVolume(dev.endpoint_id, clamped);
      devices = devices.map((d) =>
        d.endpoint_id === dev.endpoint_id ? { ...d, volume: actual } : d,
      );
    } catch (e) {
      notify("danger", String(e));
    }
  }

  async function handleToggleMute(dev: ManagedAudioDevice, e: MouseEvent) {
    e.stopPropagation();
    focusDeviceMeter(dev);
    const targetMute = !dev.muted;
    devices = devices.map((d) =>
      d.endpoint_id === dev.endpoint_id ? { ...d, muted: targetMute } : d,
    );
    try {
      const actual = await api.setEndpointMute(dev.endpoint_id, targetMute);
      devices = devices.map((d) =>
        d.endpoint_id === dev.endpoint_id ? { ...d, muted: actual } : d,
      );
    } catch (err) {
      devices = devices.map((d) =>
        d.endpoint_id === dev.endpoint_id ? { ...d, muted: dev.muted } : d,
      );
      notify("danger", String(err));
    }
  }

  async function handleSetRole(dev: ManagedAudioDevice, role: AudioDefaultRole) {
    if (busyEndpointId || dev.state !== "active") return;
    busyEndpointId = dev.endpoint_id;
    clearNotice();
    try {
      await api.setDeviceDefaultRole(dev.endpoint_id, flow, role);
      const roleLabel =
        role === "communications"
          ? "默认通信设备"
          : role === "default"
            ? "默认设备"
            : "默认与通信设备";
      notify("ok", `已将「${dev.friendly_name}」设为${roleLabel}`);
      await loadDevices(false);
      onDevicesChanged?.();
    } catch (e) {
      notify("danger", String(e));
    } finally {
      busyEndpointId = null;
    }
  }

  async function handleToggleEnabled(dev: ManagedAudioDevice, enabled: boolean) {
    if (busyEndpointId) return;
    busyEndpointId = dev.endpoint_id;
    clearNotice();
    try {
      await api.setAudioDeviceEnabled(dev.endpoint_id, enabled);
      notify(
        "ok",
        enabled ? `已启用设备「${dev.friendly_name}」` : `已禁用设备「${dev.friendly_name}」`,
      );
      await loadDevices(false);
      onDevicesChanged?.();
    } catch (e) {
      notify("danger", String(e));
    } finally {
      busyEndpointId = null;
    }
  }

  async function handleTestTone(dev: ManagedAudioDevice) {
    if (dev.state !== "active" || flow !== "render") return;
    focusDeviceMeter(dev);
    if (testToneTimer) {
      clearTimeout(testToneTimer);
      testToneTimer = null;
    }
    testingEndpointId = dev.endpoint_id;
    clearNotice();
    try {
      await api.playVolumePreviewTone(dev.endpoint_id);
      testToneTimer = setTimeout(() => {
        if (testingEndpointId === dev.endpoint_id) {
          testingEndpointId = null;
        }
        testToneTimer = null;
      }, 1520);
    } catch (e) {
      testingEndpointId = null;
      notify("danger", `播放测试音失败：${String(e)}`);
    }
  }

  function handleOpenWindowsSoundPanel() {
    void api.openWindowsSoundPanel(flow).catch((e) => {
      notify("danger", String(e));
    });
  }

  function formatEpochTime(epochMs?: number): string {
    const ts = epochMs && epochMs > 0 ? epochMs : batteryUpdatedAtMs;
    if (!ts) return "";
    const dt = new Date(ts);
    const hh = String(dt.getHours()).padStart(2, "0");
    const mm = String(dt.getMinutes()).padStart(2, "0");
    const ss = String(dt.getSeconds()).padStart(2, "0");
    return `${hh}:${mm}:${ss}`;
  }

  function translatePartName(raw: string): string {
    const low = raw.trim().toLowerCase();
    if (low === "left" || low === "l") return "左";
    if (low === "right" || low === "r") return "右";
    if (low === "case" || low === "charging case") return "盒";
    return raw.trim();
  }

  function formatBatteryText(bat: WirelessBatteryInfo): string {
    if (bat.asleep) return "休眠";
    if (bat.batteries.length > 0) {
      const parts = bat.batteries
        .filter((c) => c.percent >= 0)
        .map((c) => `${translatePartName(c.name)} ${c.percent}%`);
      if (parts.length > 0) return parts.join(" · ");
    }
    if (bat.percent >= 0) return `${bat.percent}%`;
    if (bat.level_text) return bat.level_text;
    if (bat.detail) return bat.detail;
    return "在线";
  }

  function effectiveBatteryPercent(bat: WirelessBatteryInfo): number | null {
    if (bat.percent >= 0) return Math.max(0, Math.min(100, bat.percent));
    const valid = bat.batteries.filter((c) => c.percent >= 0).map((c) => c.percent);
    if (valid.length > 0) {
      return Math.max(0, Math.min(100, Math.min(...valid)));
    }
    return null;
  }

  function batteryToneColor(bat: WirelessBatteryInfo): string {
    if (bat.asleep) return "var(--text-tertiary)";
    if (bat.charging || bat.full) return "var(--color-success-text)";
    const pct = effectiveBatteryPercent(bat);
    if (pct === null) return "var(--text-secondary)";
    if (pct <= 15) return "var(--color-danger-text)";
    if (pct <= 30) return "var(--color-warning-text)";
    return "var(--color-success-text)";
  }

  function peripheralIconName(kind: string): UiIconName {
    if (kind === "mouse") return "mouse";
    if (kind === "keyboard") return "keyboard";
    if (kind === "gamepad") return "gamepad";
    if (kind === "headset") return "headphones";
    if (kind === "speaker") return "speaker-wave";
    if (kind === "microphone") return "mic-on";
    return "radio";
  }

  function peripheralKindLabel(kind: string): string {
    if (kind === "mouse") return "无线鼠标";
    if (kind === "keyboard") return "无线键盘";
    if (kind === "gamepad") return "无线手柄";
    if (kind === "headset") return "无线耳机";
    if (kind === "speaker") return "无线音箱";
    if (kind === "microphone") return "无线麦克风";
    if (kind === "phone") return "移动设备";
    return "无线外设";
  }

  function stateLabel(state: ManagedAudioDevice["state"]): string {
    if (state === "disabled") return "已禁用";
    if (state === "unplugged") return "未插入";
    return "活跃";
  }

  onMount(() => {
    let dirty = false;
    if (visible() || BROWSER_MOCK) {
      void loadDevices(false);
    } else {
      dirty = true;
    }
    const offEvents = subscribeTauriEvents([
      [
        "routes-updated",
        () => {
          if (!visible() && !BROWSER_MOCK) {
            dirty = true;
            return;
          }
          void loadDevices(false);
        },
      ],
    ]);
    const offVis = onVisibilityChange((v) => {
      if (v && dirty) {
        dirty = false;
        void loadDevices(false);
      }
    });
    return () => {
      offVis();
      offEvents();
    };
  });

  onDestroy(() => {
    if (volTimer) {
      clearTimeout(volTimer);
      volTimer = null;
    }
    if (testToneTimer) {
      clearTimeout(testToneTimer);
      testToneTimer = null;
    }
    void api.setMeterFocus(null, null).catch(() => {});
  });
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="audio-devices-panel">
  <!-- 顶部弹性等高副导航栏：对称短文案防跳变、全员严格 32px 等高 -->
  <div class="devices-toolbar shrink-0" data-testid="devices-toolbar">
    <div
      class="seg-ctrl seg-ctrl-sub shrink-0"
      role="tablist"
      aria-label="音频设备方向"
      data-testid="devices-flow-tabs"
    >
      <button
        type="button"
        role="tab"
        aria-selected={flow === "render"}
        class="seg-btn"
        class:seg-btn-active={flow === "render"}
        data-testid="devices-tab-render"
        onclick={() => switchFlow("render")}
      >
        <UiIcon name="volume-on" size={13} />
        <span>播放</span>
        {#if flow === "render"}
          <span class="tnum text-[length:var(--text-2xs)] font-semibold">{activeCount}</span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={flow === "capture"}
        class="seg-btn"
        class:seg-btn-active={flow === "capture"}
        data-testid="devices-tab-capture"
        onclick={() => switchFlow("capture")}
      >
        <UiIcon name="mic-on" size={13} />
        <span>录音</span>
        {#if flow === "capture"}
          <span class="tnum text-[length:var(--text-2xs)] font-semibold">{activeCount}</span>
        {/if}
      </button>
    </div>

    <div class="search-field devices-search-slot">
      <span class="search-field-icon" aria-hidden="true">
        <UiIcon name="search" size={13} />
      </span>
      <input
        type="text"
        class="inpx inpx-search"
        placeholder="搜索设备..."
        aria-label="搜索音频设备"
        bind:value={searchQuery}
        data-testid="devices-search-input"
      />
      {#if searchQuery}
        <button
          type="button"
          class="search-field-clear"
          aria-label="清空搜索"
          onclick={() => (searchQuery = "")}
        >
          <UiIcon name="close" size={11} />
        </button>
      {/if}
    </div>

    <div class="devices-toolbar-actions">
      <button
        type="button"
        class="btn {includeInactive ? 'btn-primary' : 'btn-secondary'}"
        data-testid="btn-toggle-inactive-devices"
        title="显示或隐藏已禁用与未插入设备"
        onclick={toggleIncludeInactive}
      >
        <UiIcon name="eye-off" size={13} />
        <span>已禁用/未插入</span>
      </button>

      <div class="flex shrink-0 items-center gap-2">
        <button
          type="button"
          class="btn btn-secondary btn-icon-md shrink-0"
          disabled={loading}
          data-testid="btn-refresh-devices"
          title="刷新设备状态与无线电量（10 秒冷却）"
          aria-label="刷新设备列表"
          onclick={() => void loadDevices(true)}
        >
          <UiIcon name="refresh" size={13} class={loading ? "animate-spin" : ""} />
        </button>

        <button
          type="button"
          class="btn btn-secondary shrink-0"
          data-testid="btn-open-win-sound"
          title="打开 Windows 经典声音控制面板"
          onclick={handleOpenWindowsSoundPanel}
        >
          <UiIcon name="external-link" size={13} />
          <span>声音面板</span>
        </button>
      </div>
    </div>
  </div>

  {#if banner}
    <div class="shrink-0">
      <AlertBanner kind={banner.kind} text={banner.text} onDismiss={clearNotice} />
    </div>
  {/if}

  {#if !policyConfigAvailable}
    <div
      class="shrink-0 rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-warn notice-warn-text"
    >
      当前系统不支持 IPolicyConfig 接口，切换默认设备与一键禁用暂不可用，音量调节与电量查看不受影响。
    </div>
  {/if}

  <!-- 网格式胶囊滚动区（顶部高斯模糊 + 底部渐隐提示） -->
  <ScrollFadeArea class="min-h-0 flex-1" contentClass="flex flex-col gap-3 pr-1 pb-3">
    {#if loading && devices.length === 0}
      <div
        class="card card-pad flex items-center justify-center py-10 text-[length:var(--text-xs)]"
        style:color="var(--text-tertiary)"
      >
        正在读取系统音频设备...
      </div>
    {:else if filteredDevices.length === 0}
      <div
        class="card card-pad flex flex-col items-center justify-center gap-1.5 py-10 text-center"
        data-testid="devices-empty-state"
      >
        <div class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-secondary)">
          {searchQuery.trim()
            ? "未找到匹配的音频设备"
            : flow === "render"
              ? "当前没有可显示的播放设备"
              : "当前没有可显示的录音设备"}
        </div>
        <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {includeInactive
            ? "请检查音频硬件连接或点击右上角刷新重试"
            : "可开启上方「已禁用/未插入」查看被禁用的设备"}
        </div>
      </div>
    {:else}
      <!-- 网格设备卡片容器：对齐多媒体控制网格体系，原地纵向平滑展开，不跨列畸变 -->
      <div class="devices-card-grid" data-testid="devices-grid">
        {#each filteredDevices as dev (dev.endpoint_id)}
          {@const isActive = dev.state === "active"}
          {@const isExpanded = isCardExpanded(dev.endpoint_id)}
          {@const isFocused = isActive && isExpanded && focusedEndpointId === dev.endpoint_id}
          {@const isBusy = busyEndpointId === dev.endpoint_id}
          {@const batPct = dev.battery ? effectiveBatteryPercent(dev.battery) : null}
          {@const batColor = dev.battery ? batteryToneColor(dev.battery) : "var(--text-secondary)"}
          {@const devBatTime = dev.battery ? formatEpochTime(dev.battery.updated_at_epoch_ms) : ""}
          {@const volPct = Math.round(Math.max(0, Math.min(1, dev.volume)) * 100)}
          {@const nameParts = splitDeviceName(dev.friendly_name)}

          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div
            class="device-tile"
            class:device-tile-expanded={isExpanded}
            class:device-tile-default={isActive && dev.is_default}
            class:device-tile-comm={isActive && !dev.is_default && dev.is_default_comm}
            class:device-tile-inactive={!isActive}
            role="button"
            tabindex="0"
            aria-expanded={isExpanded}
            data-testid="managed-device-card"
            data-endpoint-id={dev.endpoint_id}
            onclick={(e) => handleCardTogglePin(dev, e)}
            onkeydown={(e) => handleCardKeyDown(dev, e)}
          >
            <!-- 顶层两行清晰摘要区：第一行独占名称与音量，第二行承载规格、角色与无线电量 -->
            <div class="flex flex-col gap-1.5">
              <div class="device-tile-head">
                <div class="flex min-w-0 flex-1 items-center gap-2.5">
                  <div
                    class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg"
                    style:background={dev.is_default
                      ? "var(--color-accent-soft)"
                      : "var(--surface-inset)"}
                    style:color={dev.is_default ? "var(--color-accent-text)" : "var(--text-secondary)"}
                  >
                    <DeviceIcon kind={inferDeviceKind(dev.friendly_name, dev.flow)} size={16} />
                  </div>

                  <div class="min-w-0 flex-1">
                    <div
                      class="truncate text-[length:var(--text-sm)] font-semibold leading-snug"
                      style:color={isActive ? "var(--text-primary)" : "var(--text-secondary)"}
                      title={dev.friendly_name}
                    >
                      {nameParts.primary}
                    </div>
                    {#if nameParts.detail}
                      <div
                        class="truncate text-[length:var(--text-2xs)] leading-tight"
                        style:color="var(--text-tertiary)"
                        title={dev.friendly_name}
                      >
                        {nameParts.detail}
                      </div>
                    {/if}
                  </div>
                </div>

                <div class="flex shrink-0 items-center gap-1.5">
                  {#if isActive && !isExpanded}
                    <span
                      class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold"
                      style:color={dev.muted ? "var(--color-danger-text)" : "var(--text-secondary)"}
                    >
                      {dev.muted ? "静音" : `${volPct}%`}
                    </span>
                  {/if}

                  <span
                    class="device-tile-chevron inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-md"
                    class:is-rotated={isExpanded}
                    style:color={isExpanded ? "var(--color-accent-text)" : "var(--text-tertiary)"}
                    aria-hidden="true"
                  >
                    <UiIcon name="chevron-down" size={13} />
                  </span>
                </div>
              </div>

              <!-- 次行：固定最小高度 24px，确保并排卡片底部进度条严格水平齐平 -->
              <div class="flex min-h-[24px] flex-wrap items-center justify-between gap-1.5 pl-[42px]">
                <div class="flex min-w-0 flex-wrap items-center gap-1.5 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {#if isActive && dev.is_default}
                    <span class="chip chip-accent shrink-0" data-testid="badge-default-role">
                      默认
                    </span>
                  {/if}
                  {#if isActive && dev.is_default_comm}
                    <span class="chip chip-success shrink-0" data-testid="badge-comm-role">
                      通信
                    </span>
                  {/if}
                  {#if !isActive}
                    <span class="chip chip-neutral shrink-0">{stateLabel(dev.state)}</span>
                  {/if}
                  {#if isActive && dev.format}
                    <span class="tnum truncate">{dev.format}</span>
                  {:else if dev.device_desc && dev.device_desc !== dev.friendly_name}
                    <span class="truncate">{dev.device_desc}</span>
                  {/if}
                  {#if isFocused}
                    <span
                      class="inline-flex shrink-0 items-center gap-1"
                      style:color="var(--color-accent-text)"
                    >
                      <span
                        class="h-1.5 w-1.5 rounded-full"
                        style:background="var(--color-accent)"
                      ></span>
                      <span>实时电平</span>
                    </span>
                  {/if}
                </div>

                {#if dev.battery}
                  <div
                    class="battery-pill tnum inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[length:var(--text-2xs)] font-semibold"
                    style:background="var(--surface-inset)"
                    style:color={batColor}
                    title="{dev.battery.name}（{dev.battery.via || '无线'}）"
                    data-testid="device-battery-pill"
                  >
                    <svg
                      viewBox="0 0 24 14"
                      width="14"
                      height="9"
                      fill="none"
                      aria-hidden="true"
                      class="shrink-0"
                    >
                      <rect
                        x="1"
                        y="1.5"
                        width="18.5"
                        height="11"
                        rx="2.6"
                        stroke="currentColor"
                        stroke-width="1.6"
                      />
                      <rect x="20.8" y="4.8" width="2.2" height="4.4" rx="1" fill="currentColor" />
                      {#if batPct !== null}
                        <rect
                          x="3.1"
                          y="3.6"
                          width={Math.max(1.5, (14.3 * batPct) / 100)}
                          height="6.8"
                          rx="1.2"
                          fill="currentColor"
                        />
                      {/if}
                    </svg>
                    {#if dev.battery.charging}
                      <UiIcon name="zap" size={10} />
                    {/if}
                    <span>{formatBatteryText(dev.battery)}</span>
                  </div>
                {/if}
              </div>
            </div>

            <!-- 收起态极细音量进度指示条（让网格卡片自带直观信息密度，展开时平滑隐去） -->
            {#if isActive}
              <div class="device-mini-bar-wrap" class:is-hidden={isExpanded} aria-hidden="true">
                <div class="device-mini-bar-track">
                  <div
                    class="device-mini-bar-fill"
                    class:is-mic={flow === "capture"}
                    class:is-muted={dev.muted}
                    style:width={`${dev.muted ? 0 : volPct}%`}
                  ></div>
                </div>
              </div>
            {/if}

            <!-- 原地双向手风琴展开控制区（零拉伸变形、可随时中断反转） -->
            <div
              class="device-collapse"
              class:is-open={isExpanded}
              aria-hidden={!isExpanded}
              inert={!isExpanded}
              data-stop-toggle
            >
              <div class="device-collapse-inner">
                <div class="device-collapse-body">
                  {#if dev.battery}
                    <div
                      class="mb-2 flex flex-wrap items-center justify-between gap-2 text-[length:var(--text-2xs)]"
                      style:color="var(--text-tertiary)"
                    >
                      <span class="truncate">
                        无线通道：{dev.battery.via || "Bluetooth / 无线"}
                        {#if dev.battery.charging}
                          · 充电中
                        {:else if dev.battery.full}
                          · 已充满
                        {:else if dev.battery.asleep}
                          · 休眠待机
                        {/if}
                      </span>
                      {#if devBatTime}
                        <span class="tnum shrink-0">电量更新于 {devBatTime}</span>
                      {/if}
                    </div>
                  {/if}

                  {#if isActive}
                    <div
                      class="py-0.5"
                      role="group"
                      aria-label="{dev.friendly_name} 音量控制区"
                      onpointerdown={() => (draggingEndpointId = dev.endpoint_id)}
                      onpointerup={() => {
                        if (draggingEndpointId === dev.endpoint_id) draggingEndpointId = null;
                      }}
                    >
                      <VolumeMeterRow
                        source={isFocused ? (flow === "capture" ? "mic" : "output") : "none"}
                        value={dev.volume}
                        muted={dev.muted}
                        tone={flow === "capture" ? "mic" : "output"}
                        iconKind={flow === "capture" ? "mic" : "volume"}
                        compact
                        small
                        ariaLabel={`${dev.friendly_name} 音量`}
                        muteTitle={dev.muted ? "取消静音" : "静音"}
                        muteAriaLabel={dev.muted
                          ? `取消静音 ${dev.friendly_name}`
                          : `静音 ${dev.friendly_name}`}
                        onToggleMute={(e) => void handleToggleMute(dev, e)}
                        onInput={(v) => handleVolumeInput(dev, v)}
                        onCommit={(v) => void handleVolumeCommit(dev, v)}
                      />
                    </div>

                    <div class="mt-2.5 flex flex-wrap items-center justify-between gap-2">
                      <div class="flex flex-wrap items-center gap-1.5">
                        <button
                          type="button"
                          class="btn btn-sm {dev.is_default ? 'device-role-active' : 'btn-secondary'}"
                          disabled={isBusy || dev.is_default || !policyConfigAvailable}
                          data-testid="btn-set-default"
                          onclick={() => void handleSetRole(dev, "default")}
                        >
                          <UiIcon name="check" size={12} />
                          <span>{dev.is_default ? "已为默认" : "设为默认"}</span>
                        </button>

                        <button
                          type="button"
                          class="btn btn-sm {dev.is_default_comm ? 'device-role-active-comm' : 'btn-secondary'}"
                          disabled={isBusy || dev.is_default_comm || !policyConfigAvailable}
                          data-testid="btn-set-comm"
                          onclick={() => void handleSetRole(dev, "communications")}
                        >
                          <UiIcon name="phone" size={12} />
                          <span>{dev.is_default_comm ? "已为通信" : "设为通信"}</span>
                        </button>

                        {#if flow === "render"}
                          <button
                            type="button"
                            class="btn btn-secondary btn-sm"
                            disabled={isBusy}
                            data-testid="btn-test-tone"
                            onclick={() => void handleTestTone(dev)}
                          >
                            <UiIcon name="play" size={11} />
                            <span>
                              {testingEndpointId === dev.endpoint_id ? "试听中..." : "测试音"}
                            </span>
                          </button>
                        {/if}
                      </div>

                      <button
                        type="button"
                        class="btn btn-secondary btn-sm"
                        disabled={isBusy || !policyConfigAvailable}
                        data-testid="btn-disable-device"
                        title="禁用该音频端点（可随时重新启用）"
                        onclick={() => void handleToggleEnabled(dev, false)}
                      >
                        <UiIcon name="power" size={12} />
                        <span>禁用</span>
                      </button>
                    </div>
                  {:else}
                    <div class="surface-well flex items-center justify-between gap-3 rounded-xl px-3 py-2.5">
                      <span
                        class="text-[length:var(--text-xs)]"
                        style:color="var(--text-tertiary)"
                      >
                        {dev.state === "disabled"
                          ? "该设备当前已在 Windows 中禁用，可一键重新启用。"
                          : "设备未插入或未连接，接入硬件后将自动恢复。"}
                      </span>
                      {#if dev.state === "disabled"}
                        <button
                          type="button"
                          class="btn btn-primary btn-sm shrink-0"
                          disabled={isBusy || !policyConfigAvailable}
                          data-testid="btn-enable-device"
                          onclick={() => void handleToggleEnabled(dev, true)}
                        >
                          <UiIcon name="power" size={12} />
                          <span>启用</span>
                        </button>
                      {/if}
                    </div>
                  {/if}
                </div>
              </div>
            </div>
          </div>
        {/each}
      </div>
    {/if}

    <!-- 其他无线外设电量：轻量分组标题栏 + 扁平标准网格卡，告别大卡套小卡四层嵌套 -->
    {#if otherBatteries.length > 0}
      <section class="flex flex-col gap-2 pt-1" data-testid="other-wireless-batteries-card">
        <button
          type="button"
          class="flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left transition-colors hover:bg-[var(--surface-card)]"
          onclick={() => (otherSectionOpen = !otherSectionOpen)}
          aria-expanded={otherSectionOpen}
        >
          <div class="flex items-center gap-2">
            <span
              class="text-[length:var(--text-xs)] font-semibold"
              style:color="var(--text-secondary)"
            >
              其他无线外设电量
            </span>
            <span class="tnum chip chip-neutral">{otherBatteries.length} 台</span>
          </div>
          <span
            class="device-tile-chevron inline-flex items-center justify-center"
            class:is-rotated={otherSectionOpen}
            style:color="var(--text-tertiary)"
          >
            <UiIcon name="chevron-down" size={14} />
          </span>
        </button>

        <div
          class="device-collapse"
          class:is-open={otherSectionOpen}
          aria-hidden={!otherSectionOpen}
          inert={!otherSectionOpen}
        >
          <div class="device-collapse-inner">
            <div class="devices-card-grid pt-0.5">
              {#each otherBatteries as item (item.key)}
                {@const expanded = isOtherExpanded(item.key)}
                {@const tone = batteryToneColor(item)}
                {@const pct = effectiveBatteryPercent(item)}
                {@const itemTime = formatEpochTime(item.updated_at_epoch_ms)}

                <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                <div
                  class="device-tile"
                  class:device-tile-expanded={expanded}
                  role="button"
                  tabindex="0"
                  aria-expanded={expanded}
                  onclick={() => handleOtherTogglePin(item.key)}
                  onkeydown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      handleOtherTogglePin(item.key);
                    }
                  }}
                >
                  <div class="device-tile-head">
                    <div class="flex min-w-0 flex-1 items-center gap-2.5">
                      <div
                        class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg"
                        style:background="var(--surface-inset)"
                        style:color="var(--text-secondary)"
                      >
                        <UiIcon name={peripheralIconName(item.kind)} size={15} />
                      </div>
                      <div class="min-w-0 flex-1">
                        <div
                          class="truncate text-[length:var(--text-xs)] font-semibold"
                          style:color="var(--text-primary)"
                          title={item.name}
                        >
                          {item.name}
                        </div>
                        <div
                          class="mt-0.5 truncate text-[length:var(--text-2xs)]"
                          style:color="var(--text-tertiary)"
                        >
                          {peripheralKindLabel(item.kind)}{item.via ? ` · ${item.via}` : ""}
                        </div>
                      </div>
                    </div>

                    <div class="flex shrink-0 items-center gap-1.5">
                      <div
                        class="battery-pill tnum inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[length:var(--text-2xs)] font-semibold"
                        style:background="var(--surface-inset)"
                        style:color={tone}
                      >
                        {#if item.charging}
                          <UiIcon name="zap" size={10} />
                        {/if}
                        <span>{formatBatteryText(item)}</span>
                        {#if pct !== null && item.batteries.length === 0 && !item.asleep}
                          <span class="sr-only">电量 {pct}%</span>
                        {/if}
                      </div>

                      <span
                        class="device-tile-chevron inline-flex h-5 w-5 shrink-0 items-center justify-center"
                        class:is-rotated={expanded}
                        style:color={expanded ? "var(--color-accent-text)" : "var(--text-tertiary)"}
                        aria-hidden="true"
                      >
                        <UiIcon name="chevron-down" size={12} />
                      </span>
                    </div>
                  </div>

                  <div
                    class="device-collapse"
                    class:is-open={expanded}
                    aria-hidden={!expanded}
                    inert={!expanded}
                  >
                    <div class="device-collapse-inner">
                      <div class="device-collapse-body">
                        <div class="grid-12-tight text-[length:var(--text-2xs)]">
                          <div class="g-col-6 flex flex-col gap-0.5">
                            <span style:color="var(--text-tertiary)">设备状态</span>
                            <span class="font-medium" style:color="var(--text-primary)">
                              {#if item.asleep}
                                休眠省电中
                              {:else if item.charging}
                                正在充电（{formatBatteryText(item)}）
                              {:else if item.full}
                                电量已充满
                              {:else}
                                在线工作（{formatBatteryText(item)}）
                              {/if}
                            </span>
                          </div>

                          <div class="g-col-6 flex flex-col gap-0.5 text-right">
                            <span style:color="var(--text-tertiary)">最近更新时间</span>
                            <span class="tnum font-medium" style:color="var(--text-primary)">
                              {itemTime || "尚未采样"}
                            </span>
                          </div>

                          {#if item.detail}
                            <div
                              class="g-col-12 mt-1 border-t pt-1.5"
                              style:border-color="var(--border-subtle)"
                              style:color="var(--text-tertiary)"
                            >
                              {item.detail}
                            </div>
                          {/if}
                        </div>
                      </div>
                    </div>
                  </div>
                </div>
              {/each}
            </div>
          </div>
        </div>
      </section>
    {/if}
  </ScrollFadeArea>
</div>

<style>
  /* 顶部弹性工具栏：小分辨率下始终保留清晰间距，绝不挤压碰撞 */
  .devices-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    min-height: var(--ctrl-h-md);
  }

  .devices-search-slot {
    flex: 1 1 140px;
    min-width: 120px;
  }

  .devices-toolbar-actions {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 8px;
  }

  /* 对齐多媒体控制网格卡片体系：窄屏单列，标准 2 列（宽屏 3 列），展开卡片跨全宽消除右侧空白空洞 */
  .devices-card-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    align-items: start;
    gap: 10px;
  }

  @media (max-width: 719px) {
    .devices-card-grid {
      grid-template-columns: minmax(0, 1fr);
    }
    .devices-toolbar-actions {
      width: 100%;
      justify-content: space-between;
    }
  }

  @media (min-width: 1040px) {
    .devices-card-grid {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  .device-tile {
    display: flex;
    flex-direction: column;
    min-width: 0;
    padding: 12px 13px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-card);
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
    cursor: pointer;
    box-sizing: border-box;
    transition:
      border-color 180ms var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple),
      box-shadow 180ms var(--ease-apple),
      opacity var(--dur-fast) var(--ease-apple);
  }

  @media (hover: hover) and (pointer: fine) {
    .device-tile:hover:not(.device-tile-expanded) {
      background: var(--surface-card-hover);
      border-color: var(--border-default);
    }
  }

  .device-tile:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring);
  }

  .device-tile-default {
    border-color: color-mix(in srgb, var(--color-accent) 36%, var(--border-subtle));
  }

  .device-tile-comm {
    border-color: color-mix(in srgb, var(--color-success) 26%, var(--border-subtle));
  }

  .device-tile-expanded {
    grid-column: 1 / -1;
    border-color: var(--selected-border);
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
    cursor: default;
  }

  .device-role-active,
  .device-role-active:disabled {
    opacity: 1;
    background: var(--color-accent-soft);
    border-color: color-mix(in srgb, var(--color-accent) 32%, transparent);
    color: var(--color-accent-text);
    cursor: default;
  }

  .device-role-active-comm,
  .device-role-active-comm:disabled {
    opacity: 1;
    background: var(--color-success-soft);
    border-color: color-mix(in srgb, var(--color-success) 32%, transparent);
    color: var(--color-success-text);
    cursor: default;
  }

  .device-tile-inactive {
    opacity: 0.72;
  }

  .device-tile-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-width: 0;
    cursor: pointer;
  }

  .device-tile-chevron {
    transition:
      transform 200ms var(--ease-apple),
      color 160ms var(--ease-apple);
  }

  .device-tile-chevron.is-rotated {
    transform: rotate(180deg);
  }

  /* 收起态极细音量进度指示条，展开时丝滑收回让位给完整滑块 */
  .device-mini-bar-wrap {
    margin-top: 10px;
    height: 3px;
    opacity: 1;
    overflow: hidden;
    transition:
      height 180ms var(--ease-apple),
      margin-top 180ms var(--ease-apple),
      opacity 140ms var(--ease-apple);
  }

  .device-mini-bar-wrap.is-hidden {
    margin-top: 0;
    height: 0;
    opacity: 0;
  }

  .device-mini-bar-track {
    width: 100%;
    height: 3px;
    border-radius: var(--radius-pill);
    background: var(--msl-track-bg);
    overflow: hidden;
  }

  .device-mini-bar-fill {
    height: 100%;
    border-radius: var(--radius-pill);
    background: linear-gradient(90deg, var(--color-accent) 0%, var(--color-accent-grad-from) 100%);
    transition: width 120ms linear;
  }

  .device-mini-bar-fill.is-mic {
    background: linear-gradient(90deg, var(--color-success) 0%, var(--color-info) 100%);
  }

  .device-mini-bar-fill.is-muted {
    background: var(--text-disabled);
  }

  /* 原地双向 CSS Grid Row 手风琴展开：零内容缩放畸变、可随时中断反转 */
  .device-collapse {
    display: grid;
    grid-template-rows: 0fr;
    opacity: 0;
    transition:
      grid-template-rows 220ms var(--ease-apple),
      opacity 180ms var(--ease-apple);
  }

  .device-collapse.is-open {
    grid-template-rows: 1fr;
    opacity: 1;
  }

  .device-collapse-inner {
    overflow: hidden;
    min-height: 0;
  }

  .device-collapse-body {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--border-subtle);
    transform: translateY(-4px);
    transition: transform 220ms var(--ease-apple);
  }

  .device-collapse.is-open .device-collapse-body {
    transform: translateY(0);
  }

  .battery-pill {
    height: 22px;
    box-shadow: var(--shadow-inset-well);
  }

  @media (prefers-reduced-motion: reduce) {
    .device-tile,
    .device-tile-chevron,
    .device-mini-bar-wrap,
    .device-collapse,
    .device-collapse-body {
      transition-property: opacity, background-color, border-color;
      transition-duration: 120ms;
    }

    .device-collapse-body {
      transform: none;
    }
  }
</style>
