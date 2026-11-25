/**
 * Submixr v2.2 双语（CN / EN）+ 双主题（Light / Dark）纯矢量 SVG 品牌与 README 资产生成器。
 *
 * 特点：
 *   1. 遵循严格目录划分：
 *      - `docs/brand/icons/`：9 枚标准化官方主标与四态托盘矢量
 *      - `docs/brand/readme/zh/` & `docs/brand/readme/en/`：双语双主题 README 高精插画（各 10 枚）
 *      - `docs/brand/readme/divider-{light,dark}.svg`：共享极简声波分割线
 *   2. 字体体系：
 *      - 中文展示书法短句利用 `opentype.js` 从本地 `@fontsource/ma-shan-zheng` `.woff` 分片提取真实矢量 `<path>`，
 *        在 GitHub `<img>` 沙箱下 100% 呈现真实 Ma Shan Zheng 书法笔锋，且无需向 Git 提交大字体二进制
 *      - 英文与正文一律采用思源黑体字体栈（Noto Sans / Noto Sans SC）
 *   3. 1:1 真实软件体验还原（对照 TrayPopover.svelte + WorkspaceWindow.svelte + AppAudioPanel.svelte）
 *   4. 浓缩大字版架构图（精简副标题、显著放大字号至 14.5~19px）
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
const readmeRootDir = path.join(repoRoot, "docs", "brand", "readme");
const socialBannerPath = path.join(repoRoot, "docs", "brand", "submixr-github-banner.svg");
const heroDiagramPath = path.join(repoRoot, "docs", "brand", "submixr-hero-diagram.svg");

const SANS_ZH =
  "'Noto Sans SC', 'Noto Sans', 'Source Han Sans SC', 'PingFang SC', 'Microsoft YaHei', sans-serif";
const SANS_EN =
  "'Noto Sans', 'Source Han Sans', -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif";
const MONO_FONT = "'SF Mono', ui-monospace, Consolas, monospace";

function readWorkspaceVersion() {
  const raw = fs.readFileSync(cargoTomlPath, "utf8");
  const match = raw.match(/\[workspace\.package\][\s\S]*?^\s*version\s*=\s*"([^"]+)"/m);
  if (!match) {
    throw new Error("无法从根 Cargo.toml 解析 [workspace.package] version");
  }
  return match[1];
}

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

function getTheme(mode) {
  if (mode === "dark") {
    return {
      id: "d",
      bg0: "#0D1017",
      bg1: "#121620",
      bg2: "#161B28",
      surfaceCard: "#1B202C",
      surfaceSoft: "#222836",
      surfaceWin: "#111318",
      surfaceWinCard: "#1B1F28",
      surfaceWinInset: "#232833",
      border: "#2D3446",
      borderStrong: "#3D4760",
      borderAccent: "#2A68B8",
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
      trackBg: "#2B3244",
      mslVolBg: "rgba(0,122,255,0.34)",
      mslMicBg: "rgba(52,199,89,0.30)",
    };
  }
  return {
    id: "l",
    bg0: "#FBFBFD",
    bg1: "#F4F7FC",
    bg2: "#EAF1FB",
    surfaceCard: "#FFFFFF",
    surfaceSoft: "#F5F7FB",
    surfaceWin: "#F3F5F9",
    surfaceWinCard: "#FFFFFF",
    surfaceWinInset: "#EAEFF6",
    border: "#E2E8F0",
    borderStrong: "#CBD5E1",
    borderAccent: "#7BB8FF",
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
    trackBg: "#E6EBF3",
    mslVolBg: "rgba(0,102,214,0.26)",
    mslMicBg: "rgba(22,128,52,0.26)",
  };
}

function copy(lang, version) {
  if (lang === "en") {
    return {
      sans: SANS_EN,
      hero: {
        status: `v${version} · Windows 10/11 Open Source`,
        tagline: "One Audio Stream. Every Device in Sync.",
        sub: "Skip complex virtual mixers and routing cables. Just check your output devices.",
        pills: [
          { w: 178, label: "Multi-Device Split" },
          { w: 190, label: "Muted Session Hold" },
          { w: 158, label: "Rust Lock-Free" },
          { w: 180, label: "Hot-Plug Auto Heal" },
        ],
      },
      flow: {
        srcTitle: "Media Application",
        srcState: "Active · 2 Outputs in Sync",
        srcBadge: "Visible even when muted or idle",
        hubTitle: "Submixr Real-Time Engine",
        hubSub: "USB/IP · UAC 1.0 · Lock-Free Ring",
        out1Title: "Bluetooth Headphones",
        out1Meta: "Streaming · 85% · 0 ms delay",
        out2Title: "Studio Speakers (USB DAC)",
        out2Meta: "Streaming · 70% · +18 ms sync",
        out3Title: "OBS Virtual Track",
        out3Meta: "Click to join · Independent fader",
      },
      bento: [
        {
          tag: "01 · MULTI-OUTPUT MATRIX",
          title: "One App to Multiple Devices",
          line1: "Check any combination of speakers, headphones,",
          line2: "and virtual endpoints with per-branch delay sync.",
        },
        {
          tag: "02 · PERSISTENT SESSION",
          title: "Stay Visible When Muted",
          line1: "Muted or background apps stay ready to route;",
          line2: "built-in self-loop protection excludes Submixr.",
        },
        {
          tag: "03 · DSP &amp; AI DENOISE",
          title: "10-Band EQ &amp; AI Voice Denoise",
          line1: "31Hz–16kHz parametric EQ presets paired with",
          line2: "nnnoiseless neural suppression and VAD gate.",
        },
        {
          tag: "04 · AUTO-HEAL &amp; NATIVE UI",
          title: "Hot-Plug Auto Recovery",
          line1: "Seamless fallback when headphones disconnect;",
          line2: "Win11 rounded solid shell with zero artifacts.",
        },
      ],
      ui: {
        popStatus: "Desk Speaker A · 2 routed",
        popSplitChip: "2 Split",
        popOutTitle: "Audio Output",
        popDefaultBtn: "Default",
        popOutDev: "Desk Speaker A (USB DAC)",
        popMicTitle: "Microphone Input",
        popDenoise: "AI Denoise 85%",
        popMicDev: "Condenser Mic (USB Audio)",
        popSettings: "Settings",
        popApps: "Media Control",
        wsApps: "Media Control",
        wsSettings: "Settings",
        wsSearch: "Search apps or devices...",
        wsCount: "4 apps",
        wsProfiles: "Profiles",
        wsList: "List",
        wsGrid: "Grid",
        wsApp1Badge: "2 Sync · Desk Speaker A + Headphones B",
        wsApp2Chip: "2 Sessions",
        wsApp2Badge: "Bluetooth Headset C (Reconnecting)",
        wsApp3Chip: "Muted",
        wsApp3Badge: "Default · Desk Speaker A",
        wsApp4Chip: "Routed",
        wsApp4Badge: "Target · OBS Virtual Track",
        iconsTitle: "Three Official App Icons",
        iconsSub: "Switch live in Appearance settings",
        iconLabels: ["Ocean Blue", "Obsidian", "Porcelain"],
        trayTitle: "Four-State System Tray",
        traySub: "16px pixel-aligned engine status",
        trayLabels: ["Idle", "Active", "Muted", "Heal"],
      },
      arch: {
        topLic: "GPL-3.0-only",
        topTitle: "Tauri v2 Desktop Host &amp; Svelte 5 Dual-Theme UI",
        topSub: "Tray Popover · Media Workspace · Modern Setup Wizard",
        crates: [
          {
            path: "crates/submixr-audio",
            lic: "Apache-2.0",
            title: "WASAPI Capture &amp; Multi-Sink Fanout",
            sub: "Persistent Sessions · Hot-Plug Heal",
          },
          {
            path: "crates/submixr-dsp",
            lic: "Apache-2.0",
            title: "DSP Pipeline &amp; Voice Denoise",
            sub: "10-Band Parametric EQ · nnnoiseless",
          },
          {
            path: "crates/submixr-virt",
            lic: "Apache-2.0",
            title: "User-Mode Virtual Audio Server",
            sub: "USB/IP Stack · UAC 1.0 Endpoints",
          },
        ],
        botLic: "BSD-2-Clause",
        botTitle: "usbip-win2 Kernel UDE Driver + NSIS Setup",
        botSub: "Unmodified Microsoft Signature · SHA-256 Guard · Boot Check",
      },
    };
  }

  return {
    sans: SANS_ZH,
    hero: {
      status: `v${version} · Windows 10/11 开源免费`,
      tagline: "同一路声音，同时流向多台设备。",
      sub: "无需理解复杂总线与硬件调音台，勾选输出设备即刻同步分流。",
      pills: [
        { w: 162, label: "单源多路同步" },
        { w: 162, label: "静音常驻可控" },
        { w: 156, label: "Rust 无锁内核" },
        { w: 152, label: "热插拔自愈" },
      ],
    },
    flow: {
      srcTitle: "应用音频源",
      srcState: "正在运行 · 2 路同步输出",
      srcBadge: "静音 / 后台切换时仍持久常驻可控",
      hubTitle: "Submixr 实时引擎",
      hubSub: "USB/IP · UAC 1.0 · 无锁环形缓冲",
      out1Title: "蓝牙头戴耳机",
      out1Meta: "同步输出中 · 音量 85% · 延迟 0 ms",
      out2Title: "桌面监听音箱（USB DAC）",
      out2Meta: "同步输出中 · 音量 70% · +18 ms 对齐",
      out3Title: "OBS 直播虚拟分轨",
      out3Meta: "点击勾选即可加入输出 · 独立推子控制",
    },
    bento: [
      {
        tag: "01 · 多设备矩阵输出",
        title: "单音源多设备并行分流",
        line1: "按应用勾选任意物理或虚拟输出组合，",
        line2: "每路支持独立推子增益与毫秒级延迟对齐。",
      },
      {
        tag: "02 · 会话持久检测",
        title: "静音及后台应用持久可控",
        line1: "应用静音或暂停后会话依旧驻留可调；",
        line2: "自动屏蔽 Submixr 自身进程，严防自激回环。",
      },
      {
        tag: "03 · 参量均衡与降噪",
        title: "10 段参量 EQ 与实时 AI 降噪",
        line1: "内置 31Hz–16kHz 10 段参量均衡器与配方，",
        line2: "结合 nnnoiseless 神经网络与 VAD 门控压制底噪。",
      },
      {
        tag: "04 · 热插拔与原生质感",
        title: "断连自动流转与无感自愈",
        line1: "耳机或 USB DAC 断连即切回在线通道，重连",
        line2: "无感恢复；纯实底硬件圆角窗口告别渲染伪影。",
      },
    ],
    ui: {
      popStatus: "默认 桌面有源音箱 A · 2 项独立多路输出",
      popSplitChip: "2 路分流",
      popOutTitle: "音频输出",
      popDefaultBtn: "当前默认",
      popOutDev: "桌面有源音箱 A (USB DAC)",
      popMicTitle: "麦克风输入",
      popDenoise: "AI 降噪 85%",
      popMicDev: "电容麦 (USB Audio)",
      popSettings: "设置",
      popApps: "多媒体控制",
      wsApps: "多媒体控制",
      wsSettings: "设置",
      wsSearch: "搜索应用或设备...",
      wsCount: "共 4 个应用",
      wsProfiles: "设备配方",
      wsList: "列表",
      wsGrid: "网格",
      wsApp1Badge: "2 台同播 · 桌面音箱 A + 头戴耳机 B",
      wsApp2Chip: "2 会话",
      wsApp2Badge: "无线蓝牙耳机 C（部分已断开）",
      wsApp3Chip: "已静音",
      wsApp3Badge: "系统默认 · 桌面有源音箱 A",
      wsApp4Chip: "已选设备",
      wsApp4Badge: "定向 · OBS 观众分轨通道",
      iconsTitle: "三款官方应用图标",
      iconsSub: "外观设置实时切换，适配深浅桌面",
      iconLabels: ["海洋蓝", "黑曜石", "陶瓷白"],
      trayTitle: "四态系统托盘图标",
      traySub: "16px 整数像素对齐，实时反馈状态",
      trayLabels: ["待机", "同播", "静音", "自愈"],
    },
    arch: {
      topLic: "GPL-3.0-only",
      topTitle: "Tauri v2 桌面宿主与 Svelte 5 双色界面",
      topSub: "托盘控音浮窗 · 多媒体工作区 · 现代安装向导",
      crates: [
        {
          path: "crates/submixr-audio",
          lic: "Apache-2.0",
          title: "WASAPI 采集与多路扇出",
          sub: "静音会话感知 · 热插拔自愈",
        },
        {
          path: "crates/submixr-dsp",
          lic: "Apache-2.0",
          title: "信号处理与语音降噪",
          sub: "10 段均衡器 · nnnoiseless",
        },
        {
          path: "crates/submixr-virt",
          lic: "Apache-2.0",
          title: "用户态虚拟声卡服务端",
          sub: "USB/IP 协议 · UAC 1.0 端点",
        },
      ],
      botLic: "BSD-2-Clause",
      botTitle: "usbip-win2 内核 UDE 驱动 + NSIS 现代向导",
      botSub: "零修改保留微软签名 · SHA-256 防篡改校验",
    },
  };
}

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

/** 1. 英雄横幅（SVG 使用清晰系统无衬线字体，确保中文零失真渲染） */
function buildHeroBanner(lang, mode, version, squirclePath, height = 440) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-hb-${lang}-${t.id}-${height}`;
  const isTall = height === 630;
  const contentY = isTall ? 148 : 66;
  const iconX = 94;
  const iconY = isTall ? 176 : 92;
  const waveYShift = isTall ? 75 : 0;

  const taglineElement =
    lang === "zh"
      ? `<text x="2" y="164" fill="${t.textPrimary}" font-family="${c.sans}" font-size="27" font-weight="700" letter-spacing="0.3">${c.hero.tagline}</text>`
      : `<text x="2" y="164" fill="${t.textPrimary}" font-family="${c.sans}" font-size="29" font-weight="700" letter-spacing="-0.6">${c.hero.tagline}</text>`;

  // 四枚特性胶囊布局计算
  let pillX = 0;
  const pillNodes = [];
  const pillIcons = [
    (bx) => `<path d="M ${bx + 16},20 C ${bx + 21},20 ${bx + 22},14 ${bx + 28},14 M ${bx + 16},20 C ${bx + 21},20 ${bx + 22},26 ${bx + 28},26" stroke="${t.accent}" stroke-width="2.2" stroke-linecap="round"/><circle cx="${bx + 29}" cy="14" r="2.2" fill="${t.accent}"/><circle cx="${bx + 29}" cy="26" r="2.2" fill="#34C759"/>`,
    (bx) => `<circle cx="${bx + 22}" cy="20" r="7" stroke="${t.indigo}" stroke-width="2"/><circle cx="${bx + 22}" cy="20" r="2.5" fill="#34C759"/>`,
    (bx) => `<path d="M ${bx + 24},11 L ${bx + 17},21 H ${bx + 23} L ${bx + 21},29 L ${bx + 30},18.5 H ${bx + 24} Z" fill="${t.accent}"/>`,
    (bx) => `<path d="M ${bx + 25},15 A 6.5,6.5 0 1 0 ${bx + 26.5},24.5" stroke="#34C759" stroke-width="2.2" stroke-linecap="round"/><polyline points="${bx + 21} 12 ${bx + 26} 15 ${bx + 21.5} 18" stroke="#34C759" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>`,
  ];

  c.hero.pills.forEach((pill, i) => {
    const bx = pillX;
    pillNodes.push(`
      <rect x="${bx}" y="0" width="${pill.w}" height="40" rx="12" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.1"/>
      ${pillIcons[i](bx)}
      <text x="${bx + 41}" y="25" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13.5" font-weight="600">${pill.label}</text>
    `);
    pillX += pill.w + 11;
  });

  const statusWidth = lang === "en" ? 310 : 288;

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

    <path d="M -40,${290 + waveYShift} C 310,${290 + waveYShift} 460,${110 + waveYShift} 1240,${110 + waveYShift}" stroke="#40B0FF" stroke-opacity="${mode === "dark" ? "0.09" : "0.07"}" stroke-width="44" stroke-linecap="round"/>
    <path d="M -40,${290 + waveYShift} C 340,${290 + waveYShift} 500,${245 + waveYShift} 1240,${245 + waveYShift}" stroke="#007AFF" stroke-opacity="${mode === "dark" ? "0.07" : "0.055"}" stroke-width="34" stroke-linecap="round"/>
    <path d="M -40,${290 + waveYShift} C 310,${290 + waveYShift} 460,${375 + waveYShift} 1240,${375 + waveYShift}" stroke="#3E44E0" stroke-opacity="${mode === "dark" ? "0.08" : "0.055"}" stroke-width="40" stroke-linecap="round"/>

    ${renderSquircleMark(squirclePath, p, iconX, iconY, 0.50, `filter="url(#${p}-sh)"`)}

    <g transform="translate(404, ${contentY})">
      <rect x="0" y="0" width="${statusWidth}" height="36" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
      <circle cx="20" cy="18" r="5" fill="#34C759"/>
      <text x="35" y="23" fill="${t.textPrimary}" font-family="${c.sans}" font-size="14" font-weight="600">${c.hero.status}</text>

      <text x="0" y="114" fill="${t.textPrimary}" font-family="${SANS_EN}" font-size="78" font-weight="750" letter-spacing="-2.4">Submixr</text>

      ${taglineElement}

      <text x="2" y="204" fill="${t.textTertiary}" font-family="${c.sans}" font-size="16" font-weight="500">${c.hero.sub}</text>

      <g transform="translate(0, 232)">
        ${pillNodes.join("\n")}
      </g>
    </g>
  </g>
  <rect x="0.5" y="0.5" width="1199" height="${height - 1}" rx="28" stroke="${t.border}" stroke-width="1"/>
</svg>`;
}

