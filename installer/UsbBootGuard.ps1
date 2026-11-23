# USB 启动检测（Install-time guard）
#
# usbip-win2 Issue #201（open）：Windows To Go / USB 启动的机器安装 usbip-win2 后
# 会在 root hub 上残留 usbip2_filter 过滤器 → 无限重启进恢复环境 = 变砖。
#
# 上游自己在 issue 里也请求下游安装器做这个检查。这是发布前必须挡住的坑。
#
# 本文件被两个地方使用：
#   1. NSIS 安装器（installer\submixr.nsi）在 .onInit 里调用检测并拒绝安装
#   2. 独立诊断脚本（installer\Check-UsbBoot.ps1）供人工排查
#
# 用法：
#   . .\UsbBootGuard.ps1                 # dot-source 后调用 Get-UsbBootStatus
#   .\UsbBootGuard.ps1                   # 直接运行 CLI，打印判定结果
#
# 退出码（CLI 模式）：
#   0 = 非 USB 启动，可以安装
#   1 = 检测到 USB 启动，必须拒绝安装
#   2 = 检测失败（无法确定），保守处理 = 拒绝安装

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ([Console]::IsOutputRedirected) { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 }

# 判定为「USB 启动」的证据类别（用于日志/报告）
$script:UsbEvidence = New-Object System.Collections.Generic.List[string]

function Add-UsbEvidence {
    param([string]$Message)
    $script:UsbEvidence.Add($Message)
}

<#
.SYNOPSIS
    纯判定函数：根据物理盘属性判断是否为 USB 启动介质。

.DESCRIPTION
    单独抽出来是为了**可测试** —— 本机无法真的从 USB 启动，只能靠注入
    合成属性来验证拒绝分支（见 Test-UsbBootGuard.ps1）。

    多重判据，任意命中即判定为 USB：
      A. InterfaceType 含 USB
      B. MediaType 含 Removable/External/USB
      C. PNPDeviceID 以 USBSTOR\ 或 USB\ 开头（最硬证据）
      F. BusType（Get-Disk）等于 USB

    为什么不能只靠单字段：
      - NVMe SSD 在 WMI 里报 InterfaceType=SCSI（不是 NVMe）
      - USB 外置 SSD 很多报 MediaType=Fixed hard disk media

.OUTPUTS
    bool: true = 是 USB 启动介质
#>
function Test-UsbDiskProperties {
    param(
        [string]$InterfaceType = '',
        [string]$MediaType = '',
        [string]$PnpDeviceId = '',
        [string]$BusType = ''
    )

    $evidence = New-Object System.Collections.Generic.List[string]

    # A. InterfaceType 含 USB
    if ($InterfaceType -match 'USB') {
        $evidence.Add("InterfaceType=$InterfaceType")
    }
    # B. MediaType 可移动 / 外置
    if ($MediaType -match 'Removable|External|USB') {
        $evidence.Add("MediaType=$MediaType")
    }
    # C. PNP 实例路径 —— 最硬的证据
    if ($PnpDeviceId -match '^\s*USBSTOR\\' -or $PnpDeviceId -match '^\s*USB\\') {
        $evidence.Add("PNPDeviceID 前缀=$($PnpDeviceId.Split('\')[0])")
    }
    # F. Get-Disk 的 BusType
    if ($BusType -match '^USB$') {
        $evidence.Add("BusType=$BusType")
    }

    return ($evidence.Count -gt 0)
}

<#
.SYNOPSIS
    判断当前系统盘是否位于 USB 设备上。

.DESCRIPTION
    用多重判据，不依赖单一字段：
      A. 系统盘物理盘的 InterfaceType 是否含 USB
      B. MediaType 是否为可移动
      C. 物理盘 PNPDeviceID 是否以 USBSTOR\ 或 USB\ 开头
      D. 系统盘逻辑盘 DriveType 是否为可移动盘（2）
      E. Windows To Go 标记（HKLM\...\PortableOperatingSystem = 1）
      F. PHYSICALDRIVE 的 BusType（Storage namespace）

    为什么不用单一判据：NVMe SSD 在 Windows 上 InterfaceType 显示为 SCSI
    （不是 NVMe），所以 InterfaceType 本身不足以识别「非 USB」；而 USB 外置
    SSD 也可能报 MediaType=Fixed。必须交叉验证。

.OUTPUTS
    PSCustomObject:
      IsUsbBoot   : bool   是否判定为 USB 启动（true = 必须拒绝安装）
      Determined  : bool   是否成功得出结论（false = 检测失败）
      Reason      : string 面向用户的中文说明
      Details     : 诊断明细（每行一条）
