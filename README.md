<div align="center">

<p>
  <strong>简体中文</strong> &nbsp;|&nbsp; <a href="README.en.md">English</a> &nbsp;|&nbsp; <a href="#%E5%AE%9E%E6%9C%BA%E7%95%8C%E9%9D%A2%E9%A2%84%E8%A7%88">实机截图</a> &nbsp;|&nbsp; <a href="#%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B%E4%B8%8E%E4%B8%8B%E8%BD%BD">下载安装</a> &nbsp;|&nbsp; <a href="#%E5%B8%B8%E8%A7%81%E9%97%AE%E9%A2%98">常见问题</a> &nbsp;|&nbsp; <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers">为仓库点亮 Star</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/hero-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/hero-banner-light.svg">
  <img alt="Submixr - 同一路声音，同时流向多台设备" src="docs/brand/readme/zh/hero-banner-light.svg" width="100%">
</picture>

<p>
  <a href="https://github.com/SnowCrescenter-tech/submixr/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/SnowCrescenter-tech/submixr?style=flat-square&color=0066D6&labelColor=1B202C&label=Release"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/actions/workflows/ci.yml"><img alt="CI 状态" src="https://img.shields.io/github/actions/workflow/status/SnowCrescenter-tech/submixr/ci.yml?branch=main&style=flat-square&labelColor=1B202C&label=CI"></a>
  <a href="#%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B%E4%B8%8E%E4%B8%8B%E8%BD%BD"><img alt="平台支持" src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-007AFF?style=flat-square&labelColor=1B202C"></a>
  <a href="#%E5%B7%A5%E7%A8%8B%E6%9E%B6%E6%9E%84%E4%B8%8E%E5%BC%80%E6%BA%90%E8%AE%B8%E5%8F%AF"><img alt="开源协议" src="https://img.shields.io/github/license/SnowCrescenter-tech/submixr?style=flat-square&color=3E44E0&labelColor=1B202C&label=License"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers"><img alt="GitHub Stars" src="https://img.shields.io/github/stars/SnowCrescenter-tech/submixr?style=flat-square&color=FF9F0A&labelColor=1B202C&label=Stars"></a>
</p>

<p>
  <strong>面向 Windows 10/11 的下一代零学习成本应用级多设备音频分流与混音桌面软件。</strong><br>
  由 Rust + WASAPI + Tauri v2 驱动，让单款应用或全局音频同时同步至多副耳机、音箱与虚拟声卡。
</p>

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg">
  <img alt="" src="docs/brand/readme/divider-light.svg" width="100%">
</picture>

## 为什么需要 Submixr？

传统 Windows 音频路由长期处于两个极端：系统自带混合器**每个应用只能绑定一台输出设备**；而传统虚拟调音台则要求用户理解复杂的总线矩阵（A1/A2/B1/B2），甚至面临闭源驱动依赖与高 CPU 占用。

Submixr 以 **“谐波分流（Harmonic Split）”** 重塑交互体验——你只需在直观的设备矩阵中直接勾选要发声的硬件，Rust 底层无锁音频引擎即可毫秒级完成同步多路扇出：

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
  <img alt="Submixr 核心功能矩阵" src="docs/brand/readme/zh/feature-bento-light.svg" width="100%">
</picture>

</div>

### v0.4.0 重点新增能力

- **全路由场景与多设备镜像策略**：支持按应用切换虚拟声卡多路输出或物理端点镜像策略；将设备配方升级为完整**路由场景**（支持右键管理与导入导出），新增**应用黑名单**及隐藏撤销保护。
- **托盘分组控音与深度直达**：重构左键托盘浮窗，按活跃设备平铺展示应用图标与独立分路推子；以自绘双色浮窗替代原生右键菜单并自适应多屏工作区，支持从托盘直达单应用详情与设置子页。
- **蓝牙 A2DP 音频接收与设备管理（实验性）**：支持电脑作为蓝牙音频接收端接收手机/平板音频并独立调音；新增音频设备管理网格页（1.5 秒立体声测试音、系统默认切换）并集成无线外设电池电量监测。
- **引擎稳定性与超低空闲占用**：采用隐藏窗口 WebView2 休眠、事件驱动等待与热路径零分配设计，支持按共享线缆分组调度、单 ppm 级独立时钟漂移补偿与断线输出自动隔离恢复。

### 同类方案横向对比