/** 2. 谐波分流核心原理图 */
function buildHarmonicFlow(lang, mode, version, squirclePath) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-hf-${lang}-${t.id}`;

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

  <path d="M 332,186 L 474,186" stroke="${t.accent}" stroke-width="4.5" stroke-linecap="round"/>
  <path d="M 548,186 C 626,186 618,82 702,82" stroke="url(#${p}-f1)" stroke-width="4.5" stroke-linecap="round"/>
  <path d="M 548,186 C 618,186 632,196 702,196" stroke="url(#${p}-f2)" stroke-width="4.5" stroke-linecap="round"/>
  <path d="M 548,186 C 626,186 618,310 702,310" stroke="url(#${p}-f3)" stroke-width="3.2" stroke-linecap="round" stroke-dasharray="7 7"/>

  <circle cx="404" cy="186" r="4.5" fill="#40B0FF"/>
  <circle cx="628" cy="128" r="4.5" fill="#40B0FF"/>
  <circle cx="628" cy="191" r="4.5" fill="#6E6CF5"/>

  <g filter="url(#${p}-cardsh)">
    <rect x="42" y="102" width="290" height="176" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="64" y="126" width="54" height="54" rx="14" fill="url(#${p}-music)"/>
    <path d="M 85,163 V 144 L 101,141 V 159" stroke="#FFFFFF" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>
    <circle cx="82" cy="163" r="3.6" fill="#FFFFFF"/>
    <circle cx="98" cy="159" r="3.6" fill="#FFFFFF"/>

    <text x="132" y="148" fill="${t.textPrimary}" font-family="${c.sans}" font-size="17.5" font-weight="700">${c.flow.srcTitle}</text>
    <text x="132" y="170" fill="${t.greenText}" font-family="${c.sans}" font-size="12.5" font-weight="600">${c.flow.srcState}</text>

    <rect x="64" y="200" width="246" height="10" rx="5" fill="${t.trackBg}"/>
    <rect x="64" y="200" width="184" height="10" rx="5" fill="${t.accent}"/>
    <circle cx="248" cy="205" r="7.5" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2.5"/>

    <rect x="64" y="226" width="246" height="32" rx="10" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <circle cx="80" cy="242" r="4" fill="#34C759"/>
    <text x="92" y="246.5" fill="${t.textSecondary}" font-family="${c.sans}" font-size="12" font-weight="550">${c.flow.srcBadge}</text>
  </g>

  <circle cx="511" cy="186" r="56" fill="${t.accentSoft}"/>
  ${renderSquircleMark(squirclePath, p, 469, 144, 0.164, `filter="url(#${p}-hubsh)"`)}
  <text x="511" y="264" text-anchor="middle" fill="${t.textPrimary}" font-family="${c.sans}" font-size="15" font-weight="700">${c.flow.hubTitle}</text>
  <rect x="401" y="276" width="220" height="28" rx="14" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1"/>
  <text x="511" y="294.5" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12" font-weight="550">${c.flow.hubSub}</text>

  <g filter="url(#${p}-cardsh)">
    <rect x="702" y="38" width="374" height="88" rx="20" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.5"/>
    <rect x="722" y="56" width="52" height="52" rx="14" fill="${t.accentSoft}"/>
    <g transform="translate(736, 70)">
      <rect x="3" y="13" width="4.2" height="7" rx="2.1" fill="${t.accent}" fill-opacity="0.24" stroke="${t.accentText}" stroke-width="1.8"/>
      <rect x="16.8" y="13" width="4.2" height="7" rx="2.1" fill="${t.accent}" fill-opacity="0.24" stroke="${t.accentText}" stroke-width="1.8"/>
      <path d="M 4.5,13.5 V 12 A 7.5,7.5 0 0 1 19.5,12 V 13.5" stroke="${t.accentText}" stroke-width="1.8" stroke-linecap="round"/>
    </g>
    <text x="790" y="76" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="650">${c.flow.out1Title}</text>
    <text x="790" y="99" fill="${t.greenText}" font-family="${c.sans}" font-size="12.5" font-weight="550">${c.flow.out1Meta}</text>
    <circle cx="1040" cy="82" r="14" fill="${t.accentSolid}"/>
    <path d="M 1034,82.2 L 1038.2,86.4 L 1046.5,77.6" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
  </g>

  <g filter="url(#${p}-cardsh)">
    <rect x="702" y="152" width="374" height="88" rx="20" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.5"/>
    <rect x="722" y="170" width="52" height="52" rx="14" fill="${t.indigoSoft}"/>
    <g transform="translate(736, 184)">
      <rect x="5" y="2.8" width="14" height="18.4" rx="3.2" fill="${t.indigo}" fill-opacity="0.22" stroke="${t.indigo}" stroke-width="1.8"/>
      <circle cx="12" cy="7.5" r="1.2" fill="${t.indigo}"/>
      <circle cx="12" cy="14.5" r="3.2" stroke="${t.indigo}" stroke-width="1.8"/>
    </g>
    <text x="790" y="190" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="650">${c.flow.out2Title}</text>
    <text x="790" y="213" fill="${t.greenText}" font-family="${c.sans}" font-size="12.5" font-weight="550">${c.flow.out2Meta}</text>
    <circle cx="1040" cy="196" r="14" fill="${t.accentSolid}"/>
    <path d="M 1034,196.2 L 1038.2,200.4 L 1046.5,191.6" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
  </g>

  <g opacity="0.82" filter="url(#${p}-cardsh)">
    <rect x="702" y="266" width="374" height="88" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="722" y="284" width="52" height="52" rx="14" fill="${t.surfaceSoft}"/>
    <g transform="translate(736, 298)">
      <rect x="3.5" y="4.5" width="17" height="15" rx="3.5" stroke="${t.textTertiary}" stroke-width="1.8"/>
      <circle cx="12" cy="12" r="2.1" fill="${t.textTertiary}"/>
      <path d="M 8.2,9.2 A 4.8,4.8 0 0 0 8.2,14.8 M 15.8,9.2 A 4.8,4.8 0 0 1 15.8,14.8" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round"/>
    </g>
    <text x="790" y="304" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="650">${c.flow.out3Title}</text>
    <text x="790" y="327" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12.5" font-weight="500">${c.flow.out3Meta}</text>
    <circle cx="1040" cy="310" r="13.5" fill="${t.surfaceSoft}" stroke="${t.borderStrong}" stroke-width="2"/>
  </g>
</svg>`;
}

