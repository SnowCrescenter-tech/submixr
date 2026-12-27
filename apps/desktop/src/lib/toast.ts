/**
 * 全局悬浮 Toast 状态管理（Zero Layout Shift）。
 *
 * 仅用于瞬态操作反馈与轻量撤销提示；常驻警告与带复杂恢复操作的错误仍由 AlertBanner 承载。
 */

import { onVisibilityChange, visible } from "./ticker";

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
  exiting?: boolean;
}

export interface ToastOptions {
  kind?: ToastKind;
  durationMs?: number;
  action?: ToastAction;
}

type ToastListener = (items: ToastItem[]) => void;

const DEFAULT_DURATION_MS = 2500;
const ACTION_DEFAULT_DURATION_MS = 5000;
const MAX_VISIBLE_TOASTS = 3;
const EXIT_ANIMATION_MS = 150;

interface TimerState {
  handle?: number;
  remainingMs: number;
  startedAt: number;
  pausedByUser: boolean;
}

let nextId = 1;
let items: ToastItem[] = [];
const listeners = new Set<ToastListener>();
const timerStates = new Map<number, TimerState>();
const exitTimers = new Map<number, number>();
let visibilityHookInstalled = false;

function ensureVisibilityHook(): void {
  if (visibilityHookInstalled || typeof window === "undefined") return;
  visibilityHookInstalled = true;
  onVisibilityChange((isVisible) => {
    if (!isVisible) {
      pauseAllForHidden();
    } else {
      resumeAllForVisible();
    }
  });
}

function notify(): void {
  const snapshot = items.map((item) => ({ ...item }));
  for (const fn of listeners) {
    try {
      fn(snapshot);
    } catch {
      /* 单个订阅方异常不得阻塞其他订阅者 */
    }
  }
}

function clearDismissHandle(id: number): void {
  const st = timerStates.get(id);
  if (st?.handle !== undefined && typeof window !== "undefined") {
    window.clearTimeout(st.handle);
    st.handle = undefined;
  }
}

function clearExitHandle(id: number): void {
  const handle = exitTimers.get(id);
  if (handle !== undefined && typeof window !== "undefined") {
    window.clearTimeout(handle);
  }
  exitTimers.delete(id);
}

function removeImmediately(id: number): void {
  clearDismissHandle(id);
  timerStates.delete(id);
  clearExitHandle(id);
  const prevLen = items.length;
  items = items.filter((item) => item.id !== id);
  if (items.length !== prevLen) {
    notify();
  }
}

function startTimer(id: number, durationMs: number): void {
  clearDismissHandle(id);
  if (durationMs <= 0 || typeof window === "undefined") return;
  const st: TimerState = {
    remainingMs: durationMs,
    startedAt: Date.now(),
    pausedByUser: false,
  };
  timerStates.set(id, st);
  if (!visible()) return;
  st.handle = window.setTimeout(() => {
    dismissToast(id);
  }, durationMs);
}

function pauseAllForHidden(): void {
  const now = Date.now();
  for (const [id, st] of timerStates) {
    if (st.handle !== undefined) {
      const elapsed = Math.max(0, now - st.startedAt);
      st.remainingMs = Math.max(400, st.remainingMs - elapsed);
      clearDismissHandle(id);
    }
  }
}

function resumeAllForVisible(): void {
  for (const [id, st] of timerStates) {
    if (st.pausedByUser || st.handle !== undefined || st.remainingMs <= 0) continue;
    st.startedAt = Date.now();
    st.handle = window.setTimeout(() => {
      dismissToast(id);
    }, st.remainingMs);
  }
}

/** 展示一条底部悬浮 Toast，返回唯一 ID 可用于手动关闭。 */
export function showToast(message: string, options: ToastOptions = {}): number {
  ensureVisibilityHook();
  const text = message.trim();
  if (!text) return -1;

  const kind: ToastKind = options.kind ?? "ok";
  const durationMs =
    options.durationMs ?? (options.action ? ACTION_DEFAULT_DURATION_MS : DEFAULT_DURATION_MS);

  // 同文案同类型去重：直接刷新计时器，避免连续点击导致胶囊刷屏
  const existing = items.find((item) => !item.exiting && item.kind === kind && item.message === text);
  if (existing) {
    existing.action = options.action;
    existing.durationMs = durationMs;
    items = [...items.filter((item) => item.id !== existing.id), existing];
    startTimer(existing.id, durationMs);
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
    exiting: false,
  };

  items = [...items, nextItem];
  // 限制同时可见上限，防止极端高频操作遮挡底栏内容
  const activeItems = items.filter((item) => !item.exiting);
  if (activeItems.length > MAX_VISIBLE_TOASTS) {
    const excess = activeItems.length - MAX_VISIBLE_TOASTS;
    for (let i = 0; i < excess; i++) {
      removeImmediately(activeItems[i].id);
    }
  }

  startTimer(id, durationMs);
  notify();
  return id;
}

/** 平滑退场并移除指定 ID 的 Toast。 */
export function dismissToast(id: number): void {
  clearDismissHandle(id);
  timerStates.delete(id);
  const target = items.find((item) => item.id === id);
  if (!target || target.exiting) return;
  target.exiting = true;
  notify();
  clearExitHandle(id);
  if (typeof window === "undefined") {
    removeImmediately(id);
    return;
  }
  const handle = window.setTimeout(() => {
    removeImmediately(id);
  }, EXIT_ANIMATION_MS);
  exitTimers.set(id, handle);
}

/** 清空全部 Toast。 */
export function clearToasts(): void {
  for (const id of [...timerStates.keys()]) {
    clearDismissHandle(id);
  }
  timerStates.clear();
  for (const id of [...exitTimers.keys()]) {
    clearExitHandle(id);
  }
  if (items.length > 0) {
    items = [];
    notify();
  }
}

/** 鼠标悬停或键盘获焦时暂停自动消失倒计时，避免用户点击撤销动作前意外消失。 */
export function pauseToastTimer(id: number): void {
  const st = timerStates.get(id);
  if (!st) return;
  st.pausedByUser = true;
  if (st.handle !== undefined) {
    const elapsed = Math.max(0, Date.now() - st.startedAt);
    st.remainingMs = Math.max(800, st.remainingMs - elapsed);
    clearDismissHandle(id);
  }
}

/** 鼠标离开且键盘失焦后恢复自动消失倒计时。 */
export function resumeToastTimer(id: number): void {
  const st = timerStates.get(id);
  const found = items.find((item) => item.id === id && !item.exiting);
  if (!st || !found || found.durationMs <= 0) return;
  st.pausedByUser = false;
  if (!visible()) return;
  const delay = Math.max(1200, Math.min(st.remainingMs, 2000));
  st.remainingMs = delay;
  st.startedAt = Date.now();
  clearDismissHandle(id);
  st.handle = window.setTimeout(() => {
    dismissToast(id);
  }, delay);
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
