<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/hero-banner-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/hero-banner-light.svg" />
  <img src="docs/brand/readme/hero-banner-light.svg" alt="Submixr Windows 开源多设备音频控制与实时分流中心" width="100%" />
</picture>

<br /><br />

<a href="#快速开始">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/badge-version-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/badge-version-light.svg" />
    <img src="docs/brand/readme/badge-version-light.svg" alt="当前版本 v0.2.1" height="30" />
  </picture>
</a>
&nbsp;
<a href="#系统要求">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/badge-platform-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/badge-platform-light.svg" />
    <img src="docs/brand/readme/badge-platform-light.svg" alt="运行平台 Windows 10/11 x64" height="30" />
  </picture>
</a>
&nbsp;
<a href="#技术架构">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/badge-stack-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/badge-stack-light.svg" />
    <img src="docs/brand/readme/badge-stack-light.svg" alt="技术栈 Rust Tauri v2 Svelte 5" height="30" />
  </picture>
</a>
&nbsp;
<a href="#开源许可">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/badge-license-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/badge-license-light.svg" />
    <img src="docs/brand/readme/badge-license-light.svg" alt="开源许可 Apache-2.0 / GPL-3.0" height="30" />
  </picture>
</a>
&nbsp;
<a href="#快速开始">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/badge-setup-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/badge-setup-light.svg" />
    <img src="docs/brand/readme/badge-setup-light.svg" alt="安装向导 3.83 MB" height="30" />
  </picture>
</a>

<br /><br />

<p>
  <a href="#核心能力">核心能力</a> &nbsp;·&nbsp;
  <a href="#谐波分流">谐波分流原理</a> &nbsp;·&nbsp;
  <a href="#桌面体验">桌面双窗体验</a> &nbsp;·&nbsp;
  <a href="#技术架构">分层架构</a> &nbsp;·&nbsp;
  <a href="#快速开始">快速开始</a> &nbsp;·&nbsp;
  <a href="#本地构建">本地构建与 CI</a> &nbsp;·&nbsp;
  <a href="#开源许可">开源许可</a>
</p>

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg" />
  <img src="docs/brand/readme/divider-light.svg" alt="" width="100%" />
</picture>

## <a id="核心能力"></a>核心能力矩阵

告别传统虚拟调音台复杂的路由跳线与矩阵名词。Submixr 以「**应用为起点、设备勾选为结果**」重新设计 Windows 音频控制流程：

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/feature-bento-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/feature-bento-light.svg" />
  <img src="docs/brand/readme/feature-bento-light.svg" alt="Submixr 核心能力四象限展示" width="100%" />
</picture>
</div>

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg" />
  <img src="docs/brand/readme/divider-light.svg" alt="" width="100%" />
</picture>

## <a id="谐波分流"></a>谐波分流工作原理

基于用户态 **USB/IP 服务端** 与 **UAC 1.0 虚拟音频端点**，配合原生 **WASAPI 低延迟多路扇出引擎**，将单应用音频无锁分发至多台物理或虚拟终端：

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/harmonic-flow-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/harmonic-flow-light.svg" />
  <img src="docs/brand/readme/harmonic-flow-light.svg" alt="Submixr 谐波分流实时路由原理图" width="100%" />
</picture>
</div>

| 阶段 | 处理机制 | 解决的痛点 |
|---|---|---|
| **1. 会话发现与常驻绑定** | 结合 `IAudioSessionEnumerator` 与实例唯一标识，覆盖活跃、已静音及后台选定输出设备的会话，并自动过滤 Submixr 自身进程 | 避免浏览器/音乐软件静音或暂停后从控制面板消失，同时防止虚拟回环引发自激振荡 |
| **2. 无锁环形扇出管线** | 通过用户态 `usbip-win2` 虚拟线缆接收应用 PCM 流，经 `rtrb` 无锁环形缓冲区按设备实测帧长并行写入独立 WASAPI 分支 | 实时音频线程零 `Mutex` 阻塞；跨采样率与异构 DAC / 蓝牙耳机并行播放不互相拖垮 |
| **3. 独立增益、对齐与自愈** | 每条分支支持独立音量增益比例与毫秒级延迟补偿；监听 Windows 设备热插拔事件并按配方自动流转与恢复 | 戴耳机时同步给音箱或 OBS 直播推流；设备断连自动切回在线通路，重连秒级无感恢复 |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg" />
  <img src="docs/brand/readme/divider-light.svg" alt="" width="100%" />