/** 3. 核心能力 2x2 Bento 网格图 */
function buildFeatureBento(lang, mode, version) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-fb-${lang}-${t.id}`;
  const cards = c.bento;
  const tagColors = [t.accentText, t.greenText, t.indigo, t.amberText];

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

  <g transform="translate(28, 28)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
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

    <text x="184" y="54" fill="${tagColors[0]}" font-family="${c.sans}" font-size="12" font-weight="700" letter-spacing="0.6">${cards[0].tag}</text>
    <text x="184" y="85" fill="${t.textPrimary}" font-family="${c.sans}" font-size="21" font-weight="700">${cards[0].title}</text>
    <text x="184" y="117" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[0].line1}</text>
    <text x="184" y="141" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[0].line2}</text>
  </g>

  <g transform="translate(572, 28)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <rect x="40" y="44" width="104" height="44" rx="12" fill="${t.surfaceCard}" stroke="${t.borderAccent}"/>
    <circle cx="62" cy="66" r="12" fill="${t.redSoft}"/>
    <path d="M 56,66 L 61,62 V 70 Z M 65,62 L 69,70 M 69,62 L 65,70" stroke="${t.red}" stroke-width="1.8" stroke-linecap="round"/>
    <rect x="82" y="58" width="48" height="6" rx="3" fill="${t.textPrimary}" fill-opacity="0.75"/>
    <rect x="82" y="70" width="34" height="5" rx="2.5" fill="${t.green}"/>

    <rect x="40" y="102" width="104" height="38" rx="10" fill="${t.surfaceCard}" stroke="${t.border}"/>
    <path d="M 58,112 L 67,115 V 122 C 67,127 63,130 58,132 C 53,130 49,127 49,122 V 115 Z" fill="${t.accentSoft}" stroke="${t.accentText}" stroke-width="1.6"/>
    <rect x="76" y="118" width="54" height="6" rx="3" fill="${t.textMuted}"/>

    <text x="184" y="54" fill="${tagColors[1]}" font-family="${c.sans}" font-size="12" font-weight="700" letter-spacing="0.6">${cards[1].tag}</text>
    <text x="184" y="85" fill="${t.textPrimary}" font-family="${c.sans}" font-size="21" font-weight="700">${cards[1].title}</text>
    <text x="184" y="117" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[1].line1}</text>
    <text x="184" y="141" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[1].line2}</text>
  </g>

  <g transform="translate(28, 228)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <line x1="38" y1="104" x2="146" y2="104" stroke="${t.borderStrong}" stroke-width="1" stroke-dasharray="3 3"/>
    <rect x="44" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="64" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="84" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="104" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <rect x="124" y="64" width="6" height="68" rx="3" fill="${t.trackBg}"/>
    <path d="M 47,114 C 57,114 58,82 67,82 C 77,82 77,94 87,94 C 97,94 98,74 107,74 C 117,74 117,108 127,108" stroke="${t.accent}" stroke-width="3" stroke-linecap="round"/>
    <circle cx="67" cy="82" r="4.5" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>
    <circle cx="107" cy="74" r="4.5" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>

    <text x="184" y="54" fill="${tagColors[2]}" font-family="${c.sans}" font-size="12" font-weight="700" letter-spacing="0.6">${cards[2].tag}</text>
    <text x="184" y="85" fill="${t.textPrimary}" font-family="${c.sans}" font-size="21" font-weight="700">${cards[2].title}</text>
    <text x="184" y="117" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[2].line1}</text>
    <text x="184" y="141" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[2].line2}</text>
  </g>

  <g transform="translate(572, 228)" filter="url(#${p}-sh)">
    <rect width="520" height="184" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="24" y="26" width="136" height="132" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
    <path d="M 114,76 A 26,26 0 0 0 70,74 L 64,80" stroke="${t.amber}" stroke-width="3.2" stroke-linecap="round"/>
    <path d="M 64,68 V 80 H 76" stroke="${t.amber}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>
    <path d="M 70,108 A 26,26 0 0 0 114,110 L 120,104" stroke="${t.green}" stroke-width="3.2" stroke-linecap="round"/>
    <path d="M 120,116 V 104 H 108" stroke="${t.green}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>
    <circle cx="92" cy="92" r="10" fill="${t.accentSoft}"/>
    <circle cx="92" cy="92" r="4.5" fill="${t.green}"/>

    <text x="184" y="54" fill="${tagColors[3]}" font-family="${c.sans}" font-size="12" font-weight="700" letter-spacing="0.6">${cards[3].tag}</text>
    <text x="184" y="85" fill="${t.textPrimary}" font-family="${c.sans}" font-size="21" font-weight="700">${cards[3].title}</text>
    <text x="184" y="117" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[3].line1}</text>
    <text x="184" y="141" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cards[3].line2}</text>
  </g>
</svg>`;
}

