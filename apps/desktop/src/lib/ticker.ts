/**
 * 单一受控动画循环（本项目的性能命门）。
 *
 * # 为什么必须这么写
 *
 * 实测（内部实测记录，2×2 对照，各 60s）：
 *
 * | 状态            | 私有工作集 | CPU（单核） |
 * |-----------------|-----------|------------|
 * | 隐藏 + 动画停   | 86 MB     | 0.078%     |
 * | 隐藏 + 动画跑   | 138 MB    | **15.13%** |
 * | 可见 + 动画停   | 88 MB     | 0.234%     |
 * | 可见 + 动画跑   | 125 MB    | 14.74%     |
 *
 * 唯一开关是**动画循环是否在跑**（差 194 倍）。
 * 且 `window.hide()` **不会**触发 `visibilitychange`（实测触发=false），
 * 所以不能依赖浏览器默认节流 —— 必须由 Rust 侧 `eval("window.__run=false")`。
 *
 * # 契约（Rust 侧 window.rs 的 ANIM_JS 已按此实现）
 *
 * - `window.__run`：host 唯一控制位。为 false 时 tick 直接 return，**不再重排 rAF**。
 * - `window.__tickRef`：tick 函数引用，host 用 `requestAnimationFrame(__tickRef)` 重启同一条链。
 * - `window.__tickHandlers`：前端所有动画（电平条、抽屉过渡）都 push 到这里。
 *
 * ⚠️ 严禁在任何组件里直接调 `requestAnimationFrame` —— 那样 host 停不掉，
 *    常驻 CPU 会退化成 15.13%。
 */

/**
 * 每帧动画回调。返回 `false` 表示当前动画已静止/衰减完毕，允许受控循环自动休眠至 0 FPS。
 */
export type TickHandler = (nowMs: number) => boolean | void;

interface AnimBridge {
  __run?: boolean;
  __visible?: boolean;
  __tickHandlers?: TickHandler[];
  __tickRef?: (now: number) => void;
  __scheduleTick?: () => void;
  __rafId?: number;
  __frames?: number;
  __fps?: number;
  __submixr_anim?: boolean;
}

function bridge(): AnimBridge {
  return window as unknown as AnimBridge;
}

/**
 * 主动唤醒处于闲置休眠状态的受控动画循环（例如收到非零音频电平或用户拖动滑块时）。
 */
export function wakeAnimationLoop(): void {
  const b = bridge();
  if (b.__run && b.__scheduleTick) {
    b.__scheduleTick();
  }
}

/**
 * 注册一个每帧回调。
 *
 * 返回注销函数。所有调用都挂到 host 控制的同一个循环上。
 */
export function onTick(handler: TickHandler): () => void {
  const b = bridge();
  if (!b.__tickHandlers) b.__tickHandlers = [];
  b.__tickHandlers.push(handler);
  if (b.__run && b.__scheduleTick) {
    b.__scheduleTick();
  }
  return () => {
    const arr = bridge().__tickHandlers;
    if (!arr) return;
    const i = arr.indexOf(handler);
    if (i >= 0) arr.splice(i, 1);
  };
}

/** 当前是否允许跑动画（host 控制）。 */
export function isRunning(): boolean {
  return bridge().__run === true;
}

/** 累计帧数（诊断）。 */
export function frames(): number {
  return bridge().__frames ?? 0;
}

/** 最近一次测得的 fps（诊断）。 */
export function fps(): number {
  return bridge().__fps ?? 0;
}

/** 动画循环是否已由 host 安装。 */
export function installed(): boolean {
  return bridge().__submixr_anim === true;
}

/**
 * 兜底：若 host 尚未安装循环（例如 dev 模式下直接用浏览器打开），
 * 自己装一个最小版本，避免界面完全不动。
 *
 * 生产路径下 host 一定先安装，这里直接 return。
 */
export function ensureLoop(): void {
  const b = bridge();
  if (b.__submixr_anim) return;

  b.__submixr_anim = true;
  b.__run = false;
  b.__tickHandlers = [];
  b.__frames = 0;
  b.__fps = 0;
  b.__rafId = 0;
  let lastFpsAt = performance.now();
  let acc = 0;

  const scheduleTick = () => {
    if (b.__run && !b.__rafId && b.__tickHandlers && b.__tickHandlers.length > 0) {
      b.__rafId = requestAnimationFrame(tick);
    }
  };

  const tick = (now: number) => {
    b.__rafId = 0;
    b.__frames!++;
    if (!b.__run) return;
    let needMore = false;
    for (const h of b.__tickHandlers!) {
      try {
        if (h(now) !== false) needMore = true;
      } catch {
        /* 单个 handler 异常不影响整体 */
      }
    }
    acc++;
    if (now - lastFpsAt >= 1000) {
      b.__fps = Math.round((acc * 1000) / (now - lastFpsAt));
      acc = 0;
      lastFpsAt = now;
    }
    if (needMore) scheduleTick();
  };
  b.__tickRef = tick;
  b.__scheduleTick = scheduleTick;
}

/**
 * 当前窗口是否"逻辑可见"（由 Rust 侧 show/hide 控制）。
 *
 * ⚠️ 这是重要的性能闸门：窗口隐藏时**必须**让所有 setInterval / IPC 轮询停掉。
 * 仅仅停 rAF 不够 —— `setInterval` 不受 rAF 控制，隐藏窗口里照样每 400ms
 * 发一次 IPC，实测让常驻 CPU 从 0.078% 涨到 10.3%（本里程碑踩到的真坑）。
 */
export function visible(): boolean {
  return bridge().__visible === true || bridge().__run === true;
}

/**
 * 注册"可见性变化"回调。Rust 侧 show/hide 时会改 `window.__visible`。
 */
export function onVisibilityChange(cb: (v: boolean) => void): () => void {
  const b = bridge() as AnimBridge & { __visListeners?: Array<(v: boolean) => void> };
  if (!b.__visListeners) b.__visListeners = [];
  b.__visListeners.push(cb);
  return () => {
    const arr = (bridge() as { __visListeners?: Array<(v: boolean) => void> }).__visListeners;
    if (!arr) return;
    const i = arr.indexOf(cb);
    if (i >= 0) arr.splice(i, 1);
  };
}

/**
 * 受可见性门控的定时器。
 *
 * 隐藏时**完全停表**，可见时立刻补一次，然后按 interval 走。
 */
export function gatedInterval(cb: () => void, ms: number): () => void {
  let timer: ReturnType<typeof setInterval> | null = null;

  const start = () => {
    if (timer !== null) return;
    cb();
    timer = setInterval(cb, ms);
  };
  const stop = () => {
    if (timer === null) return;
    clearInterval(timer);
    timer = null;
  };

  if (visible()) start();
  const off = onVisibilityChange((v) => (v ? start() : stop()));
  return () => {
    off();
    stop();
  };
}