/** 常见进程名友好映射，作为历史方案旧数据未存 display_name 时的兜底转换。 */
const KNOWN_APP_NAMES: Record<string, string> = {
  chrome: "Google Chrome",
  msedge: "Microsoft Edge",
  firefox: "Firefox",
  spotify: "Spotify",
  discord: "Discord",
  cloudmusic: "网易云音乐",
  qqmusic: "QQ 音乐",
  obs64: "OBS Studio",
  obs32: "OBS Studio",
  potplayermini64: "PotPlayer",
  vlc: "VLC",
  wechat: "微信",
  qq: "QQ",
  steam: "Steam",
  valorant: "Valorant",
  "valorant-win64-shipping": "Valorant",
};

/** 将明细行中可能残留的 .exe 进程名格式化为友好软件名。 */
export function formatDetailLine(line: string): string {
  return line.replace(/\b([A-Za-z0-9._-]+)\.exe\b/gi, (_match, stem: string) => {
    const mapped = KNOWN_APP_NAMES[stem.toLowerCase()];
    if (mapped) return mapped;
    return stem.charAt(0).toUpperCase() + stem.slice(1);
  });
}

/** 校验大小和文件类型后再读入内存，真正的方案校验在确认导入时由后端执行。 */
export async function readSceneConfig(file: File): Promise<{ text: string } | { warning: string }> {
  if (file.size > 2 * 1024 * 1024) {
    return { warning: "配置文件过大，请选择不超过 2 MB 的 JSON 文件" };
  }
  if (!/\.(json|txt)$/i.test(file.name) && file.type && file.type !== "application/json" && !file.type.startsWith("text/")) {
    return { warning: "仅支持导入 JSON 或文本格式的场景配置文件" };
  }
  const text = (await file.text()).trim();
  return text ? { text } : { warning: `文件「${file.name}」内容为空` };
}
