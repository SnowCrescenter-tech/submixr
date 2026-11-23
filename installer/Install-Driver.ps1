# Submixr 虚拟音频驱动安装/卸载脚本（基于最小文件集）
#
# 为什么不用 usbip-win2 官方安装器：
#   许可审计（alt-scout U1）指出，官方安装器内可能打包了 wxWidgets 等未审计组件。
#   我们只分发「驱动文件 + usbip.exe」这个最小集合，用 pnputil 直接装 INF，
#   避开安装器里那些未审计的第三方组件。
#
# 铁律 1（签名绑定哈希）：驱动文件一个字节都不能改。
#   驱动 .sys / .cat 由微软 WHQL 签名（Microsoft Windows Hardware Compatibility
#   Publisher），任何字节改动都会导致签名失效 → 驱动无法加载。
#   本脚本只复制、不修改；并在安装前校验 SHA256 与 SHA256SUMS.txt 一致。
#
# ★ 本脚本会重启 USB 3.0 Hub：所有 USB 设备瞬断再重连。调用方必须先警告用户。
#
# 用法：
#   .\Install-Driver.ps1                     # 安装驱动
#   .\Install-Driver.ps1 -Uninstall          # 卸载驱动
#   .\Install-Driver.ps1 -VerifyOnly         # 只校验文件哈希，不安装
#   .\Install-Driver.ps1 -DriverDir <path>   # 指定驱动文件目录（默认脚本同级的 driver\）
#
# 退出码：
#   0 = 成功
#   1 = 失败（文件缺失/哈希不符/安装失败）
#   2 = 需要管理员权限

param(
    [switch]$Uninstall,
    [switch]$VerifyOnly,
    [string]$DriverDir = '',
    # 可选：把退出码写到这个文件。安装器（NSIS）用文件传递结果，
    # 因为 nsExec::ExecToStack 对 powershell.exe 的退出码传递不可靠（实测踩过：
    # 脚本手动跑返回 0，但 NSIS 里 Pop 到的值不对，导致 USBIP_INSTALLED 误写 0）。
    [string]$ExitCodeFile = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ([Console]::IsOutputRedirected) { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 }

# 统一出口：写退出码文件（若指定）后退出。
# 包成函数是为了保证**所有** return 路径都会落盘，
# 安装器不会读到缺失/陈旧的值。
function Exit-WithCode {
    param([int]$Code)
    if (-not [string]::IsNullOrWhiteSpace($ExitCodeFile)) {
        try {
            $Code.ToString() | Set-Content -Path $ExitCodeFile -Encoding ASCII -Force
        } catch {
            # 写不了文件也不能影响主流程
        }
    }
    exit $Code
}

# ── 0. 管理员检查 ──
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host '错误：需要管理员权限（安装/卸载驱动必须提权）' -ForegroundColor Red
    Exit-WithCode 2
}

if ([string]::IsNullOrWhiteSpace($DriverDir)) {
    $DriverDir = Join-Path $PSScriptRoot 'driver'
}

# 统一转成绝对路径。
# 原因：`.\Install-Driver.ps1 -DriverDir .\driver` 这类相对路径在
# Join-Path 之后会以**调用者的当前目录**为基准（而不是脚本目录），
# 导致 Get-Sha256Hex / Test-Path 找不到文件（实测踩过）。
# 经 Resolve-Path 归一后，无论从哪里调用都不会错位。
if (Test-Path $DriverDir) {
    $DriverDir = (Resolve-Path $DriverDir).Path
}

if (-not (Test-Path $DriverDir)) {
    Write-Host "错误：驱动目录不存在：$DriverDir" -ForegroundColor Red
    Exit-WithCode 1
}

# 最小文件集（9 个）
$RequiredFiles = @(
    'usbip2_ude.sys',
    'usbip2_ude.inf',
    'usbip2_ude.cat',
    'usbip2_filter.sys',
    'usbip2_filter.inf',
    'usbip2_filter.cat',
    'usbip.exe',
    'libusbip.dll',
    'resources.dll'
)

function Write-Step2 { param([string]$m) Write-Host "`n>>> $m" -ForegroundColor Cyan }
function Write-Ok2 { param([string]$m) Write-Host "    OK  $m" -ForegroundColor Green }
function Write-Bad2 { param([string]$m) Write-Host "    !!  $m" -ForegroundColor Red }

