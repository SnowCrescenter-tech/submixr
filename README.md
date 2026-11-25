<p align="center">
  <img src="docs/brand/submixr-github-banner.svg" alt="Submixr 1200x630 品牌宣传横幅" width="100%" />
</p>

# Submixr

**Windows 开源多设备音频控制与实时分流中心**——无需理解复杂总线和传统硬件调音台概念，勾选输出设备即可让同一路应用音频同步流向耳机、音箱或直播虚拟通道。

---

## 核心特性

- **单音源多路同步输出**：按应用维度选择多个物理或虚拟音频端点，实现实时并行出声。
- **每应用精细混音控制**：独立调节主音量、分路增益比例与毫秒级延迟对齐，内置 10 段参量均衡器（EQ）与麦克风降噪控制。
- **设备热插拔自动流转**：蓝牙耳机断连重连、USB DAC 插拔或输出设备变更时自动记忆配方并无感恢复。
- **双色 Apple 风格托盘浮窗**：基于 Tauri v2 与 Svelte 5 构建，完整支持 Windows 深浅主题自适应、四态系统托盘动态图标（待机 / 同播 / 静音 / 恢复中）、三款品牌图标（海洋蓝 / 黑曜石 / 陶瓷白）及无障碍减弱透明度/动态降级。
- **60 秒首次引导**：零门槛四步向导完成虚拟音频设备检测、输出勾选与实时链路开启。

---

## 谐波分流工作原理

基于用户态 USB/IP 服务端与 UAC 1.0 虚拟音频端点配合 WASAPI 实时扇出，将单一应用的音频流低延迟复制分流至多个物理或虚拟输出设备：

<p align="center">
  <img src="docs/brand/submixr-hero-diagram.svg" alt="Submixr 880x340 谐波分流概念原理图" width="880" />
</p>

---

## 仓库架构

仓库刻意划分两个独立的 Rust workspace（详见 `docs\CI与构建指南.md`）：

| 目录 | 说明 | 许可证 |
|---|---|---|
| `crates\submixr-virt` | 用户态 USB/IP 服务端与 UAC 1.0 虚拟音频设备实现 | Apache-2.0 |
| `crates\submixr-audio` | Windows WASAPI 音频采集、多路扇出引擎与设备流转 | Apache-2.0 |
| `crates\submixr-dsp` | 10 段均衡器与音频数字信号处理管线 | Apache-2.0 |
| `apps\desktop` | Tauri v2 桌面端宿主与 Svelte 5 + Tailwind v4 前端 | GPL-3.0-only |
| `installer` | NSIS 安装包脚本与 `usbip-win2` 驱动部署检查工具 | — |
| `docs` | CI 与构建指南、USB/IP 与 UAC 1.0 协议规格、品牌视觉规范与矢量资产 | — |

---

## 本地开发与验证（Windows PowerShell）

### 前端开发与检查

```powershell
Set-Location E:\Submixr\apps\desktop
npm install
npx svelte-check --tsconfig .\tsconfig.json
npm run build
```

浏览器独立界面预览（含 Mock IPC）：

```powershell
Set-Location E:\Submixr\apps\desktop
npm run dev
```

### 全量门禁测试

仓库提供一键 6 项 CI 门禁脚本（需 PowerShell 7 及 `1.95-x86_64-pc-windows-msvc` 工具链用于桌面端 crate，详见 `docs\CI与构建指南.md`）：

```powershell
pwsh -NoProfile -File E:\Submixr\scripts\ci.ps1
```

更多工程规格、协议细节与构建指南请参阅 [docs\README.md](docs/README.md)。

---

## 开源许可与第三方声明

- 核心库 `crates\submixr-virt`、`crates\submixr-audio` 与 `crates\submixr-dsp` 采用 **Apache-2.0** 许可（见 [LICENSE-APACHE-2.0](LICENSE-APACHE-2.0)）。
- 桌面端应用程序 `apps\desktop` 与整体打包分发遵循 **GPL-3.0-only** 许可（见 [LICENSE](LICENSE)）。
- 随包分发的驱动及第三方组件完整版权与许可原文见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
