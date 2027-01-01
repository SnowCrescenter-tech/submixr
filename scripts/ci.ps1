#Requires -Version 7.0
<#
.SYNOPSIS
    Submixr 全部门禁一键运行（本地版 CI 门禁）。

.DESCRIPTION
    按固定顺序执行 6 项门禁，逐项计时；任一项失败都不会中断后续项，
    最后统一汇总并给出退出码：

        0 = 全绿（全部 PASS）
        1 = 至少一项 FAIL / TIMEOUT
        2 = 没有失败，但有 SKIP（前置条件缺失，该项门禁实际未执行）

    6 项门禁：
        [1/6] 根 workspace 测试            cargo test --workspace --release
        [2/6] 桌面端测试（1.95 工具链）    rustup run 1.95-... cargo test --release
        [3/6] 前端构建                     npm run build（vite）
        [4/6] 根 workspace 许可门禁        cargo deny check licenses
        [5/6] 桌面端许可门禁               cargo deny check licenses（独立 workspace）
        [6/6] 脚本卫生与版本同步           PowerShell BOM / 编码 / NSIS 宏 / 版本清单一致性

    为什么桌面端必须单独跑、且必须换工具链：见 docs/CI与构建指南.md §1。

    本脚本对**源码只读**：只调用 cargo / rustup / npm / git 的检查类命令，
    自身只写日志到 logs/ci/<runId>/（已在 .gitignore 中）。它不修改
    crates/、apps/ 下的任何源文件；target/ 与被调用工具自刷新的构建缓存除外。

    ★ 前端构建写**独立输出目录** apps/desktop/dist-ci，不碰 apps/desktop/dist：
      dist/ 是 `installer\\build-installer.ps1` 出包时的嵌入源（tauri-build 在
      编译期把它烘进 exe）。历史上两者共用同一个目录，导致"出包之后 CI 又重写
      了 dist/"这种难解释的时间线（2026-11-22 实遇到：setup.exe 比 dist 旧 107 秒）。
      Vite 输出是确定性的、那次字节级核对无漂移，但**能用目录隔离消除歧义，
      就不该靠"恰好确定性"来担保**。dist-ci/ 已在 .gitignore 中。

.PARAMETER Skip
    要显式跳过的门禁 Id。可用 Id：root-test, desktop-test, frontend-build,
    deny-root, deny-desktop, script-hygiene（注意门禁编号 [i/6] 不会因 Skip 而变化）。
    多个 Id 用逗号分隔：-Skip root-test,desktop-test

.PARAMETER TestRetries
    测试类门禁（root-test / desktop-test）失败后的重试次数，默认 1。
    与其它步骤不同，这一步失败**会**重跑一次：根 workspace 里有 3 个基于
    wall-clock 的实时性测试（fanout::engine_start_stop_lifecycle /
    fanout::source_underrun_is_counted / mic_chain::wait_until_running_succeeds_when_set），
    它们断言"睡 30-40ms 后 puller 已跑过若干轮"，机器满载时会假失败。
    重试后通过则状态记为 PASS-FLAKY 并在汇总里单独列出——不隐藏，只降噪。

.PARAMETER DesktopToolchain
    桌面端使用的 rustup 工具链名。默认从已安装工具链里自动探测 1.95。
    也可用环境变量 SUBMIXR_DESKTOP_TOOLCHAIN 指定。

.PARAMETER TimeoutRootTest / TimeoutDesktopTest / TimeoutFrontendBuild / TimeoutCargoDeny
    单项超时（秒）。到点会 kill 整棵进程树并记 TIMEOUT。

.PARAMETER LogRoot
    日志根目录，默认 logs/ci（相对仓库根）。

.PARAMETER VerifyReadOnly
    默认开启：运行前后各取一次 git 工作区快照，若受跟踪的源文件发生变化就打印
    WARN（仅提示，不影响退出码）。用来证明/排查"门禁到底改了没改源码"。

.EXAMPLE
    pwsh -File scripts/ci.ps1

.EXAMPLE
    # 只跑根 workspace 测试与两个许可门禁（改前端时可这样省时间）
    pwsh -File scripts/ci.ps1 -Skip desktop-test,frontend-build

.EXAMPLE
    # 工具链装在自定义名字下时
    pwsh -File scripts/ci.ps1 -DesktopToolchain 1.95-x86_64-pc-windows-msvc
