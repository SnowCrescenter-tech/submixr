#Requires -Version 7.0
<#
.SYNOPSIS
    一键采集 Submixr 前端全部页面与组件交互截图，按功能目录归档并生成审查索引。

.DESCRIPTION
    调用 scripts\ui-audit\capture_ui_gallery.py，自动启停临时 Vite 服务（或独立预览构建），
    采集全部窗口、交互态与组件特写 PNG，输出至 out\ui-gallery，并生成 GALLERY_INDEX.md 与 manifest.json。

.EXAMPLE
    pwsh -File scripts\ui-audit\run-ui-gallery.ps1 -Clean
    pwsh -File scripts\ui-audit\run-ui-gallery.ps1 -Groups popover,apps -Themes dark
    pwsh -File scripts\ui-audit\run-ui-gallery.ps1 -Only component -Scale 2
    pwsh -File scripts\ui-audit\run-ui-gallery.ps1 -List
#>
[CmdletBinding()]
param(
    [ValidateSet('auto', 'dev', 'preview', 'none')]
    [string]$Serve = 'auto',
    [string[]]$Groups = @(),
    [ValidateSet('dark', 'light')]
    [string[]]$Themes = @('dark', 'light'),
    [ValidateSet('all', 'page', 'component')]
    [string]$Only = 'all',
    [int]$Scale = 2,
    [string]$Out = 'out\ui-gallery',
    [string]$Url = 'http://localhost:1420/',
    [switch]$Clean,
    [switch]$List,
    [string]$PythonExe = 'python'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ScriptDir = $PSScriptRoot
$PyScript = Join-Path $ScriptDir 'capture_ui_gallery.py'

if (-not (Test-Path -LiteralPath $PyScript)) {
    throw "未找到截屏采集脚本：$PyScript"
}

$pyArgs = @(
    $PyScript,
    '--serve', $Serve,
    '--only', $Only,
    '--scale', $Scale.ToString(),
    '--out', $Out,
    '--url', $Url
)

$flatGroups = @($Groups | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($flatGroups.Count -gt 0) {
    $pyArgs += '--groups'
    $pyArgs += $flatGroups
}

$flatThemes = @($Themes | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($flatThemes.Count -gt 0) {
    $pyArgs += '--themes'
    $pyArgs += $flatThemes
}

if ($Clean) {
    $pyArgs += '--clean'
}

if ($List) {
    $pyArgs += '--list'
}

Write-Host '=== Submixr 前端全页面与组件交互截屏采集 ===' -ForegroundColor Cyan
Write-Host ("运行命令：{0} {1}" -f $PythonExe, ($pyArgs -join ' ')) -ForegroundColor DarkGray

& $PythonExe @pyArgs
exit $LASTEXITCODE
