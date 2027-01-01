<div align="center">

<p>
  <strong>简体中文</strong> &nbsp;|&nbsp;
  <a href="README.en.md">English</a> &nbsp;|&nbsp;
  <a href="#%E6%A0%B8%E5%BF%83%E7%89%B9%E6%80%A7">核心特性</a> &nbsp;|&nbsp;
  <a href="#%E5%AE%9E%E6%9C%BA%E7%95%8C%E9%9D%A2%E9%A2%84%E8%A7%88">界面预览</a> &nbsp;|&nbsp;
  <a href="#%E4%B8%8B%E8%BD%BD%E4%B8%8E%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B">下载安装</a> &nbsp;|&nbsp;
  <a href="#%E5%B7%A5%E7%A8%8B%E6%9E%B6%E6%9E%84%E4%B8%8E%E5%BC%80%E6%BA%90%E8%AE%B8%E5%8F%AF">架构与许可</a> &nbsp;|&nbsp;
  <a href="#%E5%B8%B8%E8%A7%81%E9%97%AE%E9%A2%98">常见问题</a> &nbsp;|&nbsp;
  <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers">点亮 Star</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/hero-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/hero-banner-light.svg">
  <img alt="Submixr v0.5.2 - 同一路声音，同时流向多台设备" src="docs/brand/readme/zh/hero-banner-light.svg" width="100%">
</picture>

<p>
  <a href="https://github.com/SnowCrescenter-tech/submixr/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/SnowCrescenter-tech/submixr?style=flat-square&color=0066D6&labelColor=161B25&label=Release"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/actions/workflows/ci.yml"><img alt="CI 门禁状态" src="https://img.shields.io/github/actions/workflow/status/SnowCrescenter-tech/submixr/ci.yml?branch=main&style=flat-square&labelColor=161B25&label=CI"></a>
  <a href="#%E4%B8%8B%E8%BD%BD%E4%B8%8E%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B"><img alt="支持平台" src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-007AFF?style=flat-square&labelColor=161B25"></a>
  <a href="#%E4%B8%8B%E8%BD%BD%E4%B8%8E%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B"><img alt="安装包体积" src="https://img.shields.io/badge/Installer-4.81%20MB-28B84C?style=flat-square&labelColor=161B25"></a>
  <a href="#%E5%B7%A5%E7%A8%8B%E6%9E%B6%E6%9E%84%E4%B8%8E%E5%BC%80%E6%BA%90%E8%AE%B8%E5%8F%AF"><img alt="开源许可" src="https://img.shields.io/github/license/SnowCrescenter-tech/submixr?style=flat-square&color=4F4CE0&labelColor=161B25&label=License"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers"><img alt="GitHub Stars" src="https://img.shields.io/github/stars/SnowCrescenter-tech/submixr?style=flat-square&color=FF9F0A&labelColor=161B25&label=Stars"></a>
</p>

<p>
  <strong>面向 Windows 10/11 的零学习成本应用级多设备音频分流与混音桌面软件。</strong><br>
  由 <code>Rust</code> + <code>WASAPI</code> + <code>USB/IP UAC 1.0</code> + <code>Tauri v2</code> + <code>Svelte 5</code> 驱动，<br>
  让任意一款应用同时同步输出至多副耳机、桌面音箱与直播虚拟声卡，安装包仅 <strong>4.81 MB</strong>。
</p>

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg">
  <img alt="" src="docs/brand/readme/divider-light.svg" width="100%">
</picture>

## 为什么需要 Submixr？

Windows 桌面音频路由长期处于两个极端：系统自带音量合成器**每个应用只能绑定一台输出设备**；而传统虚拟调音台则要求用户理解复杂的总线矩阵（`A1/A2/B1/B2`），并伴随着闭源驱动、繁琐连线与常驻高占用。