#>
[CmdletBinding()]
param(
    [string[]] $Skip = @(),
    [int]      $TestRetries = 1,
    [string]   $DesktopToolchain = $env:SUBMIXR_DESKTOP_TOOLCHAIN,
    [int]      $TimeoutRootTest = 1200,
    [int]      $TimeoutDesktopTest = 2400,
    [int]      $TimeoutFrontendBuild = 600,
    [int]      $TimeoutCargoDeny = 300,
    [string]   $LogRoot = 'logs/ci',
    [bool]     $VerifyReadOnly = $true
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# `pwsh -File` 不会把 `-Skip a,b` 拆成数组（会当成单个字符串 'a,b'），
# 所以这里显式拆一次；同时兼容 -Command 调用时已经是数组的情况。
$Skip = @(
    if ($Skip) {
        $Skip | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ }
    }
)

# 让 cargo 输出稳定、可复制（关闭颜色与 backtrace）
$env:CARGO_TERM_COLOR = 'never'
$env:RUST_BACKTRACE = '0'
$env:RUSTUP_TOOLCHAIN = $null

# ---------------------------------------------------------------------------
# 路径与运行环境
# ---------------------------------------------------------------------------
$ScriptDir = $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($ScriptDir)) { $ScriptDir = (Get-Location).Path }
$RepoRoot        = Split-Path -Parent $ScriptDir
$DesktopRoot     = Join-Path $RepoRoot 'apps/desktop'
$DesktopSrcTauri = Join-Path $DesktopRoot 'src-tauri'
$RunId           = Get-Date -Format 'yyyyMMdd-HHmmss'
$LogDir          = Join-Path (Join-Path $RepoRoot $LogRoot) $RunId

# ---------------------------------------------------------------------------
# 小工具
# ---------------------------------------------------------------------------
function Format-Duration {
    param([double] $Seconds)
    if ($Seconds -lt 60) { return ('{0:N1}s' -f $Seconds) }
    $minutes = [int][math]::Floor($Seconds / 60)
    return ('{0}m {1:N1}s' -f $minutes, ($Seconds - $minutes * 60))
}

function Get-CommandExe {
    <# 只解析真正的可执行文件（排除 .ps1 等脚本，Start-Process 无法直接执行） #>
    param(
        [Parameter(Mandatory)][string] $Name,
        [string[]] $Fallbacks = @()
    )
    foreach ($candidate in @($Name) + $Fallbacks) {
        $cmd = Get-Command -Name $candidate -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($cmd -and $cmd.Source) { return $cmd.Source }
    }
    return $null
}

function Resolve-DesktopToolchain {
    <# 返回已安装且满足桌面端要求的工具链名；没有就返回 $null 并给出原因。 #>
    param([string] $Explicit, [string] $RustupPath)

    if (-not $RustupPath) {
        return [pscustomobject]@{
            Toolchain = $null
            Reason    = 'rustup 不在 PATH 上。桌面端必须用 1.95 工具链构建：先装 https://rustup.rs ，再 `rustup toolchain install 1.95-x86_64-pc-windows-msvc`。'
        }
    }

    $installed = @()
    try {
        $installed = @(& $RustupPath toolchain list 2>$null |
            ForEach-Object { ($_ -split '\s+')[0] } |
            Where-Object { $_ })
    } catch {
        $installed = @()
    }

    if ($Explicit) {
        if ($installed -contains $Explicit) {
            return [pscustomobject]@{ Toolchain = $Explicit; Reason = $null }
        }
        return [pscustomobject]@{
            Toolchain = $null
            Reason    = ('指定的工具链 `{0}` 未安装。已安装：{1}。请运行 `rustup toolchain install {2}`。' -f
                $Explicit, (@($installed) -join ', '), $Explicit)
        }
    }

    # 优先精确匹配 x86_64-pc-windows-msvc 的 1.95，其次任何 >= 1.95 的版本
    $preferred = @('1.95-x86_64-pc-windows-msvc', '1.95')
    foreach ($name in $preferred) {
        if ($installed -contains $name) {
            return [pscustomobject]@{ Toolchain = $name; Reason = $null }
        }
    }
    $fuzzy = @($installed | Where-Object { $_ -match '^1\.(9[5-9]|[1-9][0-9])' } | Sort-Object)
    if ($fuzzy.Count -gt 0) {
        return [pscustomobject]@{ Toolchain = $fuzzy[-1]; Reason = $null }
    }

    return [pscustomobject]@{
        Toolchain = $null
        Reason    = ('未安装 1.95 工具链（桌面端 tauri-build 2.6.x / tauri-utils 2.9.x 要求 rustc ≥ 1.89，' +
                     '默认 stable 1.88 会直接报 `rustc 1.88.0 is not supported by the following packages`）。' +
                     '请运行 `rustup toolchain install 1.95-x86_64-pc-windows-msvc`。已安装：{0}。' -f
                     $(if ($installed.Count) { $installed -join ', ' } else { '<无>' }))
    }
}

