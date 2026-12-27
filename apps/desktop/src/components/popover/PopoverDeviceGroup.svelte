<script lang="ts">
  /**
   * 托盘左键浮窗中的单个输出设备分组卡片：
   * 顶部展示设备图标、名称、右侧默认状态/悬停切换按钮与分级主音量滑块；
   * 下方子应用区采用紧凑双行（滑块正上方 11px 应用名 + 实时响度滑块），支持父设备静音联动。
   */
  import type { PopoverDeviceGroup } from "../../lib/api";
  import { splitDeviceName } from "../../lib/utils/format";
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
    onAppVolumeCommit: (hash: number, value: number) => void;
    onBranchVolume: (exe: string, endpoint: string, value: number, commit: boolean) => void;
    onBranchMute: (exe: string, endpoint: string, muted: boolean) => void;
    onToggleAppMute: (hash: number, muted: boolean) => void;
    onOpenAppsWorkspace: (exeName?: string, bluetooth?: boolean) => void;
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
    onAppVolumeCommit,
    onBranchVolume,
    onBranchMute,
    onToggleAppMute,
    onOpenAppsWorkspace,
    onLayoutChanged,
  }: Props = $props();

  let collapsed = $state(false);

  const deviceKind = $derived(inferDeviceKind(group.friendly_name));
  const fullName = $derived(group.friendly_name);
  const nameParts = $derived(splitDeviceName(group.friendly_name));

  function toggleCollapsed() {
    collapsed = !collapsed;
    onLayoutChanged?.();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  class="device-group-card card relative overflow-hidden p-2.5"
  class:device-group-default={group.is_default}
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
        <div
          class="truncate text-[length:var(--text-xs)] font-semibold leading-snug"
          style:color="var(--text-primary)"
          title={fullName}
        >
          {nameParts.primary}
        </div>
        {#if nameParts.detail}
          <div
            class="truncate text-[length:var(--text-2xs)] leading-tight"
            style:color="var(--text-tertiary)"
            title={fullName}
          >
            {nameParts.detail}
          </div>
        {/if}
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-1">
      {#if group.is_default}
        <span class="chip chip-accent shrink-0">默认</span>
      {:else if canSetDefault}
        <button
          type="button"
          class="device-set-default-btn btn btn-secondary btn-xs"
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

  <div class="mt-2">
    <VolumeMeterRow
      source={focused ? "output" : "none"}
      value={group.volume}
      muted={group.muted}
      disabled={busy}
      tone="output"
      tier={group.is_default ? "primary" : "secondary"}
      compact={false}
      labelSecondary={!group.is_default}
      ariaLabel={`${fullName} 主音量`}
      testId={group.is_default ? "popover-default-out-meter" : undefined}
      muteTitle={group.muted ? "取消设备静音" : "静音此设备"}
      muteAriaLabel={group.muted ? `取消静音 ${fullName}` : `静音 ${fullName}`}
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
      class="device-apps-list mt-2 flex flex-col gap-1.5 border-t pt-2"
      style:border-color="var(--border-subtle)"
      data-testid="popover-device-apps"
    >
      {#each group.apps as app (app.exe_name + ":" + app.hash)}
        {@const branch = app.effective_targets.find((t) => t.endpoint_id === group.endpoint_id && t.independent)}
        {@const scope = branch ? "分路音量" : app.is_bluetooth ? "蓝牙音源" : "应用总音量"}
        {@const volume = branch?.gain ?? app.session_volume}
        {@const muted = branch ? Boolean(branch.muted) : app.session_muted}
        {@const hint = branch ? `只调整「${nameParts.primary}」上的输出` : app.is_bluetooth
          ? "只调整当前蓝牙音源" : "调整或静音整个应用，可能影响其他设备"}
        {@const action = `${muted ? "取消静音" : "静音"} ${app.display_name} · ${scope}（${hint}）`}
        {@const appTooltip = app.is_bluetooth
          ? `${app.display_name}（点击管理蓝牙接收）`
          : app.multi_out
            ? `${app.display_name}（同时输出至 ${app.effective_targets.length} 台设备 · 点击配置路由）`
            : app.route_mode === "single"
              ? `${app.display_name}（定向输出 · 点击配置路由）`
              : `${app.display_name}（点击配置输出设备）`}
        <div class="flex items-center gap-1.5" data-testid="popover-app-row" data-app={app.exe_name} data-scope={branch ? "branch" : app.is_bluetooth ? "bluetooth" : "session"}>
          <button
            type="button"
            class="relative flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-md transition-transform duration-120 active:scale-[0.97]"
            title={appTooltip}
            aria-label={appTooltip}
            onclick={() => onOpenAppsWorkspace(app.exe_name, app.is_bluetooth)}
          >
            {#if app.is_bluetooth}
              <span class="flex h-6 w-6 items-center justify-center rounded-md" style:background="var(--color-accent-soft)" style:color="var(--color-accent-text)">
                <UiIcon name="bluetooth" size={14} />
              </span>
            {:else}
              <AppAvatarBadge
                displayName={app.display_name}
                iconDataUrl={app.icon_data_url}
                active={app.active}
                muted={app.session_muted || muted}
                size="xs"
              />
            {/if}
          </button>

          <button
            type="button"
            class="btn btn-ghost btn-icon h-7 w-7 shrink-0"
            class:mute-active={muted}
            title={action}
            aria-label={action}
            aria-pressed={muted}
            onclick={() => branch ? onBranchMute(app.exe_name, branch.endpoint_id, !muted) : onToggleAppMute(app.hash, !muted)}
          >
            <UiIcon name={muted ? "volume-off" : "volume-on"} size={13} />
          </button>

          <div class="flex min-w-0 flex-1 flex-col gap-0.5">
            <div class="flex items-center justify-between gap-1.5 text-[length:var(--text-2xs)] leading-none">
              <span class="truncate font-medium" style:color="var(--text-secondary)" title={appTooltip}>
                {app.display_name}
              </span>
              <span class="shrink-0" style:color="var(--text-tertiary)" title={hint}>
                {branch && app.session_muted ? "总静音 · " : ""}{scope}
              </span>
            </div>
            <div class="flex items-center gap-1.5">
              <div class="min-w-0 flex-1" title={hint}>
                <!-- 输出方式发生切换时销毁旧滑块，避免同一次拖动切到另一类控制目标。 -->
                {#key scope}
                  <MeterSlider
                    source={{ session: app.hash }}
                    value={volume}
                    muted={group.muted || app.session_muted || muted}
                    tone="output"
                    tier="app"
                    compact={true}
                    ariaLabel={`${app.display_name} ${scope}（${hint}）`}
                    onInput={(v) => branch ? onBranchVolume(app.exe_name, branch.endpoint_id, v, false) : onAppVolumeInput(app.hash, v)}
                    onCommit={(v) => branch ? onBranchVolume(app.exe_name, branch.endpoint_id, v, true) : onAppVolumeCommit(app.hash, v)}
                  />
                {/key}
              </div>

              <span
                class="tnum w-9 shrink-0 text-right text-[length:var(--text-2xs)] font-medium"
                style:color={muted ? "var(--text-tertiary)" : "var(--text-secondary)"}
              >
                {muted ? "静音" : `${Math.round(Math.max(0, Math.min(1, Number.isFinite(volume) ? volume : 0)) * 100)}%`}
              </span>
            </div>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</section>

<style>
  /* 默认设备左侧 3px 品牌细竖条，不占额外宽度且清晰标识当前系统默认输出 */
  .device-group-default::before {
    content: "";
    position: absolute;
    left: 0;
    top: 8px;
    bottom: 8px;
    width: 3px;
    border-radius: 0 var(--radius-pill) var(--radius-pill) 0;
    background: var(--color-accent);
    pointer-events: none;
  }

  /* 非默认设备始终保持完整对比度可见，悬停/聚焦强化前景层级，告别 opacity 导致对比度降级 */
  .device-set-default-btn {
    color: var(--text-tertiary);
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }

  .device-group-card:hover .device-set-default-btn,
  .device-group-card:focus-within .device-set-default-btn {
    color: var(--text-primary);
    border-color: var(--border-default);
  }

</style>
