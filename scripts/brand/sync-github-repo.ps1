#Requires -Version 7.0
<#
.SYNOPSIS
    一键将仓库文档与宣传官网中的 GitHub 占位仓库标识同步为真实仓库。
.DESCRIPTION
    在将 Submixr 推送至 GitHub 正式仓库前，运行本脚本可自动更新
    README.md、README.en.md 与可选的 private\website\src\config\site.ts 中的
    owner/repo 标识，使动态 Shields.io 徽章、Releases 下载链接、
    Star History 图表与官网跳转按钮全部指向真实仓库。
.EXAMPLE
    pwsh -File scripts\brand\sync-github-repo.ps1 -Repo yourname/Submixr
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$')]
    [string]$Repo,

    [Parameter(Mandatory = $false)]
    [ValidatePattern('^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$')]
    [string]$From = 'OWNER/Submixr'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Resolve-Path (Join-Path $PSScriptRoot '..\..')

$targets = @(
    (Join-Path $repoRoot 'README.md'),
    (Join-Path $repoRoot 'README.en.md'),
    (Join-Path $repoRoot 'private\website\src\config\site.ts')
)

$updatedCount = 0

foreach ($filePath in $targets) {
    if (-not (Test-Path -LiteralPath $filePath)) {
        Write-Warning "跳过不存在的目标文件：$filePath"
        continue
    }

    $content = [System.IO.File]::ReadAllText($filePath, [System.Text.Encoding]::UTF8)
    if (-not $content.Contains($From)) {
        Write-Host "[无需修改] $filePath（未找到 '$From'）"
        continue
    }

    $newContent = $content.Replace($From, $Repo)
    # 使用无 BOM UTF-8 保持仓库脚本与 Markdown 编码一致
    $utf8NoBom = [System.Text.UTF8Encoding]::new($false)
    [System.IO.File]::WriteAllText($filePath, $newContent, $utf8NoBom)
    $updatedCount++
    Write-Host "[已同步] $filePath : '$From' -> '$Repo'"
}

if ($updatedCount -eq 0) {
    Write-Warning "未替换任何文件。若此前已同步过其他仓库名，请通过 -From 指定原仓库标识。"
} else {
    Write-Host "同步完成，共更新 $updatedCount 个文件。"
}
