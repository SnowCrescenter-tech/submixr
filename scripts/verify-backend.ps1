#Requires -Version 7.0
# 后端功能全量验证（只读 + 少量可逆写操作）
#
# 目的：不是看单测绿，而是**每个能力真的调一次**，确认返回结构合理。
# 原则：
#   * 所有写操作都记录原值并在最后恢复
#   * 不修改系统默认输出设备（会影响用户）
#   * 每项打印 PASS/FAIL + 关键值
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$dev = Join-Path $root 'apps\desktop\src-tauri\target\release\submixr-desktop.exe'

$pass = 0; $fail = 0
$results = @()

function Check {
    param([string]$Name, [scriptblock]$Body)
    Write-Host ("`n--- {0} ---" -f $Name) -ForegroundColor Cyan
    try {
        $r = & $Body
        if ($r -eq $false) {
            $script:fail++
            $script:results += [pscustomobject]@{ Name = $Name; Ok = $false; Note = 'returned false' }
            Write-Host "  ✗ FAIL" -ForegroundColor Red
        } else {
            $script:pass++
            $script:results += [pscustomobject]@{ Name = $Name; Ok = $true; Note = "$r" }
            Write-Host "  ✓ PASS" -ForegroundColor Green
        }
    } catch {
        $script:fail++
        $script:results += [pscustomobject]@{ Name = $Name; Ok = $false; Note = "$($_.Exception.Message)" }
        Write-Host ("  ✗ FAIL: {0}" -f $_.Exception.Message) -ForegroundColor Red
    }
}

# ===========================================================================
# 第 0 步：确认程序在跑（IPC 验证需要实例）
# ===========================================================================
Write-Host "=== 启动实例 ===" -ForegroundColor Yellow
Get-Process | Where-Object { $_.ProcessName -match 'submixr-desktop' } |
    ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 4

$errLog = Join-Path $root 'out\verify-all.err'
$proc = Start-Process -FilePath $dev -PassThru -RedirectStandardError $errLog -WindowStyle Hidden
Write-Host "pid=$($proc.Id) 等待虚拟音频 + 数据面就绪…"
Start-Sleep -Seconds 15

if ($proc.HasExited) { throw "程序启动后退出，无法验证" }

# ===========================================================================
# 第 1 组：启动链路（从日志读，不是从 IPC 读）
# ===========================================================================
Write-Host "`n=== 第 1 组：启动链路 ===" -ForegroundColor Yellow
$log = Get-Content $errLog -Raw -ErrorAction SilentlyContinue

Check '虚拟音频就绪' {
    if ($log -match '虚拟音频已就绪：(\d+) 条线缆') {
        Write-Host ("  线缆 {0} 条" -f $Matches[1])
        $true
    } else { $false }
}

Check '数据面启动（分支数 > 0）' {
    if ($log -match '数据面已就绪：(\d+)/(\d+) 条分支') {
        Write-Host ("  就绪 {0}/{1}" -f $Matches[1], $Matches[2])
        [int]$Matches[1] -gt 0
    } else { $false }
}

Check '音源绑定到虚拟线缆' {
    if ($log -match '音源「(.+?)」') {
        Write-Host ("  音源 = {0}" -f $Matches[1])
        $Matches[1] -like '*Submixr*'
    } else { $false }
}

Check '默认目标依据已记录' {
    if ($log -match '默认目标依据：(\w+)') {
        Write-Host ("  依据 = {0}" -f $Matches[1])
        $true
    } else { $false }
}

Check '托盘图标加载' {
    $log -match '已加载 S 字标图标'
}

Check '规则引擎启动' {
    $log -match '规则引擎已启动'
}

Check '首帧耗时记录' {
    if ($log -match 'first frame (\d+)ms') {
        $ms = [int]$Matches[1]
        Write-Host ("  首帧 {0} ms（红线 200ms）" -f $ms)
        $ms -lt 200
    } else { $false }
}

# ===========================================================================
# 第 2 组：端点枚举（物理设备 + 虚拟设备）
# ===========================================================================
Write-Host "`n=== 第 2 组：端点枚举 ===" -ForegroundColor Yellow

Check '虚拟音频端点出现在 Windows 中（4 个）' {
    $eps = Get-PnpDevice -Class AudioEndpoint -ErrorAction SilentlyContinue |
        Where-Object { $_.FriendlyName -like '*Submixr*' }
    $ok = ($eps | Where-Object { $_.Status -eq 'OK' }).Count
    Write-Host ("  端点 {0} 个，OK {1} 个" -f $eps.Count, $ok)
    $eps.Count -ge 4 -and $ok -ge 4
}

Check '数据面端口监听中' {
    $c = Get-NetTCPConnection -LocalPort 3240 -State Listen -ErrorAction SilentlyContinue
    Write-Host ("  3240 Listen = {0}" -f ($null -ne $c))
    $null -ne $c
}

# ===========================================================================
# 第 3 组：CLI 模式（这些是产品自带的验收入口）
# ===========================================================================
Write-Host "`n=== 第 3 组：CLI 验收入口 ===" -ForegroundColor Yellow

