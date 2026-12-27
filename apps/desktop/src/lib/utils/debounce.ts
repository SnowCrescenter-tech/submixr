/**
 * 滑块与高频操作专用防抖/节流调度器，内置单键在途串行提交、序号保护与卸载冲刷。
 */

export interface DebouncedUpdater<T> {
  /** 安排一次尾部防抖触发（取消尚在等待的旧定时器） */
  scheduleTrailing: (value: T) => void;
  /** 节流模式：若无活动定时器则排期；已有定时器时仅刷新待提交最新值 */
  scheduleThrottled: (value: T) => void;
  /** 立即清空排队定时器并立刻执行一次提交 */
  commitNow: (value: T) => void;
  /** 冲刷尚未提交的挂起值（用于组件卸载时保留末次有效操作） */
  flush: () => void;
  /** 取消排队中的定时器（丢弃未发送的值） */
  cancel: () => void;
}

/** 创建单键串行最新值防抖/节流更新器：同一时刻仅允许一次在途异步写入，防止旧响应覆写新值 */
export function createLatestUpdater<T>(
  delayMs: number,
  onFlush: (value: T) => void | Promise<void>,
): DebouncedUpdater<T> {
  let timer: number | undefined;
  let hasPending = false;
  let pending!: T;
  let inFlight = false;

  function clearTimer() {
    if (timer !== undefined) {
      window.clearTimeout(timer);
      timer = undefined;
    }
  }

  async function drain() {
    if (inFlight || !hasPending) return;
    inFlight = true;
    try {
      while (hasPending) {
        const value = pending;
        hasPending = false;
        await onFlush(value);
      }
    } finally {
      inFlight = false;
      if (hasPending && timer === undefined) {
        void drain();
      }
    }
  }

  return {
    scheduleTrailing(value: T) {
      pending = value;
      hasPending = true;
      clearTimer();
      timer = window.setTimeout(() => {
        timer = undefined;
        void drain();
      }, delayMs);
    },

    scheduleThrottled(value: T) {
      pending = value;
      hasPending = true;
      if (timer !== undefined || inFlight) return;
      timer = window.setTimeout(() => {
        timer = undefined;
        void drain();
      }, delayMs);
    },

    commitNow(value: T) {
      clearTimer();
      pending = value;
      hasPending = true;
      void drain();
    },

    flush() {
      clearTimer();
      if (hasPending) {
        void drain();
      }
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
  flushAll: () => void;
  cancelAll: () => void;
}

/** 创建按 key 隔离的串行最新值节流更新器（适用于多频段均衡器/列表滑块） */
export function createKeyedUpdater<K, V>(
  delayMs: number,
  onFlush: (key: K, value: V) => void | Promise<void>,
): KeyedUpdater<K, V> {
  const timers = new Map<K, number>();
  const pending = new Map<K, V>();
  const inFlight = new Set<K>();

  async function drainKey(key: K) {
    if (inFlight.has(key) || !pending.has(key)) return;
    inFlight.add(key);
    try {
      while (pending.has(key)) {
        const latest = pending.get(key) as V;
        pending.delete(key);
        await onFlush(key, latest);
      }
    } finally {
      inFlight.delete(key);
      if (pending.has(key) && !timers.has(key)) {
        void drainKey(key);
      }
    }
  }

  return {
    scheduleThrottled(key: K, value: V) {
      pending.set(key, value);
      if (timers.has(key) || inFlight.has(key)) return;
      const tid = window.setTimeout(() => {
        timers.delete(key);
        void drainKey(key);
      }, delayMs);
      timers.set(key, tid);
    },

    commitNow(key: K, value: V) {
      const tid = timers.get(key);
      if (tid !== undefined) {
        window.clearTimeout(tid);
        timers.delete(key);
      }
      pending.set(key, value);
      void drainKey(key);
    },

    flushAll() {
      for (const tid of timers.values()) {
        window.clearTimeout(tid);
      }
      timers.clear();
      for (const key of pending.keys()) {
        void drainKey(key);
      }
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