/** 4. 1:1 软件同款双窗界面与品牌图标陈列图（严格对照 TrayPopover.svelte 与 AppAudioPanel.svelte） */
function buildUiShowcase(lang, mode, version, squirclePath) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-ui-${lang}-${t.id}`;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 510" fill="none">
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

  <rect x="0.5" y="0.5" width="1119" height="509" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 左窗：1:1 还原 TrayPopover.svelte (状态胶囊条 + 音频输出卡 + 麦克风降噪卡 + 底栏双按钮) -->
  <g transform="translate(32, 26)" filter="url(#${p}-winsh)">
    <rect width="346" height="334" rx="14" fill="${t.surfaceWin}" stroke="${t.borderStrong}" stroke-width="1.2"/>

    <!-- 顶部状态胶囊栏 -->
    <rect x="14" y="13" width="318" height="30" rx="15" fill="${t.greenSoft}"/>
    <g transform="translate(24, 21)">
      <path d="M 2,7 C 5.5,7 6,11 11,11" stroke="${t.accent}" stroke-opacity="0.6" stroke-width="1.8" stroke-linecap="round"/>
      <path d="M 2,7 C 5.5,7 6,3 11,3" stroke="${t.accent}" stroke-width="1.8" stroke-linecap="round"/>
      <circle cx="11" cy="7" r="1.4" fill="${t.green}"/>
    </g>
    <text x="41" y="32" fill="${t.greenText}" font-family="${c.sans}" font-size="11.5" font-weight="600">${c.ui.popStatus}</text>
    <rect x="270" y="17" width="54" height="22" rx="11" fill="${t.accentSoft}"/>
    <text x="297" y="32" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="700">${c.ui.popSplitChip}</text>

    <!-- 卡片 1：音频输出 -->
    <rect x="14" y="53" width="318" height="108" rx="12" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
    <path d="M 26,69 L 30,69 L 34,65 V 79 L 30,75 H 26 Z" stroke="${t.accentText}" stroke-width="1.6" stroke-linejoin="round"/>
    <path d="M 36.5,69 A 4,4 0 0 1 36.5,75" stroke="${t.accentText}" stroke-width="1.6" stroke-linecap="round"/>
    <text x="46" y="76" fill="${t.textPrimary}" font-family="${c.sans}" font-size="12.5" font-weight="650">${c.ui.popOutTitle}</text>
    <rect x="246" y="59" width="74" height="24" rx="12" fill="${t.accentSoft}"/>
    <text x="283" y="75" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="11" font-weight="650">${c.ui.popDefaultBtn}</text>

    <!-- 下拉框 SelectMenu -->
    <rect x="26" y="90" width="294" height="30" rx="8" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <rect x="35" y="99" width="10" height="12" rx="2" stroke="${t.textSecondary}" stroke-width="1.4"/>
    <circle cx="40" cy="106.5" r="2" fill="${t.textSecondary}"/>
    <text x="52" y="109.5" fill="${t.textPrimary}" font-family="${c.sans}" font-size="12" font-weight="500">${c.ui.popOutDev}</text>
    <polyline points="301 103 305 107 309 103" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>

    <!-- 响度融合音量条 -->
    <rect x="26" y="128" width="24" height="22" rx="7" fill="${t.surfaceWinInset}"/>
    <path d="M 33,137 H 36 L 40,134 V 144 L 36,141 H 33 Z" stroke="${t.textSecondary}" stroke-width="1.5"/>
    <rect x="58" y="136" width="218" height="6" rx="3" fill="${t.trackBg}"/>
    <rect x="58" y="136" width="166" height="6" rx="3" fill="${t.mslVolBg}"/>
    <circle cx="224" cy="139" r="6" fill="#FFFFFF" stroke="${t.borderStrong}" stroke-width="1"/>
    <text x="318" y="143" text-anchor="end" fill="${t.textPrimary}" font-family="${MONO_FONT}" font-size="12" font-weight="600">78%</text>

    <!-- 卡片 2：麦克风输入 -->
    <rect x="14" y="170" width="318" height="108" rx="12" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
    <rect x="29" y="182" width="6" height="10" rx="3" stroke="${t.accentText}" stroke-width="1.5"/>
    <path d="M 27,189 A 5,5 0 0 0 37,189 M 32,194 V 197" stroke="${t.accentText}" stroke-width="1.5" stroke-linecap="round"/>
    <text x="46" y="193" fill="${t.textPrimary}" font-family="${c.sans}" font-size="12.5" font-weight="650">${c.ui.popMicTitle}</text>
    <text x="278" y="192" text-anchor="end" fill="${t.greenText}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.popDenoise}</text>
    <rect x="284" y="179" width="36" height="19" rx="9.5" fill="${t.accentSolid}"/>
    <circle cx="310" cy="188.5" r="7" fill="#FFFFFF"/>

    <rect x="26" y="207" width="294" height="30" rx="8" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <rect x="35" y="216" width="12" height="10" rx="3" stroke="${t.textSecondary}" stroke-width="1.4"/>
    <text x="53" y="226.5" fill="${t.textPrimary}" font-family="${c.sans}" font-size="12" font-weight="500">${c.ui.popMicDev}</text>
    <polyline points="301 220 305 224 309 220" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>

    <rect x="26" y="245" width="24" height="22" rx="7" fill="${t.surfaceWinInset}"/>
    <rect x="35.5" y="249.5" width="5" height="7.5" rx="2.5" stroke="${t.textSecondary}" stroke-width="1.35"/>
    <path d="M 33.8,255 A 4.2,4.2 0 0 0 42.2,255 M 38,259.2 V 262" stroke="${t.textSecondary}" stroke-width="1.35" stroke-linecap="round"/>
    <rect x="58" y="253" width="218" height="6" rx="3" fill="${t.trackBg}"/>
    <rect x="58" y="253" width="192" height="6" rx="3" fill="${t.mslMicBg}"/>
    <circle cx="250" cy="256" r="6" fill="#FFFFFF" stroke="${t.borderStrong}" stroke-width="1"/>
    <text x="318" y="260" text-anchor="end" fill="${t.textPrimary}" font-family="${MONO_FONT}" font-size="12" font-weight="600">90%</text>

    <!-- 底栏双按钮 -->
    <rect x="14" y="287" width="122" height="34" rx="10" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <text x="75" y="309" text-anchor="middle" fill="${t.textPrimary}" font-family="${c.sans}" font-size="12.5" font-weight="600">${c.ui.popSettings}</text>

    <rect x="146" y="287" width="186" height="34" rx="10" fill="${t.accentSolid}"/>
    <text x="220" y="309" text-anchor="middle" fill="#FFFFFF" font-family="${c.sans}" font-size="12.5" font-weight="650">${c.ui.popApps}</text>
    <rect x="278" y="295" width="32" height="18" rx="9" fill="rgba(0,0,0,0.24)"/>
    <text x="294" y="308" text-anchor="middle" fill="#FFFFFF" font-family="${MONO_FONT}" font-size="10.5" font-weight="700">2/4</text>
  </g>

  <!-- 右窗：1:1 还原 WorkspaceWindow.svelte + AppAudioPanel.svelte (仅 2 段顶栏 + 全宽胶囊行) -->
  <g transform="translate(402, 26)" filter="url(#${p}-winsh)">
    <rect width="686" height="334" rx="14" fill="${t.surfaceWin}" stroke="${t.borderStrong}" stroke-width="1.2"/>

    <!-- 三栏对称顶栏 -->
    <line x1="0" y1="48" x2="686" y2="48" stroke="${t.border}"/>
    <g transform="translate(16, 13)">
      ${renderSquircleMark(squirclePath, p, 0, 1, 0.04)}
      <text x="28" y="16" fill="${t.textPrimary}" font-family="${SANS_EN}" font-size="14" font-weight="700">Submixr</text>
    </g>

    <!-- 居中双 Tab 分段胶囊：多媒体控制 | 设置 -->
    <rect x="224" y="9" width="238" height="30" rx="10" fill="${t.surfaceWinInset}"/>
    <rect x="227" y="12" width="124" height="24" rx="8" fill="${t.accentSolid}"/>
    <text x="289" y="28" text-anchor="middle" fill="#FFFFFF" font-family="${c.sans}" font-size="12" font-weight="650">${c.ui.wsApps}</text>
    <text x="406" y="28" text-anchor="middle" fill="${t.textSecondary}" font-family="${c.sans}" font-size="12" font-weight="600">${c.ui.wsSettings}</text>

    <!-- 右上角主题切换 / 最小化 / 关闭 -->
    <circle cx="614" cy="24" r="5" stroke="${t.textTertiary}" stroke-width="1.4"/>
    <line x1="635" y1="24" x2="645" y2="24" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round"/>
    <path d="M 660,19 L 669,28 M 669,19 L 660,28" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round"/>

    <!-- 控制行：搜索框 + 共4个应用 + 设备配方 + 列表/网格 + 刷新 -->
    <rect x="16" y="59" width="228" height="30" rx="9" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <circle cx="31" cy="73" r="4.5" stroke="${t.textTertiary}" stroke-width="1.4"/>
    <line x1="34.5" y1="76.5" x2="38" y2="80" stroke="${t.textTertiary}" stroke-width="1.4" stroke-linecap="round"/>
    <text x="44" y="78" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsSearch}</text>

    <text x="404" y="78" text-anchor="end" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsCount}</text>
    <rect x="414" y="59" width="84" height="30" rx="9" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <text x="456" y="78" text-anchor="middle" fill="${t.textPrimary}" font-family="${c.sans}" font-size="11.5" font-weight="600">${c.ui.wsProfiles}</text>

    <rect x="506" y="59" width="124" height="30" rx="9" fill="${t.surfaceWinInset}"/>
    <rect x="509" y="62" width="59" height="24" rx="7" fill="${t.accentSolid}"/>
    <text x="538.5" y="78" text-anchor="middle" fill="#FFFFFF" font-family="${c.sans}" font-size="11.5" font-weight="650">${c.ui.wsList}</text>
    <text x="598" y="78" text-anchor="middle" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5" font-weight="600">${c.ui.wsGrid}</text>

    <rect x="638" y="59" width="32" height="30" rx="9" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <path d="M 659,72 A 5,5 0 1 0 658,77" stroke="${t.textSecondary}" stroke-width="1.5" stroke-linecap="round"/>

    <!-- 4 行全宽 app-pill 胶囊（还原真实列表视图） -->
    <!-- 行 1：Spotify -->
    <g transform="translate(16, 100)">
      <rect width="654" height="50" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="26" cy="25" r="14" fill="#1DB954"/>
      <path d="M 19,22 Q 26,19 33,23 M 20,26 Q 26,24 31,27 M 21,30 Q 26,28 30,30" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round"/>
      <circle cx="37" cy="36" r="4" fill="#34C759" stroke="${t.surfaceWinCard}" stroke-width="1.5"/>
      <text x="50" y="21" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">Spotify</text>
      <rect x="50" y="27" width="232" height="17" rx="8.5" fill="${t.accentSoft}"/>
      <text x="60" y="39" fill="${t.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.wsApp1Badge}</text>
      <rect x="444" y="13" width="24" height="24" rx="8" fill="${t.surfaceWinInset}"/>
      <path d="M 451,22 H 454 L 458,19 V 29 L 454,26 H 451 Z" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <path d="M 460.5,22 A 3.2,3.2 0 0 1 460.5,26" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linecap="round"/>
      <rect x="476" y="22" width="112" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="476" y="22" width="84" height="6" rx="3" fill="${t.mslVolBg}"/>
      <circle cx="560" cy="25" r="5.5" fill="#FFFFFF" stroke="${t.borderStrong}"/>
      <text x="622" y="29" text-anchor="end" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">78%</text>
      <polyline points="635 21 639 25 635 29" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 行 2：Discord（部分断开预警胶囊） -->
    <g transform="translate(16, 158)">
      <rect width="654" height="50" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="26" cy="25" r="14" fill="#5865F2"/>
      <circle cx="22" cy="25" r="2.2" fill="#FFFFFF"/>
      <circle cx="30" cy="25" r="2.2" fill="#FFFFFF"/>
      <circle cx="37" cy="36" r="4" fill="#34C759" stroke="${t.surfaceWinCard}" stroke-width="1.5"/>
      <text x="50" y="21" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">Discord</text>
      <rect x="108" y="9" width="66" height="16" rx="8" fill="${t.surfaceWinInset}"/>
      <text x="141" y="20.5" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10" font-weight="600">${c.ui.wsApp2Chip}</text>
      <rect x="50" y="27" width="218" height="17" rx="8.5" fill="${t.amberSoft}"/>
      <text x="60" y="39" fill="${t.amberText}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.wsApp2Badge}</text>
      <rect x="444" y="13" width="24" height="24" rx="8" fill="${t.surfaceWinInset}"/>
      <path d="M 451,22 H 454 L 458,19 V 29 L 454,26 H 451 Z" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <path d="M 460.5,22 A 3.2,3.2 0 0 1 460.5,26" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linecap="round"/>
      <rect x="476" y="22" width="112" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="476" y="22" width="98" height="6" rx="3" fill="${t.mslVolBg}"/>
      <circle cx="574" cy="25" r="5.5" fill="#FFFFFF" stroke="${t.borderStrong}"/>
      <text x="622" y="29" text-anchor="end" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">92%</text>
      <polyline points="635 21 639 25 635 29" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 行 3：Edge（已静音仍常驻可控） -->
    <g transform="translate(16, 216)">
      <rect width="654" height="50" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="26" cy="25" r="14" fill="#0078D4"/>
      <circle cx="26" cy="25" r="6" stroke="#FFFFFF" stroke-width="1.8"/>
      <text x="50" y="21" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">Microsoft Edge</text>
      <rect x="158" y="9" width="52" height="16" rx="8" fill="${t.redSoft}"/>
      <text x="184" y="20.5" text-anchor="middle" fill="${t.red}" font-family="${c.sans}" font-size="10" font-weight="650">${c.ui.wsApp3Chip}</text>
      <rect x="50" y="27" width="194" height="17" rx="8.5" fill="${t.surfaceWinInset}"/>
      <text x="60" y="39" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.wsApp3Badge}</text>
      <rect x="444" y="13" width="24" height="24" rx="8" fill="${t.redSoft}"/>
      <path d="M 451,22 H 454 L 458,19 V 29 L 454,26 H 451 Z" stroke="${t.red}" stroke-width="1.4" stroke-linejoin="round"/>
      <path d="M 460.5,22 L 464,26 M 464,22 L 460.5,26" stroke="${t.red}" stroke-width="1.4" stroke-linecap="round"/>
      <rect x="476" y="22" width="112" height="6" rx="3" fill="${t.trackBg}"/>
      <circle cx="546" cy="25" r="5.5" fill="#FFFFFF" stroke="${t.borderStrong}"/>
      <text x="622" y="29" text-anchor="end" fill="${t.textTertiary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">65%</text>
      <polyline points="635 21 639 25 635 29" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 行 4：OBS Studio（未发声后台已选设备） -->
    <g transform="translate(16, 274)">
      <rect width="654" height="50" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="26" cy="25" r="14" fill="#5856D6"/>
      <circle cx="26" cy="25" r="5" stroke="#FFFFFF" stroke-width="1.8"/>
      <text x="50" y="21" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">OBS Studio</text>
      <rect x="132" y="9" width="60" height="16" rx="8" fill="${t.accentSoft}"/>
      <text x="162" y="20.5" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="10" font-weight="650">${c.ui.wsApp4Chip}</text>
      <rect x="50" y="27" width="194" height="17" rx="8.5" fill="${t.accentSoft}"/>
      <text x="60" y="39" fill="${t.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.wsApp4Badge}</text>
      <rect x="444" y="13" width="24" height="24" rx="8" fill="${t.surfaceWinInset}"/>
      <path d="M 451,22 H 454 L 458,19 V 29 L 454,26 H 451 Z" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <path d="M 460.5,22 A 3.2,3.2 0 0 1 460.5,26" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linecap="round"/>
      <rect x="476" y="22" width="112" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="476" y="22" width="90" height="6" rx="3" fill="${t.mslVolBg}"/>
      <circle cx="566" cy="25" r="5.5" fill="#FFFFFF" stroke="${t.borderStrong}"/>
      <text x="622" y="29" text-anchor="end" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">84%</text>
      <polyline points="635 21 639 25 635 29" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </g>
  </g>

  <!-- 底部资产条：三款官方图标 + 四态系统托盘 -->
  <rect x="32" y="382" width="516" height="104" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
  <text x="54" y="422" fill="${t.textPrimary}" font-family="${c.sans}" font-size="15" font-weight="700">${c.ui.iconsTitle}</text>
  <text x="54" y="446" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12.5">${c.ui.iconsSub}</text>
  <g transform="translate(338, 398)">
    ${renderSquircleMark(squirclePath, p, 0, 0, 0.108)}
    <text x="27" y="73" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.iconLabels[0]}</text>
  </g>
  <g transform="translate(406, 398)">
    <g transform="scale(0.108)">
      <path d="${squirclePath}" fill="url(#${p}-obs)" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="6"/>
      <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5E5CE6" stroke-width="58" stroke-linecap="round"/>
      <path d="M 138,256 C 234,256 244,166 368,166" stroke="#5AC8FA" stroke-width="58" stroke-linecap="round"/>
      <circle cx="368" cy="256" r="29" fill="#9CE2FF"/>
    </g>
    <text x="27" y="73" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.iconLabels[1]}</text>
  </g>
  <g transform="translate(474, 398)">
    <g transform="scale(0.108)">
      <path d="${squirclePath}" fill="url(#${p}-por)" stroke="#CBD5E1" stroke-width="8"/>
      <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5856D6" stroke-opacity="0.72" stroke-width="58" stroke-linecap="round"/>
      <path d="M 138,256 C 234,256 244,166 368,166" stroke="#007AFF" stroke-width="58" stroke-linecap="round"/>
      <circle cx="368" cy="256" r="29" fill="#007AFF"/>
    </g>
    <text x="27" y="73" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.iconLabels[2]}</text>
  </g>

  <rect x="572" y="382" width="516" height="104" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
  <text x="594" y="422" fill="${t.textPrimary}" font-family="${c.sans}" font-size="15" font-weight="700">${c.ui.trayTitle}</text>
  <text x="594" y="446" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12.5">${c.ui.traySub}</text>

  <g transform="translate(838, 397)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.textPrimary}" stroke-opacity="0.48" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="1.7" fill="${t.textPrimary}"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[0]}</text>
  </g>
  <g transform="translate(900, 397)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.accentSoft}" stroke="${t.borderAccent}"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.accent}" stroke-opacity="0.65" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.accent}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="2.2" fill="#34C759"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.greenText}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[1]}</text>
  </g>
  <g transform="translate(962, 397)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.textPrimary}" stroke-opacity="0.28" stroke-width="2.5" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-opacity="0.45" stroke-width="2.5" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="1.5" fill="${t.textPrimary}" fill-opacity="0.35"/>
      <path d="M 4.5,4.5 L 19.5,19.5" stroke="${t.red}" stroke-width="2.2" stroke-linecap="round"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.red}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[2]}</text>
  </g>
  <g transform="translate(1024, 397)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.amberSoft}" stroke="${t.amber}" stroke-opacity="0.5"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 18.5,18" stroke="${t.textPrimary}" stroke-opacity="0.4" stroke-width="2.5" stroke-linecap="round" stroke-dasharray="2.5 3.5"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="2.2" fill="#FF9F0A"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.amberText}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[3]}</text>
  </g>
</svg>`;
}

