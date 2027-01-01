/**
 * Submixr v2.3 双语（CN / EN）+ 双主题（Light / Dark）纯矢量 SVG 品牌与 README 资产生成器。
 *
 * 目录划分：
 *   - `docs/brand/icons/`：9 枚标准化官方主标与四态托盘矢量
 *   - `docs/brand/readme/zh/` & `docs/brand/readme/en/`：双语双主题 README 高精插画（各 10 枚）
 *   - `docs/brand/readme/divider-{light,dark}.svg`：共享极简声波分割线
 *   - `docs/brand/submixr-github-banner.svg` & `docs/brand/submixr-hero-diagram.svg`：社交封面与标准原理图
 *
 * 设计约束：
 *   1. 全线采用系统/思源无衬线与等宽字体栈，在 GitHub `<img>` 沙箱下清晰无失真。
 *   2. 严守 WCAG 2.1 AA 对比度铁律：实底白字按钮固定使用 `#0066D6`（5.42:1），浅色蓝字使用 `#004DA8`。
 *   3. 展示当前版本的软件界面（380px 托盘分组控音浮窗 + 四大工作区与路由场景）。
 *   4. 严禁任何 Emoji，所有图示与状态徽标均为纯矢量路径。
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

const INSTALLER_SIZE = "4.81 MB";
const SANS_ZH =
  "'Noto Sans SC', 'Noto Sans', 'Source Han Sans SC', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', sans-serif";
const SANS_EN =
  "'Noto Sans', 'Segoe UI', -apple-system, BlinkMacSystemFont, sans-serif";
const MONO_FONT = "'SF Mono', ui-monospace, 'Cascadia Mono', Consolas, monospace";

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
      bg0: "#0B0E14",
      bg1: "#101520",
      bg2: "#151C2B",
      gridDot: "#6EA8FE",
      gridOpacity: "0.09",
      surfaceCard: "#161B25",
      surfaceSoft: "#1C2331",
      surfaceWin: "#0D1017",
      surfaceWinCard: "#161B25",
      surfaceWinInset: "#11151E",
      surfaceControl: "#1C2331",
      border: "#273145",
      borderStrong: "#394661",
      borderAccent: "#2F6EC2",
      textPrimary: "#F5F5F7",
      textSecondary: "#D4D4DB",
      textTertiary: "#A8A8B4",
      textMuted: "#848A9B",
      accent: "#007AFF",
      accentSolid: "#0066D6",
      accentText: "#5EB8FF",
      accentSoft: "rgba(0,122,255,0.18)",
      navActiveBg: "#162E4D",
      navActiveBorder: "#3A79C6",
      navActiveText: "#FFFFFF",
      segActiveBg: "#1B2C44",
      segActiveBorder: "#366FB5",
      segActiveText: "#7CC4FF",
      sky: "#40B0FF",
      indigo: "#6E6CF5",
      indigoText: "#A6A5FF",
      indigoSoft: "rgba(110,108,245,0.20)",
      green: "#34C759",
      greenText: "#45D469",
      greenSoft: "rgba(52,199,89,0.16)",
      amber: "#FF9F0A",
      amberText: "#FFB340",
      amberSoft: "rgba(255,159,10,0.16)",
      red: "#FF3B30",
      redText: "#FF6961",
      redSoft: "rgba(255,59,48,0.16)",
      shadowColor: "#000000",
      shadowOpacity: "0.46",
      glowOpacity1: "0.24",
      glowOpacity2: "0.18",
      trackBg: "#283042",
      mslVolPrimary: "#1D88FF",
      mslVolLevel: "#8CD8FF",
      mslVolSecondary: "#94A3B8",
      mslVolApp: "#6F83A0",
      mslVolMuted: "#475569",
    };
  }
  return {
    id: "l",
    bg0: "#FBFBFD",
    bg1: "#F4F7FC",
    bg2: "#EAF1FB",
    gridDot: "#0066D6",
    gridOpacity: "0.08",
    surfaceCard: "#FFFFFF",
    surfaceSoft: "#F4F6FA",
    surfaceWin: "#F1F3F8",
    surfaceWinCard: "#FFFFFF",
    surfaceWinInset: "#E9EEF5",
    surfaceControl: "#FFFFFF",
    border: "#DCE3EE",
    borderStrong: "#C3CEDE",
    borderAccent: "#67A8F7",
    textPrimary: "#1D1D1F",
    textSecondary: "#37373F",
    textTertiary: "#52525C",
    textMuted: "#64646F",
    accent: "#007AFF",
    accentSolid: "#0066D6",
    accentText: "#004DA8",
    accentSoft: "rgba(0,122,255,0.12)",
    navActiveBg: "#E7F1FF",
    navActiveBorder: "#8ABBF5",
    navActiveText: "#004DA8",
    segActiveBg: "#FFFFFF",
    segActiveBorder: "#8ABBF5",
    segActiveText: "#004DA8",
    sky: "#40B0FF",
    indigo: "#4F4CE0",
    indigoText: "#3C39C2",
    indigoSoft: "rgba(79,76,224,0.11)",
    green: "#28B84C",
    greenText: "#186C2D",
    greenSoft: "rgba(52,199,89,0.15)",
    amber: "#E68A00",
    amberText: "#8A4F00",
    amberSoft: "rgba(255,159,10,0.15)",
    red: "#D62F26",
    redText: "#B8211A",
    redSoft: "rgba(255,59,48,0.12)",
    shadowColor: "#0F172A",
    shadowOpacity: "0.07",
    glowOpacity1: "0.20",
    glowOpacity2: "0.14",
    trackBg: "#DCE3EE",
    mslVolPrimary: "#0066D6",
    mslVolLevel: "#7CC7FF",
    mslVolSecondary: "#64748B",
    mslVolApp: "#7386A0",
    mslVolMuted: "#94A3B8",
  };
}

function copy(lang, version) {
  if (lang === "en") {
    return {
      sans: SANS_EN,
      hero: {
        status: "Windows 10/11 x64 · Open Source",
        statusW: 274,
        versionLabel: `v${version}`,
        sizeLabel: INSTALLER_SIZE,
        tagline: "One Audio Stream. Every Device in Sync.",
        sub: "Skip complex bus matrices and bloated mixers. Check hardware to split audio with lock-free sync.",
        pills: [
          { w: 178, label: "Dual-Strategy Split" },
          { w: 178, label: "Grouped Tray Mixer" },
          { w: 186, label: "Scenes &amp; 10-Band EQ" },
          { w: 162, label: "1-ppm Drift Sync" },
        ],
      },
      flow: {
        srcTitle: "Any Windows App",
        srcState: "Active · Dual-Strategy",
        strat1: "Virtual Cable",
        strat2: "WASAPI Mirror",
        srcBadge: "Visible when muted · Self-loop guard",
        hubTitle: "Submixr Lock-Free Engine",
        hubSub1: "USB/IP · UAC 1.0 · WASAPI Loopback",
        hubSub2: "Shared Cable · 1-ppm Sync · Auto-Heal",
        out1Title: "Wireless / BT Headphones",
        out1Meta: "Streaming · 85% · 0 ms · 1-ppm sync",
        out2Title: "Studio Speakers (USB DAC)",
        out2Meta: "Streaming · 70% · +18 ms delay sync",
        out3Title: "OBS Virtual Track / Standby",
        out3Meta: "Click to join · Isolated auto-heal",
      },
      bento: [
        {
          tag: "01 · DUAL-STRATEGY SPLIT",
          title: "Per-App Multi-Device Fanout",
          line1: "Switch per app between virtual cables and",
          line2: "WASAPI mirror with per-branch gain &amp; delay.",
          m1: "Virtual Cable",
          m2: "WASAPI Mirror",
        },
        {
          tag: "02 · GROUPED TRAY POPOVER",
          title: "Tiled Devices &amp; Deep Links",
          line1: "380px popover tiles devices with per-app",
          line2: "faders, one-click mic mute, and deep links.",
          m1: "Desk Speaker A",
          m2: "Mic Mute · Media [4]",
        },
        {
          tag: "03 · SCENES &amp; BLACKLIST",
          title: "Full Routing Scenes &amp; Undo",
          line1: "Save, switch, and import/export full routing",
          line2: "scenes; muted session hold &amp; app hide undo.",
          m1: "Cinema",
          m2: "Stream",
          m3: "JSON I/O",
        },
        {
          tag: "04 · DSP &amp; AI DENOISE",
          title: "10-Band Vertical EQ &amp; VAD",
          line1: "31Hz–16kHz parametric EQ with EqualizerAPO",
          line2: "import, plus nnnoiseless neural suppression.",
          m1: "EqualizerAPO",
          m2: "nnnoiseless",
        },
        {
          tag: "05 · DEVICES &amp; BLUETOOTH",
          title: "BT A2DP Sink &amp; Battery Info",
          line1: "Native WinRT A2DP receiver with per-source",
          line2: "volume, headset controls and battery levels.",
          m1: "A2DP Sink",
          m2: "86% · 1.5s",
        },
        {
          tag: "06 · RESILIENCE &amp; LOW IDLE",
          title: "Ultra-Low Idle &amp; Auto-Heal",
          line1: "Hidden WebView2 sleep, demand meters &amp;",
          line2: "bounded cache; 1-ppm sync &amp; auto-heal.",
          m1: "WebView2 Sleep",
          m2: "1-ppm Heal",
        },
      ],
      ui: {
        popStatus: "2 outputs online · Desk Speaker A",
        popDev1: "Desk Speaker A",
        popDev1Sub: "USB DAC Audio",
        popDefaultChip: "Default",
        popDev2: "Studio Headphones B",
        popDev2Sub: "Wireless Stereo",
        popCollapsedHint: "Collapsed · 1 active route",
        popSettings: "Settings",
        popApps: "Media Control",
        wsTabs: [
          { label: "Media", w: 86, active: true },
          { label: "Devices", w: 88, active: false },
          { label: "Bluetooth", w: 102, active: false, btDot: true },
          { label: "Settings", w: 92, active: false },
        ],
        wsSearch: "Search apps or devices...",
        wsCount: "4 apps",
        wsScenes: "Scenes",
        wsList: "List",
        wsGrid: "Grid",
        wsApp1Tag: "2 Sync",
        wsApp1Dev: "Desk Speaker A + Headphones B",
        wsApp2Tag: "1 Offline · Heal",
        wsApp2Dev: "Desk Speaker A",
        wsApp3Idle: "Idle",
        wsApp3Tag: "Default",
        wsApp3Dev: "Desk Speaker A",
        wsApp3Muted: "Muted",
        wsApp4Name: "iPhone 16 Pro",
        wsApp4Tag: "BT Sink",
        wsApp4Dev: "Desk Speaker A",
        iconsTitle: "Adaptive &amp; Official Icons",
        iconsSub: "Auto-follow theme + 3 fixed icons",
        iconLabels: ["Auto", "Ocean", "Obsidian", "Porcelain"],
        trayTitle: "Four-State System Tray",
        traySub: "16px pixel-aligned engine status",
        trayLabels: ["Idle", "Active", "Muted", "Heal"],
      },
      arch: {
        topLic: "GPL-3.0-only",
        topTitle: "Tauri v2 Desktop Host &amp; Svelte 5 Dual-Theme UI",
        topSub: "Grouped Tray · Media / Devices &amp; BT Audio / BT A2DP Sink / Settings · Demand Meters &amp; Sleep",
        crates: [
          {
            path: "crates/submixr-audio",
            lic: "Apache-2.0",
            title: "WASAPI Dual-Strategy Mixer",
            sub1: "Process / Device Loopback · Shared Cable",
            sub2: "1-ppm Drift Sync · Hot-Plug Isolation",
          },
          {
            path: "crates/submixr-dsp",
            lic: "Apache-2.0",
            title: "Real-Time DSP &amp; AI Denoise",
            sub1: "10-Band Vertical EQ · EqualizerAPO",
            sub2: "nnnoiseless Neural · VAD · Zero-Alloc",
          },
          {
            path: "crates/submixr-virt",
            lic: "Apache-2.0",
            title: "User-Mode Virtual Audio Server",
            sub1: "Single-Thread Min-Heap · Split Iso",
            sub2: "UAC 1.0 Endpoints · Low-Jitter Clock",
          },
        ],
        botLic: "BSD-2-Clause",
        botTitle: "usbip-win2 Kernel UDE Driver + 720x540 Setup Wizard",
        botSub: "Unmodified Microsoft Signature · SHA-256 Guard · Windows To Go USB Boot Block",
      },
    };
  }

  return {
    sans: SANS_ZH,
    hero: {
      status: "Windows 10/11 x64 · 开源免费",
      statusW: 254,
      versionLabel: `v${version}`,
      sizeLabel: INSTALLER_SIZE,
      tagline: "同一路声音，同时流向多台设备。",
      sub: "告别复杂总线与闭源驱动。勾选硬件即刻分流，Rust 无锁引擎精准对齐每一毫秒。",
      pills: [
        { w: 162, label: "双策略多路分流" },
        { w: 148, label: "托盘分组控音" },
        { w: 174, label: "全路由场景与 EQ" },
        { w: 172, label: "单 ppm 时钟自愈" },
      ],
    },
    flow: {
      srcTitle: "任意应用音频源",
      srcState: "运行中 · 双策略按需切换",
      strat1: "虚拟声卡多路",
      strat2: "WASAPI 拷贝镜像",
      srcBadge: "静音 / 待机常驻可控 · 防自激回环",
      hubTitle: "Submixr 无锁实时引擎",
      hubSub1: "USB/IP · UAC 1.0 · WASAPI Loopback",
      hubSub2: "共享线缆分组 · 单 ppm 同步 · 断线自愈",
      out1Title: "无线 / 蓝牙头戴耳机",
      out1Meta: "同步输出 · 85% · 0 ms · 单 ppm 对齐",
      out2Title: "桌面监听音箱（USB DAC）",
      out2Meta: "同步输出 · 70% · +18 ms 延迟补偿",
      out3Title: "OBS 直播虚拟分轨 / 备用设备",
      out3Meta: "点击勾选即可加入 · 断线隔离无感回连",
    },
    bento: [
      {
        tag: "01 · 双策略多设备分流",
        title: "虚拟声卡与拷贝镜像双引擎",
        line1: "按应用切换虚拟声卡多路或 WASAPI 镜像，",
        line2: "每路支持独立增益静音与毫秒级延迟对齐。",
        m1: "虚拟声卡",
        m2: "拷贝镜像",
      },
      {
        tag: "02 · 托盘分组控音与深链",
        title: "平铺设备卡与下挂分路推子",
        line1: "380px 浮窗按在线设备展示分路音量条，",
        line2: "集成一键闭麦、双色右键菜单与工作区直达。",
        m1: "桌面有源音箱 A",
        m2: "一键闭麦 · 多媒体 [4]",
      },
      {
        tag: "03 · 全路由场景与黑名单",
        title: "场景一键切换与隐藏撤销",
        line1: "保存、切换并 JSON 导入导出整套路由场景；",
        line2: "静音待机会话常驻可控，支持黑名单撤销。",
        m1: "影院双播",
        m2: "直播分轨",
        m3: "JSON 导出",
      },
      {
        tag: "04 · 10 段垂直 EQ 与降噪",
        title: "参量均衡器与神经网络降噪",
        line1: "31Hz–16kHz 垂直 EQ 并兼容 EqualizerAPO，",
        line2: "结合 nnnoiseless 神经网络与 VAD 门控抑噪。",
        m1: "EqualizerAPO",
        m2: "nnnoiseless",
      },
      {
        tag: "05 · 设备管理与蓝牙音频",
        title: "A2DP 蓝牙接收与外设电量",
        line1: "电脑变身免驱蓝牙音频接收端并独立调音；",
        line2: "连接蓝牙耳机与音箱，查看电量和试听测试音。",
        m1: "A2DP 接收",
        m2: "86% · 1.5s",
      },
      {
        tag: "06 · 超低空闲与长稳自愈",
        title: "休眠零分配与单 ppm 同步",
        line1: "休眠 WebView2、按需电平与有界图标缓存，",
        line2: "热路径零拷贝、单 ppm 补偿与断线隔离自愈。",
        m1: "WebView2 休眠",
        m2: "单 ppm 自愈",
      },
    ],
    ui: {
      popStatus: "2 台输出在线 · 默认 桌面有源音箱 A",
      popDev1: "桌面有源音箱 A",
      popDev1Sub: "USB DAC Audio",
      popDefaultChip: "默认",
      popDev2: "头戴监听耳机 B",
      popDev2Sub: "Wireless Stereo",
      popCollapsedHint: "已收起 · 含 1 项活跃路由",
      popSettings: "设置",
      popApps: "多媒体控制",
      wsTabs: [
        { label: "多媒体控制", w: 106, active: true },
        { label: "设备管理", w: 90, active: false },
        { label: "蓝牙接收", w: 96, active: false, btDot: true },
        { label: "设置", w: 72, active: false },
      ],
      wsSearch: "搜索应用或设备...",
      wsCount: "共 4 个应用",
      wsScenes: "场景方案",
      wsList: "列表",
      wsGrid: "网格",
      wsApp1Tag: "2 台同播",
      wsApp1Dev: "桌面音箱 A + 头戴耳机 B",
      wsApp2Tag: "1 台断开 · 自愈",
      wsApp2Dev: "桌面音箱 A",
      wsApp3Idle: "待机",
      wsApp3Tag: "系统默认",
      wsApp3Dev: "桌面有源音箱 A",
      wsApp3Muted: "静音",
      wsApp4Name: "iPhone 16 Pro",
      wsApp4Tag: "蓝牙接收",
      wsApp4Dev: "桌面有源音箱 A",
      iconsTitle: "自动跟随与三款主标",
      iconsSub: "外观页四选一，随深浅主题切换",
      iconLabels: ["自动跟随", "海洋蓝", "黑曜石", "陶瓷白"],
      trayTitle: "四态系统托盘图标",
      traySub: "16px 整数像素对齐，实时反馈状态",
      trayLabels: ["待机", "同播", "静音", "自愈"],
    },
    arch: {
      topLic: "GPL-3.0-only",
      topTitle: "Tauri v2 桌面宿主与 Svelte 5 双色界面",
      topSub: "分组托盘浮窗 · 四大工作区（多媒体 / 设备与蓝牙音频 / 蓝牙接收 / 设置）· 按需电平与休眠",
      crates: [
        {
          path: "crates/submixr-audio",
          lic: "Apache-2.0",
          title: "WASAPI 双策略引擎与混音",
          sub1: "进程 / 设备环回镜像 · 共享线缆分组",
          sub2: "单 ppm 独立漂移补偿 · 断线隔离自愈",
        },
        {
          path: "crates/submixr-dsp",
          lic: "Apache-2.0",
          title: "实时信号处理与 AI 降噪",
          sub1: "10 段垂直参量 EQ · EqualizerAPO 导入",
          sub2: "nnnoiseless 神经抑噪 · VAD 门控",
        },
        {
          path: "crates/submixr-virt",
          lic: "Apache-2.0",
          title: "用户态虚拟声卡服务端",
          sub1: "USB/IP 单线程最小堆 · 录放分离",
          sub2: "UAC 1.0 全速端点 · 低抖动等时时钟",
        },
      ],
      botLic: "BSD-2-Clause",
      botTitle: "usbip-win2 内核 UDE 驱动 + 720x540 现代安装/卸载向导",
      botSub: "零字节修改保留微软签名 · SHA-256 防篡改校验 · Windows To Go USB 启动安全拦截",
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
    <circle cx="368" cy="256" r="29" fill="#FFFFFF" fill-opacity="0.94"/>
  </g>`;
}

/** 1. 英雄横幅（1200x440 / 社交预览 1200x630） */
function buildHeroBanner(lang, mode, version, squirclePath, height = 440) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-hb-${lang}-${t.id}-${height}`;
  const isTall = height === 630;
  const contentY = isTall ? 148 : 66;
  const iconX = 82;
  const iconY = isTall ? 180 : 92;
  const waveYShift = isTall ? 80 : 0;

  const taglineElement =
    lang === "zh"
      ? `<text x="2" y="164" fill="${t.textPrimary}" font-family="${c.sans}" font-size="27" font-weight="700" letter-spacing="0.2">${c.hero.tagline}</text>`
      : `<text x="2" y="164" fill="${t.textPrimary}" font-family="${c.sans}" font-size="28" font-weight="700" letter-spacing="-0.5">${c.hero.tagline}</text>`;

  const pillGap = lang === "en" ? 9 : 10;
  const pillFont = lang === "en" ? 12.5 : 13;
  let pillX = 0;
  const pillNodes = [];
  const pillIcons = [
    (bx) => `<path d="M ${bx + 15},20 C ${bx + 20},20 ${bx + 21},14 ${bx + 27},14 M ${bx + 15},20 C ${bx + 20},20 ${bx + 21},26 ${bx + 27},26" stroke="${t.accent}" stroke-width="2.1" stroke-linecap="round"/><circle cx="${bx + 28.5}" cy="14" r="2.2" fill="${t.accent}"/><circle cx="${bx + 28.5}" cy="26" r="2.2" fill="${t.green}"/>`,
    (bx) => `<rect x="${bx + 14}" y="12.5" width="14" height="15" rx="3.2" stroke="${t.accentText}" stroke-width="1.8"/><line x1="${bx + 17.5}" y1="17.5" x2="${bx + 24.5}" y2="17.5" stroke="${t.accentText}" stroke-width="1.8" stroke-linecap="round"/><line x1="${bx + 17.5}" y1="22.5" x2="${bx + 22}" y2="22.5" stroke="${t.green}" stroke-width="1.8" stroke-linecap="round"/>`,
    (bx) => `<line x1="${bx + 16}" y1="14" x2="${bx + 16}" y2="26" stroke="${t.indigo}" stroke-width="2" stroke-linecap="round"/><line x1="${bx + 21.5}" y1="12" x2="${bx + 21.5}" y2="28" stroke="${t.accent}" stroke-width="2" stroke-linecap="round"/><line x1="${bx + 27}" y1="16" x2="${bx + 27}" y2="25" stroke="${t.indigo}" stroke-width="2" stroke-linecap="round"/>`,
    (bx) => `<path d="M ${bx + 25.5},15 A 6.5,6.5 0 1 0 ${bx + 26.8},24.2" stroke="${t.green}" stroke-width="2.1" stroke-linecap="round"/><polyline points="${bx + 21.5} 12 ${bx + 26.5} 15 ${bx + 22} 18" stroke="${t.green}" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
  ];

  c.hero.pills.forEach((pill, i) => {
    const bx = pillX;
    pillNodes.push(`
      <rect x="${bx}" y="0" width="${pill.w}" height="40" rx="12" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.15"/>
      ${pillIcons[i](bx)}
      <text x="${bx + 39}" y="24.8" fill="${t.textPrimary}" font-family="${c.sans}" font-size="${pillFont}" font-weight="600">${pill.label}</text>
    `);
    pillX += pill.w + pillGap;
  });

  const verX = c.hero.statusW + 10;
  const verW = 78;
  const sizeX = verX + verW + 10;
  const sizeW = 86;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 ${height}" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="52%" stop-color="${t.bg1}"/>
      <stop offset="100%" stop-color="${t.bg2}"/>
    </linearGradient>
    <pattern id="${p}-grid" width="28" height="28" patternUnits="userSpaceOnUse">
      <circle cx="2" cy="2" r="1.1" fill="${t.gridDot}" fill-opacity="${t.gridOpacity}"/>
    </pattern>
    <radialGradient id="${p}-glow1" cx="78%" cy="18%" r="48%">
      <stop offset="0%" stop-color="#40B0FF" stop-opacity="${t.glowOpacity1}"/>
      <stop offset="100%" stop-color="#40B0FF" stop-opacity="0"/>
    </radialGradient>
    <radialGradient id="${p}-glow2" cx="18%" cy="84%" r="46%">
      <stop offset="0%" stop-color="#3E44E0" stop-opacity="${t.glowOpacity2}"/>
      <stop offset="100%" stop-color="#3E44E0" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="${p}-wave1" x1="0%" y1="50%" x2="100%" y2="50%">
      <stop offset="0%" stop-color="#40B0FF" stop-opacity="0"/>
      <stop offset="35%" stop-color="#40B0FF" stop-opacity="${mode === "dark" ? "0.14" : "0.10"}"/>
      <stop offset="100%" stop-color="#007AFF" stop-opacity="0.02"/>
    </linearGradient>
    <linearGradient id="${p}-wave2" x1="0%" y1="50%" x2="100%" y2="50%">
      <stop offset="0%" stop-color="#007AFF" stop-opacity="0"/>
      <stop offset="45%" stop-color="#007AFF" stop-opacity="${mode === "dark" ? "0.10" : "0.075"}"/>
      <stop offset="100%" stop-color="#5E5CE6" stop-opacity="0.02"/>
    </linearGradient>
    <linearGradient id="${p}-wave3" x1="0%" y1="50%" x2="100%" y2="50%">
      <stop offset="0%" stop-color="#3E44E0" stop-opacity="0"/>
      <stop offset="40%" stop-color="#3E44E0" stop-opacity="${mode === "dark" ? "0.12" : "0.08"}"/>
      <stop offset="100%" stop-color="#40B0FF" stop-opacity="0.02"/>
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
    <filter id="${p}-sh" x="-20%" y="-20%" width="140%" height="145%">
      <feDropShadow dx="0" dy="18" stdDeviation="20" flood-color="#0060DF" flood-opacity="${mode === "dark" ? "0.42" : "0.24"}"/>
    </filter>
    <clipPath id="${p}-clip">
      <rect x="0.5" y="0.5" width="1199" height="${height - 1}" rx="28"/>
    </clipPath>
  </defs>

  <g clip-path="url(#${p}-clip)">
    <rect width="1200" height="${height}" fill="url(#${p}-bg)"/>
    <rect width="1200" height="${height}" fill="url(#${p}-grid)"/>
    <rect width="1200" height="${height}" fill="url(#${p}-glow1)"/>
    <rect width="1200" height="${height}" fill="url(#${p}-glow2)"/>

    <path d="M -40,${292 + waveYShift} C 310,${292 + waveYShift} 460,${104 + waveYShift} 1240,${104 + waveYShift}" stroke="url(#${p}-wave1)" stroke-width="46" stroke-linecap="round"/>
    <path d="M -40,${292 + waveYShift} C 340,${292 + waveYShift} 500,${242 + waveYShift} 1240,${242 + waveYShift}" stroke="url(#${p}-wave2)" stroke-width="34" stroke-linecap="round"/>
    <path d="M -40,${292 + waveYShift} C 310,${292 + waveYShift} 460,${376 + waveYShift} 1240,${376 + waveYShift}" stroke="url(#${p}-wave3)" stroke-width="42" stroke-linecap="round"/>

    <circle cx="${iconX + 128}" cy="${iconY + 128}" r="146" stroke="${t.accent}" stroke-opacity="${mode === "dark" ? "0.18" : "0.14"}" stroke-width="1.2"/>
    <circle cx="${iconX + 128}" cy="${iconY + 128}" r="172" stroke="${t.indigo}" stroke-opacity="${mode === "dark" ? "0.10" : "0.08"}" stroke-width="1" stroke-dasharray="4 6"/>

    ${renderSquircleMark(squirclePath, p, iconX, iconY, 0.50, `filter="url(#${p}-sh)"`)}

    <g transform="translate(392, ${contentY})">
      <rect x="0" y="0" width="${c.hero.statusW}" height="34" rx="17" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.15"/>
      <circle cx="19" cy="17" r="4.8" fill="${t.green}"/>
      <text x="33" y="21.8" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13.5" font-weight="600">${c.hero.status}</text>

      <rect x="${verX}" y="0" width="${verW}" height="34" rx="17" fill="${t.accentSolid}"/>
      <text x="${verX + verW / 2}" y="21.8" text-anchor="middle" fill="#FFFFFF" font-family="${MONO_FONT}" font-size="13" font-weight="700">${c.hero.versionLabel}</text>

      <rect x="${sizeX}" y="0" width="${sizeW}" height="34" rx="17" fill="${t.accentSoft}" stroke="${t.borderAccent}" stroke-width="1"/>
      <text x="${sizeX + sizeW / 2}" y="21.8" text-anchor="middle" fill="${t.accentText}" font-family="${MONO_FONT}" font-size="12.5" font-weight="700">${c.hero.sizeLabel}</text>

      <text x="0" y="114" fill="${t.textPrimary}" font-family="${SANS_EN}" font-size="76" font-weight="800" letter-spacing="-2.4">Submixr</text>

      ${taglineElement}

      <text x="2" y="202" fill="${t.textSecondary}" font-family="${c.sans}" font-size="${lang === "en" ? "15" : "15.5"}" font-weight="500">${c.hero.sub}</text>

      <g transform="translate(0, 234)">
        ${pillNodes.join("\n")}
      </g>
    </g>
  </g>
  <rect x="0.5" y="0.5" width="1199" height="${height - 1}" rx="28" stroke="${t.border}" stroke-width="1"/>
