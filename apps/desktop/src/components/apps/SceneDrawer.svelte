<script lang="ts">
  /**
   * 全路由场景方案右侧滑出抽屉（Slide-over Drawer）。
   *
   * 脱离主区 overflow-hidden 裁切，以固定定位覆盖窗口并带柔和暗色蒙层；
   * 表单与方案列表共用滚动区，行内展开管理操作和详情，避免小窗口裁切。
   */
  import { formatDetailLine, readSceneConfig } from "../../lib/domain/sceneConfig";
  import { tick } from "svelte";
  import { api } from "../../lib/api";
  import type { ProfileSummary } from "../../lib/api";
  import AlertBanner from "../common/AlertBanner.svelte";
  import { toast } from "../../lib/toast";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    open: boolean;
    activeProfile: string | null;
    onClose: () => void;
    onApplied: (name: string, report: string) => void;
  }

  let {
    open,
    activeProfile = $bindable(),
    onClose,
    onApplied,
  }: Props = $props();

  let failure = $state<string | null>(null);
  let listFailure = $state(false);

  function reportFailure(reason: unknown) {
    if (open) failure = String(reason);
    else toast.error(String(reason));
  }

  let profiles = $state<ProfileSummary[]>([]);
  let busy = $state(false);
  let loadingList = $state(false);

  let saveFormOpen = $state(false);
  let saveDraftName = $state("");
  let saveIncludeDsp = $state(true);

  let importFormOpen = $state(false);
  let importJsonText = $state("");
  let dragDepth = $state(0);

  let expandedActionName = $state<string | null>(null);
  let expandedDetailName = $state<string | null>(null);
  let renamingName = $state<string | null>(null);
  let renameDraft = $state("");
  let pendingDeleteName = $state<string | null>(null);
  let pendingOverwriteName = $state<string | null>(null);

  const idPrefix = $props.id();
  let dialogEl: HTMLDialogElement | undefined = $state();
  let saveInputEl: HTMLInputElement | undefined = $state();
  let renameInputEl: HTMLInputElement | undefined = $state();
  let importInputEl: HTMLTextAreaElement | undefined = $state();
  let fileInputEl: HTMLInputElement | undefined = $state();
  let panelEl: HTMLDivElement | undefined = $state();
  let closeBtnEl: HTMLButtonElement | undefined = $state();
  let cancelConfirmBtnEl: HTMLButtonElement | undefined = $state();

  const isDragOver = $derived(dragDepth > 0);

  function summarizeSceneMeta(item: ProfileSummary): string {
    const parts: string[] = [];
    if (item.apply_routes) {
      parts.push(item.app_route_count > 0 ? `${item.app_route_count} 项路由` : "还原默认路由");
    } else {
      parts.push("路由不变");
    }
    if (item.default_output_label) {
      parts.push(`默认 ${item.default_output_label}`);
    }
    if (item.default_input_label) {
      parts.push(`录音 ${item.default_input_label}`);
    }
    if (item.include_dsp && !item.denoise_mix && !item.eq_enabled) {
      parts.push("关闭降噪与均衡器");
    }
    if (item.denoise_mix > 0) {
      parts.push(`降噪 ${item.denoise_mix}%`);
    }
    if (item.eq_enabled) {
      parts.push("10 段 EQ");
    }
    return parts.join(" · ");
  }

  function resetSubStates() {
    expandedActionName = null;
    saveFormOpen = false;
    importFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    pendingOverwriteName = null;
    dragDepth = 0;
  }

  function closeDrawer() {
    resetSubStates();
    if (dialogEl?.open) {
      dialogEl.close();
    }
    onClose();
  }

  async function refreshList() {
    listFailure = false;
    failure = null;
    loadingList = true;
    try {
      profiles = await api.listProfiles();
    } catch (error) {
      listFailure = true;
      reportFailure(error);
    } finally {
      loadingList = false;
    }
  }

  $effect(() => {
    if (!open || !dialogEl) return;
    resetSubStates();
    failure = null;
    if (!dialogEl.open) {
      dialogEl.showModal();
    }
    closeBtnEl?.focus({ preventScroll: true });
    void refreshList();
    return () => {
      if (dialogEl?.open) {
        dialogEl.close();
      }
    };
  });

  function getFocusableElements(): HTMLElement[] {
    if (!panelEl) return [];
    const selector =
      'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';
    return Array.from(panelEl.querySelectorAll<HTMLElement>(selector)).filter(
      (el) => el.offsetParent !== null || el === document.activeElement,
    );
  }

  function handleDialogKeyDown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.stopPropagation();
      handleDialogCancel(e);
      return;
    }
    if (e.key !== "Tab") return;
    const focusables = getFocusableElements();
    if (focusables.length === 0) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    const active = document.activeElement as HTMLElement | null;
    if (e.shiftKey) {
      if (!active || active === first || !panelEl?.contains(active)) {
        e.preventDefault();
        last.focus();
      }
    } else if (!active || active === last || !panelEl?.contains(active)) {
      e.preventDefault();
      first.focus();
    }
  }

  function handleDialogCancel(e: Event) {
    e.preventDefault();
    if (renamingName) {
      renamingName = null;
    } else if (pendingDeleteName) {
      pendingDeleteName = null;
    } else if (pendingOverwriteName) {
      pendingOverwriteName = null;
    } else if (saveFormOpen) {
      saveFormOpen = false;
    } else if (importFormOpen) {
      importFormOpen = false;
      dragDepth = 0;
    } else if (expandedActionName) {
      expandedActionName = null;
    } else {
      closeDrawer();
    }
  }

  function toggleItemActions(item: ProfileSummary) {
    pendingDeleteName = null;
    pendingOverwriteName = null;
    renamingName = null;
    expandedActionName = expandedActionName === item.name ? null : item.name;
  }

  // 从列表底部展开时，让方案名称和新操作一起进入视野。
  function revealSceneRow(node: HTMLElement) {
    const row = node.parentElement;
    if (!row) return;
    const viewport = row.closest(".scene-list-scroll");
    row.scrollIntoView({
      block: viewport && row.offsetHeight > viewport.clientHeight ? "start" : "nearest",
    });
  }

  function handleRowContextMenu(e: MouseEvent, item: ProfileSummary) {
    e.preventDefault();
    e.stopPropagation();
    pendingDeleteName = null;
    pendingOverwriteName = null;
    renamingName = null;
    expandedActionName = item.name;
  }

  async function promptDelete(name: string) {
    pendingOverwriteName = null;
    pendingDeleteName = name;
    expandedActionName = null;
    await tick();
    cancelConfirmBtnEl?.focus();
  }

  async function promptOverwrite(name: string) {
    pendingDeleteName = null;
    pendingOverwriteName = name;
    expandedActionName = null;
    await tick();
    cancelConfirmBtnEl?.focus();
  }

  async function applyScene(name: string) {
    if (busy) return;
    busy = true;
    failure = null;
    try {
      const report = await api.applyProfile(name);
      activeProfile = name;
      closeDrawer();
      onApplied(name, report);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function openSaveForm() {
    expandedActionName = null;
    importFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    saveFormOpen = true;
    saveDraftName = "";
    saveIncludeDsp = true;
    await tick();
    saveInputEl?.focus();
  }

  async function submitSaveScene() {
    const name = saveDraftName.trim();
    if (!name || busy) return;
    busy = true;
    failure = null;
    try {
      await api.saveProfile(name, saveIncludeDsp, false);
      await refreshList();
      activeProfile = name;
      saveFormOpen = false;
      saveDraftName = "";
      toast.ok(`已保存场景方案「${name}」`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function overwriteScene(item: ProfileSummary) {
    if (busy || item.is_builtin) return;
    busy = true;
    expandedActionName = null;
    pendingOverwriteName = null;
    failure = null;
    try {
      await api.saveProfile(item.name, item.include_dsp, true);
      await refreshList();
      activeProfile = item.name;
      toast.ok(`已用当前路由与音效配置覆盖「${item.name}」`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function startRename(item: ProfileSummary) {
    if (item.is_builtin) return;
    expandedActionName = null;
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
    failure = null;
    try {
      await api.renameProfile(oldName, next);
      await refreshList();
      if (activeProfile === oldName) activeProfile = next;
      if (expandedDetailName === oldName) expandedDetailName = next;
      renamingName = null;
      toast.ok(`已重命名为「${next}」`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function duplicateScene(item: ProfileSummary) {
    if (busy) return;
    busy = true;
    expandedActionName = null;
    failure = null;
    try {
      const createdName = await api.duplicateProfile(item.name);
      await refreshList();
      toast.ok(`已复制为新方案「${createdName}」`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function copyShareConfig(item: ProfileSummary) {
    if (busy) return;
    busy = true;
    expandedActionName = null;
    failure = null;
    try {
      const json = await api.exportProfileJson(item.name);
      await navigator.clipboard.writeText(json);
      toast.ok(`已复制「${item.name}」的分享配置到剪贴板`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function openImportForm() {
    expandedActionName = null;
    saveFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    importFormOpen = true;
    importJsonText = "";
    dragDepth = 0;
    await tick();
    importInputEl?.focus();
  }

  async function loadConfigFile(file: File) {
    try {
      const result = await readSceneConfig(file);
      if ("warning" in result) {
        toast.warn(result.warning);
        return;
      }
      importJsonText = result.text;
      toast.info(`已载入「${file.name}」，请点击确认导入`);
    } catch (e) {
      toast.error(`读取文件失败：${String(e)}`);
    }
  }

  function handleImportDragEnter(e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    dragDepth += 1;
  }

  function handleImportDragOver(e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    if (e.dataTransfer) {
      e.dataTransfer.dropEffect = "copy";
    }
  }

  function handleImportDragLeave(e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    dragDepth = Math.max(0, dragDepth - 1);
  }

  function handleImportDrop(e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    dragDepth = 0;
    const file = e.dataTransfer?.files?.[0];
    if (file) {
      void loadConfigFile(file);
      return;
    }
    const droppedText = e.dataTransfer?.getData("text/plain")?.trim();
    if (droppedText) {
      importJsonText = droppedText;
    }
  }

  function handleFileInputChange(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (file) {
      void loadConfigFile(file);
    }
    input.value = "";
  }

  async function submitImportJson() {
    const text = importJsonText.trim();
    if (!text || busy) return;
    busy = true;
    failure = null;
    try {
      const createdName = await api.importProfileJson(text);
      await refreshList();
      importFormOpen = false;
      importJsonText = "";
      toast.ok(`已导入场景方案「${createdName}」`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }

  async function confirmDeleteScene(name: string) {
    if (busy) return;
    busy = true;
    expandedActionName = null;
    failure = null;
    try {
      await api.deleteProfile(name);
      await refreshList();
      if (activeProfile === name) activeProfile = null;
      if (expandedDetailName === name) expandedDetailName = null;
      pendingDeleteName = null;
      toast.ok(`已删除场景方案「${name}」`);
    } catch (e) {
      reportFailure(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if open}
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={dialogEl}
  class="scene-drawer-dialog"
  aria-labelledby="{idPrefix}-title"
  data-testid="scene-drawer-overlay"
  oncancel={handleDialogCancel}
  onkeydown={handleDialogKeyDown}
  onpointerdown={(e) => {
    if (e.target === dialogEl) {
      closeDrawer();
    }
  }}
>
  <div
    class="scene-drawer-panel"
    bind:this={panelEl}
    data-testid="profile-popover-menu"
  >
      <!-- 抽屉顶栏：语义标题 + 数量 + 关闭键 -->
      <header class="scene-drawer-header">
        <div class="flex min-w-0 items-center gap-2.5">
          <h2 id="{idPrefix}-title" class="truncate text-[17px] font-bold">
            全路由场景方案
          </h2>
          {#if profiles.length > 0}
            <span class="tnum shrink-0 text-[length:var(--text-sm)] text-[var(--text-secondary)]">{profiles.length} 个</span>
          {/if}
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon-md shrink-0"
          aria-label="关闭场景方案面板"
          bind:this={closeBtnEl}
          title="关闭（Esc）"
          onclick={closeDrawer}
        >
          <UiIcon name="close" size={16} />
        </button>
      </header>

      {#if failure}
        <AlertBanner kind="danger" role="alert" text={failure} extraClass="mx-5 mb-3 shrink-0"
          onDismiss={() => (failure = null)}>
          {#snippet actions()}
            {#if listFailure}
              <button type="button" class="btn btn-secondary btn-sm" onclick={refreshList}>重试</button>
            {/if}
          {/snippet}
        </AlertBanner>
      {/if}

      <!-- 顶部快捷创建/导入栏 -->
      <div class="scene-drawer-actions">
        <button
          type="button"
          class="btn btn-primary flex-1"
          data-testid="scene-save-trigger"
          onclick={openSaveForm}
        >
          <UiIcon name="plus" size={14} />
          <span>保存当前</span>
        </button>
        <button
          type="button"
          class="btn btn-secondary shrink-0"
          title="导入分享配置（支持粘贴文本或拖入文件）"
          onclick={openImportForm}
        >
          <UiIcon name="download" size={14} />
          <span>导入</span>
        </button>
      </div>

      <div class="scene-list-scroll min-h-0 flex-1 overflow-y-auto">
        {#if saveFormOpen}
          <div class="scene-drawer-subform" data-testid="scene-save-form">
            <div class="surface-well flex flex-col gap-2.5 rounded-xl p-3">
              <label for="{idPrefix}-save-name" class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                保存当前场景方案
              </label>
              <input
                id="{idPrefix}-save-name"
                bind:this={saveInputEl}
                bind:value={saveDraftName}
                type="text"
                maxlength={64}
                placeholder="方案名称（如：下班听歌 / 游戏开黑）"
                class="inpx"
                onkeydown={(e) => {
                  if (e.isComposing || e.keyCode === 229) return;
                  if (e.key === "Enter") void submitSaveScene();
                  if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    saveFormOpen = false;
                  }
                }}
              />
              <label class="flex cursor-pointer items-center gap-2 text-[length:var(--text-xs)]" style:color="var(--text-secondary)">
                <input type="checkbox" bind:checked={saveIncludeDsp} class="cbx" />
                <span>同时记录当前 AI 降噪与 10 段均衡器</span>
              </label>
              <div class="text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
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
          <div class="scene-drawer-subform" data-testid="scene-import-form">
            <div
              class="scene-import-dropzone surface-well flex flex-col gap-2.5 rounded-xl p-3"
              class:is-drag-over={isDragOver}
              role="region"
              aria-label="导入配置区域"
              ondragenter={handleImportDragEnter}
              ondragover={handleImportDragOver}
              ondragleave={handleImportDragLeave}
              ondrop={handleImportDrop}
            >
              <div class="flex items-center justify-between gap-2">
                <label for="{idPrefix}-import-json" class="text-[length:var(--text-sm)] font-semibold" style:color="var(--text-primary)">
                  导入配置（支持粘贴文本或拖入文件）
                </label>
                <button
                  type="button"
                  class="btn btn-ghost btn-xs shrink-0"
                  onclick={() => fileInputEl?.click()}
                >
                  <UiIcon name="folder" size={14} />
                  <span>选文件</span>
                </button>
                <input
                  bind:this={fileInputEl}
                  type="file"
                  accept=".json,application/json,text/plain"
                  class="hidden"
                  onchange={handleFileInputChange}
                />
              </div>

              <textarea
                id="{idPrefix}-import-json"
                bind:this={importInputEl}
                bind:value={importJsonText}
                rows="4"
                placeholder={isDragOver
                  ? "松开鼠标即可载入该配置文件…"
                  : "粘贴分享配置文本，或直接将 .json 配置文件拖入此处…"}
                class="inpx min-h-[84px] font-mono text-[length:var(--text-xs)]"
              ></textarea>

              <div class="flex justify-end gap-1.5">
                <button
                  type="button"
                  class="btn btn-ghost btn-xs"
                  onclick={() => {
                    importFormOpen = false;
                    dragDepth = 0;
                  }}
                >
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

        {#if loadingList && profiles.length === 0}
          <div class="py-10 text-center text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
            正在加载场景方案…
          </div>
        {:else if listFailure && profiles.length === 0}
          <button type="button" class="btn btn-secondary w-full" onclick={refreshList}>重新读取场景</button>
        {:else if profiles.length === 0}
          <div class="flex flex-col items-center gap-2.5 px-4 py-10 text-center">
            <p class="text-[length:var(--text-xs)] font-medium" style:color="var(--text-secondary)">
              暂无已保存的场景方案
            </p>
            <p class="text-[length:var(--text-2xs)] leading-relaxed" style:color="var(--text-tertiary)">
              将当前默认设备、应用分流与音效存为方案，后续可一键切换办公、游戏或听歌环境。
            </p>
            <button type="button" class="btn btn-primary btn-sm mt-1" onclick={openSaveForm}>
              保存当前方案
            </button>
          </div>
        {:else}
          <div class="scene-list">
            {#each profiles as item, idx (item.name)}
              {@const isExpanded = expandedDetailName === item.name}
              {@const isActionsOpen = expandedActionName === item.name}
              {@const isRenaming = renamingName === item.name}
              {@const metaSummary = summarizeSceneMeta(item)}
              {@const actionsId = `${idPrefix}-actions-${idx}`}
              <div
                class="scene-item-card"
                class:scene-item-active={activeProfile === item.name}
                role="group"
                aria-label={item.name}
                data-testid="scene-item-row"
                oncontextmenu={(e) => handleRowContextMenu(e, item)}
              >
                {#if isRenaming}
                  <div class="flex min-h-[72px] items-center gap-1.5">
                    <input
                      bind:this={renameInputEl}
                      bind:value={renameDraft}
                      type="text"
                      maxlength={64}
                      aria-label={`重命名方案 ${item.name}`}
                      placeholder="输入新方案名称"
                      class="inpx min-w-0 flex-1 text-[length:var(--text-sm)]"
                      onkeydown={(e) => {
                        if (e.isComposing || e.keyCode === 229) return;
                        if (e.key === "Enter") void submitRename(item.name);
                        if (e.key === "Escape") {
                          e.preventDefault();
                          e.stopPropagation();
                          renamingName = null;
                        }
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
                  <div class="scene-main-row">
                    <button
                      type="button"
                      class="flex min-w-0 flex-1 cursor-pointer flex-col items-start gap-1 text-left"
                      disabled={busy}
                      aria-current={activeProfile === item.name ? "true" : undefined}
                      title={`点击应用「${item.name}」`}
                      onclick={() => void applyScene(item.name)}
                    >
                      <div class="flex min-h-[22px] w-full items-center gap-2.5">
                        <span
                          class="truncate text-[length:var(--text-base)] font-semibold"
                          title={item.name}
                          style:color="var(--text-primary)"
                        >
                          {item.name}
                        </span>
                        {#if item.is_builtin}
                          <span class="chip chip-accent shrink-0">内置</span>
                        {/if}
                        {#if activeProfile === item.name}
                          <UiIcon name="check" size={13} class="ml-auto shrink-0 text-[var(--color-accent-text)]" />
                        {/if}
                      </div>

                      <div
                        class="tnum w-full truncate text-[length:var(--text-sm)] leading-[18px]"
                        style:color="var(--text-secondary)"
                        title={metaSummary}
                      >
                        {metaSummary}
                      </div>
                    </button>

                    <div class="flex shrink-0 items-center gap-1">
                      {#if pendingDeleteName === item.name && !item.is_builtin}
                        <button
                          type="button"
                          class="btn btn-danger btn-xs px-2"
                          onclick={() => void confirmDeleteScene(item.name)}
                        >
                          确认删除
                        </button>
                        <button
                          bind:this={cancelConfirmBtnEl}
                          type="button"
                          class="btn btn-ghost btn-xs px-1.5"
                          onclick={() => (pendingDeleteName = null)}
                        >
                          取消
                        </button>
                      {:else if pendingOverwriteName === item.name && !item.is_builtin}
                        <button
                          type="button"
                          class="btn btn-primary btn-xs px-2"
                          onclick={() => void overwriteScene(item)}
                        >
                          确认覆盖
                        </button>
                        <button
                          bind:this={cancelConfirmBtnEl}
                          type="button"
                          class="btn btn-ghost btn-xs px-1.5"
                          onclick={() => (pendingOverwriteName = null)}
                        >
                          取消
                        </button>
                      {:else}
                        <button
                          type="button"
                          class="btn btn-ghost btn-icon-md"
                          class:scene-more-active={isActionsOpen}
                          title="管理此方案"
                          aria-label={`管理方案 ${item.name}`}
                          aria-expanded={isActionsOpen}
                          aria-controls={isActionsOpen ? actionsId : undefined}
                          data-testid="scene-more-btn"
                          onclick={(e) => {
                            e.stopPropagation();
                            toggleItemActions(item);
                          }}
                        >
                          <UiIcon name="more-horizontal" size={16} />
                        </button>
                      {/if}
                    </div>
                  </div>

                  <!-- 精简行内操作栏：移除与卡片重复的应用入口，控制认知负荷并防误触覆盖 -->
                  {#if isActionsOpen}
                    <div
                      id={actionsId}
                      use:revealSceneRow
                      class="scene-inline-actions"
                      role="group"
                      aria-label={`管理方案 ${item.name}`}
                      data-testid="scene-context-menu"
                    >
                      <button
                        type="button"
                        class="scene-action-btn"
                        onclick={() => {
                          expandedDetailName = expandedDetailName === item.name ? null : item.name;
                          expandedActionName = null;
                        }}
                      >
                        <UiIcon name="info" size={12} />
                        <span>{isExpanded ? "收起方案明细" : "查看方案明细"}</span>
                      </button>

                      {#if !item.is_builtin}
                        <button
                          type="button"
                          class="scene-action-btn"
                          onclick={() => void promptOverwrite(item.name)}
                        >
                          <UiIcon name="refresh" size={12} />
                          <span>用当前配置覆盖更新</span>
                        </button>

                        <button
                          type="button"
                          class="scene-action-btn"
                          onclick={() => void startRename(item)}
                        >
                          <UiIcon name="pencil" size={12} />
                          <span>重命名方案</span>
                        </button>
                      {/if}

                      <button
                        type="button"
                        class="scene-action-btn"
                        onclick={() => void duplicateScene(item)}
                      >
                        <UiIcon name="copy" size={12} />
                        <span>复制为新方案</span>
                      </button>

                      <button
                        type="button"
                        class="scene-action-btn"
                        onclick={() => void copyShareConfig(item)}
                      >
                        <UiIcon name="copy" size={12} />
                        <span>复制分享配置</span>
                      </button>

                      {#if !item.is_builtin}
                        <button
                          type="button"
                          class="scene-action-btn scene-action-danger"
                          onclick={() => void promptDelete(item.name)}
                        >
                          <UiIcon name="trash" size={12} />
                          <span>删除方案</span>
                        </button>
                      {/if}
                    </div>
                  {/if}

                  {#if isExpanded}
                    <div
                      use:revealSceneRow
                      class="scene-detail-list flex flex-col gap-1.5 border-t py-3 text-[length:var(--text-sm)]"
                      style:border-color="var(--border-subtle)"
                      style:color="var(--text-secondary)"
                      data-testid="scene-detail-box"
                    >
                      {#each item.detail_lines as line}
                        <div class="tnum break-words leading-snug">{formatDetailLine(line)}</div>
                      {/each}
                    </div>
                  {/if}
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      </div>
  </div>
</dialog>
{/if}

<style>
  .scene-drawer-dialog {
    position: fixed;
    inset: 0;
    margin: 0;
    padding: 0;
    width: 100vw;
    max-width: 100vw;
    height: 100vh;
    max-height: 100vh;
    border: none;
    background: transparent;
    overflow: hidden;
    color: var(--text-primary);
    opacity: 0;
    transition:
      opacity 170ms var(--ease-out-expo),
      display 170ms allow-discrete,
      overlay 170ms allow-discrete;
  }

  .scene-drawer-dialog[open] {
    display: flex;
    justify-content: flex-end;
    opacity: 1;
    transition:
      opacity 220ms var(--ease-out-expo),
      display 220ms allow-discrete,
      overlay 220ms allow-discrete;
  }

  .scene-drawer-dialog::backdrop {
    background: var(--dialog-scrim);
    opacity: 0;
    transition:
      opacity 170ms var(--ease-out-expo),
      display 170ms allow-discrete,
      overlay 170ms allow-discrete;
  }

  .scene-drawer-dialog[open]::backdrop {
    opacity: 1;
    transition:
      opacity 220ms var(--ease-out-expo),
      display 220ms allow-discrete,
      overlay 220ms allow-discrete;
  }

  .scene-drawer-panel {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    width: min(391px, calc(100vw - 44px));
    height: 100%;
    overflow: hidden;
    background: var(--surface-window);
    border-left: 1px solid var(--border-float);
    transform: translateX(32px);
    transition: transform 170ms var(--ease-out-expo);
  }

  .scene-drawer-dialog[open] .scene-drawer-panel {
    transform: translateX(0);
    transition: transform 240ms var(--ease-drawer);
  }

  @starting-style {
    .scene-drawer-dialog[open] {
      opacity: 0;
    }
    .scene-drawer-dialog[open]::backdrop {
      opacity: 0;
    }
    .scene-drawer-dialog[open] .scene-drawer-panel {
      transform: translateX(32px);
    }
  }

  .scene-drawer-header {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 20px 20px 11px;
  }

  .scene-drawer-actions {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 10px;
    padding: 0 20px 12px;
  }

  .scene-drawer-actions .btn {
    font-size: var(--text-sm);
    gap: 6px;
  }
  .scene-drawer-actions .btn-primary {
    font-weight: 600;
  }
  .scene-drawer-actions .btn-secondary {
    box-shadow: none;
    border-color: var(--border-default);
  }

  .scene-drawer-subform {
    margin-bottom: 12px;
  }
  .scene-drawer-subform .surface-well {
    padding: 14px 16px;
    background: var(--surface-card);
    border: 1px solid var(--border-card);
  }
  .scene-drawer-panel .btn-xs {
    height: var(--ctrl-h-sm);
    font-size: var(--text-xs);
  }

  .scene-import-dropzone {
    transition:
      border-color var(--dur-fast) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple);
  }

  .scene-import-dropzone.is-drag-over {
    border-color: var(--color-accent);
    background: var(--color-accent-softer);
  }

  /* 右侧预留滚动条，长列表和短列表都与标题、操作栏对齐。 */
  .scene-list-scroll {
    --scroll-width: 5px;
    padding: 0 calc(20px - var(--scroll-width)) 20px 20px;
    scroll-padding-bottom: 20px;
    scrollbar-gutter: stable;
  }
  .scene-list-scroll::-webkit-scrollbar {
    width: var(--scroll-width);
  }
  .scene-list-scroll::-webkit-scrollbar-track {
    margin-block: 8px;
  }
  .scene-list-scroll::-webkit-scrollbar-thumb {
    background-color: var(--scrollbar-thumb);
  }

  .scene-list {
    background: var(--surface-card);
    border: 1px solid var(--border-card);
    border-radius: var(--radius-card);
  }
  .scene-item-card {
    position: relative;
    padding-inline: 16px;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }
  .scene-item-card:first-child {
    border-top-left-radius: inherit;
    border-top-right-radius: inherit;
  }
  .scene-item-card:last-child {
    border-bottom-left-radius: inherit;
    border-bottom-right-radius: inherit;
  }
  .scene-item-card + .scene-item-card::before {
    content: "";
    position: absolute;
    inset: 0 16px auto;
    border-top: 1px solid var(--border-default);
  }
  .scene-main-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 72px;
  }
  .scene-main-row > button {
    padding-block: 14px;
  }
  .scene-main-row .chip {
    font-size: var(--text-xs);
  }
  .scene-item-card:hover {
    background: var(--surface-card-hover);
  }
  .scene-item-card.scene-item-active {
    background: var(--selected-surface);
  }

  .scene-more-active {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }

  .scene-inline-actions {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 4px;
    padding-block: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .scene-detail-list {
    overflow-wrap: anywhere;
  }

  .scene-action-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-height: 32px;
    padding: 4px 6px;
    border: none;
    border-radius: var(--radius-xs);
    background: transparent;
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: var(--text-sm);
    font-weight: 500;
    line-height: 1.3;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple),
      transform var(--dur-instant) var(--ease-out-expo);
  }
  .scene-action-btn:hover {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }
  .scene-action-btn:active {
    transform: scale(0.98);
  }
  .scene-action-btn:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: -2px;
  }

  .scene-action-danger {
    color: var(--color-danger-text);
  }
  .scene-action-danger:hover {
    background: var(--color-danger-soft);
    color: var(--color-danger-text);
  }

  @media (prefers-reduced-motion: reduce) {
    .scene-drawer-panel {
      transform: none !important;
      transition: none !important;
    }
    .scene-drawer-dialog,
    .scene-drawer-dialog::backdrop {
      transition: opacity 120ms ease, display 120ms allow-discrete, overlay 120ms allow-discrete;
    }
  }
</style>
