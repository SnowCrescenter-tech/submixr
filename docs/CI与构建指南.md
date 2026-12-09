# CI 与构建指南

> 版本：2026-11-21 ｜ 适用：`<repo-root>`（Windows / Rust + Tauri v2 + Svelte 5）
> 本文的每个命令与数字都在本机实测过，出处见 §7「实测记录」。

---

## 1. 先理解这个仓库的**两个 workspace**

这是本仓库最容易踩、且踩了最难查的坑。仓库里有**两个互相独立**的 Rust workspace：

| | 根 workspace | 桌面端 workspace |
|---|---|---|
| 位置 | 仓库根 `Cargo.toml` | `apps/desktop/src-tauri/Cargo.toml` |
| 成员 | `crates/submixr-{virt,audio,dsp}` | 仅 `submixr-desktop` |
| 许可 | Apache-2.0 | GPL-3.0-only |
| `windows` crate | 0.62 | 0.61 |
| 需要的 rustc | **1.88**（`rust-version = "1.88"`） | **≥ 1.89**（tauri-build 2.6.x / tauri-utils 2.9.x 要求） |
| 本地工具链 | 默认 stable（当前 1.88） | **必须** `1.95-x86_64-pc-windows-msvc` |
| 测试数 | 305 | 111 passed / 2 ignored |

桌面端 `Cargo.toml` 里有一个**空的 `[workspace]` 表**，这是刻意的：

```toml
# 独立 workspace 根：不并入仓库根 workspace。
# 原因：tauri 2.x 对 rustc 要求与根 workspace 的 rust-version=1.88 冲突，
# 且根 workspace 的 windows 0.62 与 tauri 需要的 windows 0.61 会产生 duplicate crate。
[workspace]
```

**后果**：在仓库根跑 `cargo test --workspace` **不会**测到桌面端；反之在桌面端目录跑也不覆盖 crates/。所以门禁必须两处各跑一次。

### 1.1 为什么桌面端必须 `rustup run 1.95`

默认 stable 是 **1.88**，直接在桌面端目录 `cargo test` 会失败：

```
error: rustc 1.88.0 is not supported by the following packages
```

`Cargo.toml` 里虽然写了 `rust-version = "1.88"`，但那是**包自身**的声明，不满足依赖的**传递性**要求。必须显式切工具链：

```powershell
cd apps\desktop\src-tauri
rustup run 1.95-x86_64-pc-windows-msvc cargo test --release
```

确认工具链已安装：

```powershell
rustup toolchain list
# stable-x86_64-pc-windows-msvc (active, default)
# 1.95-x86_64-pc-windows-msvc          ← 必须有这一行
```

没有就装：

```powershell
rustup toolchain install 1.95-x86_64-pc-windows-msvc
```

> `scripts/ci.ps1` 会自动探测已安装的 1.95（也接受 `-DesktopToolchain` 或环境变量 `SUBMIXR_DESKTOP_TOOLCHAIN` 指定）。它会优先精确匹配 `1.95-x86_64-pc-windows-msvc`，其次任何 `>= 1.95` 的已装工具链。**找不到时不会让 cargo 去吐乱码**，而是直接给出 `rustup toolchain install ...` 提示并记 SKIP。

### 1.2 前端是桌面端编译的**硬依赖**（干净 clone 必看）

`apps/desktop/src-tauri/tauri.conf.json` 里：

```json
"build": { "frontendDist": "../dist" }
```

`build.rs` 只有一行 `tauri_build::build()`，而 `tauri-codegen` 在 release/test 构建时会**校验该目录存在**，不存在就直接 panic：

```
The `frontendDist` configuration is set to `"../dist"` but this path doesn't exist
```

而 `apps/desktop/dist/` 在 `.gitignore` 里 → **干净 clone 上桌面端 `cargo test` 连编译都过不去**。

解法（二选一，`ci.ps1` 已自动处理第一种）：

```powershell
# 先建出 dist/
cd apps\desktop; npm ci; npm run build
# 之后再跑桌面端测试
```

