<script lang="ts">
  /**
   * 卸载向导第 3 步：完成提示与告警摘要。
   */
  interface Props {
    finishError: string | null;
    finishWarning: string | null;
    uninstallDriver: boolean;
  }

  let { finishError, finishWarning, uninstallDriver }: Props = $props();

  const successDescription = $derived(
    uninstallDriver
      ? "Submixr 主程序及虚拟音频驱动已从您的电脑中安全移除。"
      : "Submixr 主程序已从您的电脑中安全移除。",
  );
</script>

<div class="flex flex-1 flex-col justify-center gap-4" data-testid="installer-uninstall-done">
  <section class="wiz-surface p-5">
    <h2 class="wiz-hero-title">
      {finishError ? "卸载遇到异常" : "Submixr 已卸载"}
    </h2>
    <p class="mt-1.5 text-[length:var(--text-sm)]" style:color="var(--text-secondary)">
      {finishError ?? successDescription}
    </p>
  </section>
  {#if finishWarning}
    <div class="wiz-surface px-4 py-3 text-[length:var(--text-xs)] notice-warn notice-warn-text">
      {finishWarning}
    </div>
  {/if}
</div>
