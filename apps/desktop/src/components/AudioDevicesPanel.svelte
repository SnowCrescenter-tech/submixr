<script lang="ts">
  /**
   * 实验性「音频设备管理」页面：网格式简约胶囊 + 父容器内 FLIP 动画展开为 2×2 卡片。
   *
   * 交互与视觉规范：
   * - 副导航栏采用自适应弹性布局，全员严格 32px 等高、小分辨率保持清晰间距；
   * - 分段切换动态简写：「播放设备 (N) / 录音」与「播放 / 录音设备 (N)」；
   * - 音频设备与其他无线外设均默认呈网格式胶囊（便于批量总览），
   *   悬停满 0.8s 或点击胶囊即在父容器内经 FLIP 动画平滑展开为 2 倍宽 × 2 倍高详情卡片；
   * - 展开卡片展示实时电平滑块、角色切换、1.5s 柔和测试音、一键启停与单设备独立电量更新时间。
   */
  import { onDestroy, onMount, tick } from "svelte";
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

  const HOVER_EXPAND_DELAY_MS = 800;
  const HOVER_CLOSE_DELAY_MS = 260;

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

  let otherSectionOpen = $state(false);
  let pinnedOtherKey = $state<string | null>(null);
  let hoveredOtherKey = $state<string | null>(null);

  let devices = $state<ManagedAudioDevice[]>([]);
  let otherBatteries = $state<WirelessBatteryInfo[]>([]);
  let batteryUpdatedAtMs = $state(0);
  let policyConfigAvailable = $state(true);
  let banner = $state<{ kind: BannerKind; text: string } | null>(null);

  let devicesGridEl: HTMLDivElement | undefined = $state();
  let otherGridEl: HTMLDivElement | undefined = $state();

  let loadSeq = 0;
  let volTimer: ReturnType<typeof setTimeout> | null = null;
  let testToneTimer: ReturnType<typeof setTimeout> | null = null;
  let hoverOpenTimer: ReturnType<typeof setTimeout> | null = null;
  let hoverCloseTimer: ReturnType<typeof setTimeout> | null = null;
  let otherHoverOpenTimer: ReturnType<typeof setTimeout> | null = null;
  let otherHoverCloseTimer: ReturnType<typeof setTimeout> | null = null;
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

  function prefersReducedMotion(): boolean {
    return (
      typeof window !== "undefined" &&
      window.matchMedia &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    );
  }

  /**
   * 父容器内原生 FLIP 网格重排动画：在 1×1 胶囊 <-> 2×2 展开卡片切换时，
   * 让目标卡片与相邻让位胶囊以纯 GPU transform 平滑过渡，零布局生硬跳变。
   */
  async function animateGridFlip(container: HTMLElement | undefined, mutate: () => void) {
    if (!container || prefersReducedMotion()) {
      mutate();
      return;
    }
    const items = Array.from(container.querySelectorAll<HTMLElement>("[data-flip-id]"));
    const before = new Map<string, DOMRect>();
    for (const el of items) {
      const id = el.dataset.flipId;
      if (id) before.set(id, el.getBoundingClientRect());
    }

    mutate();
    await tick();

    const afterItems = Array.from(container.querySelectorAll<HTMLElement>("[data-flip-id]"));
    for (const el of afterItems) {
      const id = el.dataset.flipId;
      if (!id) continue;
      const first = before.get(id);
      if (!first) continue;
      const last = el.getBoundingClientRect();
      const dx = first.left - last.left;
      const dy = first.top - last.top;
      const sx = last.width > 0 ? first.width / last.width : 1;
      const sy = last.height > 0 ? first.height / last.height : 1;
      if (
        Math.abs(dx) < 0.5 &&
        Math.abs(dy) < 0.5 &&
        Math.abs(sx - 1) < 0.01 &&
        Math.abs(sy - 1) < 0.01
      ) {
        continue;
      }
      el.animate(
        [
          {
            transformOrigin: "top left",
            transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`,
          },
          {
            transformOrigin: "top left",
            transform: "none",
          },
        ],
        {
          duration: 280,
          easing: "cubic-bezier(0.22, 1, 0.36, 1)",
        },
      );
    }
  }

  function isCardExpanded(endpointId: string): boolean {
    return (
      pinnedEndpointId === endpointId ||
      hoveredEndpointId === endpointId ||
      draggingEndpointId === endpointId
    );
  }

  function isOtherExpanded(key: string): boolean {
    return pinnedOtherKey === key || hoveredOtherKey === key;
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

  function clearOtherHoverTimers() {
    if (otherHoverOpenTimer) {
      clearTimeout(otherHoverOpenTimer);
      otherHoverOpenTimer = null;
    }
    if (otherHoverCloseTimer) {
      clearTimeout(otherHoverCloseTimer);
      otherHoverCloseTimer = null;
    }
  }

  function handleCardMouseEnter(dev: ManagedAudioDevice) {
    if (hoverCloseTimer) {
      clearTimeout(hoverCloseTimer);
      hoverCloseTimer = null;
    }
    if (isCardExpanded(dev.endpoint_id)) {
      focusDeviceMeter(dev);
      return;
    }
    if (hoverOpenTimer) {
      clearTimeout(hoverOpenTimer);
    }
    // 严格按 0.8s 悬停触发父容器内 2×2 卡片展开
    hoverOpenTimer = setTimeout(() => {
      hoverOpenTimer = null;
      void animateGridFlip(devicesGridEl, () => {
        hoveredEndpointId = dev.endpoint_id;
      });
      focusDeviceMeter(dev);
    }, HOVER_EXPAND_DELAY_MS);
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
        void animateGridFlip(devicesGridEl, () => {
          hoveredEndpointId = null;
        });
      }
    }, HOVER_CLOSE_DELAY_MS);
  }

  function handleCardTogglePin(dev: ManagedAudioDevice, e: MouseEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("[data-stop-toggle]")) return;
    clearHoverTimers();
    const closing = pinnedEndpointId === dev.endpoint_id;
    void animateGridFlip(devicesGridEl, () => {
      if (closing) {
        pinnedEndpointId = null;
        if (hoveredEndpointId === dev.endpoint_id) {
          hoveredEndpointId = null;
        }
      } else {
        pinnedEndpointId = dev.endpoint_id;
        hoveredEndpointId = null;
      }
    });
    if (!closing) {
      focusDeviceMeter(dev);
    }
  }

  function handleCardKeyDown(dev: ManagedAudioDevice, e: KeyboardEvent) {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      clearHoverTimers();
      const closing = pinnedEndpointId === dev.endpoint_id;
      void animateGridFlip(devicesGridEl, () => {
        pinnedEndpointId = closing ? null : dev.endpoint_id;
        hoveredEndpointId = null;
      });
      if (!closing) focusDeviceMeter(dev);
    }
  }

  function handleOtherMouseEnter(key: string) {
    if (otherHoverCloseTimer) {
      clearTimeout(otherHoverCloseTimer);
      otherHoverCloseTimer = null;
    }
    if (isOtherExpanded(key)) return;
    if (otherHoverOpenTimer) clearTimeout(otherHoverOpenTimer);
    otherHoverOpenTimer = setTimeout(() => {
      otherHoverOpenTimer = null;
      void animateGridFlip(otherGridEl, () => {
        hoveredOtherKey = key;
      });
    }, HOVER_EXPAND_DELAY_MS);
  }

  function handleOtherMouseLeave(key: string) {
    if (otherHoverOpenTimer) {
      clearTimeout(otherHoverOpenTimer);
      otherHoverOpenTimer = null;
    }
    if (hoveredOtherKey !== key) return;
    if (otherHoverCloseTimer) clearTimeout(otherHoverCloseTimer);
    otherHoverCloseTimer = setTimeout(() => {
      otherHoverCloseTimer = null;
      if (hoveredOtherKey === key) {
        void animateGridFlip(otherGridEl, () => {
          hoveredOtherKey = null;
        });
      }
    }, HOVER_CLOSE_DELAY_MS);
  }

  function handleOtherTogglePin(key: string) {
    clearOtherHoverTimers();
    const closing = pinnedOtherKey === key;
    void animateGridFlip(otherGridEl, () => {
      pinnedOtherKey = closing ? null : key;
      hoveredOtherKey = null;
    });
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
    clearOtherHoverTimers();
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
  <!-- 顶部弹性等高副导航栏：小分辨率安全间距 >= 10px，全员严格 32px 等高 -->
  <div class="devices-toolbar shrink-0" data-testid="devices-toolbar">
    <div
      class="seg-ctrl shrink-0"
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
        <span>{flow === "render" ? "播放设备" : "播放"}</span>
        {#if flow === "render"}
          <span class="tnum text-[length:var(--text-2xs)] opacity-85">{activeCount}</span>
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
        <span>{flow === "capture" ? "录音设备" : "录音"}</span>
        {#if flow === "capture"}
          <span class="tnum text-[length:var(--text-2xs)] opacity-85">{activeCount}</span>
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
      <!-- 网格式胶囊父容器：默认 1×1 胶囊，悬停 0.8s 或点击动画展开为 2×2 卡片 -->
      <div bind:this={devicesGridEl} class="devices-capsule-grid" data-testid="devices-grid">
        {#each filteredDevices as dev (dev.endpoint_id)}
          {@const isActive = dev.state === "active"}
          {@const isExpanded = isCardExpanded(dev.endpoint_id)}
          {@const isPinned = pinnedEndpointId === dev.endpoint_id}
          {@const isFocused = isActive && isExpanded && focusedEndpointId === dev.endpoint_id}
          {@const isBusy = busyEndpointId === dev.endpoint_id}
          {@const batPct = dev.battery ? effectiveBatteryPercent(dev.battery) : null}
          {@const batColor = dev.battery ? batteryToneColor(dev.battery) : "var(--text-secondary)"}
          {@const devBatTime = dev.battery ? formatEpochTime(dev.battery.updated_at_epoch_ms) : ""}

          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div
            class="grid-capsule"
            class:grid-capsule-expanded={isExpanded}
            class:grid-capsule-default={isActive && (dev.is_default || dev.is_default_comm)}
            class:grid-capsule-inactive={!isActive}
            role="button"
            tabindex="0"
            aria-expanded={isExpanded}
            data-flip-id={dev.endpoint_id}
            data-testid="managed-device-card"
            data-endpoint-id={dev.endpoint_id}
            onmouseenter={() => handleCardMouseEnter(dev)}
            onmouseleave={() => handleCardMouseLeave(dev)}
            onclick={(e) => handleCardTogglePin(dev, e)}
            onkeydown={(e) => handleCardKeyDown(dev, e)}
          >
            <!-- 顶层摘要区（收起时即为完整简约胶囊；展开后成为 2×2 卡片页眉） -->
            <div class="grid-capsule-head">
              <div class="flex min-w-0 flex-1 items-center gap-2.5">
                <div
                  class="flex h-9 w-9 shrink-0 items-center justify-center rounded-full"
                  style:background={dev.is_default
                    ? "var(--color-accent-soft)"
                    : "var(--surface-inset)"}
                  style:color={dev.is_default ? "var(--color-accent)" : "var(--text-secondary)"}
                >
                  <DeviceIcon kind={inferDeviceKind(dev.friendly_name, dev.flow)} size={18} />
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

              <!-- 胶囊右侧精简指标：电量胶囊 + 音量/状态 -->
              <div class="flex shrink-0 items-center gap-1.5">
                {#if dev.battery}
                  <div
                    class="battery-pill tnum inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[length:var(--text-2xs)] font-medium"
                    style:background="var(--surface-inset)"
                    style:color={batColor}
                    title="{dev.battery.name}（{dev.battery.via || '无线'}）"
                    data-testid="device-battery-pill"
                  >
                    <svg
                      viewBox="0 0 24 14"
                      width="15"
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

                {#if !isExpanded && isActive}
                  <span
                    class="tnum w-9 shrink-0 text-right text-[length:var(--text-xs)] font-semibold"
                    style:color={dev.muted ? "var(--color-danger-text)" : "var(--text-secondary)"}
                  >
                    {dev.muted ? "静音" : `${Math.round(dev.volume * 100)}%`}
                  </span>
                {:else if isExpanded}
                  <span
                    class="inline-flex h-6 w-6 items-center justify-center rounded-full"
                    style:color={isPinned ? "var(--color-accent-text)" : "var(--text-tertiary)"}
                    title={isPinned ? "已固定展开（点击收起）" : "悬停预览中（点击固定）"}
                    aria-hidden="true"
                  >
                    <UiIcon name="chevron-up" size={13} />
                  </span>
                {/if}
              </div>
            </div>

            <!-- 2×2 展开态详细控制区 -->
            {#if isExpanded}
              <div class="grid-capsule-detail" data-stop-toggle>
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
                    class="surface-well px-3 py-2.5"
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
                          disabled={isBusy}
                          data-testid="btn-test-tone"
                          onclick={() => void handleTestTone(dev)}
                        >
                          <UiIcon name="play" size={11} />
                          <span>
                            {testingEndpointId === dev.endpoint_id ? "柔和试听中..." : "测试音"}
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
                  <div class="surface-well flex items-center justify-between gap-3 px-3 py-2.5">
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
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    <!-- 其他无线外设电量：可折叠区，内部同样采用网格式胶囊 + 展开展示单设备独立更新时间 -->
    {#if otherBatteries.length > 0}
      <section class="card card-pad-sm flex flex-col gap-2.5" data-testid="other-wireless-batteries-card">
        <button
          type="button"
          class="flex w-full cursor-pointer items-center justify-between gap-2 px-1 py-0.5 text-left"
          onclick={() => (otherSectionOpen = !otherSectionOpen)}
          aria-expanded={otherSectionOpen}
        >
          <div class="flex items-center gap-2">
            <span
              class="text-[length:var(--text-xs)] font-semibold"
              style:color="var(--text-primary)"
            >
              其他无线外设电量
            </span>
            <span class="tnum chip chip-neutral">{otherBatteries.length} 台</span>
          </div>
          <span style:color="var(--text-tertiary)">
            <UiIcon name={otherSectionOpen ? "chevron-up" : "chevron-down"} size={14} />
          </span>
        </button>

        {#if otherSectionOpen}
          <div bind:this={otherGridEl} class="devices-capsule-grid">
            {#each otherBatteries as item (item.key)}
              {@const expanded = isOtherExpanded(item.key)}
              {@const tone = batteryToneColor(item)}
              {@const pct = effectiveBatteryPercent(item)}
              {@const itemTime = formatEpochTime(item.updated_at_epoch_ms)}

              <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
              <div
                class="grid-capsule grid-capsule-peripheral"
                class:grid-capsule-expanded={expanded}
                role="button"
                tabindex="0"
                aria-expanded={expanded}
                data-flip-id={`other:${item.key}`}
                onmouseenter={() => handleOtherMouseEnter(item.key)}
                onmouseleave={() => handleOtherMouseLeave(item.key)}
                onclick={() => handleOtherTogglePin(item.key)}
                onkeydown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    handleOtherTogglePin(item.key);
                  }
                }}
              >
                <div class="grid-capsule-head">
                  <div class="flex min-w-0 flex-1 items-center gap-2.5">
                    <div
                      class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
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
                </div>

                {#if expanded}
                  <div class="grid-capsule-detail">
                    <div class="surface-well grid-12-tight px-3 py-2.5 text-[length:var(--text-2xs)]">
                      <div class="g-col-6 flex flex-col gap-1">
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

                      <div class="g-col-6 flex flex-col gap-1 text-right">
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
                {/if}
              </div>
            {/each}
          </div>
        {/if}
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

  /* 网格式胶囊父容器：默认 2 列（宽屏 3 列），支持 2×2 展开智能回填 */
  .devices-capsule-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    grid-auto-flow: dense;
    grid-auto-rows: minmax(62px, auto);
    gap: 12px;
  }

  @media (min-width: 960px) {
    .devices-capsule-grid {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  .grid-capsule {
    display: flex;
    flex-direction: column;
    justify-content: center;
    min-width: 0;
    min-height: 62px;
    padding: 10px 14px;
    border: 1px solid transparent;
    border-radius: 31px;
    background: var(--surface-card);
    box-shadow: var(--shadow-card);
    cursor: pointer;
    box-sizing: border-box;
    transition:
      border-radius 240ms var(--ease-apple),
      border-color 220ms var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple),
      box-shadow var(--dur-fast) var(--ease-apple),
      opacity var(--dur-fast) var(--ease-apple);
  }

  .grid-capsule-peripheral {
    background: var(--surface-inset);
    box-shadow: var(--shadow-inset-well);
  }

  .grid-capsule:hover:not(.grid-capsule-expanded) {
    background: var(--surface-card-hover);
    border-color: var(--border-default);
  }

  .grid-capsule-peripheral:hover:not(.grid-capsule-expanded) {
    background: var(--surface-control);
    box-shadow: var(--shadow-control);
  }

  .grid-capsule:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring);
  }

  /* 父容器内动画展开成 2 倍宽 × 2 倍高详情卡片 */
  .grid-capsule-expanded {
    grid-column: span 2 / span 2;
    grid-row: span 2 / span 2;
    justify-content: flex-start;
    min-height: 152px;
    padding: 14px 16px;
    border-radius: 18px;
    border-color: var(--border-default);
    background: var(--surface-card);
    box-shadow: var(--shadow-float);
    cursor: default;
  }

  .grid-capsule-default {
    border-color: color-mix(in srgb, var(--color-accent) 34%, var(--border-subtle));
  }

  .grid-capsule-inactive {
    opacity: 0.72;
  }

  .grid-capsule-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-width: 0;
    cursor: pointer;
  }

  .grid-capsule-detail {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--border-subtle);
    animation: capsule-detail-in 200ms var(--ease-apple) both;
  }

  .battery-pill {
    height: 22px;
    box-shadow: var(--shadow-inset-well);
  }

  @keyframes capsule-detail-in {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .grid-capsule,
    .grid-capsule-detail {
      transition-duration: 0.01ms !important;
      animation: none !important;
    }
  }
</style>
