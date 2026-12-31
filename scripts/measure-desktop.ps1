#Requires -Version 7.0
<#
.SYNOPSIS
    只读测量已运行的桌面端及其子进程，不启动程序或调整音频设备。
.PARAMETER Details
    增加进程明细。周期增量仅供交叉检查短采样中的计时粒度，无法读取时留空。
.EXAMPLE
    pwsh -File scripts\measure-desktop.ps1 -Seconds 60
.EXAMPLE
    $结果 = & .\scripts\measure-desktop.ps1 -Seconds 10 -Details
    $结果.进程明细 | Format-Table -AutoSize
#>
[CmdletBinding()]
param(
    [int]$ProcessId,
    [ValidateRange(1, 3600)]
    [int]$Seconds = 60,
    [switch]$Details
)

$ErrorActionPreference = 'Stop'
if (-not $ProcessId) {
    $app = @(Get-Process -Name submixr-desktop -ErrorAction SilentlyContinue)
    if ($app.Count -ne 1) { throw '请先运行一个桌面实例，或用 -ProcessId 指定主进程。' }
    $ProcessId = $app[0].Id
}

function Get-SubmixrProcessTreeSample {
    param([int]$RootId)
    # 同一次采集的计数器使用相同时间单位，避免把其他应用的 WebView2 进程计入。
    $rows = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess,
        CreatingProcessID, ElapsedTime, PercentProcessorTime, Timestamp_Sys100NS, WorkingSetPrivate
    $tree = @{}
    $root = $rows | Where-Object { $_.IDProcess -eq $RootId }
    if (-not $root) { throw '采样时找不到桌面主进程。' }
    $tree[$RootId] = $root
    do {
        $count = $tree.Count
        foreach ($row in $rows) {
            $parent = $tree[[int]$row.CreatingProcessID]
            # 原始 ElapsedTime 为启动时刻，排除父进程编号被复用之前的旧进程。
            if ($parent -and $row.ElapsedTime -ge $parent.ElapsedTime) {
                $tree[[int]$row.IDProcess] = $row
            }
        }
    } while ($count -ne $tree.Count)
    return $tree
}

function Get-SubmixrProcessCycles {
    param([hashtable]$Tree)
    $samples = @{}
    foreach ($id in $Tree.Keys) {
        $process = $null
        try {
            $process = Get-Process -Id $id
            [uint64]$cycles = 0
            if ([Submixr.NativeCounters]::QueryProcessCycleTime($process.SafeHandle, [ref]$cycles)) {
                $samples[$id] = @{ Created = $process.StartTime; Cycles = $cycles }
            }
        } catch {
            # 子进程退出或拒绝访问时，保留原有性能计数器结果。
            Write-Verbose "无法读取进程 $id 的周期。"
        } finally {
            if ($process) { $process.Dispose() }
        }
    }
    return $samples
}

