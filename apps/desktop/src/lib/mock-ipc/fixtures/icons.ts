/**
 * 浏览器调试专用的矢量应用图标生成与内置示例图标常量。
 */

export function svgIconDataUrl(bgHex: string, fgHex: string, glyphPath: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="${bgHex}"/><path d="${glyphPath}" fill="none" stroke="${fgHex}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

export const ICON_SPOTIFY = svgIconDataUrl(
  "#1DB954",
  "#FFFFFF",
  "M8 12.5c5.2-1.4 11.4-1 16 1.5M9.5 16.8c4.2-1 9.2-.7 12.8 1.2M11 20.8c3.2-.7 6.8-.5 9.5.9",
);

export const ICON_DISCORD = svgIconDataUrl(
  "#5865F2",
  "#FFFFFF",
  "M10 11c2.2-1 9.8-1 12 0l1.6 8.2c-2.3 1.7-4.8 2.1-4.8 2.1l-.9-1.8M22 19.2c-1.8.8-10.2.8-12 0l-1.6-8.2c1.1-.5 2.4-.9 3.6-1M13 15.2h.1M19 15.2h.1",
);

export const ICON_CHROME = svgIconDataUrl(
  "#2563EB",
  "#FFFFFF",
  "M16 16m-4 0a4 4 0 1 0 8 0a4 4 0 1 0 -8 0M16 12h8.5M12.5 14l-4.2-7.4M16 20l-4.2 7.4",
);

export const ICON_CLOUDMUSIC = svgIconDataUrl(
  "#D92D20",
  "#FFFFFF",
  "M14 21V9.5l9-2V19M14 21a2.8 2.8 0 1 1-5.6 0a2.8 2.8 0 0 1 5.6 0M23 19a2.8 2.8 0 1 1-5.6 0a2.8 2.8 0 0 1 5.6 0",
);
