<script lang="ts">
  let dialog: HTMLDialogElement;
  let label = $state("");

  // 原生模态对话框负责焦点约束、Esc 取消及关闭后的焦点恢复。
  export function confirmHide(name: string): Promise<boolean> {
    label = name;
    dialog.returnValue = "";
    return new Promise((resolve) => {
      dialog.addEventListener("close", () => resolve(dialog.returnValue === "hide"), { once: true });
      dialog.showModal();
    });
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="hide-heading"
  aria-describedby="hide-description"
  class="card m-auto w-[340px] max-w-[90%] p-5"
  data-testid="hide-app-dialog"
>
  <form method="dialog">
    <h2 id="hide-heading" class="break-all text-[length:var(--text-base)] font-semibold">
      隐藏「{label}」并释放路由？
    </h2>
    <p id="hide-description" class="mt-2 text-[length:var(--text-sm)] leading-relaxed" style:color="var(--text-secondary)">
      应用将加入黑名单，恢复跟随系统默认输出。隐藏后可在提示中撤销并恢复原路由。在设置中移出黑名单只恢复显示。
    </p>
    <div class="mt-4 flex justify-end gap-2">
      <button class="btn btn-secondary" value="cancel">取消</button>
      <button class="btn btn-danger" value="hide" data-testid="detail-confirm-blacklist-btn">隐藏并释放路由</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    color: var(--text-primary);
    background: var(--surface-card);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 32%);
  }
</style>