function Get-SubmixrProcessRoles {
    param([hashtable]$Tree, [int]$RootId)
    $roles = @{}
    $filter = ($Tree.Keys | ForEach-Object { "ProcessId = $_" }) -join ' OR '
    try {
        # 只查询目标树内的 WebView2，命令行可能含用户路径，只输出预定义角色。
        $children = Get-CimInstance Win32_Process -Property ProcessId, CommandLine `
            -Filter "Name = 'msedgewebview2.exe' AND ($filter)"
        foreach ($child in $children) {
            $roles[[int]$child.ProcessId] = switch -Regex ([string]$child.CommandLine) {
                '^\s*$'                            { 'WebView2 未知'; break }
                '\s--type=renderer\b'              { 'WebView2 渲染'; break }
                '\s--type=gpu-process\b'           { 'WebView2 GPU'; break }
                '\s--utility-sub-type=network\.'   { 'WebView2 网络'; break }
                '\s--utility-sub-type=storage\.'   { 'WebView2 存储'; break }
                '\s--type=utility\b'               { 'WebView2 工具'; break }
                '\s--type=crashpad-handler\b'      { 'WebView2 崩溃处理'; break }
                '\s--type='                        { 'WebView2 其他'; break }
                default                            { 'WebView2 浏览器' }
            }
        }
    } catch {
        Write-Warning '无法读取 WebView2 进程角色，子进程将标为未知。'
    }
    $roles[$RootId] = '主进程'
    return $roles
}

if ($Details -and -not ('Submixr.NativeCounters' -as [type])) {
    try {
        Add-Type -Namespace Submixr -Name NativeCounters -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("kernel32.dll")]
public static extern bool QueryProcessCycleTime(Microsoft.Win32.SafeHandles.SafeProcessHandle process, out ulong cycles);
'@
    } catch {
        Write-Warning '无法加载进程周期计数接口，周期增量将留空。'
    }
}
$readCycles = $Details -and ('Submixr.NativeCounters' -as [type])
$start = Get-SubmixrProcessTreeSample $ProcessId
if ($readCycles) { $startCycles = Get-SubmixrProcessCycles $start }
Start-Sleep -Seconds $Seconds
$end = Get-SubmixrProcessTreeSample $ProcessId
if ($readCycles) { $endCycles = Get-SubmixrProcessCycles $end }
if ($Details) {
    $roles = Get-SubmixrProcessRoles $end $ProcessId
    $rows = [System.Collections.Generic.List[object]]::new()
}
$cpu = 0.0
$bytes = 0L
foreach ($id in $end.Keys) {
    $previous = $start[$id]
    $current = $end[$id]
    if ($start.Count -ne $end.Count -or -not $previous -or $previous.ElapsedTime -ne $current.ElapsedTime) {
        throw '采样期间进程树发生变化，请等待窗口稳定后重测。'
    }
    $elapsed = $current.Timestamp_Sys100NS - $previous.Timestamp_Sys100NS
    if ($elapsed -le 0 -or $current.PercentProcessorTime -lt $previous.PercentProcessorTime) {
        throw '性能计数器未更新或已重置，请延长采样时间后重测。'
    }
    # 两者单位均为 100 纳秒。单核占比在并行工作时可超过 100%。
    $usage = 100.0 * ($current.PercentProcessorTime - $previous.PercentProcessorTime) / $elapsed
    if ($id -eq $ProcessId) { $mainCpu = $usage }
    $cpu += $usage
    $bytes += $current.WorkingSetPrivate
    if ($Details) {
        # 周期查询与性能快照分开采集，需要再核对一次创建时间，避免串用复用的进程编号。
        $delta = $null
        if ($readCycles -and $startCycles[$id] -and $endCycles[$id] -and
            $startCycles[$id].Created -eq $endCycles[$id].Created -and
            $endCycles[$id].Cycles -ge $startCycles[$id].Cycles) {
            $delta = $endCycles[$id].Cycles - $startCycles[$id].Cycles
        }
        $rows.Add([pscustomobject]@{
            进程编号 = $id
            角色 = $roles[$id] ?? '未知子进程'
            CPU时间增量毫秒 = ($current.PercentProcessorTime - $previous.PercentProcessorTime) / 1e4
            单核百分比 = $usage
            私有工作集MiB = $current.WorkingSetPrivate / 1MB
            周期增量 = $delta
        })
    }
}
$result = [pscustomobject]@{
    主进程编号 = $ProcessId
    进程数 = $end.Count
    采样秒数 = $elapsed / 1e7
    主进程单核百分比 = $mainCpu
    进程树单核百分比 = $cpu
    进程树整机百分比 = $cpu / [Environment]::ProcessorCount
    主进程私有工作集MiB = $end[$ProcessId].WorkingSetPrivate / 1MB
    进程树私有工作集MiB = $bytes / 1MB
}
if ($Details) {
    $result | Add-Member -NotePropertyName 进程明细 -NotePropertyValue @($rows | Sort-Object 进程编号)
}
$result
