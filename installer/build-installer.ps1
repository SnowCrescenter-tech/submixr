# Submixr 安装器构建脚本
#
# 做三件事：
#   1. 组装 dist_stage（把 exe / 文档 / 检测脚本 / 第三方声明收拢到一处）
#   2. 生成 THIRD_PARTY_NOTICES.md（复用 M7-A 的许可证扫描结果）
#   3. 调 makensis 编译安装包
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\build-installer.ps1
#   powershell ... -File .\build-installer.ps1 -SkipBuild     # 跳过 cargo build
#
# 退出码：0 = 成功，1 = 失败（任一关键步骤失败）

param(
    [switch]$SkipBuild,
    [string]$NSISPath = '',
    [string]$Version = '0.1.0'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$Stage = Join-Path $PSScriptRoot 'dist_stage'
$Assets = Join-Path $PSScriptRoot 'assets'
$OutDir = Join-Path $RepoRoot 'out'
$DesktopDir = Join-Path $RepoRoot 'apps\desktop'
$SrcTauri = Join-Path $DesktopDir 'src-tauri'
$AppExe = Join-Path $SrcTauri 'target\release\submixr-desktop.exe'

function Write-Step { param([string]$Message) Write-Host "`n>>> $Message" -ForegroundColor Cyan }
function Write-Ok { param([string]$Message) Write-Host "    OK  $Message" -ForegroundColor Green }
function Write-Warn2 { param([string]$Message) Write-Host "    !!  $Message" -ForegroundColor Yellow }

# ─────────────────────────── 1. 找 makensis ───────────────────────────
Write-Step '定位 makensis（NSIS 编译器）'

$makensis = $null
if ($NSISPath -and (Test-Path $NSISPath)) {
    $makensis = $NSISPath
} else {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe'),
        'C:\Program Files (x86)\NSIS\makensis.exe',
        'C:\Program Files\NSIS\makensis.exe'
    )
    foreach ($candidate in $candidates) {
        if (Test-Path $candidate) { $makensis = $candidate; break }
    }
    # 最后试 PATH
    if (-not $makensis) {
        $cmd = Get-Command makensis -ErrorAction SilentlyContinue
        if ($cmd) { $makensis = $cmd.Source }
    }
}
if (-not $makensis) {
    Write-Host '找不到 makensis.exe。请安装 NSIS：winget install NSIS.NSIS' -ForegroundColor Red
    exit 1
}
Write-Ok "makensis = $makensis"

# ─────────────────────────── 2. 构建 exe（可选）───────────────────────────
if (-not $SkipBuild) {
    Write-Step '构建 Tauri 应用（rustup run 1.95 cargo build --release）'
    # Cargo.toml 里注明必须用 1.95：tauri-build 2.6.3 要求 rustc >= 1.89，
    # 而本机默认 stable 是 1.88。
    Push-Location $SrcTauri
    try {
        & rustup run 1.95 cargo build --release
        if ($LASTEXITCODE -ne 0) {
            Write-Host 'cargo build 失败' -ForegroundColor Red
            exit 1
        }
        Write-Ok 'cargo build 完成'
    } finally {
        Pop-Location
    }
} else {
    Write-Warn2 '跳过构建（-SkipBuild），使用现有 exe'
}

if (-not (Test-Path $AppExe)) {
    Write-Host "找不到主程序：$AppExe" -ForegroundColor Red
    exit 1
}
$exeSize = [math]::Round((Get-Item $AppExe).Length / 1MB, 2)
Write-Ok "主程序 $AppExe ($exeSize MB)"

# ─────────────────────────── 3. 组装 dist_stage ───────────────────────────
Write-Step "组装 dist_stage → $Stage"

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

# 3.1 主程序
Copy-Item $AppExe (Join-Path $Stage 'submixr-desktop.exe') -Force
Write-Ok 'submixr-desktop.exe'

# 3.2 USB 启动检测脚本（安装器运行时从 stage 取，再释放到 $PLUGINSDIR）
Copy-Item (Join-Path $PSScriptRoot 'UsbBootGuard.ps1') $Stage -Force
Write-Ok 'UsbBootGuard.ps1'