/** 5. 浓缩大字版工程架构图（显著放大字号至 14.5~20px，精简副标题） */
function buildArchitecture(lang, mode, version) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-ar-${lang}-${t.id}`;
  const crateColors = [t.accentText, t.indigo, t.greenText];

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 410" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <filter id="${p}-sh" x="-10%" y="-15%" width="120%" height="140%">
      <feDropShadow dx="0" dy="6" stdDeviation="10" flood-color="${t.shadowColor}" flood-opacity="${t.shadowOpacity}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="409" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 顶层：桌面宿主与双色界面 -->
  <g transform="translate(34, 28)" filter="url(#${p}-sh)">
    <rect width="1052" height="96" rx="18" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.4"/>
    <rect x="22" y="19" width="196" height="58" rx="12" fill="${t.accentSoft}"/>
    <text x="120" y="45" text-anchor="middle" fill="${t.accentText}" font-family="${MONO_FONT}" font-size="15.5" font-weight="700">apps/desktop</text>
    <text x="120" y="66" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12.5" font-weight="600">${c.arch.topLic}</text>

    <text x="242" y="44" fill="${t.textPrimary}" font-family="${c.sans}" font-size="19.5" font-weight="700">${c.arch.topTitle}</text>
    <text x="242" y="72" fill="${t.textSecondary}" font-family="${c.sans}" font-size="15" font-weight="500">${c.arch.topSub}</text>
  </g>

  <path d="M 210,124 V 154 M 560,124 V 154 M 910,124 V 154" stroke="${t.accent}" stroke-width="2.2" stroke-dasharray="4 4"/>
  <circle cx="210" cy="152" r="4" fill="${t.accent}"/>
  <circle cx="560" cy="152" r="4" fill="${t.indigo}"/>
  <circle cx="910" cy="152" r="4" fill="${t.green}"/>

  <!-- 中层：三大核心引擎 Crate -->
  <g transform="translate(34, 154)" filter="url(#${p}-sh)">
    ${c.arch.crates
      .map((cr, idx) => {
        const cx = idx * 360;
        return `
      <rect x="${cx}" y="0" width="332" height="114" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
      <text x="${cx + 22}" y="34" fill="${crateColors[idx]}" font-family="${MONO_FONT}" font-size="15" font-weight="700">${cr.path}</text>
      <rect x="${cx + 230}" y="16" width="84" height="24" rx="12" fill="${t.greenSoft}"/>
      <text x="${cx + 272}" y="32" text-anchor="middle" fill="${t.greenText}" font-family="${c.sans}" font-size="12" font-weight="650">${cr.lic}</text>
      <text x="${cx + 22}" y="66" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="700">${cr.title}</text>
      <text x="${cx + 22}" y="92" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14" font-weight="500">${cr.sub}</text>`;
      })
      .join("")}
  </g>

  <path d="M 910,268 V 296" stroke="${t.amber}" stroke-width="2.2" stroke-dasharray="4 4"/>
  <circle cx="910" cy="294" r="4" fill="${t.amber}"/>

  <!-- 底层：驱动与安装分发 -->
  <g transform="translate(34, 296)" filter="url(#${p}-sh)">
    <rect width="1052" height="88" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="22" y="15" width="196" height="58" rx="12" fill="${t.amberSoft}"/>
    <text x="120" y="41" text-anchor="middle" fill="${t.amberText}" font-family="${MONO_FONT}" font-size="15.5" font-weight="700">installer/driver</text>
    <text x="120" y="62" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12.5" font-weight="600">${c.arch.botLic}</text>

    <text x="242" y="41" fill="${t.textPrimary}" font-family="${c.sans}" font-size="18.5" font-weight="700">${c.arch.botTitle}</text>
    <text x="242" y="68" fill="${t.textSecondary}" font-family="${c.sans}" font-size="14.5" font-weight="500">${c.arch.botSub}</text>
  </g>