#>
function Get-UsbBootStatus {
    $script:UsbEvidence.Clear()
    $details = New-Object System.Collections.Generic.List[string]

    # ── E. PortableOperatingSystem：**只作旁证，绝不作决定性判据** ──
    #
    # ⚠️ 重要教训（实现期实测发现，差点造成产品级事故）：
    # 微软官方 KB2778881 明确说这个 DWORD 的「**默认值就是 1**」：
    #   "Change the value data to 0 (The default value is 1)"
    # https://learn.microsoft.com/en-us/troubleshoot/windows-client/setup-upgrade-and-drivers/windows-8-incorrectly-reported-as-wtg-installation
    #
    # 本机实测印证：开发机是 WD_BLACK SN7100 NVMe（BusType=NVMe、
    # PNPDeviceID=SCSI\DISK&VEN_NVME\...），但 PortableOperatingSystem = 1。
    # 若拿它当决定性判据 → **所有正常用户都会被拒绝安装**，这是产品级事故。
    #
    # 所以：它只进诊断明细，不参与 IsUsbBoot 判定。
    # 微软官方推荐的 WTG 判据是「系统盘是否被识别为可移动驱动器」，
    # 即下面的物理盘判据（A / B / C / F）。
    $portable = $null
    try {
        $portable = (Get-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control' `
                -Name 'PortableOperatingSystem' -ErrorAction Stop).PortableOperatingSystem
    } catch {
        $portable = $null
    }
    $details.Add("PortableOperatingSystem = $(if ($null -eq $portable) { '<不存在>' } else { $portable })  [仅旁证，不参与判定]")

    # ── 找到系统盘对应的物理盘 ──
    $systemDrive = $env:SystemDrive   # 形如 "C:"
    if ([string]::IsNullOrWhiteSpace($systemDrive)) {
        $details.Add('无法读取 SystemDrive 环境变量')
        return [pscustomobject]@{
            IsUsbBoot  = $false
            Determined = $false
            Reason     = '无法读取系统盘盘符，无法判断是否为 USB 启动'
            Details    = $details
        }
    }
    $details.Add("SystemDrive = $systemDrive")

    $logical = Get-CimInstance -ClassName Win32_LogicalDisk `
        -Filter "DeviceID='$systemDrive'" -ErrorAction SilentlyContinue
    if (-not $logical) {
        $details.Add("WMI 查不到 $systemDrive 的逻辑盘")
        return [pscustomobject]@{
            IsUsbBoot  = $false
            Determined = $false
            Reason     = "WMI 无法查询 $systemDrive，无法判断是否为 USB 启动"
            Details    = $details
        }
    }
    $details.Add("逻辑盘 DriveType = $($logical.DriveType)  (2=可移动, 3=本地, 4=网络)")

    # ── D. 逻辑盘本身是可移动盘 → 强证据 ──
    # DriveType 2 = Removable。但注意：某些 U 盘会被识别成 3（固件伪装成固定盘），
    # 所以这里只作为「加分证据」，不作为唯一判据。
    if ($logical.DriveType -eq 2) {
        Add-UsbEvidence '系统盘逻辑盘 DriveType=2（可移动盘）'
    }

    # ── 盘符 → 分区 → 物理盘 ──
    $l2p = Get-CimInstance -ClassName Win32_LogicalDiskToPartition -ErrorAction SilentlyContinue |
        Where-Object { $_.Dependent.DeviceID -eq $systemDrive }
    if (-not $l2p) {
        $details.Add('无法把系统盘映射到分区')
        return [pscustomobject]@{
            IsUsbBoot  = $false
            Determined = $false
            Reason     = '无法把系统盘映射到分区，无法判断是否为 USB 启动'
            Details    = $details
        }
    }
    $partitionId = $l2p.Antecedent.DeviceID
    $details.Add("分区 = $partitionId")

    $d2p = Get-CimInstance -ClassName Win32_DiskDriveToDiskPartition -ErrorAction SilentlyContinue |
        Where-Object { $_.Dependent.DeviceID -eq $partitionId }
    if (-not $d2p) {
        $details.Add('无法把分区映射到物理盘')
        return [pscustomobject]@{
            IsUsbBoot  = $false
            Determined = $false
            Reason     = '无法把分区映射到物理盘，无法判断是否为 USB 启动'
            Details    = $details
        }
    }
    $diskDeviceId = $d2p.Antecedent.DeviceID
    $details.Add("物理盘 = $diskDeviceId")

    $physical = Get-CimInstance -ClassName Win32_DiskDrive `
        -Filter "DeviceID='$($diskDeviceId -replace '\\', '\\')'" -ErrorAction SilentlyContinue
    if (-not $physical) {
        # 过滤器转义在某些环境下会失败，改用全量枚举后匹配（更稳）
        $physical = Get-CimInstance -ClassName Win32_DiskDrive -ErrorAction SilentlyContinue |
            Where-Object { $_.DeviceID -eq $diskDeviceId }
    }
    if (-not $physical) {
        $details.Add('无法取得物理盘属性')
        return [pscustomobject]@{
            IsUsbBoot  = $false
            Determined = $false
            Reason     = '无法取得系统盘物理属性，无法判断是否为 USB 启动'
            Details    = $details
        }
    }

    # ── A / B / C / F. 物理盘判据（统一走纯函数，保证与单测同一套逻辑） ──
    $interfaceType = "$($physical.InterfaceType)"
    $mediaType = "$($physical.MediaType)"
    $pnpId = "$($physical.PNPDeviceID)"
    $model = "$($physical.Model)"

    $details.Add("  Model         = $model")
    $details.Add("  InterfaceType = $interfaceType")
    $details.Add("  MediaType     = $mediaType")
    $details.Add("  PNPDeviceID   = $pnpId")
    $details.Add("  SizeGB        = $([math]::Round($physical.Size / 1GB, 1))")

    # F. BusType（Storage 模块，最权威的补充判据）
    # Get-Disk 的 BusType 对 USB 盘返回 USB；对 NVMe 返回 NVMe（比 WMI 的 SCSI 更准）。
    $busType = ''
    try {
        $diskNumber = -1
        if ($diskDeviceId -match 'PHYSICALDRIVE(\d+)') {
            $diskNumber = [int]$Matches[1]
        }
        if ($diskNumber -ge 0) {
            $storageDisk = Get-Disk -Number $diskNumber -ErrorAction Stop
            $busType = "$($storageDisk.BusType)"
            $details.Add("  BusType (Get-Disk) = $busType")
        }
    } catch {
        # Storage 模块不可用（Server Core / 精简系统）时忽略，不因此判失败
        $details.Add("  BusType (Get-Disk) = <不可用: $($_.Exception.GetType().Name)>")
    }

    # 调用纯判定函数（与 Test-UsbBootGuard.ps1 用的是同一个函数）
    $isUsb = Test-UsbDiskProperties `
        -InterfaceType $interfaceType `
        -MediaType $mediaType `
        -PnpDeviceId $pnpId `
        -BusType $busType

    # ── 汇总判定 ──
    if ($isUsb) {
        # 拼出面向用户的证据说明
        if ($interfaceType -match 'USB') {
            Add-UsbEvidence "系统盘 InterfaceType=$interfaceType（含 USB）"
        }
        if ($mediaType -match 'Removable|External|USB') {
            Add-UsbEvidence "系统盘 MediaType=$mediaType（可移动）"
        }
        if ($pnpId -match '^\s*USBSTOR\\' -or $pnpId -match '^\s*USB\\') {
            Add-UsbEvidence "系统盘 PNPDeviceID 以 USB 开头（$($pnpId.Split('\')[0])\...）"
        }
        if ($busType -match '^USB$') {
            Add-UsbEvidence "系统盘 BusType=USB（Get-Disk 权威判据）"
        }
        $reason = "检测到系统运行在 USB 设备上：" + ($script:UsbEvidence -join '；')
        return [pscustomobject]@{
            IsUsbBoot  = $true
            Determined = $true
            Reason     = $reason
            Details    = $details
        }
    }

    return [pscustomobject]@{
        IsUsbBoot  = $false
        Determined = $true
        Reason     = "系统盘 $model（$interfaceType / $mediaType）不是 USB 设备"
        Details    = $details
    }
}

