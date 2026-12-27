/**
 * 解析 PRD §5.6 的紧凑二进制电平帧。
 *
 * 协议（小端）：
 *   偏移 0..4    u32 LE  帧序号
 *   偏移 4..8    f32 LE  当前窗口监测的输出峰值
 *   偏移 8..12   f32 LE  当前窗口监测的麦克风峰值
 *   偏移 12..16  u32 LE  活跃条目数 N
 *   偏移 16..+8N [u32 会话HashID, f32 峰值] × N
 */

import { wakeAnimationLoop } from "./ticker";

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

// ---------------------------------------------------------------------------
// 模块级最新帧槽（**故意不是 Svelte `$state`**）
// ---------------------------------------------------------------------------
//
// # 为什么必须是普通对象
//
// 电平帧是 20Hz 的。若把它放进 `$state`，每帧都会触发 Svelte 重算 `$derived`
// 并对整棵组件树做 DOM diff —— `MeterBar.svelte` 的文件头记着实测后果：
// **主进程吃到 104% 单核**（占满一个核）。
//
// 正确的分工是：
//   轮询线程（本模块的 `ingestMeterFrame`）→ 写这个普通对象（零重渲染）
//   `MeterSlider` 的 `onTick` → 每帧读它 → 直写 DOM `style.transform`
//
// 即：**数据在模块里，视觉在 DOM 上，两者都不经过 Svelte 响应式系统**。

/** 最近一帧电平（所有字段已由 Rust 侧平滑/钳制）。 */
export interface MeterStore {
  /** 当前渲染端点峰值（0..1） */
  outputPeak: number;
  /** 当前采集端点峰值（0..1） */
  micPeak: number;
  /** 各会话峰值：`hash → peak`（hash 与 `AppRow.hash` 一致） */
  sessions: Map<number, number>;
  /** 帧序号（诊断：判断数据是否真的在流动） */
  seq: number;
  /** 是否收到过至少一帧 */
  hasFrame: boolean;
  /** 最近一帧的本地时刻（`performance.now()`，诊断用） */
  lastAt: number;
}

/**
 * 每个窗口独立维护当前帧与消费序号。
 *
 * 这是**普通对象**，不是 `$state`。改它不会触发任何组件重渲染 —— 这正是设计意图。
 */
export const meterStore: MeterStore = {
  outputPeak: 0,
  micPeak: 0,
  sessions: new Map<number, number>(),
  seq: 0,
  hasFrame: false,
  lastAt: 0,
};

/**
 * 解一帧二进制并写入 [`meterStore`]。
 *
 * 返回 `true` 表示这一帧被接受（头部完整、N 条齐全）。
 * 空帧（`poll_meter` 在两次推送之间返回空数组）返回 `false` 且**不改动**槽位
 * —— 否则两次推送之间电平会掉回 0，视觉上闪烁。
 */
export function ingestMeterFrame(buf: ArrayBuffer): boolean {
  if (!buf || buf.byteLength < FRAME_HEADER_BYTES) return false;
  const dv = new DataView(buf);
  const seq = dv.getUint32(0, true);
  // 并发轮询可能逆序返回。按无符号差值比较，允许帧序号从 0xffffffff 回绕。
  const advance = (seq - meterStore.seq) >>> 0;
  if (meterStore.hasFrame && (advance === 0 || advance >= 0x8000_0000)) return false;
  const outPeak = clamp01(dv.getFloat32(4, true));
  const mPeak = clamp01(dv.getFloat32(8, true));
  const n = dv.getUint32(12, true);
  if (buf.byteLength < FRAME_HEADER_BYTES + FRAME_ENTRY_BYTES * n) return false;

  meterStore.outputPeak = outPeak;
  meterStore.micPeak = mPeak;
  meterStore.seq = seq;
  meterStore.hasFrame = true;
  meterStore.lastAt = performance.now();

  let hasSignal = outPeak > 0.001 || mPeak > 0.001;
  // 原地解码写入 Map，零中间数组与对象分配，彻底消除 20Hz GC 抖动
  meterStore.sessions.clear();
  for (let i = 0; i < n; i++) {
    const off = FRAME_HEADER_BYTES + FRAME_ENTRY_BYTES * i;
    const hash = dv.getUint32(off, true);
    const p = clamp01(dv.getFloat32(off + 4, true));
    meterStore.sessions.set(hash, p);
    if (p > 0.001) hasSignal = true;
  }
  if (hasSignal) {
    wakeAnimationLoop();
  }
  return true;
}

// 容忍偶发空轮询。连续丢失三个周期后让现有动画包络自然衰减，不额外启动定时器。
function freshPeak(value: number): number {
  return value > 0 && performance.now() - meterStore.lastAt < 3 * POLL_MS ? value : 0;
}

/** 读当前输出端点峰值。 */
export function outputPeak(): number {
  return freshPeak(meterStore.outputPeak);
}

/** 读当前麦克风端点峰值。 */
export function micPeak(): number {
  return freshPeak(meterStore.micPeak);
}

/** 读某会话峰值（`hash` = `AppRow.hash`）。没有条目时返回 0。 */
export function sessionPeak(hash: number): number {
  return freshPeak(meterStore.sessions.get(hash) ?? 0);
}

/** 把任意数值钳进 `0..=1`（NaN → 0）。 */
function clamp01(v: number): number {
  if (!Number.isFinite(v) || v <= 0) return 0;
  return v > 1 ? 1 : v;
}

// ---------------------------------------------------------------------------
// 轮询入口（模块级单例）
// ---------------------------------------------------------------------------

/**
 * 轮询间隔（ms）。
 *
 * # 这个数字与后端 `session::METER_TICK_MS` 是**同一个契约**
 *
 * 后端按这个速率采电平（20Hz），前端按同一速率取。**两边必须一致**：
 * - 前端更快 → 拿到重复帧，白花 IPC
 * - 前端更慢 → 丢帧，观感跳
 *
 * # 为什么是 20Hz 而不是 60Hz
 *
 * 后端单次采样实测 52µs（15 会话）。60Hz 是单核 0.31%，会把可见态
 * 从 0.234% 顶到 0.54% —— 越过 PRD 0.5% 红线。20Hz 是 0.104%。
 * 而 20Hz + `MeterSlider` 的 0.72/0.14 包络，观感与 60Hz 无异。
 */
export const POLL_MS = 50;