</picture>

## <a id="桌面体验"></a>桌面双窗体验与视觉系统

基于 **Tauri v2** 与 **Svelte 5 + Tailwind v4** 构建，遵循双色自适应设计令牌体系，全面适配 Windows 11 硬件圆角（`DWMWA_WINDOW_CORNER_PREFERENCE`）与无障碍开关：

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/ui-showcase-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/ui-showcase-light.svg" />
  <img src="docs/brand/readme/ui-showcase-light.svg" alt="Submixr 双窗界面与品牌图标资产预览" width="100%" />
</picture>
</div>

- **托盘极简控音浮窗**：系统托盘一键呼出，集成默认主输出设备快速切换、响度融合主滑块、麦克风 AI 降噪开关与全局状态指示；隐藏窗口自动暂停高频帧渲染，常驻 CPU 占用低于 0.1%。
- **应用声音工作区**：提供「多媒体控制」「降噪与均衡器」「性能与通道」「外观」分段视图，支持列表胶囊与网格卡片双布局及独立应用延迟补偿。
- **动态四态托盘与三款图标**：系统托盘根据引擎状态自动切换 **待机 / 同播 / 静音 / 自愈** 四套 16px 像素校准图标；外观设置实时切换 **海洋蓝 / 黑曜石 / 陶瓷白** 主标。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg" />
  <img src="docs/brand/readme/divider-light.svg" alt="" width="100%" />
</picture>

## <a id="技术架构"></a>分层工程架构与目录结构

项目采用清晰的**双 Rust Workspace + 前端独立构建**架构，实现核心音频库（Apache-2.0）与桌面端宿主（GPL-3.0-only）解耦：

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/architecture-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/architecture-light.svg" />
  <img src="docs/brand/readme/architecture-light.svg" alt="Submixr 分层架构与开源许可结构图" width="100%" />
</picture>
</div>

| 目录 | 职责说明 | 许可证 |
|---|---|---|
| `crates\submixr-audio` | Windows WASAPI 音频采集、会话感知、多路扇出引擎与热插拔流转 | Apache-2.0 |
| `crates\submixr-dsp` | 31Hz–16kHz 10 段参量均衡器、`nnnoiseless` 降噪与 VAD 门控管线 | Apache-2.0 |
| `crates\submixr-virt` | 用户态 USB/IP 服务端与 UAC 1.0 多线缆虚拟音频设备拓扑 | Apache-2.0 |
| `apps\desktop` | Tauri v2 桌面端宿主（`rustup 1.95` 独立 workspace）与 Svelte 5 前端 | GPL-3.0-only |
| `installer` | NSIS 瘦壳加载器、`usbip-win2` 签名驱动最小集与安全检测脚本 | BSD-2 / GPL-3.0 |
| `scripts` | 6 项一键 CI 门禁、版本单一真源治理、脚本卫生检查与品牌资产脚本 | — |
| `docs` | 构建指南、USB/IP 与 UAC 1.0 协议规格、v2.1 品牌视觉规范与 SVG 资产 | — |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg" />
  <img src="docs/brand/readme/divider-light.svg" alt="" width="100%" />
</picture>

## <a id="快速开始"></a>快速开始

### <a id="系统要求"></a>系统要求

