/**
 * Submixr v2.1 双主题纯矢量 SVG 品牌与 GitHub README 资产生成器。
 *
 * 从权威设计源文件 `docs/brand/submixr_apple_svg.html` 与 `Cargo.toml` 读取几何和版本信息，
 * 自动输出：
 *   1. `docs/brand/icons/` —— 规范化 9 枚官方应用与系统托盘标准矢量图标
 *   2. `docs/brand/readme/` —— 18 枚兼容 GitHub 深/浅色自适应的 README 高精插画、微徽章与分割线
 *   3. 同步刷新 `docs/brand/submixr-github-banner.svg` 与 `docs/brand/submixr-hero-diagram.svg`
 *
 * 工程约束：
 *   - 严格兼容 GitHub `<img>` SVG 沙箱（零 `<script>`、零 `<foreignObject>`、零外链字体）
 *   - 全矢量微图标（零 Emoji、零 Unicode 替代字符）
 *   - 所有 `<defs>` ID 按题材与主题隔离前缀，避免页面多图同显冲突
 */
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, "..", "..");

const htmlPath = path.join(repoRoot, "docs", "brand", "submixr_apple_svg.html");
const cargoTomlPath = path.join(repoRoot, "Cargo.toml");
const iconsDir = path.join(repoRoot, "docs", "brand", "icons");
const readmeDir = path.join(repoRoot, "docs", "brand", "readme");
const socialBannerPath = path.join(repoRoot, "docs", "brand", "submixr-github-banner.svg");
const heroDiagramPath = path.join(repoRoot, "docs", "brand", "submixr-hero-diagram.svg");

const SANS_FONT =
  "-apple-system, BlinkMacSystemFont, 'SF Pro Display', 'SF Pro Text', 'PingFang SC', 'Microsoft YaHei', 'Segoe UI', sans-serif";
const MONO_FONT = "'SF Mono', ui-monospace, Consolas, monospace";

/** 读取根 Cargo.toml 中的权威产品版本号 */
function readWorkspaceVersion() {
  const raw = fs.readFileSync(cargoTomlPath, "utf8");
  const match = raw.match(/\[workspace\.package\][\s\S]*?^\s*version\s*=\s*"([^"]+)"/m);
  if (!match) {
    throw new Error("无法从根 Cargo.toml 解析 [workspace.package] version");
  }
  return match[1];
}

/** 从 submixr_apple_svg.html 解析 SQUIRCLE_PATH 与权威 SVG_ASSETS */
function loadBaseAssets() {
  const html = fs.readFileSync(htmlPath, "utf8");
  const startMarker = "const SQUIRCLE_PATH =";
  const endMarker = "const UI_ICONS_META =";
  const startIdx = html.indexOf(startMarker);
  const endIdx = html.indexOf(endMarker);
  if (startIdx < 0 || endIdx < 0 || endIdx <= startIdx) {
    throw new Error("无法在 docs/brand/submixr_apple_svg.html 中定位 SVG_ASSETS");
  }
  const snippet = html.slice(startIdx, endIdx) + "\nthis.__EXPORTED__ = { SQUIRCLE_PATH, SVG_ASSETS };";
  const sandbox = {};
  vm.createContext(sandbox);
  vm.runInContext(snippet, sandbox);
  return sandbox.__EXPORTED__;
}

/** 构造浅色 / 深色双主题令牌 */
function getTheme(mode) {
  if (mode === "dark") {
    return {
      id: "d",
      bg0: "#0D1017",
      bg1: "#121620",
      bg2: "#161B28",
      surfaceCard: "#1B202C",
      surfaceSoft: "#222836",
      surfaceInset: "#151923",
      surfaceWin: "#141821",
      surfaceWinInner: "#1C212D",
      border: "#2D3446",
      borderStrong: "#3D4760",
      borderAccent: "#2A68B8",
      highlightEdge: "rgba(255,255,255,0.12)",
      textPrimary: "#F5F5F7",
      textSecondary: "#D0D2DC",
      textTertiary: "#9CA0B0",
      textMuted: "#737888",
      accent: "#3B9BFF",
      accentSolid: "#0A84FF",
      accentText: "#5EB8FF",
      accentSoft: "rgba(10,132,255,0.18)",
      sky: "#40B0FF",
      indigo: "#6E6CF5",
      indigoSoft: "rgba(110,108,245,0.20)",
      green: "#34C759",
      greenText: "#45D469",
      greenSoft: "rgba(52,199,89,0.18)",
      amber: "#FF9F0A",
      amberText: "#FFB340",
      amberSoft: "rgba(255,159,10,0.18)",
      red: "#FF453A",
      redSoft: "rgba(255,69,58,0.18)",
      shadowColor: "#000000",
      shadowOpacity: "0.42",
      glowOpacity1: "0.24",
      glowOpacity2: "0.18",
      badgeBg: "#1A1F2B",
      badgeLabelBg: "#232938",
      badgeBorder: "#323A4E",
      trackBg: "#2B3244",
      dividerLine: "rgba(255,255,255,0.12)",
    };
  }
  return {
    id: "l",
    bg0: "#FBFBFD",
    bg1: "#F4F7FC",
    bg2: "#EAF1FB",
    surfaceCard: "#FFFFFF",
    surfaceSoft: "#F5F7FB",
    surfaceInset: "#EEF2F8",
    surfaceWin: "#F6F8FC",
    surfaceWinInner: "#FFFFFF",
    border: "#E2E8F0",
    borderStrong: "#CBD5E1",
    borderAccent: "#7BB8FF",
    highlightEdge: "rgba(255,255,255,0.95)",
    textPrimary: "#1D1D1F",
    textSecondary: "#43434A",
    textTertiary: "#686872",
    textMuted: "#86868F",
    accent: "#007AFF",
    accentSolid: "#0066D6",
    accentText: "#005EC4",
    accentSoft: "rgba(0,122,255,0.11)",
    sky: "#40B0FF",
    indigo: "#4F4CE0",
    indigoSoft: "rgba(79,76,224,0.11)",
    green: "#28B84C",
    greenText: "#187A32",
    greenSoft: "rgba(52,199,89,0.14)",
    amber: "#E68A00",
    amberText: "#9E5C00",
    amberSoft: "rgba(255,159,10,0.15)",
    red: "#E5352B",
    redSoft: "rgba(255,59,48,0.12)",
    shadowColor: "#0F172A",
    shadowOpacity: "0.07",
    glowOpacity1: "0.20",
    glowOpacity2: "0.14",
    badgeBg: "#FFFFFF",
    badgeLabelBg: "#F1F5FA",
    badgeBorder: "#DCE3EE",
    trackBg: "#E6EBF3",
    dividerLine: "rgba(15,23,42,0.11)",
  };
}

