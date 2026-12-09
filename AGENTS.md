# Submixr 项目工程规则

## 1. 版本号自动递增规则（硬性约束）

1. **单一事实来源**：仓库根 `Cargo.toml` 的 `[workspace.package].version` 为唯一版本真源，采用三段式纯数字语义版本 `X.Y.Z`（兼容 Windows PE 版本号与 NSIS `VIProductVersion`）。
2. **每次重新编译自动递增**：
   - 每一次通过 `scripts\build-desktop.ps1` 重新编译桌面端发行版，或通过 `installer\build-installer.ps1` 构建安装包时，默认自动调用 `scripts\bump-version.ps1 -Bump patch` 将版本号 `patch + 1`。
   - 需要跨次版本或主版本发布时，可显式传入 `-Bump minor`、`-Bump major` 或 `-Version X.Y.Z`。
   - 严禁手工修改单个清单文件，所有版本同步必须经过 `scripts\bump-version.ps1` 统一写入全部清单（根 `Cargo.toml`、`apps\desktop\src-tauri\Cargo.toml`、`tauri.conf.json`、`apps\desktop\package.json`、`package-lock.json` 及两份 `Cargo.lock` 本地包条目）。
3. **豁免边界**：
   - 只读门禁与日常测试（`scripts\ci.ps1`、`cargo test`、`npm run check`）以及前端开发热重载（`vite dev`）不触发版本号递增。
   - 排查问题临时复用当前版本编译时，仅允许显式追加 `-NoBump` 参数。

## 2. 三层开源许可边界

- `crates\submixr-virt`、`crates\submixr-audio`、`crates\submixr-dsp`：**Apache-2.0**（严禁引入任何 GPL / LGPL 源码或依赖，必须通过根目录 `cargo deny check licenses`）。
- `apps\desktop`（含 `src-tauri` 与前端界面）：**GPL-3.0-only**（可合规集成 GPL-3.0 第三方源码，必须保留原始版权与许可声明，并在 `THIRD_PARTY_NOTICES.md`、`THIRD_PARTY_CODE_ATTRIBUTION.md` 与 `README.md` / `README.en.md` 完整致谢，不得在桌面端 UI 堆砌冗余声明）。
- `installer\driver\`：`usbip-win2` 原版微软签名二进制（**BSD-2-Clause**），禁止修改任何字节。

## 3. 脚本与编码卫生

- `installer\*.ps1` 必须保存为 **UTF-8 with BOM**（供 Windows PowerShell 5.1 / NSIS 调用）。
- `scripts\*.ps1` 必须声明 `#Requires -Version 7.0` 或保存为 UTF-8 with BOM。
- 每次修改构建/安装脚本后必须运行 `pwsh -File scripts\check-script-hygiene.ps1` 验证通过。
- 前端与文档严禁使用 Emoji，统一使用项目内纯 SVG 矢量图标。