Submixr 以 **“谐波分流（Harmonic Split）”** 重塑交互体验——你只需在直观的硬件列表中勾选要同时发声的设备，底层 Rust 无锁音频引擎即可按应用自由选择 **虚拟声卡多路输出** 或 **WASAPI 拷贝镜像**，完成单 ppm 级时钟漂移对齐的毫秒级同步扇出：

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/harmonic-flow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/harmonic-flow-light.svg">
  <img alt="Submixr 谐波分流核心工作原理图" src="docs/brand/readme/zh/harmonic-flow-light.svg" width="100%">
</picture>

</div>

---

## 核心特性

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/feature-bento-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/feature-bento-light.svg">
  <img alt="Submixr v0.5.2 六维核心能力矩阵" src="docs/brand/readme/zh/feature-bento-light.svg" width="100%">
</picture>

</div>

### 当前源码的功能概览

#### 1. 核心路由、托盘控音与工作台
- **双策略多设备分流**：点击任意应用进入详情页，可按应用在 **虚拟声卡多路输出** 与 **WASAPI 拷贝镜像（Loopback Mirror，Win11 优先进程级环回，Win10 自动设备级环回）** 间切换，并独立调节每路增益、静音与毫秒级延迟对齐。
- **全新 380px 托盘分组控音浮窗**：按在线物理输出设备直接平铺卡片，每张卡片内嵌下挂应用图标与独立分路音量/电平条，支持卡片折叠、快速设为系统默认、滚轮调音与蓝牙接收联动；底栏精简为 **一键闭麦 + 设置 + 多媒体控制（活跃数角标）** 三钮。
- **自绘双色右键菜单与工作区深链**：224px 定宽双色右键菜单自适应多屏工作区，支持从托盘一键直达单应用详情与设置子页。
- **全路由场景与应用黑名单**：工作区多媒体控制支持列表/网格双视图与 `Ctrl+F` 快捷搜索；将旧版“设备配方”升级为完整 **路由场景**（右侧场景抽屉、右键管理、JSON 导入/导出）；支持隐藏无关应用并附带即时撤销保护；静音或待机应用持久常驻可控，自动排除自身进程防自激回环。

#### 2. 参量均衡、AI 降噪与外观定制
- **10 段垂直参量 EQ 与 AI 语音降噪**：内置 31Hz–16kHz 垂直参量均衡器并支持 **EqualizerAPO** 配置导入；集成纯 Rust `nnnoiseless` 神经网络语音降噪与 VAD 门控，单帧运算仅占约 `0.6%` 预算。
- **双色主题与四选一品牌图标**：在「设置 → 外观」支持跟随系统 / 黑曜石深色 / 陶瓷白浅色瞬时切换，以及自动跟随主题（深浅拼合）与海洋蓝 / 黑曜石 / 陶瓷白四选一主标；「设置 → 常规」支持开机自启延迟、全局快捷键录制、应用黑名单管理与诊断报告导出；「设置 → 性能与通道」支持虚拟通道数、缓冲档位切换与驱动健康检查/修复。

#### 3. 设备管理与蓝牙接收
从 **v0.5.2** 起，工作台和托盘右键菜单直接提供「设备管理」与「蓝牙接收」。首次安装时接收服务默认关闭，升级后沿用原有接收偏好。

- **播放与录音** 支持调节音量、静音、设置默认及通信设备。播放设备可试听 1.5 秒立体声测试音。支持电量上报的设备在音量条左侧显示电量，展开后可查看更新时间。
- **蓝牙音频** 按耳机或音箱列出已配对设备。支持直接控制的设备可以连接、断开和重连。断开会保留配对，耳机的麦克风也可能同时断开。新设备配对和不支持直接控制的设备可通过「蓝牙设置」管理。
- **蓝牙接收** 使用 Windows 原生 A2DP Sink 接口，在电脑上播放手机、平板等音源传入的声音。可独立调节音源音量、选择设备类别、取消连接和恢复接收。

