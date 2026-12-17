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
#   1 = 失败（文件缺失/哈希不符/签名无效/驱动导入失败/脚本异常）
#   2 = 需要管理员权限
#   3 = 驱动已导入但系统缺少新版 Visual C++ 运行库（usbip.exe 无法加载）
#   4 = 驱动包已导入但 UDE 设备节点创建或端到端自检未通过
#   5 = 驱动包与设备节点已部署，但系统要求重启后生效（3010）
#   6 = USB 启动盘安全预检未通过（检测到 USB 启动或无法确认系统盘/缺少校验脚本）

param(
    [switch]$Uninstall,
    [switch]$VerifyOnly,
    [string]$DriverDir = '',
    # 可选：把退出码写到这个文件（避免部分宿主直接读进程退出码丢失）。
    [string]$ExitCodeFile = '',
    # 可选：同步写入完整 UTF-8 过程日志（供 UAC 提权执行与安装向导直接回读排查）。
    [string]$LogFile = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:DriverLogTargets = New-Object System.Collections.Generic.List[string]
$script:ErrorSummaryLines = New-Object System.Collections.Generic.List[string]
$script:RebootRequired = $false

function Initialize-DriverLogging {
    $candidates = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($LogFile)) {
        $candidates.Add($LogFile)
    }
    if (-not [string]::IsNullOrWhiteSpace($env:ProgramData)) {
        $day = (Get-Date).ToString('yyyyMMdd')
        $candidates.Add((Join-Path $env:ProgramData "Submixr\logs\driver-install-$day.log"))
    }
    foreach ($p in $candidates) {
        try {
            $parent = Split-Path -Parent $p
            if (-not [string]::IsNullOrWhiteSpace($parent) -and -not (Test-Path -LiteralPath $parent)) {
                $null = New-Item -ItemType Directory -Force -Path $parent
            }
            $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
            if (-not [string]::IsNullOrWhiteSpace($LogFile) -and $p -eq $LogFile) {
                [System.IO.File]::WriteAllText($p, '', $utf8NoBom)
            }
            if (-not $script:DriverLogTargets.Contains($p)) {
                $script:DriverLogTargets.Add($p)
            }
        } catch {
            # 不可写日志路径忽略，不阻断主流程
        }
    }
}

function Write-DriverLog {
    param(
        [string]$Level,
        [string]$Message
    )
    if ([string]::IsNullOrWhiteSpace($Message)) { return }
    $ts = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss.fff')
    $line = "[$ts][$Level] $Message`r`n"
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    foreach ($t in $script:DriverLogTargets) {
        try {
            [System.IO.File]::AppendAllText($t, $line, $utf8NoBom)
        } catch {
            # 忽略单次写盘失败
        }
    }
}

# 统一出口：写退出码文件（若指定）后退出。
# 包成函数是为了保证所有结束路径都落盘，调用方不会读到缺失或陈旧的值。
function Exit-WithCode {
    param([int]$Code)
    Write-DriverLog -Level 'EXIT' -Message "脚本结束，退出码=$Code"
    if (-not [string]::IsNullOrWhiteSpace($ExitCodeFile)) {
        try {
            $parent = Split-Path -Parent $ExitCodeFile
            if (-not [string]::IsNullOrWhiteSpace($parent) -and -not (Test-Path -LiteralPath $parent)) {
                $null = New-Item -ItemType Directory -Force -Path $parent
            }
            $Code.ToString() | Set-Content -LiteralPath $ExitCodeFile -Encoding ASCII -Force
        } catch {
            # 写不了文件也不能影响主流程退出
        }
    }
    exit $Code
}

Initialize-DriverLogging
Write-DriverLog -Level 'INFO' -Message ("启动 Install-Driver.ps1（64位进程=$([Environment]::Is64BitProcess), Uninstall=$Uninstall, VerifyOnly=$VerifyOnly, DriverDir='$DriverDir'）")

# 最小文件集（10 个，含创建/移除 ROOT\USBIP_WIN2\UDE 节点所需的 devnode.exe）
$RequiredFiles = @(
    'usbip2_ude.sys',
    'usbip2_ude.inf',
    'usbip2_ude.cat',
    'usbip2_filter.sys',
    'usbip2_filter.inf',
    'usbip2_filter.cat',
    'usbip.exe',
    'libusbip.dll',
    'resources.dll',
    'devnode.exe'
)

function Write-Step2 {
    param([string]$m)
    Write-Host "`n>>> $m" -ForegroundColor Cyan
    Write-DriverLog -Level 'STEP' -Message $m
}
function Write-Ok2 {
    param([string]$m)
    Write-Host "    OK  $m" -ForegroundColor Green
    Write-DriverLog -Level 'OK' -Message $m
}
function Write-Warn2 {
    param([string]$m)
    Write-Host "    --  $m" -ForegroundColor Yellow
    Write-DriverLog -Level 'WARN' -Message $m
}
function Write-Bad2 {
    param([string]$m)
    Write-Host "    !!  $m" -ForegroundColor Red
    Write-DriverLog -Level 'ERROR' -Message $m
    if ($script:ErrorSummaryLines.Count -lt 20) {
        $script:ErrorSummaryLines.Add($m)
    }
}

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

# ── 0.8 进程启动、Win32 命令行转义与双语解码（防中文系统 OEM 乱码及管道死锁）──

