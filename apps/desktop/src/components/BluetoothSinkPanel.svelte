<script lang="ts">
  /**
   * 蓝牙音频接收主面板（虚拟蓝牙耳机 / Windows 原生 A2DP Sink + 可选 CoD 伪装）。
   */
  import { onMount } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type {
    AppRow,
    AppSettings,
    BluetoothSinkStatus,
    CodProfilePreset,
    PhysicalDevice,
  } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { toast } from "../lib/toast";
  import { onVisibilityChange, visible } from "../lib/ticker";
  import SelectMenu, { type SelectOption } from "./SelectMenu.svelte";
  import AlertBanner, { type BannerKind } from "./common/AlertBanner.svelte";
  import ScrollFadeArea from "./common/ScrollFadeArea.svelte";
  import VolumeMeterRow from "./common/VolumeMeterRow.svelte";
  import { inferDeviceKind } from "./icons/deviceKind";
  import UiIcon from "./icons/UiIcon.svelte";
  import { createVolumeUpdater, toggleSessionMute } from "../lib/utils/volume";
  import { shortDeviceName } from "../lib/utils/format";
  import { bluetoothIssue, isCurrentSource } from "../lib/domain/bluetoothSource";

  interface Props {
    sourceApp?: AppRow | null;
    onSourceRefresh?: () => void;
    btStatus: BluetoothSinkStatus | null;
    settings: AppSettings;
    outputs: PhysicalDevice[];
    onBtStatusUpdated: (next: BluetoothSinkStatus) => void;
    onSettingsUpdated: (next: AppSettings) => void;
    onRefreshOutputs: () => Promise<void>;
  }

  let {
    sourceApp = null,
    onSourceRefresh,
    btStatus,
    settings,
    outputs,
    onBtStatusUpdated,
    onSettingsUpdated,
    onRefreshOutputs,
  }: Props = $props();

  let busy = $state(false);
  let prefBusy = $state(false);
  type ConnectionAction = "connect" | "disconnect" | "reload";
  // 保留请求对象的引用，取消后即使又连接同一台设备，也能识别旧请求的迟到回复。
  let pendingOp = $state.raw<{ id: string; kind: ConnectionAction } | null>(null);
  const reconnectingStream = $derived(pendingOp?.kind === "reload");
  let codExpanded = $state(false);
  let selectedCodPreset = $state<CodProfilePreset>("default");
  let lastServerCodPreset = $state<CodProfilePreset | null>(null);
  let codBusy = $state(false);
  let notice = $state<{ kind: BannerKind; text: string; connectId?: string } | null>(null);
  let dismissedError = $state<string | null>(null);
  // 启动时自动连接没有对应的按钮回调。监听恢复就绪后，仍需保留上次失败原因。
  const sinkError = $derived(
    btStatus?.active && ["listening", "error"].includes(btStatus.overall_state)
      ? btStatus.last_error
      : null,
  );
  const banner = $derived(
    notice ?? (sinkError && sinkError !== dismissedError ? { kind: "danger" as const, text: sinkError } : null),
  );

  $effect(() => {
    if (!sinkError) dismissedError = null;
    if (notice?.connectId && btStatus?.connected_device_id === notice.connectId) notice = null;
  });

  function findOutput(id: string | null | undefined) {
    return id ? outputs.find((o) => o.endpoint_id.toLowerCase() === id.toLowerCase()) : undefined;
  }

  // 系统默认值用于设备选择器，实际播放端点只取自蓝牙会话，两者可能不同。
  const connectedId = $derived(btStatus?.connected_device_id);
  const source = $derived(isCurrentSource(sourceApp, btStatus) ? sourceApp : null);
  const adapterIssue = $derived(bluetoothIssue(btStatus));
  const renderId = $derived(connectedId ? btStatus?.render_endpoint_id : null);
  const renderedOutput = $derived(findOutput(renderId));
  const mediaId = $derived(btStatus?.multimedia_endpoint_id);
  const mediaOutput = $derived(findOutput(mediaId));
  const listedDefault = $derived(outputs.find((o) => o.is_default)?.endpoint_id ?? null);
  let systemDefaultId = $state<string | null | undefined>(undefined);
  const defaultId = $derived(systemDefaultId === undefined ? listedDefault : systemDefaultId);
  const defaultOutId = $derived(findOutput(defaultId)?.endpoint_id ?? null);
  const defaultMissing = $derived(Boolean(defaultId && !defaultOutId));
  const routeMismatch = $derived(Boolean(
    renderId && defaultId && renderId.toLowerCase() !== defaultId.toLowerCase(),
  ));
  const mediaMismatch = $derived(Boolean(
    mediaId && defaultOutId && mediaId.toLowerCase() !== defaultOutId.toLowerCase(),
  ));
  let outputSeq = 0;
  let volumeSeq = 0;
  let outVolume = $state(0.8);
  let outMuted = $state(false);
  let outBusy = $state(false);
  let outputExpanded = $state(false);
  const defaultOutput = $derived(findOutput(defaultOutId));
  // 只有在实际端点已知时才标注「输出至」，避免把系统默认设备误认为蓝牙路由。
  const outputName = $derived(renderId
    ? renderedOutput?.friendly_name ?? "未列出的设备"
    : defaultOutput?.friendly_name ?? (defaultMissing ? "未列出的设备" : "未检测到"));
  const outputHint = $derived([
    renderId ? `蓝牙音频实际输出至${outputName}。` : "",
    `Windows 默认播放设备为${defaultOutput?.friendly_name ?? "未列出"}。展开可切换默认设备或调整主音量。`,
  ].join(""));
  const masterHint = $derived(
    (renderId && !routeMismatch && defaultOutId ? "蓝牙正在使用此设备。" : "") +
    "主音量影响此设备上的所有应用。切换 Windows 默认播放设备会保留通信设备设置。",
  );
  const pairingHint = "每次接收一台设备的声音。请在手机蓝牙设置中开启「媒体音频」，再选择电脑播放。";
  const broadcastHint = $derived([
    `广播名：${btStatus?.adapter.local_name || "本机电脑"}`,
    btStatus?.adapter.local_address,
    "A2DP Sink · SBC 媒体接收 · 实验性",
  ].filter(Boolean).join(" · "));

  const sourceVolume = createVolumeUpdater<number>(
    (hash, volume) => source?.hash === hash ? api.setSessionVolume(hash, volume) : Promise.resolve(false),
    (error, hash) => {
      if (source?.hash !== hash) return;
      notice = { kind: "danger", text: `蓝牙音源音量调整失败：${String(error)}` };
      onSourceRefresh?.();
    },
    undefined,
    (hash, volume) => ({ hash, volume }),
  );

  function toggleSourceMute(row: AppRow) {
    if (row.hash !== source?.hash) return;
    void toggleSessionMute(row, api.setSessionMute, (error) => {
      if (source?.hash !== row.hash) return;
      notice = { kind: "danger", text: `蓝牙音源静音失败：${String(error)}` };
      onSourceRefresh?.();
    });
  }

  const outVolUpdater = createVolumeUpdater<string>(
    (id, value) => api.setEndpointVolume(id, value),
    (error, id) => {
      if (id !== defaultOutId) return;
      notice = { kind: "danger", text: `设备音量调整失败：${String(error)}` };
      void syncDefaultOutputState();
    },
    (id, actual, committed) => {
      if (id !== defaultOutId) return;
      ++volumeSeq;
      outVolume = actual;
      if (committed && !outMuted && actual > 0.005 && visible()) {
        void api.playVolumePreviewTone(id).catch(() => {});
      }
    },
  );

  const COD_PRESETS: Array<{
    id: CodProfilePreset;
    name: string;
    badge?: string;
    desc: string;
    techDetail: string;
  }> = [
    {
      id: "default",
      name: "默认 · 系统自动",
      badge: "手机首选",
      desc: "保持 Windows 计算机默认蓝牙设备身份",
      techDetail: "恢复系统默认 CoD",
    },
    {
      id: "headphones",
      name: "头戴式耳机",
      desc: "向其他设备声明为头戴式耳机",
      techDetail: "Major=4, Type=6 (Headphones)",
    },
    {
      id: "loudspeaker",
      name: "蓝牙音箱",
      desc: "向其他设备声明为音箱",
      techDetail: "Major=4, Type=5 (Loudspeaker)",
    },
    {
      id: "wearable_headset",
      name: "穿戴式耳机",
      desc: "仅更改设备类别，不增加通话功能",
      techDetail: "Major=4, Type=1 (Wearable Headset)",
    },
  ];

  const codOptions: SelectOption[] = COD_PRESETS.map(({ id, name, desc, badge }) => ({
    value: id, label: name, sublabel: desc, badge,
  }));

  // 将底层 CoD 寄存器与 Major/Type 参数收纳到悬停提示中，避免主视觉区技术噪音
  const codTechTooltip = $derived.by(() => {
    const liveHex = btStatus?.cod.live_cod_hex ?? "未读取";
    const liveLabel = btStatus?.cod.live_cod_label ?? "未知";
    const currentPreset = COD_PRESETS.find((item) => item.id === selectedCodPreset);
    return [
      `实时 CoD: ${liveHex} (${liveLabel})`,
      currentPreset ? `当前选中: ${currentPreset.name} · ${currentPreset.techDetail}` : "",
      "预设参数: 头戴式耳机 Major=4, Type=6 / 蓝牙音箱 Major=4, Type=5 / 穿戴式耳机 Major=4, Type=1",
    ]
      .filter(Boolean)
      .join("\n");
  });

  // 仅当服务端实际配置的 CoD 预设值变化时同步，避免 120s 倒计时推送每秒覆盖用户未提交的选项
  $effect(() => {
    const serverPreset = btStatus?.cod.configured_preset ?? null;
    if (serverPreset && serverPreset !== lastServerCodPreset) {
      lastServerCodPreset = serverPreset;
      selectedCodPreset = serverPreset;
    }
  });

  // 首次连接与媒体会话出现可能相隔数秒，不依赖设备热插拔通知，也不响应每秒发现倒计时。
  const outputIds = $derived(outputs.map((o) => o.endpoint_id).join("|"));
  $effect(() => {
    void outputIds;
    void listedDefault;
    void connectedId;
    void renderId;
    void mediaId;
    if (visible() || BROWSER_MOCK) void syncDefaultOutputState();
  });

  onMount(() => {
    if (visible() || BROWSER_MOCK) {
      void api.refreshBtSinkDevices().then((s) => onBtStatusUpdated(s)).catch(() => {});
    }
    const offEvents = subscribeTauriEvents([
      [
        "routes-updated",
        () => {
          if (visible()) {
            void syncDefaultOutputState();
          }
        },
      ],
    ]);
    const offVisibility = onVisibilityChange((shown) => {
      if (shown) void syncDefaultOutputState();
    });
    return () => {
      ++outputSeq;
      ++volumeSeq;
      pendingOp = null;
      offVisibility();
      offEvents();
      outVolUpdater.dispose();
      sourceVolume.dispose();
    };
  });

  async function syncDefaultOutputState() {
    const seq = ++outputSeq;
    try {
      const defId = await api.getDefaultOutput().catch(() => undefined);
      if (seq !== outputSeq) return;
      systemDefaultId = defId;
      if (defaultMissing || (renderId && !renderedOutput) || (mediaMismatch && !mediaOutput)) {
        // 部分设备在连接后才完成枚举。未匹配只补查一次，避免把第一台音箱误报为默认。
        await onRefreshOutputs();
        if (seq !== outputSeq) return;
      }
      const id = defaultOutId;
      if (!id) return;
      const volumeRead = volumeSeq;
      const [v, m] = await Promise.all([
        api.getEndpointVolume(id),
        api.getEndpointMute(id),
      ]);
      if (seq !== outputSeq || id !== defaultOutId) return;
      if (volumeRead === volumeSeq) outVolume = outVolUpdater.pendingValue(id) ?? v;
      outMuted = m;
      void api.setMeterFocus(id, null).catch(() => {});
    } catch (e) {
      if (seq === outputSeq) notice = { kind: "warn", text: String(e) };
    }
  }

  const outputOptions: SelectOption[] = $derived(
    outputs.map((o) => ({
      value: o.endpoint_id,
      label: o.friendly_name,
      iconKind: inferDeviceKind(o.friendly_name),
      badge: o.endpoint_id === defaultOutId ? "系统默认"
        : o.endpoint_id === renderedOutput?.endpoint_id ? "蓝牙实际输出" : undefined,
    })),
  );

  const stateBadge = $derived.by(() => {
    const st = btStatus?.overall_state ?? "inactive";
    if (st === "streaming") return { cls: "success", text: "音频已连接" };
    if (st === "connecting") return { cls: "accent", text: "正在连接" };
    if (st === "listening") return { cls: "accent", text: "等待连接" };
    if (st === "unavailable") return { cls: "warning", text: "适配器不可用" };
    if (st === "error") return { cls: "danger", text: "异常" };
    return { cls: "secondary", text: "未激活" };
  });

  const adapterUsable = $derived(
    Boolean(
      btStatus?.adapter.os_supported &&
        btStatus?.adapter.has_adapter &&
        btStatus?.adapter.classic_supported &&
        btStatus?.adapter.radio_state !== "off" &&
        btStatus?.adapter.radio_state !== "disabled" &&
        btStatus?.adapter.radio_state !== "unavailable",
    ),
  );

  const controlsLocked = $derived(busy || codBusy);

  async function handleToggleActive() {
    if (controlsLocked) return;
    const next = !(btStatus?.active ?? false);
    if (!next) pendingOp = null;
    busy = true;
    notice = null;
    try {
      const updated = await api.setBtSinkActive(next);
      onBtStatusUpdated(updated);
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      busy = false;
    }
  }

  async function handleToggleDiscoverable() {
    if (controlsLocked || !btStatus?.active) return;
    const currentlyDiscoverable = Boolean(
      btStatus.adapter.discoverable &&
        (btStatus.adapter.discoverable_remaining_secs > 0 || btStatus.adapter.discoverable),
    );
    const next = !currentlyDiscoverable;
    busy = true;
    notice = null;
    try {
      const updated = await api.setBtDiscoverable(next, 120);
      onBtStatusUpdated(updated);
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      busy = false;
    }
  }

  async function handleRefresh() {
    if (controlsLocked) return;
    busy = true;
    notice = null;
    try {
      const updated = await api.refreshBtSinkDevices();
      onBtStatusUpdated(updated);
      toast.ok("已刷新已配对蓝牙设备列表");
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      busy = false;
    }
  }

  async function handleOpenSystemBluetooth() {
    try {
      await api.openBtSystemSettings();
    } catch (e) {
      notice = { kind: "warn", text: String(e) };
    }
  }

  async function handleOpenSystemAbout() {
    try {
      await api.openBtAboutSettings();
    } catch (e) {
      notice = { kind: "warn", text: String(e) };
    }
  }

  async function handleRecoverAdapter() {
    if (busy || codBusy) return;
    codBusy = true;
    notice = null;
    try {
      const updated = await api.recoverBtAdapter();
      onBtStatusUpdated(updated);
      toast.ok("已重置蓝牙设备类别并重新拉起本机蓝牙适配器");
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      codBusy = false;
    }
  }

  async function handleConnection(id: string, kind: ConnectionAction) {
    if (controlsLocked || !id) return;
    if (pendingOp && (kind !== "disconnect" || pendingOp.kind === "disconnect")) return;
    const request = { id, kind };
    pendingOp = request;
    notice = null;
    dismissedError = sinkError;
    try {
      const updated = await (kind === "connect"
        ? api.connectBtSinkDevice(id)
        : kind === "reload"
          ? api.reconnectBtSinkStream()
          : api.disconnectBtSinkDevice(id));
      if (pendingOp !== request) return;
      onBtStatusUpdated(updated);
      if (kind !== "disconnect" && updated.connected_device_id === id) {
        toast.ok(kind === "reload" ? "已重新连接蓝牙音频" : "蓝牙音频已连接，请在音源设备上播放媒体");
      }
    } catch (e) {
      if (pendingOp === request) {
        notice = { kind: "danger", text: String(e), connectId: kind === "connect" ? id : undefined };
      }
    } finally {
      if (pendingOp === request) pendingOp = null;
    }
  }

  async function handleQuickUnmuteOutput() {
    const id = defaultOutId;
    if (!id || outBusy) return;
    outBusy = true;
    try {
      if (outMuted) {
        const muted = await api.setEndpointMute(id, false);
        if (id !== defaultOutId) return;
        outMuted = muted;
      }
      if (outVolume <= 0.02) {
        const volume = await api.setEndpointVolume(id, 0.5);
        if (id !== defaultOutId) return;
        outVolume = volume;
      }
      void api.playVolumePreviewTone(id).catch(() => {});
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      outBusy = false;
    }
  }

  async function handleTogglePreference(field: "auto_discover" | "auto_reconnect") {
    if (prefBusy || codBusy) return;
    prefBusy = true;
    const nextDiscover =
      field === "auto_discover" ? !settings.bt_sink_auto_discover : settings.bt_sink_auto_discover;
    const nextReconnect =
      field === "auto_reconnect"
        ? !settings.bt_sink_auto_reconnect
        : settings.bt_sink_auto_reconnect;
    try {
      const updated = await api.setBtSinkPreferences(nextDiscover, nextReconnect);
      onSettingsUpdated(updated);
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      prefBusy = false;
    }
  }

  async function handleSelectOutputDevice(endpointId: string) {
    if (!endpointId || outBusy || (endpointId === defaultOutId && !mediaMismatch)) return;
    ++outputSeq;
    ++volumeSeq;
    outVolUpdater.flushAll();
    outBusy = true;
    notice = null;
    try {
      // 只切换控制台与多媒体默认端点，保留用户独立设置的通信设备。
      await api.setDeviceDefaultRole(endpointId, "render", "default");
      const [, fresh] = await Promise.all([onRefreshOutputs(), api.getBtSinkStatus()]);
      // 只合并本次读取的媒体默认值，避免响应覆盖期间发生的连接或断开。
      if (btStatus && fresh.multimedia_endpoint_id !== btStatus.multimedia_endpoint_id) {
        onBtStatusUpdated({ ...btStatus, multimedia_endpoint_id: fresh.multimedia_endpoint_id });
      }
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      await syncDefaultOutputState();
      outBusy = false;
    }
  }

  async function handleToggleOutMute() {
    const id = defaultOutId;
    if (!id || outBusy) return;
    outBusy = true;
    try {
      const muted = await api.setEndpointMute(id, !outMuted);
      if (id === defaultOutId) outMuted = muted;
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      outBusy = false;
    }
  }

  function handleOutVolChange(v: number) {
    if (!defaultOutId || outBusy) return;
    ++volumeSeq;
    outVolume = v;
    outVolUpdater.scheduleThrottled(defaultOutId, v);
  }

  function handleOutVolCommit(v: number) {
    if (!defaultOutId || outBusy) return;
    outVolume = v;
    outVolUpdater.commitNow(defaultOutId, v);
  }

  async function handleApplyCod(preset: CodProfilePreset, reloadAdapter: boolean) {
    if (codBusy) return;
    codBusy = true;
    notice = null;
    try {
      const updated = await api.applyBtCodPreset(preset, reloadAdapter);
      onBtStatusUpdated(updated);
      if (preset === "default") {
        toast.ok(
          reloadAdapter
            ? updated.cod.pending_reload
              ? "已还原注册表默认蓝牙类别，当前驱动缓存了旧值，重启电脑后完全生效"
              : "已恢复系统默认蓝牙设备类别并完成适配器重载"
            : "已还原注册表默认蓝牙类别，重启电脑后完全生效",
          { durationMs: 4000 },
        );
      } else if (reloadAdapter && !updated.cod.pending_reload) {
        toast.ok(
          "蓝牙设备类别已更新。若手机仍显示旧身份，可在两端删除旧配对记录后重新配对。",
          { durationMs: 4200 },
        );
      } else {
        toast.info(
          reloadAdapter
            ? "配置已写入，当前蓝牙驱动需重启电脑后读取新参数，重启后再重新配对即可生效"
            : "蓝牙耳机身份伪装已写入注册表，重启电脑后生效",
          { durationMs: 4200 },
        );
      }
    } catch (e) {
      notice = { kind: "danger", text: String(e) };
    } finally {
      codBusy = false;
    }
  }