#### 4. 超低空闲占用与长稳音频引擎
- **极致空闲与按需采样优化**：隐藏窗口自动休眠 WebView2、全面事件驱动等待、批处理 COM 调用并自动释放闲置的 `1 ms` 系统时钟精度；改用按需流式电平采样（可见双窗共享 20 Hz 样本、静音衰减后合并全零帧并移除独立定时投递线程）、应用图标无损 PNG 压缩与有界 LRU 缓存（`512` 条 / `2 MiB`），以及音频热路径零分配与零拷贝重采样直通。
- **跨时钟域同步与热插拔自愈**：USB/IP 服务端采用单线程最小堆调度并分离录放接口；多输出混音引擎按共享线缆分组调度，内置按设备独立的 **单 ppm 级时钟漂移补偿** 与 **断线输出隔离自愈**（已通过四种独立时钟源各 6 小时连续断流恢复回归）。
- **发布纯度保障**：生产前端包彻底剥离模拟 IPC 代码，通过 103 组无头界面场景与 11 项交互回归验收，配套现代双色 `720×540` 安装/卸载向导。

### 同类方案横向对比

| 维度 | Submixr v0.5.2 | Windows 原生音量合成器 | EarTrumpet | VoiceMeeter |
|---|---|---|---|---|
| **单应用多设备同播** | 原生支持（虚拟声卡 + WASAPI 镜像双策略） | 不支持（单应用仅限 1 台） | 不支持（仅快捷切换单设备） | 支持（需手动连线虚拟总线） |
| **上手与交互成本** | 极低（勾选硬件即生效 + 托盘分组控音） | 极低 | 极低 | 较高（需理解 `A1/A2/B1/B2` 矩阵） |
| **安装包体积** | **4.81 MB** | 系统内置 | 约 10 MB | 约 15–50 MB |
| **场景管理与黑名单** | 完整路由场景（JSON 导入导出）+ 隐藏撤销 | 无 | 无 | 需手动管理宏与配置文件 |
| **均衡器与 AI 语音降噪** | 10 段垂直 EQ（EqualizerAPO）+ `nnnoiseless` | 无 | 无 | 部分版本含 EQ，无内置 AI 降噪 |
| **蓝牙音频管理与外设电量** | 原生蓝牙耳机/音箱连断管理、WinRT A2DP 接收与无线电量 | 需手动进系统设置或第三方应用 | 无 | 无 |
| **静音 / 待机会话可控** | 支持（常驻可控 + 防自身回环） | 仅发声时易定位 | 依赖系统活跃会话 | 依赖系统端手动绑定 |
| **开源许可与驱动透明性** | GPL-3.0 / Apache-2.0（原版签名 UDE 驱动） | 闭源 | MIT（无虚拟声卡） | 闭源（捐赠软件） |

---

## 实机界面预览

下图概览 **v0.5.2** 的托盘浮窗和工作区。展开深浅主题可查看 24 张双倍分辨率截图，均在 Windows 上按 2x 像素比采集，应用、设备和播放状态采用示例数据。

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/ui-showcase-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/ui-showcase-light.svg">
  <img alt="Submixr v0.5.2 托盘分组控音浮窗、工作台与官方品牌图标预览" src="docs/brand/readme/zh/ui-showcase-light.svg" width="100%">
</picture>

</div>

| 黑曜石深色 · 多媒体控制与路由场景 | 陶瓷白浅色 · 380px 托盘分组控音浮窗 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-apps-list.png" alt="黑曜石深色主题多媒体控制与路由场景界面" width="460"> | <img src="docs/brand/screenshots/light-popover.png" alt="陶瓷白浅色主题托盘分组控音浮窗" width="290"> |

<details>
<summary><strong>点击展开：黑曜石深色主题（Obsidian Dark）完整实机截图（12 张）</strong></summary>

| 多媒体控制主工作台 | 全路由场景抽屉与方案管理 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-apps-list.png" alt="深色模式多媒体控制主工作台" width="430"> | <img src="docs/brand/screenshots/dark-apps-profiles.png" alt="深色模式全路由场景抽屉与方案管理" width="430"> |

