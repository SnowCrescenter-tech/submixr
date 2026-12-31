import { api, BROWSER_MOCK, type AppRow, type BluetoothSinkStatus } from "../api";
import { platform } from "../platform";
import { subscribeTauriEvents } from "../tauri-events";
import { onVisibilityChange, visible } from "../ticker";
import { applyTargetVolumeEvent, hasPendingVolume, replayLocalVolume } from "../utils/volume";

const readers = {
  scan: ["会话扫描", () => api.refreshSessions()],
  apps: ["应用列表", () => api.listApps()],
  matrix: ["通道状态", () => api.getMatrixStatus()],
  outputs: ["输出设备", () => api.listPhysicalOutputs()],
  settings: ["应用设置", () => api.getAppSettings()],
  virtual: ["虚拟音频", () => api.getVirtualAudioStatus()],
  bluetooth: ["蓝牙状态", () => api.getBtSinkStatus()],
} as const;
type Source = keyof typeof readers;
type Snapshot = { [K in Source]?: Awaited<ReturnType<(typeof readers)[K][1]>> };
const all: Source[] = ["apps", "matrix", "outputs", "settings", "virtual", "bluetooth"];

/** 同一轮只读取一次。读取期间收到事件时，只丢弃并补读过期的来源。 */
export function createWorkspaceRefresh(
  apply: (snapshot: Snapshot, failures: string[]) => void,
  setBusy: (busy: boolean) => void,
  currentApps: () => AppRow[],
) {
  const pending = new Set<Source>();
  const failures = new Set<string>();
  let running = false;
  let disposed = false;
  let timer: number | undefined;
  let replay: unknown[] | undefined;
  let finish: (() => void) | undefined;
  let settled = Promise.resolve();
  let active = BROWSER_MOCK || visible();

  function schedule() {
    if (disposed || running || !active || timer !== undefined || !pending.size) return;
    if (!finish) {
      settled = new Promise<void>((resolve) => { finish = resolve; });
      setBusy(true);
    }
    timer = window.setTimeout(run, 16);
  }

  function request(...sources: Source[]) {
    for (const source of sources) {
      if (source === "bluetooth" && !platform.bluetoothSink) continue;
      if (source === "virtual" && !platform.driverTools) continue;
      pending.add(source);
    }
    schedule();
    return settled;
  }

  function invalidate(source: Source) {
    if (running) void request(source);
  }

  function done() {
    finish?.();
    finish = undefined;
    if (!disposed) setBusy(false);
  }

  async function run() {
    timer = undefined;
    if (!active || disposed) return done();
    running = true;
    const snapshot: Snapshot = {};
    const batch = [...pending];
    pending.clear();
    async function read(source: Source) {
      const [label] = readers[source];
      try {
        const value = await readers[source][1]();
        Object.assign(snapshot, { [source]: value });
        failures.delete(label);
      } catch (error) {
        failures.add(label);
        console.error(`读取${label}失败`, error);
      }
    }
    try {
      if (batch.includes("scan")) await read("scan");
      if (disposed) return;
      if (batch.includes("apps")) {
        replay = [];
        replayLocalVolume(replay);
      }
      await Promise.all(batch.filter((key) => key !== "scan").map(read));
      if (disposed) return;
      for (const key of pending) delete snapshot[key];
      if (snapshot.apps && replay) {
        for (const event of replay) applyTargetVolumeEvent(snapshot.apps, event);
      }
      apply(snapshot, [...failures]);
    } finally {
      replayLocalVolume();
      replay = undefined;
      running = false;
      if (pending.size && active && !disposed) schedule();
      else done();
    }
  }

  function mount() {
    void request(...all);
    const offEvents = subscribeTauriEvents([
      ["routes-updated", (scope) => {
        // 只有宿主确认设备未变才能省去枚举。保留待处理的热插拔，以及上次失败的重试。
        if (scope !== "sessions" || failures.has(readers.outputs[0])) pending.add("outputs");
        void request("apps", "matrix", "virtual");
      }],
      ["apps-updated", () => void request("apps")],
      ["settings-updated", () => void request("settings")],
      ["target-volume-updated", (payload) => {
        if (hasPendingVolume(payload)) return;
        applyTargetVolumeEvent(currentApps(), payload);
        replay?.push(payload);
      }],
      ["bt-sink-updated", (payload) => {
        if (!platform.bluetoothSink) return;
        if (active && payload && typeof payload === "object" && "adapter" in payload) {
          failures.delete(readers.bluetooth[0]);
          apply({ bluetooth: payload as BluetoothSinkStatus }, [...failures]);
          invalidate("bluetooth");
        } else void request("bluetooth");
      }],
    ]);
    const offVis = onVisibilityChange((show) => {
      active = show;
      if (active) schedule();
    });
    return () => {
      disposed = true;
      offVis();
      offEvents();
      window.clearTimeout(timer);
      done();
    };
  }

  return {
    mount, request, invalidate,
    refresh(force = false, full = true) {
      if (force) pending.add("scan");
      return full ? request(...all) : request("apps", "matrix");
    },
  };
}