</script>

{#snippet hint(label: string, text: string, testId?: string)}
  <button type="button" class="hint" title={text} aria-label={`${label}。${text}`} data-testid={testId}>
    <UiIcon name="info" size={15} />
  </button>
{/snippet}

<div class="flex h-full min-h-0 flex-col gap-3" data-testid="bt-sink-panel">
  {#if banner}
    <AlertBanner
      kind={banner.kind}
      text={banner.text}
      extraClass="shrink-0"
      testId="bt-sink-notice"
      onDismiss={() => {
        if (banner?.text === sinkError) dismissedError = sinkError;
        notice = null;
      }}
    />
  {/if}

  {#if adapterIssue && adapterIssue !== banner?.text}
    <AlertBanner
      kind="warn"
      variant="notice"
      text={adapterIssue}
      extraClass="shrink-0"
      testId="bt-adapter-warning"
    />
  {/if}

  <ScrollFadeArea contentClass="flex flex-col gap-3">
    <section class="card" data-testid="bt-controller-card">
      <div class="entry">
        <div class="glyph bluetooth"><UiIcon name="bluetooth" size={22} /></div>
        <div class="min-w-0 flex-1">
          <div class="line flex-wrap">
            <h2>虚拟蓝牙音频接收</h2>
            <span class="status {stateBadge.cls}" data-testid="bt-overall-badge">{stateBadge.text}</span>
          </div>
          <div class="line broadcast mt-1">
            <span class="truncate" title={broadcastHint}>广播名 {btStatus?.adapter.local_name || "本机电脑"} · A2DP Sink · SBC</span>
            <button
              type="button"
              class="link"
              title="Windows 原生蓝牙广播名固定跟随计算机名称，重命名此电脑并重启系统后生效"
              onclick={handleOpenSystemAbout}
            >
              <UiIcon name="pencil" size={15} />
              重命名
            </button>
          </div>
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={btStatus?.active ?? false}
          aria-label="激活虚拟蓝牙耳机接收"
          title="开启后可从手机、平板或另一台电脑接收媒体音频。一次只能连接一个音源。"
          class="swx swx-lg"
          disabled={controlsLocked || (!btStatus?.active && !adapterUsable)}
          data-testid="bt-active-switch"
          onclick={handleToggleActive}
        ></button>
      </div>

      <div class="stream">
        <div class="flex items-center justify-between gap-2">
          {#if source}
            <div class="line">
              <h3 class="truncate" title={source.display_name}>{source.display_name}</h3>
              <span class="flex shrink-0 items-center gap-1">
                音源音量
                {@render hint("音源音量说明", "只调整当前蓝牙音源，不影响同一设备上的其他应用。听不到声音时，请同时检查手机音量和电脑主音量。")}
              </span>
            </div>
          {:else}
            <h3 class="shrink-0">播放输出</h3>
          {/if}
          <button
            type="button"
            class="link output tnum"
            class:warning={routeMismatch || mediaMismatch || !defaultOutId || outMuted || outVolume <= 0.01}
            title={outputHint}
            aria-expanded={outputExpanded}
            data-testid="bt-output-toggle"
            onclick={() => (outputExpanded = !outputExpanded)}
          >
            <span class="truncate">{renderId ? "输出至" : "默认设备"} {shortDeviceName(outputName)}</span>
            {#if renderId && !defaultId}
              <span>· 默认设备未知</span>
            {:else if routeMismatch}
              <span>· 与默认不同</span>
            {:else if defaultOutId}
              <span>· 主音量 {outMuted ? "已静音" : `${Math.round(outVolume * 100)}%`}</span>
            {/if}
            <UiIcon name="chevron-down" size={14} />
          </button>
        </div>
        {#if source}
          {#key source.hash}
            {@const row = source}
            <div class="meter mt-2">
              <VolumeMeterRow
                source={{ session: row.hash }}
                value={row.session_volume}
                muted={row.session_muted}
                disabled={Boolean(pendingOp)}
                muteTitle={row.session_muted ? "取消蓝牙音源静音" : "静音蓝牙音源"}
                testId="bt-source-meter"
                ariaLabel={`${row.display_name} 蓝牙音源音量`}
                muteAriaLabel={row.session_muted ? "取消蓝牙音源静音" : "静音蓝牙音源"}
                onToggleMute={() => void toggleSourceMute(row)}
                onInput={(value) => {
                  row.session_volume = value;
                  sourceVolume.scheduleThrottled(row.hash, value);
                }}
                onCommit={(value) => sourceVolume.commitNow(row.hash, value)}
              />
            </div>
          {/key}
        {:else if connectedId && btStatus?.overall_state === "streaming"}
          <p class="mt-2">等待音源开始播放，识别后可独立调节音量。</p>
        {/if}

        {#if outputExpanded}
          <div class="output-details" data-testid="bt-output-card">
            <div class="entry">
              <div class="line shrink-0">
                <h3>Windows 默认播放设备</h3>
                {@render hint("主音量说明", masterHint)}
              </div>
              <div class="device-selector">
                <SelectMenu
                  options={outputOptions}
                  value={defaultOutId}
                  disabled={outBusy || outputs.length === 0}
                  placeholder={outputs.length === 0 ? "未检测到物理播放设备" : defaultMissing ? "当前默认输出未列出" : "未读取到默认播放设备"}
                  ariaLabel="选择 Windows 默认播放设备"
                  testId="bt-output-select"
                  onSelect={handleSelectOutputDevice}
                />
              </div>
            </div>
            <div class="meter">
              <VolumeMeterRow
                source="output"
                value={outVolume}
                muted={outMuted}
                disabled={outBusy || !defaultOutId}
                tone="output"
                ariaLabel="系统默认播放设备主音量与实时电平"
                testId="bt-output-meter"
                muteTitle={outMuted ? "取消静音" : "静音"}
                muteAriaLabel={outMuted ? "取消播放静音" : "静音播放输出"}
                onToggleMute={handleToggleOutMute}
                onInput={handleOutVolChange}
                onCommit={handleOutVolCommit}
              />
            </div>
            <!-- 一次只显示最高优先级的警告。 -->
            {#if defaultOutId && (outMuted || outVolume <= 0.01)}
              <AlertBanner
                kind="warn"
                variant="notice"
                text="系统默认播放设备已静音或音量过低"
                testId="bt-output-muted-alert"
              >
                {#snippet actions()}
                  <button
                    type="button"
                    class="btn btn-secondary btn-xs shrink-0"
                    disabled={outBusy}
                    onclick={handleQuickUnmuteOutput}
                  >
                    取消静音
                  </button>
                {/snippet}
              </AlertBanner>
            {:else if defaultOutId && mediaMismatch}
              <AlertBanner
                kind="warn"
                variant="notice"
                text={`Windows 多媒体默认输出${mediaOutput ? `为「${mediaOutput.friendly_name}」` : "未列出"}，与上方设备不同。`}
                testId="bt-output-role-alert"
              >
                {#snippet actions()}
                  <button
                    type="button"
                    class="btn btn-secondary btn-sm shrink-0"
                    disabled={outBusy}
                    title="将 Windows 多媒体输出设为上方默认播放设备，保留通信设备"
                    onclick={() => defaultOutId && handleSelectOutputDevice(defaultOutId)}
                  >
                    对齐媒体输出
                  </button>
                {/snippet}
              </AlertBanner>
            {:else if routeMismatch || (renderId && !defaultId)}
              <AlertBanner
                kind="warn"
                variant="notice"
                text={`${renderedOutput ? `蓝牙音频实际输出到「${renderedOutput.friendly_name}」。` : "蓝牙音频实际使用的端点不在当前设备列表中。"}${routeMismatch ? "如需跟随系统默认，请检查系统音量合成器输出设置后点击「重载音频」。" : ""}`}
                testId="bt-output-route-alert"
              />
            {:else if defaultMissing}
              <AlertBanner
                kind="warn"
                variant="notice"
                text="系统默认输出不在物理设备列表中。若听不到声音，请检查路由或选择耳机、音箱。"
                testId="bt-output-virtual-alert"
              />
            {/if}
          </div>
        {/if}
      </div>

      <div class="entry flex-wrap">
        <button
          type="button"
          class="btn btn-secondary"
          disabled={controlsLocked || !btStatus?.active}
          data-testid="bt-discoverable-btn"
          title={btStatus?.adapter.discoverable
            ? "其他设备现在能搜到本机。点击可提前结束，已配对的设备仍可连接。"
            : "允许新设备在 120 秒内搜到本机。在手机蓝牙设置中找到广播名并确认配对。"}
          onclick={handleToggleDiscoverable}
        >
          <UiIcon name="radio" size={15} />
          {#if btStatus && btStatus.adapter.discoverable && btStatus.adapter.discoverable_remaining_secs > 0}
            <span class="tnum">停止发现 · {btStatus.adapter.discoverable_remaining_secs} s</span>
          {:else if btStatus?.adapter.discoverable}
            <span>关闭可见</span>
          {:else}
            <span>开放蓝牙发现 · 120 s</span>
          {/if}
        </button>

        <button
          type="button"
          class="btn btn-secondary"
          data-testid="bt-open-settings-btn"
          title="在 Windows 中完成配对，开启手机的「媒体音频」，然后在下方连接该音源。"
          onclick={handleOpenSystemBluetooth}
        >
          <UiIcon name="external-link" size={15} />
          <span>Windows 蓝牙配对</span>
        </button>

        {#if btStatus?.connected_device_id}
          <button
            type="button"
            class="btn btn-secondary ml-auto"
            disabled={controlsLocked || Boolean(pendingOp)}
            data-testid="bt-reconnect-stream-btn"
            title="断开并重新连接当前音源，期间声音会短暂中断"
            onclick={() => handleConnection(btStatus?.connected_device_id ?? "", "reload")}
          >
            <UiIcon name="refresh" size={15} />
            <span>{reconnectingStream ? "重载中…" : "重载音频"}</span>
          </button>
        {/if}
      </div>
    </section>

    <section class="card" data-testid="bt-devices-card">
      <div class="entry">
        <h3>已配对音频源设备</h3>
        <span class="tnum">{btStatus?.devices.length ?? 0} 台</span>
        {@render hint("如何连接音源", pairingHint)}
        <button
          type="button"
          class="btn btn-secondary ml-auto"
          disabled={controlsLocked}
          data-testid="bt-refresh-btn"
          title="重新枚举已配对的蓝牙音频源设备。刚完成配对的设备未出现时可点击刷新。"
          onclick={handleRefresh}
        >
          <UiIcon name="refresh" size={15} />
          刷新设备
        </button>
      </div>
      {#if !btStatus || btStatus.devices.length === 0}
        <div
          class="py-3.5 border-t border-[var(--border-subtle)]"
          style:color="var(--text-secondary)"
        >
          <div class="font-semibold" style:color="var(--text-primary)">尚未发现已配对的蓝牙播放设备</div>
          <ol class="mt-2 space-y-1.5">
            <li class="flex items-start gap-2">
              <span
                class="tnum mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-[length:var(--text-2xs)] font-semibold"
                style:background="var(--color-accent-soft)"
                style:color="var(--color-accent-text)"
              >1</span>
              <span>点击上方「Windows 蓝牙配对」与手机、平板或另一台电脑完成配对。</span>
            </li>
            <li class="flex items-start gap-2">
              <span
                class="tnum mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-[length:var(--text-2xs)] font-semibold"
                style:background="var(--color-accent-soft)"
                style:color="var(--color-accent-text)"
              >2</span>
              <span>配对后开启上方「虚拟蓝牙音频接收」开关，点击设备右侧「连接」即可开始播放。</span>
            </li>
            <li class="flex items-start gap-2">
              <span
                class="tnum mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-[length:var(--text-2xs)] font-semibold"
                style:background="var(--color-accent-soft)"
                style:color="var(--color-accent-text)"
              >3</span>
              <span>手机建议保留默认设备类别。若误触发驾驶模式，请查看下方高级设置。</span>
            </li>
          </ol>
        </div>
      {:else}
        {#each btStatus.devices as dev (dev.id)}
          {@const isConnected = dev.state === "connected"}
          {@const isConnecting =
            dev.state === "connecting" || (pendingOp?.id === dev.id && pendingOp.kind === "connect")}
          {@const isDisconnecting = pendingOp?.id === dev.id && pendingOp.kind === "disconnect"}
          {@const devIcon = /switch|steam|deck|xbox|ps5|controller/i.test(dev.name) ? "gamepad" : "smartphone"}
          <div class="entry" data-testid="bt-device-row">
            <div class="glyph" class:connected={isConnected}><UiIcon name={devIcon} size={18} /></div>
            <div class="min-w-0 flex-1">
              <div class="line">
                <h3 class="truncate" title={dev.name}>{dev.name}</h3>
                {#if isDisconnecting}
                  <span class="status">断开中…</span>
                {:else if isConnected}
                  <span class="status success">已连接</span>
                {:else if isConnecting}
                  <span class="status accent">连接中…</span>
                {:else if dev.state === "ready"}
                  <span class="status">就绪</span>
                {:else if dev.state === "error"}
                  <span class="status danger">异常</span>
                {:else}
                  <span class="status">未激活</span>
                {/if}
                {#if dev.is_last_connected && !isConnected}
                  <span class="status">上次连接</span>
                {/if}
              </div>
              {#if dev.last_error && dev.last_error !== banner?.text && dev.last_error !== dismissedError && dev.last_error !== btStatus.adapter.adapter_error}
                <p class="danger mt-1 break-words">{dev.last_error}</p>
              {/if}
            </div>

            {#if isConnected || isConnecting}
              <button
                type="button"
                class="btn btn-secondary min-w-[72px] shrink-0"
                disabled={controlsLocked || isDisconnecting}
                title={isConnected ? "仅断开当前音源，保留设备配对记录。" : "取消本次连接。"}
                onclick={() => handleConnection(dev.id, "disconnect")}
              >
                {isDisconnecting ? "断开中…" : isConnected ? "断开" : "取消"}
              </button>
            {:else}
              <button
                type="button"
                class="btn btn-secondary min-w-[72px] shrink-0"
                disabled={controlsLocked || Boolean(pendingOp) || !btStatus.active || !dev.is_enabled}
                title={connectedId ? `连接 ${dev.name} 将断开当前音源。` : pairingHint}
                onclick={() => handleConnection(dev.id, "connect")}
              >
                连接
              </button>
            {/if}
          </div>
        {/each}
      {/if}
    </section>

    <section class="card">
      <div class="entry justify-between">
        <div>
          <h3>激活时自动开放配对发现</h3>
          <p class="mt-1">允许新设备在 120 秒内发现本机</p>
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={settings.bt_sink_auto_discover}
          aria-label="激活时自动开放配对发现"
          title="每次开启蓝牙接收时，电脑会在 120 秒内允许新设备搜索。关闭后仍可手动开放发现。"
          class="swx swx-lg"
          disabled={prefBusy || codBusy}
          data-testid="bt-auto-discover-switch"
          onclick={() => handleTogglePreference("auto_discover")}
        ></button>
      </div>
      <div class="entry justify-between">
        <h3>激活时自动重连上次设备</h3>
        <button
          type="button"
          role="switch"
          aria-checked={settings.bt_sink_auto_reconnect}
          aria-label="激活时自动重连上次设备"
          title="下次开启接收时，优先尝试最近一次成功连接的蓝牙音源。"
          class="swx swx-lg"
          disabled={prefBusy || codBusy}
          data-testid="bt-auto-reconnect-switch"
          onclick={() => handleTogglePreference("auto_reconnect")}
        ></button>
      </div>
      <div data-testid="bt-cod-card" class="advanced">
        <button
          type="button"
          class="entry w-full cursor-pointer text-left"
          title={`手机误将电脑识别为车载设备时，展开检查蓝牙设备类别。当前对外身份：${btStatus?.cod.live_cod_label ?? "未读取"}`}
          aria-expanded={codExpanded}
          data-testid="bt-cod-toggle"
          onclick={() => (codExpanded = !codExpanded)}
        >
          <span class="mr-auto">
            <strong class="block">高级选项</strong>
            <span class="mt-1 block">蓝牙设备类别与驾驶模式排查</span>
          </span>
          {#if btStatus?.cod.pending_reload}
            <span class="warning">待重载适配器或重启生效</span>
          {:else if btStatus && btStatus.cod.configured_preset !== "default"}
            <span class="accent">已启用伪装</span>
          {/if}
          <UiIcon name="chevron-down" size={15} />
        </button>

        {#if codExpanded}
          <div class="advanced-details">
            <p>若手机误入驾驶模式，请先在手机蓝牙或驾驶模式设置中取消车载标记。电脑端建议使用默认类别。</p>
            <div class="flex items-center justify-between gap-3">
              <div class="line shrink-0">
                <h3>设备类别</h3>
                {@render hint("设备类别码", codTechTooltip, "bt-cod-tech-tooltip")}
              </div>
              <div class="device-selector">
                <SelectMenu
                  options={codOptions}
                  value={selectedCodPreset}
                  disabled={codBusy}
                  ariaLabel="蓝牙设备类别预设"
                  testId="bt-cod-select"
                  onSelect={(value) => (selectedCodPreset = value as CodProfilePreset)}
                />
              </div>
            </div>
            <AlertBanner
              kind="info"
              variant="notice"
              text="重载适配器会中断本机所有蓝牙连接。更改类别后若手机仍显示旧身份，可在两端删除旧配对记录后重新配对。"
            />

            <div class="flex flex-wrap items-center justify-between gap-2 pt-0.5">
              <div class="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  class="btn btn-primary"
                  disabled={codBusy}
                  title="应用所选类别并重载蓝牙适配器。已连接的蓝牙键盘、鼠标和耳机也会短暂断开。"
                  data-testid="bt-cod-apply-reload"
                  onclick={() => handleApplyCod(selectedCodPreset, true)}
                >
                  {codBusy ? "重载中…" : "写入并重载适配器"}
                </button>
                <button
                  type="button"
                  class="btn btn-secondary"
                  disabled={codBusy}
                  title="先保存设备类别，等下次重启电脑时再应用。"
                  data-testid="bt-cod-apply-reboot"
                  onclick={() => handleApplyCod(selectedCodPreset, false)}
                >
                  {codBusy ? "应用中…" : "仅写入，重启生效"}
                </button>
              </div>

              {#if !adapterUsable || btStatus?.cod.has_backup || (btStatus && btStatus.cod.configured_preset !== "default")}
                <div class="flex flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    class="btn btn-secondary"
                    disabled={codBusy}
                    title="遇到蓝牙异常时恢复适配器并重新加载。"
                    data-testid="bt-cod-recover-btn"
                    onclick={handleRecoverAdapter}
                  >
                    恢复适配器
                  </button>
                  {#if btStatus?.cod.has_backup || (btStatus && btStatus.cod.configured_preset !== "default")}
                    <button
                      type="button"
                      class="btn btn-ghost"
                      disabled={codBusy}
                      title="恢复 Windows 原有的蓝牙设备类别，所有蓝牙连接会短暂中断。"
                      data-testid="bt-cod-restore-btn"
                      onclick={() => handleApplyCod("default", true)}
                    >
                      还原默认并重载
                    </button>
                  {/if}
                </div>
              {/if}
            </div>
          </div>
        {/if}
      </div>
    </section>
  </ScrollFadeArea>
</div>

<style>
  .card {
    --row-gap: 10px;
    padding-inline: 18px;
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }
  .entry, .line {
    display: flex;
    align-items: center;
    min-width: 0;
    gap: var(--row-gap);
  }
  .entry, .stream {
    padding-block: 14px;
    min-height: 56px;
  }
  .card > :not(:first-child), .output-details, .advanced-details {
    border-top: 1px solid var(--border-default);
  }
  .card h2, .card h3, .card strong {
    color: var(--text-primary);
    font-size: var(--text-base);
    font-weight: 600;
  }
  .card h2 { font-size: 15px; }
  .broadcast { min-height: 24px; }
  .card .btn:not(.btn-xs) {
    font-size: var(--text-sm);
    gap: 6px;
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }
  .glyph {
    display: grid;
    width: 36px;
    height: 36px;
    place-items: center;
    flex-shrink: 0;
    background: var(--surface-control);
    border-radius: 50%;
  }
  .glyph.bluetooth {
    color: var(--color-accent-text);
    background: var(--color-accent-soft);
  }
  .glyph.connected {
    color: var(--color-success-text);
    background: var(--color-success-soft);
  }
  .status.success { color: var(--color-success-text); }
  .status.success::before {
    content: "";
    height: 6px;
    width: 6px;
    background: currentColor;
    border-radius: 50%;
  }
  .warning { color: var(--color-warning-text); }
  .danger { color: var(--color-danger-text); }
  .link, .hint {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    white-space: nowrap;
    cursor: pointer;
    border-radius: var(--radius-xs);
  }
  .hint {
    flex: none;
    width: 20px;
    height: 20px;
    color: var(--text-tertiary);
    cursor: help;
  }
  .output {
    min-width: 0;
    min-height: 25px;
    max-width: 55%;
  }
  .accent, .link:hover, .hint:is(:hover, :focus-visible), .output[aria-expanded="true"] {
    color: var(--color-accent-text);
  }
  button[aria-expanded="true"] > :global(svg) { transform: rotate(180deg); }
  .meter > :global(div) { gap: var(--row-gap); }
  .meter :global(.btn-icon) { width: 36px; height: 30px; }
  .meter :global(svg) { width: 16px; height: 16px; }
  .meter :global(.tnum) { font-size: var(--text-base); }
  .output-details, .advanced-details {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-top: 14px;
  }
  .output-details { margin-top: 14px; }
  .output-details .entry {
    justify-content: space-between;
    min-height: 0;
    padding: 0;
  }
  .advanced-details { padding-bottom: 14px; }
  .device-selector {
    min-width: 0;
    width: min(58%, 360px);
  }
  @media (max-width: 720px) {
    .card {
      --row-gap: 8px;
      padding-inline: 14px;
    }
    .card .btn:not(.btn-xs) { padding-inline: 9px; }
  }
</style>
