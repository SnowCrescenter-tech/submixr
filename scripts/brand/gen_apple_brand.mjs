/**
 * Submixr v2.0 品牌资产生成脚本（谐波分流 Squircle 体系）。
 *
 * 从归档原件 `docs/brand/submixr_apple_svg.html` 解析权威 SVG 资产：
 * 1. 生成主图标母图 `build/brand/out/icon-1024.png` 及小尺寸去滤镜清晰帧（16/24/32/48/64/256px）
 * 2. 生成 Windows 四态系统托盘 PNG 共 40 枚（4 运行态 x 2 任务栏主题 x 5 分辨率）至 `apps/desktop/src-tauri/icons/tray/`
 * 3. 导出纯矢量清理版社区宣传横幅 `docs/brand/submixr-github-banner.svg`
 */
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, "..", "..");

const requireFromDesktop = createRequire(path.join(repoRoot, "apps", "desktop", "package.json"));
const { Resvg } = requireFromDesktop("@resvg/resvg-js");

const htmlPath = path.join(repoRoot, "docs", "brand", "submixr_apple_svg.html");
const outBuildDir = path.join(repoRoot, "build", "brand", "out");
const trayDir = path.join(repoRoot, "apps", "desktop", "src-tauri", "icons", "tray");
const bannerOutPath = path.join(repoRoot, "docs", "brand", "submixr-github-banner.svg");
const heroDiagramOutPath = path.join(repoRoot, "docs", "brand", "submixr-hero-diagram.svg");

fs.mkdirSync(outBuildDir, { recursive: true });
fs.mkdirSync(trayDir, { recursive: true });

/** 从 HTML 设计稿中提取 SQUIRCLE_PATH 与 SVG_ASSETS */
function loadAssetsFromHtml(filePath) {
  const html = fs.readFileSync(filePath, "utf8");
  const startMarker = "const SQUIRCLE_PATH =";
  const endMarker = "const UI_ICONS_META =";
  const startIdx = html.indexOf(startMarker);
  const endIdx = html.indexOf(endMarker);
  if (startIdx < 0 || endIdx < 0 || endIdx <= startIdx) {
    throw new Error("无法在 submixr_apple_svg.html 中定位 SVG_ASSETS 定义块");
  }
  const snippet = html.slice(startIdx, endIdx) + "\nthis.__EXPORTED__ = { SQUIRCLE_PATH, SVG_ASSETS };";
  const sandbox = {};
  vm.createContext(sandbox);
  vm.runInContext(snippet, sandbox);
  return sandbox.__EXPORTED__;
}

/** 用 @resvg/resvg-js 将 SVG 精准光栅化为指定宽度 PNG */
function renderPng(svgText, width) {
  const resvg = new Resvg(svgText, {
    fitTo: { mode: "width", value: width },
    background: "rgba(0, 0, 0, 0)",
  });
  return resvg.render().asPng();
}

/** 构造小尺寸（16/24/32px）去滤镜清晰版主图标 SVG，消除 feDropShadow 造成的黑边模糊 */
function buildCrispSmallAppIcon(defaultSvg) {
  return defaultSvg
    .replace(/<filter[\s\S]*?<\/filter>/g, "")
    .replace(/\s+filter="url\(#[^"]+\)"/g, "")
    .replace(
      /<path d="[^"]+" stroke="url\(#smx-def-rim\)" stroke-width="2\.5"\/>/,
      '<path d="M 156,16 L 356,16 C 442,16 496,70 496,156 L 496,356 C 496,442 442,496 356,496 L 156,496 C 70,496 16,442 16,356 L 16,156 C 16,70 70,16 156,16 Z" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="4"/>',
    );
}

/** 清理社区横幅中的字符符号为纯矢量图形，避免无浏览器字体时渲染异常 */
function buildCleanBannerSvg(rawBanner) {
  return rawBanner
    .replace(
      /<rect x="0" y="0" width="176" height="42" rx="14"[^>]*\/>\s*<text[^>]*>✓ 60 秒零门槛上手<\/text>/,
      `<rect x="0" y="0" width="184" height="42" rx="14" fill="#FFFFFF" fill-opacity="0.9" stroke="#E5E7EB"/>
       <polyline points="20 21.5 24.5 26 33 17" stroke="#34C759" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
       <text x="44" y="26.5" fill="#1D1D1F" font-family="-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Inter', sans-serif" font-size="15.5" font-weight="600">60 秒零门槛上手</text>`,
    )
    .replace(
      /<rect x="192" y="0" width="166" height="42" rx="14"[^>]*\/>\s*<text[^>]*>⚡ Rust 原生内核<\/text>/,
      `<rect x="200" y="0" width="170" height="42" rx="14" fill="#FFFFFF" fill-opacity="0.9" stroke="#E5E7EB"/>
       <path d="M 225,13 L 217,22.5 H 224 L 222,30 L 231,20 H 224 Z" fill="#007AFF"/>
       <text x="242" y="26.5" fill="#1D1D1F" font-family="-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Inter', sans-serif" font-size="15.5" font-weight="600">Rust 原生内核</text>`,
    )
    .replace(
      /<rect x="374" y="0" width="168" height="42" rx="14"[^>]*\/>\s*<text[^>]*>↻ 断连自动流转<\/text>/,
      `<rect x="386" y="0" width="170" height="42" rx="14" fill="#FFFFFF" fill-opacity="0.9" stroke="#E5E7EB"/>
       <path d="M 415,17 A 6.5,6.5 0 1 0 416.5,24.5" stroke="#5856D6" stroke-width="2.3" stroke-linecap="round" fill="none"/>
       <polyline points="412 13 416.5 17 411.5 19" stroke="#5856D6" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
       <text x="428" y="26.5" fill="#1D1D1F" font-family="-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Inter', sans-serif" font-size="15.5" font-weight="600">断连自动流转</text>`,
    );
}