</svg>`;
}

/** 2. 谐波分流核心原理图（1120x400，同步双策略与单 ppm 时钟自愈） */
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
    <pattern id="${p}-grid" width="24" height="24" patternUnits="userSpaceOnUse">
      <circle cx="2" cy="2" r="0.95" fill="${t.gridDot}" fill-opacity="${t.gridOpacity}"/>
    </pattern>
    <linearGradient id="${p}-f1" x1="548" y1="170" x2="698" y2="82" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#40B0FF"/>
    </linearGradient>
    <linearGradient id="${p}-f2" x1="548" y1="170" x2="698" y2="200" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#007AFF"/>
      <stop offset="100%" stop-color="#5E5CE6"/>
    </linearGradient>
    <linearGradient id="${p}-f3" x1="548" y1="170" x2="698" y2="318" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="${t.accent}" stop-opacity="0.48"/>
      <stop offset="100%" stop-color="${t.textMuted}" stop-opacity="0.34"/>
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
      <feDropShadow dx="0" dy="12" stdDeviation="16" flood-color="#007AFF" flood-opacity="${mode === "dark" ? "0.42" : "0.26"}"/>
    </filter>
    <clipPath id="${p}-clip">
      <rect x="0.5" y="0.5" width="1119" height="399" rx="26"/>
    </clipPath>
  </defs>

  <g clip-path="url(#${p}-clip)">
    <rect width="1120" height="400" fill="url(#${p}-bg)"/>
    <rect width="1120" height="400" fill="url(#${p}-grid)"/>

    <path d="M 332,170 L 468,170" stroke="${t.accent}" stroke-width="4.5" stroke-linecap="round"/>
    <path d="M 552,170 C 624,170 618,82 698,82" stroke="url(#${p}-f1)" stroke-width="4.5" stroke-linecap="round"/>
    <path d="M 552,170 C 620,170 632,200 698,200" stroke="url(#${p}-f2)" stroke-width="4.5" stroke-linecap="round"/>
    <path d="M 552,170 C 624,170 618,318 698,318" stroke="url(#${p}-f3)" stroke-width="3.2" stroke-linecap="round" stroke-dasharray="7 7"/>

    <circle cx="402" cy="170" r="4.5" fill="#40B0FF"/>
    <circle cx="626" cy="122" r="4.5" fill="#40B0FF"/>
    <circle cx="626" cy="186" r="4.5" fill="#6E6CF5"/>

    <!-- 左侧：应用源卡片（含双策略切换指示） -->
    <g filter="url(#${p}-cardsh)">
      <rect x="36" y="76" width="296" height="226" rx="22" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
      <rect x="56" y="98" width="52" height="52" rx="14" fill="url(#${p}-music)"/>
      <path d="M 76,134 V 115 L 92,112 V 130" stroke="#FFFFFF" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="73" cy="134" r="3.4" fill="#FFFFFF"/>
      <circle cx="89" cy="130" r="3.4" fill="#FFFFFF"/>

      <text x="122" y="119" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16.5" font-weight="700">${c.flow.srcTitle}</text>
      <text x="122" y="140" fill="${t.greenText}" font-family="${c.sans}" font-size="12" font-weight="600">${c.flow.srcState}</text>

      <!-- 响度融合滑块 -->
      <rect x="56" y="168" width="256" height="9" rx="4.5" fill="${t.trackBg}"/>
      <rect x="56" y="168" width="194" height="9" rx="4.5" fill="${t.mslVolPrimary}"/>
      <rect x="56" y="168" width="142" height="9" rx="4.5" fill="${t.mslVolLevel}" fill-opacity="0.58"/>
      <circle cx="250" cy="172.5" r="7" fill="#FFFFFF" stroke="${t.mslVolPrimary}" stroke-width="2.4"/>

      <!-- 双策略胶囊 -->
      <rect x="56" y="194" width="124" height="30" rx="9" fill="${t.accentSoft}" stroke="${t.borderAccent}" stroke-width="1"/>
      <text x="118" y="213.5" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="11.5" font-weight="650">${c.flow.strat1}</text>

      <rect x="188" y="194" width="124" height="30" rx="9" fill="${t.indigoSoft}" stroke="${t.indigo}" stroke-opacity="0.45" stroke-width="1"/>
      <text x="250" y="213.5" text-anchor="middle" fill="${t.indigoText}" font-family="${c.sans}" font-size="11.5" font-weight="650">${c.flow.strat2}</text>

      <!-- 底部持久检测提示 -->
      <rect x="56" y="238" width="256" height="32" rx="10" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
      <circle cx="71" cy="254" r="4" fill="${t.green}"/>
      <text x="83" y="258.5" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5" font-weight="550">${c.flow.srcBadge}</text>
    </g>

    <!-- 中央：Submixr 无锁引擎枢纽 -->
    <circle cx="511" cy="170" r="60" fill="${t.accentSoft}"/>
    <circle cx="511" cy="170" r="72" stroke="${t.accent}" stroke-opacity="0.18" stroke-width="1.1" stroke-dasharray="4 5"/>
    ${renderSquircleMark(squirclePath, p, 469, 128, 0.164, `filter="url(#${p}-hubsh)"`)}

    <text x="511" y="252" text-anchor="middle" fill="${t.textPrimary}" font-family="${c.sans}" font-size="15.5" font-weight="700">${c.flow.hubTitle}</text>

    <rect x="383" y="266" width="256" height="28" rx="14" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1"/>
    <text x="511" y="284.5" text-anchor="middle" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11" font-weight="600">${c.flow.hubSub1}</text>

    <rect x="383" y="302" width="256" height="28" rx="14" fill="${t.greenSoft}" stroke="${t.green}" stroke-opacity="0.35" stroke-width="1"/>
    <text x="511" y="320.5" text-anchor="middle" fill="${t.greenText}" font-family="${c.sans}" font-size="11.5" font-weight="600">${c.flow.hubSub2}</text>

    <!-- 右侧输出 1 -->
    <g filter="url(#${p}-cardsh)">
      <rect x="698" y="36" width="386" height="92" rx="20" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.5"/>
      <rect x="718" y="56" width="52" height="52" rx="14" fill="${t.accentSoft}"/>
      <g transform="translate(732, 70)">
        <rect x="3" y="13" width="4.2" height="7" rx="2.1" fill="${t.accent}" fill-opacity="0.24" stroke="${t.accentText}" stroke-width="1.8"/>
        <rect x="16.8" y="13" width="4.2" height="7" rx="2.1" fill="${t.accent}" fill-opacity="0.24" stroke="${t.accentText}" stroke-width="1.8"/>
        <path d="M 4.5,13.5 V 12 A 7.5,7.5 0 0 1 19.5,12 V 13.5" stroke="${t.accentText}" stroke-width="1.8" stroke-linecap="round"/>
      </g>
      <text x="786" y="76" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="650">${c.flow.out1Title}</text>
      <text x="786" y="100" fill="${t.greenText}" font-family="${c.sans}" font-size="12" font-weight="600">${c.flow.out1Meta}</text>
      <circle cx="1048" cy="82" r="14" fill="${t.accentSolid}"/>
      <path d="M 1042,82.2 L 1046.2,86.4 L 1054.5,77.6" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 右侧输出 2 -->
    <g filter="url(#${p}-cardsh)">
      <rect x="698" y="154" width="386" height="92" rx="20" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.5"/>
      <rect x="718" y="174" width="52" height="52" rx="14" fill="${t.indigoSoft}"/>
      <g transform="translate(732, 188)">
        <rect x="5" y="2.8" width="14" height="18.4" rx="3.2" fill="${t.indigo}" fill-opacity="0.22" stroke="${t.indigoText}" stroke-width="1.8"/>
        <circle cx="12" cy="7.5" r="1.2" fill="${t.indigoText}"/>
        <circle cx="12" cy="14.5" r="3.2" stroke="${t.indigoText}" stroke-width="1.8"/>
      </g>
      <text x="786" y="194" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="650">${c.flow.out2Title}</text>
      <text x="786" y="218" fill="${t.greenText}" font-family="${c.sans}" font-size="12" font-weight="600">${c.flow.out2Meta}</text>
      <circle cx="1048" cy="200" r="14" fill="${t.accentSolid}"/>
      <path d="M 1042,200.2 L 1046.2,204.4 L 1054.5,195.6" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 右侧输出 3 -->
    <g opacity="0.86" filter="url(#${p}-cardsh)">
      <rect x="698" y="272" width="386" height="92" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
      <rect x="718" y="292" width="52" height="52" rx="14" fill="${t.surfaceSoft}"/>
      <g transform="translate(732, 306)">
        <rect x="3.5" y="4.5" width="17" height="15" rx="3.5" stroke="${t.textTertiary}" stroke-width="1.8"/>
        <circle cx="12" cy="12" r="2.1" fill="${t.textTertiary}"/>
        <path d="M 8.2,9.2 A 4.8,4.8 0 0 0 8.2,14.8 M 15.8,9.2 A 4.8,4.8 0 0 1 15.8,14.8" stroke="${t.textTertiary}" stroke-width="1.6" stroke-linecap="round"/>
      </g>
      <text x="786" y="312" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="650">${c.flow.out3Title}</text>
      <text x="786" y="336" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12" font-weight="550">${c.flow.out3Meta}</text>
      <circle cx="1048" cy="318" r="13.5" fill="${t.surfaceSoft}" stroke="${t.borderStrong}" stroke-width="2"/>
    </g>
  </g>
  <rect x="0.5" y="0.5" width="1119" height="399" rx="26" stroke="${t.border}" stroke-width="1"/>
</svg>`;
}