function Get-GitTrackedSnapshot {
    $git = Get-CommandExe -Name 'git'
    if (-not $git) { return $null }
    try {
        $lines = @(& $git -C $RepoRoot status --porcelain --untracked-files=no 2>$null)
        return ($lines -join "`n")
    } catch {
        return $null
    }
}

function Get-LogTail {
    param([string] $Path, [int] $Lines = 20)
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { return @() }
    try {
        $content = @(Get-Content -LiteralPath $Path -Encoding utf8 -ErrorAction SilentlyContinue)
    } catch {
        return @()
    }
    if ($content.Count -eq 0) { return @() }
    return @($content | Select-Object -Last $Lines)
}

function Write-StepTail {
    param([string] $StdOutPath, [string] $StdErrPath, [bool] $Failed)
    $lines = if ($Failed) { 30 } else { 6 }
    $out = @(Get-LogTail -Path $StdOutPath -Lines $lines)
    $err = @(Get-LogTail -Path $StdErrPath -Lines $lines)
    if ($out.Count -gt 0) {
        Write-Host '  --- stdout 尾部 ---' -ForegroundColor DarkGray
        foreach ($line in $out) { Write-Host ("  " + $line) }
    }
    if ($err.Count -gt 0) {
        Write-Host '  --- stderr 尾部 ---' -ForegroundColor DarkGray
        foreach ($line in $err) { Write-Host ("  " + $line) -ForegroundColor $(if ($Failed) { 'DarkYellow' } else { 'Gray' }) }
    }
}