/** 渲染内嵌标准谐波分流 Ocean Squircle 图标片段（原画布 512x512） */
function renderSquircleMark(squirclePath, idPrefix, x, y, scale, filterAttr = "") {
  return `
  <g transform="translate(${x}, ${y}) scale(${scale})" ${filterAttr}>
    <path d="${squirclePath}" fill="url(#${idPrefix}-sqbg)"/>
    <path d="${squirclePath}" fill="url(#${idPrefix}-sqglow)"/>
    <path d="${squirclePath}" stroke="#FFFFFF" stroke-opacity="0.34" stroke-width="4"/>
    <path d="M 138,256 C 234,256 244,346 368,346" stroke="#FFFFFF" stroke-opacity="0.56" stroke-width="58" stroke-linecap="round"/>
    <path d="M 138,256 C 234,256 244,166 368,166" stroke="#FFFFFF" stroke-width="58" stroke-linecap="round"/>
    <circle cx="368" cy="256" r="29" fill="#FFFFFF" fill-opacity="0.92"/>
  </g>`;
}

/** 1. 生成英雄横幅（1200x440 或 1200x630 封面版） */
function buildHeroBanner(mode, version, squirclePath, height = 440) {
  const t = getTheme(mode);
  const p = `smx-hb-${t.id}-${height}`;
  const isTall = height === 630;
  const contentY = isTall ? 156 : 74;
  const iconX = 96;
  const iconY = isTall ? 176 : 92;
  const iconScale = 0.50;
  const waveYShift = isTall ? 75 : 0;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 ${height}" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="52%" stop-color="${t.bg1}"/>
      <stop offset="100%" stop-color="${t.bg2}"/>
    </linearGradient>
    <radialGradient id="${p}-glow1" cx="76%" cy="20%" r="48%">
      <stop offset="0%" stop-color="#40B0FF" stop-opacity="${t.glowOpacity1}"/>
      <stop offset="100%" stop-color="#40B0FF" stop-opacity="0"/>
    </radialGradient>
    <radialGradient id="${p}-glow2" cx="20%" cy="84%" r="46%">
      <stop offset="0%" stop-color="#3E44E0" stop-opacity="${t.glowOpacity2}"/>
      <stop offset="100%" stop-color="#3E44E0" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="${p}-sqbg" x1="12%" y1="4%" x2="88%" y2="96%">
      <stop offset="0%" stop-color="#40B0FF"/>
      <stop offset="48%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#3E44E0"/>
    </linearGradient>
    <radialGradient id="${p}-sqglow" cx="28%" cy="14%" r="64%">
      <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.34"/>
      <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
    <filter id="${p}-sh" x="-20%" y="-20%" width="140%" height="145%">
      <feDropShadow dx="0" dy="18" stdDeviation="20" flood-color="#0060DF" flood-opacity="${mode === "dark" ? "0.42" : "0.26"}"/>
    </filter>
    <clipPath id="${p}-clip">
      <rect x="0.5" y="0.5" width="1199" height="${height - 1}" rx="28"/>
    </clipPath>
  </defs>

  <g clip-path="url(#${p}-clip)">
    <rect width="1200" height="${height}" fill="url(#${p}-bg)"/>
    <rect width="1200" height="${height}" fill="url(#${p}-glow1)"/>
    <rect width="1200" height="${height}" fill="url(#${p}-glow2)"/>

    <!-- 背景三轨谐波流动装饰 -->
    <path d="M -40,${290 + waveYShift} C 310,${290 + waveYShift} 460,${110 + waveYShift} 1240,${110 + waveYShift}" stroke="#40B0FF" stroke-opacity="${mode === "dark" ? "0.09" : "0.07"}" stroke-width="44" stroke-linecap="round"/>
    <path d="M -40,${290 + waveYShift} C 340,${290 + waveYShift} 500,${245 + waveYShift} 1240,${245 + waveYShift}" stroke="#007AFF" stroke-opacity="${mode === "dark" ? "0.07" : "0.055"}" stroke-width="34" stroke-linecap="round"/>
    <path d="M -40,${290 + waveYShift} C 310,${290 + waveYShift} 460,${375 + waveYShift} 1240,${375 + waveYShift}" stroke="#3E44E0" stroke-opacity="${mode === "dark" ? "0.08" : "0.055"}" stroke-width="40" stroke-linecap="round"/>

    <!-- 左侧主品牌超椭圆图标 -->
    ${renderSquircleMark(squirclePath, p, iconX, iconY, iconScale, `filter="url(#${p}-sh)"`)}

    <!-- 右侧主标题与特性胶囊群 -->
    <g transform="translate(412, ${contentY})">
      <!-- 顶部开源状态胶囊 -->
      <rect x="0" y="0" width="286" height="36" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
      <circle cx="20" cy="18" r="5" fill="#34C759"/>
      <text x="35" y="23" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="600">v${version} · Windows 10/11 开源免费</text>

      <!-- 主品牌名 -->
      <text x="0" y="114" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="78" font-weight="750" letter-spacing="-2.4">Submixr</text>

      <!-- 主短句定位 -->
      <text x="2" y="160" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="25" font-weight="600" letter-spacing="-0.3">同一路声音，同时流向多台设备。</text>
      <text x="2" y="192" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="16" font-weight="500">无需理解复杂总线与硬件调音台，勾选输出设备即刻同步分流。</text>

      <!-- 四枚紧凑特性胶囊 -->
      <g transform="translate(0, 224)">
        <rect x="0" y="0" width="166" height="40" rx="12" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.1"/>
        <path d="M 16,20 C 21,20 22,14 28,14 M 16,20 C 21,20 22,26 28,26" stroke="${t.accent}" stroke-width="2.2" stroke-linecap="round"/>
        <circle cx="29" cy="14" r="2.2" fill="${t.accent}"/>
        <circle cx="29" cy="26" r="2.2" fill="#34C759"/>
        <text x="41" y="25" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="600">单源多路同步</text>

        <rect x="180" y="0" width="166" height="40" rx="12" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.1"/>
        <circle cx="201" cy="20" r="7" stroke="${t.indigo}" stroke-width="2"/>
        <circle cx="201" cy="20" r="2.5" fill="#34C759"/>
        <text x="218" y="25" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="600">静音常驻可控</text>

        <rect x="360" y="0" width="160" height="40" rx="12" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.1"/>
        <path d="M 382,11 L 375,21 H 381 L 379,29 L 388,18.5 H 382 Z" fill="${t.accent}"/>
        <text x="398" y="25" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="600">Rust 无锁内核</text>

        <rect x="534" y="0" width="160" height="40" rx="12" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.1"/>
        <path d="M 559,15 A 6.5,6.5 0 1 0 560.5,24.5" stroke="#34C759" stroke-width="2.2" stroke-linecap="round"/>
        <polyline points="555 12 560 15 555.5 18" stroke="#34C759" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
        <text x="571" y="25" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="600">热插拔自愈</text>
      </g>
    </g>
  </g>
  <rect x="0.5" y="0.5" width="1199" height="${height - 1}" rx="28" stroke="${t.border}" stroke-width="1"/>
</svg>`;
}

/** 2. 生成自托管圆角胶囊徽章 */
function buildBadge(mode, key, label, value, dotColor, valueColorOverride) {
  const t = getTheme(mode);
  const estimatePx = (text) => {
    let w = 0;
    for (const ch of text) {
      w += ch.charCodeAt(0) > 127 ? 13.2 : 7.6;
    }
    return w;
  };
  const labelW = Math.ceil(estimatePx(label)) + 34;
  const valW = Math.ceil(estimatePx(value)) + 28;
  const totalW = labelW + valW;
  const h = 30;
  const valColor = valueColorOverride || t.accentText;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="${totalW}" height="${h}" viewBox="0 0 ${totalW} ${h}" fill="none">
  <rect x="0.5" y="0.5" width="${totalW - 1}" height="${h - 1}" rx="9" fill="${t.badgeBg}" stroke="${t.badgeBorder}" stroke-width="1"/>
  <path d="M 9,1 H ${labelW} V ${h - 1} H 9 C 4.5,29 1,25.5 1,21 V 9 C 1,4.5 4.5,1 9,1 Z" fill="${t.badgeLabelBg}"/>
  <line x1="${labelW}" y1="1" x2="${labelW}" y2="${h - 1}" stroke="${t.badgeBorder}" stroke-width="1"/>
  <circle cx="14" cy="15" r="3.5" fill="${dotColor}"/>
  <text x="${24 + (labelW - 24) / 2}" y="19.5" text-anchor="middle" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="12.5" font-weight="600">${label}</text>
  <text x="${labelW + valW / 2}" y="19.5" text-anchor="middle" fill="${valColor}" font-family="${SANS_FONT}" font-size="12.5" font-weight="650">${value}</text>
</svg>`;
}

