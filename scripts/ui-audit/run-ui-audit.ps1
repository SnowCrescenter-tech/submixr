#Requires -Version 7.0
<#
.SYNOPSIS
    一键执行 Submixr 前端全场景自动化截图与 DOM/布局/对比度审计。

.DESCRIPTION
    调用 scripts\ui-audit\shot_web.py，自动启停临时 Vite 服务（或独立产物 dist-ui-audit 预览服务），
    在 Headless Edge/Chrome 下采集全部视图与交互态截图，并生成 audit-report.json 与 audit-report.md。

.EXAMPLE
    pwsh -File scripts\ui-audit\run-ui-audit.ps1
    pwsh -File scripts\ui-audit\run-ui-audit.ps1 -Serve dev -Regression -Scale 1 -StrictWarnings
    pwsh -File scripts\ui-audit\run-ui-audit.ps1 -Serve preview
    pwsh -File scripts\ui-audit\run-ui-audit.ps1 -Groups popover,apps -StrictWarnings
#>
[CmdletBinding()]
param(
    [ValidateSet('auto', 'dev', 'preview', 'none')]
    [string]$Serve = 'auto',
    [string[]]$Groups = @(),
    [string[]]$Cases = @(),
    [int]$Scale = 2,
    [string]$Out = 'out\ui-browser',
    [string]$Url = 'http://localhost:1420/',
    [switch]$StrictWarnings,
    [switch]$Regression,
    [string]$PythonExe = 'python'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ScriptDir = $PSScriptRoot
$ShotScript = Join-Path $ScriptDir 'shot_web.py'

if (-not (Test-Path -LiteralPath $ShotScript)) {
    throw "未找到截图审计脚本：$ShotScript"
}

$pyArgs = @(
    $ShotScript,
    '--serve', $Serve,
    '--scale', $Scale.ToString(),
    '--out', $Out,
    '--url', $Url
)

$flatGroups = @($Groups | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($flatGroups.Count -gt 0) {
    $pyArgs += '--groups'
    $pyArgs += $flatGroups
}

$flatCases = @($Cases | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($flatCases.Count -gt 0) {
    $pyArgs += '--cases'
    $pyArgs += $flatCases
}

if ($Regression) {
    $pyArgs += '--regression'
}

if ($StrictWarnings) {
    $pyArgs += '--strict-warnings'
}

Write-Host '=== Submixr 前端全场景截图与布局审计 ===' -ForegroundColor Cyan
Write-Host ("运行命令：{0} {1}" -f $PythonExe, ($pyArgs -join ' ')) -ForegroundColor DarkGray

& $PythonExe @pyArgs
exit $LASTEXITCODE