`ci.ps1` 的 `Ensure-FrontendDist` 会在桌面端测试前检查 `dist/` 是否存在，缺失则自动补跑一次 `npm run build`（产物是被 gitignore 的构建输出，不算改源码）。

---

## 2. 本地：一条命令跑全部门禁

```powershell
pwsh -File scripts\ci.ps1
```

5 项门禁，顺序固定，**逐项计时**，**任一项失败也会跑完后续项**，最后统一汇总并给退出码。

| # | 门禁 | 实际命令 | 本机耗时 |
|---|---|---|---|
| 1/5 | 根 workspace 测试 | `cargo test --workspace --release` | 2.5s（热缓存；含编译 1–2 min） |
| 2/5 | 桌面端测试 | `rustup run 1.95-... cargo test --release`（cwd=`apps/desktop/src-tauri`） | 11.4s（热缓存；首次编译 3–5 min） |
| 3/5 | 前端构建 | `npm run build`（cwd=`apps/desktop`） | 2.9s |
| 4/5 | 根许可门禁 | `cargo deny check licenses` | 0.4s |
| 5/5 | 桌面端许可门禁 | 同上，cwd=`apps/desktop/src-tauri` | 1.9s |

**退出码**：

| 码 | 含义 |
|---|---|
| `0` | 全绿 |
| `1` | 至少一项 FAIL / TIMEOUT |
| `2` | 没有失败，但有 SKIP —— 即某项门禁**实际未执行**（工具链/依赖缺失、被 `-Skip`）。CI 里应视为失败 |

### 2.1 常用参数

```powershell
# 只跑许可门禁（改文档/依赖时最快）
pwsh -File scripts\ci.ps1 -Skip root-test,desktop-test,frontend-build

# 改前端时跳过两个 Rust 测试
pwsh -File scripts\ci.ps1 -Skip root-test,desktop-test

# 单独调超时（秒）
pwsh -File scripts\ci.ps1 -TimeoutRootTest 1800 -TimeoutDesktopTest 3600

# 换桌面端工具链
pwsh -File scripts\ci.ps1 -DesktopToolchain 1.95-x86_64-pc-windows-msvc

# 关闭只读自检（见 §2.3）
pwsh -File scripts\ci.ps1 -VerifyReadOnly $false
```

> **`-Skip` 的坑**：`pwsh -File` 不会把 `a,b` 拆成数组（会当成单个字符串 `"a,b"`）。脚本内部已显式按逗号拆分，所以 `-Skip root-test,desktop-test` 和 `-Skip "root-test, desktop-test"` 都有效。

### 2.2 日志

每次运行都会新建 `logs/ci/<runId>/`（`runId` = `yyyyMMdd-HHmmss`，已在 `.gitignore` 内）：

```
logs/ci/20261121-000449/
├── 01-root-test.stdout.log
├── 01-root-test.stderr.log
├── 02-desktop-test.stdout.log
├── ...
├── 05-deny-desktop.stdout.log
└── summary.txt
logs/ci/last-summary.txt        ← 最近一次的汇总，方便直接贴进报告
```

失败时终端只打印日志**尾部**（FAIL 30 行 / PASS 6 行），完整内容在日志文件里。

### 2.3 「只读于源码」是什么意思

`scripts/ci.ps1` 只调用检查类命令，自身只写 `logs/ci/`。它**不修改** `crates/`、`apps/` 下任何源文件。

但它会刷新两类**被 gitignore 的构建缓存**——这是被调用工具自己的行为，不是脚本改源码：

- `target/`、`apps/desktop/src-tauri/target/`（cargo 编译产物）
- `apps/desktop/dist/`（`npm run build` 产物）

脚本默认开启 `-VerifyReadOnly`：运行前后各取一次 `git status --porcelain --untracked-files=no` 快照，若有受跟踪文件变化就打印 **WARN** 并列出差异（仅提示，不影响退出码）。它**无法区分**是脚本造成的还是队友并发编辑造成的——这个仓库有多个 agent 并行改代码，看到 WARN 先用 `git status` 确认。

### 2.4 偶发失败：3 个「实时性测试」是抖动源

> **这一节是给后来者省时间的：看到这 3 个测试红了，先别怀疑自己的改动。**

