/**
 * 全局悬浮 Toast 状态管理（Zero Layout Shift）。
 *
 * 仅用于瞬态操作反馈与轻量撤销提示；常驻警告与带复杂恢复操作的错误仍由 AlertBanner 承载。
 */

export type ToastKind = "ok" | "info" | "warn" | "error";

export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface ToastItem {
  id: number;
  kind: ToastKind;
  message: string;
  action?: ToastAction;
  durationMs: number;
}

export interface ToastOptions {
  kind?: ToastKind;
  durationMs?: number;
  action?: ToastAction;
}

type ToastListener = (items: ToastItem[]) => void;

const DEFAULT_DURATION_MS = 2500;
const ACTION_DEFAULT_DURATION_MS = 4500;
const MAX_VISIBLE_TOASTS = 3;

let nextId = 1;
let items: ToastItem[] = [];
const listeners = new Set<ToastListener>();
const timers = new Map<number, number>();

function notify(): void {
  const snapshot = [...items];
  for (const fn of listeners) {
    try {
      fn(snapshot);
    } catch {
      /* 单个订阅方异常不得阻塞其他订阅者 */
    }
  }
}

function clearTimer(id: number): void {
  const handle = timers.get(id);
  if (handle !== undefined && typeof window !== "undefined") {
    window.clearTimeout(handle);
  }
  timers.delete(id);
}

function scheduleDismiss(id: number, durationMs: number): void {
  clearTimer(id);
  if (durationMs <= 0 || typeof window === "undefined") return;
  const handle = window.setTimeout(() => {
    dismissToast(id);
  }, durationMs);
  timers.set(id, handle);
}

/** 展示一条底部悬浮 Toast，返回唯一 ID 可用于手动关闭。 */
export function showToast(message: string, options: ToastOptions = {}): number {
  const text = message.trim();
  if (!text) return -1;

  const kind: ToastKind = options.kind ?? "ok";
  const durationMs =
    options.durationMs ?? (options.action ? ACTION_DEFAULT_DURATION_MS : DEFAULT_DURATION_MS);

  // 同文案同类型去重：直接刷新计时器，避免连续点击导致胶囊刷屏
  const existing = items.find((item) => item.kind === kind && item.message === text);
  if (existing) {
    existing.action = options.action;
    existing.durationMs = durationMs;
    items = [...items.filter((item) => item.id !== existing.id), existing];
    scheduleDismiss(existing.id, durationMs);
    notify();
    return existing.id;
  }

  const id = nextId++;
  const nextItem: ToastItem = {
    id,
    kind,
    message: text,
    action: options.action,
    durationMs,
  };

  items = [...items, nextItem];
  // 限制同时可见上限，防止极端高频操作遮挡底栏内容
  while (items.length > MAX_VISIBLE_TOASTS) {
    const dropped = items.shift();
    if (dropped) clearTimer(dropped.id);
  }

  scheduleDismiss(id, durationMs);
  notify();
  return id;
}

/** 立即移除指定 ID 的 Toast。 */
export function dismissToast(id: number): void {
  clearTimer(id);
  const prevLen = items.length;
  items = items.filter((item) => item.id !== id);
  if (items.length !== prevLen) {
    notify();
  }
}

/** 清空全部 Toast。 */
export function clearToasts(): void {
  for (const id of timers.keys()) {
    clearTimer(id);
  }
  if (items.length > 0) {
    items = [];
    notify();
  }
}

/** 鼠标悬停时暂停自动消失倒计时，避免用户点击撤销动作前意外消失。 */
export function pauseToastTimer(id: number): void {
  clearTimer(id);
}

/** 鼠标离开后恢复自动消失倒计时。 */
export function resumeToastTimer(id: number): void {
  const found = items.find((item) => item.id === id);
  if (!found || found.durationMs <= 0) return;
  scheduleDismiss(id, Math.min(found.durationMs, 1800));
}

/** 订阅 Toast 队列变化，立即回放当前列表并返回取消订阅函数。 */
export function subscribeToasts(fn: ToastListener): () => void {
  listeners.add(fn);
  fn([...items]);
  return () => {
    listeners.delete(fn);
  };
}

export const toast = {
  show: showToast,
  ok: (message: string, options: Omit<ToastOptions, "kind"> = {}) =>
    showToast(message, { ...options, kind: "ok" }),
  info: (message: string, options: Omit<ToastOptions, "kind"> = {}) =>
    showToast(message, { ...options, kind: "info" }),
  warn: (message: string, options: Omit<ToastOptions, "kind"> = {}) =>
    showToast(message, { ...options, kind: "warn" }),
  error: (message: string, options: Omit<ToastOptions, "kind"> = {}) =>
    showToast(message, { ...options, kind: "error" }),
  dismiss: dismissToast,
  clear: clearToasts,
};
