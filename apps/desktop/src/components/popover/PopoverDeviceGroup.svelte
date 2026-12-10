<script lang="ts">
  /**
   * 托盘左键浮窗中的单个活跃输出设备分组卡片：
   * 顶部展示设备主音量与静音控制，下方凹面槽展示该设备上活跃应用的独立音量与 60fps 实时电平条。
   */
  import type { PopoverDeviceGroup } from "../../lib/api";
  import { shortDeviceName } from "../../lib/utils/format";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import VolumeMeterRow from "../common/VolumeMeterRow.svelte";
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

  <div class="mt-2">
    <VolumeMeterRow
      source={focused ? "output" : "none"}
      value={group.volume}
      muted={group.muted}
      disabled={busy}
      tone="output"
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

  {#if !collapsed}
    {#if group.apps.length > 0}
      <div
        class="surface-well mt-2 flex flex-col gap-1.5 rounded-xl p-2"
        data-testid="popover-device-apps"
      >
        {#each group.apps as app (app.exe_name + ":" + app.hash)}
          <div class="flex flex-col gap-1" data-testid="popover-app-row">
            <div class="flex items-center justify-between gap-2">
              <button
                type="button"
                class="group flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left"
                title="点击打开多媒体控制调整此应用的多设备输出"
                onclick={onOpenAppsWorkspace}
              >
                <AppAvatarBadge
                  displayName={app.display_name}
                  iconDataUrl={app.icon_data_url}
                  active={app.active}
                  size="xs"
                />
                <span
                  class="truncate text-[length:var(--text-xs)] font-medium transition-colors group-hover:text-[var(--color-accent-text)]"
                  style:color="var(--text-primary)"
                >
                  {app.display_name}
                </span>
              </button>

              <div class="flex shrink-0 items-center gap-1">
                {#if app.multi_out}
                  <span
                    class="chip chip-accent"
                    title={`正在同时输出至 ${app.effective_targets.length} 台设备`}
                  >
                    {app.effective_targets.length} 路
                  </span>
                {:else if app.route_mode === "single"}
                  <span class="chip chip-neutral">定向</span>
                {/if}
              </div>
            </div>

            <VolumeMeterRow
              source={{ session: app.hash }}
              value={app.session_volume}
              muted={app.session_muted}
              tone="output"
              compact={true}
              small={true}
              labelSecondary={true}
              ariaLabel={`${app.display_name} 应用音量`}
              muteTitle={app.session_muted ? `取消静音 ${app.display_name}` : `静音 ${app.display_name}`}
              muteAriaLabel={app.session_muted ? `取消静音 ${app.display_name}` : `静音 ${app.display_name}`}
              onToggleMute={() => onToggleAppMute(app.hash, !app.session_muted)}
              onInput={(v) => onAppVolumeInput(app.hash, v)}
            />
          </div>
        {/each}
      </div>
    {:else if group.is_default}
      <div
        class="surface-well mt-2 rounded-xl px-2.5 py-2 text-center text-[length:var(--text-2xs)]"
        style:color="var(--text-tertiary)"
      >
        当前暂无活跃音频应用
      </div>
    {/if}
  {/if}
</section>
