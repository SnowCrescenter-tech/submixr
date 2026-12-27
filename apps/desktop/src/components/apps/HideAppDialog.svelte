<script lang="ts">
  const idPrefix = $props.id();
  let dialog: HTMLDialogElement;
  let cancelBtn: HTMLButtonElement;
  let label = $state("");

  // 原生模态对话框负责焦点约束、Esc 取消及关闭后的焦点恢复；破坏性确认默认聚焦安全按钮「取消」。
  export function confirmHide(name: string): Promise<boolean> {
    if (!dialog) return Promise.resolve(false);
    if (dialog.open) return Promise.resolve(false);
    label = name;
    dialog.returnValue = "";
    return new Promise((resolve) => {
      dialog.addEventListener("close", () => resolve(dialog.returnValue === "hide"), { once: true });
      dialog.showModal();
      cancelBtn?.focus({ preventScroll: true });
    });
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="{idPrefix}-heading"
  aria-describedby="{idPrefix}-desc"
  class="card m-auto w-[340px] max-w-[90%] p-5"
  data-testid="hide-app-dialog"
>
  <form method="dialog">
    <h2 id="{idPrefix}-heading" class="break-all text-[length:var(--text-base)] font-semibold">
      隐藏「{label}」并释放路由？
    </h2>
    <p id="{idPrefix}-desc" class="mt-2 text-[length:var(--text-sm)] leading-relaxed" style:color="var(--text-secondary)">
      该应用将从列表隐藏并恢复跟随系统默认输出。刚隐藏时可在底部提示中立即撤销；之后也可在「设置」中恢复显示。
    </p>
    <div class="mt-4 flex justify-end gap-2">
      <button bind:this={cancelBtn} class="btn btn-secondary" value="cancel">取消</button>
      <button class="btn btn-danger" value="hide" data-testid="detail-confirm-blacklist-btn">隐藏应用</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    color: var(--text-primary);
    background: var(--surface-float);
    border-color: var(--border-float);
    box-shadow: var(--shadow-float);
  }
</style>