function Invoke-External {
    <# 跑一个外部命令，输出重定向到文件（避免管道死锁），带超时与整树 kill。 #>
    param(
        [Parameter(Mandatory)][string] $FilePath,
        [string[]] $Arguments = @(),
        [Parameter(Mandatory)][string] $WorkingDirectory,
        [Parameter(Mandatory)][int] $TimeoutSeconds,
        [Parameter(Mandatory)][string] $StdOutPath,
        [Parameter(Mandatory)][string] $StdErrPath
    )

    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    $timedOut = $false
    $exitCode = $null

    $proc = Start-Process -FilePath $FilePath `
        -ArgumentList $Arguments `
        -WorkingDirectory $WorkingDirectory `
        -RedirectStandardOutput $StdOutPath `
        -RedirectStandardError $StdErrPath `
        -PassThru -NoNewWindow

    if (-not $proc.WaitForExit($TimeoutSeconds * 1000)) {
        $timedOut = $true
        try { & taskkill.exe /PID $proc.Id /T /F 2>$null | Out-Null } catch { }
        [void]$proc.WaitForExit(15000)
        $exitCode = $null
    } else {
        $exitCode = $proc.ExitCode
    }
    $stopwatch.Stop()

    return [pscustomobject]@{
        TimedOut  = $timedOut
        ExitCode  = $exitCode
        Seconds   = $stopwatch.Elapsed.TotalSeconds
        StdOut    = $StdOutPath
        StdErr    = $StdErrPath
    }
}

function Write-StepHeader {
    param([int] $Index, [int] $Total, [string] $Title, [string] $Hint)
    Write-Host ''
    Write-Host ('=' * 78) -ForegroundColor DarkGray
    Write-Host ("[$Index/$Total] $Title") -ForegroundColor Cyan
    if ($Hint) { Write-Host ("         {0}" -f $Hint) -ForegroundColor DarkGray }
    Write-Host ('=' * 78) -ForegroundColor DarkGray
}

function Ensure-FrontendDist {
    <#
        桌面端编译期硬依赖 apps/desktop/dist 存在。

        证据（tauri-codegen/src/context.rs，release/test 构建走 else 分支）：
            FrontendDist::Directory(path) => {
                if !assets_path.exists() {
                    panic!("The `frontendDist` configuration is set to ... but this path doesn't exist")
                }
            }
        而 tauri.conf.json 写的是 "frontendDist": "../dist"，且 .gitignore 排除了
        /apps/desktop/dist/ —— 所以**干净 clone 上桌面端 cargo test 会直接编译失败**。

        本函数只在缺失时补建：跑一次 npm run build（产物是被 gitignore 的构建输出，
        不是源码改动）。已存在则直接返回，不做任何事。
    #>
    param($Context, [int] $TimeoutSeconds, [string] $Tag)

    $distPath = Join-Path $Context.DesktopRoot 'dist'
    if (Test-Path -LiteralPath $distPath) { return [pscustomobject]@{ Ok = $true; Built = $false } }

    Write-Host ('  注意: apps/desktop/dist 不存在（干净 clone 常见）—— 桌面端编译期硬依赖它，先补跑前端构建。') -ForegroundColor Yellow
    if (-not $exeNpm) {
        return [pscustomobject]@{ Ok = $false; Reason = 'apps/desktop/dist 缺失且 npm 不可用：请先 `cd apps/desktop; npm ci; npm run build`。' }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $Context.DesktopRoot 'node_modules'))) {
        return [pscustomobject]@{ Ok = $false; Reason = 'apps/desktop/dist 与 node_modules 都缺失：请先 `cd apps/desktop; npm ci; npm run build`。' }
    }

    $outPath = Join-Path $LogDir ('{0}-frontend-dist-bootstrap.stdout.log' -f $Tag)
    $errPath = Join-Path $LogDir ('{0}-frontend-dist-bootstrap.stderr.log' -f $Tag)
    $run = Invoke-External -FilePath $exeNpm -Arguments @('run', 'build') `
        -WorkingDirectory $Context.DesktopRoot -TimeoutSeconds $TimeoutSeconds `
        -StdOutPath $outPath -StdErrPath $errPath
    if ($run.ExitCode -eq 0 -and (Test-Path -LiteralPath $distPath)) {
        Write-Host ('  已补建 dist/（耗时 {0}）' -f (Format-Duration $run.Seconds)) -ForegroundColor DarkGray
        return [pscustomobject]@{ Ok = $true; Built = $true }
    }
    return [pscustomobject]@{
        Ok     = $false
        Reason = ('apps/desktop/dist 缺失，自动补建前端构建失败（退出码 {0}）：见 {1}' -f $run.ExitCode, $outPath)
    }
}

# ---------------------------------------------------------------------------
# 环境侦察（打印进报告，便于复现）
# ---------------------------------------------------------------------------
$exeCargo  = Get-CommandExe -Name 'cargo'
$exeRustup = Get-CommandExe -Name 'rustup'
$exeDeny   = Get-CommandExe -Name 'cargo-deny'
$exeNode   = Get-CommandExe -Name 'node'
$exeNpm    = Get-CommandExe -Name 'npm' -Fallbacks @('npm.cmd', 'npm.exe')
$exeGit    = Get-CommandExe -Name 'git'

$toolchain     = Resolve-DesktopToolchain -Explicit $DesktopToolchain -RustupPath $exeRustup
$readOnlyStart = if ($VerifyReadOnly) { Get-GitTrackedSnapshot } else { $null }

$context = [pscustomobject]@{
    RepoRoot        = $RepoRoot
    DesktopRoot     = $DesktopRoot
    DesktopSrcTauri = $DesktopSrcTauri
    Toolchain       = $toolchain.Toolchain
    Timeouts        = [pscustomobject]@{
        RootTest      = $TimeoutRootTest
        DesktopTest   = $TimeoutDesktopTest
        FrontendBuild = $TimeoutFrontendBuild
        CargoDeny     = $TimeoutCargoDeny
    }
}

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null

Write-Host ''
Write-Host 'Submixr CI 门禁' -ForegroundColor White
Write-Host ('  仓库      : {0}' -f $RepoRoot)
Write-Host ('  运行 ID    : {0}' -f $RunId)
Write-Host ('  日志目录   : {0}' -f $LogDir)
Write-Host ('  PowerShell : {0}' -f $PSVersionTable.PSVersion)
if ($exeCargo)  { Write-Host ('  cargo      : {0}' -f ((& $exeCargo --version 2>$null) -join ' ')) } else { Write-Host '  cargo      : <未安装>' }
if ($exeRustup) { Write-Host ('  桌面工具链 : {0}' -f $(if ($toolchain.Toolchain) { $toolchain.Toolchain } else { '<缺失>' })) } else { Write-Host '  桌面工具链 : <rustup 未安装>' }
if ($exeNode)   { Write-Host ('  node       : {0}' -f ((& $exeNode --version 2>$null) -join ' ')) } else { Write-Host '  node       : <未安装>' }
if ($exeDeny)   { Write-Host ('  cargo-deny : {0}' -f ((& $exeDeny --version 2>$null) -join ' ')) } else { Write-Host '  cargo-deny : <未安装>' }

if ($toolchain.Toolchain) {
    Write-Host ('  工具链检查 : OK（桌面端将使用 {0}）' -f $toolchain.Toolchain) -ForegroundColor DarkGray
} else {
    Write-Host '  工具链检查 : 缺失' -ForegroundColor Yellow
    Write-Host ('               {0}' -f $toolchain.Reason) -ForegroundColor Yellow
}

# ---------------------------------------------------------------------------
# 门禁定义
# ---------------------------------------------------------------------------
$steps = @(
    [pscustomobject]@{
        Id        = 'root-test'
        Title     = '根 workspace 测试'
        Hint      = 'cargo test --workspace --release   （crates/submixr-{virt,audio,dsp}）'
        Retryable = $true
        Route     = {
            param($ctx)
            if (-not $exeCargo) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = 'cargo 不在 PATH 上：请先安装 Rust 工具链（https://rustup.rs）。' }
            }
            if (-not (Test-Path -LiteralPath (Join-Path $ctx.RepoRoot 'Cargo.toml'))) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = ('仓库根缺少 Cargo.toml：{0}' -f $ctx.RepoRoot) }
            }
            return [pscustomobject]@{ Status = 'RUN'; Spec = [pscustomobject]@{
                FilePath         = $exeCargo
                Arguments        = @('test', '--workspace', '--release')
                WorkingDirectory = $ctx.RepoRoot
                Timeout          = $ctx.Timeouts.RootTest
            } }
        }
    }

    [pscustomobject]@{
        Id        = 'desktop-test'
        Title     = '桌面端测试（独立 workspace，必须 1.95 工具链）'
        Hint      = 'cd apps/desktop/src-tauri; rustup run 1.95-... cargo test --release'
        Retryable = $true
        Route     = {
            param($ctx)
            if (-not $ctx.Toolchain) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = $toolchain.Reason }
            }
            if (-not (Test-Path -LiteralPath (Join-Path $ctx.DesktopSrcTauri 'Cargo.toml'))) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = ('桌面端缺少 Cargo.toml：{0}' -f $ctx.DesktopSrcTauri) }
            }
            # 编译期硬依赖 dist/（见 Ensure-FrontendDist 的说明）
            $dist = Ensure-FrontendDist -Context $ctx -TimeoutSeconds $ctx.Timeouts.FrontendBuild -Tag 'desktop-test'
            if (-not $dist.Ok) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = $dist.Reason }
            }
            return [pscustomobject]@{ Status = 'RUN'; Spec = [pscustomobject]@{
                FilePath         = $exeRustup
                Arguments        = @('run', $ctx.Toolchain, 'cargo', 'test', '--release')
                WorkingDirectory = $ctx.DesktopSrcTauri
                Timeout          = $ctx.Timeouts.DesktopTest
            } }
        }
    }

    [pscustomobject]@{
        Id    = 'frontend-build'
        Title = '前端构建（vite → dist-ci/，不碰 dist/）'
        Hint  = 'cd apps/desktop; npm run build -- --outDir dist-ci   （期望 128~137 modules）'
        Route = {
            param($ctx)
            if (-not $exeNpm) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = 'npm 不在 PATH 上：请安装 Node.js（>= 20）并确认 `npm` 可用。' }
            }
            if (-not (Test-Path -LiteralPath (Join-Path $ctx.DesktopRoot 'package.json'))) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = ('前端缺少 package.json：{0}' -f $ctx.DesktopRoot) }
            }
            if (-not (Test-Path -LiteralPath (Join-Path $ctx.DesktopRoot 'node_modules'))) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = 'apps/desktop/node_modules 不存在：请先运行 `cd apps/desktop; npm ci`（或 `npm install`）。' }
            }
            # ★ 输出到 dist-ci/ 而不是 dist/（2026-11-22 采纳的建议，理由见文件头）。
            #
            # 这里校验的仍然是"前端能不能构建成功"这件事本身 —— vite 的配置校验、
            # svelte/tailwind 编译、产物生成全都会真跑一遍。被隔离的只是**落地目录**，
            # 以此保证 CI 永远不会改写 build-installer.ps1 出包时要嵌入的 dist/。
            #
            # 为什么用 `-- --outDir dist-ci` 而不是改 vite.config.js：
            #   vite.config.js 里的 build.outDir 是**出包路径**的一部分
            #   （tauri.conf.json 的 frontendDist="../dist" 就指着它），
            #   不该为了 CI 的洁癖去动一条产品构建链上的配置。
            #   npm run build 会把参数原样透传给 vite（`--` 是 npm 的参数分隔符）。
            #
            # 注意：vite 的 outDir 默认会 emptyOutDir，但仅当目录在 root 之内时。
            # dist-ci 在 apps/desktop 之内，所以每次都是干净重建。
            return [pscustomobject]@{ Status = 'RUN'; Spec = [pscustomobject]@{
                FilePath         = $exeNpm
                Arguments        = @('run', 'build', '--', '--outDir', 'dist-ci')
                WorkingDirectory = $ctx.DesktopRoot
                Timeout          = $ctx.Timeouts.FrontendBuild
            } }
        }
    }

    [pscustomobject]@{
        Id    = 'deny-root'
        Title = '根 workspace 许可门禁'
        Hint  = 'cargo deny check licenses   （deny.toml，Apache-2.0 核心库）'
        Route = {
            param($ctx)
            if (-not $exeDeny) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = '未找到 cargo-deny：请运行 `cargo install cargo-deny --locked`（或 `winget install EmbarkStudios.cargo-deny`）。' }
            }
            return [pscustomobject]@{ Status = 'RUN'; Spec = [pscustomobject]@{
                FilePath         = $exeCargo
                Arguments        = @('deny', 'check', 'licenses')
                WorkingDirectory = $ctx.RepoRoot
                Timeout          = $ctx.Timeouts.CargoDeny
            } }
        }
    }

    [pscustomobject]@{
        Id    = 'deny-desktop'
        Title = '桌面端许可门禁（独立 workspace，GPL-3.0-only）'
        Hint  = 'cd apps/desktop/src-tauri; cargo deny check licenses   （复用仓库根 deny.toml）'
        Route = {
            param($ctx)
            if (-not $exeDeny) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = '未找到 cargo-deny：请运行 `cargo install cargo-deny --locked`（或 `winget install EmbarkStudios.cargo-deny`）。' }
            }
            return [pscustomobject]@{ Status = 'RUN'; Spec = [pscustomobject]@{
                FilePath         = $exeCargo
                Arguments        = @('deny', 'check', 'licenses')
                WorkingDirectory = $ctx.DesktopSrcTauri
                Timeout          = $ctx.Timeouts.CargoDeny
            } }
        }
    }

    # -----------------------------------------------------------------------
    # [6/6] 脚本卫生（BOM / 编码）
    #
    # # 为什么这是门禁而不是"nice to have"
    #
    # 2026-11-21 一天之内，同一个 BOM 缺陷被踩了两次（不同的人/工具各一次），
    # 每次后果都是：NSIS 里的 PowerShell 5.1 按 GBK 解码中文注释 → 解析失败
    # → 安装器驱动步骤崩 → `USBIP_INSTALLED` 写成 0 → 用户装完看不到虚拟声卡。
    #
    # 这个缺陷的特征让它特别危险：
    #   * 开发时用 pwsh 7 跑完全正常（默认 UTF-8，不读 BOM 也对）
    #   * 只在**安装器**里复现，日常开发永远碰不到
    #   * 症状离根因很远（"驱动装失败" ↔ "文件少了 3 个字节"）
    #
    # 检查成本约 50ms，收益是挡住一整类缺陷。脚本本身只读，不修改文件。
    # -----------------------------------------------------------------------
    [pscustomobject]@{
        Id    = 'script-hygiene'
        Title = '脚本卫生与版本同步（BOM / 编码 / NSIS / 版本清单）'
        Hint  = 'installer/*.ps1 必须有 UTF-8 BOM；scripts/*.ps1 需 #Requires -Version 7.0 或 BOM；版本清单一致'
        Route = {
            param($ctx)
            $checker = Join-Path $ctx.RepoRoot 'scripts/check-script-hygiene.ps1'
            if (-not (Test-Path $checker)) {
                return [pscustomobject]@{ Status = 'SKIP'; Reason = "找不到检查脚本：$checker" }
            }
            return [pscustomobject]@{ Status = 'RUN'; Spec = [pscustomobject]@{
                FilePath         = (Get-CommandExe -Name 'pwsh')
                Arguments        = @('-NoProfile', '-File', $checker)
                WorkingDirectory = $ctx.RepoRoot
                Timeout          = 120
            } }
        }
    }
)

# ---------------------------------------------------------------------------
# 主循环：逐项执行，失败不中断
# ---------------------------------------------------------------------------
$results = [System.Collections.Generic.List[object]]::new()
$total   = $steps.Count
$index   = 0
$suiteStart = [System.Diagnostics.Stopwatch]::StartNew()

foreach ($step in $steps) {
    $index++
    $status   = 'PASS'
    $reason   = ''
    $seconds  = 0.0
    $exitCode = $null
    $outPath  = Join-Path $LogDir ('{0:D2}-{1}.stdout.log' -f $index, $step.Id)
    $errPath  = Join-Path $LogDir ('{0:D2}-{1}.stderr.log' -f $index, $step.Id)

    Write-StepHeader -Index $index -Total $total -Title $step.Title -Hint $step.Hint

    try {
        if ($Skip -contains $step.Id) {
            $status = 'SKIP'
            $reason = '被 -Skip 显式跳过'
        } else {
            $decision = & $step.Route $context
            if ($decision.Status -eq 'SKIP') {
                $status = 'SKIP'
                $reason = $decision.Reason
            } else {
                $spec = $decision.Spec
                $attempt = 0
                $maxAttempts = 1 + [math]::Max(0, $(if ($step.Retryable) { $TestRetries } else { 0 }))
                while ($attempt -lt $maxAttempts) {
                    $attempt++
                    if ($attempt -gt 1) {
                        Write-Host ('  第 {0} 次重试（上轮退出码 {1}，疑似实时性抖动 / 资源争用）...' -f $attempt, $exitCode) -ForegroundColor Yellow
                        Start-Sleep -Seconds 2
                        $outPath = Join-Path $LogDir ('{0:D2}-{1}.attempt{2}.stdout.log' -f $index, $step.Id, $attempt)
                        $errPath = Join-Path $LogDir ('{0:D2}-{1}.attempt{2}.stderr.log' -f $index, $step.Id, $attempt)
                    }
                    Write-Host ('  $ {0} {1}   [cwd: {2}]' -f
                        (Split-Path -Leaf $spec.FilePath), ($spec.Arguments -join ' '), $spec.WorkingDirectory) -ForegroundColor DarkGray
                    $run = Invoke-External `
                        -FilePath $spec.FilePath `
                        -Arguments $spec.Arguments `
                        -WorkingDirectory $spec.WorkingDirectory `
                        -TimeoutSeconds $spec.Timeout `
                        -StdOutPath $outPath `
                        -StdErrPath $errPath
                    $seconds  += $run.Seconds
                    $exitCode  = $run.ExitCode
                    if ($run.TimedOut) {
                        $status = 'TIMEOUT'
                        $reason = ('超过 {0}s 未完成，已 kill 进程树' -f $spec.Timeout)
                        break
                    } elseif ($run.ExitCode -eq 0) {
                        if ($attempt -gt 1) {
                            $status = 'PASS-FLAKY'
                            $reason = ('首次失败、第 {0} 次重试通过（实时性测试受机器负载影响）' -f $attempt)
                        } else {
                            $status = 'PASS'
                            $reason = ''
                        }
                        break
                    } else {
                        $status = 'FAIL'
                        $reason = ('退出码 {0}' -f $run.ExitCode)
                    }
                }
            }
        }
    } catch {
        $status = 'FAIL'
        $reason = ('脚本异常：{0}' -f $_.Exception.Message)
    }

    switch ($status) {
        'PASS'       { Write-Host ('  PASS    {0}' -f (Format-Duration $seconds)) -ForegroundColor Green }
        'PASS-FLAKY' { Write-Host ('  PASS*   {0}   {1}' -f (Format-Duration $seconds), $reason) -ForegroundColor Green }
        'FAIL'       { Write-Host ('  FAIL    {0}   {1}' -f (Format-Duration $seconds), $reason) -ForegroundColor Red }
        'TIMEOUT'    { Write-Host ('  TIMEOUT {0}   {1}' -f (Format-Duration $seconds), $reason) -ForegroundColor Red }
        'SKIP'       { Write-Host ('  SKIP    {0}   {1}' -f (Format-Duration $seconds), $reason) -ForegroundColor Yellow }
    }

    if ($status -in @('PASS', 'PASS-FLAKY', 'FAIL', 'TIMEOUT')) {
        Write-StepTail -StdOutPath $outPath -StdErrPath $errPath -Failed ($status -in @('FAIL', 'TIMEOUT'))
        Write-Host ('  日志: {0}' -f $outPath) -ForegroundColor DarkGray
        if (Test-Path -LiteralPath $errPath) { Write-Host ('        {0}' -f $errPath) -ForegroundColor DarkGray }
    }

    $results.Add([pscustomobject]@{
        Index    = $index
        Id       = $step.Id
        Title    = $step.Title
        Status   = $status
        Reason   = $reason
        Seconds  = $seconds
        ExitCode = $exitCode
        StdOut   = $outPath
        StdErr   = $errPath
    }) | Out-Null
}

$suiteStart.Stop()
$totalSeconds = $suiteStart.Elapsed.TotalSeconds

# ---------------------------------------------------------------------------
# 汇总
# ---------------------------------------------------------------------------
$failed  = @($results | Where-Object { $_.Status -in @('FAIL', 'TIMEOUT') })
$skipped = @($results | Where-Object { $_.Status -eq 'SKIP' })
$passed  = @($results | Where-Object { $_.Status -in @('PASS', 'PASS-FLAKY') })
$flaky   = @($results | Where-Object { $_.Status -eq 'PASS-FLAKY' })

$exitCode = 0
if ($failed.Count -gt 0) { $exitCode = 1 }
elseif ($skipped.Count -gt 0) { $exitCode = 2 }

Write-Host ''
Write-Host ('=' * 78) -ForegroundColor DarkGray
Write-Host ' 汇总' -ForegroundColor White
Write-Host ('=' * 78) -ForegroundColor DarkGray

foreach ($r in $results) {
    $color = switch ($r.Status) {
        'PASS'       { 'Green' }
        'PASS-FLAKY' { 'Green' }
        'FAIL'       { 'Red' }
        'TIMEOUT'    { 'Red' }
        default      { 'Yellow' }
    }
    $label = if ($r.Status -eq 'PASS-FLAKY') { 'PASS*' } else { $r.Status }
    Write-Host ('  [{0}/{1}] {2,-8} {3,8}   {4}' -f $r.Index, $total, $label, (Format-Duration $r.Seconds), $r.Title) -ForegroundColor $color
    if ($r.Status -ne 'PASS' -and $r.Reason) {
        Write-Host ('           {0}' -f $r.Reason) -ForegroundColor $color
    }
}

Write-Host ''
Write-Host ('  合计 : {0} 项 | 通过 {1} | 失败 {2} | 跳过 {3}' -f $total, $passed.Count, $failed.Count, $skipped.Count)
if ($flaky.Count -gt 0) {
    Write-Host ('  抖动 : {0} 项 —— 首次失败、重试通过（PASS*）。这些是实时性断言，机器满载时会假失败，建议 CI 上留意' -f $flaky.Count) -ForegroundColor Yellow
}
Write-Host ('  总耗时: {0}' -f (Format-Duration $totalSeconds))
Write-Host ('  日志  : {0}' -f $LogDir)

# 只读性自检（仅提示）
if ($VerifyReadOnly -and $null -ne $readOnlyStart) {
    $readOnlyEnd = Get-GitTrackedSnapshot
    if ($null -eq $readOnlyEnd) {
        Write-Host '  只读自检: 不可用（git 快照失败）' -ForegroundColor DarkGray
    } elseif ($readOnlyEnd -ne $readOnlyStart) {
        Write-Host '  只读自检: WARN —— 运行期间受跟踪文件有变化（可能是队友并发编辑，也可能是构建产物）：' -ForegroundColor Yellow
        $changed = @(($readOnlyEnd -split "`n") | Where-Object { $_ -and ($readOnlyStart -split "`n") -notcontains $_ })
        foreach ($line in ($changed | Select-Object -First 15)) { Write-Host ('            {0}' -f $line) -ForegroundColor Yellow }
    } else {
        Write-Host '  只读自检: OK —— 运行期间没有修改任何受跟踪文件' -ForegroundColor Green
    }
}

switch ($exitCode) {
    0 { Write-Host '  退出码: 0（全绿）' -ForegroundColor Green }
    2 { Write-Host '  退出码: 2（无失败，但有门禁未真正执行 —— 请补齐前置条件）' -ForegroundColor Yellow }
    default { Write-Host '  退出码: 1（有失败项，见上）' -ForegroundColor Red }
}
Write-Host ''

# 落一份汇总到日志目录（含上次运行指针），方便贴进报告
$summaryLines = @(
    ('Submixr CI 门禁  runId={0}  总耗时={1}  退出码={2}' -f $RunId, (Format-Duration $totalSeconds), $exitCode)
) + @($results | ForEach-Object {
        ('[{0}/{1}] {2,-8} {3,8}   {4}{5}' -f $_.Index, $total, $_.Status, (Format-Duration $_.Seconds), $_.Title,
            $(if ($_.Reason) { '   -> ' + $_.Reason } else { '' }))
    })
try {
    $summaryPath = Join-Path $LogDir 'summary.txt'
    Set-Content -LiteralPath $summaryPath -Value $summaryLines -Encoding utf8
    Set-Content -LiteralPath (Join-Path (Split-Path -Parent $LogDir) 'last-summary.txt') -Value $summaryLines -Encoding utf8
} catch {
    Write-Host ('  警告: 汇总文件写入失败（不影响门禁结论）：{0}' -f $_.Exception.Message) -ForegroundColor Yellow
}

exit $exitCode
