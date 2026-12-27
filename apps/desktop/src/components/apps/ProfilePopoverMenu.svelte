<script lang="ts">
  /**
   * 全路由场景方案（Audio Scenes）工具栏触发按钮。
   * 点击后从窗口右侧滑出 SceneDrawer 抽屉，承接方案切换、明细查看、保存与导入管理。
   */
  import UiIcon from "../icons/UiIcon.svelte";
  import SceneDrawer from "./SceneDrawer.svelte";

  interface Props {
    activeProfile: string | null;
    onApplied: (name: string, report: string) => void;
  }

  let { activeProfile = $bindable(), onApplied }: Props = $props();

  let drawerOpen = $state(false);
  let triggerEl: HTMLButtonElement;

  function closeDrawer() {
    drawerOpen = false;
    triggerEl?.focus({ preventScroll: true });
  }
</script>

<div class="relative">
  <button
    bind:this={triggerEl}
    type="button"
    class="btn btn-secondary gap-1.5 px-2.5"
    data-testid="profile-menu-btn"
    aria-haspopup="dialog"
    aria-expanded={drawerOpen}
    onclick={() => (drawerOpen = !drawerOpen)}
    title={activeProfile ? `当前场景方案：${activeProfile}（点击打开方案抽屉）` : "打开全路由场景方案抽屉"}
  >
    <UiIcon name="layers" size={13} />
    <span class="max-w-[118px] truncate">{activeProfile ?? "场景方案"}</span>
    <UiIcon
      name="chevron-down"
      size={11}
      class="transition-transform duration-150 {drawerOpen ? 'rotate-180' : ''}"
    />
  </button>

  <SceneDrawer
    open={drawerOpen}
    bind:activeProfile
    onClose={closeDrawer}
    {onApplied}
  />
</div>
