import { api } from "../api";
import { clearMeterPeaks, ingestMeterFrame, POLL_MS } from "../telemetry";
import { onTick, onVisibilityChange, visible, wakeAnimationLoop } from "../ticker";

// 唤醒与归零使用同一阈值，避免微弱底噪反复触发空绘制。
export const METER_SILENCE_THRESHOLD = 0.0005;

type Meter = {
  source: "output" | "mic" | "sessions";
  read: () => number;
  paint: (now: number, peak: number) => boolean;
  decaying: boolean;
};

// 每个 WebView 只维护一个取帧时钟。最后一个电平条卸载时，连空轮询一起停止。
const meters = new Set<Meter>();
let stopPolling: (() => void) | undefined;
let sources = { output: false, mic: false, sessions: false };
let scheduled = false;

// Svelte 同一轮可能成批增删滑块。只在最终所需的电平种类变化时重建一次订阅。
function updateSources(): void {
  if (scheduled) return;
  scheduled = true;
  queueMicrotask(() => {
    scheduled = false;
    if (!meters.size) return;
    const next = { output: false, mic: false, sessions: false };
    for (const meter of meters) next[meter.source] = true;
    if (stopPolling && next.output === sources.output && next.mic === sources.mic
      && next.sessions === sources.sessions) return;
    stopPolling?.();
    sources = next;
    stopPolling = startPolling();
  });
}

function startPolling(): () => void {
  let timer: number | undefined;
  let generation = 0;
  let pending = false;
  let closeStream: (() => void) | undefined;

  function schedulePaint(): void {
    for (const meter of meters) {
      if (meter.decaying || meter.read() > METER_SILENCE_THRESHOLD) {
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
    closeStream?.();
    closeStream = undefined;
    pending = false;
    window.clearTimeout(timer);
    timer = undefined;
    clearMeterPeaks();
  }

  function sync(): void {
    // 原生 hide 可能没有页面事件，页面被遮挡时也可能只有浏览器报告隐藏。
    if (!visible() || document.hidden) return stop();
    if (timer !== undefined) return;
    const request = generation;
    let lastFrame = performance.now();
    function startInterval() {
      window.clearTimeout(timer);
      timer = window.setInterval(() => void poll(), POLL_MS);
      void poll(true);
    }
    function fallback() {
      if (generation !== request || !closeStream) return;
      closeStream();
      closeStream = undefined;
      startInterval();
    }
    closeStream = api.streamMeter((frame) => {
      if (generation !== request || !closeStream) return;
      const now = performance.now();
      // 窗口线程恢复后不回放积压的峰值，立即重新采样。
      if (now - lastFrame >= POLL_MS * 5) return fallback();
      lastFrame = now;
      ingestMeterFrame(frame);
      schedulePaint();
    }, fallback, () => {
      for (const meter of meters) {
        if (meter.decaying || meter.read() !== 0) return false;
      }
      return true;
    }, sources);
    // 正常收帧时只在最早可能过期的时刻检查，避免与宿主采样并行唤醒两套时钟。
    function checkStream(): void {
      if (generation !== request || !closeStream) return;
      const gap = performance.now() - lastFrame;
      if (gap >= POLL_MS * 5) return fallback();
      if (gap >= POLL_MS * 3) {
        schedulePaint();
        timer = window.setTimeout(checkStream, Math.ceil(Math.min(POLL_MS, POLL_MS * 5 - gap)));
      } else {
        timer = window.setTimeout(checkStream, Math.ceil(POLL_MS * 3 - gap));
      }
    }
    if (closeStream) timer = window.setTimeout(checkStream, POLL_MS * 3);
    else startInterval();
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

export function onMeterTick(source: Meter["source"], read: Meter["read"], paint: Meter["paint"]): () => void {
  // 首次绘制必须执行，切换音源时同一条滑块上可能还留有上一音源的峰值。
  const meter = { source, read, paint, decaying: true };
  meters.add(meter);
  const off = onTick((now) => {
    const peak = read();
    // 其他会话唤醒整窗时，已回落到零的条目只需检查是否重新发声。
    if (meter.decaying || peak > METER_SILENCE_THRESHOLD) meter.decaying = paint(now, peak);
    // 保持和衰减由下一次采样驱动，避免高刷屏在两帧数据之间反复重绘。
    return false;
  });
  updateSources();
  return () => {
    off();
    meters.delete(meter);
    if (!meters.size) {
      stopPolling?.();
      stopPolling = undefined;
    } else updateSources();
  };
}
