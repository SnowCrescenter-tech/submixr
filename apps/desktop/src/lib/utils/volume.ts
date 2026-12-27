import type { AppRow } from "../api/types";

// 每个工作区窗口独立维护本地待写记录，与跨窗事件共用一次读取期间的回放顺序。
type VolumeEvent = { hash: number; volume: number } | { hash: number; muted: boolean }
  | { exe: string; endpoint: string; gain: number };
const pending = new Map<string, VolumeEvent>();
let replay: unknown[] | undefined;

export function replayLocalVolume(events?: unknown[]) {
  replay = events;
  if (events) events.push(...pending.values());
}

function changeKey(event: VolumeEvent) {
  return "exe" in event ? branchKey(event.exe, event.endpoint)
    : `${event.hash}:${"muted" in event ? "mute" : "volume"}`;
}

function record(event: VolumeEvent) {
  pending.set(changeKey(event), event);
  replay?.push(event);
}

function release(event: VolumeEvent) {
  const key = changeKey(event);
  if (pending.get(key) === event) pending.delete(key);
}

/** 对侧窗口较早发出的音量事件可能迟到，只拦截本地仍在写入的同一个参数。 */
export function hasPendingVolume(payload: unknown): boolean {
  if (!payload || typeof payload !== "object") return false;
  const { exe, endpoint, gain, hash, volume, muted } = payload as Record<string, unknown>;
  if (typeof hash === "number") {
    if (typeof volume === "number") return pending.has(changeKey({ hash, volume }));
    if (typeof muted === "boolean") return pending.has(changeKey({ hash, muted }));
  }
  return typeof exe === "string" && typeof endpoint === "string" && typeof gain === "number"
    && pending.has(branchKey(exe, endpoint));
}

export async function toggleSessionMute(
  app: AppRow,
  write: (hash: number, muted: boolean) => Promise<boolean>,
  onError: (error: unknown) => void,
) {
  const event = { hash: app.hash, muted: !app.session_muted };
  if (!app.has_session || !event.hash || pending.has(changeKey(event))) return;
  record(event);
  app.session_muted = event.muted;
  try {
    if (!await write(event.hash, event.muted)) throw new Error("会话已不可用");
  } catch (error) {
    app.session_muted = !event.muted;
    replay?.push({ hash: event.hash, muted: app.session_muted });
    onError(error);
  } finally {
    release(event);
  }
}

/** 应用和端点均不可含空字符，组合后能稳定标识同一分路，即使快照对象被替换。 */
export function branchKey(exe: string, endpoint: string): string {
  return `${exe}\0${endpoint}`;
}

export function splitBranchKey(key: string): [string, string] {
  const separator = key.indexOf("\0");
  return [key.slice(0, separator), key.slice(separator + 1)];
}

/** 只同步变动的参数，避免另一窗口的旧快照覆盖本地正在调节的其他音量。 */
export function applyTargetVolumeEvent(apps: AppRow[], payload: unknown): void {
  if (!payload || typeof payload !== "object") return;
  const { exe, endpoint, gain, hash, volume, muted } = payload as Record<string, unknown>;
  for (const app of apps) {
    if (app.hash === hash) {
      if (typeof volume === "number") app.session_volume = volume;
      if (typeof muted === "boolean") app.session_muted = muted;
    } else if (typeof exe === "string" && app.exe_name.toLowerCase() === exe.toLowerCase()) {
      for (const targets of [app.effective_targets, app.desired_targets]) {
        const target = targets.find((item) => item.endpoint_id === endpoint);
        if (!target || target.is_fallback) continue;
        if (typeof gain === "number") target.gain = gain;
        if (typeof muted === "boolean") target.muted = muted;
      }
    }
  }
}

/** 单个目标只允许一次在途写入，慢设备不能让旧写入在松手后反向覆盖最终值。 */
export function createVolumeUpdater<K>(
  write: (key: K, value: number) => Promise<number | boolean>,
  onError: (error: unknown, key: K) => void,
  onApplied?: (key: K, actual: number, committed: boolean) => void,
  workspaceEvent?: (key: K, value: number) => VolumeEvent,
) {
  const latest = new Map<K, { value: number; committed: boolean; event?: VolumeEvent }>();
  const writing = new Set<K>();
  const timers = new Map<K, number>();
  // 独立隔离并发后台读取快照，防止旧读取结束时清掉较新读取期间的本地覆盖值
  const activeReads = new Set<Map<K, number>>();
  const readQueue: Map<K, number>[] = [];
  let disposed = false;

  function recordReadOverride(key: K, value: number) {
    for (const map of activeReads) map.set(key, value);
  }

  function enqueue(key: K, value: number, committed: boolean) {
    const event = workspaceEvent?.(key, value);
    if (event) record(event);
    latest.set(key, { value, committed, event });
  }

  async function flush(key: K) {
    const request = latest.get(key);
    if (!request || writing.has(key) || timers.has(key)) return;
    writing.add(key);
    try {
      const result = await write(key, request.value);
      if (result === false) throw new Error("目标已不可用，音量未更新");
      if (!disposed && latest.get(key) === request) {
        const actual = result === true ? request.value : result;
        recordReadOverride(key, actual);
        onApplied?.(key, actual, request.committed);
      }
    } catch (error) {
      if (!disposed && latest.get(key) === request) {
        latest.delete(key);
        onError(error, key);
      }
    } finally {
      if (request.event) release(request.event);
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
      enqueue(key, value, false);
      if (timers.has(key)) return;
      timers.set(key, window.setTimeout(() => flushNow(key), 40));
    },
    commitNow(key: K, value: number) {
      enqueue(key, value, true);
      flushNow(key);
    },
    pendingValue: (key: K) => latest.get(key)?.value,
    // 对侧窗口推来的有效变更也要覆盖更早发出的后台读取。
    acceptRemote(key: K, value: number) {
      if (latest.has(key)) return false;
      recordReadOverride(key, value);
      return true;
    },
    // 为每次并发后台读取分配独立覆盖表，读取期间完成的写入只作用于对应在途快照。
    beginRead() {
      const applied = new Map<K, number>();
      activeReads.add(applied);
      readQueue.push(applied);
      return (key: K) => latest.get(key)?.value ?? applied.get(key);
    },
    endRead() {
      const finished = readQueue.shift();
      if (finished) activeReads.delete(finished);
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
