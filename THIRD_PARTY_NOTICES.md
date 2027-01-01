# THIRD-PARTY NOTICES — Submixr 第三方组件声明

**项目**：Submixr
**本文件版本**：v0.5.2 / 2027-01-02
**适用产品**：Submixr 桌面端（Windows x64 / ARM64）

Submixr 的发布包中包含下列第三方软件。各组件的著作权归其各自作者所有，
Submixr 依其原始许可证的条款使用与分发。本文件按**许可证类型**分组列出，
并对随包分发的二进制组件附上完整许可证原文。

---

## 0. Submixr 自身的许可

| 组件 | 位置 | 许可证 |
|---|---|---|
| Submixr 桌面端主程序（`submixr-desktop`） | `apps/desktop` | **GPL-3.0-only** |
| 前端界面 | `apps/desktop/src` | **GPL-3.0-only** |
| 核心库 `submixr-virt` / `submixr-audio` / `submixr-dsp` | `crates/` | **Apache-2.0** |

GPL-3.0-only 与 Apache-2.0 的兼容性：FSF 官方确认 Apache-2.0 与 GPLv3 兼容
（参见 <https://www.gnu.org/licenses/license-list.en.html#apache2> 与
<https://www.apache.org/licenses/GPL-compatibility.html>）。因此主程序（GPL-3.0-only）
可以合法地链接并使用以 Apache-2.0 发布的核心库。

---

## 1. 随包分发的二进制组件（必须附完整许可证原文）

### 1.1 usbip-win2 — USB/IP Client for Windows

| 项 | 内容 |
|---|---|
| 用途 | 提供已由微软 attestation 签名的 UDE 内核驱动（`usbip2_ude.sys`、`usbip2_filter.sys`）与用户态工具，使 Windows 接受由 Submixr 用户态实现的 USB/IP 服务端所模拟的 USB Audio Class 1.0 设备 |
| 作者 | Vadym Hrynchyshyn |
| 项目地址 | <https://github.com/vadimgrn/usbip-win2> |
| 许可证 | **BSD-2-Clause** |
| 分发形式 | 安装包内嵌原版安装器/驱动文件，**不做任何修改** |
| 许可证来源 | <https://raw.githubusercontent.com/vadimgrn/usbip-win2/master/LICENSE.txt>（2026-11-18 获取） |

> **为什么不能修改这些二进制**：驱动签名与二进制哈希绑定。任何字节改动都会使
> OSSign 已取得的微软 attestation 签名失效，进而要求 Submixr 自行购买 EV 证书
> 重新签名。因此 Submixr 保证这些文件**原封不动**分发。

#### usbip-win2 许可证全文