</svg>`;
}

/** 6. 极简谐波分割线 */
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

  // 1. 规范化导出核心图标至 docs/brand/icons/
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

  // 2. 生成 CN & EN 双语双主题资产
  let readmeCount = 0;
  for (const lang of ["zh", "en"]) {
    const langDir = path.join(readmeRootDir, lang);
    for (const mode of ["light", "dark"]) {
      writeUtf8(path.join(langDir, `hero-banner-${mode}.svg`), buildHeroBanner(lang, mode, version, SQUIRCLE_PATH, 440));
      writeUtf8(path.join(langDir, `harmonic-flow-${mode}.svg`), buildHarmonicFlow(lang, mode, version, SQUIRCLE_PATH));
      writeUtf8(path.join(langDir, `feature-bento-${mode}.svg`), buildFeatureBento(lang, mode, version));
      writeUtf8(path.join(langDir, `ui-showcase-${mode}.svg`), buildUiShowcase(lang, mode, version, SQUIRCLE_PATH));
      writeUtf8(path.join(langDir, `architecture-${mode}.svg`), buildArchitecture(lang, mode, version));
      readmeCount += 5;
    }
  }

  for (const mode of ["light", "dark"]) {
    writeUtf8(path.join(readmeRootDir, `divider-${mode}.svg`), buildDivider(mode));
    readmeCount += 1;
  }

  // 3. 同步更新社交预览封面 (1200x630) 与原理概念图
  writeUtf8(socialBannerPath, buildHeroBanner("zh", "light", version, SQUIRCLE_PATH, 630));
  writeUtf8(heroDiagramPath, buildHarmonicFlow("zh", "light", version, SQUIRCLE_PATH));

  console.log(`[readme-assets] 已生成 icons/ (${Object.keys(iconExports).length} 项) 与 readme/{zh,en} (${readmeCount} 项)，版本号 v${version}`);
}

main();
