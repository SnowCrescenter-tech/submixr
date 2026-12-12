<script lang="ts">
  /**
   * 全路由场景方案（Audio Scenes）快速切换与完整右键上下文管理菜单。
   * 支持保存/还原默认设备 + 全量应用定向/多路分流路由 + 完整 DSP（AI 降噪与 10 段 EQ），
   * 每个方案条目支持右键菜单（与行尾菜单按钮）：应用、查看明细、覆盖更新、重命名、复制、导出 JSON、删除。
   */
  import { tick } from "svelte";
  import { api } from "../../lib/api";
  import type { ProfileSummary } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    activeProfile: string | null;
    onApplied: (name: string, report: string) => void;
    onError: (msg: string | null) => void;
  }

  let { activeProfile = $bindable(), onApplied, onError }: Props = $props();

  let menuOpen = $state(false);
  let profiles = $state<ProfileSummary[]>([]);
  let busy = $state(false);
  let inlineNotice = $state<string | null>(null);

  let saveFormOpen = $state(false);
  let saveDraftName = $state("");
  let saveIncludeDsp = $state(true);

  let importFormOpen = $state(false);
  let importJsonText = $state("");

  let expandedDetailName = $state<string | null>(null);
  let renamingName = $state<string | null>(null);
  let renameDraft = $state("");
  let pendingDeleteName = $state<string | null>(null);

  let ctxTarget = $state<ProfileSummary | null>(null);
  let ctxX = $state(0);
  let ctxY = $state(0);

  let wrapEl: HTMLDivElement | undefined = $state();
  let ctxMenuEl: HTMLDivElement | undefined = $state();
  let saveInputEl: HTMLInputElement | undefined = $state();
  let renameInputEl: HTMLInputElement | undefined = $state();
  let importInputEl: HTMLTextAreaElement | undefined = $state();

  function closeAllSubPopups() {
    ctxTarget = null;
    saveFormOpen = false;
    importFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    inlineNotice = null;
  }

  $effect(() => {
    if (!menuOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (ctxTarget && ctxMenuEl && target && ctxMenuEl.contains(target)) {
        return;
      }
      if (ctxTarget) {
        ctxTarget = null;
        return;
      }
      if (wrapEl && target && !wrapEl.contains(target)) {
        menuOpen = false;
        closeAllSubPopups();
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (ctxTarget) {
          ctxTarget = null;
        } else if (renamingName || saveFormOpen || importFormOpen) {
          renamingName = null;
          saveFormOpen = false;
          importFormOpen = false;
        } else {
          menuOpen = false;
          closeAllSubPopups();
        }
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKey);
    };
  });

  async function refreshList() {
    profiles = await api.listProfiles();
  }

  async function toggleMenu() {
    menuOpen = !menuOpen;
    closeAllSubPopups();
    if (menuOpen) {
      onError(null);
      try {
        await refreshList();
      } catch (e) {
        onError(String(e));
      }
    }
  }

  async function openContextMenuAt(item: ProfileSummary, clientX: number, clientY: number) {
    pendingDeleteName = null;
    ctxTarget = item;
    const menuWidth = 196;
    const menuHeight = item.is_builtin ? 148 : 260;
    const maxX = Math.max(8, window.innerWidth - menuWidth - 8);
    const maxY = Math.max(8, window.innerHeight - menuHeight - 8);
    ctxX = Math.min(Math.max(8, clientX), maxX);
    ctxY = Math.min(Math.max(8, clientY), maxY);
    await tick();
  }

  function handleRowContextMenu(e: MouseEvent, item: ProfileSummary) {
    e.preventDefault();
    e.stopPropagation();
    void openContextMenuAt(item, e.clientX, e.clientY);
  }

  function handleMoreBtnClick(e: MouseEvent, item: ProfileSummary) {
    e.stopPropagation();
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    void openContextMenuAt(item, rect.right - 180, rect.bottom + 4);
  }

  async function applyScene(name: string) {
    if (busy) return;
    busy = true;
    ctxTarget = null;
    onError(null);
    try {
      const report = await api.applyProfile(name);
      activeProfile = name;
      menuOpen = false;
      closeAllSubPopups();
      onApplied(name, report);
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function openSaveForm() {
    ctxTarget = null;
    importFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    saveFormOpen = true;
    saveDraftName = "";
    saveIncludeDsp = true;
    inlineNotice = null;
    await tick();
    saveInputEl?.focus();
  }

  async function submitSaveScene() {
    const name = saveDraftName.trim();
    if (!name || busy) return;
    busy = true;
    onError(null);
    inlineNotice = null;
    try {
      await api.saveProfile(name, saveIncludeDsp, false);
      await refreshList();
      activeProfile = name;
      saveFormOpen = false;
      saveDraftName = "";
      inlineNotice = `已保存场景方案「${name}」`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function overwriteScene(item: ProfileSummary) {
    if (busy || item.is_builtin) return;
    busy = true;
    ctxTarget = null;
    onError(null);
    inlineNotice = null;
    try {
      await api.saveProfile(item.name, item.include_dsp, true);
      await refreshList();
      activeProfile = item.name;
      inlineNotice = `已用当前全部路由与配置覆盖「${item.name}」`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function startRename(item: ProfileSummary) {
    if (item.is_builtin) return;
    ctxTarget = null;
    saveFormOpen = false;
    importFormOpen = false;
    pendingDeleteName = null;
    renamingName = item.name;
    renameDraft = item.name;
    await tick();
    renameInputEl?.focus();
    renameInputEl?.select();
  }

  async function submitRename(oldName: string) {
    const next = renameDraft.trim();
    if (!next || busy) return;
    if (next === oldName) {
      renamingName = null;
      return;
    }
    busy = true;
    onError(null);
    inlineNotice = null;
    try {
      await api.renameProfile(oldName, next);
      await refreshList();
      if (activeProfile === oldName) activeProfile = next;
      if (expandedDetailName === oldName) expandedDetailName = next;
      renamingName = null;
      inlineNotice = `已重命名为「${next}」`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function duplicateScene(item: ProfileSummary) {
    if (busy) return;
    busy = true;
    ctxTarget = null;
    onError(null);
    inlineNotice = null;
    try {
      const createdName = await api.duplicateProfile(item.name);
      await refreshList();
      inlineNotice = `已复制为自定义方案「${createdName}」`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function copySceneJson(item: ProfileSummary) {
    if (busy) return;
    busy = true;
    ctxTarget = null;
    onError(null);
    inlineNotice = null;
    try {
      const json = await api.exportProfileJson(item.name);
      await navigator.clipboard.writeText(json);
      inlineNotice = `已复制「${item.name}」的 JSON 配置到剪贴板`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function openImportForm() {
    ctxTarget = null;
    saveFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    importFormOpen = true;
    importJsonText = "";
    inlineNotice = null;
    await tick();
    importInputEl?.focus();
  }

  async function submitImportJson() {
    const text = importJsonText.trim();
    if (!text || busy) return;
    busy = true;
    onError(null);
    inlineNotice = null;
    try {
      const createdName = await api.importProfileJson(text);
      await refreshList();
      importFormOpen = false;
      importJsonText = "";
      inlineNotice = `已导入场景方案「${createdName}」`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }

  async function confirmDeleteScene(name: string) {
    if (busy) return;
    busy = true;
    ctxTarget = null;
    onError(null);
    inlineNotice = null;
    try {
      await api.deleteProfile(name);
      await refreshList();
      if (activeProfile === name) activeProfile = null;
      if (expandedDetailName === name) expandedDetailName = null;
      pendingDeleteName = null;
      inlineNotice = `已删除场景方案「${name}」`;
    } catch (e) {
      onError(String(e));
    } finally {
      busy = false;
    }
  }
</script>

<div bind:this={wrapEl} class="relative">
  <button
    type="button"
    class="btn btn-secondary gap-1.5 px-2.5"
    data-testid="profile-menu-btn"
    onclick={toggleMenu}
    title="切换、保存或右键管理全路由场景方案"
  >
    <UiIcon name="layers" size={13} />
    <span class="max-w-[118px] truncate">{activeProfile ?? "场景方案"}</span>
    <UiIcon name={menuOpen ? "chevron-up" : "chevron-down"} size={11} />
  </button>

  {#if menuOpen}
    <div class="scene-popover" role="menu" data-testid="profile-popover-menu">
      <div class="flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2.5" style:border-color="var(--border-subtle)">
        <div class="min-w-0">
          <div class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
            全路由场景方案
          </div>
          <div class="truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            左键一键切换 · 右键管理方案
          </div>
        </div>
        <div class="flex shrink-0 items-center gap-1">
          <button
            type="button"
            class="btn btn-ghost btn-xs"
            title="从剪贴板 JSON 导入场景方案"
            onclick={openImportForm}
          >
            <UiIcon name="download" size={11} />
            <span>导入</span>
          </button>
          <button
            type="button"
            class="btn btn-secondary btn-xs text-[var(--color-accent-text)]"
            data-testid="scene-save-trigger"
            onclick={openSaveForm}
          >
            <UiIcon name="plus" size={11} />
            <span>保存当前</span>
          </button>
        </div>
      </div>

      {#if inlineNotice}
        <div
          class="mx-2.5 mb-2 flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-[length:var(--text-2xs)]"
          style:background="var(--color-success-soft)"
          style:color="var(--color-success-text)"
        >
          <span class="truncate">{inlineNotice}</span>
          <button
            type="button"
            class="shrink-0 cursor-pointer opacity-75 hover:opacity-100"
            aria-label="关闭提示"
            onclick={() => (inlineNotice = null)}
          >
            <UiIcon name="close" size={10} />
          </button>
        </div>
      {/if}

      {#if saveFormOpen}
        <div class="border-b px-2.5 py-2" style:border-color="var(--border-subtle)" data-testid="scene-save-form">
          <div class="surface-well flex shrink-0 flex-col gap-2 rounded-xl p-2.5">
            <input
              bind:this={saveInputEl}
              bind:value={saveDraftName}
              type="text"
              placeholder="方案名称（如：下班听歌 / 游戏开黑）"
              class="inpx"
              onkeydown={(e) => {
                if (e.key === "Enter") void submitSaveScene();
                if (e.key === "Escape") saveFormOpen = false;
              }}
            />
            <label class="flex cursor-pointer items-center gap-2 text-[length:var(--text-2xs)]" style:color="var(--text-secondary)">
              <input type="checkbox" bind:checked={saveIncludeDsp} class="cbx" />
              <span>同时记录当前 AI 降噪与 10 段均衡器</span>
            </label>
            <div class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
              将完整保存当前默认播放/录音设备与全部应用分流配置
            </div>
            <div class="flex justify-end gap-1.5">
              <button type="button" class="btn btn-ghost btn-xs" onclick={() => (saveFormOpen = false)}>
                取消
              </button>
              <button
                type="button"
                class="btn btn-primary btn-xs"
                disabled={!saveDraftName.trim() || busy}
                onclick={submitSaveScene}
              >
                保存场景
              </button>
            </div>
          </div>
        </div>
      {/if}

      {#if importFormOpen}
        <div class="border-b px-2.5 py-2" style:border-color="var(--border-subtle)" data-testid="scene-import-form">
          <div class="surface-well flex shrink-0 flex-col gap-2 rounded-xl p-2.5">
            <textarea
              bind:this={importInputEl}
              bind:value={importJsonText}
              rows="3"
              placeholder="粘贴导出的场景方案 JSON 内容..."
              class="inpx min-h-[64px] font-mono text-[length:var(--text-2xs)]"
            ></textarea>
            <div class="flex justify-end gap-1.5">
              <button type="button" class="btn btn-ghost btn-xs" onclick={() => (importFormOpen = false)}>
                取消
              </button>
              <button
                type="button"
                class="btn btn-primary btn-xs"
                disabled={!importJsonText.trim() || busy}
                onclick={submitImportJson}
              >
                确认导入
              </button>
            </div>
          </div>
        </div>
      {/if}

      <div class="scene-list-scroll min-h-0 flex-1 overflow-y-auto px-2 py-2">
        <div class="flex flex-col gap-1">
          {#each profiles as item (item.name)}
            {@const isExpanded = expandedDetailName === item.name}
            {@const isRenaming = renamingName === item.name}
            <div
              class="scene-item-card"
              class:scene-item-active={activeProfile === item.name}
              role="menuitem"
              tabindex="-1"
              data-testid="scene-item-row"
              oncontextmenu={(e) => handleRowContextMenu(e, item)}
            >
              {#if isRenaming}
                <div class="flex items-center gap-1.5 p-1">
                  <input
                    bind:this={renameInputEl}
                    bind:value={renameDraft}
                    type="text"
                    class="inpx h-7 flex-1 text-[length:var(--text-xs)]"
                    onkeydown={(e) => {
                      if (e.key === "Enter") void submitRename(item.name);
                      if (e.key === "Escape") renamingName = null;
                    }}
                  />
                  <button
                    type="button"
                    class="btn btn-primary btn-xs"
                    disabled={!renameDraft.trim() || busy}
                    onclick={() => void submitRename(item.name)}
                  >
                    确认
                  </button>
                  <button
                    type="button"
                    class="btn btn-ghost btn-xs"
                    onclick={() => (renamingName = null)}
                  >
                    取消
                  </button>
                </div>
              {:else}
                <div class="flex items-start gap-1.5">
                  <button
                    type="button"
                    class="flex min-w-0 flex-1 cursor-pointer flex-col items-start gap-1 text-left"
                    disabled={busy}
                    onclick={() => void applyScene(item.name)}
                  >
                    <div class="flex w-full items-center gap-1.5">
                      <span
                        class="truncate text-[length:var(--text-xs)] font-semibold"
                        style:color="var(--text-primary)"
                      >
                        {item.name}
                      </span>
                      {#if item.is_builtin}
                        <span class="chip chip-neutral shrink-0">内置</span>
                      {/if}
                      {#if activeProfile === item.name}
                        <UiIcon name="check" size={12} class="ml-auto shrink-0 text-[var(--color-accent-text)]" />
                      {/if}
                    </div>

                    <div class="flex flex-wrap items-center gap-1">
                      {#if item.apply_routes}
                        <span class="chip {item.app_route_count > 0 ? 'chip-accent' : 'chip-neutral'}">
                          {item.app_route_count > 0 ? `${item.app_route_count} 项路由` : "清空路由"}
                        </span>
                      {:else}
                        <span class="chip chip-neutral">不改路由</span>
                      {/if}
                      {#if item.default_output_label}
                        <span class="chip chip-neutral max-w-[180px] truncate" title={item.default_output_label}>
                          默认: {item.default_output_label}
                        </span>
                      {/if}
                      {#if item.denoise_mix > 0}
                        <span class="chip chip-success">降噪 {item.denoise_mix}%</span>
                      {/if}
                      {#if item.eq_enabled}
                        <span class="chip chip-accent">10 段 EQ</span>
                      {/if}
                    </div>
                  </button>

                  <div class="flex shrink-0 items-center gap-0.5 pt-0.5">
                    {#if pendingDeleteName === item.name && !item.is_builtin}
                      <button
                        type="button"
                        class="btn btn-danger btn-xs px-1.5"
                        onclick={() => void confirmDeleteScene(item.name)}
                      >
                        确认删除
                      </button>
                      <button
                        type="button"
                        class="btn btn-ghost btn-xs px-1"
                        onclick={() => (pendingDeleteName = null)}
                      >
                        取消
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="btn btn-ghost btn-icon h-7 w-7"
                        title="管理此方案（也可直接右键条目）"
                        aria-label={`管理方案 ${item.name}`}
                        data-testid="scene-more-btn"
                        onclick={(e) => handleMoreBtnClick(e, item)}
                      >
                        <UiIcon name="sliders-h" size={14} />
                      </button>
                    {/if}
                  </div>
                </div>

                {#if isExpanded}
                  <div
                    class="surface-well mt-2 flex flex-col gap-1 rounded-lg px-2.5 py-2 text-[11px]"
                    style:color="var(--text-secondary)"
                    data-testid="scene-detail-box"
                  >
                    {#each item.detail_lines as line}
                      <div class="leading-snug">{line}</div>
                    {/each}
                  </div>
                {/if}
              {/if}
            </div>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</div>

{#if ctxTarget}
  {@const target = ctxTarget}
  <div
    bind:this={ctxMenuEl}
    class="scene-ctx-menu"
    role="menu"
    data-testid="scene-context-menu"
    style:left={`${ctxX}px`}
    style:top={`${ctxY}px`}
  >
    <div class="px-2.5 py-1.5 text-[11px] font-semibold truncate" style:color="var(--text-tertiary)">
      {target.name}
    </div>
    <div class="scene-ctx-sep"></div>

    <button
      type="button"
      class="scene-ctx-item"
      onclick={() => void applyScene(target.name)}
    >
      <UiIcon name="play" size={12} />
      <span>应用此方案</span>
    </button>

    <button
      type="button"
      class="scene-ctx-item"
      onclick={() => {
        expandedDetailName = expandedDetailName === target.name ? null : target.name;
        ctxTarget = null;
      }}
    >
      <UiIcon name="info" size={12} />
      <span>{expandedDetailName === target.name ? "收起方案明细" : "查看方案明细"}</span>
    </button>

    {#if !target.is_builtin}
      <button
        type="button"
        class="scene-ctx-item"
        onclick={() => void overwriteScene(target)}
      >
        <UiIcon name="refresh" size={12} />
        <span>用当前配置覆盖更新</span>
      </button>

      <button
        type="button"
        class="scene-ctx-item"
        onclick={() => void startRename(target)}
      >
        <UiIcon name="sliders" size={12} />
        <span>重命名方案</span>
      </button>
    {/if}

    <button
      type="button"
      class="scene-ctx-item"
      onclick={() => void duplicateScene(target)}
    >
      <UiIcon name="layers" size={12} />
      <span>复制为新方案</span>
    </button>

    <button
      type="button"
      class="scene-ctx-item"
      onclick={() => void copySceneJson(target)}
    >
      <UiIcon name="copy" size={12} />
      <span>复制配置 JSON</span>
    </button>

    {#if !target.is_builtin}
      <div class="scene-ctx-sep"></div>
      <button
        type="button"
        class="scene-ctx-item scene-ctx-danger"
        onclick={() => {
          pendingDeleteName = target.name;
          ctxTarget = null;
        }}
      >
        <UiIcon name="trash" size={12} />
        <span>删除方案</span>
      </button>
    {/if}
  </div>
{/if}

<style>
  .scene-popover {
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    z-index: 65;
    width: 348px;
    max-height: min(426px, calc(100vh - 118px));
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--border-float);
    border-radius: var(--radius-lg);
    background: var(--surface-float);
    box-shadow: var(--shadow-float), inset 0 1px 0 var(--surface-stone-edge);
  }

  .scene-list-scroll {
    scrollbar-gutter: stable;
  }
  .scene-list-scroll::-webkit-scrollbar-thumb {
    background-color: var(--scrollbar-thumb);
  }

  .scene-item-card {
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    padding: 8px 9px;
    background: transparent;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      border-color var(--dur-instant) var(--ease-apple);
  }
  .scene-item-card:hover {
    background: var(--surface-inset-hover);
    border-color: var(--border-subtle);
  }
  .scene-item-active {
    background: var(--selected-surface);
    border-color: var(--selected-border);
  }

  .scene-ctx-menu {
    position: fixed;
    z-index: 120;
    width: 196px;
    padding: 5px;
    border: 1px solid var(--border-float);
    border-radius: var(--radius-md);
    background: var(--surface-float);
    box-shadow: var(--shadow-float), inset 0 1px 0 var(--surface-stone-edge);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .scene-ctx-sep {
    height: 1px;
    margin: 3px 6px;
    background: var(--border-subtle);
  }

  .scene-ctx-item {
    display: flex;
    width: 100%;
    align-items: center;
    gap: 8px;
    border-radius: var(--radius-sm);
    padding: 6px 9px;
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-primary);
    background: transparent;
    cursor: pointer;
    text-align: left;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }
  .scene-ctx-item:hover {
    background: var(--surface-inset-hover);
  }
  .scene-ctx-danger {
    color: var(--color-danger-text);
  }
  .scene-ctx-danger:hover {
    background: var(--color-danger-soft);
  }
</style>