根 workspace 里有 3 个基于 **wall-clock（墙钟）** 的测试。它们断言的是「**puller 线程在 `sleep(30~40ms)` 之后已经跑过若干轮**」——判断依据是这段真实经过的时间，而不是任何同步信号：

| 测试 | 位置 | 断言的内容 |
|---|---|---|
| `fanout::tests::engine_start_stop_lifecycle` | `crates/submixr-audio/src/fanout.rs:1166` | 启动后 `sleep(40ms)`，`stats.pull_iterations > 0`（「puller 应已跑过多轮」） |
| `fanout::tests::source_underrun_is_counted` | `crates/submixr-audio/src/fanout.rs:1262` | 空音源 + `sleep(30ms)`，`stats.source_underruns > 0`（「空音源应记录欠载」） |
| `mic_chain::tests::wait_until_running_succeeds_when_set` | `crates/submixr-audio/src/mic_chain.rs:529` | 置位后 `wait_until_running(500ms)` 必须返回 true |

**它们在满载机器上会假失败，与代码正确性无关。** 依据（都实测过）：

- 本机 100% CPU 时**复现 2–3 个失败**；主动打满负载后复现 2 个。
- 同一份代码、同样命令，在空闲机器上 **100% 通过**（根 workspace `305 passed / 0 failed`）。
- 这 3 个测试单独复跑**全部通过**。

机器上跑着编译、其它 agent 的构建、杀毒扫描时都可能触发。`ci.ps1` 对测试类门禁默认 `-TestRetries 1`：失败会重试一次，重试通过则记为 **`PASS*`（PASS-FLAKY）** 并在汇总里单独列出抖动项 —— 不隐藏，只降噪。若你确认是负载问题也可以直接复跑：

```powershell
cargo test --release -p submixr-audio --lib -- fanout:: mic_chain::
```

真要让它们稳定，应该改测试（用条件变量替代 `sleep` 断言）—— 但那属于业务代码，不在 CI 任务范围内。

---

## 3. CI：GitHub Actions

工作流在 `.github/workflows/ci.yml`，`runs-on: windows-latest`。触发：push/PR 到 `master`/`main`，以及手动 `workflow_dispatch`；同一分支重复触发会取消旧运行。

4 个 job，与本地 5 项门禁对应：

| job | 对应本地步骤 | 说明 |
|---|---|---|
| `frontend` | 3/5 | `npm ci` + `npm run build`，**产物 dist 上传为 artifact** |
| `root-tests` | 1/5 | stable 工具链，`cargo test --workspace --release --locked` |
| `desktop-tests` | 2/5 | **`needs: frontend`**，下载 dist artifact，装 1.95，`cargo test --release --locked` |
| `licenses` | 4/5 + 5/5 | 装 cargo-deny 0.21.0，根 + 桌面端各跑一次 |

### 3.1 为什么 `desktop-tests` 必须 `needs: frontend`

见 §1.2：桌面端编译期硬依赖 `apps/desktop/dist` 存在，而它被 gitignore。所以 CI 上**前端必须先构建**，再 download artifact 给桌面端 job。

> 如果你的 CI 报 `The frontendDist configuration is set to "../dist" but this path doesn't exist`，检查的正是这里。

### 3.2 为什么桌面端用 `cargo test` 而不是 `cargo build`

这是刻意的，三条理由（同样写在 workflow 注释里）：

1. 桌面端 test profile 已经把 tauri 的编译期资源全部跑一遍（`build.rs` → `tauri_build::build()`、`tauri-codegen` 嵌 dist/），`cargo test --release` 相比 `cargo build --release` 只多链接一个测试二进制，**覆盖率等价而墙钟更短**。
2. 端到端 `tauri build`（出 NSIS 安装包）在 CI 上**不可行也不必要**：需要 NSIS + 驱动二进制（`installer/driver/*.sys|.cat|.inf` 非公开产物），且整套安装/卸载验证需要真实声卡与管理员权限，属"真机交付"，不属于门禁。
3. 出包由 `installer\build-installer.ps1` 在真机完成（另见 `docs/P1-B` 报告）。

