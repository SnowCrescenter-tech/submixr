<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import { api, type AppRow, type PhysicalDevice } from "../../lib/api";
  import { outputOptions, snapshotOutputs, validateSelection } from "../../lib/domain/outputSelection";
  import { toast } from "../../lib/toast";
  import { splitDeviceName } from "../../lib/utils/format";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import DeviceIcon from "../icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";

  interface Props {
    app: AppRow;
    outputs: PhysicalDevice[];
    onAppPatched: (updated: AppRow | null) => void;
    onClose: () => void;
  }

  let { app, outputs, onAppPatched, onClose }: Props = $props();
  const idPrefix = $props.id();
  let dialog: HTMLDialogElement;
  let busy = $state(false);
  let error = $state("");
  let destroyed = false;
  const original = untrack(() => snapshotOutputs(app));
  let selected = $state([...original.ids]);
  const draftNames = new Map<string, string>();
  const options = $derived.by(() => {
    const rows = outputOptions(app, outputs);
    // 草稿中新选的设备断开后仍保留一行，允许取消它而无需丢弃整份草稿。
    for (const id of selected) {
      if (!rows.some((row) => row.id === id)) {
        rows.push({ id, name: draftNames.get(id) ?? id, online: false, isDefault: false });
      }
    }
    return rows;
  });
  const changed = $derived(selected.length !== original.ids.length ||
    original.ids.some((id) => !selected.includes(id)));
  const issue = $derived(validateSelection(app, original, selected, outputs));

  onMount(() => {
    if (dialog && !dialog.open) {
      dialog.showModal();
    }
  });

  onDestroy(() => {
    destroyed = true;
  });

  function toggle(id: string, name: string) {
    if (busy) return;
    error = "";
    if (selected.includes(id)) selected = selected.filter((item) => item !== id);
    else {
      draftNames.set(id, name);
      selected = [...selected, id];
    }
  }

  async function apply() {
    if (busy || !changed || issue) return;
    busy = true;
    error = "";
    try {
      // 取消后重新勾选不应改变原有目标的主次顺序，新设备按选择顺序追加。
      const ids = [
        ...original.ids.filter((id) => selected.includes(id)),
        ...selected.filter((id) => !original.ids.includes(id)),
      ];
      const updated = await api.setAppCustomRoute(app.exe_name, app.pid, ids, original.ids);
      dialog?.close();
      onAppPatched(updated);
    } catch (e) {
      const msg = String(e);
      if (destroyed) {
        toast.error(`切换输出设备失败：${msg}`);
      } else {
        error = msg;
      }
    } finally {
      busy = false;
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={dialog}
  class="card m-auto w-[396px] max-w-[90%]"
  aria-labelledby="{idPrefix}-title"
  data-testid="grid-output-picker"
  onclose={onClose}
  oncancel={(event) => { if (busy) event.preventDefault(); }}
  onpointerdown={(event) => {
    // 仅当按压起点直接落在 dialog 背景遮罩上时关闭，内部框选拖出不会触发误关
    if (!busy && event.target === dialog) {
      dialog.close();
    }
  }}
>
  <div class="flex max-h-[90vh] flex-col gap-3 p-4">
    <div class="flex shrink-0 items-center gap-2.5">
      <AppAvatarBadge displayName={app.display_name} iconDataUrl={app.icon_data_url} size="xs" />
      <h2 id="{idPrefix}-title" class="flex min-w-0 items-center gap-2" title={app.display_name}>
        <span class="truncate font-semibold">{app.display_name}</span>
        <span class="shrink-0 text-[length:var(--text-sm)]" style:color="var(--text-secondary)">· 输出设备</span>
      </h2>
    </div>
    <div class="picker-list min-h-0 overflow-y-auto">
      {#each options as device (device.id)}
        {@const name = splitDeviceName(device.name)}
        {@const isChecked = selected.includes(device.id)}
        <label
          class="picker-row"
          class:picker-row-selected={isChecked}
          class:picker-row-offline={!device.online}
          title={device.name}
          data-testid="grid-output-option"
        >
          <input
            class="cbx"
            type="checkbox"
            value={device.id}
            checked={isChecked}
            disabled={busy}
            onchange={() => toggle(device.id, device.name)}
          />
          <DeviceIcon kind={inferDeviceKind(device.name)} size={17} />
          <span class="min-w-0 flex-1">
            <span class="block truncate text-[length:var(--text-base)] font-semibold">{name.primary}</span>
            {#if name.detail}
              <span class="block truncate text-[length:var(--text-sm)]" style:color="var(--text-secondary)">
                {name.detail}
              </span>
            {/if}
          </span>
          {#if !device.online}
            <span class="chip chip-warning shrink-0">已断开</span>
          {:else if device.isDefault}
            <span class="chip chip-neutral shrink-0">系统默认</span>
          {/if}
        </label>
      {:else}
        <p class="py-3 text-center text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          暂未检测到可用输出设备，请接入音箱或耳机后重试。
        </p>
      {/each}
    </div>
    {#if error || issue}
      <p role="alert" class="max-h-20 shrink-0 overflow-y-auto break-words text-[length:var(--text-xs)]" style:color="var(--color-danger-text)">
        {error || issue}
      </p>
    {/if}
    <div class="flex shrink-0 items-center gap-2.5">
      <span class="tnum mr-auto text-[length:var(--text-sm)]" style:color="var(--text-secondary)" aria-live="polite">
        {selected.length ? `已选 ${selected.length} 台` : "跟随系统默认"}
      </span>
      <button type="button" class="btn btn-secondary" disabled={busy} onclick={() => dialog.close()}>取消</button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="grid-output-apply"
        disabled={busy || !changed || !!issue}
        onclick={apply}
      >
        {busy ? "应用中…" : "应用"}
      </button>
    </div>
  </div>
</dialog>

<style>
  dialog {
    color: var(--text-primary);
    background: var(--surface-card);
    border-color: var(--border-float);
    box-shadow: var(--shadow-float);
  }

  h2 {
    font-size: calc(var(--text-base) + 3px);
  }

  .picker-list {
    border-block: 1px solid var(--border-default);
    overscroll-behavior: contain;
  }
  .picker-row {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-height: 58px;
    padding: 7px 4px;
    cursor: pointer;
    transition: background-color var(--dur-instant) var(--ease-out-expo);
  }
  .picker-row + .picker-row {
    border-top: 1px solid var(--border-default);
  }
  .picker-row:hover,
  .picker-row:focus-within {
    background: var(--surface-inset-hover);
  }
  .picker-row .cbx {
    width: 16px;
    height: 16px;
    border-color: var(--text-tertiary);
  }
  .picker-row-selected .cbx {
    border-color: var(--color-accent);
  }
  .picker-row-selected :global(svg) {
    color: var(--color-accent-text);
  }
  .picker-row-offline .cbx:checked {
    background: var(--msl-thumb-core-secondary);
    border-color: var(--msl-thumb-core-secondary);
  }
  .btn {
    min-width: 66px;
    font-size: var(--text-sm);
  }
</style>