| 维度 | Submixr | Windows 原生音量合成器 | EarTrumpet | VoiceMeeter |
|---|---|---|---|---|
| **单应用多设备同播** | 原生支持（按应用勾选多路输出） | 不支持（单应用仅限 1 台） | 不支持（仅快捷切换单设备） | 支持（需手动连线虚拟总线） |
| **学习与上手成本** | 极低（勾选输出设备即刻生效） | 极低 | 极低 | 较高（需理解 A1/A2/B1/B2 矩阵） |
| **安装包体积** | 约 4.7 MB | 系统内置 | 约 10 MB | 约 15–50 MB |
| **均衡器与 AI 语音降噪** | 内置 10 段参量 EQ + nnnoiseless | 无 | 无 | 部分版本含 EQ，无内置 AI 降噪 |
| **静音 / 待机应用会话控音** | 支持（会话常驻可控，屏蔽自回环） | 仅发声时易定位 | 依赖系统活跃会话 | 依赖系统端手动绑定 |
| **开源协议与驱动透明性** | GPL-3.0 / Apache-2.0（原版签名驱动） | 闭源 | MIT 开源（无虚拟声卡） | 闭源（捐赠软件） |

---

## 实机界面预览

下方展示了原汁原味的 **桌面快捷托盘浮窗（TrayPopover）** 与 **深度多路工作台（WorkspaceWindow）** 矢量概览。完整实机高清截图已默认折叠收纳，按需点击展开即可查阅。

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/ui-showcase-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/ui-showcase-light.svg">
  <img alt="Submixr 双窗界面与品牌图标资产预览" src="docs/brand/readme/zh/ui-showcase-light.svg" width="100%">
</picture>

</div>

<details>
<summary><strong>点击展开：黑曜石深色主题（Obsidian Dark）实机截图（6 张）</strong></summary>

| 应用音频路由列表 | 单应用多路分流与均衡器 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-apps-list.png" alt="深色模式应用列表" width="420"> | <img src="docs/brand/screenshots/dark-app-detail.png" alt="深色模式单应用详情" width="420"> |

| AI 语音降噪与高级设置 | 外观主题与托盘风格设置 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-denoise.png" alt="深色模式降噪设置" width="420"> | <img src="docs/brand/screenshots/dark-settings-appearance.png" alt="深色模式外观设置" width="420"> |

| 托盘快捷浮窗 | 现代双色 NSIS 安装向导 |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-popover.png" alt="深色模式托盘浮窗" width="315"> | <img src="docs/brand/screenshots/dark-installer-welcome.png" alt="深色模式安装引导" width="420"> |

</details>

<details>
<summary><strong>点击展开：陶瓷白浅色主题（Porcelain Light）实机截图（6 张）</strong></summary>

| 应用音频路由列表 | 单应用多路分流与降级态 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-apps-list.png" alt="浅色模式应用列表" width="420"> | <img src="docs/brand/screenshots/light-app-detail-fallback.png" alt="浅色模式单应用详情" width="420"> |

| AI 语音降噪与高级设置 | 外观主题与托盘风格设置 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-denoise.png" alt="浅色模式降噪设置" width="420"> | <img src="docs/brand/screenshots/light-settings-appearance.png" alt="浅色模式外观设置" width="420"> |

| 托盘快捷浮窗 | 现代双色 NSIS 安装向导 |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-popover.png" alt="浅色模式托盘浮窗" width="315"> | <img src="docs/brand/screenshots/light-installer-welcome.png" alt="浅色模式安装引导" width="420"> |

</details>

---

## 快速上手与下载

### 方式一：直接下载桌面安装包（推荐）