```
BSD 2-Clause License

Copyright (c) 2021-2026, Vadym Hrynchyshyn <vadimgrn@gmail.com>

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

---

### 1.2 Virtual Cables

| 项 | 内容 |
|---|---|
| 用途 | Submixr 的 `submixr-virt` crate（USB/IP 服务端 + UAC1 设备模拟）参考并移植了其 Go 实现中的协议行为与 USB 描述符字节序列 |
| 作者 | Tarek Wasfy |
| 项目地址 | <https://github.com/tarekwasfy01/Virtual-Cables> |
| 许可证 | **BSD-2-Clause** |
| 分发形式 | **不随包分发其二进制**；仅作为源码参考，我们的实现为 Rust 重写 |
| 许可证来源 | <https://raw.githubusercontent.com/tarekwasfy01/Virtual-Cables/main/LICENSE.txt>（2026-11-18 获取） |

> **BSD-2 第 1 条的义务**：由于 `submixr-virt` 包含由该项目源码翻译而来的衍生代码
> （特别是 `crates/submixr-virt/src/uac1/descriptors.rs` 中的 USB 描述符字节序列，
> 以及 `usbip/server.rs` 的协议时序处理），按 BSD-2-Clause 第 1 条，
> **必须在源码中保留上述版权声明、条件列表与免责声明**。
> 具体落地位置见 §4「合规落地状态」与仓库根目录 `THIRD_PARTY_CODE_ATTRIBUTION.md`。

#### Virtual Cables 许可证全文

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

---

### 1.3 Wireless-Device-Battery-Monitor

| 项 | 内容 |
|---|---|
| 用途 | 为 Submixr 桌面端「音频设备管理」页面提供蓝牙耳机/音箱、2.4GHz 无线耳机与常见无线外设（鼠标、键盘、手柄等）的电池电量及充电状态探测核心 |
| 作者 | krisgfx9 及上游贡献者 |
| 项目地址 | <https://github.com/krisgfx9/Wireless-Device-Battery-Monitor> |
| 引入版本 | 上游 `main` 分支提交 `8e7c79c1cacff2ed69a838b0a7ef1b9c64e9ba0a`（2026-12-08） |
| 许可证 | **GPL-3.0** |
| 分发与集成形式 | 仅在 `apps/desktop/src-tauri/third_party/wireless-battery/`（GPL-3.0-only 桌面端层）静态编译其 C++17 设备探测与多品牌驱动核心，通过薄 C ABI 桥接层接入 Rust，**绝不引入** `crates/` 下的 Apache-2.0 核心库 |
| 改动说明 | 剔除上游桌面 GUI、系统托盘、仪表盘与自动更新器模块；仅保留设备驱动与协议探测层；增加最小化编译桩头文件与 C ABI 桥接文件 `submixr_battery_bridge.cpp`；改为默认惰性休眠 + 5 分钟缓存 + 10 秒手动冷却的低频按需轮询策略 |
| 许可证副本 | 完整 GPL-3.0 许可证原文随源码保留于 `apps/desktop/src-tauri/third_party/wireless-battery/LICENSE` 与仓库根目录 `LICENSE` |

---

## 2. Rust 依赖（静态链接进最终二进制）

以下清单由 `cargo metadata` 生成，覆盖**两个 workspace**：

- 根 workspace（`crates/`，Apache-2.0 核心库）
- 桌面端 workspace（`apps/desktop/src-tauri`，GPL-3.0-only）

统计口径以仓库两份 `Cargo.lock` 与 `cargo-deny` 门禁校验结果为准。
**全部第三方依赖均声明了许可证字段，无「无许可」项。**

### 2.1 按许可证分组

#### MIT（含 `MIT OR Apache-2.0`、`MIT/Apache-2.0` 等双许可中选择 MIT 分支）

> 这是最常见的 Rust 生态双许可形式。我们选择 MIT 分支以简化合规。
> 按两份 `Cargo.lock` 统计，当前共包含 489 条第三方包记录（393 个唯一第三方 crate），完整依赖关系可通过 `cargo metadata` 与 `cargo deny check licenses` 实时复现。

代表性组件：

| crate | 版本 | 用途 |
|---|---|---|
| `serde` / `serde_core` / `serde_derive` | 1.0.229 | 序列化框架 |
| `serde_json` | 1.0.154 | JSON |
| `windows` / `windows-core` / `windows-*` 全家桶 | 0.62.x / 0.61.x | 微软官方 Windows API 绑定 |
| `tauri` / `tauri-build` / `tauri-utils` / `tauri-runtime` / `tauri-runtime-wry` / `tauri-codegen` / `tauri-macros` | 2.11.x | 桌面应用框架 |
| `wry` / `webview2-com` / `webview2-com-sys` | — | WebView2 嵌入 |
| `tokio` / `hyper` / `reqwest` 等异步栈 | — | Tauri 运行时与桌面端按需电平时钟 |
| `png` | 0.18.1 | 桌面端应用图标无损 PNG 压缩 |
| `rtrb` | 0.3.6 | 无锁 SPSC 环形缓冲 |
| `rubato` | 0.16.2 | 异步重采样器 |
| `parking_lot` / `lock_api` | 0.12.x | 同步原语 |
| `syn` / `quote` / `proc-macro2` | 2.x/3.x | 宏基础设施 |
| `libc` | 0.2.191 | 平台绑定（Windows 构建下不使用） |

#### BSD-3-Clause

| crate | 版本 | 用途 |
|---|---|---|
| **`nnnoiseless`** | **0.5.2** | 麦克风 AI 降噪（`submixr-dsp` 核心依赖） |
| `num_enum` / `num_enum_derive` | 0.7.6 | 枚举转换（双许可 BSD-3/MIT/Apache-2.0，选 MIT） |
| `subtle` 等 | — | 常量时间比较 |

`nnnoiseless` 许可证核实：其 `Cargo.toml` 声明 `license = "BSD-3-Clause"`，
包内附 `COPYING` 文件。BSD-3-Clause 与 GPL-3.0、Apache-2.0 均兼容。

#### Apache-2.0（含 `Apache-2.0 OR MIT` 中选择 Apache 分支）

| crate | 版本 | 用途 |
|---|---|---|
| `tauri` 部分子 crate | 2.11.x | 双许可，选 Apache-2.0 或 MIT 均可 |
| `zerocopy` / `zerocopy-derive` | — | 零拷贝 |
| `ring` 等加密相关 | — | TLS（仅 Tauri 更新/HTTP 路径） |

#### Apache-2.0 WITH LLVM-exception

| crate | 版本 | 用途 |
|---|---|---|
| `unicode-ident` 等 | 1.0.x | 双许可（LLVM-exception / Apache-2.0 / MIT），选 MIT |

#### Unicode-3.0

| crate | 版本 | 用途 |
|---|---|---|
| `icu_*` 系列（`icu_collections`、`icu_locale_core`、`icu_normalizer`、`icu_properties`、`icu_provider`） | 2.4.0 | Unicode 数据（经 `url` → `idna` 引入） |
| `zerovec` / `zerovec-derive` / `tinystr` / `litemap` / `writeable` / `yoke` / `zerofrom` / `potentially_utf` / `zerotrie` | — | ICU4X 数据栈 |

Unicode-3.0 是宽松许可，与 GPL-3.0、Apache-2.0 均兼容。

#### MPL-2.0（弱 copyleft，文件级）

| crate | 版本 | 用途 |
|---|---|---|
| `cssparser` / `cssparser-macros` / `selectors` / `dtoa-short` | 0.36.x | CSS 解析（经 `tauri` 的样式处理链引入） |
| `option-ext` | 0.2.0 | 路径扩展 |

**MPL-2.0 合规说明**：MPL-2.0 是**文件级**弱 copyleft。我们的义务仅限于：
若修改了这些 crate 的源文件，需公开被修改文件的源码。**我们没有修改它们**，
仅作为依赖链接使用，因此无任何源码公开义务。MPL-2.0 §3.3 提供次级许可机制，
FSF 认定其与 GPLv3 兼容。

#### Zlib

| crate | 版本 | 用途 |
|---|---|---|
| `zlib-rs` | 0.6.8 | 压缩（`miniz_oxide` 后端） |
| `foldhash` | 0.2.0 | 哈希 |

#### ISC / 0BSD / BlueOak-1.0.0 / CC0-1.0 / Unlicense / MIT-0

均为极宽松许可，无附加义务：

| crate | 版本 | 许可证 |
|---|---|---|
| `libloading` | 0.7.4 | ISC |
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| `anymap3` | 1.1.0 | BlueOak-1.0.0 OR MIT OR Apache-2.0 |
| `dunce` | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| `memchr` / `aho-corasick` / `byteorder` / `walkdir` / `same-file` / `winapi-util` / `jiff` 系 | — | Unlicense OR MIT |

### 2.2 特别说明：`r-efi` 与 LGPL

依赖图中有两个 `r-efi`（5.3.0 / 6.0.0），其许可声明为：

```
MIT OR Apache-2.0 OR LGPL-2.1-or-later
```

**这是析取式许可**，我们选择 **MIT 分支**，因此不受 LGPL 条款约束。

更重要的是：该依赖**不会进入 Windows 构建**。`r-efi` 由 `getrandom` 以
`cfg(all(target_os = "uefi", getrandom_backend = "efi_rng"))` 门控引入，
仅用于 UEFI 目标。实测对照：

```
$ cargo tree -i r-efi@5.3.0 --target all     # 存在
r-efi v5.3.0
└── getrandom v0.3.4
    └── tauri v2.11.6
        └── submixr-desktop