/** 为 880x340 概念原理图补充浅色圆角底板，确保在深/浅主题 README 中均有清晰对比度 */
function buildCleanHeroDiagramSvg(rawDiagram) {
  return rawDiagram.replace(
    /<\/defs>/,
    `</defs>\n\n  <!-- 柔和浅色圆角底板（兼容 GitHub 深/浅色 README 展示） -->\n  <rect x="0.5" y="0.5" width="879" height="339" rx="24" fill="#F6F8FC" stroke="#E5E7EB" stroke-width="1"/>`,
  );
}

/** 构造四态托盘 SVG */
function resolveTraySvg(assets, state, theme, size) {
  const fg = theme === "white" ? "#FFFFFF" : "#1D1D1F";
  let svg = assets[`submixr-tray-${state}`];
  if (!svg) throw new Error(`未知托盘状态: ${state}`);

  svg = svg.replace(/currentColor/g, fg);

  if (state === "active" && theme === "white") {
    // 深色任务栏下将主蓝曲线提亮至 #0A84FF 增强暗底穿透力
    svg = svg.replace(/#007AFF/gi, "#0A84FF");
  }

  if (state === "heal" && size <= 20) {
    // 小尺寸整数像素对齐虚线防抗锯齿发糊
    svg = svg
      .replace('stroke-dasharray="2.5 3.5"', 'stroke-dasharray="2 3"')
      .replace('stroke-opacity="0.35"', 'stroke-opacity="0.52"');
  }

  return svg;
}

function main() {
  const { SVG_ASSETS } = loadAssetsFromHtml(htmlPath);
  const defaultSvg = SVG_ASSETS["submixr-icon-default"];
  const crispSmallSvg = buildCrispSmallAppIcon(defaultSvg);

  // 1. 生成主图标母图与多尺寸帧
  fs.writeFileSync(path.join(outBuildDir, "icon-1024.png"), renderPng(defaultSvg, 1024));
  fs.writeFileSync(path.join(outBuildDir, "icon-256.png"), renderPng(defaultSvg, 256));
  fs.writeFileSync(path.join(outBuildDir, "icon-64.png"), renderPng(defaultSvg, 64));
  fs.writeFileSync(path.join(outBuildDir, "icon-48.png"), renderPng(defaultSvg, 48));
  fs.writeFileSync(path.join(outBuildDir, "icon-32.png"), renderPng(crispSmallSvg, 32));
  fs.writeFileSync(path.join(outBuildDir, "icon-24.png"), renderPng(crispSmallSvg, 24));
  fs.writeFileSync(path.join(outBuildDir, "icon-16.png"), renderPng(crispSmallSvg, 16));
  console.log("[brand] 已生成主图标母图及 16..1024px 多档帧到 build/brand/out/");

  // 2. 导出无字符依赖的 GitHub 宣传横幅 SVG 与 880x340 概念原理图 SVG
  const cleanBanner = buildCleanBannerSvg(SVG_ASSETS["submixr-github-banner"]);
  fs.writeFileSync(bannerOutPath, `<?xml version="1.0" encoding="UTF-8"?>\n${cleanBanner}\n`, "utf8");
  console.log("[brand] 已导出社区宣传 SVG: docs/brand/submixr-github-banner.svg");

  const cleanHeroDiagram = buildCleanHeroDiagramSvg(SVG_ASSETS["submixr-hero-diagram"]);
  fs.writeFileSync(heroDiagramOutPath, `<?xml version="1.0" encoding="UTF-8"?>\n${cleanHeroDiagram}\n`, "utf8");
  console.log("[brand] 已导出概念原理图 SVG: docs/brand/submixr-hero-diagram.svg");

  // 3. 生成 40 枚四态托盘 PNG（4 运行态 x 2 任务栏主题 x 5 尺寸）
  const states = ["idle", "active", "muted", "heal"];
  const themes = ["white", "dark"];
  const sizes = [16, 20, 24, 32, 48];
  let count = 0;

  for (const state of states) {
    for (const theme of themes) {
      for (const size of sizes) {
        const traySvg = resolveTraySvg(SVG_ASSETS, state, theme, size);
        const outFile = path.join(trayDir, `${state}-${size}-${theme}.png`);
        fs.writeFileSync(outFile, renderPng(traySvg, size));
        count += 1;
      }
    }
  }
  console.log(`[brand] 已生成 ${count} 枚托盘透明 PNG 到 apps/desktop/src-tauri/icons/tray/`);
}

main();
