<script lang="ts">
  /**
   * 全路由场景方案右侧滑出抽屉（Slide-over Drawer）。
   *
   * 脱离主区 overflow-hidden 裁切，以固定定位覆盖窗口并带柔和暗色蒙层；
   * 方案操作采用卡片内联展开面板，彻底消除嵌套 fixed 菜单溢出底边的问题。
   */
  import { tick } from "svelte";
  import { api } from "../../lib/api";
  import type { ProfileSummary } from "../../lib/api";
  import { toast } from "../../lib/toast";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    open: boolean;
    activeProfile: string | null;
    onClose: () => void;
    onApplied: (name: string, report: string) => void;
    onError: (msg: string | null) => void;
  }

  let {
    open,
    activeProfile = $bindable(),
    onClose,
    onApplied,
    onError,
  }: Props = $props();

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

  let saveInputEl: HTMLInputElement | undefined = $state();
  let renameInputEl: HTMLInputElement | undefined = $state();
  let importInputEl: HTMLTextAreaElement | undefined = $state();
  let fileInputEl: HTMLInputElement | undefined = $state();
  let panelEl: HTMLDivElement | undefined = $state();
  let closeBtnEl: HTMLButtonElement | undefined = $state();

  const isDragOver = $derived(dragDepth > 0);

  /** 常见进程名友好映射，作为历史方案旧数据未存 display_name 时的兜底转换。 */
  const KNOWN_APP_NAMES: Record<string, string> = {
    chrome: "Google Chrome",
    msedge: "Microsoft Edge",
    firefox: "Firefox",
    spotify: "Spotify",
    discord: "Discord",
    cloudmusic: "网易云音乐",
    qqmusic: "QQ 音乐",
    obs64: "OBS Studio",
    obs32: "OBS Studio",
    potplayermini64: "PotPlayer",
    vlc: "VLC",
    wechat: "微信",
    qq: "QQ",
    steam: "Steam",
    valorant: "Valorant",
    "valorant-win64-shipping": "Valorant",
  };

  /** 将明细行中可能残留的 .exe 进程名格式化为友好软件名。 */
  function formatDetailLine(line: string): string {
    return line.replace(/\b([A-Za-z0-9._-]+)\.exe\b/gi, (_match, stem: string) => {
      const mapped = KNOWN_APP_NAMES[stem.toLowerCase()];
      if (mapped) return mapped;
      return stem.charAt(0).toUpperCase() + stem.slice(1);
    });
  }

  function resetSubStates() {
    expandedActionName = null;
    saveFormOpen = false;
    importFormOpen = false;
    renamingName = null;
    pendingDeleteName = null;
    dragDepth = 0;
  }

  function closeDrawer() {
    resetSubStates();
    onClose();
  }

  function trapTab(e: KeyboardEvent) {
    if (!panelEl) return;
    // 表单和方案操作栏会动态替换控件，只在切换焦点时取当前可见项。
    const controls = Array.from(
      panelEl.querySelectorAll<HTMLElement>("button, input, textarea, [tabindex]"),
    ).filter((el) => el.tabIndex >= 0 && !el.matches(":disabled") && el.getClientRects().length > 0);
    const first = controls[0];
    const last = controls[controls.length - 1];
    const current = document.activeElement;
    if (!panelEl.contains(current) || current === (e.shiftKey ? first : last)) {
      e.preventDefault();
      (e.shiftKey ? last : first)?.focus();
    }
  }

  async function refreshList() {
    loadingList = true;
    try {
      profiles = await api.listProfiles();
    } finally {
      loadingList = false;
    }
  }

  $effect(() => {
    if (!open || !closeBtnEl) return;
    resetSubStates();
    closeBtnEl.focus({ preventScroll: true });
    onError(null);
    void refreshList().catch((e) => {
      onError(String(e));
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Tab") {
        trapTab(e);
        return;
      }
      if (e.key !== "Escape") return;
      e.preventDefault();
      if (renamingName) {
        renamingName = null;
      } else if (pendingDeleteName) {
        pendingDeleteName = null;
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
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  });

  function toggleItemActions(item: ProfileSummary) {
    pendingDeleteName = null;
    renamingName = null;
    expandedActionName = expandedActionName === item.name ? null : item.name;
  }

  function handleRowContextMenu(e: MouseEvent, item: ProfileSummary) {
    e.preventDefault();
    e.stopPropagation();
    pendingDeleteName = null;
    renamingName = null;
    expandedActionName = item.name;
  }

  async function applyScene(name: string) {
    if (busy) return;
    busy = true;
    onError(null);
    try {
      const report = await api.applyProfile(name);
      activeProfile = name;
      closeDrawer();
      onApplied(name, report);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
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
    onError(null);
    try {
      await api.saveProfile(name, saveIncludeDsp, false);
      await refreshList();
      activeProfile = name;
      saveFormOpen = false;
      saveDraftName = "";
      toast.ok(`已保存场景方案「${name}」`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
    } finally {
      busy = false;
    }
  }

  async function overwriteScene(item: ProfileSummary) {
    if (busy || item.is_builtin) return;
    busy = true;
    expandedActionName = null;
    onError(null);
    try {
      await api.saveProfile(item.name, item.include_dsp, true);
      await refreshList();
      activeProfile = item.name;
      toast.ok(`已用当前路由与音效配置覆盖「${item.name}」`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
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
    onError(null);
    try {
      await api.renameProfile(oldName, next);
      await refreshList();
      if (activeProfile === oldName) activeProfile = next;
      if (expandedDetailName === oldName) expandedDetailName = next;
      renamingName = null;
      toast.ok(`已重命名为「${next}」`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
    } finally {
      busy = false;
    }
  }

  async function duplicateScene(item: ProfileSummary) {
    if (busy) return;
    busy = true;
    expandedActionName = null;
    onError(null);
    try {
      const createdName = await api.duplicateProfile(item.name);
      await refreshList();
      toast.ok(`已复制为新方案「${createdName}」`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
    } finally {
      busy = false;
    }
  }

  async function copyShareConfig(item: ProfileSummary) {
    if (busy) return;
    busy = true;
    expandedActionName = null;
    onError(null);
    try {
      const json = await api.exportProfileJson(item.name);
      await navigator.clipboard.writeText(json);
      toast.ok(`已复制「${item.name}」的分享配置到剪贴板`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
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
    const MAX_FILE_BYTES = 2 * 1024 * 1024;
    if (file.size > MAX_FILE_BYTES) {
      toast.warn("配置文件过大，请选择小于 2 MB 的 JSON 文件");
      return;
    }
    const lowerName = file.name.toLowerCase();
    const isLikelyText =
      lowerName.endsWith(".json") ||
      lowerName.endsWith(".txt") ||
      file.type === "application/json" ||
      file.type.startsWith("text/") ||
      file.type === "";
    if (!isLikelyText) {
      toast.warn("仅支持导入 JSON 或文本格式的场景配置文件");
      return;
    }
    try {
      const content = (await file.text()).trim();
      if (!content) {
        toast.warn(`文件「${file.name}」内容为空`);
        return;
      }
      importJsonText = content;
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
    onError(null);
    try {
      const createdName = await api.importProfileJson(text);
      await refreshList();
      importFormOpen = false;
      importJsonText = "";
      toast.ok(`已导入场景方案「${createdName}」`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
    } finally {
      busy = false;
    }
  }

  async function confirmDeleteScene(name: string) {
    if (busy) return;
    busy = true;
    expandedActionName = null;
    onError(null);
    try {
      await api.deleteProfile(name);
      await refreshList();
      if (activeProfile === name) activeProfile = null;
      if (expandedDetailName === name) expandedDetailName = null;
      pendingDeleteName = null;
      toast.ok(`已删除场景方案「${name}」`);
    } catch (e) {
      const msg = String(e);
      onError(msg);
      toast.error(msg);
    } finally {
      busy = false;
    }
  }
</script>

{#if open}
  <div class="scene-drawer-root" data-testid="scene-drawer-overlay">
    <!-- 柔和暗色蒙层，浅色模式下彻底消除浮层与底层白卡粘连 -->
    <button
      type="button"
      class="scene-drawer-backdrop"
      aria-label="关闭场景方案抽屉"
      tabindex="-1"
      onclick={closeDrawer}
    ></button>

    <div
      class="scene-drawer-panel"
      bind:this={panelEl}
      role="dialog"
      aria-modal="true"
      aria-label="全路由场景方案"
      data-testid="profile-popover-menu"
    >
      <!-- 抽屉顶栏：标题 + 操作按钮 + 关闭键 -->
      <header class="scene-drawer-header">
        <div class="flex min-w-0 items-center gap-2">
          <span class="truncate text-[length:var(--text-base)] font-semibold" style:color="var(--text-primary)">
            全路由场景方案
          </span>
          {#if profiles.length > 0}
            <span class="tnum chip chip-neutral shrink-0">{profiles.length}</span>
          {/if}
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon h-7 w-7 shrink-0"
          aria-label="关闭场景方案面板"
          bind:this={closeBtnEl}
          title="关闭（Esc）"
          onclick={closeDrawer}
        >
          <UiIcon name="close" size={14} />
        </button>
      </header>

      <!-- 顶部快捷创建/导入栏 -->
      <div class="scene-drawer-actions">
        <button
          type="button"
          class="btn btn-primary btn-sm flex-1"
          data-testid="scene-save-trigger"
          onclick={openSaveForm}
        >
          <UiIcon name="plus" size={12} />
          <span>保存当前</span>
        </button>
        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          title="导入分享配置（支持粘贴文本或拖入文件）"
          onclick={openImportForm}
        >
          <UiIcon name="download" size={12} />
          <span>导入</span>
        </button>
      </div>

      {#if saveFormOpen}
        <div class="scene-drawer-subform" data-testid="scene-save-form">
          <div class="surface-well flex flex-col gap-2.5 rounded-xl p-3">
            <div class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
              保存当前场景方案
            </div>
            <input
              bind:this={saveInputEl}
              bind:value={saveDraftName}
              type="text"
              placeholder="方案名称（如：下班听歌 / 游戏开黑）"
              class="inpx"
              onkeydown={(e) => {
                if (e.key === "Enter") void submitSaveScene();
                if (e.key === "Escape") {
                  e.stopPropagation();
                  saveFormOpen = false;
                }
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
              <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-primary)">
                导入配置（支持粘贴文本或拖入文件）
              </span>
              <button
                type="button"
                class="btn btn-ghost btn-xs shrink-0"
                onclick={() => fileInputEl?.click()}
              >
                <UiIcon name="folder" size={11} />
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
              bind:this={importInputEl}
              bind:value={importJsonText}
              rows="4"
              placeholder={isDragOver
                ? "松开鼠标即可载入该配置文件..."
                : "粘贴分享配置文本，或直接将 .json 配置文件拖入此处..."}
              class="inpx min-h-[84px] font-mono text-[length:var(--text-2xs)]"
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

      <!-- 方案列表滚动区：设置上下留白避让边缘圆角 -->
      <div class="scene-list-scroll min-h-0 flex-1 overflow-y-auto px-3">
        {#if loadingList && profiles.length === 0}
          <div class="py-10 text-center text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
            正在加载场景方案...
          </div>
        {:else if profiles.length === 0}
          <div class="py-10 text-center text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
            暂无已保存的场景方案
          </div>
        {:else}
          <div class="flex flex-col gap-2 py-1">
            {#each profiles as item (item.name)}
              {@const isExpanded = expandedDetailName === item.name}
              {@const isActionsOpen = expandedActionName === item.name}
              {@const isRenaming = renamingName === item.name}
              <div
                class="scene-item-card"
                class:scene-item-active={activeProfile === item.name}
                role="group"
                aria-label={item.name}
                data-testid="scene-item-row"
                oncontextmenu={(e) => handleRowContextMenu(e, item)}
              >
                {#if isRenaming}
                  <div class="flex items-center gap-1.5">
                    <input
                      bind:this={renameInputEl}
                      bind:value={renameDraft}
                      type="text"
                      class="inpx h-7 flex-1 text-[length:var(--text-xs)]"
                      onkeydown={(e) => {
                        if (e.key === "Enter") void submitRename(item.name);
                        if (e.key === "Escape") {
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
                  <div class="flex items-start gap-2">
                    <button
                      type="button"
                      class="flex min-w-0 flex-1 cursor-pointer flex-col items-start gap-1.5 text-left"
                      disabled={busy}
                      onclick={() => void applyScene(item.name)}
                    >
                      <div class="flex w-full items-center gap-1.5">
                        <span
                          class="truncate text-[length:var(--text-sm)] font-semibold"
                          style:color="var(--text-primary)"
                        >
                          {item.name}
                        </span>
                        {#if item.is_builtin}
                          <span class="chip chip-neutral shrink-0">内置</span>
                        {/if}
                        {#if activeProfile === item.name}
                          <UiIcon name="check" size={13} class="ml-auto shrink-0 text-[var(--color-accent-text)]" />
                        {/if}
                      </div>

                      <div class="flex flex-wrap items-center gap-1">
                        {#if item.apply_routes}
                          <span class="tnum chip {item.app_route_count > 0 ? 'chip-accent' : 'chip-neutral'}">
                            {item.app_route_count > 0 ? `${item.app_route_count} 项路由` : "还原默认输出"}
                          </span>
                        {:else}
                          <span class="chip chip-neutral">仅调音效</span>
                        {/if}
                        {#if item.default_output_label}
                          <span class="chip chip-neutral max-w-[200px] truncate" title={item.default_output_label}>
                            默认：{item.default_output_label}
                          </span>
                        {/if}
                        {#if item.denoise_mix > 0}
                          <span class="tnum chip chip-success">降噪 {item.denoise_mix}%</span>
                        {/if}
                        {#if item.eq_enabled}
                          <span class="tnum chip chip-accent">10 段 EQ</span>
                        {/if}
                      </div>
                    </button>

                    <div class="flex shrink-0 items-center gap-1 pt-0.5">
                      {#if pendingDeleteName === item.name && !item.is_builtin}
                        <button
                          type="button"
                          class="btn btn-danger btn-xs px-2"
                          onclick={() => void confirmDeleteScene(item.name)}
                        >
                          确认删除
                        </button>
                        <button
                          type="button"
                          class="btn btn-ghost btn-xs px-1.5"
                          onclick={() => (pendingDeleteName = null)}
                        >
                          取消
                        </button>
                      {:else}
                        <button
                          type="button"
                          class="btn btn-ghost btn-icon h-7 w-7"
                          class:scene-more-active={isActionsOpen}
                          title="管理此方案"
                          aria-label={`管理方案 ${item.name}`}
                          aria-expanded={isActionsOpen}
                          data-testid="scene-more-btn"
                          onclick={(e) => {
                            e.stopPropagation();
                            toggleItemActions(item);
                          }}
                        >
                          <UiIcon name="more-horizontal" size={15} />
                        </button>
                      {/if}
                    </div>
                  </div>

                  <!-- 行内轻量操作栏：完全替代 fixed 嵌套子菜单，避免冲出抽屉底边 -->
                  {#if isActionsOpen}
                    <div
                      class="scene-inline-actions"
                      role="menu"
                      aria-label={`管理方案 ${item.name}`}
                      data-testid="scene-context-menu"
                    >
                      <button
                        type="button"
                        class="scene-action-btn"
                        onclick={() => void applyScene(item.name)}
                      >
                        <UiIcon name="play" size={12} />
                        <span>应用此方案</span>
                      </button>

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
                          onclick={() => void overwriteScene(item)}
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
                          class="scene-action-btn scene-action-danger col-span-2"
                          onclick={() => {
                            pendingDeleteName = item.name;
                            expandedActionName = null;
                          }}
                        >
                          <UiIcon name="trash" size={12} />
                          <span>删除方案</span>
                        </button>
                      {/if}
                    </div>
                  {/if}

                  {#if isExpanded}
                    <div
                      class="surface-well mt-2 flex flex-col gap-1 rounded-lg px-2.5 py-2 text-[11.5px]"
                      style:color="var(--text-secondary)"
                      data-testid="scene-detail-box"
                    >
                      {#each item.detail_lines as line}
                        <div class="tnum leading-snug">{formatDetailLine(line)}</div>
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
  </div>
{/if}

<style>
  .scene-drawer-root {
    position: fixed;
    inset: 0;
    z-index: 120;
    display: flex;
    justify-content: flex-end;
  }

  .scene-drawer-backdrop {
    position: absolute;
    inset: 0;
    border: none;
    padding: 0;
    background: rgb(0 0 0 / 0.35);
    cursor: default;
    animation: scene-backdrop-in var(--dur-normal) var(--ease-apple) both;
  }

  .scene-drawer-panel {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    width: min(392px, calc(100vw - 44px));
    height: 100%;
    overflow: hidden;
    background: var(--surface-float);
    border-left: 1px solid var(--border-float);
    box-shadow: -10px 0 32px rgb(0 0 0 / 0.32);
    animation: scene-drawer-in var(--dur-normal) var(--ease-apple) both;
  }

  :global(:root[data-theme="light"]) .scene-drawer-panel {
    box-shadow: -8px 0 24px rgb(15 23 42 / 0.14);
  }

  .scene-drawer-header {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .scene-drawer-actions {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 8px;
    padding: 10px 14px;
    border-bottom: 1px solid var(--border-subtle);
  }

  :global(:root[data-theme="light"]) .scene-drawer-actions :global(.btn-secondary) {
    box-shadow: none;
    border-color: rgb(15 23 42 / 0.1);
  }

  .scene-drawer-subform {
    flex-shrink: 0;
    padding: 10px 14px;
    border-bottom: 1px solid var(--border-subtle);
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

  /* 滚动区上下留白 8px，避免滚动条贴边压到抽屉边缘或圆角 */
  .scene-list-scroll {
    margin-block: 8px;
    scrollbar-gutter: stable;
  }
  .scene-list-scroll::-webkit-scrollbar-track {
    margin-block: 8px;
  }
  .scene-list-scroll::-webkit-scrollbar-thumb {
    background-color: var(--scrollbar-thumb);
  }

  .scene-item-card {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 10px 11px;
    background: var(--surface-card);
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      border-color var(--dur-instant) var(--ease-apple);
  }
  .scene-item-card:hover {
    background: var(--surface-card-hover);
    border-color: var(--border-default);
  }
  .scene-item-active {
    background: var(--selected-surface);
    border-color: var(--selected-border);
  }

  .scene-more-active {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }

  .scene-inline-actions {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 4px;
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .scene-action-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 6px 8px;
    border: none;
    border-radius: var(--radius-xs);
    background: transparent;
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 500;
    line-height: 1.3;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple);
  }
  .scene-action-btn:hover {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }
  .scene-action-btn:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring-soft);
  }

  .scene-action-danger {
    color: var(--color-danger-text);
  }
  .scene-action-danger:hover {
    background: var(--color-danger-soft);
    color: var(--color-danger-text);
  }

  @keyframes scene-backdrop-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @keyframes scene-drawer-in {
    from {
      opacity: 0;
      transform: translateX(28px);
    }
    to {
      opacity: 1;
      transform: translateX(0);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .scene-drawer-backdrop,
    .scene-drawer-panel {
      animation: none !important;
      transition: opacity 120ms ease !important;
      transform: none !important;
    }
  }
</style>
