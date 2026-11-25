<div align="center">

<p>
  <strong>简体中文</strong> &nbsp;|&nbsp; <a href="README.en.md">English</a> &nbsp;|&nbsp; <a href="#%E5%AE%9E%E6%9C%BA%E7%95%8C%E9%9D%A2%E9%A2%84%E8%A7%88">实机截图</a> &nbsp;|&nbsp; <a href="#%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B%E4%B8%8E%E4%B8%8B%E8%BD%BD">下载安装</a> &nbsp;|&nbsp; <a href="https://github.com/OWNER/Submixr/stargazers">为仓库点亮 Star</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/hero-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/hero-banner-light.svg">
  <img alt="Submixr - 同一路声音，同时流向多台设备" src="docs/brand/readme/zh/hero-banner-light.svg" width="100%">
</picture>

<br/>
<br/>

<p>
  <a href="https://github.com/OWNER/Submixr/releases"><img alt="最新版本" src="https://img.shields.io/github/v/release/OWNER/Submixr?style=for-the-badge&color=0066D6&labelColor=111318&label=Release"></a>
  <a href="https://github.com/OWNER/Submixr/actions/workflows/ci.yml"><img alt="CI 状态" src="https://img.shields.io/github/actions/workflow/status/OWNER/Submixr/ci.yml?branch=main&style=for-the-badge&labelColor=111318&label=CI"></a>
  <a href="#%E5%BF%AB%E9%80%9F%E4%B8%8A%E6%89%8B%E4%B8%8E%E4%B8%8B%E8%BD%BD"><img alt="平台支持" src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-007AFF?style=for-the-badge&labelColor=111318"></a>
  <a href="https://github.com/OWNER/Submixr/releases"><img alt="累计下载" src="https://img.shields.io/github/downloads/OWNER/Submixr/total?style=for-the-badge&color=34C759&labelColor=111318&label=Downloads"></a>
  <a href="#%E5%B7%A5%E7%A8%8B%E6%9E%B6%E6%9E%84%E4%B8%8E%E5%BC%80%E6%BA%90%E8%AE%B8%E5%8F%AF"><img alt="开源协议" src="https://img.shields.io/github/license/OWNER/Submixr?style=for-the-badge&color=3E44E0&labelColor=111318&label=License"></a>
  <a href="https://github.com/OWNER/Submixr/stargazers"><img alt="GitHub Stars" src="https://img.shields.io/github/stars/OWNER/Submixr?style=for-the-badge&color=FF9F0A&labelColor=111318&label=Stars"></a>
</p>

<p>
  <strong>面向 Windows 10/11 的下一代零学习成本应用级多设备音频分流与混音桌面软件。</strong><br/>
  由 Rust + WASAPI + Tauri v2 驱动，让单款应用或全局音频同时同步至多副耳机、音箱与虚拟声卡。<br/>
  宣传官网源码位于 <a href="apps/website/"><code>apps/website/</code></a>（支持中英双语、陶瓷白/黑曜石双色与 GSAP 滚轮动画）。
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

- **单源多路同步扇出**：支持双设备、三设备乃至更多物理声卡（桌面音箱 / USB 耳机 / 蓝牙耳机）与 UAC 1.0 虚拟端点同步出声，每路独立音量与延迟校准。
- **静音与挂起会话常驻感知**：即使网易云音乐、Chrome、Discord 或游戏处于暂未发声 / 静音状态，只要仍挂接在输出会话中即可立即显现并提前配置路由，再也不必“发声才能抓到应用”；同时自动屏蔽 Submixr 自身进程防回环。
- **10 段参数均衡器与 AI 语音降噪**：内置 `31Hz` 至 `16kHz` 10 段 EQ 预设，集成基于 RNNoise 架构的 `nnnoiseless` 神经网络麦克风降噪与智能 VAD 门限。
- **热插拔自动自愈与零残留界面**：外设拔出瞬间自动切换兜底设备避免断流卡死；Win11 专属圆角无边框实色窗口，彻底消除老旧亚克力透底卡顿与拖影。

---

## 实机界面预览

下方展示了 `v0.2.1` 版本原汁原味的 **桌面快捷托盘浮窗（TrayPopover）** 与 **深度多路工作台（WorkspaceWindow）** 同款矢量预览。全部真实高清截图已默认折叠收纳，按需点击展开即可查阅。

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/zh/ui-showcase-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/zh/ui-showcase-light.svg">
  <img alt="Submixr 双窗界面与品牌图标资产预览" src="docs/brand/readme/zh/ui-showcase-light.svg" width="100%">
</picture>
</div>

