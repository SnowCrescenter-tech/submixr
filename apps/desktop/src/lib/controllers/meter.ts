import { api } from "../api";
import { clearMeterPeaks, ingestMeterFrame, POLL_MS } from "../telemetry";
import { onTick, onVisibilityChange, visible, wakeAnimationLoop } from "../ticker";

type Meter = {
  read: () => number;
  paint: (now: number, peak: number) => boolean;
  decaying: boolean;
};

// 每个 WebView 只维护一个取帧时钟。最后一个电平条卸载时，连空轮询一起停止。
const meters = new Set<Meter>();
let stopPolling: (() => void) | undefined;

function startPolling(): () => void {
  let timer: number | undefined;
  let generation = 0;
  let pending = false;

  function schedulePaint(): void {
    for (const meter of meters) {
      if (meter.decaying || meter.read() > 0.0005) {
        wakeAnimationLoop();
        return;
      }
    }
  }

  async function poll(fresh = false): Promise<void> {
    if (pending) {
      // IPC 迟到时仍按本地过期时间衰减，避免把最后一个峰值挂在界面上。
      schedulePaint();
      return;
    }
    const request = generation;
    pending = true;
    try {
      const frame = await api.pollMeter(fresh);
      if (request === generation) ingestMeterFrame(frame);
    } catch {
      // 丢失单帧与后端暂时没有新帧走同一条衰减路径。
    } finally {
      if (request === generation) {
        pending = false;
        schedulePaint();
      }
    }
  }

  function stop(): void {
    generation++;
    pending = false;
    window.clearInterval(timer);
    timer = undefined;
    clearMeterPeaks();
  }

  function sync(): void {
    // 原生 hide 可能没有页面事件，页面被遮挡时也可能只有浏览器报告隐藏。
    if (!visible() || document.hidden) return stop();
    if (timer !== undefined) return;
    timer = window.setInterval(poll, POLL_MS);
    void poll(true);
  }

  const off = onVisibilityChange(sync);
  document.addEventListener("visibilitychange", sync);
  sync();
  return () => {
    off();
    document.removeEventListener("visibilitychange", sync);
    stop();
  };
}

export function onMeterTick(read: Meter["read"], paint: Meter["paint"]): () => void {
  const meter = { read, paint, decaying: false };
  meters.add(meter);
  const off = onTick((now) => {
    meter.decaying = paint(now, read());
    // 保持和衰减由下一次采样驱动，避免高刷屏在两帧数据之间反复重绘。
    return false;
  });
  stopPolling ??= startPolling();
  return () => {
    off();
    meters.delete(meter);
    if (!meters.size) {
      stopPolling?.();
      stopPolling = undefined;
    }
  };
}
