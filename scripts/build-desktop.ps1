#Requires -Version 7.0
<#
.SYNOPSIS
    Submixr 桌面端一键发布编译脚本（只校验版本一致，不自动修改版本号）。

.DESCRIPTION
    1. 校验仓库全部版本清单一致（如需修改版本请先手动运行 scripts\bump-version.ps1）；
    2. 构建前端资源至 apps\desktop\dist（除非传 -SkipFrontend）；
    3. 自动探测 1.95+ Rust 工具链并在 apps\desktop\src-tauri 编译 Release 二进制。

.EXAMPLE
    pwsh -File scripts\build-desktop.ps1
    pwsh -File scripts\build-desktop.ps1 -SkipFrontend
#>
[CmdletBinding()]
param(
    [switch]$SkipFrontend,
    [string]$DesktopToolchain = $env:SUBMIXR_DESKTOP_TOOLCHAIN
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$BumpScript = Join-Path $PSScriptRoot 'bump-version.ps1'
$DesktopDir = Join-Path $RepoRoot 'apps\desktop'
$SrcTauriDir = Join-Path $DesktopDir 'src-tauri'
$ExePath = Join-Path $SrcTauriDir 'target\release\submixr-desktop.exe'

function Resolve-DesktopToolchain {
    param([string]$Explicit)
    $installed = @(& rustup toolchain list 2>$null | ForEach-Object { ($_ -split '\s+')[0] } | Where-Object { $_ })
    if (-not [string]::IsNullOrWhiteSpace($Explicit)) {
        if ($installed -contains $Explicit) { return $Explicit }
        throw "指定的桌面工具链 '$Explicit' 未安装，已安装：$($installed -join ', ')"
    }
    foreach ($candidate in @('1.95-x86_64-pc-windows-msvc', '1.95')) {
        if ($installed -contains $candidate) { return $candidate }
    }
    $fuzzy = @($installed | Where-Object { $_ -match '^1\.(9[5-9]|[1-9][0-9])' } | Sort-Object)
    if ($fuzzy.Count -gt 0) { return $fuzzy[-1] }
    throw '未找到 1.95+ 工具链，请先运行：rustup toolchain install 1.95-x86_64-pc-windows-msvc'
}

Write-Host '=== Submixr 桌面端发布编译 ===' -ForegroundColor Cyan

& pwsh -NoProfile -File $BumpScript -Check
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (-not $SkipFrontend) {
    Write-Host "`n>>> 构建前端资源（apps\desktop\dist）" -ForegroundColor Cyan
    Push-Location $DesktopDir
    try {
        & npm run build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

$tc = Resolve-DesktopToolchain -Explicit $DesktopToolchain
Write-Host "`n>>> 编译桌面端 Release 二进制（工具链：$tc）" -ForegroundColor Cyan
Push-Location $SrcTauriDir
try {
    & rustup run $tc cargo build --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "编译完成但未找到目标产物：$ExePath"
}

$sizeMb = [math]::Round((Get-Item -LiteralPath $ExePath).Length / 1MB, 2)
Write-Host "`n[OK] 桌面端编译完成：$ExePath ($sizeMb MB)" -ForegroundColor Green
exit 0
