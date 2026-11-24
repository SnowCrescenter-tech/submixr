/**
 * Tauri 事件监听生命周期统一封装（自动在浏览器 mock 下跳过并在清理时安全解绑）。
 */
import { listen } from "@tauri-apps/api/event";
import { BROWSER_MOCK } from "./api/transport";

export type TauriEventHandler<T = unknown> = (payload: T) => void;

export type EventBinding<T = unknown> = readonly [event: string, handler: TauriEventHandler<T>];

/**
 * 批量注册多个 Tauri 后端事件并返回一个同步注销函数。
 * 即使异步 `listen` 尚未 resolve 就触发卸载，也会在 resolve 后立刻解绑。
 */
export function subscribeTauriEvents(bindings: ReadonlyArray<EventBinding<unknown>>): () => void {
  if (BROWSER_MOCK || bindings.length === 0) {
    return () => {};
  }

  let disposed = false;
  const unlisteners: Array<() => void> = [];

  for (const [event, handler] of bindings) {
    listen(event, (ev) => {
      if (!disposed) handler(ev.payload);
    })
      .then((unlisten) => {
        if (disposed) {
          unlisten();
        } else {
          unlisteners.push(unlisten);
        }
      })
      .catch(() => {});
  }

  return () => {
    disposed = true;
    while (unlisteners.length > 0) {
      unlisteners.pop()?.();
    }
  };
}
