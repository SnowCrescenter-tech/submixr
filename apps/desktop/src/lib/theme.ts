/**
 * 双色主题自适应控制器。
 *
 * - 支持 `auto`（跟随 Windows `AppsUseLightTheme` / 浏览器 `prefers-color-scheme`）、`dark`、`light`
 * - 默认基线：未显式切换且无法读系统主题时回落 `dark`
 * - 显式写入 `document.documentElement.dataset.theme = "light" | "dark"`
 */
import { api } from "./api";

export type ThemePreference = "auto" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";

const STORAGE_KEY = "submixr.theme.preference";

let currentPref: ThemePreference = "auto";
let currentResolved: ResolvedTheme = "dark";
const listeners = new Set<(resolved: ResolvedTheme, pref: ThemePreference) => void>();

function notify(): void {
  for (const fn of listeners) {
    try {
      fn(currentResolved, currentPref);
    } catch {
      /* 单个监听异常不影响其它监听 */
    }
  }
}

function applyResolved(theme: ResolvedTheme): void {
  currentResolved = theme;
  document.documentElement.dataset.theme = theme;
  notify();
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

function savePreference(pref: ThemePreference): void {
  try {
    localStorage.setItem(STORAGE_KEY, pref);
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

/** 初始化主题并绑定系统明暗变化监听 */
export function initTheme(): () => void {
  currentPref = readStoredPreference();

  const refresh = async () => {
    if (currentPref === "auto") {
      applyResolved(await resolveAutoTheme());
    } else {
      applyResolved(currentPref);
    }
  };

  if (!initialized) {
    initialized = true;
    void refresh();
  }

  const mq = typeof window !== "undefined" && window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: light)")
    : null;

  const onMediaChange = () => {
    if (currentPref === "auto") {
      void refresh();
    }
  };
  mq?.addEventListener("change", onMediaChange);

  // 允许自动化验证脚本直接设置偏好或重置 auto
  (window as unknown as {
    __setTheme?: (pref: ThemePreference) => Promise<void>;
  }).__setTheme = async (pref: ThemePreference) => {
    await setThemePreference(pref);
  };

  return () => {
    mq?.removeEventListener("change", onMediaChange);
  };
}

/** 显式设定主题偏好（auto / dark / light） */
export async function setThemePreference(pref: ThemePreference): Promise<ResolvedTheme> {
  currentPref = pref;
  savePreference(pref);
  const next = pref === "auto" ? await resolveAutoTheme() : pref;
  applyResolved(next);
  return next;
}

/** 在深色与浅色之间一键切换（直观服务顶栏开关按钮） */
export async function toggleTheme(): Promise<ResolvedTheme> {
  const next: ThemePreference = currentResolved === "dark" ? "light" : "dark";
  return setThemePreference(next);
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