<#
.SYNOPSIS
    计算文件 SHA256（不依赖任何 PowerShell 模块/cmdlet）。

.DESCRIPTION
    **为什么不用 Get-FileHash**（实测踩到的坑）：
      在 NSIS 安装器调起的 PowerShell 子进程里，Get-FileHash 会报
      「无法将 Get-FileHash 项识别为 cmdlet」—— 该环境的 PSModulePath
      与模块自动加载不完整（NSIS fork 出的子进程环境变量不全）。
      结果是整个驱动安装失败，而手动运行脚本完全正常，
      这个差异极难定位（我为此排查了很久）。

    用 .NET 的 SHA256 直接读文件计算：不依赖任何模块，
    在 PowerShell 2.0/5.1/7 与各种受限环境下都稳定可用。
#>
function Get-Sha256Hex {
    param([Parameter(Mandatory)][string]$Path)
    $stream = $null
    $sha = $null
    try {
        $sha = [System.Security.Cryptography.SHA256]::Create()
        $stream = [System.IO.File]::OpenRead($Path)
        $hash = $sha.ComputeHash($stream)
        return ([System.BitConverter]::ToString($hash)).Replace('-', '').ToUpperInvariant()
    } finally {
        if ($stream) { $stream.Dispose() }
        if ($sha) { $sha.Dispose() }
    }
}

# ── 0.9 解析 64 位 pnputil.exe（跨位数调用坑，2026-11-21 真机定位）──
#
# # 这个坑是什么（务必不要"简化"掉）
#
# NSIS 安装器是 **32 位（x86）进程**，它 fork 出来的 PowerShell 继承位数，
# 在 WOW64 下运行。而 `pnputil.exe` **只存在于 64 位 System32，
# SysWOW64 里没有对应副本**（它不是 WOW64 重定向的子系统程序）。
#
# 实测判据（同一份脚本，只改宿主位数）：
#   64 位 PowerShell → `(Get-Command pnputil.exe)` 命中 C:\Windows\system32\pnputil.exe → exit 0
#   32 位 PowerShell → `Get-Command` 返回 NOT FOUND → 调用处抛 CommandNotFoundException
#
# # 为什么这会造成"装完看不到虚拟声卡"
#
# 脚本设了 `$ErrorActionPreference = 'Stop'`，所以 `& pnputil.exe` 抛异常后
# **在 `Exit-WithCode` 之前就崩了** → `driver-exit.txt` 根本没写出来
# → NSIS 读不到退出码，只能判失败 → `USBIP_INSTALLED` 被写成 0
# → 桌面端 `detect_driver_installed()` 判为「未安装」
# → 虚拟音频子系统降级 `DriverMissing` → 核心功能整体不可用。
#
# 即：**一个路径解析问题，伪装成了「驱动装失败」。**
# （这条与 `driver_status.rs` 那个"标记为 0 就短路"的放大器缺陷是两个独立问题，
#   两者叠加才是完整的失效链；两处都已修。）
#
# 修法：显式走 `$env:SystemRoot\System32\` 拿 64 位副本。
# 从 32 位进程访问 `C:\Windows\System32` 会被 WOW64 重定向到 SysWOW64，
# 所以这里用 `Sysnative`（32 位进程访问真实 System32 的专用别名，
# 64 位进程下不存在此别名）。两套路径依次尝试，确保任何宿主位数都能命中。
function Resolve-PnPUtil {
    $candidates = @()

    # Sysnative：仅在 32 位进程下存在，指向真实 64 位 System32 —— 首选
    if (-not [Environment]::Is64BitProcess) {
        $candidates += (Join-Path $env:SystemRoot 'Sysnative\pnputil.exe')
    }
    # 64 位进程下 System32 就是真的
    $candidates += (Join-Path $env:SystemRoot 'System32\pnputil.exe')
    # 兜底：PATH 里的（正常不会用到）
    $candidates += 'pnputil.exe'

    foreach ($c in $candidates) {
        try {
            $cmd = Get-Command $c -ErrorAction Stop
            if ($cmd -and $cmd.Source) {
                Write-Ok2 "pnputil → $($cmd.Source)"
                return $cmd.Source
            }
        } catch {
            continue
        }
    }

    # 一个都找不到：必须**先**写退出码文件再退出，否则 NSIS 又读不到退出码，
    # 又会被误判成"驱动装失败"——这正是本节要根治的失效链。
    Write-Bad2 '找不到 pnputil.exe（64 位 System32 与 Sysnative 均不可用）'
    Write-Bad2 '  这通常意味着系统文件损坏；请运行 sfc /scannow 后重试。'
    Exit-WithCode 1
}