| 单应用双策略多路分流 | 音频设备管理与无线外设电量 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-app-detail.png" alt="深色模式单应用双策略多路分流与延迟对齐" width="430"> | <img src="docs/brand/screenshots/dark-devices-expanded.png" alt="深色模式音频设备管理、测试音与无线外设电量" width="430"> |

| 蓝牙音频外设连接与管理 | 蓝牙 A2DP 音频接收 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-devices-bluetooth.png" alt="深色模式蓝牙音频外设连接、断开与状态管理" width="430"> | <img src="docs/brand/screenshots/dark-bluetooth-streaming.png" alt="深色模式蓝牙 A2DP 音频接收流媒体连接态" width="430"> |

| AI 语音降噪与 10 段垂直均衡器 | 性能与通道及驱动健康检查 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-denoise.png" alt="深色模式 AI 语音降噪与 10 段垂直均衡器" width="430"> | <img src="docs/brand/screenshots/dark-settings-engine.png" alt="深色模式性能与通道及驱动健康检查设置" width="430"> |

| 外观主题与四选一品牌图标 | 720x540 现代双色安装向导 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-appearance.png" alt="深色模式外观主题与四选一品牌图标设置" width="430"> | <img src="docs/brand/screenshots/dark-installer-welcome.png" alt="深色模式 720x540 现代双色安装向导" width="430"> |

| 380px 托盘分组控音浮窗 | 224px 自绘双色托盘右键菜单 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-popover.png" alt="深色模式 380px 托盘分组控音浮窗" width="310"> | <img src="docs/brand/screenshots/dark-tray-menu.png" alt="深色模式 224px 自绘双色托盘右键菜单" width="210"> |

</details>

<details>
<summary><strong>点击展开：陶瓷白浅色主题（Porcelain Light）完整实机截图（12 张）</strong></summary>

| 多媒体控制主工作台 | 全路由场景抽屉与方案管理 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-apps-list.png" alt="浅色模式多媒体控制主工作台" width="430"> | <img src="docs/brand/screenshots/light-apps-profiles.png" alt="浅色模式全路由场景抽屉与方案管理" width="430"> |

| 单应用双策略多路分流与断连回退态 | 音频设备管理与无线外设电量 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-app-detail-fallback.png" alt="浅色模式单应用双策略多路分流与断连回退态" width="430"> | <img src="docs/brand/screenshots/light-devices-expanded.png" alt="浅色模式音频设备管理、测试音与无线外设电量" width="430"> |

| 蓝牙音频外设连接与管理 | 蓝牙 A2DP 音频接收 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-devices-bluetooth.png" alt="浅色模式蓝牙音频外设连接、断开与状态管理" width="430"> | <img src="docs/brand/screenshots/light-bluetooth-streaming.png" alt="浅色模式蓝牙 A2DP 音频接收流媒体连接态" width="430"> |

| AI 语音降噪与 10 段垂直均衡器 | 性能与通道及驱动健康检查 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-denoise.png" alt="浅色模式 AI 语音降噪与 10 段垂直均衡器" width="430"> | <img src="docs/brand/screenshots/light-settings-engine.png" alt="浅色模式性能与通道及驱动健康检查设置" width="430"> |

| 外观主题与四选一品牌图标 | 720x540 现代双色安装向导 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-appearance.png" alt="浅色模式外观主题与四选一品牌图标设置" width="430"> | <img src="docs/brand/screenshots/light-installer-welcome.png" alt="浅色模式 720x540 现代双色安装向导" width="430"> |

| 380px 托盘分组控音浮窗 | 224px 自绘双色托盘右键菜单 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-popover.png" alt="浅色模式 380px 托盘分组控音浮窗" width="310"> | <img src="docs/brand/screenshots/light-tray-menu.png" alt="浅色模式 224px 自绘双色托盘右键菜单" width="210"> |

