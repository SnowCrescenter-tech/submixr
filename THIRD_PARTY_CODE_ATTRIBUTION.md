# 第三方代码归属声明 / Third-Party Code Attribution

本文件履行 BSD-2-Clause 许可证第 1 条义务：**源码形式的再分发必须保留版权声明、条件列表与免责声明**。

This file fulfills the BSD-2-Clause License condition #1:
**Redistributions of source code must retain the above copyright notice,
this list of conditions and the following disclaimer.**

---

## 1. Virtual Cables — `submixr-virt` 的 UAC1 描述符实现

### 1.1 衍生关系说明

`crates/submixr-virt/src/uac1/descriptors.rs` 中的 USB Audio Class 1.0
配置描述符字节序列，**衍生自 Virtual Cables 项目的 `internal/uac1/descriptors.go`**。

证据（可复核）：
- 该文件第 9 行自述：「对应 Virtual Cables 0.5.13 的 `internal/uac1/descriptors.go`」
- 两个实现的配置描述符**均为 194 字节 / 21 个描述符**，且逐字节相同：
  - 实体 ID 序列 1–6（Input Terminal / Feature Unit / Output Terminal ×2 路径）
  - 端点地址 `0x01`（OUT）/ `0x82`（IN）
  - `bMaxPower = 50`（100 mA）
  - AC Header 的 `wTotalLength = 0x0048 = 72`
- `descriptors.rs:773` 记录：「0x0D 是 Virtual Cables [的做法]」（录音端点 `bmAttributes`）

> **注**：虽然本项目以 Rust 重写，但描述符的具体字节布局属于受版权保护的具体表达，
> 而非纯功能性的思想，因此按衍生作品处理。

### 1.2 原始版权声明（BSD 2-Clause License 全文）

```
BSD 2-Clause License

Copyright (c) 2026, Tarek Wasfy and AI
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

**上游项目**：https://github.com/tarekwasfy01/Virtual-Cables

---

## 2. usbip-win2 — 驱动二进制（随包分发）

本项目**不分发也不修改** usbip-win2 的驱动程序源码，仅在安装时以原始二进制形式
部署其已由 Microsoft attestation 签名的驱动文件。

| 项 | 内容 |
|---|---|
| 项目 | usbip-win2 |
| 上游 | https://github.com/vadimgrn/usbip-win2 |
| 许可 | **BSD-2-Clause** |
| 版权 | Copyright (c) 2021-2026 Vadym Hrynchyshyn |
| 我们的使用方式 | 原封不动的已签名二进制；**一个字节都不修改** |

> 依据 PRD §9.2 铁律 1：驱动签名绑定二进制哈希，任何修改都会使签名失效。
> 完整 BSD-2 全文见仓库根目录 `THIRD_PARTY_NOTICES.md`。

---

## 3. Wireless-Device-Battery-Monitor — 桌面端无线外设电量探测核心

### 3.1 引入与修改说明

`apps/desktop/src-tauri/third_party/wireless-battery/` 目录引入了上游项目
**Wireless-Device-Battery-Monitor** 的设备枚举与多协议无线电量驱动源码（C++17 + Windows 原生 SDK）。

| 项 | 内容 |
|---|---|
| 上游项目 | https://github.com/krisgfx9/Wireless-Device-Battery-Monitor |
| 引入提交 | `8e7c79c1cacff2ed69a838b0a7ef1b9c64e9ba0a`（2026-12-08） |
| 许可证 | **GPL-3.0**（完整文本保留于 `apps/desktop/src-tauri/third_party/wireless-battery/LICENSE`） |
| 适用范围 | **仅限 `apps/desktop/src-tauri/`（GPL-3.0-only）**，与 `crates/`（Apache-2.0）严格物理隔离 |

依据 GPL-3.0 第 5(a) 条关于显著标注修改的要求，Submixr 对上游代码进行了以下适配：
1. 移除了上游桌面 GUI、任务栏悬浮窗、仪表盘以及自动更新器模块，仅保留 `src/devices.*`、`src/hid.*`、`src/platform_compat.h` 与 `src/drivers/*` 设备驱动核心；
2. 新增 `submixr_stubs/battery_history.h`、`submixr_stubs/report.h` 最小化接口桩与 `submixr_battery_bridge.cpp` 薄 C ABI 桥接层，以便在 Rust (`apps/desktop/src-tauri/src/wireless_battery.rs`) 中安全调用并按需释放会话；
3. 在 Submixr Rust 调度层采用默认惰性休眠、5 分钟自动缓存与 10 秒手动刷新冷却的低频按需轮询策略，降低对高回报率无线外设的总线干扰。

---

## 4. 我们自己的许可

| 范围 | 许可 |
|---|---|
| `apps/desktop/`（主程序） | **GPL-3.0-only**（全文见 `LICENSE`） |
| `crates/submixr-core/` | Apache-2.0（全文见 `LICENSE-APACHE-2.0`） |
| `crates/submixr-virt/` | Apache-2.0 + 上列 BSD-2 归属 |
| `crates/submixr-audio/` | Apache-2.0 |
| `crates/submixr-dsp/` | Apache-2.0 |

---

## 5. 复核方式

```powershell
# 确认描述符字节一致性（可选）
cargo test -p submixr-virt uac1::descriptors::tests::config_layout_matches_spec

# 确认许可树
cargo deny check licenses --config deny.toml
```

---

*最后更新：2026-12-09*