- **操作系统**：Windows 10（1809 及以上）或 Windows 11 64 位（x64）
- **运行时组件**：Microsoft Edge WebView2 运行时（Windows 11 已自带；Windows 10 若缺失，安装引导器将自动提示前往微软官方页面获取）
- **安装向导**：使用自制现代图形向导 `Submixr-0.2.1-x64-setup.exe`（`3.83 MB`），支持驱动校验安装、USB 启动盘保护拦截及图形化卸载清理；安装前可对比 `out\Submixr-setup.sha256` 校验完整性。

<details>
<summary><a id="本地构建"></a><strong>展开查看：本地开发、编译安装包与全量 CI 门禁命令（Windows PowerShell）</strong></summary>

#### 1. 环境准备

- 根 workspace：`Rust 1.88.0+`
- 桌面端独立 workspace：`rustup toolchain install 1.95-x86_64-pc-windows-msvc`
- 前端环境：`Node.js 22+`、`PowerShell 7`、`cargo-deny`
- 安装包编译（可选）：`NSIS 3.x`（`makensis.exe`）

#### 2. 前端开发与静态检查

```powershell
Set-Location E:\Submixr\apps\desktop
npm install
npx svelte-check --tsconfig .\tsconfig.json
npm run dev
```

#### 3. 一键运行全部 6 项 CI 门禁

```powershell
# 依次校验：根 workspace 测试 / 桌面端测试 / 前端 dist-ci 构建 / 两个 workspace 许可门禁 / 脚本编码卫生
pwsh -NoProfile -File E:\Submixr\scripts\ci.ps1
```

#### 4. 全量编译安装包与版本同步

```powershell
# 查看或统一同步版本号（单一真源：根 Cargo.toml）
pwsh -NoProfile -File E:\Submixr\scripts\bump-version.ps1 -Check

# 全量重编前端 + 桌面端 Release + 打包 NSIS 安装包至 out\Submixr-<版本>-x64-setup.exe
pwsh -NoProfile -ExecutionPolicy Bypass -File E:\Submixr\installer\build-installer.ps1
```

更多双 workspace 细节请参阅 [docs\CI与构建指南.md](docs/CI与构建指南.md) 与 [docs\README.md](docs/README.md)。

</details>

<details>
<summary><strong>展开查看：驱动装卸瞬断说明与已知时钟域边界</strong></summary>

1. **装卸驱动瞬断说明**：首次安装或主动卸载 `usbip-win2` 虚拟驱动时，系统会重置 USB 3.0 Root Hub，导致外接鼠标、键盘、U 盘或 USB 声卡短暂断连数秒后自动恢复；请勿在重要文件传输或游戏通话过程中勾选安装驱动。
2. **USB 启动系统拦截**：为规避上游驱动已知问题（`usbip-win2 Issue #201`），若系统运行在 USB 移动硬盘（Windows To Go）上，安装向导会自动检测并阻止写入虚拟驱动。
3. **跨时钟域漂移极限**：部分物理声卡真实消耗速率与标称 `48000 Hz` 存在系统时钟偏差，软件内置 PI 抗漂移补偿上限为 `±0.5%`，超长连续播放时可能出现极少量帧对齐丢弃（可在「设置 -> 性能与通道」调节缓冲档位）。

</details>

---

## <a id="开源许可"></a>开源许可与第三方声明

- 核心引擎 `crates\submixr-virt`、`crates\submixr-audio`、`crates\submixr-dsp` 采用 **Apache-2.0** 许可（详见 [LICENSE-APACHE-2.0](LICENSE-APACHE-2.0)）。
- 桌面端程序 `apps\desktop` 与整体打包分发遵循 **GPL-3.0-only** 许可（详见 [LICENSE](LICENSE)）。
- 随包分发的 `usbip-win2` 原版签名驱动及全部第三方依赖许可原文见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 [THIRD_PARTY_CODE_ATTRIBUTION.md](THIRD_PARTY_CODE_ATTRIBUTION.md)。