# ─────────────────────────── CLI 入口 ───────────────────────────
# 只有直接运行本文件时才走 CLI；被 dot-source 时只导出函数。
if ($MyInvocation.InvocationName -ne '.') {
    Write-Host '========================================'
    Write-Host ' Submixr 安装前置检查：USB 启动检测'
    Write-Host '========================================'
    Write-Host ''

    $status = Get-UsbBootStatus

    Write-Host '诊断明细：'
    foreach ($line in $status.Details) { Write-Host "  $line" }
    Write-Host ''

    if (-not $status.Determined) {
        Write-Host '结论：检测失败，无法确定系统是否运行在 USB 设备上。' -ForegroundColor Yellow
        Write-Host "原因：$($status.Reason)" -ForegroundColor Yellow
        Write-Host ''
        Write-Host '出于安全考虑（usbip-win2 Issue #201 会导致 USB 启动机器变砖），' -ForegroundColor Yellow
        Write-Host '检测失败时保守处理：建议拒绝安装虚拟音频驱动。' -ForegroundColor Yellow
        exit 2
    }

    if ($status.IsUsbBoot) {
        Write-Host '结论：检测到 USB 启动（拒绝安装）' -ForegroundColor Red
        Write-Host "原因：$($status.Reason)" -ForegroundColor Red
        exit 1
    }

    Write-Host '结论：非 USB 启动，可以安装' -ForegroundColor Green
    Write-Host "说明：$($status.Reason)" -ForegroundColor Green
    exit 0
}
