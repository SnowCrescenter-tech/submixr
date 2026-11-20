# USB 启动检测 —— 单元测试（验证拒绝分支）
#
# 为什么需要这个文件：
#   本机是 NVMe SSD，**无法真实地把系统盘换成 USB 启动**来验证「拒绝安装」分支。
#   但「检测逻辑写错了」和「检测逻辑没问题」在真机上表现完全一样（都是不拒绝），
#   所以必须用**注入式假数据**证明拒绝分支真的会被触发。
#
# 做法：把 Get-UsbBootStatus 的判定核心抽成正则匹配的函数，
# 用合成的物理盘属性表逐条验证：
#   - 真 USB 启动（各种表现）→ 必须 IsUsbBoot = true
#   - 真非 USB（NVMe / SATA / 本机实测值）→ 必须 IsUsbBoot = false
#
# 用法： powershell -NoProfile -ExecutionPolicy Bypass -File .\Test-UsbBootGuard.ps1

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# 从 Guard 里取同一套判定逻辑（dot-source 只导出函数，不跑 CLI）
. (Join-Path $PSScriptRoot 'UsbBootGuard.ps1')

$script:Pass = 0
$script:Fail = 0

function Assert-Case {
    param(
        [string]$Name,
        [hashtable]$Disk,          # 合成物理盘属性
        [bool]$ExpectUsb,
        [string]$Note = ''
    )
    $actual = Test-UsbDiskProperties `
        -InterfaceType $Disk.InterfaceType `
        -MediaType $Disk.MediaType `
        -PnpDeviceId $Disk.PnpDeviceId `
        -BusType $Disk.BusType

    $ok = ($actual -eq $ExpectUsb)
    if ($ok) {
        $script:Pass++
        Write-Host ("  [PASS] {0}" -f $Name) -ForegroundColor Green
    } else {
        $script:Fail++
        Write-Host ("  [FAIL] {0}  期望 IsUsb={1} 实际={2}" -f $Name, $ExpectUsb, $actual) -ForegroundColor Red
    }
    if ($Note) { Write-Host ("         {0}" -f $Note) -ForegroundColor DarkGray }
}

Write-Host ''
Write-Host '=== USB 启动检测：拒绝分支验证 ===' -ForegroundColor Cyan
Write-Host ''

# ── 正向：必须判定为 USB 启动 ──
Write-Host '正向用例（应拒绝安装）：' -ForegroundColor Yellow

Assert-Case -Name '典型 U 盘启动（InterfaceType=USB）' -ExpectUsb $true -Disk @{
    InterfaceType = 'USB'; MediaType = 'Removable Media'
    PnpDeviceId   = 'USBSTOR\DISK&VEN_SANDISK&PROD_CRUZER\0123456789'; BusType = 'USB'
}

Assert-Case -Name 'USB 外置 SSD（伪装成固定盘）' -ExpectUsb $true -Disk @{
    InterfaceType = 'USB'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'USBSTOR\DISK&VEN_SAMSUNG&PROD_T5\XYZ'; BusType = 'USB'
} -Note 'MediaType 报 Fixed 也必须拦住（USB 外置 SSD 常见）'

Assert-Case -Name '仅 PNPDeviceID 带 USBSTOR 前缀' -ExpectUsb $true -Disk @{
    InterfaceType = ''; MediaType = ''
    PnpDeviceId   = 'USBSTOR\DISK&VEN_X\Y'; BusType = ''
} -Note 'PNP 实例路径是最硬证据，其他字段缺失也要拦住'

Assert-Case -Name '仅 BusType=USB（Get-Disk 权威判据）' -ExpectUsb $true -Disk @{
    InterfaceType = 'SCSI'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'SCSI\DISK&VEN_UNKNOWN'; BusType = 'USB'
} -Note '有些 USB 盘 WMI 报 SCSI，但 Get-Disk 报 USB'

Assert-Case -Name 'MediaType=Removable' -ExpectUsb $true -Disk @{
    InterfaceType = ''; MediaType = 'Removable Media'
    PnpDeviceId   = ''; BusType = ''
}

# ── 反向：必须不误报（本机真实数据） ──
Write-Host ''
Write-Host '反向用例（不应拒绝安装）：' -ForegroundColor Yellow

Assert-Case -Name '本机实测：WD_BLACK SN7100 NVMe' -ExpectUsb $false -Disk @{
    InterfaceType = 'SCSI'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'SCSI\DISK&VEN_NVME&PROD_WD_BLACK_SN7100\5&C1873D6&0&000000'
    BusType       = 'NVMe'
} -Note 'NVMe 在 WMI 里报 SCSI，绝不能误判成 USB'

Assert-Case -Name '本机实测：Acer SSD N3500CN' -ExpectUsb $false -Disk @{
    InterfaceType = 'SCSI'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'SCSI\DISK&VEN_NVME&PROD_ACER_SSD_N3500CN\5&1234567&0&000000'
    BusType       = 'NVMe'
}

Assert-Case -Name 'SATA SSD' -ExpectUsb $false -Disk @{
    InterfaceType = 'IDE'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'SCSI\DISK&VEN_SAMSUNG&PROD_870EVO\4&ABCDEF'; BusType = 'SATA'
}

Assert-Case -Name 'SAS 企业盘' -ExpectUsb $false -Disk @{
    InterfaceType = 'SCSI'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'SCSI\DISK&VEN_SEAGATE&PROD_ST1200\5&FFFF'; BusType = 'SAS'
}

Assert-Case -Name '虚拟机的虚拟盘' -ExpectUsb $false -Disk @{
    InterfaceType = 'SCSI'; MediaType = 'Fixed hard disk media'
    PnpDeviceId   = 'SCSI\DISK&VEN_MSFT&PROD_VIRTUAL_DISK\1&0'; BusType = 'File Backed Virtual'
}

# ── 汇总 ──
Write-Host ''
Write-Host ('=== 结果: {0} 通过 / {1} 失败 ===' -f $script:Pass, $script:Fail) `
    -ForegroundColor $(if ($script:Fail -eq 0) { 'Green' } else { 'Red' })

if ($script:Fail -gt 0) { exit 1 }
exit 0