/** 3. 核心能力 3x2 六维高质感 Bento 网格图（1120x620） */
function buildFeatureBento(lang, mode, version) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-fb-${lang}-${t.id}`;
  const cards = c.bento;
  const tagColors = [t.accentText, t.accentText, t.indigoText, t.greenText, t.amberText, t.greenText];
  const bodySize = lang === "en" ? 12 : 13;

  // 6 张卡片的专属纯矢量微缩示意图（宽 300 x 高 110，位于卡片内 x=20, y=42）
  const illustrations = [
    // 01: 双策略多设备分流
    `
      <rect x="14" y="12" width="132" height="24" rx="8" fill="${t.accentSolid}"/>
      <text x="80" y="28" text-anchor="middle" fill="#FFFFFF" font-family="${c.sans}" font-size="11" font-weight="650">${cards[0].m1}</text>
      <rect x="154" y="12" width="132" height="24" rx="8" fill="${t.surfaceCard}" stroke="${t.borderAccent}"/>
      <text x="220" y="28" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="11" font-weight="650">${cards[0].m2}</text>

      <rect x="14" y="46" width="272" height="24" rx="8" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <circle cx="28" cy="58" r="4.5" fill="${t.green}"/>
      <rect x="40" y="54" width="110" height="8" rx="4" fill="${t.mslVolPrimary}"/>
      <text x="218" y="62" text-anchor="end" fill="${t.textTertiary}" font-family="${MONO_FONT}" font-size="10.5" font-weight="600">0 ms</text>
      <rect x="234" y="51" width="40" height="14" rx="7" fill="${t.accentSolid}"/>
      <circle cx="266" cy="58" r="5" fill="#FFFFFF"/>

      <rect x="14" y="76" width="272" height="24" rx="8" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <circle cx="28" cy="88" r="4.5" fill="${t.indigo}"/>
      <rect x="40" y="84" width="88" height="8" rx="4" fill="${t.indigo}"/>
      <text x="218" y="92" text-anchor="end" fill="${t.textTertiary}" font-family="${MONO_FONT}" font-size="10.5" font-weight="600">+18 ms</text>
      <rect x="234" y="81" width="40" height="14" rx="7" fill="${t.accentSolid}"/>
      <circle cx="266" cy="88" r="5" fill="#FFFFFF"/>
    `,
    // 02: 托盘分组控音与深链
    `
      <rect x="14" y="10" width="272" height="62" rx="10" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <rect x="14" y="16" width="3" height="50" rx="1.5" fill="${t.accent}"/>
      <text x="28" y="27" fill="${t.textPrimary}" font-family="${c.sans}" font-size="11.5" font-weight="650">${cards[1].m1}</text>
      <rect x="28" y="34" width="244" height="5" rx="2.5" fill="${t.trackBg}"/>
      <rect x="28" y="34" width="178" height="5" rx="2.5" fill="${t.mslVolPrimary}"/>
      <circle cx="34" cy="54" r="6.5" fill="#1DB954"/>
      <rect x="48" y="51.5" width="94" height="5" rx="2.5" fill="${t.mslVolApp}"/>
      <circle cx="164" cy="54" r="6.5" fill="#5865F2"/>
      <rect x="178" y="51.5" width="94" height="5" rx="2.5" fill="${t.mslVolApp}"/>

      <rect x="14" y="80" width="24" height="20" rx="6" fill="${t.greenSoft}" stroke="${t.green}" stroke-opacity="0.4"/>
      <rect x="24" y="85" width="4" height="7" rx="2" fill="${t.greenText}"/>
      <rect x="46" y="80" width="240" height="20" rx="6" fill="${t.accentSoft}" stroke="${t.borderAccent}" stroke-width="0.9"/>
      <text x="166" y="94" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="650">${cards[1].m2}</text>
    `,
    // 03: 全路由场景与黑名单
    `
      <rect x="14" y="12" width="84" height="32" rx="9" fill="${t.accentSolid}"/>
      <text x="56" y="32" text-anchor="middle" fill="#FFFFFF" font-family="${c.sans}" font-size="11" font-weight="650">${cards[2].m1}</text>
      <rect x="106" y="12" width="84" height="32" rx="9" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <text x="148" y="32" text-anchor="middle" fill="${t.textPrimary}" font-family="${c.sans}" font-size="11" font-weight="600">${cards[2].m2}</text>
      <rect x="198" y="12" width="88" height="32" rx="9" fill="${t.indigoSoft}" stroke="${t.indigo}" stroke-opacity="0.4"/>
      <text x="242" y="32" text-anchor="middle" fill="${t.indigoText}" font-family="${MONO_FONT}" font-size="10.5" font-weight="650">${cards[2].m3}</text>

      <rect x="14" y="56" width="132" height="40" rx="10" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <circle cx="34" cy="76" r="10" fill="${t.redSoft}"/>
      <path d="M 30,72 L 38,80 M 38,72 L 30,80" stroke="${t.redText}" stroke-width="1.8" stroke-linecap="round"/>
      <rect x="52" y="70" width="76" height="5" rx="2.5" fill="${t.textSecondary}" fill-opacity="0.7"/>
      <rect x="52" y="80" width="52" height="4.5" rx="2.2" fill="${t.green}"/>

      <rect x="154" y="56" width="132" height="40" rx="10" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <path d="M 174,67 L 182,70 V 76 C 182,81 178,84 174,86 C 170,84 166,81 166,76 V 70 Z" fill="${t.accentSoft}" stroke="${t.accentText}" stroke-width="1.5"/>
      <rect x="192" y="70" width="76" height="5" rx="2.5" fill="${t.textSecondary}" fill-opacity="0.7"/>
      <rect x="192" y="80" width="46" height="4.5" rx="2.2" fill="${t.amber}"/>
    `,
    // 04: 10 段垂直 EQ 与 AI 降噪
    `
      <line x1="20" y1="64" x2="188" y2="64" stroke="${t.borderStrong}" stroke-width="1" stroke-dasharray="3 3"/>
      <rect x="26" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <rect x="50" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <rect x="74" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <rect x="98" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <rect x="122" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <rect x="146" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <rect x="170" y="20" width="6" height="72" rx="3" fill="${t.trackBg}"/>
      <path d="M 29,76 C 41,76 43,40 53,40 C 65,40 66,54 77,54 C 89,54 90,34 101,34 C 113,34 114,60 125,60 C 137,60 138,44 149,44 C 161,44 163,68 173,68" stroke="${t.accent}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="53" cy="40" r="4" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>
      <circle cx="101" cy="34" r="4" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>
      <circle cx="149" cy="44" r="4" fill="#FFFFFF" stroke="${t.accent}" stroke-width="2"/>

      <rect x="196" y="18" width="90" height="32" rx="9" fill="${t.greenSoft}" stroke="${t.green}" stroke-opacity="0.35"/>
      <text x="241" y="38" text-anchor="middle" fill="${t.greenText}" font-family="${MONO_FONT}" font-size="10.5" font-weight="700">${cards[3].m2}</text>
      <rect x="196" y="58" width="90" height="32" rx="9" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <text x="241" y="78" text-anchor="middle" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="10" font-weight="600">${cards[3].m1}</text>
    `,
    // 05: 蓝牙 A2DP 接收与无线外设电量
    `
      <rect x="14" y="16" width="128" height="78" rx="12" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <circle cx="42" cy="46" r="15" fill="${t.accentSoft}"/>
      <path d="M 38,38 L 46,45 L 38,52 M 42,35 V 57 L 47,52 L 37,42" stroke="${t.accentText}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
      <rect x="64" y="37" width="64" height="6" rx="3" fill="${t.mslVolPrimary}"/>
      <rect x="64" y="49" width="46" height="5" rx="2.5" fill="${t.green}"/>
      <text x="78" y="80" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="11" font-weight="650">${cards[4].m1}</text>

      <rect x="154" y="16" width="132" height="78" rx="12" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <rect x="172" y="34" width="46" height="22" rx="5" stroke="${t.greenText}" stroke-width="1.8"/>
      <rect x="218" y="40" width="4" height="10" rx="1.5" fill="${t.greenText}"/>
      <rect x="176" y="38" width="32" height="14" rx="2.5" fill="${t.green}"/>
      <path d="M 236,38 Q 246,45 236,52 M 244,33 Q 258,45 244,57" stroke="${t.amber}" stroke-width="2" stroke-linecap="round"/>
      <text x="220" y="80" text-anchor="middle" fill="${t.amberText}" font-family="${MONO_FONT}" font-size="11" font-weight="700">${cards[4].m2}</text>
    `,
    // 06: 超低空闲与长稳自愈
    `
      <rect x="14" y="16" width="132" height="78" rx="12" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <polyline points="26 66 48 64 62 36 74 62 94 65 134 65" stroke="${t.accent}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="134" cy="65" r="3.5" fill="${t.green}"/>
      <text x="80" y="83" text-anchor="middle" fill="${t.textSecondary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${cards[5].m1}</text>

      <rect x="154" y="16" width="132" height="78" rx="12" fill="${t.surfaceCard}" stroke="${t.border}"/>
      <path d="M 238,38 A 18,18 0 0 0 206,38 L 201,43" stroke="${t.amber}" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 201,34 V 43 H 210" stroke="${t.amber}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>
      <path d="M 206,58 A 18,18 0 0 0 238,58 L 243,53" stroke="${t.green}" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 243,62 V 53 H 234" stroke="${t.green}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="222" cy="48" r="5" fill="${t.green}"/>
      <text x="220" y="83" text-anchor="middle" fill="${t.greenText}" font-family="${c.sans}" font-size="10.5" font-weight="650">${cards[5].m2}</text>
    `,
  ];

  const colXs = [28, 390, 752];
  const rowYs = [28, 321];

  const cardNodes = cards
    .map((card, i) => {
      const cx = colXs[i % 3];
      const cy = rowYs[Math.floor(i / 3)];
      return `
  <g transform="translate(${cx}, ${cy})" filter="url(#${p}-sh)">
    <rect width="340" height="271" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
    <text x="20" y="29" fill="${tagColors[i]}" font-family="${c.sans}" font-size="11.5" font-weight="700" letter-spacing="0.5">${card.tag}</text>
    <g transform="translate(20, 42)">
      <rect width="300" height="110" rx="14" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1"/>
      ${illustrations[i]}
    </g>
    <text x="20" y="182" fill="${t.textPrimary}" font-family="${c.sans}" font-size="17.5" font-weight="700">${card.title}</text>
    <text x="20" y="210" fill="${t.textSecondary}" font-family="${c.sans}" font-size="${bodySize}" font-weight="500">${card.line1}</text>
    <text x="20" y="233" fill="${t.textSecondary}" font-family="${c.sans}" font-size="${bodySize}" font-weight="500">${card.line2}</text>
  </g>`;
    })
    .join("\n");

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 620" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <pattern id="${p}-grid" width="24" height="24" patternUnits="userSpaceOnUse">
      <circle cx="2" cy="2" r="0.9" fill="${t.gridDot}" fill-opacity="${t.gridOpacity}"/>
    </pattern>
    <filter id="${p}-sh" x="-10%" y="-15%" width="120%" height="140%">
      <feDropShadow dx="0" dy="8" stdDeviation="12" flood-color="${t.shadowColor}" flood-opacity="${t.shadowOpacity}"/>
    </filter>
    <clipPath id="${p}-clip">
      <rect x="0.5" y="0.5" width="1119" height="619" rx="26"/>
    </clipPath>
  </defs>

  <g clip-path="url(#${p}-clip)">
    <rect width="1120" height="620" fill="url(#${p}-bg)"/>
    <rect width="1120" height="620" fill="url(#${p}-grid)"/>
    ${cardNodes}
  </g>
  <rect x="0.5" y="0.5" width="1119" height="619" rx="26" stroke="${t.border}" stroke-width="1"/>
</svg>`;
}