/** 3. 生成谐波分流核心原理图（1120x400） */
function buildHarmonicFlow(mode, squirclePath) {
  const t = getTheme(mode);
  const p = `smx-hf-${t.id}`;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 400" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <linearGradient id="${p}-f1" x1="470" y1="186" x2="700" y2="82" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#40B0FF"/>
    </linearGradient>
    <linearGradient id="${p}-f2" x1="470" y1="186" x2="700" y2="196" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#5E5CE6"/>
    </linearGradient>
    <linearGradient id="${p}-f3" x1="470" y1="186" x2="700" y2="310" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="${t.accent}" stop-opacity="0.45"/>
      <stop offset="100%" stop-color="${t.textMuted}" stop-opacity="0.32"/>
    </linearGradient>
    <linearGradient id="${p}-sqbg" x1="12%" y1="4%" x2="88%" y2="96%">
      <stop offset="0%" stop-color="#40B0FF"/>
      <stop offset="48%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#3E44E0"/>
    </linearGradient>
    <radialGradient id="${p}-sqglow" cx="28%" cy="14%" r="64%">
      <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.34"/>
      <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="${p}-music" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#FF5E7E"/>
      <stop offset="100%" stop-color="#FF2D55"/>
    </linearGradient>
    <filter id="${p}-cardsh" x="-10%" y="-15%" width="120%" height="140%">
      <feDropShadow dx="0" dy="8" stdDeviation="12" flood-color="${t.shadowColor}" flood-opacity="${t.shadowOpacity}"/>
    </filter>
    <filter id="${p}-hubsh" x="-25%" y="-25%" width="150%" height="150%">
      <feDropShadow dx="0" dy="12" stdDeviation="16" flood-color="#007AFF" flood-opacity="${mode === "dark" ? "0.42" : "0.28"}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="399" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 流畅贝塞尔扇出通路 -->
  <path d="M 332,186 L 474,186" stroke="${t.accent}" stroke-width="4.5" stroke-linecap="round"/>
  <path d="M 548,186 C 626,186 618,82 702,82" stroke="url(#${p}-f1)" stroke-width="4.5" stroke-linecap="round"/>
  <path d="M 548,186 C 618,186 632,196 702,196" stroke="url(#${p}-f2)" stroke-width="4.5" stroke-linecap="round"/>
  <path d="M 548,186 C 626,186 618,310 702,310" stroke="url(#${p}-f3)" stroke-width="3.2" stroke-linecap="round" stroke-dasharray="7 7"/>

  <!-- 通路在线脉动节点 -->
  <circle cx="404" cy="186" r="4.5" fill="#40B0FF"/>
  <circle cx="628" cy="128" r="4.5" fill="#40B0FF"/>
  <circle cx="628" cy="191" r="4.5" fill="#6E6CF5"/>

  <!-- 左侧：应用音频源卡片 -->
  <g filter="url(#${p}-cardsh)">
    <rect x="42" y="102" width="290" height="176" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="64" y="126" width="54" height="54" rx="14" fill="url(#${p}-music)"/>
    <path d="M 85,163 V 144 L 101,141 V 159" stroke="#FFFFFF" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>
    <circle cx="82" cy="163" r="3.6" fill="#FFFFFF"/>
    <circle cx="98" cy="159" r="3.6" fill="#FFFFFF"/>

    <text x="132" y="148" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="18" font-weight="700">应用音频源</text>
    <text x="132" y="170" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="13" font-weight="600">正在运行 · 2 路同步输出</text>

    <!-- 响度融合滑块条 -->
    <rect x="64" y="200" width="246" height="10" rx="5" fill="${t.trackBg}"/>
    <rect x="64" y="200" width="184" height="10" rx="5" fill="${t.accent}"/>
    <circle cx="248" cy="205" r="7.5" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2.5"/>

    <!-- 静音/常驻状态徽章 -->
    <rect x="64" y="226" width="246" height="32" rx="10" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <circle cx="80" cy="242" r="4" fill="#34C759"/>
    <text x="92" y="246.5" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="12" font-weight="550">静音 / 后台切换时仍持久常驻可控</text>
  </g>

  <!-- 中央：Submixr 谐波分流枢纽 -->
  <circle cx="511" cy="186" r="56" fill="${t.accentSoft}"/>
  ${renderSquircleMark(squirclePath, p, 469, 144, 0.164, `filter="url(#${p}-hubsh)"`)}
  <text x="511" y="264" text-anchor="middle" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="15" font-weight="700">Submixr 实时引擎</text>
  <rect x="406" y="276" width="210" height="28" rx="14" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1"/>
  <text x="511" y="294.5" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="12" font-weight="550">USB/IP · UAC 1.0 · 无锁环形缓冲</text>

  <!-- 右侧输出 1：蓝牙头戴耳机 -->
  <g filter="url(#${p}-cardsh)">
    <rect x="702" y="38" width="374" height="88" rx="20" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.5"/>
    <rect x="722" y="56" width="52" height="52" rx="14" fill="${t.accentSoft}"/>
    <g transform="translate(736, 70)">
      <rect x="3" y="13" width="4.2" height="7" rx="2.1" fill="${t.accent}" fill-opacity="0.24" stroke="${t.accentText}" stroke-width="1.8"/>
      <rect x="16.8" y="13" width="4.2" height="7" rx="2.1" fill="${t.accent}" fill-opacity="0.24" stroke="${t.accentText}" stroke-width="1.8"/>
      <path d="M 4.5,13.5 V 12 A 7.5,7.5 0 0 1 19.5,12 V 13.5" stroke="${t.accentText}" stroke-width="1.8" stroke-linecap="round"/>
    </g>
    <text x="790" y="76" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="16" font-weight="650">蓝牙头戴耳机</text>
    <text x="790" y="99" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="12.5" font-weight="550">同步输出中 · 音量 85% · 延迟 0 ms</text>
    <circle cx="1040" cy="82" r="14" fill="${t.accentSolid}"/>
    <path d="M 1034,82.2 L 1038.2,86.4 L 1046.5,77.6" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
  </g>

  <!-- 右侧输出 2：桌面监听音箱 -->
  <g filter="url(#${p}-cardsh)">
    <rect x="702" y="152" width="374" height="88" rx="20" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.5"/>
    <rect x="722" y="170" width="52" height="52" rx="14" fill="${t.indigoSoft}"/>
    <g transform="translate(736, 184)">
      <rect x="5" y="2.8" width="14" height="18.4" rx="3.2" fill="${t.indigo}" fill-opacity="0.22" stroke="${t.indigo}" stroke-width="1.8"/>
      <circle cx="12" cy="7.5" r="1.2" fill="${t.indigo}"/>
      <circle cx="12" cy="14.5" r="3.2" stroke="${t.indigo}" stroke-width="1.8"/>
    </g>
    <text x="790" y="190" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="16" font-weight="650">桌面监听音箱（USB DAC）</text>
    <text x="790" y="213" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="12.5" font-weight="550">同步输出中 · 音量 70% · +18 ms 对齐</text>
    <circle cx="1040" cy="196" r="14" fill="${t.accentSolid}"/>
    <path d="M 1034,196.2 L 1038.2,200.4 L 1046.5,191.6" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
  </g>

  <!-- 右侧输出 3：OBS 直播虚拟通道 -->
  <g opacity="0.82" filter="url(#${p}-cardsh)">
    <rect x="702" y="266" width="374" height="88" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="722" y="284" width="52" height="52" rx="14" fill="${t.surfaceSoft}"/>
    <g transform="translate(736, 298)">
      <rect x="3.5" y="4.5" width="17" height="15" rx="3.5" stroke="${t.textTertiary}" stroke-width="1.8"/>
      <circle cx="12" cy="12" r="2.1" fill="${t.textTertiary}"/>
      <path d="M 8.2,9.2 A 4.8,4.8 0 0 0 8.2,14.8 M 15.8,9.2 A 4.8,4.8 0 0 1 15.8,14.8" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round"/>
    </g>
    <text x="790" y="304" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="16" font-weight="650">OBS 直播虚拟分轨</text>
    <text x="790" y="327" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="12.5" font-weight="500">点击勾选即可加入输出 · 独立推子控制</text>
    <circle cx="1040" cy="310" r="13.5" fill="${t.surfaceSoft}" stroke="${t.borderStrong}" stroke-width="2"/>
  </g>
</svg>`;
}

/** 4. 生成核心能力 2x2 Bento 网格图（1120x440） */
function buildFeatureBento(mode) {
  const t = getTheme(mode);
  const p = `smx-fb-${t.id}`;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 440" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <filter id="${p}-sh" x="-10%" y="-15%" width="120%" height="140%">
      <feDropShadow dx="0" dy="8" stdDeviation="12" flood-color="${t.shadowColor}" flood-opacity="${t.shadowOpacity}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="439" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 卡片 1：单音源多设备矩阵 -->
  <g transform="translate(28, 28)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <!-- 微插画：三轨勾选开关 -->
    <rect x="40" y="46" width="104" height="22" rx="8" fill="${t.surfaceCard}" stroke="${t.border}"/>
    <rect x="48" y="53" width="48" height="8" rx="4" fill="${t.accent}"/>
    <rect x="112" y="50" width="24" height="14" rx="7" fill="${t.accentSolid}"/>
    <circle cx="129" cy="57" r="5" fill="#FFFFFF"/>

    <rect x="40" y="80" width="104" height="22" rx="8" fill="${t.surfaceCard}" stroke="${t.border}"/>
    <rect x="48" y="87" width="60" height="8" rx="4" fill="${t.indigo}"/>
    <rect x="112" y="84" width="24" height="14" rx="7" fill="${t.accentSolid}"/>
    <circle cx="129" cy="91" r="5" fill="#FFFFFF"/>

    <rect x="40" y="114" width="104" height="22" rx="8" fill="${t.surfaceCard}" stroke="${t.border}"/>
    <rect x="48" y="121" width="36" height="8" rx="4" fill="${t.trackBg}"/>
    <rect x="112" y="118" width="24" height="14" rx="7" fill="${t.trackBg}"/>
    <circle cx="119" cy="125" r="5" fill="#FFFFFF"/>

    <text x="184" y="54" fill="${t.accentText}" font-family="${SANS_FONT}" font-size="12" font-weight="700" letter-spacing="0.6">01 · MULTI-OUTPUT MATRIX</text>
    <text x="184" y="84" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="21" font-weight="700">单音源多设备并行分流</text>
    <text x="184" y="116" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">按应用勾选任意物理或虚拟输出组合，</text>
    <text x="184" y="140" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">每路支持独立推子增益与毫秒级延迟对齐。</text>
  </g>

  <!-- 卡片 2：静音与后台持久控音 -->
  <g transform="translate(572, 28)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <!-- 微插画：静音徽章仍在线 + 自身过滤盾 -->
    <rect x="40" y="44" width="104" height="44" rx="12" fill="${t.surfaceCard}" stroke="${t.borderAccent}"/>
    <circle cx="62" cy="66" r="12" fill="${t.redSoft}"/>
    <path d="M 56,66 L 61,62 V 70 Z M 65,62 L 69,70 M 69,62 L 65,70" stroke="${t.red}" stroke-width="1.8" stroke-linecap="round"/>
    <rect x="82" y="58" width="48" height="6" rx="3" fill="${t.textPrimary}" fill-opacity="0.75"/>
    <rect x="82" y="70" width="34" height="5" rx="2.5" fill="${t.green}"/>

    <rect x="40" y="102" width="104" height="38" rx="10" fill="${t.surfaceCard}" stroke="${t.border}"/>
    <path d="M 58,112 L 67,115 V 122 C 67,127 63,130 58,132 C 53,130 49,127 49,122 V 115 Z" fill="${t.accentSoft}" stroke="${t.accentText}" stroke-width="1.6"/>
    <rect x="76" y="118" width="54" height="6" rx="3" fill="${t.textMuted}"/>

    <text x="184" y="54" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="12" font-weight="700" letter-spacing="0.6">02 · PERSISTENT SESSION</text>
    <text x="184" y="84" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="21" font-weight="700">静音及后台应用持久检测</text>
    <text x="184" y="116" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">应用静音或暂停后会话依旧驻留可调；</text>
    <text x="184" y="140" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">自动屏蔽 Submixr 自身进程，严防自激回环。</text>
  </g>

  <!-- 卡片 3：10 段参量 EQ 与 AI 降噪 -->
  <g transform="translate(28, 228)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <!-- 微插画：10 段平滑 EQ 曲线 -->
    <line x1="38" y1="104" x2="146" y2="104" stroke="${t.borderStrong}" stroke-width="1" stroke-dasharray="3 3"/>
    <rect x="44" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="64" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="84" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="104" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="124" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <path d="M 47,114 C 57,114 58,82 67,82 C 77,82 77,94 87,94 C 97,94 98,74 107,74 C 117,74 117,108 127,108" stroke="${t.accent}" stroke-width="3" stroke-linecap="round"/>
    <circle cx="67" cy="82" r="4.5" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>
    <circle cx="107" cy="74" r="4.5" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>

    <text x="184" y="54" fill="${t.indigo}" font-family="${SANS_FONT}" font-size="12" font-weight="700" letter-spacing="0.6">03 · DSP &amp; AI DENOISE</text>
    <text x="184" y="84" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="21" font-weight="700">10 段参量 EQ 与实时 AI 降噪</text>
    <text x="184" y="116" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">内置 31Hz–16kHz 10 段参量均衡器与配方，</text>
    <text x="184" y="140" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">结合 nnnoiseless 神经网络与 VAD 门控压制底噪。</text>
  </g>

  <!-- 卡片 4：热插拔流转与硬件圆角 -->
  <g transform="translate(572, 228)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <!-- 微插画：热插拔双圆环自愈 -->
    <path d="M 114,76 A 26,26 0 0 0 70,74 L 64,80" stroke="${t.amber}" stroke-width="3.2" stroke-linecap="round"/>
    <path d="M 64,68 V 80 H 76" stroke="${t.amber}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>
    <path d="M 70,108 A 26,26 0 0 0 114,110 L 120,104" stroke="${t.green}" stroke-width="3.2" stroke-linecap="round"/>
    <path d="M 120,116 V 104 H 108" stroke="${t.green}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>
    <circle cx="92" cy="92" r="10" fill="${t.accentSoft}"/>
    <circle cx="92" cy="92" r="4.5" fill="${t.green}"/>

    <text x="184" y="54" fill="${t.amberText}" font-family="${SANS_FONT}" font-size="12" font-weight="700" letter-spacing="0.6">04 · AUTO-HEAL &amp; NATIVE UI</text>
    <text x="184" y="84" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="21" font-weight="700">热插拔自动流转与无感自愈</text>
    <text x="184" y="116" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">耳机或 USB DAC 断连即切回在线通道，重连</text>
    <text x="184" y="140" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="14" font-weight="500">无感恢复；纯实底硬件圆角窗口告别渲染伪影。</text>
  </g>
</svg>`;
}