$ cargo tree -i r-efi@5.3.0                  # Windows target
warning: nothing to print.
```

`cargo deny check licenses` 在 `[graph] targets` 限定为
`x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc` 后，**完全未将 r-efi 纳入判定**。

---

## 3. 前端依赖（构建期依赖，不随包分发）

前端构建工具链不出现在最终产物中，因此其许可证不构成分发义务。
但为完整性仍予列出（`apps/desktop/package-lock.json`，共 162 个包条目）。

| 包 | 版本 | 许可证 | 类型 |
|---|---|---|---|
| `svelte` | ^5.39.0 | MIT | 运行时框架（**编译后**进入产物） |
| `vite` | ^6.3.6 | MIT | 构建工具 |
| `tailwindcss` | ^4.1.14 | MIT | 构建工具 |
| `@tailwindcss/vite` | ^4.1.14 | MIT | 构建插件 |
| `@sveltejs/vite-plugin-svelte` | ^5.0.3 | MIT | 构建插件 |
| `@tauri-apps/api` | ^2.9.0 | Apache-2.0 OR MIT | **运行时依赖**（进入产物） |
| `@tauri-apps/cli` | ^2.9.0 | Apache-2.0 OR MIT | 构建工具 |
| `lightningcss` 及其平台绑定 | 1.33.0 | **MPL-2.0** | 构建工具（devDependency） |
| `@resvg/resvg-js` 及其平台绑定 | ^2.6.2 | **MPL-2.0** | 图标光栅生成工具（devDependency） |

**前端许可分布**（162 个包，全部有许可声明）：

| 许可证 | 数量 |
|---|---|
| MIT | 116 |
| MPL-2.0 | 25 |
| Apache-2.0 OR MIT | 13 |
| Apache-2.0 | 4 |
| 0BSD / BlueOak-1.0.0 / BSD-3-Clause / ISC | 各 1 |

**MPL-2.0 说明**：25 个 MPL-2.0 包全部是 `lightningcss`（12 个）与 `@resvg/resvg-js`（13 个）及其平台绑定，
且均为 `devDependencies`（构建期与图标资产生成工具，见 `package-lock.json` 中 `dev: true`），
**不进入最终产物**，因此不产生 MPL 分发义务。

进入最终产物的前端代码只有：`svelte`（MIT，编译后）与 `@tauri-apps/api`（双许可）。

---

## 4. 合规落地状态

| # | 事项 | 依据 | 状态 |
|---|---|---|---|
| **C1** | 在 `crates/submixr-virt` 与仓库文档中保留 Virtual Cables 的 BSD-2 版权声明全文 | BSD-2-Clause 第 1 条：源码分发必须保留版权声明、条件与免责声明 | **已完成**：已落地于 `crates/submixr-virt/src/lib.rs`、`THIRD_PARTY_CODE_ATTRIBUTION.md` 与本文件 §1.2 |
| **C2** | 仓库根目录提供 `LICENSE`（GPL-3.0-only 全文）与 `LICENSE-APACHE-2.0`（Apache-2.0 全文） | GPL-3.0 §5 与 Apache-2.0 §4(a) 要求随程序提供许可证副本 | **已完成**：两份许可证全文均已置于仓库根目录并随发布包分发 |
| **C3** | 发布安装包内嵌本 `THIRD_PARTY_NOTICES.md` 与 `LICENSE.txt` | BSD-2 第 2 条与 GPL-3.0：二进制分发需在文档中复现版权与许可声明 | **已完成**：`installer/build-installer.ps1` 构建安装包时自动打包仓库根完整原文 |
| **C4** | 双 workspace 开源许可边界自动化校验 | 确保 `crates/`（Apache-2.0）不误入 GPL/LGPL 依赖，GPL 源码严格隔离于桌面端 | **已完成**：`scripts/ci.ps1` 与 `.github/workflows/ci.yml` 均强制执行双 workspace `cargo deny check licenses` |

---

## 5. 变更记录

| 日期 | 版本 | 变更 |
|---|---|---|
| 2026-11-18 | v0.2.x | 初版。建立双 workspace Rust 依赖、前端依赖与随包二进制组件完整许可声明 |
| 2026-12-09 | v0.3.x | 新增 `Wireless-Device-Battery-Monitor`（GPL-3.0）桌面端无线外设电量探测核心声明与隔离边界说明 |
| 2026-12-27 | v0.4.0 | 同步双 `Cargo.lock`（489 条第三方包记录 / 393 个唯一 crate）与前端 `package-lock.json`（162 条）统计，更新合规落地状态 |
| 2027-01-02 | v0.5.2 | 将桌面端既有传递依赖 `png`、`tokio`、`windows-collections`、`windows-future` 提升为直接依赖（零新增第三方 crate，锁文件统计不变），同步功能正式化描述 |

---

## 附：本地复现与核验命令

如需重新导出机器可读的完整依赖元数据或执行许可合规校验，可在仓库根目录运行：

```powershell
# 根 workspace 许可校验（Apache-2.0 核心库）
cargo deny check licenses

# 桌面端 workspace 许可校验（GPL-3.0-only 桌面端）
Set-Location apps\desktop\src-tauri
cargo deny --config ..\..\..\deny.toml --manifest-path Cargo.toml check licenses

# 导出完整 Rust 依赖元数据（可选）
cargo metadata --format-version 1 --locked > target\root_meta.json
```
