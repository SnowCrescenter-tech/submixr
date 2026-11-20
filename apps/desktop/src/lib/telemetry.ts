/**
 * 解析 PRD §5.6 的紧凑二进制电平帧。
 *
 * 协议（小端）：
 *   偏移 0..4    u32 LE  帧序号
 *   偏移 4..8    f32 LE  默认输出峰值
 *   偏移 8..12   f32 LE  默认麦克风峰值
 *   偏移 12..16  u32 LE  活跃条目数 N
 *   偏移 16..+8N [u32 会话HashID, f32 峰值] × N
 */

export interface MeterFrame {
  seq: number;
  outputPeak: number;
  micPeak: number;
  sessions: Array<{ hash: number; peak: number }>;
  /** 解析耗时（µs），用于性能诊断 */
  parseUs: number;
}

export const FRAME_HEADER_BYTES = 16;
export const FRAME_ENTRY_BYTES = 8;

/**
 * 一个会话条目。
 */
export interface SessionEntry {
  hash: number;
  peak: number;
}

/**
 * 解析二进制帧。返回 `null` 表示数据不完整/为空。
 *
 * 用 `DataView` 而非 `Buffer`，因为浏览器环境（WebView2）没有 Node Buffer。
 */
export function decodeMeterFrame(buf: ArrayBuffer): MeterFrame | null {
  if (!buf || buf.byteLength < FRAME_HEADER_BYTES) return null;
  const t0 = performance.now();

  const dv = new DataView(buf);
  const seq = dv.getUint32(0, true);
  const outputPeak = dv.getFloat32(4, true);
  const micPeak = dv.getFloat32(8, true);
  const n = dv.getUint32(12, true);

  const need = FRAME_HEADER_BYTES + FRAME_ENTRY_BYTES * n;
  if (buf.byteLength < need) return null;

  const sessions: SessionEntry[] = new Array(n);
  for (let i = 0; i < n; i++) {
    const off = FRAME_HEADER_BYTES + FRAME_ENTRY_BYTES * i;
    sessions[i] = {
      hash: dv.getUint32(off, true),
      peak: dv.getFloat32(off + 4, true),
    };
  }

  return {
    seq,
    outputPeak,
    micPeak,
    sessions,
    parseUs: (performance.now() - t0) * 1000,
  };
}

/** 线性峰值 → dB（UI 显示用）。0 映射为 -Infinity，UI 侧自行处理。 */
export function peakToDb(peak: number): number {
  return 20 * Math.log10(Math.max(peak, 1e-6));
}