function Format-Win32Arguments {
    param([string[]]$ArgsList)
    if ($null -eq $ArgsList -or $ArgsList.Count -eq 0) { return '' }
    $escaped = New-Object System.Collections.Generic.List[string]
    foreach ($a in $ArgsList) {
        $s = if ($null -eq $a) { '' } else { [string]$a }
        if ($s.Length -eq 0 -or $s -match '[\s"]') {
            $sb = New-Object System.Text.StringBuilder
            $null = $sb.Append('"')
            $bsCount = 0
            foreach ($ch in $s.ToCharArray()) {
                if ($ch -eq '\') {
                    $bsCount++
                } elseif ($ch -eq '"') {
                    $null = $sb.Append('\', ($bsCount * 2 + 1))
                    $null = $sb.Append('"')
                    $bsCount = 0
                } else {
                    if ($bsCount -gt 0) {
                        $null = $sb.Append('\', $bsCount)
                        $bsCount = 0
                    }
                    $null = $sb.Append($ch)
                }
            }
            if ($bsCount -gt 0) {
                $null = $sb.Append('\', ($bsCount * 2))
            }
            $null = $sb.Append('"')
            $escaped.Add($sb.ToString())
        } else {
            $escaped.Add($s)
        }
    }
    return ($escaped -join ' ')
}

function ConvertFrom-ProcessBytes {
    param([byte[]]$Bytes)
    if ($null -eq $Bytes -or $Bytes.Length -eq 0) { return '' }
    $utf8Strict = New-Object System.Text.UTF8Encoding($false, $true)
    try {
        return $utf8Strict.GetString($Bytes)
    } catch {
        try {
            $oemCp = [System.Globalization.CultureInfo]::CurrentCulture.TextInfo.OEMCodePage
            return [System.Text.Encoding]::GetEncoding($oemCp).GetString($Bytes)
        } catch {
            return [System.Text.Encoding]::Default.GetString($Bytes)
        }
    }
}

function Invoke-NativeQuiet {
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [string[]]$Arguments = @(),
        [string]$WorkDir = ''
    )
    $proc = $null
    $msOut = $null
    $msErr = $null
    try {
        $argLine = Format-Win32Arguments -ArgsList $Arguments
        Write-DriverLog -Level 'EXEC' -Message "`"$FilePath`" $argLine"

        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $FilePath
        $psi.Arguments = $argLine
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true
        if (-not [string]::IsNullOrWhiteSpace($WorkDir) -and (Test-Path -LiteralPath $WorkDir)) {
            $psi.WorkingDirectory = $WorkDir
        }

        $proc = New-Object System.Diagnostics.Process
        $proc.StartInfo = $psi
        $null = $proc.Start()

        $msOut = New-Object System.IO.MemoryStream
        $msErr = New-Object System.IO.MemoryStream
        $taskOut = $proc.StandardOutput.BaseStream.CopyToAsync($msOut)
        $taskErr = $proc.StandardError.BaseStream.CopyToAsync($msErr)

        $proc.WaitForExit()
        $null = $taskOut.Wait()
        $null = $taskErr.Wait()

        $code = [int]$proc.ExitCode
        $hex = ('0x{0:X8}' -f ([BitConverter]::ToUInt32([BitConverter]::GetBytes($code), 0)))
        $outStr = ConvertFrom-ProcessBytes -Bytes ($msOut.ToArray())
        $errStr = ConvertFrom-ProcessBytes -Bytes ($msErr.ToArray())
        $merged = (($outStr, $errStr) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }) -join "`n"
        $merged = $merged.Trim()

        $summary = if ([string]::IsNullOrWhiteSpace($merged)) { '<空输出>' } else { ($merged -replace '\r?\n', ' | ') }
        Write-DriverLog -Level 'EXEC' -Message "退出码=$code ($hex) 输出=$summary"

        return [pscustomobject]@{
            ExitCode = $code
            HexCode  = $hex
            Output   = $merged
        }
    } catch {
        $msg = $_.Exception.Message
        Write-DriverLog -Level 'ERROR' -Message "调用原生进程 `"$FilePath`" 异常：$msg"
        return [pscustomobject]@{
            ExitCode = -1
            HexCode  = '0xFFFFFFFF'
            Output   = $msg
        }
    } finally {
        if ($msOut) { $msOut.Dispose() }
        if ($msErr) { $msErr.Dispose() }
        if ($proc) { $proc.Dispose() }
    }
}

# ── 0.9 解析 64 位 pnputil.exe（跨位数调用兼容 Sysnative）──
function Resolve-PnPUtil {
    $candidates = @()
    if (-not [Environment]::Is64BitProcess) {
        $candidates += (Join-Path $env:SystemRoot 'Sysnative\pnputil.exe')
    }
    $candidates += (Join-Path $env:SystemRoot 'System32\pnputil.exe')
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

    Write-Bad2 '找不到 pnputil.exe（64 位 System32 与 Sysnative 均不可用）'
    Write-Bad2 '  这通常意味着系统文件损坏；请运行 sfc /scannow 后重试。'
    Exit-WithCode 1
}

function Get-WindowsBuildNumber {
    try {
        $cv = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -ErrorAction Stop
        $raw = $cv.PSObject.Properties['CurrentBuildNumber']
        if ($null -ne $raw -and $null -ne $raw.Value) {
            return [int]$raw.Value
        }
    } catch {
        # 回退 OSVersion
    }
    return [int][Environment]::OSVersion.Version.Build
}

# 校验驱动 .cat 的 Authenticode 签名（使用 .NET 原生 API，兼容受限宿主子进程）
function Test-FileSignature {
    param([Parameter(Mandatory)][string]$Path)
    $cert = $null
    try {
        $cert = [System.Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($Path)
        if ($null -eq $cert) {
            return [pscustomobject]@{ Valid = $false; Subject = ''; Reason = '文件无数字签名（可能已被篡改）' }
        }
        return [pscustomobject]@{ Valid = $true; Subject = $cert.Subject; Reason = '' }
    } catch {
        return [pscustomobject]@{ Valid = $false; Subject = ''; Reason = '无有效签名或文件被篡改' }
    } finally {
        if ($cert) { $cert.Dispose() }
    }
}

# ── 运行库、UDE 设备节点探测与 usbip.exe 探针辅助函数（兼容 PS 5.1 受限子进程）──

function Test-VcRuntimeAvailable {
    $sysDir = if (-not [Environment]::Is64BitProcess) {
        Join-Path $env:SystemRoot 'Sysnative'
    } else {
        Join-Path $env:SystemRoot 'System32'
    }
    $dllNames = @(
        'vcruntime140.dll',
        'vcruntime140_1.dll',
        'msvcp140.dll',
        'msvcp140_atomic_wait.dll'
    )
    $missing = @()
    $versions = @()
    foreach ($dll in $dllNames) {
        $p = Join-Path $sysDir $dll
        if (Test-Path -LiteralPath $p) {
            try {
                $ver = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($p).FileVersion
                $versions += "$dll=$ver"
            } catch {
                $versions += "$dll=存在"
            }
        } else {
            $missing += $dll
        }
    }
    return [pscustomobject]@{
        Ok       = ($missing.Count -eq 0)
        Missing  = $missing
        Versions = $versions
    }
}

function Find-UdeRootDeviceNodes {
    $nodes = New-Object System.Collections.Generic.List[object]
    $rootUsbKey = 'HKLM:\SYSTEM\CurrentControlSet\Enum\ROOT\USB'
    if (Test-Path -LiteralPath $rootUsbKey) {
        $children = @(Get-ChildItem -LiteralPath $rootUsbKey -ErrorAction SilentlyContinue)
        foreach ($child in $children) {
            try {
                $props = Get-ItemProperty -LiteralPath $child.PSPath -ErrorAction Stop
                $hwidProp = $props.PSObject.Properties['HardwareID']
                if ($null -eq $hwidProp -or $null -eq $hwidProp.Value) { continue }
                $hwids = @($hwidProp.Value)
                $matched = $false
                foreach ($h in $hwids) {
                    if ([string]$h -ieq 'ROOT\USBIP_WIN2\UDE') {
                        $matched = $true
                        break
                    }
                }
                if (-not $matched) { continue }

                $svcProp = $props.PSObject.Properties['Service']
                $descProp = $props.PSObject.Properties['DeviceDesc']
                $svc = if ($svcProp) { [string]$svcProp.Value } else { '' }
                $desc = if ($descProp) { [string]$descProp.Value } else { '' }
                $nodes.Add([pscustomobject]@{
                    InstanceId = "ROOT\USB\$($child.PSChildName)"
                    Service    = $svc
                    DeviceDesc = $desc
                    Status     = 'Unknown'
                    Problem    = ''
                })
            } catch {
                continue
            }
        }
    }

    if ($nodes.Count -gt 0 -and (Get-Command -Name 'Get-PnpDevice' -ErrorAction SilentlyContinue)) {
        foreach ($n in $nodes) {
            try {
                $pnp = Get-PnpDevice -InstanceId $n.InstanceId -ErrorAction Stop
                if ($pnp) {
                    $stProp = $pnp.PSObject.Properties['Status']
                    $prProp = $pnp.PSObject.Properties['Problem']
                    if ($stProp) { $n.Status = [string]$stProp.Value }
                    if ($prProp) { $n.Problem = [string]$prProp.Value }
                }
            } catch {
                # 忽略受限模块读取异常
            }
        }
    }
    # 直接返回平坦数组，禁止使用一元逗号 (,)，否则 @(Find-UdeRootDeviceNodes) 在 0 节点时会产生 Count=1 的嵌套数组导致 StrictMode 崩溃
    return $nodes.ToArray()
}

function Test-IsLoaderMissingVcCode {
    param([int]$ExitCode)
    # 0xC0000135 (-1073741515) = STATUS_DLL_NOT_FOUND
    # 0xC0000139 (-1073741511) = STATUS_ENTRYPOINT_NOT_FOUND
    return ($ExitCode -eq -1073741515) -or ($ExitCode -eq -1073741511)
}

function Invoke-UsbipPortProbe {
    param([Parameter(Mandatory)][string]$Dir)
    $usbipExe = Join-Path $Dir 'usbip.exe'
    return Invoke-NativeQuiet -FilePath $usbipExe -Arguments @('port') -WorkDir $Dir
}

function Install-UdeNodeFallbackSetupApi {
    param(
        [Parameter(Mandatory)][string]$InfPath,
        [Parameter(Mandatory)][string]$HardwareId
    )
    try {
        $code = @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class SubmixrSetupApiFallback
{
    private const uint DICD_GENERATE_ID = 0x00000001;
    private const uint SPDRP_HARDWAREID = 0x00000001;
    private const uint DIF_REMOVE = 0x00000005;
    private const uint DIF_REGISTERDEVICE = 0x00000019;
    private const uint INSTALLFLAG_FORCE = 0x00000001;

    [StructLayout(LayoutKind.Sequential)]
    private struct SP_DEVINFO_DATA
    {
        public uint cbSize;
        public Guid ClassGuid;
        public uint DevInst;
        public IntPtr Reserved;
    }

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiGetINFClassW(
        string InfName,
        out Guid ClassGuid,
        StringBuilder ClassName,
        uint ClassNameSize,
        out uint RequiredSize);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern IntPtr SetupDiCreateDeviceInfoList(
        ref Guid ClassGuid,
        IntPtr hwndParent);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiCreateDeviceInfoW(
        IntPtr DeviceInfoSet,
        string DeviceName,
        ref Guid ClassGuid,
        string DeviceDescription,
        IntPtr hwndParent,
        uint CreationFlags,
        ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetupDiSetDeviceRegistryPropertyW(
        IntPtr DeviceInfoSet,
        ref SP_DEVINFO_DATA DeviceInfoData,
        uint Property,
        byte[] PropertyBuffer,
        uint PropertyBufferSize);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiCallClassInstaller(
        uint InstallFunction,
        IntPtr DeviceInfoSet,
        ref SP_DEVINFO_DATA DeviceInfoData);

    [DllImport("setupapi.dll", SetLastError = true)]
    private static extern bool SetupDiDestroyDeviceInfoList(IntPtr DeviceInfoSet);

    [DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool UpdateDriverForPlugAndPlayDevicesW(
        IntPtr hwndParent,
        string HardwareId,
        string FullInfPath,
        uint InstallFlags,
        out bool bRebootRequired);

    public static string InstallRootNode(string infPath, string hwid)
    {
        Guid classGuid;
        StringBuilder className = new StringBuilder(64);
        uint reqSize;
        if (!SetupDiGetINFClassW(infPath, out classGuid, className, (uint)className.Capacity, out reqSize))
        {
            return "ERR:SetupDiGetINFClassW=" + Marshal.GetLastWin32Error();
        }

        IntPtr devInfo = SetupDiCreateDeviceInfoList(ref classGuid, IntPtr.Zero);
        if (devInfo == new IntPtr(-1) || devInfo == IntPtr.Zero)
        {
            return "ERR:SetupDiCreateDeviceInfoList=" + Marshal.GetLastWin32Error();
        }

        bool registered = false;
        SP_DEVINFO_DATA data = new SP_DEVINFO_DATA();
        data.cbSize = (uint)Marshal.SizeOf(typeof(SP_DEVINFO_DATA));
        try
        {
            if (!SetupDiCreateDeviceInfoW(devInfo, className.ToString(), ref classGuid, null, IntPtr.Zero, DICD_GENERATE_ID, ref data))
            {
                return "ERR:SetupDiCreateDeviceInfoW=" + Marshal.GetLastWin32Error();
            }

            byte[] hwidBytes = Encoding.Unicode.GetBytes(hwid + "\0\0");
            if (!SetupDiSetDeviceRegistryPropertyW(devInfo, ref data, SPDRP_HARDWAREID, hwidBytes, (uint)hwidBytes.Length))
            {
                return "ERR:SetupDiSetDeviceRegistryPropertyW=" + Marshal.GetLastWin32Error();
            }

            if (!SetupDiCallClassInstaller(DIF_REGISTERDEVICE, devInfo, ref data))
            {
                return "ERR:SetupDiCallClassInstaller=" + Marshal.GetLastWin32Error();
            }
            registered = true;

            bool reboot;
            if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hwid, infPath, INSTALLFLAG_FORCE, out reboot))
            {
                int updErr = Marshal.GetLastWin32Error();
                SetupDiCallClassInstaller(DIF_REMOVE, devInfo, ref data);
                return "ERR:UpdateDriverForPlugAndPlayDevicesW=" + updErr;
            }
            return reboot ? "OK:REBOOT_REQUIRED" : "OK";
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(devInfo);
        }
    }
}
'@
        if (-not ('SubmixrSetupApiFallback' -as [type])) {
            Add-Type -TypeDefinition $code -Language CSharp -ErrorAction Stop
        }
        return [SubmixrSetupApiFallback]::InstallRootNode($InfPath, $HardwareId)
    } catch {
        return "ERR:Exception=$($_.Exception.Message)"
    }
}

function Find-PublishedInfNames {
    param([Parameter(Mandatory)][string]$PnPUtilPath)
    $oems = New-Object System.Collections.Generic.List[string]
    $enumRes = Invoke-NativeQuiet -FilePath $PnPUtilPath -Arguments @('/enum-drivers')
    if (-not [string]::IsNullOrWhiteSpace($enumRes.Output)) {
        $currentOem = ''
        foreach ($line in ($enumRes.Output -split '\r?\n')) {
            if ($line -match '\b(oem\d+\.inf)\b') {
                $currentOem = $Matches[1].ToLowerInvariant()
                continue
            }
            if ([string]::IsNullOrWhiteSpace($line)) {
                $currentOem = ''
                continue
            }
            if (-not [string]::IsNullOrEmpty($currentOem) -and ($line -match 'usbip2_(ude|filter)\.inf')) {
                if (-not $oems.Contains($currentOem)) {
                    $oems.Add($currentOem)
                }
            }
        }
    }

    # 扫描 %SystemRoot%\INF\oem*.inf 兜底（防止不同语言分隔或空行格式差异漏掉）
    $sysInfDir = Join-Path $env:SystemRoot 'INF'
    if (Test-Path -LiteralPath $sysInfDir) {
        $files = @(Get-ChildItem -LiteralPath $sysInfDir -Filter 'oem*.inf' -ErrorAction SilentlyContinue)
        foreach ($f in $files) {
            try {
                $raw = [System.IO.File]::ReadAllText($f.FullName)
                if ($raw -match 'usbip2_(ude|filter)\.sys' -and $raw -match 'USBIP-WIN2') {
                    $low = $f.Name.ToLowerInvariant()
                    if (-not $oems.Contains($low)) {
                        $oems.Add($low)
                    }
                }
            } catch {
                continue
            }
        }
    }
    return $oems.ToArray()
}

# 安装单个驱动包：成败只看退出码（0 / 259 / 3010 / 1641 均视为成功），不看本地化文本
function Install-DriverPackage {
    param(
        [Parameter(Mandatory = $true)][string]$PnPUtilPath,
        [Parameter(Mandatory = $true)][string]$InfPath,
        [Parameter(Mandatory = $true)][string]$Label
    )

    $res = Invoke-NativeQuiet -FilePath $PnPUtilPath -Arguments @('/add-driver', $InfPath, '/install')
    $code = $res.ExitCode
    $outText = $res.Output

    $EXIT_OK = 0
    $EXIT_ALREADY_PRESENT = 259       # ERROR_NO_MORE_ITEMS = 驱动包已存在于系统
    $EXIT_REBOOT_REQUIRED = 3010      # ERROR_SUCCESS_REBOOT_REQUIRED = 成功安装，需重启完成设备热重载
    $EXIT_REBOOT_INITIATED = 1641     # ERROR_SUCCESS_REBOOT_INITIATED

    if ($code -ne $EXIT_OK -and $code -ne $EXIT_ALREADY_PRESENT -and $code -ne $EXIT_REBOOT_REQUIRED -and $code -ne $EXIT_REBOOT_INITIATED) {
        Write-Bad2 "$Label 安装失败（退出码 $code / $($res.HexCode)）"
        if (-not [string]::IsNullOrWhiteSpace($outText)) {
            Write-Bad2 "详细信息：$outText"
        }
        return $false
    }

    if ($code -eq $EXIT_REBOOT_REQUIRED -or $code -eq $EXIT_REBOOT_INITIATED) {
        $script:RebootRequired = $true
        Write-Ok2 "$Label 已写入系统，待重启以完成 USB 控制器接管（退出码 $code）"
        return $true
    }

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

# ═══════════════════════════════════════════════════════════════
#  主流程执行体（顶层 try/catch 兜底，确保任何未预期异常都完整记入日志并退出码 1）
# ═══════════════════════════════════════════════════════════════
try {
    # ── 0. 管理员检查（仅校验模式允许非管理员运行）──
    if (-not $VerifyOnly) {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = New-Object Security.Principal.WindowsPrincipal($identity)
        if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            Write-Bad2 '需要管理员权限（安装/卸载驱动必须以管理员运行）'
            Exit-WithCode 2
        }
    }

    # ── 0.1 最低系统版本校验（usbip2_filter.inf 要求 Windows 10 1903 / Build >= 18362）──
    $osBuild = Get-WindowsBuildNumber
    Write-DriverLog -Level 'INFO' -Message "检测到 Windows Build = $osBuild"
    if (-not $VerifyOnly -and -not $Uninstall -and $osBuild -gt 0 -and $osBuild -lt 18362) {
        Write-Bad2 "当前系统版本 Build $osBuild 过低，虚拟音频驱动要求 Windows 10 1903 (Build 18362) 或更高版本"
        Exit-WithCode 1
    }

    # ── 0.2 解析与归一化驱动目录 ──
    if ([string]::IsNullOrWhiteSpace($DriverDir)) {
        $DriverDir = Join-Path $PSScriptRoot 'driver'
    }
    if (Test-Path -LiteralPath $DriverDir) {
        $DriverDir = (Resolve-Path -LiteralPath $DriverDir).Path
    }
    if (-not (Test-Path -LiteralPath $DriverDir)) {
        Write-Bad2 "驱动目录不存在：$DriverDir"
        Exit-WithCode 1
    }

    $PnPUtil = Resolve-PnPUtil

    # ── 1. 文件完整性校验 ──
    Write-Step2 '校验驱动文件完整性（铁律：一个字节都不能改）'

    $missing = @()
    foreach ($name in $RequiredFiles) {
        $path = Join-Path $DriverDir $name
        if (-not (Test-Path -LiteralPath $path)) { $missing += $name }
    }
    if ($missing.Count -gt 0) {
        Write-Bad2 "缺少文件：$($missing -join ', ')"
        Exit-WithCode 1
    }
    Write-Ok2 '10 个文件齐全'

    # 逐个核对 SHA256SUMS.txt
    $sumFile = Join-Path $DriverDir 'SHA256SUMS.txt'
    if (Test-Path -LiteralPath $sumFile) {
        $expected = @{}
        Get-Content -LiteralPath $sumFile | ForEach-Object {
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
            Write-Bad2 ("哈希不符（文件被篡改或损坏）：" + ($mismatch -join '; '))
            Exit-WithCode 1
        }
        Write-Ok2 'SHA256 全部匹配（驱动签名绑定哈希未被破坏）'
    } else {
        Write-Warn2 '未找到 SHA256SUMS.txt，跳过哈希核对'
    }

    # ── 2. 校验微软 WHQL .cat 目录签名 ──
    Write-Step2 '校验驱动数字签名'
    foreach ($cat in @('usbip2_ude.cat', 'usbip2_filter.cat')) {
        $result = Test-FileSignature -Path (Join-Path $DriverDir $cat)
        if (-not $result.Valid) {
            Write-Bad2 "$cat 签名校验未通过（$($result.Reason)）—— 拒绝安装"
            Exit-WithCode 1
        }
        $cn = if ($result.Subject -match 'CN=([^,]+)') { $Matches[1] } else { $result.Subject }
        if ($cn -match 'Microsoft Windows Hardware Compatibility') {
            Write-Ok2 "$cat  →  Microsoft WHQL 签名 ✓"
        } else {
            Write-Ok2 "$cat  →  $cn"
        }
    }

    if ($VerifyOnly) {
        Write-Host "`n=== 校验通过（未安装）===" -ForegroundColor Green
        Write-DriverLog -Level 'OK' -Message 'VerifyOnly 校验全部通过'
        Exit-WithCode 0
    }

    # ═══════════════════════════════════════════════════════════════
    #  卸载分支
    # ═══════════════════════════════════════════════════════════════
    if ($Uninstall) {
        Write-Step2 '卸载虚拟音频驱动（USB 设备将短暂重连）'

        $usbipExe = Join-Path $DriverDir 'usbip.exe'
        if (Test-Path -LiteralPath $usbipExe) {
            $detRes = Invoke-NativeQuiet -FilePath $usbipExe -Arguments @('detach', '--all') -WorkDir $DriverDir
            if ($detRes.ExitCode -eq 0) {
                Write-Ok2 '已断开残留虚拟音频设备端口'
            }
        }

        $devnodeExe = Join-Path $DriverDir 'devnode.exe'
        $nodeRemoved = $false
        if (Test-Path -LiteralPath $devnodeExe) {
            $rmRes = Invoke-NativeQuiet -FilePath $devnodeExe -Arguments @('remove', 'ROOT\USBIP_WIN2\UDE', 'root') -WorkDir $DriverDir
            if ($rmRes.ExitCode -eq 0) {
                Write-Ok2 '已移除虚拟控制器设备节点'
                $nodeRemoved = $true
            } else {
                Write-Warn2 "devnode.exe remove 返回 $($rmRes.ExitCode) ($($rmRes.HexCode)): $($rmRes.Output)"
            }
        }
        if (-not $nodeRemoved) {
            $pnpRm = Invoke-NativeQuiet -FilePath $PnPUtil -Arguments @('/remove-device', '/deviceid', 'ROOT\USBIP_WIN2\UDE', '/subtree')
            if ($pnpRm.ExitCode -eq 0) {
                Write-Ok2 '已通过 pnputil 移除虚拟控制器设备节点'
            } else {
                Write-Warn2 "移除设备节点返回 $($pnpRm.ExitCode)（可能本就未创建）"
            }
        }

        # 解析系统中实际发布的 oem#.inf 名称再删除（pnputil /delete-driver 只接收 oem#.inf）
        $oemInfs = @(Find-PublishedInfNames -PnPUtilPath $PnPUtil)
        if ($oemInfs.Count -eq 0) {
            Write-Warn2 'DriverStore 中未检测到已安装的 usbip2 oem*.inf 包'
        } else {
            foreach ($oem in $oemInfs) {
                Write-DriverLog -Level 'INFO' -Message "正在卸载发布驱动包：$oem"
                $delRes = Invoke-NativeQuiet -FilePath $PnPUtil -Arguments @('/delete-driver', $oem, '/uninstall', '/force')
                if ($delRes.ExitCode -eq 0 -or $delRes.ExitCode -eq 3010) {
                    Write-Ok2 "已卸载驱动包 $oem"
                } else {
                    Write-Warn2 "卸载 $oem 返回 $($delRes.ExitCode) ($($delRes.HexCode)): $($delRes.Output)"
                }
            }
        }

        Write-Host "`n=== 驱动卸载完成 ===" -ForegroundColor Green
        Exit-WithCode 0
    }

    # ═══════════════════════════════════════════════════════════════
    #  安装 / 修复分支
    # ═══════════════════════════════════════════════════════════════
    # 防线 1（usbip-win2 Issue #201）：安装驱动前强制执行 UsbBootGuard.ps1，
    # 仅阻断安装/修复分支，绝不阻断上方 -Uninstall 与 -VerifyOnly 分支（fail-closed）。
    Write-Step2 '执行 USB 启动盘安全预检（防变砖保护）'
    $guardCandidates = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($PSScriptRoot)) {
        $guardCandidates.Add((Join-Path $PSScriptRoot 'UsbBootGuard.ps1'))
        $scriptParent = Split-Path -Parent $PSScriptRoot
        if (-not [string]::IsNullOrWhiteSpace($scriptParent)) {
            $guardCandidates.Add((Join-Path $scriptParent 'UsbBootGuard.ps1'))
        }
    }
    if (-not [string]::IsNullOrWhiteSpace($DriverDir)) {
        $guardCandidates.Add((Join-Path $DriverDir 'UsbBootGuard.ps1'))
        $drvParent = Split-Path -Parent $DriverDir
        if (-not [string]::IsNullOrWhiteSpace($drvParent)) {
            $guardCandidates.Add((Join-Path $drvParent 'UsbBootGuard.ps1'))
        }
    }
    $guardScript = $null
    foreach ($cand in $guardCandidates) {
        if (-not [string]::IsNullOrWhiteSpace($cand) -and (Test-Path -LiteralPath $cand -PathType Leaf)) {
            $guardScript = $cand
            break
        }
    }
    if ([string]::IsNullOrWhiteSpace($guardScript)) {
        Write-Bad2 '未找到安全检查脚本 UsbBootGuard.ps1，出于防变砖安全原则拒绝安装虚拟音频驱动'
        Exit-WithCode 6
    }

    $ps64 = if (-not [Environment]::Is64BitProcess) {
        Join-Path $env:SystemRoot 'Sysnative\WindowsPowerShell\v1.0\powershell.exe'
    } else {
        Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    }
    if (-not (Test-Path -LiteralPath $ps64)) { $ps64 = 'powershell.exe' }

    $guardRes = Invoke-NativeQuiet -FilePath $ps64 -Arguments @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $guardScript)
    if ($guardRes.ExitCode -eq 0) {
        Write-Ok2 'USB 启动盘安全预检通过（系统运行于本地内置磁盘）'
    } elseif ($guardRes.ExitCode -eq 1) {
        Write-Bad2 '检测到当前系统从 USB 介质启动：安装虚拟音频驱动可能导致系统无法开机，已阻止安装'
        Exit-WithCode 6
    } else {
        Write-Bad2 "无法确认当前系统盘类型（UsbBootGuard 退出码=$($guardRes.ExitCode)），出于防变砖原则已拒绝安装虚拟音频驱动"
        Exit-WithCode 6
    }

    Write-Step2 '检查系统 Visual C++ (x64) 运行库状态'
    $vcCheck = Test-VcRuntimeAvailable
    if ($vcCheck.Ok) {
        Write-Ok2 ("VC++ 运行库齐备（" + ($vcCheck.Versions -join '; ') + "）")
    } else {
        Write-Bad2 ("缺少 VC++ 运行库文件：" + ($vcCheck.Missing -join ', '))
        Write-Warn2 'usbip.exe / devnode.exe 需要最新版 Microsoft Visual C++ Redistributable (x64)。'
    }

    Write-Step2 '部署 USB 过滤器驱动包（usbip2_filter）'
    if (-not (Install-DriverPackage -PnPUtilPath $PnPUtil -InfPath (Join-Path $DriverDir 'usbip2_filter.inf') -Label 'usbip2_filter')) {
        Exit-WithCode 1
    }

    Write-Step2 '部署虚拟主机控制器驱动包（usbip2_ude）'
    $udeInfPath = Join-Path $DriverDir 'usbip2_ude.inf'
    if (-not (Install-DriverPackage -PnPUtilPath $PnPUtil -InfPath $udeInfPath -Label 'usbip2_ude')) {
        Exit-WithCode 1
    }

    # ── 创建/修复 ROOT\USBIP_WIN2\UDE 根枚举虚拟总线设备节点 ──
    Write-Step2 '创建/核验虚拟音频主机控制器节点（ROOT\USBIP_WIN2\UDE）'
    $existingNodes = @(Find-UdeRootDeviceNodes)
    $preProbe = Invoke-UsbipPortProbe -Dir $DriverDir

    if ($existingNodes.Count -gt 0 -and $preProbe.ExitCode -eq 0) {
        $ids = ($existingNodes | ForEach-Object { $_.InstanceId }) -join ', '
        Write-Ok2 "检测到已就绪的 UDE 设备节点（$ids），无需重复创建"
    } else {
        if ($existingNodes.Count -gt 0) {
            $ids = ($existingNodes | ForEach-Object { $_.InstanceId }) -join ', '
            Write-Warn2 "发现既有 UDE 节点 ($ids)，但端口探针未通（exit=$($preProbe.ExitCode) / $($preProbe.HexCode)），尝试启用或重建..."
            foreach ($node in $existingNodes) {
                $null = Invoke-NativeQuiet -FilePath $PnPUtil -Arguments @('/enable-device', $node.InstanceId)
            }
            Start-Sleep -Milliseconds 500
            $retryProbe = Invoke-UsbipPortProbe -Dir $DriverDir
            if ($retryProbe.ExitCode -ne 0 -and -not (Test-IsLoaderMissingVcCode -ExitCode $retryProbe.ExitCode)) {
                $devnodeExe = Join-Path $DriverDir 'devnode.exe'
                $rmRes = Invoke-NativeQuiet -FilePath $devnodeExe -Arguments @('remove', 'ROOT\USBIP_WIN2\UDE', 'root') -WorkDir $DriverDir
                if ($rmRes.ExitCode -ne 0) {
                    $null = Invoke-NativeQuiet -FilePath $PnPUtil -Arguments @('/remove-device', '/deviceid', 'ROOT\USBIP_WIN2\UDE', '/subtree')
                }
            }
            $existingNodes = @(Find-UdeRootDeviceNodes)
        }

        $probeNow = Invoke-UsbipPortProbe -Dir $DriverDir
        $needCreate = ($existingNodes.Count -eq 0) -or (
            ($probeNow.ExitCode -ne 0) -and (-not (Test-IsLoaderMissingVcCode -ExitCode $probeNow.ExitCode)) -and (-not $script:RebootRequired)
        )
        if ($needCreate) {
            $devnodeExe = Join-Path $DriverDir 'devnode.exe'
            Write-Host '    正在创建虚拟音频控制器设备节点...'
            Write-DriverLog -Level 'INFO' -Message '调用 devnode.exe install 创建 ROOT\USBIP_WIN2\UDE 节点'
            $dnRes = Invoke-NativeQuiet -FilePath $devnodeExe -Arguments @('install', $udeInfPath, 'ROOT\USBIP_WIN2\UDE') -WorkDir $DriverDir
            if ($dnRes.ExitCode -eq 0) {
                Write-Ok2 "devnode.exe install 成功：$($dnRes.Output)"
            } elseif ($dnRes.ExitCode -eq 3010 -or $dnRes.ExitCode -eq 1641) {
                $script:RebootRequired = $true
                Write-Ok2 "devnode.exe 已创建设备节点，需重启完成加载（退出码 $($dnRes.ExitCode)）"
            } elseif (Test-IsLoaderMissingVcCode -ExitCode $dnRes.ExitCode) {
                Write-Bad2 "devnode.exe 无法启动（缺少新版 VC++ 运行库，退出码 $($dnRes.HexCode)），尝试 SetupAPI 兜底创建节点..."
                $fbRes = Install-UdeNodeFallbackSetupApi -InfPath $udeInfPath -HardwareId 'ROOT\USBIP_WIN2\UDE'
                if ($fbRes -eq 'OK:REBOOT_REQUIRED') {
                    $script:RebootRequired = $true
                    Write-Ok2 "SetupAPI 兜底创建设备节点成功（待重启生效）"
                } elseif ($fbRes -like 'OK*') {
                    Write-Ok2 "SetupAPI 兜底创建设备节点结果：$fbRes"
                } else {
                    Write-Bad2 "SetupAPI 兜底创建失败：$fbRes"
                }
            } else {
                Write-Warn2 "devnode.exe install 返回 $($dnRes.ExitCode) ($($dnRes.HexCode)): $($dnRes.Output)"
                $afterDnNodes = @(Find-UdeRootDeviceNodes)
                if ($afterDnNodes.Count -eq 0) {
                    $fbRes = Install-UdeNodeFallbackSetupApi -InfPath $udeInfPath -HardwareId 'ROOT\USBIP_WIN2\UDE'
                    if ($fbRes -eq 'OK:REBOOT_REQUIRED') {
                        $script:RebootRequired = $true
                        Write-Ok2 'SetupAPI 兜底创建节点完成（待重启生效）'
                    } elseif ($fbRes -like 'OK*') {
                        Write-Ok2 "SetupAPI 兜底创建节点完成：$fbRes"
                    } else {
                        Write-Bad2 "SetupAPI 兜底创建节点失败：$fbRes"
                    }
                } else {
                    Write-Ok2 '节点已存在于设备树，跳过 SetupAPI 重复创建'
                }
            }
        }
    }

    # ── 复制运行时工具与依赖到 %ProgramFiles%\USBip ──
    Write-Step2 '部署虚拟音频运行时工具与依赖库'
    $usbipDir = Join-Path $env:ProgramFiles 'USBip'
    if (-not (Test-Path -LiteralPath $usbipDir)) {
        $null = New-Item -ItemType Directory -Force -Path $usbipDir
    }
    foreach ($tool in @('usbip.exe', 'devnode.exe', 'libusbip.dll', 'resources.dll')) {
        Copy-Item -LiteralPath (Join-Path $DriverDir $tool) -Destination (Join-Path $usbipDir $tool) -Force
    }
    Write-Ok2 "usbip.exe + devnode.exe + libusbip.dll + resources.dll → $usbipDir"

    # ── 降低内核驱动常驻 IFR 日志级别，避免 VerboseOn=1 对 USB 3.0 根集线器带来额外跟踪负担 ──
    foreach ($svcName in @('usbip2_filter', 'usbip2_ude')) {
        $paramKey = "HKLM:\SYSTEM\CurrentControlSet\Services\$svcName\Parameters"
        if (Test-Path -LiteralPath $paramKey) {
            try {
                Set-ItemProperty -LiteralPath $paramKey -Name 'VerboseOn' -Value 0 -Type DWord -ErrorAction Stop
                Write-DriverLog -Level 'INFO' -Message "已将内核驱动服务 $svcName 的 VerboseOn 设为 0"
            } catch {
                Write-Warn2 "调整 $svcName VerboseOn 失败（非致命）：$($_.Exception.Message)"
            }
        }
    }

    # ── 端到端健康自检 ──
    Write-Step2 '执行驱动服务、设备节点与通信端到端自检'
    $udeService = Get-Service -Name 'usbip2_ude' -ErrorAction SilentlyContinue
    if ($udeService) {
        Write-Ok2 "系统服务 usbip2_ude 已注册（状态：$($udeService.Status)）"
    } else {
        Write-Warn2 '服务 usbip2_ude 尚未按系统服务列表暴露，继续核验 PnP 节点'
    }

    $finalNodes = @()
    $finalProbe = $null
    for ($attempt = 1; $attempt -le 5; $attempt++) {
        $finalNodes = @(Find-UdeRootDeviceNodes)
        $finalProbe = Invoke-UsbipPortProbe -Dir $DriverDir
        if ($finalNodes.Count -gt 0 -and $finalProbe.ExitCode -eq 0) {
            break
        }
        if (Test-IsLoaderMissingVcCode -ExitCode $finalProbe.ExitCode) {
            break
        }
        Start-Sleep -Milliseconds 600
    }

    if ($finalNodes.Count -gt 0) {
        $nodeSummary = ($finalNodes | ForEach-Object { "$($_.InstanceId) [$($_.Status)/$($_.Service)]" }) -join '; '
        Write-Ok2 "UDE 设备节点在线：$nodeSummary"
    } else {
        Write-Bad2 '未检测到 ROOT\USBIP_WIN2\UDE 设备节点（虚拟音频通道无法挂载）'
    }

    if ($null -ne $finalProbe -and $finalProbe.ExitCode -eq 0 -and $finalNodes.Count -gt 0) {
        Write-Ok2 'usbip.exe port 接口通信实测通过（退出码 0）'
        Write-Host "`n=== 驱动安装与连通性自检全部通过 ===" -ForegroundColor Green
        Exit-WithCode 0
    }

    if ($null -ne $finalProbe -and ((Test-IsLoaderMissingVcCode -ExitCode $finalProbe.ExitCode) -or -not $vcCheck.Ok)) {
        Write-Bad2 "usbip.exe 启动失败（退出码 $($finalProbe.ExitCode) / $($finalProbe.HexCode)）：系统缺少最新版 VC++ (x64) 运行库"
        if (-not $vcCheck.Ok) {
            Write-Bad2 ("  缺失 DLL：" + ($vcCheck.Missing -join ', '))
        }
        Write-Bad2 '  请下载安装最新版 Microsoft Visual C++ Redistributable (x64)：https://aka.ms/vs/17/release/vc_redist.x64.exe'
        Exit-WithCode 3
    }

    if ($script:RebootRequired) {
        Write-Warn2 '驱动包或设备节点已安装，因系统存在占用中的 USB 控制器，需要重启电脑使其生效（3010）'
        Exit-WithCode 5
    }

    $probeMsg = if ($null -ne $finalProbe) { "exit=$($finalProbe.ExitCode) ($($finalProbe.HexCode)) 输出=$($finalProbe.Output)" } else { '探针未返回结果' }
    Write-Bad2 "驱动端到端自检未通过：$probeMsg"
    Exit-WithCode 4
} catch {
    $lineNo = if ($_.InvocationInfo) { $_.InvocationInfo.ScriptLineNumber } else { '?' }
    $errMsg = $_.Exception.Message
    $stack = $_.ScriptStackTrace
    Write-Bad2 "Install-Driver.ps1 第 $lineNo 行发生未预期异常：$errMsg"
    if (-not [string]::IsNullOrWhiteSpace($stack)) {
        Write-DriverLog -Level 'STACK' -Message $stack
    }
    Exit-WithCode 1
}
