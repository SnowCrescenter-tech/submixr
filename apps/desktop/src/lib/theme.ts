/**
 * 双色主题自适应控制器。
 *
 * - 支持 `auto`（跟随 Windows `AppsUseLightTheme` / 浏览器 `prefers-color-scheme`）、`dark`、`light`
 * - 默认基线：未显式切换且无法读系统主题时回落 `dark`
 * - 显式写入 `document.documentElement.dataset.theme = "light" | "dark"`
 */
import { emit, listen } from "@tauri-apps/api/event";
import { api, BROWSER_MOCK } from "./api";

export type ThemePreference = "auto" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";
export type BrandIconVariant = "default" | "dark" | "light";
export type BrandIconPreference = "auto" | BrandIconVariant;

const STORAGE_KEY = "submixr.theme.preference";
const ICON_STORAGE_KEY = "submixr.brand.icon";
const GLASS_OPACITY_KEY = "submixr.glass.opacity";
const APPEARANCE_EVENT = "submixr-appearance-changed";

export const DEFAULT_GLASS_OPACITY = 0.78;
export const MIN_GLASS_OPACITY = 0.35;
export const MAX_GLASS_OPACITY = 0.95;

interface AppearanceSyncPayload {
  themePref?: ThemePreference;
  iconPref?: BrandIconPreference;
  glassOpacity?: number;
}

let currentPref: ThemePreference = "auto";
let currentResolved: ResolvedTheme = "dark";
let currentIconPref: BrandIconPreference = "auto";
let currentGlassOpacity: number = DEFAULT_GLASS_OPACITY;
const listeners = new Set<(resolved: ResolvedTheme, pref: ThemePreference) => void>();
const iconListeners = new Set<(resolved: BrandIconVariant, pref: BrandIconPreference) => void>();
const opacityListeners = new Set<(opacity: number) => void>();

export function clampGlassOpacity(val: number): number {
  if (!Number.isFinite(val)) return DEFAULT_GLASS_OPACITY;
  return Math.round(Math.max(MIN_GLASS_OPACITY, Math.min(MAX_GLASS_OPACITY, val)) * 100) / 100;
}

/** 根据当前主题解析生效的品牌图标变体 */
export function resolveBrandIcon(
  pref: BrandIconPreference,
  resolvedTheme: ResolvedTheme,
): BrandIconVariant {
  if (pref === "auto") {
    return resolvedTheme === "light" ? "light" : "dark";
  }
  return pref;
}

function notify(): void {
  for (const fn of listeners) {
    try {
      fn(currentResolved, currentPref);
    } catch {
      /* 单个监听异常不影响其它监听 */
    }
  }
}

function notifyBrandIcon(): void {
  const resolved = resolveBrandIcon(currentIconPref, currentResolved);
  for (const fn of iconListeners) {
    try {
      fn(resolved, currentIconPref);
    } catch {
      /* 单个监听异常不影响其它监听 */
    }
  }
}

function applyResolved(theme: ResolvedTheme, syncHost = true): void {
  currentResolved = theme;
  document.documentElement.dataset.theme = theme;
  if (syncHost && !BROWSER_MOCK) {
    void api.syncWindowBackdrop(theme).catch(() => {});
  }
  notify();
  notifyBrandIcon();
}

function readStoredGlassOpacity(): number {
  try {
    const raw = localStorage.getItem(GLASS_OPACITY_KEY);
    if (raw !== null) {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) return clampGlassOpacity(parsed);
    }
  } catch {
    /* ignore */
  }
  return DEFAULT_GLASS_OPACITY;
}

function saveGlassOpacity(val: number): void {
  try {
    localStorage.setItem(GLASS_OPACITY_KEY, val.toFixed(2));
  } catch {
    /* ignore */
  }
}

function applyGlassOpacityLocally(val: number): number {
  const clamped = clampGlassOpacity(val);
  currentGlassOpacity = clamped;
  saveGlassOpacity(clamped);
  for (const fn of opacityListeners) {
    try {
      fn(clamped);
    } catch {
      /* ignore */
    }
  }
  return clamped;
}

function readStoredPreference(): ThemePreference {
  try {
    const v = localStorage.getItem(STORAGE_KEY);
    if (v === "dark" || v === "light" || v === "auto") return v;
  } catch {
    /* 禁用存储时回落 auto */
  }
  return "auto";
}