/** 5. 生成双窗桌面界面与品牌视觉资产展示图（1120x480） */
function buildUiShowcase(mode, squirclePath) {
  const t = getTheme(mode);
  const p = `smx-ui-${t.id}`;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 488" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <linearGradient id="${p}-sqbg" x1="12%" y1="4%" x2="88%" y2="96%">
      <stop offset="0%" stop-color="#40B0FF"/>
      <stop offset="48%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#3E44E0"/>
    </linearGradient>
    <radialGradient id="${p}-sqglow" cx="28%" cy="14%" r="64%">
      <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.34"/>
      <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="${p}-obs" x1="50%" y1="0%" x2="50%" y2="100%">
      <stop offset="0%" stop-color="#2C2C32"/>
      <stop offset="100%" stop-color="#141418"/>
    </linearGradient>
    <linearGradient id="${p}-por" x1="50%" y1="0%" x2="50%" y2="100%">
      <stop offset="0%" stop-color="#FFFFFF"/>
      <stop offset="100%" stop-color="#EAEFF6"/>
    </linearGradient>
    <filter id="${p}-winsh" x="-12%" y="-12%" width="124%" height="130%">
      <feDropShadow dx="0" dy="14" stdDeviation="16" flood-color="${t.shadowColor}" flood-opacity="${mode === "dark" ? "0.52" : "0.12"}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="487" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 左窗：托盘极简控音浮窗 (Win11 硬件圆角无边框) -->
  <g transform="translate(36, 28)" filter="url(#${p}-winsh)">
    <rect width="344" height="304" rx="18" fill="${t.surfaceWin}" stroke="${t.borderStrong}" stroke-width="1.3"/>
    <!-- 顶栏 -->
    <g transform="translate(18, 16)">
      ${renderSquircleMark(squirclePath, p, 0, 0, 0.048)}
      <text x="34" y="18" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14.5" font-weight="700">Submixr</text>
      <rect x="242" y="1" width="66" height="22" rx="11" fill="${t.greenSoft}"/>
      <circle cx="254" cy="12" r="3.5" fill="#34C759"/>
      <text x="264" y="16" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11" font-weight="600">运行中</text>
    </g>

    <!-- 主输出卡片 -->
    <rect x="16" y="54" width="312" height="100" rx="14" fill="${t.surfaceWinInner}" stroke="${t.border}" stroke-width="1"/>
    <text x="30" y="76" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11.5" font-weight="600">默认主输出设备</text>
    <rect x="30" y="88" width="284" height="28" rx="9" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <circle cx="46" cy="102" r="4" fill="#34C759"/>
    <text x="58" y="106.5" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="12.5" font-weight="600">扬声器 (USB Audio DAC)</text>
    <text x="298" y="106" text-anchor="end" fill="${t.accentText}" font-family="${MONO_FONT}" font-size="12" font-weight="700">82%</text>
    <!-- 响度融合音量条 -->
    <rect x="30" y="128" width="284" height="12" rx="6" fill="${t.trackBg}"/>
    <rect x="30" y="128" width="232" height="12" rx="6" fill="${t.accent}"/>
    <circle cx="262" cy="134" r="7" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>

    <!-- 麦克风降噪卡 -->
    <rect x="16" y="166" width="312" height="72" rx="14" fill="${t.surfaceWinInner}" stroke="${t.border}" stroke-width="1"/>
    <text x="30" y="189" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="13.5" font-weight="650">麦克风 AI 降噪</text>
    <text x="30" y="209" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11.5">实时语音增强与噪声门控</text>
    <rect x="272" y="184" width="40" height="22" rx="11" fill="${t.accentSolid}"/>
    <circle cx="301" cy="195" r="8" fill="#FFFFFF"/>

    <!-- 底部跳转工作区按钮 -->
    <rect x="16" y="250" width="312" height="38" rx="12" fill="${t.accentSolid}"/>
    <text x="172" y="274" text-anchor="middle" fill="#FFFFFF" font-family="${SANS_FONT}" font-size="13.5" font-weight="650">打开应用声音与多设备工作区</text>
  </g>

  <!-- 右窗：应用声音工作区窗口 -->
  <g transform="translate(410, 28)" filter="url(#${p}-winsh)">
    <rect width="674" height="304" rx="18" fill="${t.surfaceWin}" stroke="${t.borderStrong}" stroke-width="1.3"/>
    <!-- 窗口分段顶栏 -->
    <rect x="18" y="14" width="638" height="38" rx="12" fill="${t.surfaceWinInner}" stroke="${t.border}"/>
    <text x="36" y="38" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="700">Submixr 工作区</text>
    <rect x="208" y="20" width="256" height="26" rx="9" fill="${t.surfaceSoft}"/>
    <rect x="212" y="23" width="84" height="20" rx="7" fill="${t.accentSolid}"/>
    <text x="254" y="37" text-anchor="middle" fill="#FFFFFF" font-family="${SANS_FONT}" font-size="11.5" font-weight="650">多媒体控制</text>
    <text x="336" y="37" text-anchor="middle" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="11.5" font-weight="600">降噪与均衡器</text>
    <text x="424" y="37" text-anchor="middle" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="11.5" font-weight="600">性能与设置</text>
    <!-- 右侧极简窗口控制按钮（最小化 / 最大化 / 关闭） -->
    <line x1="593" y1="33" x2="603" y2="33" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round"/>
    <rect x="613" y="28" width="10" height="10" rx="2" stroke="${t.textTertiary}" stroke-width="1.5"/>
    <path d="M 634,28.5 L 643,37.5 M 643,28.5 L 634,37.5" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round"/>

    <!-- 工作区左栏：应用列表 -->
    <rect x="18" y="64" width="332" height="224" rx="14" fill="${t.surfaceWinInner}" stroke="${t.border}"/>
    <!-- 应用 1（选中） -->
    <rect x="28" y="74" width="312" height="64" rx="12" fill="${t.accentSoft}" stroke="${t.borderAccent}" stroke-width="1.2"/>
    <rect x="40" y="88" width="36" height="36" rx="10" fill="#FF375F"/>
    <path d="M 55,112 V 99 L 65,97 V 109" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
    <circle cx="53" cy="112" r="2.5" fill="#FFFFFF"/>
    <circle cx="63" cy="109" r="2.5" fill="#FFFFFF"/>
    <text x="86" y="102" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="13.5" font-weight="650">网易云音乐</text>
    <text x="86" y="120" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11.5" font-weight="600">双路输出 · 耳机 + 音箱</text>
    <rect x="254" y="96" width="72" height="20" rx="10" fill="${t.accentSolid}"/>
    <text x="290" y="110" text-anchor="middle" fill="#FFFFFF" font-family="${SANS_FONT}" font-size="11" font-weight="600">2 路活跃</text>

    <!-- 应用 2（后台静音持久检测到） -->
    <rect x="28" y="146" width="312" height="62" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <rect x="40" y="159" width="36" height="36" rx="10" fill="#0A84FF"/>
    <circle cx="58" cy="177" r="8.5" stroke="#FFFFFF" stroke-width="1.8"/>
    <path d="M 50,177 H 66 M 58,168.5 C 61,172 61,182 58,185.5 M 58,168.5 C 55,172 55,182 58,185.5" stroke="#FFFFFF" stroke-width="1.4" stroke-linecap="round"/>
    <text x="86" y="174" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="13.5" font-weight="650">Microsoft Edge</text>
    <text x="86" y="192" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11.5">已静音 · 后台已选设备仍在线可控</text>

    <!-- 应用 3 -->
    <rect x="28" y="216" width="312" height="62" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <rect x="40" y="229" width="36" height="36" rx="10" fill="#5856D6"/>
    <circle cx="58" cy="247" r="7.5" stroke="#FFFFFF" stroke-width="1.8"/>
    <circle cx="58" cy="247" r="2.8" fill="#FFFFFF"/>
    <text x="86" y="244" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="13.5" font-weight="650">OBS Studio</text>
    <text x="86" y="262" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11.5">监听 + 观众分轨独立推子</text>

    <!-- 工作区右栏：勾选输出设备 + 延迟 -->
    <rect x="362" y="64" width="294" height="224" rx="14" fill="${t.surfaceWinInner}" stroke="${t.border}"/>
    <text x="378" y="88" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="12" font-weight="650">目标输出设备勾选与分路微调</text>

    <rect x="376" y="100" width="266" height="52" rx="11" fill="${t.surfaceSoft}" stroke="${t.borderAccent}"/>
    <rect x="388" y="117" width="18" height="18" rx="5" fill="${t.accentSolid}"/>
    <path d="M 392,126 L 395.5,129.5 L 402,122.5" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
    <text x="416" y="122" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="13" font-weight="600">蓝牙头戴耳机</text>
    <text x="416" y="140" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11">增益 85% · 延迟 0 ms</text>

    <rect x="376" y="160" width="266" height="52" rx="11" fill="${t.surfaceSoft}" stroke="${t.borderAccent}"/>
    <rect x="388" y="177" width="18" height="18" rx="5" fill="${t.accentSolid}"/>
    <path d="M 392,186 L 395.5,189.5 L 402,182.5" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
    <text x="416" y="182" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="13" font-weight="600">桌面监听音箱</text>
    <text x="416" y="200" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11">增益 70% · +18 ms 对齐</text>

    <rect x="376" y="220" width="266" height="52" rx="11" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <rect x="388" y="237" width="18" height="18" rx="5" fill="none" stroke="${t.borderStrong}" stroke-width="1.8"/>
    <text x="416" y="242" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="13" font-weight="600">Submixr Virtual Audio 01</text>
    <text x="416" y="260" fill="${t.textMuted}" font-family="${SANS_FONT}" font-size="11">虚拟回环通道 · 点击勾选接入</text>
  </g>

  <!-- 底部资产陈列条：三款图标 + 四态系统托盘 -->
  <rect x="36" y="352" width="510" height="110" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
  <text x="58" y="392" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="700">三款可切换官方主图标</text>
  <text x="58" y="416" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="12">外观设置实时切换，适配深/浅桌面与任务栏</text>
  <!-- 3 枚微缩图标 -->
  <g transform="translate(338, 370)">
    ${renderSquircleMark(squirclePath, p, 0, 0, 0.11)}
    <text x="28" y="75" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11" font-weight="600">海洋蓝</text>
  </g>
  <g transform="translate(406, 370)">
    <g transform="scale(0.11)">
      <path d="${squirclePath}" fill="url(#${p}-obs)" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="6"/>
      <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5E5CE6" stroke-width="58" stroke-linecap="round"/>
      <path d="M 138,256 C 234,256 244,166 368,166" stroke="#5AC8FA" stroke-width="58" stroke-linecap="round"/>
      <circle cx="368" cy="256" r="29" fill="#9CE2FF"/>
    </g>
    <text x="28" y="75" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11" font-weight="600">黑曜石</text>
  </g>
  <g transform="translate(474, 370)">
    <g transform="scale(0.11)">
      <path d="${squirclePath}" fill="url(#${p}-por)" stroke="#CBD5E1" stroke-width="8"/>
      <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5856D6" stroke-opacity="0.72" stroke-width="58" stroke-linecap="round"/>
      <path d="M 138,256 C 234,256 244,166 368,166" stroke="#007AFF" stroke-width="58" stroke-linecap="round"/>
      <circle cx="368" cy="256" r="29" fill="#007AFF"/>
    </g>
    <text x="28" y="75" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11" font-weight="600">陶瓷白</text>
  </g>

  <!-- 右下：四态系统托盘动态指示 -->
  <rect x="574" y="352" width="510" height="110" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
  <text x="596" y="392" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="700">四态系统托盘动态图标</text>
  <text x="596" y="416" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="12">16×16 整数像素对齐，实时反馈引擎健康度</text>

  <!-- 4 个托盘胶囊 -->
  <g transform="translate(838, 370)">
    <rect x="0" y="0" width="52" height="52" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <g transform="translate(14, 14)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.textPrimary}" stroke-opacity="0.48" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="1.7" fill="${t.textPrimary}"/>
    </g>
    <text x="26" y="75" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11" font-weight="600">待机</text>
  </g>
  <g transform="translate(900, 370)">
    <rect x="0" y="0" width="52" height="52" rx="12" fill="${t.accentSoft}" stroke="${t.borderAccent}"/>
    <g transform="translate(14, 14)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.accent}" stroke-opacity="0.65" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.accent}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="2.2" fill="#34C759"/>
    </g>
    <text x="26" y="75" text-anchor="middle" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11" font-weight="600">同播</text>
  </g>
  <g transform="translate(962, 370)">
    <rect x="0" y="0" width="52" height="52" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <g transform="translate(14, 14)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.textPrimary}" stroke-opacity="0.28" stroke-width="2.5" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-opacity="0.45" stroke-width="2.5" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="1.5" fill="${t.textPrimary}" fill-opacity="0.35"/>
      <path d="M 4.5,4.5 L 19.5,19.5" stroke="${t.red}" stroke-width="2.2" stroke-linecap="round"/>
    </g>
    <text x="26" y="75" text-anchor="middle" fill="${t.red}" font-family="${SANS_FONT}" font-size="11" font-weight="600">静音</text>
  </g>
  <g transform="translate(1024, 370)">
    <rect x="0" y="0" width="52" height="52" rx="12" fill="${t.amberSoft}" stroke="${t.amber}" stroke-opacity="0.5"/>
    <g transform="translate(14, 14)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 18.5,18" stroke="${t.textPrimary}" stroke-opacity="0.4" stroke-width="2.5" stroke-linecap="round" stroke-dasharray="2.5 3.5"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="2.2" fill="#FF9F0A"/>
    </g>
    <text x="26" y="75" text-anchor="middle" fill="${t.amberText}" font-family="${SANS_FONT}" font-size="11" font-weight="600">自愈</text>
  </g>