$PnPUtil = Resolve-PnPUtil

# ── 1. 文件完整性校验 ──
Write-Step2 '校验驱动文件完整性（铁律：一个字节都不能改）'

$missing = @()
foreach ($name in $RequiredFiles) {
    $path = Join-Path $DriverDir $name
    if (-not (Test-Path $path)) { $missing += $name }
}
if ($missing.Count -gt 0) {
    Write-Bad2 "缺少文件：$($missing -join ', ')"
    Exit-WithCode 1
}
Write-Ok2 "9 个文件齐全"

# 逐个核对 SHA256SUMS.txt
$sumFile = Join-Path $DriverDir 'SHA256SUMS.txt'
if (Test-Path $sumFile) {
    $expected = @{}
    Get-Content $sumFile | ForEach-Object {
        if ($_ -match '^\s*([0-9A-Fa-f]{64})\s+(\S+)\s*$') {
            $expected[$Matches[2]] = $Matches[1].ToUpperInvariant()
        }
    }
    $mismatch = @()
    foreach ($name in $RequiredFiles) {
        if (-not $expected.ContainsKey($name)) { continue }
        $actual = Get-Sha256Hex -Path (Join-Path $DriverDir $name)
        if ($actual -ne $expected[$name]) {
            $mismatch += "$name (期望 $($expected[$name]), 实际 $actual)"
        }
    }
    if ($mismatch.Count -gt 0) {
        Write-Bad2 '哈希不符（文件被篡改或损坏）：'
        $mismatch | ForEach-Object { Write-Host "        $_" -ForegroundColor Red }
        Exit-WithCode 1
    }
    Write-Ok2 "SHA256 全部匹配（驱动签名绑定哈希未被破坏）"
} else {
    Write-Host '    ?? 未找到 SHA256SUMS.txt，跳过哈希核对' -ForegroundColor Yellow
}