</details>

---

## 下载与快速上手

### 方式一：下载官方桌面安装包（推荐）

前往 [GitHub Releases v0.5.2](https://github.com/SnowCrescenter-tech/submixr/releases/tag/v0.5.2) 或 [Latest Release](https://github.com/SnowCrescenter-tech/submixr/releases/latest) 获取正式版 Windows x64 安装包：

| 发布资产 | 真实参数 |
|---|---|
| **安装包文件** | [`Submixr-0.5.2-x64-setup.exe`](https://github.com/SnowCrescenter-tech/submixr/releases/download/v0.5.2/Submixr-0.5.2-x64-setup.exe) |
| **安装包体积** | `4.81 MB`（`5,038,619` 字节） |
| **SHA-256 校验值** | `73F5B9EA71226B4225C4EFC9961C18767AC2D94BC6789AD4FD750F77DF911EC9` |
| **系统要求** | Windows 10 (1903+) / Windows 11 64 位（x64），自带 WebView2 运行时 |

#### 完整性校验（PowerShell）

```powershell
# 在下载目录核验官方安装包 SHA-256
(Get-FileHash .\Submixr-0.5.2-x64-setup.exe -Algorithm SHA256).Hash -eq `
  '73F5B9EA71226B4225C4EFC9961C18767AC2D94BC6789AD4FD750F77DF911EC9'
```

#### 安装与首次使用说明

1. **SmartScreen 提示**：安装包目前为开源社区个人分发，若首次运行出现 Windows Defender SmartScreen 提示，核对上方 SHA-256 一致后点击「更多信息 → 仍要运行」即可。
2. **双色向导与驱动选项**：跟随 `720×540` 现代安装向导完成装配；可按需勾选安装 `usbip-win2` 微软签名虚拟声卡驱动（安装完成后会自动关闭驱动详细跟踪日志以降低系统 I/O）。若当前运行在 **Windows To Go（USB 启动系统）** 上，向导会自动安全拦截虚拟驱动写入，防止 USB 根集线器重置引发系统盘失联，但仍可正常使用 WASAPI 拷贝镜像与其他功能。
3. **立即分流**：左键点击系统托盘图标即可按设备分组调音；点击底栏「多媒体控制」进入工作台，勾选多个物理或虚拟输出设备即刻开启同步同播。

### 方式二：从源码本地构建

本仓库包含**两个独立的 Rust workspace**（根 workspace 为 Apache-2.0 核心引擎，要求 Rust `1.88+`；桌面端 `apps\desktop\src-tauri` 为 GPL-3.0-only 独立 workspace，需使用 `1.95-x86_64-pc-windows-msvc` 工具链，详细原因见 [CI 与构建指南](docs/CI与构建指南.md)）。公开构筑零私有依赖，完整克隆即可独立构建与出包。

**环境要求**：Windows 10/11 x64 · Rust 1.88+ & `1.95-x86_64-pc-windows-msvc` · Node.js 20+ · PowerShell 7（`pwsh`）· NSIS 3.x（仅打包 `.exe` 安装包时需要）

```powershell
# 1. 克隆仓库
git clone https://github.com/SnowCrescenter-tech/submixr.git
Set-Location submixr

# 2. 安装桌面端独立 workspace 所需的 Rust 1.95 工具链与前端依赖
rustup toolchain install 1.95-x86_64-pc-windows-msvc
Set-Location apps\desktop
npm install

# 3. 启动桌面端开发调试（若仅预览前端界面可执行 npm run dev）
rustup run 1.95-x86_64-pc-windows-msvc npm run tauri dev

# 4. 可选：返回仓库根目录构建桌面 Release 或完整 NSIS 安装包
Set-Location ..\..
pwsh -NoProfile -File scripts\build-desktop.ps1
pwsh -NoProfile -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

### 贡献前全量 CI 门禁自检

```powershell
# 一键运行全部 6 项本地 CI 门禁：
# [1/6] 根 workspace 测试  [2/6] 桌面端测试（1.95）  [3/6] 前端 Vite 隔离构建
# [4/6] 根许可审计         [5/6] 桌面端许可审计      [6/6] 脚本卫生与版本同步
pwsh -NoProfile -File scripts\ci.ps1
```

更多工程与协议文档请参阅：
- [公开工程文档索引](docs/README.md)
- [CI 与构建指南](docs/CI与构建指南.md)
- [蓝牙接收验证指南](docs/蓝牙接收验证.md)
- [USB/IP 协议规范](docs/spec_usbip.md) · [UAC 1.0 虚拟声卡规范](docs/spec_uac1.md)
- [品牌视觉规范 v2.3](docs/brand/品牌视觉规范.md)

---

## 工程架构与开源许可

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/architecture-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/architecture-light.svg">
  <img alt="Submixr 分层架构与三层开源许可边界" src="docs/brand/readme/zh/architecture-light.svg" width="100%">
</picture>

</div>

Submixr 严格执行三层许可隔离并通过双 workspace `cargo-deny` 门禁持续守卫：

| 模块路径 | 开源协议 | 核心职责与约束 |
|---|---|---|
| `apps\desktop` | **[GPL-3.0-only](LICENSE)** | Tauri v2 桌面宿主、Svelte 5 双色界面、托盘与工作区交互、WinRT A2DP 蓝牙接收、无线外设电量探测核心（含 `Wireless-Device-Battery-Monitor`） |
| `crates\submixr-audio`<br>`crates\submixr-dsp`<br>`crates\submixr-virt` | **[Apache-2.0](LICENSE-APACHE-2.0)** | 可复用底层核心库：WASAPI 双策略采集与单 ppm 混音、10 段 EQ 与 `nnnoiseless` DSP、用户态 USB/IP UAC 1.0 虚拟声卡服务端（严禁引入任何 GPL/LGPL 依赖） |
| `installer\driver` | **BSD-2-Clause** | 上游 `usbip-win2` 微软 Attestation 签名内核 UDE 驱动二进制，零字节修改、SHA-256 校验安装 |

完整第三方组件版权与代码归属说明请参阅 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 [THIRD_PARTY_CODE_ATTRIBUTION.md](THIRD_PARTY_CODE_ATTRIBUTION.md)。

---

## 常见问题

<details>
<summary><strong>虚拟声卡分流与 WASAPI 拷贝镜像有什么区别？应该怎么选？</strong></summary>

- **虚拟声卡多路输出（推荐优先）**：将应用定向至 Submixr 提供的 UAC 1.0 虚拟通道，再由 Rust 无锁引擎并行扇出至多台硬件。每路均可独立调节音量、静音与延迟，且主系统设备改动互不影响；需安装微软签名 `usbip-win2` 驱动。
- **WASAPI 拷贝镜像（免驱兼容）**：无需安装虚拟声卡驱动，也不修改应用自身输出设备。在 Windows 11 上优先通过 **进程级环回（Process Loopback）** 仅抓取目标应用音频；在 Windows 10 上自动使用 **设备级环回** 镜像同步至其余已选设备。适合未装驱动、Windows To Go 或对虚拟通道敏感的应用场景。

</details>

<details>
<summary><strong>连接耳机和接收手机音频分别用哪个入口？</strong></summary>

在 **「设备管理 → 蓝牙音频」** 中连接已配对的耳机或音箱，也可展开「播放」或「录音」中的蓝牙设备进行操作。连接后，按需将其设为默认输出。若只显示「去设置」，请通过 Windows 完成操作。

要让电脑播放手机传来的声音，请在 **「蓝牙接收」** 中开启接收服务。管理耳机无需开启接收服务。参见[蓝牙音频验证指南](docs/蓝牙接收验证.md)。

</details>

<details>
<summary><strong>usbip-win2 虚拟声卡驱动有数字签名吗？装卸时为什么会短暂断连 USB？</strong></summary>

有。Submixr 原封不动分发上游 `usbip-win2` 经微软 Attestation 签名的 UDE 内核驱动（`.sys` 与 `.cat` 零字节修改，安装时强制校验 SHA-256）。首次安装或主动卸载该驱动时，Windows 会重置 USB 3.0 Root Hub，导致外接键鼠、U 盘或 USB 声卡短暂断连数秒后自动恢复，建议避开重要文件传输或通话时段操作。同时，向导会自动拦截在 USB 移动硬盘（Windows To Go）上的驱动安装。

</details>

<details>
<summary><strong>安装虚拟声卡驱动会触发网游反作弊吗？</strong></summary>

Submixr 仅使用微软签名的标准 UDE 虚拟 USB 音频外设驱动栈，所有分流、镜像、EQ 与混音逻辑全部在用户态执行，不注入任何游戏进程，也不对系统音频内核做未签名 Hook。对于仅想免驱体验的场景，也可以直接选用 WASAPI 拷贝镜像策略。不同强反作弊系统的策略存在差异，具体竞技游戏建议以实测为准。

</details>

<details>
<summary><strong>软件是否收集隐私或联网遥测？空闲资源占用与长稳同步表现如何？</strong></summary>

Submixr 完全本地离线运行，不含任何遥测、广告或云端账号依赖，所有路由配置与场景均保存在本机。窗口隐藏后自动休眠 WebView2，后端采用事件驱动等待、批处理 COM 调用、消除音频热路径堆分配，并自动释放闲置 `1 ms` 系统时钟；10 段参量 EQ 与 `nnnoiseless` 语音降噪合计仅占单 `10 ms` 帧预算约 `0.6%`；多输出引擎支持单 ppm 级按设备独立时钟漂移补偿与断线输出隔离自愈（已通过四种独立时钟各 6 小时断流恢复回归）。

</details>

---

## 致谢

Submixr 的实现离不开以下优秀开源项目的贡献：

- [usbip-win2](https://github.com/vadimgrn/usbip-win2)（BSD-2-Clause）：提供微软签名 Windows USB/IP UDE 客户端驱动。
- [Virtual Cables](https://github.com/tarekwasfy01/Virtual-Cables)（BSD-2-Clause）：提供 UAC 1.0 描述符与 USB/IP 协议时序参考。
- [nnnoiseless](https://github.com/jneem/nnnoiseless)（BSD-3-Clause）：纯 Rust 实现的 RNNoise 神经网络语音降噪库。
- [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor)（GPL-3.0）：提供桌面端无线耳机、音箱与外设电池电量多协议探测核心。
- [Tauri v2](https://github.com/tauri-apps/tauri) 与 [Svelte 5](https://github.com/sveltejs/svelte)：轻量原生桌面容器与响应式界面框架。
- [rtrb](https://github.com/mgeier/rtrb) 与 [windows-rs](https://github.com/microsoft/windows-rs)：无锁 SPSC 环形缓冲与官方 Windows API 绑定。

---

## Star 趋势

如果 Submixr 帮你省下了折腾虚拟调音台与繁琐音频连线的时间，欢迎点亮右上角的 **Star** 支持开源演进！

<div align="center">

<a href="https://www.star-history.com/#SnowCrescenter-tech/submixr&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=SnowCrescenter-tech/submixr&type=Date&theme=dark">
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=SnowCrescenter-tech/submixr&type=Date">
    <img alt="Submixr Star 增长趋势" src="https://api.star-history.com/svg?repos=SnowCrescenter-tech/submixr&type=Date" width="100%">
  </picture>
</a>

</div>

<p align="center">
  <sub>Submixr v0.5.2 · 以 GPL-3.0-only / Apache-2.0 / BSD-2-Clause 清晰边界开源 · 专为 Windows 打造的现代桌面音频分流器</sub>
</p>