# 3.3 驱动最小文件集（BSD-2，内嵌分发）
#
# 为什么是最小文件集而不是上游安装器：
#   许可审计（alt-scout U1）指出 usbip-win2 官方安装器内可能打包 wxWidgets
#   等未审计组件。只取「驱动文件 + usbip.exe」可完全避开该问题。
#
# 铁律 1（签名绑定哈希）：驱动文件一个字节都不能改。
#   这里只做 Copy-Item（不重编码、不重新签名），并保留 SHA256SUMS.txt
#   供安装时核对；Install-Driver.ps1 会在安装前验证哈希 + 数字签名。
$driverSrc = Join-Path $PSScriptRoot 'driver'
$requiredDriverFiles = @(
    'usbip2_ude.sys', 'usbip2_ude.inf', 'usbip2_ude.cat',
    'usbip2_filter.sys', 'usbip2_filter.inf', 'usbip2_filter.cat',
    'usbip.exe'
)
if (Test-Path $driverSrc) {
    $stageDriver = Join-Path $Stage 'driver'
    New-Item -ItemType Directory -Force -Path $stageDriver | Out-Null

    $missingDriverFiles = @()
    foreach ($name in $requiredDriverFiles) {
        $src = Join-Path $driverSrc $name
        if (Test-Path $src) {
            Copy-Item $src $stageDriver -Force
        } else {
            $missingDriverFiles += $name
        }
    }

    if ($missingDriverFiles.Count -gt 0) {
        Write-Warn2 "驱动文件缺失：$($missingDriverFiles -join ', ')"
        Write-Warn2 '  安装器会跳过驱动安装（降级模式）'
    } else {
        $driverBytes = (Get-ChildItem $stageDriver -File | Measure-Object -Property Length -Sum).Sum
        Write-Ok ("驱动最小集 7 个文件 ($([math]::Round($driverBytes/1MB,2)) MB)")

        # SHA256SUMS.txt 用于安装期防篡改核对
        $sumLines = foreach ($name in $requiredDriverFiles) {
            "$((Get-FileHash (Join-Path $stageDriver $name) -Algorithm SHA256).Hash)  $name"
        }
        $sumLines | Set-Content -Path (Join-Path $stageDriver 'SHA256SUMS.txt') -Encoding ASCII
        Write-Ok 'SHA256SUMS.txt（安装前会核对哈希，保证驱动未被篡改）'
    }

    # 驱动安装脚本
    Copy-Item (Join-Path $PSScriptRoot 'Install-Driver.ps1') $Stage -Force
    Write-Ok 'Install-Driver.ps1'
} else {
    Write-Warn2 "未找到驱动目录：$driverSrc"
    Write-Warn2 '  如需内嵌驱动：运行 installer\stage-driver.ps1 从本机 DriverStore 提取'
}

# 3.4 README（安装后可见）
@"
Submixr ${Version}
====================

虚拟音频线缆：让同一个音源同时输出到多台设备。

## 快速开始

1. 启动 Submixr（托盘图标常驻）
2. 首次启动自动创建 2 条虚拟音频线缆
3. 在 Windows 声音设置里选择 "Virtual Cable 01" 作为输出设备
4. 在 Submixr 里把该线缆路由到你的耳机 / 音箱 / 蓝牙设备

## 功能可用性

| 功能 | 装了驱动 | 没装驱动 |
|---|---|---|
| 单应用音量 / 静音 | 可用 | 可用 |
| 单应用换输出设备 | 可用 | 可用 |
| EQ | 可用 | 可用（仅受管路径） |
| 同音源多设备输出 | 可用 | 不可用 |
| 虚拟麦克风降噪 | 可用 | 不可用（仅本地试听） |

## 【重要】关于 USB 设备瞬断

安装或卸载虚拟音频驱动（usbip-win2）时：
  - 所有 USB 3.0 Hub 会被重启
  - 所有 USB 设备（鼠标、键盘、U 盘、外置声卡、摄像头）会瞬间断开再重连
  - 请勿在游戏 / 通话 / 文件传输中执行
  - 建议先创建系统恢复点

这是 usbip-win2 驱动本身的行为，只在装/卸驱动时发生一次。

## 【重要】不支持从 USB 设备启动的系统

如果你的 Windows 运行在 USB 移动硬盘上（Windows To Go），
请勿安装本软件的虚拟音频驱动。已知问题（usbip-win2 Issue #201）：
在此类机器上安装会导致系统无法启动。

安装程序会自动检测并拒绝安装。

## 卸载

控制面板 → 程序和功能 → Submixr → 卸载

卸载时可选择是否一并卸载虚拟音频驱动（会再次触发 USB 瞬断）。

## 许可证

Submixr 本体：GPL-3.0
第三方组件：见 THIRD_PARTY_NOTICES.md
"@ | Set-Content -Path (Join-Path $Stage 'README.txt') -Encoding UTF8
Write-Ok 'README.txt'