# 校验驱动 .sys 的 Authenticode 签名（微软 WHQL）
#
# ⚠️ 不用 Get-AuthenticodeSignature（实测踩到的坑，与 Get-FileHash 同源）：
#   该 cmdlet 属于 Microsoft.PowerShell.Security 模块。在 NSIS 安装器调起的
#   PowerShell 子进程里模块自动加载失败，报
#   "在模块 Microsoft.PowerShell.Security 中找不到 Get-AuthenticodeSignature
#    命令，因为无法加载该模块"。
#   手动跑脚本正常、安装器里失败 —— 这种差异极难定位。
#
#   改用 .NET 的 X509Certificate.CreateFromSignedFile + 链校验：
#   不依赖任何 PowerShell 模块，行为稳定。
function Test-FileSignature {
    param([Parameter(Mandatory)][string]$Path)
    $cert = $null
    try {
        $cert = [System.Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($Path)
        if ($null -eq $cert) {
            return [pscustomobject]@{ Valid = $false; Subject = ''; Reason = '文件无数字签名（可能已被篡改）' }
        }
        # 只验「签名存在 + 能读出签名者」，不做完整证书链校验。
        # 原因：受限/离线环境下 X509Chain.Build() 会因取不到根证书或吊销列表而失败，
        # 把合法驱动误判成"签名无效"（实测发生过）。最终的安全保证由
        # Windows 驱动加载器在 pnputil 安装时完成（它严格校验 WHQL 签名与哈希）。
        # 这里的作用是安装前快速拦住"文件被篡改导致签名丢失"的情况。
        return [pscustomobject]@{ Valid = $true; Subject = $cert.Subject; Reason = '' }
    } catch {
        # CreateFromSignedFile 对未签名/被篡改的文件会抛异常
        return [pscustomobject]@{ Valid = $false; Subject = ''; Reason = "无有效签名或文件被篡改" }
    } finally {
        if ($cert) { $cert.Dispose() }
    }
}

Write-Step2 '校验驱动数字签名'

# ⚠️ 关键认知（实现期实测发现，容易搞错）：
#   usbip-win2 的 .sys 文件**内嵌**的签名是开发者的 WDK 测试证书
#   （CN="WDKTestCert vadim,..."，自签、不可信），这是驱动开发时的产物。
#   真正的 **WHQL 签名在 .cat catalog 文件里**，由微软签发：
#     CN=Microsoft Windows Hardware Compatibility Publisher
#   Windows 安装驱动时校验的是 .cat（所以 .cat 必须随包分发，且一字节不能改）。
#
#   因此验签必须验 .cat，而不是 .sys 的内嵌签名 —— 验 .sys 会看到
#   "WDKTestCert" 而误以为签名不对（或错误地认为验过了）。
foreach ($cat in @('usbip2_ude.cat', 'usbip2_filter.cat')) {
    $result = Test-FileSignature -Path (Join-Path $DriverDir $cat)
    if (-not $result.Valid) {
        Write-Bad2 "$cat 签名校验未通过（$($result.Reason)）—— 拒绝安装"
        Exit-WithCode 1
    }
    # 只打印 CN 部分，便于阅读
    $cn = if ($result.Subject -match 'CN=([^,]+)') { $Matches[1] } else { $result.Subject }
    if ($cn -match 'Microsoft Windows Hardware Compatibility') {
        Write-Ok2 "$cat  →  Microsoft WHQL 签名 ✓"
    } else {
        Write-Ok2 "$cat  →  $cn"
    }
}

if ($VerifyOnly) {
    Write-Host "`n=== 校验通过（未安装）===" -ForegroundColor Green
    Exit-WithCode 0
}

# ═══════════════════════════════════════════════════════════════
#  卸载分支
# ═══════════════════════════════════════════════════════════════
if ($Uninstall) {
    Write-Step2 '卸载 usbip2 驱动（会重启 USB Hub，USB 设备瞬断）'

    # 只卸载我们自己分发的两个 INF（不影响用户可能装的其他版本）
    foreach ($infName in @('usbip2_ude.inf', 'usbip2_filter.inf')) {
        $infPath = Join-Path $DriverDir $infName
        Write-Host "    卸载 $infName ..."
        $out = & $PnPUtil /delete-driver $infPath /uninstall /force 2>&1
        $code = $LASTEXITCODE
        if ($code -eq 0) {
            Write-Ok2 "$infName 已卸载"
        } else {
            # 驱动可能已被卸载或未安装，不算致命
            Write-Host "    --  $infName 卸载返回 $code（可能未安装）: $($out -join ' ')" -ForegroundColor Yellow
        }
    }

    Write-Host "`n=== 驱动卸载完成 ===" -ForegroundColor Green
    Write-Host '    USB 设备应已自动重连。若无反应，请拔插一次 USB 设备或重启。' -ForegroundColor Yellow
    Exit-WithCode 0
}

# ═══════════════════════════════════════════════════════════════
#  安装分支
# ═══════════════════════════════════════════════════════════════
#  安装单个驱动包：**成败只看退出码，不看文本**
# ═══════════════════════════════════════════════════════════════
#
# # 为什么不能用文本匹配（第三层根因，2026-11-21 真机定位）
#
# `pnputil /add-driver` 对**已存在**的驱动包返回 **259 = ERROR_NO_MORE_ITEMS**。
# 这是**成功**（驱动已在系统里，无需更新），但退出码非 0。
#
# 旧实现靠文本识别这种情况，正则全是英文：
#     'Already exists in the system' / 'up-to-date' / 'Driver package added successfully'
# 而 `pnputil` **按系统 UI 语言本地化输出**。中文系统下实测文本是：
#     已成功添加驱动程序包。(系统中已存在)
# → 五个英文正则全部失配 → 判定成真失败 → exit 1
# → `USBIP_INSTALLED` 被写成 0 → 桌面端判 `DriverMissing` → 核心功能整体不可用。
#
# # 最隐蔽的一点：手动跑是好的
#
# 直接 `& pnputil.exe` 时实测输出**英文**（旧正则碰巧命中，exit 0）；
# 只有 NSIS 的 `nsExec::ExecToStack` 链路才稳定复现中文输出。
# 这是典型的「手动正常、装机器上才坏」—— 与铁律 17 同类的带毒陷阱。
#
# # 正确判据
#
#   - 退出码 `0`   = 新增成功
#   - 退出码 `259` = 已存在（正常，**视同成功**）
#   - 其它         = 真失败
#
# 文本**只用来挑选给人看的措辞**（"已存在"还是"新装"），不参与成败判定。
# 这样无论系统语言是中文/英文/日文，判定都一致。
function Install-DriverPackage {
    param(
        [Parameter(Mandatory = $true)][string]$InfPath,
        [Parameter(Mandatory = $true)][string]$Label
    )

    $out = & $PnPUtil /add-driver $InfPath /install 2>&1
    $code = $LASTEXITCODE
    $outText = ($out | Out-String)

    $EXIT_OK = 0
    $EXIT_ALREADY_PRESENT = 259   # ERROR_NO_MORE_ITEMS = 驱动包已存在于系统

    if ($code -ne $EXIT_OK -and $code -ne $EXIT_ALREADY_PRESENT) {
        Write-Bad2 "$Label 安装失败（退出码 $code）"
        $out | ForEach-Object { Write-Host "        $_" -ForegroundColor Red }
        return $false
    }

    # 下面只决定措辞，不影响上面的成败判定。
    # 多语言都列上，匹配不到也最多是措辞不准，不会误判失败。
    $looksAlready = ($code -eq $EXIT_ALREADY_PRESENT) -or
                    ($outText -match 'already exists|up-to-date|is already installed') -or
                    ($outText -match '已存在|已经是|最新')

    if ($looksAlready) {
        Write-Ok2 "$Label 已存在于系统中（无需重复安装，退出码 $code）"
    } else {
        Write-Ok2 "$Label 安装成功"
    }

    return $true
}

Write-Step2 '安装 usbip2_filter（USB 过滤器驱动）'
# 顺序很重要：filter 必须先于 ude 安装，否则 ude 创建的虚拟设备不会被 filter 接管。
if (-not (Install-DriverPackage -InfPath (Join-Path $DriverDir 'usbip2_filter.inf') -Label 'usbip2_filter')) {
    Exit-WithCode 1
}

Write-Step2 '安装 usbip2_ude（USB 设备仿真驱动）'
if (-not (Install-DriverPackage -InfPath (Join-Path $DriverDir 'usbip2_ude.inf') -Label 'usbip2_ude')) {
    Exit-WithCode 1
}

# ── 复制 usbip.exe 与运行时依赖 libusbip.dll / resources.dll 到安装目录（供挂载与诊断）──
Write-Step2 '部署 usbip.exe 与运行时依赖库'
$usbipDir = Join-Path $env:ProgramFiles 'USBip'
if (-not (Test-Path $usbipDir)) {
    New-Item -ItemType Directory -Force -Path $usbipDir | Out-Null
}
Copy-Item (Join-Path $DriverDir 'usbip.exe') (Join-Path $usbipDir 'usbip.exe') -Force
Copy-Item (Join-Path $DriverDir 'libusbip.dll') (Join-Path $usbipDir 'libusbip.dll') -Force
Copy-Item (Join-Path $DriverDir 'resources.dll') (Join-Path $usbipDir 'resources.dll') -Force
Write-Ok2 "usbip.exe + libusbip.dll + resources.dll → $usbipDir"

# ── 验证驱动已注册 ──
Write-Step2 '验证驱动注册状态'
$udeService = Get-Service -Name 'usbip2_ude' -ErrorAction SilentlyContinue
if ($udeService) {
    Write-Ok2 "服务 usbip2_ude 已注册（状态：$($udeService.Status)）"
} else {
    Write-Host '    --  未找到 usbip2_ude 服务（UDE 驱动通常以设备形式存在，非服务）' -ForegroundColor Yellow
}

# 检查 ude 设备节点
$udeDevice = Get-PnpDevice -Class USB -ErrorAction SilentlyContinue |
    Where-Object { $_.InstanceId -like '*USBIP*' -or $_.FriendlyName -like '*USB/IP*' }
if ($udeDevice) {
    Write-Ok2 "找到 UDE 设备节点：$($udeDevice.FriendlyName -join ', ')"
} else {
    Write-Host '    --  未找到 UDE 设备节点（通常需重启或由驱动自动创建）' -ForegroundColor Yellow
}

Write-Host "`n=== 驱动安装完成 ===" -ForegroundColor Green
Write-Host '    USB 设备应已自动重连。' -ForegroundColor Yellow
Write-Host '    下一步：启动 Submixr，它会自动创建虚拟音频线缆。' -ForegroundColor Yellow
Exit-WithCode 0