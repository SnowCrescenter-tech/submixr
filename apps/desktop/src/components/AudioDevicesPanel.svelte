<script lang="ts">
  /**
   * 实验性「音频设备管理」页面：简约胶囊列表 + 悬停/点击平滑展开详情。
   *
   * 布局规范：
   * - 副导航栏基于 12 栏栅格（.toolbar-grid），全员严格 32px 等高对齐；
   * - 设备列表默认以简约胶囊行展示，单屏高效批量浏览全部设备；
   * - 鼠标悬停（160ms 防抖）或点击胶囊平滑展开实时电平控制与角色操作区；
   * - 无线耳机/音箱及无线外设电量低频按需缓存（5 分钟自动 / 10 秒手动冷却）。
   */
  import { onDestroy, onMount } from "svelte";
  import { api } from "../lib/api";
  import type {
    AudioDefaultRole,
    AudioDeviceFlow,
    ManagedAudioDevice,
    WirelessBatteryInfo,
  } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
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
  let hoveredEndpointId = $state<string | null>(null);
  let draggingEndpointId = $state<string | null>(null);
  let devices = $state<ManagedAudioDevice[]>([]);
  let otherBatteries = $state<WirelessBatteryInfo[]>([]);
  let batteryUpdatedAtMs = $state(0);
  let policyConfigAvailable = $state(true);
  let otherExpanded = $state(false);
  let banner = $state<{ kind: BannerKind; text: string } | null>(null);

  let loadSeq = 0;
  let volTimer: ReturnType<typeof setTimeout> | null = null;
  let hoverOpenTimer: ReturnType<typeof setTimeout> | null = null;
  let hoverCloseTimer: ReturnType<typeof setTimeout> | null = null;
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

  const batteryUpdatedLabel = $derived.by(() => {
    if (!batteryUpdatedAtMs) return "";
    const dt = new Date(batteryUpdatedAtMs);
    const hh = String(dt.getHours()).padStart(2, "0");
    const mm = String(dt.getMinutes()).padStart(2, "0");
    return `${hh}:${mm}`;
  });

  function isCardExpanded(endpointId: string): boolean {
    return (
      pinnedEndpointId === endpointId ||
      hoveredEndpointId === endpointId ||
      draggingEndpointId === endpointId
    );
  }

  function clearHoverTimers() {
    if (hoverOpenTimer) {
      clearTimeout(hoverOpenTimer);
      hoverOpenTimer = null;
    }
    if (hoverCloseTimer) {
      clearTimeout(hoverCloseTimer);
      hoverCloseTimer = null;
    }
  }

  function handleCardMouseEnter(dev: ManagedAudioDevice) {
    if (hoverCloseTimer) {
      clearTimeout(hoverCloseTimer);
      hoverCloseTimer = null;
    }
    if (hoveredEndpointId === dev.endpoint_id) {
      focusDeviceMeter(dev);
      return;
    }
    if (hoverOpenTimer) {
      clearTimeout(hoverOpenTimer);
    }
    // 160ms 轻量防抖，避免鼠标快速划过列表时卡片频繁开合
    hoverOpenTimer = setTimeout(() => {
      hoverOpenTimer = null;
      hoveredEndpointId = dev.endpoint_id;
      focusDeviceMeter(dev);
    }, 160);
  }

  function handleCardMouseLeave(dev: ManagedAudioDevice) {
    if (hoverOpenTimer) {
      clearTimeout(hoverOpenTimer);
      hoverOpenTimer = null;
    }
    if (draggingEndpointId === dev.endpoint_id) return;
    if (hoveredEndpointId !== dev.endpoint_id) return;
    if (hoverCloseTimer) {
      clearTimeout(hoverCloseTimer);
    }
    hoverCloseTimer = setTimeout(() => {
      hoverCloseTimer = null;
      if (hoveredEndpointId === dev.endpoint_id && draggingEndpointId !== dev.endpoint_id) {
        hoveredEndpointId = null;
      }
    }, 220);
  }

  function handleCardTogglePin(dev: ManagedAudioDevice, e: MouseEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("[data-stop-toggle]")) return;
    clearHoverTimers();
    if (pinnedEndpointId === dev.endpoint_id) {
      pinnedEndpointId = null;
      if (hoveredEndpointId === dev.endpoint_id) {
        hoveredEndpointId = null;
      }
    } else {
      pinnedEndpointId = dev.endpoint_id;
      focusDeviceMeter(dev);
    }
  }

  function handleCardKeyDown(dev: ManagedAudioDevice, e: KeyboardEvent) {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (pinnedEndpointId === dev.endpoint_id) {
        pinnedEndpointId = null;
      } else {
        pinnedEndpointId = dev.endpoint_id;
        focusDeviceMeter(dev);
      }
    }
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
    clearHoverTimers();
    flow = nextFlow;
    focusedEndpointId = null;
    pinnedEndpointId = null;
    hoveredEndpointId = null;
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
    if (testingEndpointId || dev.state !== "active" || flow !== "render") return;
    focusDeviceMeter(dev);
    testingEndpointId = dev.endpoint_id;
    clearNotice();
    try {
      await api.playVolumePreviewTone(dev.endpoint_id);
    } catch (e) {
      notify("danger", `播放测试音失败：${String(e)}`);
    } finally {
      setTimeout(() => {
        if (testingEndpointId === dev.endpoint_id) {
          testingEndpointId = null;
        }
      }, 360);
    }
  }

  function handleOpenWindowsSoundPanel() {
    void api.openWindowsSoundPanel(flow).catch((e) => {
      notify("danger", String(e));
    });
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
    if (bat.charging || bat.full) return "var(--color-success)";
    const pct = effectiveBatteryPercent(bat);
    if (pct === null) return "var(--text-secondary)";
    if (pct <= 15) return "var(--color-danger)";
    if (pct <= 30) return "var(--color-warning)";
    return "var(--color-success)";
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

  function stateLabel(state: ManagedAudioDevice["state"]): string {
    if (state === "disabled") return "已禁用";
    if (state === "unplugged") return "未插入";
    return "活跃";
  }

  onMount(() => {
    void loadDevices(false);
    const offEvents = subscribeTauriEvents([
      [
        "routes-updated",
        () => {
          void loadDevices(false);
        },
      ],
    ]);
    return () => {
      offEvents();
    };
  });

  onDestroy(() => {
    clearHoverTimers();
    if (volTimer) {
      clearTimeout(volTimer);
      volTimer = null;
    }
    void api.setMeterFocus(null, null).catch(() => {});
  });
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="audio-devices-panel">
  <!-- 顶部 12 栏栅格副导航栏：全员严格 32px 等高对齐 -->
  <div class="toolbar-grid shrink-0" data-testid="devices-toolbar">
    <!-- 4 栏：播放 / 录音分段切换 -->
    <div class="g-col-4 flex items-center">
      <div
        class="seg-ctrl w-full"
        role="tablist"
        aria-label="音频设备方向"
        data-testid="devices-flow-tabs"
      >
        <button
          type="button"
          role="tab"
          aria-selected={flow === "render"}
          class="seg-btn flex-1"
          class:seg-btn-active={flow === "render"}
          data-testid="devices-tab-render"
          onclick={() => switchFlow("render")}
        >
          <UiIcon name="volume-on" size={13} />
          <span>播放设备</span>
          {#if flow === "render"}
            <span class="tnum text-[length:var(--text-2xs)] opacity-85">{activeCount}</span>
          {/if}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={flow === "capture"}
          class="seg-btn flex-1"
          class:seg-btn-active={flow === "capture"}
          data-testid="devices-tab-capture"
          onclick={() => switchFlow("capture")}
        >
          <UiIcon name="mic-on" size={13} />
          <span>录音设备</span>
          {#if flow === "capture"}
            <span class="tnum text-[length:var(--text-2xs)] opacity-85">{activeCount}</span>
          {/if}
        </button>
      </div>
    </div>

    <!-- 3 栏：标准带图标搜索框（32px 等高，左侧 32px 预留无重叠） -->
    <div class="g-col-3">
      <div class="search-field">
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
    </div>

    <!-- 5 栏：右侧辅助动作组（全员 32px 等高） -->
    <div class="g-col-5 flex items-center justify-end gap-1.5">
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

  <!-- 简约胶囊列表滚动区（顶部高斯模糊 + 底部渐隐提示） -->
  <ScrollFadeArea class="min-h-0 flex-1" contentClass="flex flex-col gap-2 pr-1 pb-2">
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
      {#each filteredDevices as dev (dev.endpoint_id)}
        {@const isActive = dev.state === "active"}
        {@const isExpanded = isCardExpanded(dev.endpoint_id)}
        {@const isPinned = pinnedEndpointId === dev.endpoint_id}
        {@const isFocused = isActive && isExpanded && focusedEndpointId === dev.endpoint_id}
        {@const isBusy = busyEndpointId === dev.endpoint_id}
        {@const batPct = dev.battery ? effectiveBatteryPercent(dev.battery) : null}
        {@const batColor = dev.battery ? batteryToneColor(dev.battery) : "var(--text-secondary)"}

        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div
          class="device-capsule"
          class:device-capsule-expanded={isExpanded}
          class:device-capsule-default={isActive && (dev.is_default || dev.is_default_comm)}
          class:device-capsule-inactive={!isActive}
          role="button"
          tabindex="0"
          aria-expanded={isExpanded}
          data-testid="managed-device-card"
          data-endpoint-id={dev.endpoint_id}
          onmouseenter={() => handleCardMouseEnter(dev)}
          onmouseleave={() => handleCardMouseLeave(dev)}
          onclick={(e) => handleCardTogglePin(dev, e)}
          onkeydown={(e) => handleCardKeyDown(dev, e)}
        >
          <!-- 默认简约胶囊行（12 栏栅格：左 7 栏身份 + 右 5 栏电量/快捷状态） -->
          <div class="grid-12-tight device-capsule-head items-center">
            <div class="g-col-7 flex items-center gap-2.5">
              <div
                class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
                style:background={dev.is_default
                  ? "var(--color-accent-soft)"
                  : "var(--surface-inset)"}
                style:color={dev.is_default ? "var(--color-accent)" : "var(--text-secondary)"}
              >
                <DeviceIcon kind={inferDeviceKind(dev.friendly_name, dev.flow)} size={17} />
              </div>

              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-1.5">
                  <span
                    class="truncate text-[length:var(--text-sm)] font-semibold"
                    style:color={isActive ? "var(--text-primary)" : "var(--text-secondary)"}
                    title={dev.friendly_name}
                  >
                    {dev.friendly_name}
                  </span>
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
                </div>

                <div
                  class="mt-0.5 flex items-center gap-1.5 text-[length:var(--text-2xs)]"
                  style:color="var(--text-tertiary)"
                >
                  {#if isActive && dev.format}
                    <span class="tnum truncate">{dev.format}</span>
                  {:else if dev.device_desc && dev.device_desc !== dev.friendly_name}
                    <span class="truncate">{dev.device_desc}</span>
                  {:else}
                    <span>{stateLabel(dev.state)}</span>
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
              </div>
            </div>

            <!-- 右侧 5 栏：无线电量 + 快捷静音/百分比 + 展开箭头 -->
            <div class="g-col-5 flex items-center justify-end gap-2">
              {#if dev.battery}
                <div
                  class="battery-pill tnum inline-flex shrink-0 items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[length:var(--text-2xs)] font-medium"
                  style:background="var(--surface-inset)"
                  style:color={batColor}
                  title="{dev.battery.name}（{dev.battery.via || '无线'}）"
                  data-testid="device-battery-pill"
                >
                  <svg
                    viewBox="0 0 24 14"
                    width="16"
                    height="10"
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
                      stroke-width="1.5"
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

              {#if isActive}
                <button
                  type="button"
                  class="btn btn-secondary btn-icon shrink-0"
                  class:mute-active={dev.muted}
                  data-stop-toggle
                  title={dev.muted ? "取消静音" : "快速静音"}
                  aria-label={dev.muted
                    ? `取消静音 ${dev.friendly_name}`
                    : `静音 ${dev.friendly_name}`}
                  onclick={(e) => void handleToggleMute(dev, e)}
                >
                  <UiIcon
                    name={flow === "capture"
                      ? dev.muted
                        ? "mic-off"
                        : "mic-on"
                      : dev.muted
                        ? "volume-off"
                        : "volume-on"}
                    size={13}
                  />
                </button>

                <span
                  class="tnum w-9 shrink-0 text-right text-[length:var(--text-xs)] font-semibold"
                  style:color={dev.muted ? "var(--color-danger-text)" : "var(--text-secondary)"}
                >
                  {dev.muted ? "静音" : `${Math.round(dev.volume * 100)}%`}
                </span>
              {:else if dev.state === "disabled"}
                <button
                  type="button"
                  class="btn btn-primary btn-sm shrink-0"
                  data-stop-toggle
                  disabled={isBusy || !policyConfigAvailable}
                  data-testid="btn-enable-device"
                  onclick={(e) => {
                    e.stopPropagation();
                    void handleToggleEnabled(dev, true);
                  }}
                >
                  <UiIcon name="power" size={11} />
                  <span>启用</span>
                </button>
              {/if}

              <span
                class="capsule-chevron shrink-0"
                class:capsule-chevron-open={isExpanded}
                style:color={isPinned ? "var(--color-accent-text)" : "var(--text-tertiary)"}
                title={isPinned ? "已固定展开（点击收起）" : "悬停或点击展开控制"}
                aria-hidden="true"
              >
                <UiIcon name="chevron-down" size={14} />
              </span>
            </div>
          </div>

          <!-- 平滑展开详情区（悬停 / 点击触发展开） -->
          <div class="device-expand" class:device-expand-open={isExpanded} data-stop-toggle>
            <div class="device-expand-inner">
              <div class="device-expand-body">
                {#if isActive}
                  <div
                    class="rounded-lg px-2.5 py-2"
                    style:background="var(--surface-inset)"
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
                        class="btn btn-sm {dev.is_default ? 'btn-ghost' : 'btn-secondary'}"
                        disabled={isBusy || dev.is_default || !policyConfigAvailable}
                        data-testid="btn-set-default"
                        onclick={() => void handleSetRole(dev, "default")}
                      >
                        <UiIcon name="check" size={12} />
                        <span>{dev.is_default ? "已为默认" : "设为默认"}</span>
                      </button>

                      <button
                        type="button"
                        class="btn btn-sm {dev.is_default_comm ? 'btn-ghost' : 'btn-secondary'}"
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
                          disabled={isBusy || testingEndpointId === dev.endpoint_id}
                          data-testid="btn-test-tone"
                          onclick={() => void handleTestTone(dev)}
                        >
                          <UiIcon name="play" size={11} />
                          <span>
                            {testingEndpointId === dev.endpoint_id ? "播放中..." : "测试音"}
                          </span>
                        </button>
                      {/if}
                    </div>

                    <button
                      type="button"
                      class="btn btn-ghost btn-sm"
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
                  <div class="flex items-center justify-between gap-2">
                    <span
                      class="text-[length:var(--text-2xs)]"
                      style:color="var(--text-tertiary)"
                    >
                      {dev.state === "disabled"
                        ? "该设备当前已在 Windows 中禁用，点击右侧按钮可立即重新启用。"
                        : "设备未插入或未连接，接入硬件后将自动变为活跃状态。"}
                    </span>
                    {#if dev.state === "disabled"}
                      <button
                        type="button"
                        class="btn btn-primary btn-sm shrink-0"
                        disabled={isBusy || !policyConfigAvailable}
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
    {/if}

    <!-- 可折叠：其他无线外设电量（胶囊样式 + 12 栏双列栅格） -->
    {#if otherBatteries.length > 0}
      <section
        class="device-capsule"
        class:device-capsule-expanded={otherExpanded}
        data-testid="other-wireless-batteries-card"
      >
        <button
          type="button"
          class="device-capsule-head flex w-full items-center justify-between gap-2 text-left"
          onclick={() => (otherExpanded = !otherExpanded)}
          aria-expanded={otherExpanded}
        >
          <div class="flex items-center gap-2">
            <span
              class="text-[length:var(--text-xs)] font-semibold"
              style:color="var(--text-primary)"
            >
              其他无线外设电量
            </span>
            <span class="tnum chip chip-neutral">{otherBatteries.length} 台</span>
            {#if batteryUpdatedLabel}
              <span
                class="tnum text-[length:var(--text-2xs)]"
                style:color="var(--text-tertiary)"
              >
                更新于 {batteryUpdatedLabel}
              </span>
            {/if}
          </div>
          <span
            class="capsule-chevron"
            class:capsule-chevron-open={otherExpanded}
            style:color="var(--text-tertiary)"
          >
            <UiIcon name="chevron-down" size={14} />
          </span>
        </button>

        <div class="device-expand" class:device-expand-open={otherExpanded}>
          <div class="device-expand-inner">
            <div class="device-expand-body">
              <div class="grid-12-tight">
                {#each otherBatteries as item (item.key)}
                  {@const pct = effectiveBatteryPercent(item)}
                  {@const tone = batteryToneColor(item)}
                  <div
                    class="g-col-6 flex items-center justify-between gap-2 rounded-lg px-3 py-2"
                    style:background="var(--surface-inset)"
                  >
                    <div class="flex min-w-0 items-center gap-2">
                      <span style:color="var(--text-secondary)">
                        <UiIcon name={peripheralIconName(item.kind)} size={14} />
                      </span>
                      <div class="min-w-0">
                        <div
                          class="truncate text-[length:var(--text-xs)] font-medium"
                          style:color="var(--text-primary)"
                          title={item.name}
                        >
                          {item.name}
                        </div>
                        {#if item.via}
                          <div
                            class="truncate text-[length:var(--text-2xs)]"
                            style:color="var(--text-tertiary)"
                          >
                            {item.via}
                          </div>
                        {/if}
                      </div>
                    </div>

                    <div
                      class="tnum inline-flex shrink-0 items-center gap-1 text-[length:var(--text-xs)] font-semibold"
                      style:color={tone}
                    >
                      {#if item.charging}
                        <UiIcon name="zap" size={11} />
                      {/if}
                      <span>{formatBatteryText(item)}</span>
                      {#if pct !== null && item.batteries.length === 0 && !item.asleep}
                        <span class="sr-only">电量 {pct}%</span>
                      {/if}
                    </div>
                  </div>
                {/each}
              </div>
            </div>
          </div>
        </div>
      </section>
    {/if}
  </ScrollFadeArea>
</div>

<style>
  .device-capsule {
    border: 1px solid transparent;
    border-radius: 26px;
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
    cursor: pointer;
    transition:
      border-radius 220ms var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple),
      opacity var(--dur-fast) var(--ease-apple);
  }

  .device-capsule:hover {
    background: var(--surface-card-hover);
  }

  .device-capsule:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring);
  }

  .device-capsule-expanded {
    border-radius: var(--radius-lg);
    border-color: var(--border-default);
    background: var(--surface-card);
  }

  .device-capsule-default {
    border-color: color-mix(in srgb, var(--color-accent) 32%, var(--border-subtle));
  }

  .device-capsule-inactive {
    opacity: 0.72;
  }

  .device-capsule-head {
    padding: 9px 14px;
    min-height: 52px;
    box-sizing: border-box;
  }

  .device-expand {
    display: grid;
    grid-template-rows: 0fr;
    opacity: 0;
    transition:
      grid-template-rows 210ms var(--ease-apple),
      opacity 170ms var(--ease-apple);
    cursor: default;
  }

  .device-expand-open {
    grid-template-rows: 1fr;
    opacity: 1;
  }

  .device-expand-inner {
    overflow: hidden;
  }

  .device-expand-body {
    margin: 0 14px;
    padding: 10px 0 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .capsule-chevron {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: transform 200ms var(--ease-apple);
  }

  .capsule-chevron-open {
    transform: rotate(180deg);
  }

  .battery-pill {
    height: 24px;
    border: 1px solid var(--border-subtle);
  }

  @media (prefers-reduced-motion: reduce) {
    .device-capsule,
    .device-expand,
    .capsule-chevron {
      transition-duration: 0.01ms !important;
    }
  }
</style>