# 3.5 第三方声明（从 M7-A 的许可证扫描生成）
$licensesCsv = Join-Path $OutDir 'm7a\licenses.csv'
$noticesPath = Join-Path $Stage 'THIRD_PARTY_NOTICES.md'
if (Test-Path $licensesCsv) {
    $rows = Import-Csv $licensesCsv
    $sb = New-Object System.Text.StringBuilder
    [void]$sb.AppendLine('# 第三方组件声明')
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('Submixr 使用了以下第三方组件。完整许可证文本见各组件仓库。')
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine("组件总数：$($rows.Count)")
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('## 关键组件（直接影响分发合规性）')
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('| 组件 | 版本 | 许可证 | 说明 |')
    [void]$sb.AppendLine('|---|---|---|---|')
    [void]$sb.AppendLine('| usbip-win2 | 0.9.8.1 | BSD-2-Clause | 虚拟 USB 设备驱动（用户自行安装，不随本包分发） |')
    [void]$sb.AppendLine('| Virtual Cables | 0.5.13 | BSD-2-Clause | USB/IP + UAC1 参考实现 |')
    [void]$sb.AppendLine('| Tauri | 2.11 | MIT OR Apache-2.0 | 桌面框架 |')
    [void]$sb.AppendLine('| WebView2 | - | 系统组件 | 微软 Edge WebView2 运行时 |')
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('## 完整依赖清单')
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('| 组件 | 版本 | 许可证 |')
    [void]$sb.AppendLine('|---|---|---|')
    foreach ($row in ($rows | Sort-Object name)) {
        $name = $row.name
        $ver = $row.version
        $lic = $row.license
        [void]$sb.AppendLine("| $name | $ver | $lic |")
    }
    $sb.ToString() | Set-Content -Path $noticesPath -Encoding UTF8
    Write-Ok "THIRD_PARTY_NOTICES.md（$($rows.Count) 个组件，来自 out\m7a\licenses.csv）"
} else {
    @"
# 第三方组件声明

（未找到 M7-A 的许可证扫描结果 out\m7a\licenses.csv，本文件为占位）

关键组件：
- usbip-win2 0.9.8.1 — BSD-2-Clause（虚拟 USB 设备驱动）
- Virtual Cables 0.5.13 — BSD-2-Clause（参考实现）
- Tauri 2.11 — MIT OR Apache-2.0
- 完整清单请运行 M7-A 的 license_scan.ps1 生成
"@ | Set-Content -Path $noticesPath -Encoding UTF8
    Write-Warn2 'THIRD_PARTY_NOTICES.md 为占位版本（缺 licenses.csv）'
}

# 3.6 LICENSE
$licenseSrc = Join-Path $RepoRoot 'LICENSE'
if (Test-Path $licenseSrc) {
    Copy-Item $licenseSrc (Join-Path $Stage 'LICENSE.txt') -Force
    Write-Ok 'LICENSE.txt'
} else {
    'Submixr 本体采用 GPL-3.0-only 许可证。完整文本见 https://www.gnu.org/licenses/gpl-3.0.txt' |
        Set-Content -Path (Join-Path $Stage 'LICENSE.txt') -Encoding UTF8
    Write-Warn2 'LICENSE.txt 为占位（仓库根无 LICENSE 文件）'
}

# ─────────────────────────── 4. 准备图标 ───────────────────────────
Write-Step '准备安装器图标'
if (-not (Test-Path $Assets)) { New-Item -ItemType Directory -Force -Path $Assets | Out-Null }
$iconSrc = Join-Path $SrcTauri 'icons\icon.ico'
if (Test-Path $iconSrc) {
    Copy-Item $iconSrc (Join-Path $Assets 'icon.ico') -Force
    Write-Ok 'assets\icon.ico'
} else {
    Write-Warn2 '找不到 icons\icon.ico，安装器将使用 NSIS 默认图标'
}

# ─────────────────────────── 5. 编译安装包 ───────────────────────────
Write-Step '编译安装包（makensis）'

if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }

Push-Location $PSScriptRoot
try {
    & $makensis "/DVERSION=$Version" '/DARCH=x64' '/DSRCDIR=dist_stage' `
        "/DOUTFILE=$OutDir\Submixr-$Version-x64-setup.exe" `
        'submixr.nsi'
    $nsisExit = $LASTEXITCODE
} finally {
    Pop-Location
}

if ($nsisExit -ne 0) {
    Write-Host "makensis 失败（退出码 $nsisExit）" -ForegroundColor Red
    exit 1
}

$installer = Join-Path $OutDir "Submixr-$Version-x64-setup.exe"
if (-not (Test-Path $installer)) {
    Write-Host "makensis 报告成功但找不到产物：$installer" -ForegroundColor Red
    exit 1
}

# ─────────────────────────── 6. 产物信息 ───────────────────────────
Write-Step '产物'
$info = Get-Item $installer
Write-Host "    路径: $($info.FullName)" -ForegroundColor Green
Write-Host "    大小: $([math]::Round($info.Length / 1MB, 2)) MB" -ForegroundColor Green
$sig = Get-AuthenticodeSignature $installer
Write-Host "    签名: $($sig.Status)  (未签名 → SmartScreen 会警告，详见报告)" -ForegroundColor Yellow

# SHA256（便于分发校验）
$hash = (Get-FileHash $installer -Algorithm SHA256).Hash
Write-Host "    SHA256: $hash" -ForegroundColor Green
"$hash  $(Split-Path $installer -Leaf)" | Set-Content (Join-Path $OutDir 'Submixr-setup.sha256') -Encoding ASCII
Write-Ok "SHA256 已写入 out\Submixr-setup.sha256"

Write-Host "`n=== 构建成功 ===" -ForegroundColor Green
exit 0
