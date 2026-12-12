<script lang="ts">
  /**
   * 托盘左键浮窗中的单个输出设备分组卡片：
   * 顶部展示设备图标、名称、设为默认与主音量滑块；
   * 下方凹面槽采用极简紧凑单行（应用 Logo + 静音按钮 + 60fps 实时响度音量条 + 百分比），不显示冗长应用名。
   */
  import type { PopoverDeviceGroup } from "../../lib/api";
  import { shortDeviceName } from "../../lib/utils/format";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
  import MeterSlider from "../MeterSlider.svelte";
  import DeviceIcon from "../icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    group: PopoverDeviceGroup;
    focused: boolean;
    canSetDefault: boolean;
    busy: boolean;
    onFocusDevice: (endpointId: string) => void;
    onSetDefault: (endpointId: string) => void;
    onDeviceVolumeInput: (endpointId: string, value: number) => void;
    onDeviceVolumeCommit: (endpointId: string, value: number) => void;
    onToggleDeviceMute: (endpointId: string) => void;
    onAppVolumeInput: (hash: number, value: number) => void;
    onToggleAppMute: (hash: number, muted: boolean) => void;
    onOpenAppsWorkspace: () => void;
    onLayoutChanged?: () => void;
  }

  let {
    group,
    focused,
    canSetDefault,
    busy,
    onFocusDevice,
    onSetDefault,
    onDeviceVolumeInput,
    onDeviceVolumeCommit,
    onToggleDeviceMute,
    onAppVolumeInput,
    onToggleAppMute,
    onOpenAppsWorkspace,
    onLayoutChanged,
  }: Props = $props();

  let collapsed = $state(false);

  const deviceKind = $derived(inferDeviceKind(group.friendly_name));
  const shortName = $derived(shortDeviceName(group.friendly_name));

  function toggleCollapsed() {
    collapsed = !collapsed;
    onLayoutChanged?.();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  class="card p-2.5"
  data-testid="popover-device-group"
  onmouseenter={() => onFocusDevice(group.endpoint_id)}
>
  <div class="flex items-center justify-between gap-2">
    <div class="flex min-w-0 flex-1 items-center gap-2">
      <div
        class="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg"
        style:background={group.is_default ? "var(--color-accent-soft)" : "var(--surface-inset)"}
        style:color={group.is_default ? "var(--color-accent-text)" : "var(--text-secondary)"}
      >
        <DeviceIcon kind={deviceKind} size={15} />
      </div>
      <div class="min-w-0 flex-1">
        <div class="flex items-center gap-1.5">
          <span
            class="truncate text-[length:var(--text-sm)] font-semibold"
            style:color="var(--text-primary)"
            title={group.friendly_name}
          >
            {shortName}
          </span>
          {#if group.is_default}
            <span class="chip chip-accent shrink-0">默认</span>
          {/if}
        </div>
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-1">
      {#if !group.is_default && canSetDefault}
        <button
          type="button"
          class="btn btn-ghost btn-xs px-1.5"
          disabled={busy}
          title="将此设备设为系统默认播放设备"
          onclick={() => onSetDefault(group.endpoint_id)}
        >
          设为默认
        </button>
      {/if}

      {#if group.apps.length > 0}
        <button
          type="button"
          class="btn btn-ghost btn-icon h-6 w-6"
          aria-expanded={!collapsed}
          aria-label={collapsed ? "展开应用音量列表" : "收起应用音量列表"}
          title={collapsed ? `展开 ${group.apps.length} 个应用` : "收起应用列表"}
          onclick={toggleCollapsed}
        >
          <UiIcon name={collapsed ? "chevron-down" : "chevron-up"} size={12} />
        </button>
      {/if}
    </div>
  </div>

  <div class="mt-1.5">
    <VolumeMeterRow
      source={focused ? "output" : "none"}
      value={group.volume}
      muted={group.muted}
      disabled={busy}
      tone="output"
      compact={true}
      ariaLabel={`${shortName} 主音量`}
      testId={group.is_default ? "popover-default-out-meter" : undefined}
      muteTitle={group.muted ? "取消设备静音" : "静音此设备"}
      muteAriaLabel={group.muted ? `取消静音 ${shortName}` : `静音 ${shortName}`}
      onToggleMute={() => onToggleDeviceMute(group.endpoint_id)}
      onInput={(v) => {
        onFocusDevice(group.endpoint_id);
        onDeviceVolumeInput(group.endpoint_id, v);
      }}
      onCommit={(v) => onDeviceVolumeCommit(group.endpoint_id, v)}
    />
  </div>

  {#if !collapsed && group.apps.length > 0}
    <div
      class="surface-well mt-2 flex flex-col gap-1.5 rounded-xl px-2 py-1.5"
      data-testid="popover-device-apps"
    >
      {#each group.apps as app (app.exe_name + ":" + app.hash)}
        {@const appTooltip = app.multi_out
          ? `${app.display_name}（同时输出至 ${app.effective_targets.length} 台设备 · 点击打开多媒体控制）`
          : app.route_mode === "single"
            ? `${app.display_name}（定向输出 · 点击打开多媒体控制）`
            : `${app.display_name}（点击打开多媒体控制）`}
        <div class="flex items-center gap-1.5" data-testid="popover-app-row">
          <button
            type="button"
            class="relative shrink-0 cursor-pointer rounded-md transition-transform active:scale-95"
            title={appTooltip}
            aria-label={appTooltip}
            onclick={onOpenAppsWorkspace}
          >
            <AppAvatarBadge
              displayName={app.display_name}
              iconDataUrl={app.icon_data_url}
              active={app.active}
              size="xs"
            />
            {#if app.multi_out}
              <span
                class="tnum pointer-events-none absolute -top-1 -right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-0.5 text-[9px] font-bold leading-none"
                style:background="var(--color-accent-fill)"
                style:color="var(--text-on-accent)"
              >
                {app.effective_targets.length}
              </span>
            {/if}
          </button>

          <button
            type="button"
            class="btn btn-secondary btn-icon h-[22px] w-[22px] shrink-0"
            class:mute-active={app.session_muted}
            title={app.session_muted ? `取消静音 ${app.display_name}` : `静音 ${app.display_name}`}
            aria-label={app.session_muted ? `取消静音 ${app.display_name}` : `静音 ${app.display_name}`}
            onclick={() => onToggleAppMute(app.hash, !app.session_muted)}
          >
            <UiIcon name={app.session_muted ? "volume-off" : "volume-on"} size={11} />
          </button>

          <div class="min-w-0 flex-1">
            <MeterSlider
              source={{ session: app.hash }}
              value={app.session_volume}
              muted={app.session_muted}
              tone="output"
              compact={true}
              ariaLabel={`${app.display_name} 应用音量`}
              onInput={(v) => onAppVolumeInput(app.hash, v)}
            />
          </div>

          <span
            class="tnum w-8 shrink-0 text-right text-[length:var(--text-2xs)] font-medium"
            style:color={app.session_muted ? "var(--color-danger-text)" : "var(--text-secondary)"}
          >
            {app.session_muted ? "静音" : `${Math.round(app.session_volume * 100)}%`}
          </span>
        </div>
      {/each}
    </div>
  {/if}
</section>