/** 4. 双窗界面与品牌图标陈列图（1120x544） */
function buildUiShowcase(lang, mode, version, squirclePath) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-ui-${lang}-${t.id}`;

  // 托盘保留独立的经典配色，与工作区共用的主题只在这里局部覆盖。
  const tray = mode === "dark" ? {
    ...t,
    surfaceWin: "#0E1015",
    surfaceWinCard: "#191D26",
    surfaceWinInset: "#13171F",
    surfaceControl: "#1F2430",
    textTertiary: "#B2B2BC",
    border: "#292D35",
    borderStrong: "#353840",
    mslVolPrimary: "#0070E8",
  } : { ...t, textSecondary: "#3A3A40", textTertiary: "#43434A" };

  // 居中计算右窗顶部第二版下划线导航
  const tabGap = 6;
  const totalTabsW = c.ui.wsTabs.reduce((acc, item) => acc + item.w, 0) + tabGap * (c.ui.wsTabs.length - 1);
  const navX = Math.round((686 - totalTabsW) / 2);
  let curTabX = navX;
  const navTabNodes = c.ui.wsTabs.map((tab) => {
    const tx = curTabX;
    curTabX += tab.w + tabGap;
    const activeInk = tab.active
      ? `<rect x="${tx + 10}" y="43.5" width="${tab.w - 20}" height="2.5" rx="1.25" fill="${t.accent}"/>`
      : "";
    const btDot = tab.btDot
      ? `<circle cx="${tx + tab.w - 6}" cy="16.5" r="3" fill="${t.green}"/>`
      : "";
    return `
      <text x="${tx + tab.w / 2}" y="27" text-anchor="middle" fill="${tab.active ? t.textPrimary : t.textSecondary}" font-family="${c.sans}" font-size="11.5" font-weight="${tab.active ? "650" : "550"}">${tab.label}</text>
      ${btDot}
      ${activeInk}`;
  });

  const tag1W = lang === "en" ? 56 : 64;
  const tag2W = lang === "en" ? 106 : 100;
  const tag3W = lang === "en" ? 58 : 62;
  const tag4W = lang === "en" ? 60 : 62;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 544" fill="none">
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
    <clipPath id="${p}-half-l">
      <rect x="0" y="0" width="256" height="512"/>
    </clipPath>
    <clipPath id="${p}-half-r">
      <rect x="256" y="0" width="256" height="512"/>
    </clipPath>
    <filter id="${p}-winsh" x="-12%" y="-12%" width="124%" height="130%">
      <feDropShadow dx="0" dy="14" stdDeviation="16" flood-color="${t.shadowColor}" flood-opacity="${mode === "dark" ? "0.52" : "0.12"}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="543" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 左窗：托盘音量浮窗默认状态（平铺在线设备卡 + 下挂分路推子 + 三钮底栏） -->
  <g transform="translate(30, 24)" filter="url(#${p}-winsh)">
    <rect width="352" height="376" rx="14" fill="${tray.surfaceWin}" stroke="${tray.borderStrong}" stroke-width="1.2"/>

    <!-- 顶部极简状态摘要栏 -->
    <g transform="translate(14, 13)">
      ${renderSquircleMark(squirclePath, p, 0, 1, 0.032)}
      <text x="24" y="13.5" fill="${tray.textSecondary}" font-family="${c.sans}" font-size="11.5" font-weight="600">${c.ui.popStatus}</text>
      <circle cx="310" cy="9.5" r="3" fill="${tray.green}"/>
      <path d="M 317,5.5 L 321.5,9.5 L 317,13.5 M 319.2,4 V 15" stroke="${tray.greenText}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 设备分组卡片 1（默认设备，左侧 3px 品牌蓝竖条 + 2 条下挂应用分路推子） -->
    <g transform="translate(12, 40)">
      <rect width="328" height="182" rx="12" fill="${tray.surfaceWinCard}" stroke="${tray.border}" stroke-width="1.1"/>
      <rect x="0" y="9" width="3" height="164" rx="1.5" fill="${tray.accent}"/>

      <!-- 设备头 -->
      <rect x="12" y="10" width="28" height="28" rx="8" fill="${tray.accentSoft}"/>
      <rect x="21" y="16" width="10" height="16" rx="2.4" stroke="${tray.accentText}" stroke-width="1.5"/>
      <circle cx="26" cy="27" r="2.2" stroke="${tray.accentText}" stroke-width="1.3"/>
      <text x="48" y="22" fill="${tray.textPrimary}" font-family="${c.sans}" font-size="12" font-weight="650">${c.ui.popDev1}</text>
      <text x="48" y="36" fill="${tray.textTertiary}" font-family="${MONO_FONT}" font-size="10">${c.ui.popDev1Sub}</text>

      <rect x="${lang === "en" ? 236 : 248}" y="14" width="${lang === "en" ? 56 : 44}" height="20" rx="10" fill="${tray.accentSoft}"/>
      <text x="${lang === "en" ? 264 : 270}" y="27.5" text-anchor="middle" fill="${tray.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="650">${c.ui.popDefaultChip}</text>
      <polyline points="303 26 307 22 311 26" stroke="${tray.textTertiary}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>

      <!-- 设备主音量条（纯蓝色填充与实时电平） -->
      <rect x="12" y="48" width="22" height="20" rx="6" fill="${tray.surfaceWinInset}"/>
      <path d="M 18,56 H 21 L 24.5,53 V 63 L 21,60 H 18 Z" stroke="${tray.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <rect x="42" y="55" width="234" height="6" rx="3" fill="${tray.trackBg}"/>
      <rect x="42" y="55" width="182" height="6" rx="3" fill="${tray.mslVolPrimary}"/>
      <rect x="42" y="55" width="132" height="6" rx="3" fill="${tray.mslVolLevel}" fill-opacity="0.58"/>
      <circle cx="224" cy="58" r="5.5" fill="#FFFFFF" stroke="${tray.mslVolPrimary}" stroke-width="1.8"/>
      <text x="316" y="62" text-anchor="end" fill="${tray.textPrimary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">78%</text>

      <line x1="12" y1="78" x2="316" y2="78" stroke="${tray.border}" stroke-opacity="0.8"/>

      <!-- 下挂应用 1：Spotify -->
      <g transform="translate(12, 86)">
        <circle cx="12" cy="18" r="11" fill="#1DB954"/>
        <path d="M 7,16 Q 12,13.5 17,16.5 M 8,19 Q 12,17.5 16,19.8" stroke="#FFFFFF" stroke-width="1.5" stroke-linecap="round"/>
        <circle cx="20" cy="26" r="3" fill="${tray.green}" stroke="${tray.surfaceWinCard}" stroke-width="1.2"/>
        <path d="M 33,16 H 35.5 L 38.5,13.5 V 22.5 L 35.5,20 H 33 Z" stroke="${tray.textTertiary}" stroke-width="1.35" stroke-linejoin="round"/>
        <text x="49" y="13" fill="${tray.textSecondary}" font-family="${c.sans}" font-size="10.5" font-weight="600">Spotify</text>
        <rect x="49" y="21" width="217" height="5" rx="2.5" fill="${tray.trackBg}"/>
        <rect x="49" y="21" width="178" height="5" rx="2.5" fill="${tray.mslVolApp}"/>
        <circle cx="227" cy="23.5" r="4.5" fill="#FFFFFF" stroke="${tray.borderStrong}"/>
        <text x="304" y="27" text-anchor="end" fill="${tray.textSecondary}" font-family="${MONO_FONT}" font-size="10.5" font-weight="600">82%</text>
      </g>

      <!-- 下挂应用 2：Discord -->
      <g transform="translate(12, 132)">
        <circle cx="12" cy="18" r="11" fill="#5865F2"/>
        <circle cx="9" cy="18" r="1.8" fill="#FFFFFF"/>
        <circle cx="15" cy="18" r="1.8" fill="#FFFFFF"/>
        <circle cx="20" cy="26" r="3" fill="${tray.green}" stroke="${tray.surfaceWinCard}" stroke-width="1.2"/>
        <path d="M 33,16 H 35.5 L 38.5,13.5 V 22.5 L 35.5,20 H 33 Z" stroke="${tray.textTertiary}" stroke-width="1.35" stroke-linejoin="round"/>
        <text x="49" y="13" fill="${tray.textSecondary}" font-family="${c.sans}" font-size="10.5" font-weight="600">Discord</text>
        <rect x="49" y="21" width="217" height="5" rx="2.5" fill="${tray.trackBg}"/>
        <rect x="49" y="21" width="195" height="5" rx="2.5" fill="${tray.mslVolApp}"/>
        <circle cx="244" cy="23.5" r="4.5" fill="#FFFFFF" stroke="${tray.borderStrong}"/>
        <text x="304" y="27" text-anchor="end" fill="${tray.textSecondary}" font-family="${MONO_FONT}" font-size="10.5" font-weight="600">90%</text>
      </g>
    </g>

    <!-- 设备分组卡片 2（次级在线物理输出，可折叠/设为默认） -->
    <g transform="translate(12, 230)">
      <rect width="328" height="90" rx="12" fill="${tray.surfaceWinCard}" stroke="${tray.border}" stroke-width="1.1"/>
      <rect x="12" y="10" width="28" height="28" rx="8" fill="${tray.surfaceWinInset}"/>
      <path d="M 20,25 V 23 A 6,6 0 0 1 32,23 V 25" stroke="${tray.textSecondary}" stroke-width="1.5" stroke-linecap="round"/>
      <rect x="19" y="24" width="3" height="5" rx="1.5" fill="${tray.textSecondary}"/>
      <rect x="30" y="24" width="3" height="5" rx="1.5" fill="${tray.textSecondary}"/>
      <text x="48" y="22" fill="${tray.textPrimary}" font-family="${c.sans}" font-size="12" font-weight="650">${c.ui.popDev2}</text>
      <text x="48" y="36" fill="${tray.textTertiary}" font-family="${MONO_FONT}" font-size="10">${c.ui.popDev2Sub}</text>

      <polyline points="303 22 307 26 311 22" stroke="${tray.textTertiary}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>

      <rect x="12" y="48" width="22" height="20" rx="6" fill="${tray.surfaceWinInset}"/>
      <path d="M 18,56 H 21 L 24.5,53 V 63 L 21,60 H 18 Z" stroke="${tray.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <rect x="42" y="55" width="234" height="6" rx="3" fill="${tray.trackBg}"/>
      <rect x="42" y="55" width="150" height="6" rx="3" fill="${tray.mslVolSecondary}"/>
      <circle cx="192" cy="58" r="5.5" fill="#FFFFFF" stroke="${tray.mslVolSecondary}" stroke-width="1.6"/>
      <text x="316" y="62" text-anchor="end" fill="${tray.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">64%</text>

      <text x="14" y="82" fill="${tray.textTertiary}" font-family="${c.sans}" font-size="10">${c.ui.popCollapsedHint}</text>
    </g>

    <!-- 底栏三钮：一键闭麦 + 设置 + 多媒体控制 [4] -->
    <line x1="12" y1="327" x2="340" y2="327" stroke="${tray.border}" stroke-opacity="0.7"/>

    <rect x="12" y="334" width="36" height="32" rx="9" fill="${tray.surfaceControl}" stroke="${tray.border}"/>
    <rect x="27.5" y="342" width="5" height="9" rx="2.5" stroke="${tray.greenText}" stroke-width="1.5"/>
    <path d="M 25.5,348 A 4.5,4.5 0 0 0 34.5,348 M 30,352.5 V 356" stroke="${tray.greenText}" stroke-width="1.5" stroke-linecap="round"/>

    <rect x="56" y="334" width="108" height="32" rx="9" fill="${tray.surfaceControl}" stroke="${tray.border}"/>
    <text x="110" y="354" text-anchor="middle" fill="${tray.textPrimary}" font-family="${c.sans}" font-size="12" font-weight="600">${c.ui.popSettings}</text>

    <rect x="172" y="334" width="168" height="32" rx="9" fill="${tray.accentSoft}" stroke="${tray.borderAccent}" stroke-width="1"/>
    <text x="242" y="354" text-anchor="middle" fill="${tray.accentText}" font-family="${c.sans}" font-size="12" font-weight="650">${c.ui.popApps}</text>
    <rect x="308" y="341" width="22" height="18" rx="9" fill="${tray.accentSolid}"/>
    <text x="319" y="353.5" text-anchor="middle" fill="#FFFFFF" font-family="${MONO_FONT}" font-size="10.5" font-weight="700">4</text>
  </g>

  <!-- 右窗： WorkspaceWindow.svelte + AppAudioPanel.svelte（四大页签 + 场景方案 + 四态应用胶囊） -->
  <g transform="translate(404, 24)" filter="url(#${p}-winsh)">
    <rect width="686" height="376" rx="14" fill="${t.surfaceWin}" stroke="${t.borderStrong}" stroke-width="1.2"/>

    <!-- 三栏对称顶栏 -->
    <line x1="0" y1="46" x2="686" y2="46" stroke="${t.border}"/>
    <g transform="translate(16, 12)">
      ${renderSquircleMark(squirclePath, p, 0, 1, 0.04)}
      <text x="28" y="16" fill="${t.textPrimary}" font-family="${SANS_EN}" font-size="14" font-weight="700">Submixr</text>
    </g>

    <!-- 居中四段下划线导航（含设备管理与蓝牙接收） -->
    ${navTabNodes.join("\n")}

    <!-- 右上角主题切换 / 最小化 / 关闭 -->
    <circle cx="614" cy="23" r="5" stroke="${t.textTertiary}" stroke-width="1.4"/>
    <line x1="635" y1="23" x2="645" y2="23" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round"/>
    <path d="M 660,18 L 669,27 M 669,18 L 660,27" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round"/>

    <!-- 工具栏：搜索框（内嵌计数） + 场景方案 + 列表/网格 + 刷新 -->
    <rect x="16" y="56" width="268" height="30" rx="8" fill="${t.surfaceControl}" stroke="${t.border}"/>
    <circle cx="31" cy="70" r="4.3" stroke="${t.textTertiary}" stroke-width="1.4"/>
    <line x1="34.2" y1="73.5" x2="37.5" y2="76.8" stroke="${t.textTertiary}" stroke-width="1.4" stroke-linecap="round"/>
    <text x="44" y="75" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsSearch}</text>
    <text x="274" y="75" text-anchor="end" fill="${t.textMuted}" font-family="${c.sans}" font-size="10.5">${c.ui.wsCount}</text>

    <rect x="378" y="56" width="106" height="30" rx="8" fill="${t.surfaceControl}" stroke="${t.border}"/>
    <path d="M 390,69 L 396,66 L 402,69 L 396,72 Z M 390,73 L 396,76 L 402,73" stroke="${t.textSecondary}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
    <text x="435" y="75" text-anchor="middle" fill="${t.textPrimary}" font-family="${c.sans}" font-size="11.5" font-weight="600">${c.ui.wsScenes}</text>
    <polyline points="468 69 472 73 476 69" stroke="${t.textTertiary}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>

    <rect x="492" y="56" width="138" height="30" rx="8" fill="${t.surfaceWinInset}" stroke="${t.border}"/>
    <rect x="495" y="59" width="66" height="24" rx="6" fill="${t.segActiveBg}" stroke="${t.segActiveBorder}"/>
    <text x="528" y="75" text-anchor="middle" fill="${t.segActiveText}" font-family="${c.sans}" font-size="11.5" font-weight="650">${c.ui.wsList}</text>
    <text x="594" y="75" text-anchor="middle" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5" font-weight="550">${c.ui.wsGrid}</text>

    <rect x="638" y="56" width="32" height="30" rx="8" fill="${t.surfaceControl}" stroke="${t.border}"/>
    <path d="M 659,69 A 5,5 0 1 0 658,74" stroke="${t.textSecondary}" stroke-width="1.5" stroke-linecap="round"/>

    <!-- 4 行全宽应用胶囊（还原 AppAudioItem.svelte 最新胶囊布局） -->
    <!-- 行 1：Spotify（多设备同播） -->
    <g transform="translate(16, 98)">
      <rect width="654" height="58" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="28" cy="29" r="15" fill="#1DB954"/>
      <path d="M 21,26 Q 28,23 35,27 M 22,30 Q 28,28 33,31 M 23,34 Q 28,32 32,34" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round"/>
      <circle cx="39" cy="40" r="4" fill="${t.green}" stroke="${t.surfaceWinCard}" stroke-width="1.5"/>
      <text x="54" y="23" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">Spotify</text>
      <rect x="54" y="30" width="${tag1W}" height="18" rx="9" fill="${t.accentSoft}"/>
      <text x="${54 + tag1W / 2}" y="42.5" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="650">${c.ui.wsApp1Tag}</text>
      <text x="${62 + tag1W}" y="42.5" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsApp1Dev}</text>

      <rect x="434" y="17" width="24" height="24" rx="7" fill="${t.surfaceWinInset}"/>
      <path d="M 441,26 H 444 L 448,23 V 33 L 444,30 H 441 Z" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <rect x="466" y="26" width="114" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="466" y="26" width="88" height="6" rx="3" fill="${t.mslVolPrimary}"/>
      <rect x="466" y="26" width="64" height="6" rx="3" fill="${t.mslVolLevel}" fill-opacity="0.55"/>
      <circle cx="554" cy="29" r="5.5" fill="#FFFFFF" stroke="${t.mslVolPrimary}" stroke-width="1.6"/>
      <text x="614" y="33" text-anchor="end" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">78%</text>
      <circle cx="626" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="630.5" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="635" cy="29" r="1.2" fill="${t.textTertiary}"/>
      <polyline points="643 25 647 29 643 33" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 行 2：Discord（断连降级自愈） -->
    <g transform="translate(16, 164)">
      <rect width="654" height="58" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="28" cy="29" r="15" fill="#5865F2"/>
      <circle cx="24" cy="29" r="2.2" fill="#FFFFFF"/>
      <circle cx="32" cy="29" r="2.2" fill="#FFFFFF"/>
      <circle cx="39" cy="40" r="4" fill="${t.green}" stroke="${t.surfaceWinCard}" stroke-width="1.5"/>
      <text x="54" y="23" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">Discord</text>
      <rect x="54" y="30" width="${tag2W}" height="18" rx="9" fill="${t.amberSoft}"/>
      <text x="${54 + tag2W / 2}" y="42.5" text-anchor="middle" fill="${t.amberText}" font-family="${c.sans}" font-size="10.5" font-weight="650">${c.ui.wsApp2Tag}</text>
      <text x="${62 + tag2W}" y="42.5" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsApp2Dev}</text>

      <rect x="434" y="17" width="24" height="24" rx="7" fill="${t.surfaceWinInset}"/>
      <path d="M 441,26 H 444 L 448,23 V 33 L 444,30 H 441 Z" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <rect x="466" y="26" width="114" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="466" y="26" width="102" height="6" rx="3" fill="${t.mslVolPrimary}"/>
      <circle cx="568" cy="29" r="5.5" fill="#FFFFFF" stroke="${t.mslVolPrimary}" stroke-width="1.6"/>
      <text x="614" y="33" text-anchor="end" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">92%</text>
      <circle cx="626" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="630.5" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="635" cy="29" r="1.2" fill="${t.textTertiary}"/>
      <polyline points="643 25 647 29 643 33" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 行 3：Microsoft Edge（待机静音常驻可控） -->
    <g transform="translate(16, 230)">
      <rect width="654" height="58" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <circle cx="28" cy="29" r="15" fill="#0078D4"/>
      <circle cx="28" cy="29" r="6" stroke="#FFFFFF" stroke-width="1.8"/>
      <text x="54" y="23" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">Microsoft Edge</text>
      <circle cx="168" cy="19" r="2.6" fill="${t.textMuted}"/>
      <text x="175" y="22.5" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5">${c.ui.wsApp3Idle}</text>
      <rect x="54" y="30" width="${tag3W}" height="18" rx="9" fill="${t.surfaceWinInset}"/>
      <text x="${54 + tag3W / 2}" y="42.5" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.wsApp3Tag}</text>
      <text x="${62 + tag3W}" y="42.5" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsApp3Dev}</text>

      <rect x="434" y="17" width="24" height="24" rx="7" fill="${t.redSoft}"/>
      <path d="M 441,26 H 444 L 448,23 V 33 L 444,30 H 441 Z" stroke="${t.redText}" stroke-width="1.4" stroke-linejoin="round"/>
      <path d="M 450.5,26 L 454,30 M 454,26 L 450.5,30" stroke="${t.redText}" stroke-width="1.4" stroke-linecap="round"/>
      <rect x="466" y="26" width="114" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="466" y="26" width="74" height="6" rx="3" fill="${t.mslVolMuted}"/>
      <circle cx="540" cy="29" r="5.5" fill="#FFFFFF" stroke="${t.borderStrong}"/>
      <text x="614" y="33" text-anchor="end" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.wsApp3Muted}</text>
      <circle cx="626" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="630.5" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="635" cy="29" r="1.2" fill="${t.textTertiary}"/>
      <polyline points="643 25 647 29 643 33" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
    </g>

    <!-- 行 4：蓝牙 A2DP 音源接收 -->
    <g transform="translate(16, 296)">
      <rect width="654" height="58" rx="14" fill="${t.surfaceWinCard}" stroke="${t.border}"/>
      <rect x="13" y="14" width="30" height="30" rx="9" fill="${t.accentSoft}"/>
      <path d="M 24,22 L 32,29 L 24,36 M 28,19 V 39 L 33,34 L 23,24" stroke="${t.accentText}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="39" cy="40" r="4" fill="${t.green}" stroke="${t.surfaceWinCard}" stroke-width="1.5"/>
      <text x="54" y="23" fill="${t.textPrimary}" font-family="${c.sans}" font-size="13" font-weight="650">${c.ui.wsApp4Name}</text>
      <rect x="54" y="30" width="${tag4W}" height="18" rx="9" fill="${t.accentSoft}"/>
      <text x="${54 + tag4W / 2}" y="42.5" text-anchor="middle" fill="${t.accentText}" font-family="${c.sans}" font-size="10.5" font-weight="650">${c.ui.wsApp4Tag}</text>
      <text x="${62 + tag4W}" y="42.5" fill="${t.textSecondary}" font-family="${c.sans}" font-size="11.5">${c.ui.wsApp4Dev}</text>

      <rect x="434" y="17" width="24" height="24" rx="7" fill="${t.surfaceWinInset}"/>
      <path d="M 441,26 H 444 L 448,23 V 33 L 444,30 H 441 Z" stroke="${t.textSecondary}" stroke-width="1.4" stroke-linejoin="round"/>
      <rect x="466" y="26" width="114" height="6" rx="3" fill="${t.trackBg}"/>
      <rect x="466" y="26" width="96" height="6" rx="3" fill="${t.mslVolPrimary}"/>
      <circle cx="562" cy="29" r="5.5" fill="#FFFFFF" stroke="${t.mslVolPrimary}" stroke-width="1.6"/>
      <text x="614" y="33" text-anchor="end" fill="${t.textSecondary}" font-family="${MONO_FONT}" font-size="11.5" font-weight="600">84%</text>
      <circle cx="626" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="630.5" cy="29" r="1.2" fill="${t.textTertiary}"/><circle cx="635" cy="29" r="1.2" fill="${t.textTertiary}"/>
      <polyline points="643 25 647 29 643 33" stroke="${t.textTertiary}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
    </g>
  </g>

  <!-- 底部资产条：四选一应用图标（自动跟随 + 三款主标） + 四态系统托盘 -->
  <rect x="30" y="420" width="518" height="100" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
  <text x="50" y="458" fill="${t.textPrimary}" font-family="${c.sans}" font-size="15" font-weight="700">${c.ui.iconsTitle}</text>
  <text x="50" y="482" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12">${c.ui.iconsSub}</text>
  <g transform="translate(294, 437)">
    <g transform="scale(0.092)">
      <g clip-path="url(#${p}-half-l)">
        <path d="${squirclePath}" fill="url(#${p}-obs)" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="6"/>
        <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5E5CE6" stroke-width="58" stroke-linecap="round"/>
        <path d="M 138,256 C 234,256 244,166 368,166" stroke="#5AC8FA" stroke-width="58" stroke-linecap="round"/>
      </g>
      <g clip-path="url(#${p}-half-r)">
        <path d="${squirclePath}" fill="url(#${p}-por)" stroke="#CBD5E1" stroke-width="8"/>
        <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5856D6" stroke-opacity="0.72" stroke-width="58" stroke-linecap="round"/>
        <path d="M 138,256 C 234,256 244,166 368,166" stroke="#007AFF" stroke-width="58" stroke-linecap="round"/>
        <circle cx="368" cy="256" r="29" fill="#007AFF"/>
      </g>
    </g>
    <text x="23.5" y="67" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.iconLabels[0]}</text>
  </g>
  <g transform="translate(354, 437)">
    ${renderSquircleMark(squirclePath, p, 0, 0, 0.092)}
    <text x="23.5" y="67" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.iconLabels[1]}</text>
  </g>
  <g transform="translate(414, 437)">
    <g transform="scale(0.092)">
      <path d="${squirclePath}" fill="url(#${p}-obs)" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="6"/>
      <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5E5CE6" stroke-width="58" stroke-linecap="round"/>
      <path d="M 138,256 C 234,256 244,166 368,166" stroke="#5AC8FA" stroke-width="58" stroke-linecap="round"/>
      <circle cx="368" cy="256" r="29" fill="#9CE2FF"/>
    </g>
    <text x="23.5" y="67" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.iconLabels[2]}</text>
  </g>
  <g transform="translate(474, 437)">
    <g transform="scale(0.092)">
      <path d="${squirclePath}" fill="url(#${p}-por)" stroke="#CBD5E1" stroke-width="8"/>
      <path d="M 138,256 C 234,256 244,346 368,346" stroke="#5856D6" stroke-opacity="0.72" stroke-width="58" stroke-linecap="round"/>
      <path d="M 138,256 C 234,256 244,166 368,166" stroke="#007AFF" stroke-width="58" stroke-linecap="round"/>
      <circle cx="368" cy="256" r="29" fill="#007AFF"/>
    </g>
    <text x="23.5" y="67" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="10.5" font-weight="600">${c.ui.iconLabels[3]}</text>
  </g>

  <rect x="572" y="420" width="518" height="100" rx="20" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
  <text x="594" y="458" fill="${t.textPrimary}" font-family="${c.sans}" font-size="15" font-weight="700">${c.ui.trayTitle}</text>
  <text x="594" y="482" fill="${t.textTertiary}" font-family="${c.sans}" font-size="12.5">${c.ui.traySub}</text>

  <g transform="translate(838, 433)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.textPrimary}" stroke-opacity="0.48" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="1.7" fill="${t.textPrimary}"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.textTertiary}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[0]}</text>
  </g>
  <g transform="translate(900, 433)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.accentSoft}" stroke="${t.borderAccent}"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.accent}" stroke-opacity="0.65" stroke-width="2.6" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.accent}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="2.2" fill="${t.green}"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.greenText}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[1]}</text>
  </g>
  <g transform="translate(962, 433)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.surfaceSoft}" stroke="${t.border}"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 19,18" stroke="${t.textPrimary}" stroke-opacity="0.28" stroke-width="2.5" stroke-linecap="round"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-opacity="0.45" stroke-width="2.5" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="1.5" fill="${t.textPrimary}" fill-opacity="0.35"/>
      <path d="M 4.5,4.5 L 19.5,19.5" stroke="${t.red}" stroke-width="2.2" stroke-linecap="round"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.redText}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[2]}</text>
  </g>
  <g transform="translate(1024, 433)">
    <rect x="0" y="0" width="52" height="50" rx="12" fill="${t.amberSoft}" stroke="${t.amber}" stroke-opacity="0.5"/>
    <g transform="translate(14, 13)">
      <path d="M 3.5,12 C 9.5,12 10.5,18 18.5,18" stroke="${t.textPrimary}" stroke-opacity="0.4" stroke-width="2.5" stroke-linecap="round" stroke-dasharray="2.5 3.5"/>
      <path d="M 3.5,12 C 9.5,12 10.5,6 19,6" stroke="${t.textPrimary}" stroke-width="2.6" stroke-linecap="round"/>
      <circle cx="19" cy="12" r="2.2" fill="${t.amber}"/>
    </g>
    <text x="26" y="72" text-anchor="middle" fill="${t.amberText}" font-family="${c.sans}" font-size="11" font-weight="600">${c.ui.trayLabels[3]}</text>
  </g>
</svg>`;
}

