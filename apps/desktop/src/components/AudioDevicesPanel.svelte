<script lang="ts">
  import { platform } from "../lib/platform";
  /**
   * 音频设备管理页面：统一单列宽列表手风琴 + 内联可交互实时电平滑块。
   *
   * 交互与视觉规范：
   * - 顶部弹性工具栏全员严格 32px 等高，窄窗口左对齐紧凑换行，消除空白裂谷；
   * - 筛选开关「显示已禁用」采用中性灰框 / 柔和淡蓝态与 eye-off / eye 图标联动；
   * - 所有设备卡片统一中性细边，默认/通信角色仅靠徽章与左侧圆图标语义底色区分；
   * - 单列宽列表手风琴零跨列重排跳变，行内直接嵌入支持滚轮微调的 VolumeMeterRow；
   * - 常规成功操作反馈通过全局悬浮 Toast 展示，避免顶部横幅顶跳列表。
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
  import { toast } from "../lib/toast";
  import { createVolumeUpdater } from "../lib/utils/volume";
  import { splitDeviceName } from "../lib/utils/format";
  import AlertBanner from "./common/AlertBanner.svelte";
  import type { BannerKind } from "./common/AlertBanner.svelte";
  import BatteryBadge from "./common/BatteryBadge.svelte";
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

  let otherSectionOpen = $state(false);
  let pinnedOtherKey = $state<string | null>(null);

  let devices = $state<ManagedAudioDevice[]>([]);
  let otherBatteries = $state<WirelessBatteryInfo[]>([]);
  let batteryUpdatedAtMs = $state(0);
  let policyConfigAvailable = $state(true);
  let banner = $state<{ kind: BannerKind; text: string } | null>(null);

  const tabIdPrefix = $props.id();
  let flowTabEls: Array<HTMLButtonElement | undefined> = $state([]);
  let showRefreshSpin = $state(false);
  const mutingIds = new Set<string>();

  let loadSeq = 0;
  let disposed = false;
  let testToneTimer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    if (!loading) {
      showRefreshSpin = false;
      return;
    }
    const timer = window.setTimeout(() => {
      showRefreshSpin = true;
    }, 280);
    return () => window.clearTimeout(timer);
  });

  function handleFlowTabKeyDown(e: KeyboardEvent, index: number) {
    const order: AudioDeviceFlow[] = ["render", "capture"];
    let next = -1;
    if (e.key === "ArrowRight") next = (index + 1) % order.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + order.length) % order.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = order.length - 1;
    else return;
    e.preventDefault();
    switchFlow(order[next]);
    flowTabEls[next]?.focus();
  }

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
    return pinnedEndpointId === endpointId;
  }

  function isOtherExpanded(key: string): boolean {
    return pinnedOtherKey === key;
  }

  function toggleDeviceCard(dev: ManagedAudioDevice) {
    const closing = pinnedEndpointId === dev.endpoint_id;
    pinnedEndpointId = closing ? null : dev.endpoint_id;
    if (!closing) {
      focusDeviceMeter(dev);
    }
  }

  function handleCardTogglePin(dev: ManagedAudioDevice, e: MouseEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("button, input, [data-stop-toggle]")) return;
    toggleDeviceCard(dev);
  }

  function toggleOtherCard(key: string) {
    const closing = pinnedOtherKey === key;
    pinnedOtherKey = closing ? null : key;
  }

  function handleOtherTogglePin(key: string, e?: MouseEvent) {
    const el = e?.target as HTMLElement | null;
    if (el?.closest("button, input, [data-stop-toggle]")) return;
    toggleOtherCard(key);
  }

  function notifyError(text: string) {
    banner = { kind: "danger", text };
  }

  function clearNotice() {
    banner = null;
  }

  function syncFocusForList(list: ManagedAudioDevice[]) {
    const activeList = list.filter((d) => d.state === "active");
    const keep = activeList.find((d) => d.endpoint_id === focusedEndpointId);
    const next =
      keep ??
      activeList.find((d) => d.is_default) ??
      activeList.find((d) => d.is_default_comm) ??
      activeList[0] ??
      null;
    if (next) focusDeviceMeter(next);
    else {
      focusedEndpointId = null;
      void api.setMeterFocus(null, null).catch(() => {});
    }
  }

  function focusDeviceMeter(dev: ManagedAudioDevice) {
    if (disposed || dev.state !== "active" || dev.flow !== flow || focusedEndpointId === dev.endpoint_id) return;
    focusedEndpointId = dev.endpoint_id;
    void api
      .setMeterFocus(
        flow === "render" ? dev.endpoint_id : null,
        flow === "capture" ? dev.endpoint_id : null,
      )
      .catch((err) => {
        if (disposed || focusedEndpointId !== dev.endpoint_id) return;
        focusedEndpointId = null;
        notifyError(`切换电平监测设备失败：${String(err)}`);
      });
  }

  async function loadDevices(refreshBattery = false) {
    if (disposed) return;
    const seq = ++loadSeq;
    const volumeOverride = volumeUpdater.beginRead();
    const reqFlow = flow;
    const reqInactive = includeInactive;
    loading = true;
    try {
      const resp = await api.listManagedAudioDevices(reqFlow, reqInactive, refreshBattery);
      if (seq !== loadSeq) return;
      devices = resp.devices.map((dev) => ({
        ...dev,
        volume: volumeOverride(dev.endpoint_id) ?? dev.volume,
      }));
      otherBatteries = resp.other_batteries;
      batteryUpdatedAtMs = resp.battery_updated_at_ms;
      policyConfigAvailable = resp.policy_config_available;
      if (pinnedEndpointId && !resp.devices.some((d) => d.endpoint_id === pinnedEndpointId)) {
        pinnedEndpointId = null;
      }
      if (pinnedOtherKey && !resp.other_batteries.some((b) => b.key === pinnedOtherKey)) {
        pinnedOtherKey = null;
      }
      syncFocusForList(resp.devices);
    } catch (e) {
      if (seq === loadSeq) {
        notifyError(`加载音频设备失败：${String(e)}`);
      }
    } finally {
      if (seq === loadSeq) {
        volumeUpdater.endRead();
        loading = false;
      }
    }
  }

  function switchFlow(nextFlow: AudioDeviceFlow) {
    if (flow === nextFlow) return;
    // 切换方向时不能让旧列表的播放设备短暂充当录音设备，读取失败也必须保持隔离。
    devices = [];
    otherBatteries = [];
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

  const volumeUpdater = createVolumeUpdater<string>(
    (id, value) => api.setEndpointVolume(id, value),
    (error) => {
      notifyError(`设备音量调整失败：${String(error)}`);
      void loadDevices(false);
    },
    (id, actual) => {
      const dev = devices.find((item) => item.endpoint_id === id);
      if (dev) dev.volume = actual;
    },
  );

  function handleVolumeInput(dev: ManagedAudioDevice, nextVal: number) {
    focusDeviceMeter(dev);
    dev.volume = nextVal;
    volumeUpdater.scheduleThrottled(dev.endpoint_id, nextVal);
  }

  async function handleToggleMute(dev: ManagedAudioDevice, e: MouseEvent) {
    e.stopPropagation();
    if (mutingIds.has(dev.endpoint_id)) return;
    mutingIds.add(dev.endpoint_id);
    focusDeviceMeter(dev);
    const prevMute = dev.muted;
    const targetMute = !prevMute;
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
        d.endpoint_id === dev.endpoint_id ? { ...d, muted: prevMute } : d,
      );
      notifyError(String(err));
    } finally {
      mutingIds.delete(dev.endpoint_id);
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
      toast.ok(`已将「${dev.friendly_name}」设为${roleLabel}`);
      await loadDevices(false);
      onDevicesChanged?.();
    } catch (e) {
      notifyError(String(e));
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
      toast.ok(
        enabled ? `已启用设备「${dev.friendly_name}」` : `已禁用设备「${dev.friendly_name}」`,
      );
      await loadDevices(false);
      onDevicesChanged?.();
    } catch (e) {
      notifyError(String(e));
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
      notifyError(`播放测试音失败：${String(e)}`);
    }
  }

  function handleOpenWindowsSoundPanel() {
    void api.openWindowsSoundPanel(flow).catch((e) => {
      notifyError(String(e));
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

  function buildSubMeta(dev: ManagedAudioDevice, detail: string): string {
    const parts: string[] = [];
    const trimmedDetail = detail.trim();
    if (trimmedDetail) parts.push(trimmedDetail);
    if (dev.state === "active" && dev.format) {
      parts.push(dev.format.trim());
    } else if (
      dev.device_desc &&
      dev.device_desc.trim() !== dev.friendly_name.trim() &&
      dev.device_desc.trim() !== trimmedDetail
    ) {
      parts.push(dev.device_desc.trim());
    }
    return parts.join(" · ");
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
    disposed = true;
    ++loadSeq;
    volumeUpdater.dispose();
    if (testToneTimer) {
      clearTimeout(testToneTimer);
      testToneTimer = null;
    }
    void api.setMeterFocus(null, null).catch(() => {});
  });
</script>

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="audio-devices-panel">
  <!-- 方向切换时保留工具栏宽度，避免搜索框和操作组移动。 -->
  <div class="devices-toolbar shrink-0" data-testid="devices-toolbar">
    <div
      class="seg-ctrl seg-ctrl-sub shrink-0"
      role="tablist"
      aria-label="音频设备方向"
      data-testid="devices-flow-tabs"
    >
      <button
        bind:this={flowTabEls[0]}
        type="button"
        id="{tabIdPrefix}-tab-render"
        role="tab"
        aria-selected={flow === "render"}
        aria-controls="{tabIdPrefix}-panel"
        tabindex={flow === "render" ? 0 : -1}
        class="seg-btn"
        class:seg-btn-active={flow === "render"}
        data-testid="devices-tab-render"
        onclick={() => switchFlow("render")}
        onkeydown={(e) => handleFlowTabKeyDown(e, 0)}
      >
        <UiIcon name="volume-on" size={13} />
        <span>播放</span>
        {#if flow === "render"}
          <span class="tnum text-[length:var(--text-2xs)] font-semibold">{activeCount}</span>
        {/if}
      </button>
      <button
        bind:this={flowTabEls[1]}
        type="button"
        id="{tabIdPrefix}-tab-capture"
        role="tab"
        aria-selected={flow === "capture"}
        aria-controls="{tabIdPrefix}-panel"
        tabindex={flow === "capture" ? 0 : -1}
        class="seg-btn"
        class:seg-btn-active={flow === "capture"}
        data-testid="devices-tab-capture"
        onclick={() => switchFlow("capture")}
        onkeydown={(e) => handleFlowTabKeyDown(e, 1)}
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
        class="btn"
        class:filter-toggle-active={includeInactive}
        class:btn-secondary={!includeInactive}
        aria-pressed={includeInactive}
        data-testid="btn-toggle-inactive-devices"
        title={includeInactive ? "隐藏已禁用与未插入设备" : "显示已禁用与未插入设备"}
        onclick={toggleIncludeInactive}
      >
        <UiIcon name={includeInactive ? "eye" : "eye-off"} size={13} />
        <span>{includeInactive ? "隐藏已禁用" : "显示已禁用"}</span>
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
        <UiIcon name="refresh" size={13} class={showRefreshSpin ? "animate-spin" : ""} />
      </button>

      {#if platform.systemSoundPanel}
        <button
          type="button"
          class="btn btn-secondary shrink-0"
          data-testid="btn-open-win-sound"
          title="打开系统声音设置"
          onclick={handleOpenWindowsSoundPanel}
        >
          <UiIcon name="external-link" size={13} />
          <span>系统声音</span>
        </button>
      {/if}
    </div>
  </div>

  {#if banner}
    <div class="shrink-0">
      <AlertBanner kind={banner.kind} text={banner.text} role="alert" onDismiss={clearNotice} />
    </div>
  {/if}

  {#if !policyConfigAvailable}
    <div
      class="shrink-0 rounded-lg px-3 py-2 text-[length:var(--text-xs)] notice-warn notice-warn-text"
    >
      当前系统暂不支持切换默认设备或启停设备，音量调节与电量查看仍可用。
    </div>
  {/if}

  <!-- 单列宽列表手风琴滚动区 -->
  <ScrollFadeArea class="min-h-0 flex-1" contentClass="flex flex-col gap-3">
    {#if loading && devices.length === 0}
      <div
        class="card card-pad flex items-center justify-center py-10 text-[length:var(--text-xs)]"
        style:color="var(--text-tertiary)"
      >
        正在读取系统音频设备...
      </div>
    {:else if filteredDevices.length === 0}
      {@const trimmedQuery = searchQuery.trim()}
      {@const hasQuery = trimmedQuery.length > 0}
      <div
        class="card card-pad flex flex-col items-center justify-center gap-2 py-10 text-center"
        data-testid="devices-empty-state"
      >
        <div class="text-[length:var(--text-sm)] font-medium" style:color="var(--text-secondary)">
          {hasQuery
            ? `未找到与「${trimmedQuery}」匹配的设备`
            : flow === "render"
              ? "当前没有可显示的播放设备"
              : "当前没有可显示的录音设备"}
        </div>
        <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {#if hasQuery}
            {includeInactive
              ? "请尝试更换关键词，或清空搜索条件查看全部设备"
              : "请尝试更换关键词、清空搜索，或开启上方「显示已禁用」"}
          {:else if includeInactive}
            请检查音频硬件连接或点击右上角刷新重试
          {:else}
            可开启上方「显示已禁用」查看被禁用或未插入的设备
          {/if}
        </div>
        {#if hasQuery}
          <button
            type="button"
            class="btn btn-secondary btn-sm mt-1"
            data-testid="btn-clear-device-search"
            onclick={() => (searchQuery = "")}
          >
            <UiIcon name="close" size={12} />
            <span>清空搜索</span>
          </button>
        {/if}
      </div>
    {:else}
      <!-- 单列宽列表手风琴：语义卡片容器 + 头部独立展开按钮，彻底解除嵌套交互控件违规 -->
      <div
        id="{tabIdPrefix}-panel"
        role="tabpanel"
        aria-labelledby="{tabIdPrefix}-tab-{flow}"
        class="devices-accordion-list"
        class:playback-list={flow === "render"}
        class:with-battery={filteredDevices.some((d) => d.battery)}
        data-testid="devices-grid"
      >
        {#each filteredDevices as dev, devIdx (dev.endpoint_id)}
          {@const isActive = dev.state === "active"}
          {@const isExpanded = isCardExpanded(dev.endpoint_id)}
          {@const isFocused = isActive && focusedEndpointId === dev.endpoint_id}
          {@const isBusy = busyEndpointId === dev.endpoint_id}
          {@const devBatTime = dev.battery ? formatEpochTime(dev.battery.updated_at_epoch_ms) : ""}
          {@const devVia = dev.battery?.via?.trim() || ""}
          {@const nameParts = splitDeviceName(dev.friendly_name)}
          {@const subMeta = buildSubMeta(dev, nameParts.detail ?? "")}
          {@const bodyId = `${tabIdPrefix}-dev-body-${devIdx}`}

          <!-- 外层仅透传空白区域点击以兼容测试钩子，真实展开按钮为内部原生 button -->
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <article
            class="device-tile"
            class:device-tile-expanded={isExpanded}
            class:device-tile-inactive={!isActive}
            data-testid="managed-device-card"
            data-endpoint-id={dev.endpoint_id}
            data-meter-focused={isFocused}
            onclick={(e) => handleCardTogglePin(dev, e)}
          >
            <!-- 电量栏在同组设备之间共享宽度，防止个别设备的电量挤短滑轨。 -->
            <div class="device-tile-head">
              <button
                type="button"
                class="device-row-identity device-toggle-btn"
                aria-expanded={isExpanded}
                aria-controls={bodyId}
                onclick={() => toggleDeviceCard(dev)}
              >
                <div
                  class="device-icon-slot"
                  class:device-icon-monitoring={isFocused}
                  title={isFocused ? "正在监测此设备电平" : undefined}
                  class:device-icon-default={isActive && dev.is_default}
                  class:device-icon-comm={isActive && !dev.is_default && dev.is_default_comm}
                >
                  <DeviceIcon kind={inferDeviceKind(dev.friendly_name, dev.flow)} size={18} />
                </div>

                <div class="min-w-0 flex-1 text-left">
                  <div class="flex min-w-0 items-center gap-1.5">
                    <span
                      class="device-name min-w-0 truncate text-[length:var(--text-sm)] font-semibold leading-snug"
                      style:color={isActive ? "var(--text-primary)" : "var(--text-secondary)"}
                      title={dev.friendly_name}
                    >
                      {nameParts.primary}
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
                  {#if subMeta}
                    <div
                      class="device-name mt-0.5 truncate text-[length:var(--text-2xs)] leading-tight"
                      style:color="var(--text-tertiary)"
                      title={subMeta}
                    >
                      {subMeta}
                    </div>
                  {/if}
                </div>
              </button>

              {#if dev.battery}
                <div class="device-battery">
                  <BatteryBadge battery={dev.battery} testId="device-battery-pill" />
                </div>
              {/if}
              {#if isActive}
                <div
                  class="device-inline-volume"
                  role="group"
                  aria-label="{dev.friendly_name} 音量控制区{isFocused ? '，正在监测电平' : ''}"
                  data-stop-toggle
                  onpointerdown={() => focusDeviceMeter(dev)}
                  onfocusin={() => focusDeviceMeter(dev)}
                >
                  <VolumeMeterRow
                    source={isFocused ? (flow === "capture" ? "mic" : "output") : "none"}
                    value={dev.volume}
                    muted={dev.muted}
                    tone={flow === "capture" ? "mic" : "output"}
                    tier={dev.is_default ? "primary" : "secondary"}
                    wheelEnabled
                    iconKind={flow === "capture" ? "mic" : "volume"}
                    ariaLabel={`${dev.friendly_name} 音量`}
                    muteTitle={dev.muted ? "取消静音" : "静音"}
                    muteAriaLabel={dev.muted
                      ? `取消静音 ${dev.friendly_name}`
                      : `静音 ${dev.friendly_name}`}
                    onToggleMute={(e) => void handleToggleMute(dev, e)}
                    onInput={(v) => handleVolumeInput(dev, v)}
                    onCommit={(v) => volumeUpdater.commitNow(dev.endpoint_id, v)}
                  />
                </div>
              {/if}

              <div class="device-row-tail">
                <span
                  class="device-tile-chevron inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md"
                  class:is-rotated={isExpanded}
                  style:color={isExpanded ? "var(--text-primary)" : "var(--text-tertiary)"}
                  aria-hidden="true"
                >
                  <UiIcon name="chevron-down" size={14} />
                </span>
              </div>
            </div>

            <!-- 原地双向手风琴展开控制区（零重排跳动、可随时中断反转） -->
            <div
              id={bodyId}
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
                      class="mb-2.5 flex flex-wrap items-center gap-x-6 gap-y-1 text-[length:var(--text-2xs)]"
                      style:color="var(--text-tertiary)"
                    >
                      <span class="truncate">
                        无线通道：{devVia || "蓝牙 / 无线"}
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
                    <div class="device-actions-bar">
                      <button
                        type="button"
                        class="btn btn-sm"
                        class:device-role-active={dev.is_default}
                        class:btn-secondary={!dev.is_default}
                        disabled={isBusy || dev.is_default || !policyConfigAvailable}
                        data-testid="btn-set-default"
                        onclick={() => void handleSetRole(dev, "default")}
                      >
                        <UiIcon name="check" size={12} />
                        <span>{dev.is_default ? "已为默认" : "设为默认"}</span>
                      </button>

                      <button
                        type="button"
                        class="btn btn-sm"
                        class:device-role-active-comm={dev.is_default_comm}
                        class:btn-secondary={!dev.is_default_comm}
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
                            {testingEndpointId === dev.endpoint_id ? "试听中…" : "测试音"}
                          </span>
                        </button>
                      {/if}

                      {#if dev.format}
                        <span class="device-format tnum">{dev.format}</span>
                      {/if}

                      <button
                        type="button"
                        class="btn btn-secondary btn-sm ml-auto"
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
                    <div class="surface-well flex flex-wrap items-center gap-3 rounded-xl px-3 py-2">
                      <span
                        class="text-[length:var(--text-xs)]"
                        style:color="var(--text-tertiary)"
                      >
                        {dev.state === "disabled"
                          ? "该设备已禁用，可重新启用。"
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
          </article>
        {/each}
      </div>
    {/if}

    <!-- 其他无线外设电量：轻量分组标题栏 + 统一单列手风琴卡片 -->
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
            <div class="devices-accordion-list pt-0.5">
              {#each otherBatteries as item, otherIdx (item.key)}
                {@const expanded = isOtherExpanded(item.key)}
                {@const itemTime = formatEpochTime(item.updated_at_epoch_ms)}
                {@const itemVia = item.via?.trim() || ""}
                {@const itemDetail = item.detail?.trim() || ""}
                {@const otherBodyId = `${tabIdPrefix}-other-body-${otherIdx}`}

                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
                <article
                  class="device-tile"
                  class:device-tile-expanded={expanded}
                  onclick={(e) => handleOtherTogglePin(item.key, e)}
                >
                  <div class="device-tile-head">
                    <button
                      type="button"
                      class="device-row-identity device-toggle-btn"
                      aria-expanded={expanded}
                      aria-controls={otherBodyId}
                      onclick={() => toggleOtherCard(item.key)}
                    >
                      <div class="device-icon-slot">
                        <UiIcon name={peripheralIconName(item.kind)} size={15} />
                      </div>
                      <div class="min-w-0 flex-1 text-left">
                        <div
                          class="truncate text-[length:var(--text-sm)] font-semibold leading-snug"
                          style:color="var(--text-primary)"
                          title={item.name}
                        >
                          {item.name}
                        </div>
                        <div
                          class="mt-0.5 truncate text-[length:var(--text-2xs)] leading-tight"
                          style:color="var(--text-tertiary)"
                        >
                          {peripheralKindLabel(item.kind)}{itemVia ? ` · ${itemVia}` : ""}
                        </div>
                      </div>
                    </button>

                    <div class="device-row-tail">
                      <BatteryBadge battery={item} />

                      <span
                        class="device-tile-chevron inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md"
                        class:is-rotated={expanded}
                        style:color={expanded ? "var(--text-primary)" : "var(--text-tertiary)"}
                        aria-hidden="true"
                      >
                        <UiIcon name="chevron-down" size={14} />
                      </span>
                    </div>
                  </div>

                  <div
                    id={otherBodyId}
                    class="device-collapse"
                    class:is-open={expanded}
                    aria-hidden={!expanded}
                    inert={!expanded}
                    data-stop-toggle
                  >
                    <div class="device-collapse-inner">
                      <div class="device-collapse-body">
                        <div class="flex flex-wrap items-center gap-x-8 gap-y-2 text-[length:var(--text-2xs)]">
                          <div class="flex flex-col gap-0.5">
                            <span style:color="var(--text-tertiary)">设备状态</span>
                            <span class="font-medium" style:color="var(--text-primary)">
                              {#if item.asleep}
                                休眠省电中
                              {:else if item.charging}
                                正在充电
                              {:else if item.full}
                                电量已充满
                              {:else}
                                在线工作
                              {/if}
                            </span>
                          </div>

                          <div class="flex flex-col gap-0.5">
                            <span style:color="var(--text-tertiary)">最近更新时间</span>
                            <span class="tnum font-medium" style:color="var(--text-primary)">
                              {itemTime || "尚未采样"}
                            </span>
                          </div>
                        </div>

                        {#if itemDetail}
                          <div
                            class="mt-2 border-t pt-2 text-[length:var(--text-2xs)]"
                            style:border-color="var(--border-subtle)"
                            style:color="var(--text-tertiary)"
                          >
                            {itemDetail}
                          </div>
                        {/if}
                      </div>
                    </div>
                  </div>
                </article>
              {/each}
            </div>
          </div>
        </div>
      </section>
    {/if}
  </ScrollFadeArea>
</div>

<style>
  /* 640px 工作区保留单排工具栏，继续缩小时允许换行。 */
  .devices-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-height: var(--ctrl-h-md);
  }

  .devices-search-slot {
    flex: 1 1 110px;
    min-width: 108px;
  }

  .devices-toolbar :is(.btn, .seg-btn, .inpx),
  .device-actions-bar .btn {
    font-size: var(--text-sm);
  }

  .devices-toolbar .seg-btn {
    padding-inline: 8px;
  }

  .devices-toolbar .inpx {
    background: var(--surface-card);
  }

  .devices-toolbar-actions {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 8px;
  }

  /* 筛选开关开启态：极浅柔和蓝底 + 蓝字 + 淡蓝边，降权不与主按钮争抢视线 */
  .filter-toggle-active {
    background: var(--color-accent-softer);
    border-color: color-mix(in srgb, var(--color-accent) 28%, var(--border-subtle));
    color: var(--color-accent-text);
    box-shadow: none;
  }

  .filter-toggle-active:hover:not(:disabled) {
    background: var(--color-accent-soft);
    border-color: color-mix(in srgb, var(--color-accent) 38%, var(--border-subtle));
    color: var(--color-accent-text);
  }

  /* 统一单列宽列表手风琴：零跨列重排跳变 */
  .devices-accordion-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .device-tile {
    display: flex;
    flex-direction: column;
    min-width: 0;
    padding: 0 14px;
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

  /* 展开态仅通过中性边框微调与轻微表面/阴影层级区分，彻底消除蓝绿边框语义串台 */
  .device-tile-expanded {
    border-color: var(--border-default);
    background: var(--surface-card-hover);
    box-shadow: var(--shadow-card), var(--shadow-control);
    cursor: default;
  }

  .device-tile-inactive .device-icon-slot {
    opacity: 0.72;
  }

  .device-tile-head {
    display: flex;
    min-height: 62px;
    padding-block: 8px;
    align-items: center;
    gap: 12px;
    min-width: 0;
    cursor: pointer;
  }

  .device-row-identity {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 1 1 200px;
    min-width: 0;
  }

  .device-toggle-btn {
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font-family: var(--font-sans);
    cursor: pointer;
    border-radius: var(--radius-sm);
  }

  .device-toggle-btn:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: 2px;
  }

  .device-icon-slot {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    flex-shrink: 0;
    border-radius: 999px;
    background: var(--surface-inset);
    color: var(--text-secondary);
  }

  .device-icon-default {
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
  }

  .device-icon-monitoring {
    position: relative;
  }

  .device-icon-monitoring::after {
    content: "";
    position: absolute;
    right: 0;
    bottom: 0;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--color-accent);
    border: 1px solid var(--surface-card);
  }

  /* 展开后应能核对型号和插孔信息，避免仅靠鼠标悬停辨认同名设备。 */
  .device-tile-expanded .device-name {
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .device-icon-comm {
    background: var(--color-success-soft);
    color: var(--color-success-text);
  }

  .devices-accordion-list[role="tabpanel"] .device-tile-head {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(186px, 34%, 268px) 28px;
    grid-template-areas: "label volume tail";
  }

  .devices-accordion-list.with-battery .device-tile-head {
    grid-template-columns: minmax(0, 1fr) 66px clamp(186px, 33%, 268px) 28px;
    grid-template-areas: "label battery volume tail";
  }

  .playback-list {
    gap: 0;
    padding-inline: 18px;
    border: 1px solid var(--border-card);
    border-radius: var(--radius-card);
    background: var(--surface-card);
  }

  .playback-list .device-tile {
    padding: 0;
    background: transparent;
    border: 0;
    border-radius: 0;
    box-shadow: none;
  }

  /* 分隔线不占行高，首行与其余设备的按钮和滑轨共用同一中心线。 */
  .playback-list .device-tile + .device-tile {
    box-shadow: inset 0 1px 0 var(--border-default);
  }

  .playback-list .device-tile-head {
    min-height: 76px;
  }

  .device-row-identity {
    grid-area: label;
  }

  .device-row-identity .device-name {
    font-size: var(--text-base);
  }

  .device-row-identity div.device-name {
    font-size: var(--text-sm);
    margin-top: 4px;
    line-height: 1.4;
  }

  .device-inline-volume {
    grid-area: volume;
    min-width: 0;
    cursor: default;
  }

  .device-inline-volume :global(.tnum) {
    font-size: var(--text-base);
  }

  .device-battery {
    grid-area: battery;
    min-width: 0;
    text-align: right;
  }

  .device-battery :global(.battery-badge) {
    max-width: 100%;
    padding-inline: 0;
    border: 0;
    background: transparent;
    font-size: var(--text-xs);
  }

  .device-battery :global(.battery-badge > span) {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .device-tile-expanded .device-battery :global(.battery-badge) {
    height: auto;
    line-height: 1.4;
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .device-row-tail {
    display: flex;
    grid-area: tail;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
    margin-left: auto;
  }

  .device-row-tail :global(.battery-badge) {
    max-width: clamp(100px, 22vw, 200px);
  }

  .device-row-tail :global(.battery-badge > span) {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .device-tile-expanded .device-row-tail :global(.battery-badge) {
    height: auto;
    min-height: 22px;
    padding-block: 4px;
    white-space: normal;
    overflow-wrap: anywhere;
    line-height: 1.3;
  }

  .device-tile-chevron {
    transition:
      transform 200ms var(--ease-apple),
      color 160ms var(--ease-apple);
  }

  .device-tile-chevron.is-rotated {
    transform: rotate(180deg);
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

  /* 设备停用与日常操作分开，降低误触概率。 */
  .device-actions-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-start;
    gap: 8px;
  }

  .device-format {
    font-size: var(--text-sm);
    color: var(--text-tertiary);
  }

  .device-actions-bar .btn {
    height: var(--ctrl-h-md);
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
    padding-block: 10px;
    border-top: 1px solid var(--border-subtle);
    transform: translateY(-4px);
    transition: transform 220ms var(--ease-apple);
  }

  .device-collapse.is-open .device-collapse-body {
    transform: translateY(0);
  }

  @media (max-width: 720px) {
    .devices-toolbar :is(.btn:not(.btn-icon-md), .seg-btn),
    .device-actions-bar .btn {
      padding-inline: 7px;
    }

    .playback-list {
      padding-inline: 14px;
    }

    .devices-accordion-list[role="tabpanel"] .device-tile-head {
      grid-template-columns: minmax(0, 1fr) 32% 24px;
      gap: 6px;
    }

    .devices-accordion-list.with-battery .device-tile-head {
      grid-template-columns: minmax(0, 1fr) 60px 31% 24px;
    }

    .device-row-identity {
      gap: 6px;
    }
  }

  @media (max-width: 605px) {
    .devices-toolbar-actions {
      width: 100%;
      justify-content: flex-start;
      flex-wrap: wrap;
      gap: 8px;
    }

    .devices-accordion-list[role="tabpanel"] .device-tile-head {
      display: flex;
      flex-wrap: wrap;
      row-gap: 8px;
    }

    .device-row-identity {
      order: 1;
      flex: 1 1 0%;
    }

    .device-battery,
    .device-row-tail {
      order: 2;
      margin-left: 0;
    }

    .device-inline-volume {
      order: 3;
      flex: 1 0 100%;
      padding-left: 44px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .device-tile,
    .device-tile-chevron,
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