### 3.3 缓存

- cargo：`Swatinem/rust-cache@v2`，两个 workspace 分别用 `workspaces: '. -> target'` 与 `'apps/desktop/src-tauri -> target'`（共享 `~/.cargo`，target 目录各自独立）。
- 前端：`actions/setup-node@v4` 的 `cache: npm` + `cache-dependency-path: apps/desktop/package-lock.json`。
- 固定 `cargo-deny@0.21.0`：`deny.toml` 的注释写死了"配置格式针对 cargo-deny 0.21.0"，升级需同步改两处并本地复验。

### 3.4 WebView2 / NSIS

- WebView2：`windows-latest` **自带**，无需额外步骤。
- NSIS：**不需要** —— 因为 CI 不跑 `tauri build`（§3.2）。若将来要加打包 job，需自装 NSIS 并改用自托管 runner。

### 3.5 本地复现 CI 的一步

CI 上 `--locked` 而本地脚本没加（避免开发时被 lockfile 卡住）。要完全对齐：

```powershell
cargo test --workspace --release --locked
cd apps\desktop\src-tauri; rustup run 1.95-x86_64-pc-windows-msvc cargo test --release --locked
```

两个 `Cargo.lock` 都已入库，`--locked` 本地实测可用。

---

## 4. 常见失败与修法

### 4.1 `rustc 1.88.0 is not supported by the following packages`

**位置**：`[2/5] 桌面端测试`
**原因**：用了默认 stable（1.88），桌面端需要 ≥ 1.89。
**修**：

```powershell
rustup toolchain install 1.95-x86_64-pc-windows-msvc
# ci.ps1 会自动探测；也可显式指定
pwsh -File scripts\ci.ps1 -DesktopToolchain 1.95-x86_64-pc-windows-msvc
```

### 4.2 `The frontendDist configuration is set to "../dist" but this path doesn't exist`

**位置**：`[2/5] 桌面端测试`，编译期 panic
**原因**：干净 clone 没有 `apps/desktop/dist/`（被 gitignore），见 §1.2。
**修**：`cd apps\desktop; npm ci; npm run build`。`ci.ps1` 通常已自动补建；若它报"自动补建前端构建失败"，看 `logs/ci/<runId>/desktop-test-frontend-dist-bootstrap.*.log`。

### 4.3 `error: no such command: deny`

**位置**：`[4/5]` / `[5/5]`
**原因**：没装 cargo-deny。
**修**：

```powershell
cargo install cargo-deny --locked
# 或
winget install EmbarkStudios.cargo-deny
cargo deny --version    # 期望 0.21.0
```

### 4.4 许可门禁报 `license-not-encountered` 警告

**不是失败**。这是说 `deny.toml` 的 `allow` 列表里某条许可这次没被任何依赖命中（例如只改了部分依赖）。退出码仍是 0，`licenses ok` 才是判据。

### 4.5 `fanout::tests::engine_start_stop_lifecycle` 等 3 个测试偶发失败

**不是你的改动引起的**，见 §2.4。先确认机器负载，复跑一次；`ci.ps1` 已内置重试并会标为 `PASS*`。

### 4.6 桌面端许可门禁找不到 `deny.toml`

在 `apps/desktop/src-tauri` 目录下运行时，cargo-deny 会**向上查找**仓库根的 `deny.toml`（其中 `exceptions` 已为 `submixr-desktop` 授权 `GPL-3.0-only`）。若手工在别处跑，需显式指定：

```powershell
cd apps\desktop\src-tauri
cargo deny --config ../../../deny.toml --manifest-path Cargo.toml check licenses
```

### 4.7 `-Skip a,b` 不生效

`pwsh -File` 的参数绑定限制，脚本内部已按逗号拆分修好。若是你自己写的脚本遇到，需同样处理。

---

## 5. 不要做的事

