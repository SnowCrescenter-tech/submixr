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
    onError: (msg: string | null) => void;
  }

  let { activeProfile = $bindable(), onApplied, onError }: Props = $props();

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
    title="打开全路由场景方案抽屉"
  >
    <UiIcon name="layers" size={13} />
    <span class="max-w-[118px] truncate">{activeProfile ?? "场景方案"}</span>
    <UiIcon name={drawerOpen ? "chevron-up" : "chevron-down"} size={11} />
  </button>

  <SceneDrawer
    open={drawerOpen}
    bind:activeProfile
    onClose={closeDrawer}
    {onApplied}
    {onError}
  />
</div>