</svg>`;
}

/** 6. 生成分层工程架构与双许可结构图（1120x390） */
function buildArchitecture(mode) {
  const t = getTheme(mode);
  const p = `smx-ar-${t.id}`;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 390" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <filter id="${p}-sh" x="-10%" y="-15%" width="120%" height="140%">
      <feDropShadow dx="0" dy="6" stdDeviation="10" flood-color="${t.shadowColor}" flood-opacity="${t.shadowOpacity}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="389" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 顶层：桌面端宿主与界面 (GPL-3.0-only) -->
  <g transform="translate(36, 28)" filter="url(#${p}-sh)">
    <rect width="1048" height="92" rx="18" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.4"/>
    <rect x="22" y="20" width="184" height="52" rx="12" fill="${t.accentSoft}"/>
    <text x="114" y="43" text-anchor="middle" fill="${t.accentText}" font-family="${MONO_FONT}" font-size="13.5" font-weight="700">apps/desktop</text>
    <text x="114" y="61" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11.5" font-weight="600">GPL-3.0-only</text>

    <text x="230" y="42" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="17" font-weight="700">Tauri v2 桌面宿主与 Svelte 5 + Tailwind v4 双色界面</text>
    <text x="230" y="68" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="13.5" font-weight="500">托盘极简控音浮窗 · 应用声音工作区 · Win11 硬件圆角（DWM）· 现代安装与卸载图形向导</text>
  </g>

  <!-- 纵向连接线 1 -> 2 -->
  <path d="M 210,120 V 150 M 560,120 V 150 M 910,120 V 150" stroke="${t.accent}" stroke-width="2" stroke-dasharray="4 4"/>
  <circle cx="210" cy="148" r="3.5" fill="${t.accent}"/>
  <circle cx="560" cy="148" r="3.5" fill="${t.indigo}"/>
  <circle cx="910" cy="148" r="3.5" fill="${t.green}"/>

  <!-- 中层：三大 Rust 核心引擎 Crate (Apache-2.0) -->
  <g transform="translate(36, 150)" filter="url(#${p}-sh)">
    <!-- submixr-audio -->
    <rect x="0" y="0" width="332" height="102" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <text x="22" y="30" fill="${t.accentText}" font-family="${MONO_FONT}" font-size="14" font-weight="700">crates/submixr-audio</text>
    <rect x="236" y="14" width="78" height="22" rx="11" fill="${t.greenSoft}"/>
    <text x="275" y="29" text-anchor="middle" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11" font-weight="650">Apache-2.0</text>
    <text x="22" y="58" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="650">WASAPI 采集与多路扇出引擎</text>
    <text x="22" y="80" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="12.5">静音会话持久检测 · 热插拔回退自愈</text>

    <!-- submixr-dsp -->
    <rect x="358" y="0" width="332" height="102" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <text x="380" y="30" fill="${t.indigo}" font-family="${MONO_FONT}" font-size="14" font-weight="700">crates/submixr-dsp</text>
    <rect x="594" y="14" width="78" height="22" rx="11" fill="${t.greenSoft}"/>
    <text x="633" y="29" text-anchor="middle" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11" font-weight="650">Apache-2.0</text>
    <text x="380" y="58" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="650">信号处理与 AI 语音降噪管线</text>
    <text x="380" y="80" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="12.5">10 段参量均衡器 · nnnoiseless + VAD</text>

    <!-- submixr-virt -->
    <rect x="716" y="0" width="332" height="102" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <text x="738" y="30" fill="${t.greenText}" font-family="${MONO_FONT}" font-size="14" font-weight="700">crates/submixr-virt</text>
    <rect x="952" y="14" width="78" height="22" rx="11" fill="${t.greenSoft}"/>
    <text x="991" y="29" text-anchor="middle" fill="${t.greenText}" font-family="${SANS_FONT}" font-size="11" font-weight="650">Apache-2.0</text>
    <text x="738" y="58" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="14" font-weight="650">用户态虚拟音频设备服务端</text>
    <text x="738" y="80" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="12.5">USB/IP 协议栈 · UAC 1.0 多线缆端点</text>
  </g>

  <!-- 纵向连接线 2 -> 3 -->
  <path d="M 910,252 V 280" stroke="${t.amber}" stroke-width="2" stroke-dasharray="4 4"/>
  <circle cx="910" cy="278" r="3.5" fill="${t.amber}"/>

  <!-- 底层：驱动与安装分发层 (BSD-2-Clause) -->
  <g transform="translate(36, 280)" filter="url(#${p}-sh)">
    <rect width="1048" height="82" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="22" y="16" width="184" height="50" rx="12" fill="${t.amberSoft}"/>
    <text x="114" y="38" text-anchor="middle" fill="${t.amberText}" font-family="${MONO_FONT}" font-size="13.5" font-weight="700">installer/driver</text>
    <text x="114" y="56" text-anchor="middle" fill="${t.textTertiary}" font-family="${SANS_FONT}" font-size="11.5" font-weight="600">BSD-2-Clause 签名原件</text>

    <text x="230" y="38" fill="${t.textPrimary}" font-family="${SANS_FONT}" font-size="16" font-weight="700">usbip-win2 内核 UDE 虚拟总线驱动 + NSIS 自制现代向导</text>
    <text x="230" y="61" fill="${t.textSecondary}" font-family="${SANS_FONT}" font-size="13">保留微软 attestation 签名零字节修改 · 安装前 SHA-256 与证书双校验 · USB 启动盘安全拦截</text>
  </g>
</svg>`;
}