function readStoredIconPreference(): BrandIconPreference {
  try {
    const v = localStorage.getItem(ICON_STORAGE_KEY);
    if (v === "default" || v === "dark" || v === "light" || v === "auto") return v;
  } catch {
    /* 禁用存储时回落 auto */
  }
  return "auto";
}

function savePreference(pref: ThemePreference): void {
  try {
    localStorage.setItem(STORAGE_KEY, pref);
  } catch {
    /* ignore */
  }
}

function saveIconPreference(pref: BrandIconPreference): void {
  try {
    localStorage.setItem(ICON_STORAGE_KEY, pref);
  } catch {
    /* ignore */
  }
}

async function resolveAutoTheme(): Promise<ResolvedTheme> {
  // 优先读取 Rust 侧 AppsUseLightTheme（仅真实宿主与 mock-ipc 区分处理）
  try {
    const sys = await api.getSystemTheme();
    if (sys === "light" || sys === "dark") return sys;
  } catch {
    /* 回落媒体查询 */
  }
  if (typeof window !== "undefined" && window.matchMedia) {
    return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  return "dark";
}

let initialized = false;

async function applyPreferenceLocally(
  pref: ThemePreference,
  syncHost = true,
): Promise<ResolvedTheme> {
  currentPref = pref;
  savePreference(pref);
  const next = pref === "auto" ? await resolveAutoTheme() : pref;
  applyResolved(next, syncHost);
  return next;
}

function applyIconPreferenceLocally(pref: BrandIconPreference): BrandIconVariant {
  currentIconPref = pref;
  saveIconPreference(pref);
  notifyBrandIcon();
  return resolveBrandIcon(currentIconPref, currentResolved);
}

function broadcastAppearance(): void {
  if (BROWSER_MOCK) return;
  const payload: AppearanceSyncPayload = {
    themePref: currentPref,
    iconPref: currentIconPref,
    glassOpacity: currentGlassOpacity,
  };
  void emit(APPEARANCE_EVENT, payload).catch(() => {});
}

/** 初始化主题并绑定系统明暗变化监听 + 跨窗口同步通道 */
export function initTheme(): () => void {
  currentPref = readStoredPreference();
  currentIconPref = readStoredIconPreference();
  applyGlassOpacityLocally(readStoredGlassOpacity());

  const refresh = async (syncHost = true) => {
    if (currentPref === "auto") {
      applyResolved(await resolveAutoTheme(), syncHost);
    } else {
      applyResolved(currentPref, syncHost);
    }
  };

  if (!initialized) {
    initialized = true;
    // 窗口冷启动阶段由 Rust 侧 init_windows 统一应用初始 DWM 材质，此处免发重复 IPC
    void refresh(false);
  }

  const mq = typeof window !== "undefined" && window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: light)")
    : null;

  const onMediaChange = () => {
    if (currentPref === "auto") {
      void refresh(true);
    }
  };
  mq?.addEventListener("change", onMediaChange);

  const onStorage = (ev: StorageEvent) => {
    if (ev.key === STORAGE_KEY) {
      const next = readStoredPreference();
      if (next !== currentPref) void applyPreferenceLocally(next, false);
    } else if (ev.key === ICON_STORAGE_KEY) {
      const next = readStoredIconPreference();
      if (next !== currentIconPref) applyIconPreferenceLocally(next);
    } else if (ev.key === GLASS_OPACITY_KEY) {
      const next = readStoredGlassOpacity();
      if (Math.abs(next - currentGlassOpacity) > 0.005) applyGlassOpacityLocally(next);
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener("storage", onStorage);
  }

  let unlistenAppearance: (() => void) | undefined;
  if (!BROWSER_MOCK) {
    void listen<AppearanceSyncPayload>(APPEARANCE_EVENT, (ev) => {
      const { themePref, iconPref, glassOpacity } = ev.payload ?? {};
      if (themePref && themePref !== currentPref) {
        void applyPreferenceLocally(themePref, false);
      }
      if (iconPref && iconPref !== currentIconPref) {
        applyIconPreferenceLocally(iconPref);
      }
      if (typeof glassOpacity === "number" && Math.abs(glassOpacity - currentGlassOpacity) > 0.005) {
        applyGlassOpacityLocally(glassOpacity);
      }
    })
      .then((fn) => {
        unlistenAppearance = fn;
      })
      .catch(() => {});
  }

  // 允许自动化验证脚本直接设置主题、品牌图标与毛玻璃透明度偏好
  const hooks = window as unknown as {
    __setTheme?: (pref: ThemePreference) => Promise<void>;
    __setBrandIcon?: (pref: BrandIconPreference) => BrandIconVariant;
    __setGlassOpacity?: (val: number) => number;
  };
  hooks.__setTheme = async (pref: ThemePreference) => {
    await setThemePreference(pref);
  };
  hooks.__setBrandIcon = (pref: BrandIconPreference) => {
    return setBrandIconPreference(pref);
  };
  hooks.__setGlassOpacity = (val: number) => {
    return setGlassOpacity(val, false);
  };

  return () => {
    mq?.removeEventListener("change", onMediaChange);
    if (typeof window !== "undefined") {
      window.removeEventListener("storage", onStorage);
    }
    unlistenAppearance?.();
  };
}

/** 显式设定主题偏好（auto / dark / light），并跨窗口同步 */
export async function setThemePreference(pref: ThemePreference): Promise<ResolvedTheme> {
  const next = await applyPreferenceLocally(pref);
  broadcastAppearance();
  return next;
}

/** 在深色与浅色之间一键切换；切回与系统一致的明暗时自动恢复跟随系统（auto） */
export async function toggleTheme(): Promise<ResolvedTheme> {
  const target: ResolvedTheme = currentResolved === "dark" ? "light" : "dark";
  const systemTheme = await resolveAutoTheme();
  const nextPref: ThemePreference = target === systemTheme ? "auto" : target;
  return setThemePreference(nextPref);
}

/** 订阅当前生效主题与偏好 */
export function subscribeTheme(
  cb: (resolved: ResolvedTheme, pref: ThemePreference) => void,
): () => void {
  listeners.add(cb);
  cb(currentResolved, currentPref);
  return () => {
    listeners.delete(cb);
  };
}

/** 获取当前品牌图标变体与偏好 */
export function getBrandIcon(): { resolved: BrandIconVariant; preference: BrandIconPreference } {
  return {
    resolved: resolveBrandIcon(currentIconPref, currentResolved),
    preference: currentIconPref,
  };
}

/** 设置品牌图标偏好（auto 随主题切换，或锁定 default / dark / light），并跨窗口同步 */
export function setBrandIconPreference(pref: BrandIconPreference): BrandIconVariant {
  const next = applyIconPreferenceLocally(pref);
  broadcastAppearance();
  return next;
}

/** 订阅当前品牌图标变体与偏好 */
export function subscribeBrandIcon(
  cb: (resolved: BrandIconVariant, pref: BrandIconPreference) => void,
): () => void {
  iconListeners.add(cb);
  cb(resolveBrandIcon(currentIconPref, currentResolved), currentIconPref);
  return () => {
    iconListeners.delete(cb);
  };
}

let opacitySaveTimer: ReturnType<typeof setTimeout> | undefined;

/** 设置并实时广播毛玻璃背景不透明度（0.35..=0.95），防抖持久化到后端 */
export function setGlassOpacity(opacity: number, persist = true): number {
  const clamped = applyGlassOpacityLocally(opacity);
  broadcastAppearance();
  if (persist) {
    if (opacitySaveTimer) clearTimeout(opacitySaveTimer);
    opacitySaveTimer = setTimeout(() => {
      void api.setGlassOpacity(clamped).catch(() => {});
    }, 120);
  }
  return clamped;
}

/** 仅用宿主持久化配置水合初始毛玻璃透明度（避免循环覆盖） */
export function hydrateGlassOpacity(opacity: number): number {
  return applyGlassOpacityLocally(opacity);
}

/** 订阅当前生效的毛玻璃不透明度 */
export function subscribeGlassOpacity(cb: (opacity: number) => void): () => void {
  opacityListeners.add(cb);
  cb(currentGlassOpacity);
  return () => {
    opacityListeners.delete(cb);
  };
}
