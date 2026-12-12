/**
 * 前端通用文本与数值格式化工具。
 */

/** 将字节数格式化为人类可读的 B / KB / MB 字符串 */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

/** 裁剪物理音频设备括号后缀，提取简短主设备名 */
export function shortDeviceName(full: string): string {
  const idx = full.indexOf("(");
  return idx > 1 ? full.slice(0, idx).trim() : full;
}

/** 将物理音频设备全称拆分为主名称与括号内驱动/型号副标题，兼顾简洁扫描与完整辨识 */
export function splitDeviceName(full: string): { primary: string; detail: string | null } {
  const trimmed = full.trim();
  const openIdx = trimmed.indexOf("(");
  if (openIdx <= 1) {
    return { primary: trimmed, detail: null };
  }
  const primary = trimmed.slice(0, openIdx).trim();
  let detail = trimmed.slice(openIdx + 1).trim();
  if (detail.endsWith(")")) {
    detail = detail.slice(0, -1).trim();
  }
  return { primary, detail: detail || null };
}

/** 取应用名称首字母作为缺省头像字符 */
export function initialLetter(name: string): string {
  const ch = name.trim().charAt(0).toUpperCase();
  return ch || "A";
}

/** 从 Windows/POSIX 路径中提取末级文件名 */
export function basenameOfPath(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** 将分贝值格式化为带符号整数字符串（例如 `+3` / `-2` / `0`） */
export function formatSignedDb(db: number): string {
  const rounded = Math.round(db);
  return `${rounded > 0 ? "+" : ""}${rounded}`;
}

/** 限制浮点数在 `[0, 1]` 闭区间内（非有限数值归零） */
export function clamp01(v: number): number {
  return Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0;
}

/** 限制浮点数在 `[min, max]` 区间内 */
export function clampRange(v: number, min: number, max: number): number {
  return Number.isFinite(v) ? Math.max(min, Math.min(max, v)) : min;
}
