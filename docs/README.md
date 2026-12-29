# Submixr 公开工程文档索引

本目录保存 Submixr 开源主仓库的工程构建指南、底层协议规格以及品牌视觉规范与矢量资产。

---

## 一、构建与工程指南

| 文档 | 说明 |
|---|---|
| [CI 与构建指南](CI与构建指南.md) | 本地 6 项 CI 门禁运行方法（`scripts\ci.ps1`）、双 Rust workspace 说明及工具链要求 |
| [蓝牙接收验证](蓝牙接收验证.md) | A2DP 接收离线回归、手机试听及异常断开排查 |

---

## 二、协议与硬件规格

| 文档 | 说明 |
|---|---|
| [spec_usbip.md](spec_usbip.md) | 用户态 USB/IP 服务端协议实现细节与数据包结构说明 |
| [spec_uac1.md](spec_uac1.md) | UAC 1.0 虚拟音频设备描述符拓扑与参数规格 |

---

## 三、品牌视觉与设计资产

| 文件 | 说明 |
|---|---|
| [品牌视觉规范](brand/品牌视觉规范.md) | v2.3 谐波分流品牌规范、双色令牌系统、v0.4.1 矢量资产标准与 WCAG AA 对比度门禁 |
| [submixr_apple_svg.html](brand/submixr_apple_svg.html) | 主品牌与四态托盘、双色控件矢量母版原件 |
| [submixr-github-banner.svg](brand/submixr-github-banner.svg) | 1200x630 开源仓库社交预览横幅（含 v0.4.1 版本与特性标识） |
| [submixr-hero-diagram.svg](brand/submixr-hero-diagram.svg) | 1120x400 双策略谐波分流与单 ppm 时钟自愈原理图 |
| `docs\brand\icons\*` | 规范化 9 枚品牌主图标（海洋蓝/黑曜石/陶瓷白）、Wordmark 与四态托盘矢量 |
| `docs\brand\readme\{zh,en}\*` | 中英双语、深浅自适应 README 高精 SVG 横幅、原理图、3x2 六维 Bento、v0.4.1 双窗展示图、三层许可架构图与分割线 |
| `docs\brand\screenshots\*` | `shot_web.py` 采集的深/浅双主题 20 张 2x 实机软件界面截图（覆盖 10 组深浅双主题界面） |

---

## 四、公开验证与辅助脚本

| 脚本 | 用途 |
|---|---|
| `scripts\ci.ps1` | 一键运行 6 项核心门禁（根/桌面测试、Vite 隔离构建、`cargo-deny` 双 workspace 许可检查、脚本编码卫生与版本同步） |
| `scripts\bump-version.ps1` | 同步或核验全部版本清单与两份 `Cargo.lock`（支持 `-Check` 只读核查） |
| `scripts\build-desktop.ps1` | 编译桌面端 Release 二进制（仅校验版本一致，不自动升版） |
| `scripts\check-script-hygiene.ps1` | 校验 `installer\*.ps1` UTF-8 BOM、`scripts\*.ps1` 版本声明、NSIS 宏用法与版本一致性 |
| `scripts\verify-backend.ps1` | 后端功能链路实测脚本 |
| `scripts\verify-paths.ps1` | 运行时音频状态变更路径穷举验证脚本 |
| `scripts\ui-audit\*` | 无头浏览器截图验收、场景图鉴采集与 78 组交互回归脚本套件 |
| `scripts\brand\gen_apple_brand.mjs` | 应用图标与 40 枚托盘 PNG 光栅生成器 |
| `scripts\brand\gen_readme_assets.mjs` | 双语双主题 README 与品牌标准化 SVG 资产生成器 |
| `scripts\brand\sync-github-repo.ps1` | 一键将 README 占位仓库替换为真实 GitHub `owner/repo` |
| `scripts\brand\contrast_check.py` | 双色令牌 WCAG AA 对比度校验脚本 |

---

## 五、分支管理与文档归属

- **Git Flow 分支结构**：
  - `main`：稳定发版分支，每次正式发布伴随带附注的版本标签（如 `v0.4.0`）。
  - `develop`：日常开发集成分支，功能开发从 `develop` 切出 `feature/*` 并回并。
  - 日常缺陷修复从 `develop` 切出 `bugfix/*`，性能优化使用 `feature/*`。分支名按工作内容命名，不使用工具名前缀。
  - `release/X.Y.Z` / `hotfix/*`：按标准 Git Flow 用于发布收敛与线上紧急修复。
- **文档归属**：公开仓维护可复用的工程指南和验证方法。内部计划、评审记录、实测数据与环境快照在独立私有仓库维护。
- **无外部子模块依赖**：
  - 完整克隆即可构建，`scripts\ci.ps1` 门禁与安装包制作均不依赖任何外部私有仓库。
  - 外部贡献者无需额外授权或补充拉取即可完成全部编译、测试与出包流程。
