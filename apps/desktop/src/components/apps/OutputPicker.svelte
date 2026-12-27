<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import { api, type AppRow, type PhysicalDevice } from "../../lib/api";
  import { outputOptions, snapshotOutputs, validateSelection } from "../../lib/domain/outputSelection";
  import { toast } from "../../lib/toast";
  import { splitDeviceName } from "../../lib/utils/format";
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
  class="card m-auto w-[388px] max-w-[90%]"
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
    <h2 id="{idPrefix}-title" class="truncate text-[length:var(--text-base)] font-semibold" title={app.display_name}>
      {app.display_name} · 输出设备
    </h2>
    <div class="min-h-0 overflow-y-auto">
      {#each options as device (device.id)}
        {@const name = splitDeviceName(device.name)}
        {@const isChecked = selected.includes(device.id)}
        <label
          class="picker-row"
          class:picker-row-selected={isChecked}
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
          <DeviceIcon kind={inferDeviceKind(device.name)} size={15} />
          <span class="min-w-0 flex-1">
            <span class="block truncate text-[length:var(--text-sm)] font-medium">{name.primary}</span>
            {#if name.detail}
              <span class="block truncate text-[length:var(--text-2xs)]" style:color="var(--text-secondary)">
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
    <div class="flex items-center gap-2">
      <span class="tnum mr-auto text-[length:var(--text-xs)]" style:color="var(--text-secondary)" aria-live="polite">
        {selected.length ? `已选 ${selected.length} 台` : "未勾选时跟随系统默认"}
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
    background: var(--surface-float);
    border-color: var(--border-float);
    box-shadow: var(--shadow-float);
  }
  .picker-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: var(--space-3);
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-out-expo),
      border-color var(--dur-instant) var(--ease-out-expo);
  }
  .picker-row + .picker-row {
    margin-top: 2px;
  }
  .picker-row:hover,
  .picker-row:focus-within {
    background: var(--surface-inset-hover);
    border-color: var(--border-subtle);
  }
  .picker-row-selected,
  .picker-row-selected:hover {
    background: var(--row-selected-bg);
    border-color: var(--row-selected-border);
  }
</style>
