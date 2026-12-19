# Submixr 项目工程规则

## 分支命名与资料归属

- 从 `develop` 切出 `feature/<主题>` 开发功能或性能优化，使用 `bugfix/<主题>` 修复日常缺陷。发布收敛使用 `release/X.Y.Z`，线上紧急修复从 `main` 切出 `hotfix/<主题>`。主题采用小写英文和连字符，禁止使用 `codex/` 等工具名前缀。
- 公开仓只保留可公开的工程文档、验证方法与发布资产。内部计划、评审清单、实测原始数据和本机快照存放在同级私有仓库，分别提交。推送前检查全部待推送提交中的文件路径。

## 1. 版本号管理规则（手动显式设定）

1. **单一事实来源**：仓库根 `Cargo.toml` 的 `[workspace.package].version` 为唯一版本真源，采用三段式纯数字语义版本 `X.Y.Z`（兼容 Windows PE 版本号与 NSIS `VIProductVersion`）。
2. **手动按迭代升版（禁止编译自动改版本）**：
   - 日常编译（`scripts\build-desktop.ps1`）、构建安装包（`installer\build-installer.ps1`）与 CI 门禁（`scripts\ci.ps1`）均**只校验版本清单一致，不自动递增版本号**，避免污染 Git 工作树与提交历史。
   - 需要发版或进入新迭代时，统一通过 `scripts\bump-version.ps1` 手动显式更新全部清单与 `Cargo.lock`（例如 `pwsh -File scripts\bump-version.ps1 -Version 0.4.0` 或 `-Bump patch`），禁止只修改单个清单文件。

## 2. 三层开源许可边界

- `crates\submixr-virt`、`crates\submixr-audio`、`crates\submixr-dsp`：**Apache-2.0**（严禁引入任何 GPL / LGPL 源码或依赖，必须通过根目录 `cargo deny check licenses`）。
- `apps\desktop`（含 `src-tauri` 与前端界面）：**GPL-3.0-only**（可合规集成 GPL-3.0 第三方源码，必须保留原始版权与许可声明，并在 `THIRD_PARTY_NOTICES.md`、`THIRD_PARTY_CODE_ATTRIBUTION.md` 与 `README.md` / `README.en.md` 完整致谢，不得在桌面端 UI 堆砌冗余声明）。
- `installer\driver\`：`usbip-win2` 原版微软签名二进制（**BSD-2-Clause**），禁止修改任何字节。

## 3. 脚本与编码卫生

- `installer\*.ps1` 必须保存为 **UTF-8 with BOM**（供 Windows PowerShell 5.1 / NSIS 调用）。
- `scripts\*.ps1` 必须声明 `#Requires -Version 7.0` 或保存为 UTF-8 with BOM。
- 每次修改构建/安装脚本后必须运行 `pwsh -File scripts\check-script-hygiene.ps1` 验证通过。
- 前端与文档严禁使用 Emoji，统一使用项目内纯 SVG 矢量图标。
