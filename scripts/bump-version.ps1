#Requires -Version 7.0
<#
.SYNOPSIS
    Submixr 版本号统一同步与一致性检查工具。

.DESCRIPTION
    以仓库根 Cargo.toml ([workspace.package].version) 为版本基准，统一检查或更新
    以下 5 处版本清单，确保前端、Rust 二进制 PE 资源、Tauri 配置与 NSIS 安装包一致：
      1. Cargo.toml ([workspace.package])
      2. apps/desktop/src-tauri/Cargo.toml ([package])
      3. apps/desktop/src-tauri/tauri.conf.json
      4. apps/desktop/package.json
      5. apps/desktop/package-lock.json

.PARAMETER Version
    显式指定目标三段式语义版本号（格式 X.Y.Z，例如 0.2.0）。

.PARAMETER Bump
    基于当前根 Cargo.toml 版本递增指定位段（patch / minor / major）。

.PARAMETER Check
    只读校验上述清单版本号是否全部符合 X.Y.Z 格式且完全一致。

.EXAMPLE
    pwsh -File scripts/bump-version.ps1 -Check
    pwsh -File scripts/bump-version.ps1 -Version 0.2.0
    pwsh -File scripts/bump-version.ps1 -Bump patch
#>
[CmdletBinding()]
param(
    [string]$Version = '',
    [ValidateSet('', 'patch', 'minor', 'major')]
    [string]$Bump = '',
    [switch]$Check
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$RootCargoPath = Join-Path $RepoRoot 'Cargo.toml'
$RootCargoLockPath = Join-Path $RepoRoot 'Cargo.lock'
$DesktopCargoPath = Join-Path $RepoRoot 'apps\desktop\src-tauri\Cargo.toml'
$DesktopCargoLockPath = Join-Path $RepoRoot 'apps\desktop\src-tauri\Cargo.lock'
$TauriConfPath = Join-Path $RepoRoot 'apps\desktop\src-tauri\tauri.conf.json'
$PackageJsonPath = Join-Path $RepoRoot 'apps\desktop\package.json'
$PackageLockPath = Join-Path $RepoRoot 'apps\desktop\package-lock.json'

function Read-Utf8Text {
    param([string]$Path)
    return [System.IO.File]::ReadAllText($Path, [System.Text.UTF8Encoding]::new($false))
}

function Write-Utf8NoBom {
    param([string]$Path, [string]$Content)
    [System.IO.File]::WriteAllText($Path, $Content, [System.Text.UTF8Encoding]::new($false))
}

function Get-TomlSectionVersion {
    param([string]$Text, [string]$SectionName)
    $escaped = [regex]::Escape($SectionName)
    $pattern = "(?ms)^\s*\[$escaped\][^\[]*?^\s*version\s*=\s*""([^""]+)"""
    $m = [regex]::Match($Text, $pattern)
    if (-not $m.Success) { return $null }
    return $m.Groups[1].Value
}

function Set-TomlSectionVersion {
    param([string]$Text, [string]$SectionName, [string]$NewVersion)
    $escaped = [regex]::Escape($SectionName)
    $pattern = "(?ms)(^\s*\[$escaped\][^\[]*?^\s*version\s*=\s*"")([^""]+)("")"
    $re = [regex]::new($pattern)
    if (-not $re.IsMatch($Text)) {
        throw "未找到 [$SectionName] 下的 version 字段"
    }
    return $re.Replace($Text, "`${1}$NewVersion`${3}", 1)
}

function Get-JsonTopVersion {
    param([string]$Text)
    $m = [regex]::Match($Text, '(?m)^\s*"version"\s*:\s*"([^"]+)"')
    if (-not $m.Success) { return $null }
    return $m.Groups[1].Value
}

function Set-JsonTopVersion {
    param([string]$Text, [string]$NewVersion)
    $re = [regex]::new('(?m)^(\s*"version"\s*:\s*")([^"]+)(")')
    if (-not $re.IsMatch($Text)) {
        throw "未找到顶层 version 字段"
    }
    return $re.Replace($Text, "`${1}$NewVersion`${3}", 1)
}

function Get-PackageLockVersions {
    param([string]$Text)
    $topMatch = [regex]::Match($Text, '(?m)^  "version"\s*:\s*"([^"]+)"')
    $rootPkgMatch = [regex]::Match($Text, '(?ms)"packages"\s*:\s*\{\s*""\s*:\s*\{[^\}]+?"version"\s*:\s*"([^"]+)"')
    return @{
        Top = if ($topMatch.Success) { $topMatch.Groups[1].Value } else { $null }
        RootPkg = if ($rootPkgMatch.Success) { $rootPkgMatch.Groups[1].Value } else { $null }
    }
}

function Set-PackageLockVersions {
    param([string]$Text, [string]$NewVersion)
    $reTop = [regex]::new('(?m)^(  "version"\s*:\s*")([^"]+)(")')
    if (-not $reTop.IsMatch($Text)) {
        throw "未找到 package-lock.json 顶层 version 字段"
    }
    $updated = $reTop.Replace($Text, "`${1}$NewVersion`${3}", 1)

    $reRoot = [regex]::new('(?ms)("packages"\s*:\s*\{\s*""\s*:\s*\{[^\}]+?"version"\s*:\s*")([^"]+)(")')
    if (-not $reRoot.IsMatch($updated)) {
        throw '未找到 package-lock.json packages[""] 下的 version 字段'
    }
    return $reRoot.Replace($updated, "`${1}$NewVersion`${3}", 1)
}

function Set-CargoLockLocalVersions {
    param([string]$Text, [string[]]$PackageNames, [string]$NewVersion)
    $updated = $Text
    foreach ($name in $PackageNames) {
        $esc = [regex]::Escape($name)
        $pattern = "(?ms)(\[\[package\]\]\r?\nname\s*=\s*""$esc""\r?\nversion\s*=\s*"")([^""]+)("")"
        $re = [regex]::new($pattern)
        if ($re.IsMatch($updated)) {
            $updated = $re.Replace($updated, "`${1}$NewVersion`${3}", 1)
        }
    }
    return $updated
}

function Read-ManifestVersions {
    $rootCargoText = Read-Utf8Text -Path $RootCargoPath
    $desktopCargoText = Read-Utf8Text -Path $DesktopCargoPath
    $tauriConfText = Read-Utf8Text -Path $TauriConfPath
    $pkgJsonText = Read-Utf8Text -Path $PackageJsonPath
    $pkgLockText = Read-Utf8Text -Path $PackageLockPath
    $lockVers = Get-PackageLockVersions -Text $pkgLockText

    return [ordered]@{
        'Cargo.toml' = Get-TomlSectionVersion -Text $rootCargoText -SectionName 'workspace.package'
        'apps/desktop/src-tauri/Cargo.toml' = Get-TomlSectionVersion -Text $desktopCargoText -SectionName 'package'
        'apps/desktop/src-tauri/tauri.conf.json' = Get-JsonTopVersion -Text $tauriConfText
        'apps/desktop/package.json' = Get-JsonTopVersion -Text $pkgJsonText
        'apps/desktop/package-lock.json (top)' = $lockVers.Top
        'apps/desktop/package-lock.json (root)' = $lockVers.RootPkg
    }
}

if ($Check) {
    $versions = Read-ManifestVersions
    $expected = $versions['Cargo.toml']
    $ok = $true

    if (-not $expected -or ($expected -notmatch '^\d+\.\d+\.\d+$')) {
        Write-Host "[FAIL] 根 Cargo.toml 版本号无效：$expected（必须为 X.Y.Z 三段数字）" -ForegroundColor Red
        $ok = $false
    }

    foreach ($kv in $versions.GetEnumerator()) {
        $v = $kv.Value
        $valid = ($null -ne $v) -and ($v -match '^\d+\.\d+\.\d+$') -and ($v -eq $expected)
        $tag = if ($valid) { 'OK' } else { 'FAIL' }
        $color = if ($valid) { 'Green' } else { 'Red' }
        Write-Host ("  [{0}] {1,-42} = {2}" -f $tag, $kv.Key, $(if ($v) { $v } else { '<缺失>' })) -ForegroundColor $color
        if (-not $valid) { $ok = $false }
    }

    if (-not $ok) {
        Write-Host "`n版本不一致或格式不合法，请运行：pwsh -File scripts/bump-version.ps1 -Version <X.Y.Z>" -ForegroundColor Red
        exit 1
    }
    Write-Host "`n[OK] 全部版本清单一致：$expected" -ForegroundColor Green
    exit 0
}

if ([string]::IsNullOrWhiteSpace($Version) -and [string]::IsNullOrWhiteSpace($Bump)) {
    Write-Host "用法：" -ForegroundColor Yellow
    Write-Host "  pwsh -File scripts/bump-version.ps1 -Check"
    Write-Host "  pwsh -File scripts/bump-version.ps1 -Version 0.2.0"
    Write-Host "  pwsh -File scripts/bump-version.ps1 -Bump patch|minor|major"
    exit 1
}

if (-not [string]::IsNullOrWhiteSpace($Version) -and -not [string]::IsNullOrWhiteSpace($Bump)) {
    Write-Host "[FAIL] 不能同时传入 -Version 与 -Bump" -ForegroundColor Red
    exit 1
}

$targetVersion = $Version.Trim()
if (-not [string]::IsNullOrWhiteSpace($Bump)) {
    $current = Get-TomlSectionVersion -Text (Read-Utf8Text -Path $RootCargoPath) -SectionName 'workspace.package'
    if (-not $current -or ($current -notmatch '^(\d+)\.(\d+)\.(\d+)$')) {
        Write-Host "[FAIL] 无法解析根 Cargo.toml 当前版本号：$current" -ForegroundColor Red
        exit 1
    }
    $maj = [int]$Matches[1]
    $min = [int]$Matches[2]
    $pat = [int]$Matches[3]
    switch ($Bump) {
        'major' { $maj++; $min = 0; $pat = 0 }
        'minor' { $min++; $pat = 0 }
        'patch' { $pat++ }
    }
    $targetVersion = "$maj.$min.$pat"
}

if ($targetVersion -notmatch '^\d+\.\d+\.\d+$') {
    Write-Host "[FAIL] 版本号 '$targetVersion' 格式无效，必须为三段纯数字 X.Y.Z（兼容 NSIS VIProductVersion）" -ForegroundColor Red
    exit 1
}

$newRootCargo = Set-TomlSectionVersion -Text (Read-Utf8Text -Path $RootCargoPath) -SectionName 'workspace.package' -NewVersion $targetVersion
$newDesktopCargo = Set-TomlSectionVersion -Text (Read-Utf8Text -Path $DesktopCargoPath) -SectionName 'package' -NewVersion $targetVersion
$newTauriConf = Set-JsonTopVersion -Text (Read-Utf8Text -Path $TauriConfPath) -NewVersion $targetVersion
$newPkgJson = Set-JsonTopVersion -Text (Read-Utf8Text -Path $PackageJsonPath) -NewVersion $targetVersion
$newPkgLock = Set-PackageLockVersions -Text (Read-Utf8Text -Path $PackageLockPath) -NewVersion $targetVersion

Write-Utf8NoBom -Path $RootCargoPath -Content $newRootCargo
Write-Utf8NoBom -Path $DesktopCargoPath -Content $newDesktopCargo
Write-Utf8NoBom -Path $TauriConfPath -Content $newTauriConf
Write-Utf8NoBom -Path $PackageJsonPath -Content $newPkgJson
Write-Utf8NoBom -Path $PackageLockPath -Content $newPkgLock

$localPackages = @('submixr-virt', 'submixr-audio', 'submixr-dsp', 'submixr-desktop')
if (Test-Path -LiteralPath $RootCargoLockPath) {
    $newRootLock = Set-CargoLockLocalVersions -Text (Read-Utf8Text -Path $RootCargoLockPath) -PackageNames $localPackages -NewVersion $targetVersion
    Write-Utf8NoBom -Path $RootCargoLockPath -Content $newRootLock
}
if (Test-Path -LiteralPath $DesktopCargoLockPath) {
    $newDesktopLock = Set-CargoLockLocalVersions -Text (Read-Utf8Text -Path $DesktopCargoLockPath) -PackageNames $localPackages -NewVersion $targetVersion
    Write-Utf8NoBom -Path $DesktopCargoLockPath -Content $newDesktopLock
}

Write-Host "[OK] 已将全部清单与 Cargo.lock 本地包版本统一更新为 $targetVersion" -ForegroundColor Green
exit 0
