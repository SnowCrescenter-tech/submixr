/**
 * 滑块与高频操作专用防抖/节流调度器，统一负责定时器清理与卸载销毁。
 */

export interface DebouncedUpdater<T> {
  /** 安排一次尾部防抖触发（取消尚在等待的旧定时器） */
  scheduleTrailing: (value: T) => void;
  /** 节流模式：若无活动定时器则排期；已有定时器时仅刷新待提交最新值 */
  scheduleThrottled: (value: T) => void;
  /** 立即清空排队定时器并立刻执行一次提交 */
  commitNow: (value: T) => void;
  /** 取消排队中的定时器（组件卸载时调用） */
  cancel: () => void;
}

/** 创建单键最新值防抖/节流更新器 */
export function createLatestUpdater<T>(
  delayMs: number,
  onFlush: (value: T) => void | Promise<void>,
): DebouncedUpdater<T> {
  let timer: number | undefined;
  let hasPending = false;
  let pending!: T;

  function clearTimer() {
    if (timer !== undefined) {
      window.clearTimeout(timer);
      timer = undefined;
    }
  }

  return {
    scheduleTrailing(value: T) {
      pending = value;
      hasPending = true;
      clearTimer();
      timer = window.setTimeout(() => {
        timer = undefined;
        if (hasPending) {
          hasPending = false;
          void onFlush(pending);
        }
      }, delayMs);
    },

    scheduleThrottled(value: T) {
      pending = value;
      hasPending = true;
      if (timer !== undefined) return;
      timer = window.setTimeout(() => {
        timer = undefined;
        if (hasPending) {
          hasPending = false;
          void onFlush(pending);
        }
      }, delayMs);
    },

    commitNow(value: T) {
      clearTimer();
      hasPending = false;
      pending = value;
      void onFlush(value);
    },

    cancel() {
      clearTimer();
      hasPending = false;
    },
  };
}

export interface KeyedUpdater<K, V> {
  scheduleThrottled: (key: K, value: V) => void;
  commitNow: (key: K, value: V) => void;
  cancelAll: () => void;
}

/** 创建按 key 隔离的最新值节流更新器（适用于列表/多频段滑块） */
export function createKeyedUpdater<K, V>(
  delayMs: number,
  onFlush: (key: K, value: V) => void | Promise<void>,
): KeyedUpdater<K, V> {
  const timers = new Map<K, number>();
  const pending = new Map<K, V>();

  return {
    scheduleThrottled(key: K, value: V) {
      pending.set(key, value);
      if (timers.has(key)) return;
      const tid = window.setTimeout(() => {
        timers.delete(key);
        const latest = pending.get(key);
        if (latest !== undefined) {
          pending.delete(key);
          void onFlush(key, latest);
        }
      }, delayMs);
      timers.set(key, tid);
    },

    commitNow(key: K, value: V) {
      const tid = timers.get(key);
      if (tid !== undefined) {
        window.clearTimeout(tid);
        timers.delete(key);
      }
      pending.delete(key);
      void onFlush(key, value);
    },

    cancelAll() {
      for (const tid of timers.values()) {
        window.clearTimeout(tid);
      }
      timers.clear();
      pending.clear();
    },
  };
}
