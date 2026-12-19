/** 单个目标只允许一次在途写入，慢设备不能让旧写入在松手后反向覆盖最终值。 */
export function createVolumeUpdater<K>(
  write: (key: K, value: number) => Promise<number | boolean>,
  onError: (error: unknown, key: K) => void,
  onApplied?: (key: K, actual: number, committed: boolean) => void,
) {
  const latest = new Map<K, { value: number; committed: boolean }>();
  const writing = new Set<K>();
  const timers = new Map<K, number>();
  let readOverrides: Map<K, number> | undefined;
  let disposed = false;

  async function flush(key: K) {
    const request = latest.get(key);
    if (!request || writing.has(key) || timers.has(key)) return;
    writing.add(key);
    try {
      const result = await write(key, request.value);
      if (result === false) throw new Error("目标已不可用，音量未更新");
      if (!disposed && latest.get(key) === request) {
        const actual = result === true ? request.value : result;
        readOverrides?.set(key, actual);
        onApplied?.(key, actual, request.committed);
      }
    } catch (error) {
      if (!disposed && latest.get(key) === request) {
        latest.delete(key);
        onError(error, key);
      }
    } finally {
      writing.delete(key);
      if (latest.get(key) === request) latest.delete(key);
      else if (latest.has(key)) void flush(key);
    }
  }

  function flushNow(key: K) {
    window.clearTimeout(timers.get(key));
    timers.delete(key);
    void flush(key);
  }

  function flushAll() {
    for (const key of timers.keys()) flushNow(key);
  }

  return {
    scheduleThrottled(key: K, value: number) {
      latest.set(key, { value, committed: false });
      if (timers.has(key)) return;
      timers.set(key, window.setTimeout(() => flushNow(key), 40));
    },
    commitNow(key: K, value: number) {
      latest.set(key, { value, committed: true });
      flushNow(key);
    },
    pendingValue: (key: K) => latest.get(key)?.value,
    // 只合并最新的一次后台读取。读取过程中完成的写入也比这份快照更新。
    beginRead() {
      const applied = new Map<K, number>();
      readOverrides = applied;
      return (key: K) => latest.get(key)?.value ?? applied.get(key);
    },
    endRead() {
      readOverrides = undefined;
    },
    // 失焦或切换页面时可能收不到原生 change 事件，保留最后一次有效输入。
    flushAll,
    dispose() {
      disposed = true;
      flushAll();
    },
  };
}

// 延续现有微调规则，滚轮步长与具体的音量写入接口无关。
export const STEP_NORMAL = 0.02;
export const STEP_FINE = 0.01;
export const STEP_COARSE = 0.05;

export function wheelStep(e: WheelEvent): number {
  if (!e.deltaY || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return 0;
  const magnitude = e.ctrlKey ? STEP_COARSE : e.shiftKey ? STEP_FINE : STEP_NORMAL;
  return e.deltaY < 0 ? magnitude : -magnitude;
}

/** 为每条滑块独立累积触控板的像素增量，方向或修饰键改变后重新起算。 */
export function createVolumeWheel() {
  let pixels = 0;
  let lastAt = 0;
  let lastStep = 0;
  return (event: WheelEvent, step = wheelStep(event)): number => {
    if (step !== lastStep || event.timeStamp - lastAt > 200) pixels = 0;
    lastStep = step;
    lastAt = event.timeStamp;
    if (!step) return 0;
    // 行、页单位与传统鼠标的大增量均作为单次刻度，避免一次事件跨越多个档位。
    if (event.deltaMode !== 0 || Math.abs(event.deltaY) >= 40) {
      pixels = 0;
      return step;
    }
    pixels += Math.abs(event.deltaY);
    if (pixels < 40) return 0;
    pixels -= 40;
    return step;
  };
}