<details>
<summary><strong>点击展开：黑曜石深色主题（Obsidian Dark）实机截图（6 张）</strong></summary>

<br/>

| 托盘快捷浮窗 | 应用音频路由列表 | 单应用多路分流与均衡器 |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/dark-popover.png" alt="深色模式托盘浮窗" width="320"> | <img src="docs/brand/screenshots/dark-apps-list.png" alt="深色模式应用列表" width="320"> | <img src="docs/brand/screenshots/dark-app-detail.png" alt="深色模式单应用详情" width="320"> |

| AI 语音降噪与高级设置 | 外观主题与托盘风格设置 | 现代双色 NSIS 安装向导 |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-denoise.png" alt="深色模式降噪设置" width="320"> | <img src="docs/brand/screenshots/dark-settings-appearance.png" alt="深色模式外观设置" width="320"> | <img src="docs/brand/screenshots/dark-installer-welcome.png" alt="深色模式安装引导" width="320"> |

</details>

<details>
<summary><strong>点击展开：陶瓷白浅色主题（Porcelain Light）实机截图（6 张）</strong></summary>

<br/>

| 托盘快捷浮窗 | 应用音频路由列表 | 单应用多路分流与降级态 |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/light-popover.png" alt="浅色模式托盘浮窗" width="320"> | <img src="docs/brand/screenshots/light-apps-list.png" alt="浅色模式应用列表" width="320"> | <img src="docs/brand/screenshots/light-app-detail-fallback.png" alt="浅色模式单应用详情" width="320"> |

| AI 语音降噪与高级设置 | 外观主题与托盘风格设置 | 现代双色 NSIS 安装向导 |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-denoise.png" alt="浅色模式降噪设置" width="320"> | <img src="docs/brand/screenshots/light-settings-appearance.png" alt="浅色模式外观设置" width="320"> | <img src="docs/brand/screenshots/light-installer-welcome.png" alt="浅色模式安装引导" width="320"> |

</details>

---

## 快速上手与下载

### 方式一：直接下载桌面安装包（推荐）

前往 [GitHub Releases](https://github.com/OWNER/Submixr/releases) 获取最新 Windows x64 安装包（当前基线 `v0.2.1`，体积约 `3.83 MB`）：

1. 运行 `Submixr-0.2.1-x64-setup.exe`，跟随双色向导完成安装与（可选）`usbip-win2` 虚拟声卡驱动装配。
2. 点击系统托盘图标唤出浮窗，或打开完整工作台，直接勾选多个输出设备即可开启多路同步分流。
3. 如需核对发布产物完整性，请比对 Release 页附带的 `.sha256` 校验摘要。

### 方式二：从源码本地构建

**环境要求**：Windows 10/11 x64 · Rust 1.85+ · Node.js 20+ · PowerShell 7（`pwsh`）

```powershell
# 1. 克隆仓库（公开构筑无需任何额外依赖）
git clone https://github.com/OWNER/Submixr.git
cd Submixr

# 2. 运行全量 6 项 CI 门禁（Rust 测试、Vite 构建、cargo-deny 许可审计、脚本规范校验）
pwsh -File scripts\ci.ps1

# 3. 预览多语双色宣传官网（位于 apps\website\）
cd apps\website
npm install
npm run dev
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

Submixr 严格遵循 `cargo-deny` 许可隔离策略：核心应用层与桌面端采用 **GPL-3.0-only**，独立底层 Crate（`submixr-audio`、`submixr-dsp`、`submixr-virt`）采用 **Apache-2.0**，内核级 USB/IP UDE 虚拟声卡驱动完整保留原版 **BSD-2-Clause** 微软数字签名，零非法改包。

---

## 仓库维护与 Star 趋势

> 维护者提示：首次推送到正式 GitHub 仓库后，执行 `pwsh -File scripts\brand\sync-github-repo.ps1 -Repo <你的用户名/仓库名>` 即可一键同步本 README、英文 README 与官网中的动态徽章、Releases 与 Star History。

如果 Submixr 帮你省下了繁琐折腾调音台的时间，欢迎点亮右上角的 **Star** 支持开源开发！

<div align="center">
<a href="https://www.star-history.com/#OWNER/Submixr&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=OWNER/Submixr&type=Date&theme=dark">
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=OWNER/Submixr&type=Date">
    <img alt="Submixr Star 增长趋势" src="https://api.star-history.com/svg?repos=OWNER/Submixr&type=Date" width="100%">
  </picture>
</a>
</div>

<br/>

<div align="center">
<sub>以 GPL-3.0-only 开源 · 属于 Windows 的优雅音频分流器</sub>
</div>
