<script module lang="ts">
  export type BeginBlacklistEdit = () => {
    add: (name: string) => Promise<boolean>;
    removed: (name: string) => void;
    finish: () => void;
  };
</script>

<script lang="ts">
  import { onMount, tick } from "svelte";
  import { SvelteMap } from "svelte/reactivity";
  import { api, type RunningProcess } from "../../lib/api";
  import AppAvatarBadge from "../common/AppAvatarBadge.svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    entries: string[];
    beginBlacklistEdit: BeginBlacklistEdit;
    onRemove: (exeName: string) => Promise<void>;
    onDismiss: () => void;
  }

  let { entries, beginBlacklistEdit, onRemove, onDismiss }: Props = $props();
  const id = $props.id();
  let edit: ReturnType<BeginBlacklistEdit>;
  let dialog: HTMLDialogElement;
  let search: HTMLInputElement;
  let list: HTMLDivElement;
  let query = $state("");
  let selectedOnly = $state(false);
  let runningOpen = $state(true);
  let otherOpen = $state(true);
  let processes = $state.raw<RunningProcess[]>([]);
  let loading = $state(false);
  let saving = $state(false);
  let error = $state("");

  // 保留原始文件名，按大小写无关的键合并运行进程、已隐藏项和本次手填项。
  const key = (name: string) => name.toLowerCase();
  const changes = new SvelteMap<string, { name: string; add: boolean }>();
  const existing = $derived(new Set(entries.map(key)));
  const selected = $derived.by(() => {
    const result = new Set(existing);
    for (const [k, change] of changes) {
      if (change.add) result.add(k);
      else result.delete(k);
    }
    return result;
  });

  // 进程接口会主动排除已屏蔽的文件，不能把它们误标为正在运行。
  const running = $derived(new Map(processes.map(proc => [key(proc.exe_name), proc])));
  const other = $derived.by(() => {
    const result = new Map<string, string>();
    for (const name of entries) {
      if (!running.has(key(name))) result.set(key(name), name);
    }
    for (const [k, change] of changes) {
      if (!running.has(k)) result.set(k, change.name);
    }
    return result;
  });
  const term = $derived(query.trim().split(/[\\/]/).pop()?.trim() ?? "");
  const needle = $derived(key(term));

  function matches(name: string, label = "") {
    const k = key(name);
    return (!selectedOnly || selected.has(k)) && (k.includes(needle) || key(label).includes(needle));
  }

  const visibleRunning = $derived(processes.filter(proc => matches(proc.exe_name, proc.display_name)));
  const visibleOther = $derived([...other.values()].filter(name => matches(name)));
  const manual = $derived(
    /^[^<>:"/\\|?*\x00-\x1f]+$/.test(term)
      && ![".", "..", ".exe", "submixr.exe", "submixr-desktop.exe"].includes(needle)
      && !running.has(needle) && !other.has(needle)
      && (needle.endsWith(".exe") || (!loading && !selectedOnly && !visibleRunning.length && !visibleOther.length)),
  );

  onMount(() => {
    edit = beginBlacklistEdit();
    dialog.showModal();
    search.focus({ preventScroll: true });
    void refresh();
    return () => edit.finish();
  });

  async function refresh() {
    if (loading || saving) return;
    loading = true;
    error = "";
    try {
      processes = await api.listRunningProcesses();
    } catch (e) {
      error = "无法读取运行进程，" + String(e);
    } finally {
      loading = false;
    }
  }

  function toggle(name: string) {
    if (saving) return;
    const k = key(name);
    const add = !selected.has(k);
    if (existing.has(k) === add) changes.delete(k);
    else changes.set(k, { name, add });
  }

  function resetList() {
    runningOpen = true;
    otherOpen = true;
    list.scrollTop = 0;
  }

  async function addManual() {
    if (!manual || saving) return;
    toggle(term);
    otherOpen = true;
    query = "";
    search.focus();
    // 手动项追加在末尾，只滚动窗口内的列表，避免改变常规页位置。
    await tick();
    if (list) list.scrollTop = list.scrollHeight;
  }

  function handleSearchKey(e: KeyboardEvent) {
    if (e.key !== "Enter" || e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    if (!needle || saving || e.repeat) return;
    if (manual) return addManual();
    const names = [...visibleRunning.map(proc => proc.exe_name), ...visibleOther];
    const target = names.find(name => key(name) === needle) ?? (names.length === 1 ? names[0] : "");
    // 搜索回车只负责添加，移除必须显式取消勾选。
    if (target && !selected.has(key(target))) toggle(target);
  }

  async function apply() {
    if (saving || !changes.size) return;
    // 与后端 AppSettings::sanitize 一致，满额替换时优先腾出位置。
    const limit = 256;
    if (selected.size > limit) {
      error = "黑名单最多可添加 " + limit + " 项，请减少勾选后再试。";
      return;
    }
    const pending = [...changes];
    if (existing.size + pending.filter(([, change]) => change.add).length > limit) {
      pending.sort(([, a], [, b]) => Number(a.add) - Number(b.add));
    }
    saving = true;
    error = "";
    let completed = 0;
    try {
      // 逐项沿用原有路由释放确认与撤销逻辑。中途取消时，只保留未完成的操作供重试。
      for (const [k, { name, add }] of pending) {
        if (!dialog?.open) return;
        if (add && !existing.has(k)) {
          if (!(await edit.add(name))) throw new Error("未隐藏 " + name + "，可取消勾选或重试。");
        } else if (!add && existing.has(k)) {
          await onRemove(name);
          edit.removed(name);
        }
        changes.delete(k);
        completed++;
      }
      dialog.close();
    } catch (e) {
      error = (completed ? "已应用 " + completed + " 项。" : "") + (e instanceof Error ? e.message : String(e));
    } finally {
      saving = false;
      await tick();
      if (dialog?.open) search.focus({ preventScroll: true });
    }
  }

  function dismissOutside(e: PointerEvent) {
    if (saving || e.target !== dialog || e.button !== 0) return;
    const rect = dialog.getBoundingClientRect();
    if (e.clientX < rect.left || e.clientX > rect.right || e.clientY < rect.top || e.clientY > rect.bottom) {
      e.preventDefault();
      dialog.close();
    }
  }
</script>

{#snippet processRow(name: string, proc?: RunningProcess)}
  {@const label = proc?.display_name || name.replace(/\.exe$/i, "")}
  <label class="process-row" title={name}>
    <input
      type="checkbox"
      class="cbx"
      checked={selected.has(key(name))}
      data-testid="checkbox-blacklist-{name}"
      disabled={saving}
      onchange={() => toggle(name)}
    />
    <AppAvatarBadge displayName={label} iconDataUrl={proc?.icon_data_url} active={proc?.is_audio_active} size="xs" />
    <span class="truncate font-semibold">{label}</span>
    <span class="exe truncate">{name}</span>
  </label>
{/snippet}

<dialog
  bind:this={dialog}
  aria-labelledby="{id}-heading"
  aria-describedby="{id}-description"
  data-testid="blacklist-dialog"
  class="card"
  onclose={onDismiss}
  oncancel={e => { if (saving) e.preventDefault(); }}
  onpointerdown={dismissOutside}
>
  <div class="dialog-content">
    <h2 id="{id}-heading">管理软件黑名单</h2>
    <p id="{id}-description">勾选后，应用将从多媒体控制中隐藏，输出恢复为系统默认。</p>
    <div class="flex items-center gap-2.5 py-3">
      <div class="search-field min-w-0 flex-1">
        <span class="search-field-icon" aria-hidden="true"><UiIcon name="search" /></span>
        <input
          bind:this={search}
          type="text"
          maxlength={260}
          class="inpx inpx-search"
          placeholder="搜索运行中的应用或输入 .exe 文件名"
          aria-label="搜索运行中的应用或输入可执行文件名"
          data-testid="input-blacklist-exe"
          disabled={saving}
          bind:value={query}
          oninput={resetList}
          onkeydown={handleSearchKey}
        />
        {#if query}
          <button type="button" class="search-field-clear" aria-label="清空搜索" disabled={saving}
            onclick={() => { query = ""; resetList(); search.focus(); }}>
            <UiIcon name="close" size={12} />
          </button>
        {/if}
      </div>
      <button type="button" class="btn btn-secondary" data-testid="btn-refresh-processes"
        disabled={saving || loading} onclick={refresh}>
        <UiIcon name="refresh" />刷新
      </button>
    </div>
    {#if error}
      <p role="alert" class="notice-danger-text pb-2 break-all">{error}</p>
    {/if}
    <div bind:this={list} class="process-list" data-testid="blacklist-process-list">
      {#if manual}
        <button type="button" class="manual-add" data-testid="btn-manual-add-blacklist" disabled={saving} onclick={addManual}>
          <UiIcon name="plus" /><span class="truncate">添加 {term}</span>
        </button>
      {/if}
      <button type="button" class="group-title" aria-expanded={runningOpen}
        data-testid="blacklist-running-toggle" onclick={() => (runningOpen = !runningOpen)}>
        <UiIcon name={runningOpen ? "chevron-down" : "chevron-right"} />
        正在运行<span class="tnum">{visibleRunning.length}</span>
      </button>
      {#if runningOpen}
        {#each visibleRunning as proc (proc.exe_name)}
          {@render processRow(proc.exe_name, proc)}
        {/each}
      {/if}
      {#if loading}
        <p class="py-3 text-center" role="status">正在读取运行进程…</p>
      {:else if !visibleRunning.length && !visibleOther.length && !manual}
        <p class="py-3 text-center">{selectedOnly ? "没有匹配的已选应用" : "未找到应用，可输入完整的 .exe 文件名。"}</p>
      {/if}
      {#if visibleOther.length}
        <button type="button" class="group-title" aria-expanded={otherOpen} onclick={() => (otherOpen = !otherOpen)}>
          <UiIcon name={otherOpen ? "chevron-down" : "chevron-right"} />
          已屏蔽及手动添加<span class="tnum">{visibleOther.length}</span>
        </button>
        {#if otherOpen}
          {#each visibleOther as name (name)}
            {@render processRow(name)}
          {/each}
        {/if}
      {/if}
    </div>
    <footer class="flex items-center gap-2.5 pt-3">
      <label class="mr-auto flex cursor-pointer items-center gap-2">
        <input type="checkbox" class="cbx" bind:checked={selectedOnly} disabled={saving}
          data-testid="blacklist-selected-only" onchange={resetList} />
        仅看已选 <span class="selected-count tnum" aria-live="polite">{selected.size} 项</span>
      </label>
      <button type="button" class="btn btn-secondary" data-testid="btn-cancel-blacklist"
        disabled={saving} onclick={() => dialog.close()}>取消</button>
      <button type="button" class="btn btn-primary" data-testid="btn-apply-blacklist"
        disabled={!changes.size || saving} onclick={apply}>{saving ? "应用中…" : "应用"}</button>
    </footer>
  </div>
</dialog>

<style>
  dialog {
    width: min(524px, 100vw - 32px);
    max-height: calc(100vh - 32px);
    overscroll-behavior: contain;
    margin: auto;
    padding: 0;
    color: var(--text-primary);
    border-color: var(--border-float);
    box-shadow: var(--shadow-float);
    font-size: var(--text-sm);
  }

  .dialog-content {
    display: flex;
    flex-direction: column;
    height: min(496px, 100vh - 34px);
    padding: 18px 20px 14px;
  }

  h2 {
    font-size: calc(var(--text-base) + 3px);
    line-height: 1.45;
    font-weight: 650;
    margin-bottom: 3px;
  }

  p:not([role="alert"]), footer, .exe, .group-title span {
    color: var(--text-secondary);
  }

  .inpx, .btn { font-size: inherit; height: var(--ctrl-h-lg); }
  .btn { min-width: 84px; gap: 8px; }
  footer .btn { min-width: 72px; height: 34px; }
  footer { border-top: 1px solid var(--border-default); }
  .cbx { width: 16px; height: 16px; }
  .selected-count, .manual-add { color: var(--color-accent-text); }
  p[role="alert"] { max-height: 5em; overflow-y: auto; }

  .process-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    margin-right: -10px;
    padding-right: 5px;
    scrollbar-gutter: stable;
  }

  .group-title, .manual-add, .process-row {
    display: flex;
    align-items: center;
    width: 100%;
    gap: 8px;
    min-height: 36px;
    font-weight: 600;
    cursor: pointer;
  }

  .group-title span { font-weight: 400; }
  .group-title:hover, .manual-add:hover { color: var(--color-accent-text); }
  .group-title:focus-visible, .manual-add:focus-visible { outline-offset: -2px; }

  .process-row {
    gap: 12px;
    border-top: 1px solid var(--border-subtle);
    min-height: 45px;
    font-size: var(--text-base);
    font-weight: 400;
  }

  .process-row:hover { background: var(--surface-card-hover); }
  .exe { max-width: 44%; margin-left: auto; font-size: var(--text-sm); }
</style>