- **不要**把桌面端并进根 workspace：会让 `windows` 0.62/0.61 冲突、且 rustc 要求互斥（§1）。
- **不要**在根目录用 `cargo test --workspace` 期望覆盖桌面端 —— 覆盖不到。
- **不要**为了跑桌面端测试去降级 `rust-version` 或改 `tauri` 版本 —— 那是 `Cargo.toml` 里已被实测标注过的雷（`~2.11` 必须带 `~`，默认 feature 里的 `compression` 会让页面脚本静默不执行）。
- **不要**把 `apps/desktop/dist/` 或 `node_modules/` 提交进仓库。

---

## 6. 一键构建（出包）、编译自动升版与 CI 的关系

CI **不做出包，也不改版本号**（`scripts\ci.ps1` 严格只读）。可分发二进制编译与真机出包走以下两条入口，且**每次重新编译默认自动递增 `patch` 版本号（`X.Y.Z -> X.Y.(Z+1)`）**：

```powershell
# 仅重新编译桌面端 Release 二进制（默认自动 patch + 1）
pwsh -File scripts\build-desktop.ps1

# 一键编译并打 NSIS 安装包（默认自动 patch + 1）
pwsh -File installer\build-installer.ps1

# 按需升级 minor / major 或指定版本
pwsh -File installer\build-installer.ps1 -Bump minor
pwsh -File installer\build-installer.ps1 -Version 0.4.0

# 仅排查问题临时复用当前版本（不递增版本号）
pwsh -File scripts\build-desktop.ps1 -NoBump
pwsh -File installer\build-installer.ps1 -NoBump
```

注意两条入口内部均会先调用 `scripts\bump-version.ps1` 统一同步全部版本清单，再使用 `rustup run 1.95 cargo build --release`（默认 stable 1.88 会失败）。详细工程规则见仓库根目录 `AGENTS.md`。

> 踩坑预警：本仓库有多个任务并行改代码。跑门禁前若看到 `git status` 有未提交改动，先确认是不是队友的半成品 —— 那种情况下编译失败**不代表你的改动有问题**。

---

## 7. 实测记录（2026-11-21 00:04，本机）

命令：`pwsh -File scripts\ci.ps1`

```
Submixr CI 门禁
  仓库      : <repo-root>
  运行 ID    : 20261121-000449
  日志目录   : <repo-root>\logs\ci\20261121-000449
  PowerShell : 7.5.12
  cargo      : cargo 1.88.0 (873a06493 2025-05-10)
  桌面工具链 : 1.95-x86_64-pc-windows-msvc
  node       : v24.19.0
  cargo-deny : cargo-deny 0.21.0
  工具链检查 : OK（桌面端将使用 1.95-x86_64-pc-windows-msvc）

[1/5] 根 workspace 测试          PASS     2.5s
[2/5] 桌面端测试（必须 1.95）    PASS    11.4s
[3/5] 前端构建（vite）           PASS     2.9s
[4/5] 根 workspace 许可门禁      PASS     0.4s
[5/5] 桌面端许可门禁             PASS     1.9s

合计 : 5 项 | 通过 5 | 失败 0 | 跳过 0
总耗时: 19.3s
只读自检: OK —— 运行期间没有修改任何受跟踪文件
退出码: 0（全绿）
```

从日志提取的真实测试数：

- 根 workspace：`130 + 72 + 96 + 4 + 3 = 305 passed, 0 failed`
- 桌面端：`111 passed, 0 failed, 2 ignored`

**已验证的异常路径**：

| 场景 | 注入方式 | 结果 |
|---|---|---|
| 工具链缺失优雅报错 | `-DesktopToolchain 1.99-...` | SKIP + 「指定的工具链未安装…请运行 `rustup toolchain install`」，退出码 2，**无 cargo 乱码** |
| 失败后继续跑完 | `-TimeoutRootTest 1` | 1/5 TIMEOUT，其余 3 项仍执行完毕，退出码 1 |
| 超时 kill 进程树 | 同上 | 1.4s 后整树终止，无残留进程 |
| `-Skip a,b` | `-Skip root-test,desktop-test` | 正确拆成 2 项 |
| 只读 | 完整跑一次后 `git status` | 无受跟踪文件改动 |

**注意**：以上耗时是**热缓存**（`target/` 已存在）。干净 clone 首次约 **4–7 分钟**（桌面端首次编译最慢，3–5 min）。