前往 [GitHub Releases (Latest)](https://github.com/SnowCrescenter-tech/submixr/releases/latest) 获取最新 Windows x64 安装包（体积约 `4.7 MB`）：

1. 运行 `Submixr-<version>-x64-setup.exe`，跟随双色向导完成安装与（可选）`usbip-win2` 虚拟声卡驱动装配。
2. 点击系统托盘图标唤出浮窗，或打开完整工作台，直接勾选多个输出设备即可开启多路同步分流。
3. 如需核对发布产物完整性，请比对 Release 页附带的 `.sha256` 校验摘要。

### 方式二：从源码本地构建

**环境要求**：Windows 10/11 x64 · Rust 1.88+（桌面端需额外安装 `1.95-x86_64-pc-windows-msvc` 工具链）· Node.js 20+ · PowerShell 7（`pwsh`）· NSIS 3.x（仅打包安装包时需要）

```powershell
# 1. 克隆仓库（公开构筑零私有依赖）
git clone https://github.com/SnowCrescenter-tech/submixr.git
Set-Location submixr

# 2. 安装桌面端独立 workspace 所需的 Rust 1.95 工具链与前端依赖
rustup toolchain install 1.95-x86_64-pc-windows-msvc
Set-Location apps\desktop
npm install

# 3. 启动桌面端开发调试（若仅预览前端界面可执行 npm run dev）
rustup run 1.95-x86_64-pc-windows-msvc npm run tauri dev

# 4. 如需构建完整 NSIS 安装包（返回仓库根目录执行）
Set-Location ..\..
pwsh -NoProfile -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

### 贡献前自检（全量 CI 门禁）

```powershell
# 一键运行 6 项本地 CI 门禁（根/桌面测试、前端构建、双 workspace 许可审计、脚本卫生）
pwsh -NoProfile -File scripts\ci.ps1
```

更多工程与协议细节请参阅：
- [公开工程文档索引](docs/README.md)
- [CI 与构建指南](docs/CI与构建指南.md)
- [USB/IP 协议规范](docs/spec_usbip.md) · [UAC 1.0 虚拟声卡规范](docs/spec_uac1.md)
- [品牌视觉规范 v2.1](docs/brand/品牌视觉规范.md)

---

## 工程架构与开源许可

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/architecture-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/architecture-light.svg">
  <img alt="Submixr 分层架构与开源许可结构图" src="docs/brand/readme/zh/architecture-light.svg" width="100%">
</picture>

</div>

Submixr 严格遵循 `cargo-deny` 许可隔离策略：核心应用层与桌面端采用 **[GPL-3.0-only](LICENSE)**，独立底层 Crate（`submixr-audio`、`submixr-dsp`、`submixr-virt`）采用 **[Apache-2.0](LICENSE-APACHE-2.0)**，内核级 USB/IP UDE 虚拟声卡驱动完整保留原版 **BSD-2-Clause** 微软数字签名，零非法改包。完整声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

---

## 常见问题

<details>
<summary><strong>usbip-win2 虚拟声卡驱动有数字签名吗？装卸时为什么会短暂断连 USB？</strong></summary>

Submixr 原封不动分发上游 `usbip-win2` 经微软 Attestation 签名的 UDE 内核驱动（`.sys` 与 `.cat` 零字节修改，安装校验哈希）。首次安装或主动卸载该驱动时，Windows 会重置 USB 3.0 Root Hub，可能导致外接键鼠、U 盘或 USB 声卡短暂断连数秒后自动恢复，建议避开重要传输或通话时段操作。同时，安装引导器会自动检测并拦截在 USB 移动硬盘（Windows To Go）系统上的驱动写入。

</details>

<details>
<summary><strong>安装虚拟声卡驱动会触发网游反作弊吗？</strong></summary>

Submixr 使用微软签名的标准 UDE 虚拟 USB 外设驱动栈，所有音频路由、扇出与混音逻辑均在用户态运行，不注入任何游戏进程，也不对系统音频内核执行未签名 Hook。但不同强反作弊系统的检测策略存在差异，涉及特定竞技网游时建议以实测为准。

</details>

<details>
<summary><strong>常驻 CPU 占用、DSP 开销与跨时钟域同步表现如何？</strong></summary>

桌面端支持隐藏窗口 WebView2 休眠、批处理 COM 调用与事件驱动等待，热路径避免额外堆分配并自动释放闲置的 1 毫秒系统时钟；内置 10 段参量 EQ 与 `nnnoiseless` 降噪处理开销极低（约占单 10 ms 帧预算 0.6%）；多输出混音引擎内置按设备独立的单 ppm 级时钟漂移补偿与断流自愈机制，可在设置页按需调整缓冲档位。

</details>

---

## 致谢

Submixr 的实现离不开以下优秀的开源项目：

- [usbip-win2](https://github.com/vadimgrn/usbip-win2)（BSD-2-Clause）：提供微软签名 Windows USB/IP UDE 客户端驱动。
- [Virtual Cables](https://github.com/tarekwasfy01/Virtual-Cables)（BSD-2-Clause）：提供 UAC 1.0 描述符与 USB/IP 协议时序参考。
- [nnnoiseless](https://github.com/jneem/nnnoiseless)（BSD-3-Clause）：纯 Rust 实现的 RNNoise 神经网络语音降噪库。
- [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor)（GPL-3.0）：提供桌面端无线耳机、音箱与外设电池电量多协议探测核心。
- [Tauri v2](https://github.com/tauri-apps/tauri) 与 [Svelte 5](https://github.com/sveltejs/svelte)：轻量原生桌面容器与响应式界面框架。
- [rtrb](https://github.com/mgeier/rtrb) 与 [windows-rs](https://github.com/microsoft/windows-rs)：无锁 SPSC 环形缓冲与官方 Windows API 绑定。

完整第三方组件版权与许可证全文请参阅 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 [THIRD_PARTY_CODE_ATTRIBUTION.md](THIRD_PARTY_CODE_ATTRIBUTION.md)。

---

## Star 趋势

如果 Submixr 帮你省下了繁琐折腾调音台的时间，欢迎点亮右上角的 **Star** 支持开源开发！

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
  <sub>以 GPL-3.0-only 开源 · 专为 Windows 打造的现代桌面音频分流器</sub>
</p>