/** 7. 生成极简谐波分隔线（1120x24） */
function buildDivider(mode) {
  const t = getTheme(mode);
  const p = `smx-dv-${t.id}`;
  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 24" fill="none">
  <defs>
    <linearGradient id="${p}-grad" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="${t.accent}" stop-opacity="0"/>
      <stop offset="35%" stop-color="${t.accent}" stop-opacity="0.35"/>
      <stop offset="50%" stop-color="${t.indigo}" stop-opacity="0.55"/>
      <stop offset="65%" stop-color="${t.accent}" stop-opacity="0.35"/>
      <stop offset="100%" stop-color="${t.accent}" stop-opacity="0"/>
    </linearGradient>
  </defs>
  <line x1="24" y1="12" x2="1096" y2="12" stroke="url(#${p}-grad)" stroke-width="1.2"/>
  <circle cx="546" cy="12" r="2.2" fill="${t.sky}" fill-opacity="0.75"/>
  <circle cx="560" cy="12" r="3.2" fill="${t.accent}"/>
  <circle cx="574" cy="12" r="2.2" fill="${t.indigo}" fill-opacity="0.75"/>
</svg>`;
}

function writeUtf8(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content.trim() + "\n", "utf8");
}

function main() {
  const version = readWorkspaceVersion();
  const { SQUIRCLE_PATH, SVG_ASSETS } = loadBaseAssets();

  // 1. 导出规范化核心品牌矢量至 docs/brand/icons/（使用绝对画布 filter 区域避免单路径 bbox 水平/垂直边缘被裁切）
  const normalizeIconFilter = (svg) =>
    svg.replace(
      /<filter id="([^"]+)"[^>]*>/g,
      '<filter id="$1" filterUnits="userSpaceOnUse" x="0" y="0" width="512" height="512">',
    );

  const iconExports = {
    "submixr-icon-ocean.svg": normalizeIconFilter(SVG_ASSETS["submixr-icon-default"]),
    "submixr-icon-obsidian.svg": normalizeIconFilter(SVG_ASSETS["submixr-icon-dark"]),
    "submixr-icon-porcelain.svg": normalizeIconFilter(SVG_ASSETS["submixr-icon-light"]),
    "submixr-wordmark-light.svg": SVG_ASSETS["submixr-wordmark-light"],
    "submixr-wordmark-dark.svg": SVG_ASSETS["submixr-wordmark-dark"],
    "submixr-tray-idle.svg": SVG_ASSETS["submixr-tray-idle"],
    "submixr-tray-active.svg": SVG_ASSETS["submixr-tray-active"],
    "submixr-tray-muted.svg": SVG_ASSETS["submixr-tray-muted"],
    "submixr-tray-heal.svg": SVG_ASSETS["submixr-tray-heal"],
  };
  for (const [name, svg] of Object.entries(iconExports)) {
    writeUtf8(path.join(iconsDir, name), `<?xml version="1.0" encoding="UTF-8"?>\n${svg}`);
  }

  // 2. 导出双主题 README 高精矢量资产至 docs/brand/readme/
  for (const mode of ["light", "dark"]) {
    writeUtf8(path.join(readmeDir, `hero-banner-${mode}.svg`), buildHeroBanner(mode, version, SQUIRCLE_PATH, 440));
    writeUtf8(path.join(readmeDir, `harmonic-flow-${mode}.svg`), buildHarmonicFlow(mode, SQUIRCLE_PATH));
    writeUtf8(path.join(readmeDir, `feature-bento-${mode}.svg`), buildFeatureBento(mode));
    writeUtf8(path.join(readmeDir, `ui-showcase-${mode}.svg`), buildUiShowcase(mode, SQUIRCLE_PATH));
    writeUtf8(path.join(readmeDir, `architecture-${mode}.svg`), buildArchitecture(mode));
    writeUtf8(path.join(readmeDir, `divider-${mode}.svg`), buildDivider(mode));

    const t = getTheme(mode);
    writeUtf8(path.join(readmeDir, `badge-version-${mode}.svg`), buildBadge(mode, "ver", "版本", `v${version}`, "#007AFF", t.accentText));
    writeUtf8(path.join(readmeDir, `badge-platform-${mode}.svg`), buildBadge(mode, "os", "平台", "Windows 10/11 x64", "#5856D6", t.textPrimary));
    writeUtf8(path.join(readmeDir, `badge-stack-${mode}.svg`), buildBadge(mode, "stk", "技术栈", "Rust · Tauri v2 · Svelte 5", "#34C759", t.textPrimary));
    writeUtf8(path.join(readmeDir, `badge-license-${mode}.svg`), buildBadge(mode, "lic", "许可", "Apache-2.0 / GPL-3.0", "#FF9F0A", t.textPrimary));
    writeUtf8(path.join(readmeDir, `badge-setup-${mode}.svg`), buildBadge(mode, "pkg", "安装向导", "3.83 MB 现代封装", "#34C759", t.greenText));
  }

  // 3. 同步更新社交预览封面 (1200x630) 与标准概念原理图
  writeUtf8(socialBannerPath, buildHeroBanner("light", version, SQUIRCLE_PATH, 630));
  writeUtf8(heroDiagramPath, buildHarmonicFlow("light", SQUIRCLE_PATH));

  console.log(`[readme-assets] 已生成 icons/ (${Object.keys(iconExports).length} 项) 与 readme/ (22 项) 全部资产，版本号 v${version}`);
}

main();
