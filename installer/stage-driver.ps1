# 从本机已安装的 usbip-win2 提取「最小驱动文件集」到 installer\driver\
#
# 用途：审核/复现。把本机 DriverStore + Program Files 里的驱动文件原样复制出来，
#       用于随安装包分发。**不修改任何字节**（驱动签名与文件哈希绑定）。
#
# 为什么要单独一个脚本：
#   驱动文件不在 GitHub release 里单独提供，只能从「已安装的机器」上提取。
#   这个脚本把提取过程固化成可复现的一步，并记录每个文件的来源路径与哈希，
#   方便审计「我们到底分发了什么、从哪来的」。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\stage-driver.ps1
#
# 退出码：0 = 成功，1 = 失败

param(
    [string]$OutDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $PSScriptRoot 'driver'
}

function Write-Step3 { param([string]$m) Write-Host "`n>>> $m" -ForegroundColor Cyan }
function Write-Ok3 { param([string]$m) Write-Host "    OK  $m" -ForegroundColor Green }
function Write-Bad3 { param([string]$m) Write-Host "    !!  $m" -ForegroundColor Red }

Write-Step3 '定位本机 usbip-win2 驱动文件'

# ── 驱动包在 DriverStore 里（带哈希后缀的目录名）──
$repo = Join-Path $env:WINDIR 'System32\DriverStore\FileRepository'
$udeDir = Get-ChildItem $repo -Directory -Filter 'usbip2_ude.inf_*' -ErrorAction SilentlyContinue |
    Select-Object -First 1
$filterDir = Get-ChildItem $repo -Directory -Filter 'usbip2_filter.inf_*' -ErrorAction SilentlyContinue |
    Select-Object -First 1

if (-not $udeDir) {
    Write-Bad3 '未找到 usbip2_ude.inf 驱动包 —— 本机可能未安装 usbip-win2'
    exit 1
}
if (-not $filterDir) {
    Write-Bad3 '未找到 usbip2_filter.inf 驱动包'
    exit 1
}

# ── usbip.exe 在安装目录 ──
$usbipExeCandidates = @(
    (Join-Path $env:ProgramFiles 'USBip\usbip.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'USBip\usbip.exe')
)
$usbipExe = $usbipExeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $usbipExe) {
    Write-Bad3 '未找到 usbip.exe（通常在 C:\Program Files\USBip\）'
    exit 1
}
$libUsbipDll = Join-Path (Split-Path $usbipExe -Parent) 'libusbip.dll'
if (-not (Test-Path $libUsbipDll)) {
    Write-Bad3 "未找到 libusbip.dll（期望与 usbip.exe 同目录：$libUsbipDll）"
    exit 1
}
$resourcesDll = Join-Path (Split-Path $usbipExe -Parent) 'resources.dll'
if (-not (Test-Path $resourcesDll)) {
    Write-Bad3 "未找到 resources.dll（期望与 usbip.exe 同目录：$resourcesDll）"
    exit 1
}
$devnodeExe = Join-Path (Split-Path $usbipExe -Parent) 'devnode.exe'
if (-not (Test-Path $devnodeExe)) {
    Write-Bad3 "未找到 devnode.exe（期望与 usbip.exe 同目录：$devnodeExe）"
    exit 1
}

Write-Ok3 "usbip2_ude   : $($udeDir.Name)"
Write-Ok3 "usbip2_filter: $($filterDir.Name)"
Write-Ok3 "usbip.exe    : $usbipExe"
Write-Ok3 "libusbip.dll : $libUsbipDll"
Write-Ok3 "resources.dll: $resourcesDll"
Write-Ok3 "devnode.exe  : $devnodeExe"

# ── 组装最小文件集 ──
Write-Step3 "复制到 $OutDir（原样复制，不修改任何字节）"

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
}

$manifest = New-Object System.Collections.Generic.List[object]

function Copy-Tracked {
    param([string]$Source, [string]$Name, [string]$Note)
    if (-not (Test-Path $Source)) {
        Write-Bad3 "缺少源文件：$Source"
        throw "缺少源文件：$Source"
    }
    $dest = Join-Path $OutDir $Name
    Copy-Item $Source $dest -Force
    $item = Get-Item $dest
    $hash = (Get-FileHash $dest -Algorithm SHA256).Hash
    $script:manifest.Add([pscustomobject]@{
            Name   = $Name
            Bytes  = $item.Length
            SHA256 = $hash
            Source = $Source
            Note   = $Note
        })
    Write-Ok3 ("{0,-22} {1,9:N0} B  {2}" -f $Name, $item.Length, $hash.Substring(0, 16) + '...')
}