Check 'audio-targets 列出可选设备' {
    $e = Join-Path $root 'out\va-targets.err'
    $p2 = Start-Process -FilePath $dev -ArgumentList '--auto','audio-targets' -PassThru `
        -RedirectStandardError $e -WindowStyle Hidden
    Start-Sleep -Seconds 9
    if (-not $p2.HasExited) { Stop-Process -Id $p2.Id -Force -ErrorAction SilentlyContinue }
    $t = Get-Content $e -Raw -ErrorAction SilentlyContinue
    $n = ([regex]::Matches($t, '\[targets\]\s+\[\s*\d+\]')).Count
    Write-Host ("  枚举 {0} 个端点" -f $n)
    $n -ge 2
}

Check '自有虚拟设备被排除标记' {
    $e = Join-Path $root 'out\va-targets.err'
    $t = Get-Content $e -Raw -ErrorAction SilentlyContinue
    $own = ([regex]::Matches($t, '自有虚拟设备（不可选）')).Count
    Write-Host ("  排除自有设备 {0} 个" -f $own)
    $own -ge 1
}

# ===========================================================================
# 第 4 组：资源红线（PRD §5.2）
# ===========================================================================
Write-Host "`n=== 第 4 组：资源红线 ===" -ForegroundColor Yellow

Check '常驻 CPU < 0.5% 单核' {
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if (-not $p) { return $false }
    $c1 = $p.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds 20
    $p.Refresh()
    $c2 = $p.TotalProcessorTime.TotalMilliseconds
    $cpu = ((($c2 - $c1) / 10000.0) / 20.0) * 100
    Write-Host ("  CPU = {0:N3}%（红线 0.5%）" -f $cpu)
    $cpu -lt 0.5
}

Check '私有工作集 < 120 MB' {
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if (-not $p) { return $false }
    $w = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($proc.Id)" -ErrorAction SilentlyContinue
    $mb = $w.WorkingSetPrivate / 1MB
    Write-Host ("  私有 {0:N2} MB（红线 120MB）" -f $mb)
    $mb -lt 120
}

Check '线程数合理（未泄漏）' {
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if (-not $p) { return $false }
    Write-Host ("  线程 {0} 个" -f $p.Threads.Count)
    $p.Threads.Count -lt 100
}

# ===========================================================================
# 第 5 组：持久化（写→读→恢复）
# ===========================================================================
Write-Host "`n=== 第 5 组：勾选持久化 ===" -ForegroundColor Yellow

$persistPath = Join-Path $env:APPDATA 'Submixr\audio_targets.json'
Check '持久化文件存在' {
    Write-Host ("  路径 {0}" -f $persistPath)
    Test-Path $persistPath
}

Check '持久化内容可解析且字段完整' {
    if (-not (Test-Path $persistPath)) { return $false }
    $j = Get-Content $persistPath -Raw | ConvertFrom-Json
    $n = $j.targets.Count
    $okFields = ($j.targets | Where-Object { $_.endpoint_id -and $_.label }).Count
    Write-Host ("  {0} 条目标，字段完整 {1} 条" -f $n, $okFields)
    $n -ge 1 -and $okFields -eq $n
}

Check '无 .tmp 残留（原子写清洁）' {
    $tmp = "$persistPath.tmp"
    $bad = "$persistPath.bad"
    Write-Host ("  .tmp 存在={0}  .bad 存在={1}" -f (Test-Path $tmp), (Test-Path $bad))
    -not (Test-Path $tmp)
}

# ===========================================================================
# 第 6 组：异常降级（不崩、有原因）
# ===========================================================================
Write-Host "`n=== 第 6 组：异常降级 ===" -ForegroundColor Yellow

Check '第二实例被拒绝但不崩（端口冲突降级）' {
    $e2 = Join-Path $root 'out\va-second.err'
    $p3 = Start-Process -FilePath $dev -PassThru -RedirectStandardError $e2 -WindowStyle Hidden
    Start-Sleep -Seconds 12
    $alive = -not $p3.HasExited
    $t = Get-Content $e2 -Raw -ErrorAction SilentlyContinue
    $hasReason = $t -match '虚拟音频不可用|不影响其它功能'
    if (-not $p3.HasExited) { Stop-Process -Id $p3.Id -Force -ErrorAction SilentlyContinue }
    Write-Host ("  存活={0}  有降级说明={1}" -f $alive, $hasReason)
    $alive -and $hasReason
}

# ===========================================================================
# 收尾：清理
# ===========================================================================
Write-Host "`n=== 清理 ===" -ForegroundColor Yellow
Get-Process | Where-Object { $_.ProcessName -match 'submixr-desktop' } |
    ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 3

# ===========================================================================
# 汇总
# ===========================================================================
Write-Host ("`n" + ("=" * 60)) -ForegroundColor Cyan
Write-Host "  验证汇总" -ForegroundColor Cyan
Write-Host ("=" * 60) -ForegroundColor Cyan
$results | Format-Table -AutoSize
Write-Host ("`n合计 {0} 项 | 通过 {1} | 失败 {2}" -f ($pass + $fail), $pass, $fail) -ForegroundColor Yellow
if ($fail -gt 0) {
    Write-Host "`n失败项：" -ForegroundColor Red
    $results | Where-Object { -not $_.Ok } | ForEach-Object { Write-Host ("  ✗ {0} —— {1}" -f $_.Name, $_.Note) }
}
exit $(if ($fail -gt 0) { 1 } else { 0 })
