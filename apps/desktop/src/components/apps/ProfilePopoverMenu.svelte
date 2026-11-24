<script lang="ts">
  /**
   * 设备输出配方快速切换与保存浮层菜单（附于「多媒体控制」工具栏）。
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

  let profileMenuOpen = $state(false);
  let profiles = $state<ProfileSummary[]>([]);
  let profileBusy = $state(false);
  let savingFormOpen = $state(false);
  let savingDraftName = $state("");
  let pendingDeleteName = $state<string | null>(null);
  let saveInputEl: HTMLInputElement | undefined = $state();
  let profileWrapEl: HTMLDivElement | undefined = $state();

  $effect(() => {
    if (!profileMenuOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (profileWrapEl && target && !profileWrapEl.contains(target)) {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        profileMenuOpen = false;
        savingFormOpen = false;
        pendingDeleteName = null;
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKey);
    };
  });

  async function toggleProfileMenu() {
    profileMenuOpen = !profileMenuOpen;
    savingFormOpen = false;
    pendingDeleteName = null;
    if (profileMenuOpen) {
      onError(null);
      try {
        profiles = await api.listProfiles();
      } catch (e) {
        onError(String(e));
      }
    }
  }

  async function pickProfile(name: string) {
    profileBusy = true;
    onError(null);
    try {
      const report = await api.applyProfile(name);
      activeProfile = name;
      profileMenuOpen = false;
      onApplied(name, report);
    } catch (e) {
      onError(String(e));
    } finally {
      profileBusy = false;
    }
  }

  async function startSaveProfile() {
    savingFormOpen = true;
    savingDraftName = "";
    pendingDeleteName = null;
    await tick();
    saveInputEl?.focus();
  }

  async function submitSaveProfile() {
    const name = savingDraftName.trim();
    if (!name || profileBusy) return;
    profileBusy = true;
    onError(null);
    try {
      await api.saveProfile(name);
      profiles = await api.listProfiles();
      activeProfile = name;
      savingFormOpen = false;
      savingDraftName = "";
    } catch (e) {
      onError(String(e));
    } finally {
      profileBusy = false;
    }
  }

  async function confirmDeleteProfile(name: string) {
    profileBusy = true;
    onError(null);
    try {
      await api.deleteProfile(name);
      profiles = await api.listProfiles();
      if (activeProfile === name) activeProfile = null;
      pendingDeleteName = null;
    } catch (e) {
      onError(String(e));
    } finally {
      profileBusy = false;
    }
  }
</script>

<div bind:this={profileWrapEl} class="relative">
  <button
    type="button"
    class="btn btn-secondary btn-sm h-7 gap-1 px-2.5"
    data-testid="profile-menu-btn"
    onclick={toggleProfileMenu}
    title="应用或保存设备输出配方"
  >
    <UiIcon name="layers" size={12} />
    <span>{activeProfile ?? "设备配方"}</span>
    <UiIcon name={profileMenuOpen ? "chevron-up" : "chevron-down"} size={11} />
  </button>

  {#if profileMenuOpen}
    <div class="profile-popover" role="menu" data-testid="profile-popover-menu">
      <div class="flex items-center justify-between px-3 py-2">
        <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
          设备配方
        </span>
        {#if !savingFormOpen}
          <button
            type="button"
            class="btn btn-ghost btn-sm h-6 px-2 text-[var(--color-accent-text)]"
            onclick={startSaveProfile}
          >
            <UiIcon name="plus" size={10} />
            <span>保存当前</span>
          </button>
        {/if}
      </div>

      {#if savingFormOpen}
        <div class="mx-2 mb-1.5 rounded-lg p-2" style:background="var(--surface-inset)">
          <input
            bind:this={saveInputEl}
            bind:value={savingDraftName}
            type="text"
            placeholder="配方名称（如 夜间观影）"
            class="inpx"
            onkeydown={(e) => {
              if (e.key === "Enter") void submitSaveProfile();
              if (e.key === "Escape") savingFormOpen = false;
            }}
          />
          <div class="mt-1.5 flex justify-end gap-1">
            <button type="button" class="btn btn-ghost btn-sm" onclick={() => (savingFormOpen = false)}>
              取消
            </button>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={!savingDraftName.trim() || profileBusy}
              onclick={submitSaveProfile}
            >
              保存
            </button>
          </div>
        </div>
      {/if}

      <div class="max-h-60 overflow-y-auto px-1 pb-1.5">
        {#each profiles as p (p.name)}
          <div class="profile-item-row">
            <button
              type="button"
              class="flex min-w-0 flex-1 items-center gap-1.5 text-left"
              disabled={profileBusy}
              onclick={() => pickProfile(p.name)}
            >
              <div class="min-w-0 flex-1">
                <div class="truncate text-[length:var(--text-xs)] font-medium" style:color="var(--text-primary)">
                  {p.name}
                </div>
                <div class="truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {p.description}
                </div>
              </div>
              {#if activeProfile === p.name}
                <UiIcon name="check" size={12} class="shrink-0 text-[var(--color-accent-text)]" />
              {/if}
            </button>
            {#if !p.is_builtin}
              {#if pendingDeleteName === p.name}
                <button
                  type="button"
                  class="btn btn-danger btn-sm h-5 px-1.5"
                  onclick={() => confirmDeleteProfile(p.name)}
                >
                  删除
                </button>
              {:else}
                <button
                  type="button"
                  class="btn btn-ghost btn-icon h-5 w-5"
                  onclick={() => (pendingDeleteName = p.name)}
                  aria-label="删除配方"
                >
                  <UiIcon name="trash" size={11} />
                </button>
              {/if}
            {/if}
          </div>
        {/each}
      </div>
    </div>
  {/if}
</div>

<style>
  .profile-popover {
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    z-index: 65;
    width: 248px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
  }

  .profile-item-row {
    display: flex;
    align-items: center;
    gap: 6px;
    border-radius: var(--radius-xs);
    padding: 6px 8px;
    transition: background-color var(--dur-instant) var(--ease-apple);
  }
  .profile-item-row:hover {
    background: var(--surface-inset-hover);
  }
</style>