Copy-Tracked (Join-Path $udeDir.FullName 'usbip2_ude.sys') 'usbip2_ude.sys' 'UDE 设备仿真驱动（微软 WHQL 签名）'
Copy-Tracked (Join-Path $udeDir.FullName 'usbip2_ude.inf') 'usbip2_ude.inf' '驱动安装信息'
Copy-Tracked (Join-Path $udeDir.FullName 'usbip2_ude.cat') 'usbip2_ude.cat' '驱动目录签名（Catalog）'
Copy-Tracked (Join-Path $filterDir.FullName 'usbip2_filter.sys') 'usbip2_filter.sys' 'USB 过滤器驱动（微软 WHQL 签名）'
Copy-Tracked (Join-Path $filterDir.FullName 'usbip2_filter.inf') 'usbip2_filter.inf' '驱动安装信息'
Copy-Tracked (Join-Path $filterDir.FullName 'usbip2_filter.cat') 'usbip2_filter.cat' '驱动目录签名（Catalog）'
Copy-Tracked $usbipExe 'usbip.exe' 'USB/IP 客户端工具（诊断用）'
Copy-Tracked $libUsbipDll 'libusbip.dll' 'usbip.exe 运行时依赖库（BSD-2-Clause）'
Copy-Tracked $resourcesDll 'resources.dll' 'usbip.exe 本地化资源库（BSD-2-Clause）'
Copy-Tracked $devnodeExe 'devnode.exe' 'UDE 根枚举设备节点安装/移除工具（BSD-2-Clause）'

# ── SHA256SUMS.txt（安装前核对用）──
$sumLines = $manifest | ForEach-Object { "$($_.SHA256)  $($_.Name)" }
$sumLines | Set-Content -Path (Join-Path $OutDir 'SHA256SUMS.txt') -Encoding ASCII
Write-Ok3 'SHA256SUMS.txt'

# ── DRIVER-MANIFEST.md（审计用，记录来源与许可）──
Write-Step3 '生成审计清单 DRIVER-MANIFEST.md'

$md = New-Object System.Text.StringBuilder
[void]$md.AppendLine('# 内嵌驱动文件清单（审计用）')
[void]$md.AppendLine('')
[void]$md.AppendLine('本文件由 `stage-driver.ps1` 自动生成，记录随 Submixr 安装包分发的驱动文件。')
[void]$md.AppendLine('')
[void]$md.AppendLine('## 许可')
[void]$md.AppendLine('')
[void]$md.AppendLine('全部文件来自 **usbip-win2** 项目，采用 **BSD-2-Clause** 许可：')
[void]$md.AppendLine('')
[void]$md.AppendLine('```')
[void]$md.AppendLine('Copyright (c) 2022-2026 Vadym Hrynchyshyn <vadimgrn@gmail.com>')
[void]$md.AppendLine('```')
[void]$md.AppendLine('')
[void]$md.AppendLine('BSD-2-Clause 要求再分发时保留上述版权声明（安装器许可页已显示）。')
[void]$md.AppendLine('')
[void]$md.AppendLine('## 文件清单')
[void]$md.AppendLine('')
[void]$md.AppendLine('| 文件 | 字节 | SHA256 | 说明 |')
[void]$md.AppendLine('|---|---|---|---|')
foreach ($entry in $manifest) {
    [void]$md.AppendLine("| ``$($entry.Name)`` | $($entry.Bytes) | ``$($entry.SHA256)`` | $($entry.Note) |")
}
[void]$md.AppendLine('')
[void]$md.AppendLine('## 典型来源路径')
[void]$md.AppendLine('')
foreach ($entry in $manifest) {
    $sanitizedSource = $entry.Source -replace '(_amd64_)[0-9a-fA-F]+', '${1}<hash>'
    [void]$md.AppendLine("- ``$($entry.Name)`` ← ``$sanitizedSource``")
}
[void]$md.AppendLine('')
[void]$md.AppendLine('## 签名验证')
[void]$md.AppendLine('')
[void]$md.AppendLine('两个 `.sys` 驱动均由微软 WHQL 签名：')
[void]$md.AppendLine('')
[void]$md.AppendLine('```')
[void]$md.AppendLine('CN=Microsoft Windows Hardware Compatibility Publisher, O=Microsoft Corporation,')
[void]$md.AppendLine('L=Redmond, S=Washington, C=US')
[void]$md.AppendLine('```')
[void]$md.AppendLine('')
[void]$md.AppendLine('**约束：这些文件一个字节都不能改。** 签名与文件哈希绑定，改动会导致签名失效、驱动无法加载。')
[void]$md.AppendLine('本清单的 SHA256 值就是基线，`Install-Driver.ps1` 安装前会逐个核对。')
$md.ToString() | Set-Content -Path (Join-Path $OutDir 'DRIVER-MANIFEST.md') -Encoding UTF8
Write-Ok3 'DRIVER-MANIFEST.md'

# ── 签名复验 ──
Write-Step3 '复验驱动数字签名'
$allValid = $true
foreach ($sys in @('usbip2_ude.sys', 'usbip2_filter.sys', 'usbip.exe', 'devnode.exe')) {
    $sig = Get-AuthenticodeSignature (Join-Path $OutDir $sys)
    if ($sig.Status -eq 'Valid') {
        $subject = $sig.SignerCertificate.Subject
        $short = if ($subject -match 'CN=([^,]+)') { $Matches[1] } else { $subject }
        Write-Ok3 "$sys  →  $short"
    } else {
        Write-Bad3 "$sys 签名无效：$($sig.Status)"
        $allValid = $false
    }
}

$totalBytes = ($manifest | Measure-Object -Property Bytes -Sum).Sum
Write-Host "`n=== 完成：$($manifest.Count) 个文件，共 $([math]::Round($totalBytes/1MB,2)) MB ===" -ForegroundColor $(if ($allValid) { 'Green' } else { 'Red' })

if (-not $allValid) { exit 1 }
exit 0