/** 5. 浓缩大字版三层许可工程架构图（1120x446） */
function buildArchitecture(lang, mode, version) {
  const t = getTheme(mode);
  const c = copy(lang, version);
  const p = `smx-ar-${lang}-${t.id}`;
  const crateColors = [t.accentText, t.indigoText, t.greenText];
  const subFont = lang === "en" ? 13 : 13.5;

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 446" fill="none">
  <defs>
    <linearGradient id="${p}-bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="${t.bg0}"/>
      <stop offset="100%" stop-color="${t.bg1}"/>
    </linearGradient>
    <filter id="${p}-sh" x="-10%" y="-15%" width="120%" height="140%">
      <feDropShadow dx="0" dy="6" stdDeviation="10" flood-color="${t.shadowColor}" flood-opacity="${t.shadowOpacity}"/>
    </filter>
  </defs>

  <rect x="0.5" y="0.5" width="1119" height="445" rx="26" fill="url(#${p}-bg)" stroke="${t.border}" stroke-width="1"/>

  <!-- 顶层：桌面宿主与双色界面 -->
  <g transform="translate(34, 26)" filter="url(#${p}-sh)">
    <rect width="1052" height="96" rx="18" fill="${t.surfaceCard}" stroke="${t.borderAccent}" stroke-width="1.4"/>
    <rect x="20" y="18" width="196" height="60" rx="12" fill="${t.accentSoft}"/>
    <text x="118" y="44" text-anchor="middle" fill="${t.accentText}" font-family="${MONO_FONT}" font-size="15.5" font-weight="700">apps/desktop</text>
    <text x="118" y="66" text-anchor="middle" fill="${t.textSecondary}" font-family="${c.sans}" font-size="12" font-weight="650">${c.arch.topLic}</text>

    <text x="240" y="43" fill="${t.textPrimary}" font-family="${c.sans}" font-size="19" font-weight="700">${c.arch.topTitle}</text>
    <text x="240" y="71" fill="${t.textSecondary}" font-family="${c.sans}" font-size="${lang === "en" ? "13.5" : "14.5"}" font-weight="500">${c.arch.topSub}</text>
  </g>

  <path d="M 200,122 V 154 M 560,122 V 154 M 920,122 V 154" stroke="${t.accent}" stroke-width="2.2" stroke-dasharray="4 4"/>
  <circle cx="200" cy="152" r="4" fill="${t.accent}"/>
  <circle cx="560" cy="152" r="4" fill="${t.indigo}"/>
  <circle cx="920" cy="152" r="4" fill="${t.green}"/>

  <!-- 中层：三大核心引擎 Crate（Apache-2.0） -->
  <g transform="translate(34, 154)" filter="url(#${p}-sh)">
    ${c.arch.crates
      .map((cr, idx) => {
        const cx = idx * 360;
        return `
      <rect x="${cx}" y="0" width="332" height="134" rx="18" fill="${t.surfaceCard}" stroke="${t.border}" stroke-width="1.2"/>
      <text x="${cx + 20}" y="32" fill="${crateColors[idx]}" font-family="${MONO_FONT}" font-size="14.5" font-weight="700">${cr.path}</text>
      <rect x="${cx + 230}" y="15" width="84" height="23" rx="11.5" fill="${t.greenSoft}"/>
      <text x="${cx + 272}" y="30.5" text-anchor="middle" fill="${t.greenText}" font-family="${c.sans}" font-size="11.5" font-weight="650">${cr.lic}</text>
      <text x="${cx + 20}" y="64" fill="${t.textPrimary}" font-family="${c.sans}" font-size="16" font-weight="700">${cr.title}</text>
      <text x="${cx + 20}" y="90" fill="${t.textSecondary}" font-family="${c.sans}" font-size="${subFont}" font-weight="500">${cr.sub1}</text>
      <text x="${cx + 20}" y="114" fill="${t.textTertiary}" font-family="${c.sans}" font-size="${subFont}" font-weight="500">${cr.sub2}</text>`;
      })
      .join("")}
  </g>

  <path d="M 920,288 V 320" stroke="${t.amber}" stroke-width="2.2" stroke-dasharray="4 4"/>
  <circle cx="920" cy="318" r="4" fill="${t.amber}"/>

  <!-- 底层：驱动与现代安装分发 -->
  <g transform="translate(34, 320)" filter="url(#${p}-sh)">
    <rect width="1052" height="98" rx="18" fill="${t.surfaceSoft}" stroke="${t.border}" stroke-width="1.2"/>
    <rect x="20" y="19" width="196" height="60" rx="12" fill="${t.amberSoft}"/>
    <text x="118" y="45" text-anchor="middle" fill="${t.amberText}" font-family="${MONO_FONT}" font-size="15.5" font-weight="700">installer/driver</text>
    <text x="118" y="67" text-anchor="middle" fill="${t.textSecondary}" font-family="${c.sans}" font-size="12" font-weight="650">${c.arch.botLic}</text>

    <text x="240" y="45" fill="${t.textPrimary}" font-family="${c.sans}" font-size="18.5" font-weight="700">${c.arch.botTitle}</text>
    <text x="240" y="73" fill="${t.textSecondary}" font-family="${c.sans}" font-size="${lang === "en" ? "13.5" : "14.5"}" font-weight="500">${c.arch.botSub}</text>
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
