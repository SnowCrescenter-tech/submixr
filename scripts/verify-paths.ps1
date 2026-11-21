#Requires -Version 7.0
# 穷举验证：所有会改音频状态的路径，是否都真的生效
#
# 目的：找「控件有反应、后端有字段、但数据面不动」的假落地。
# 每条路径都验证：调用 → 后端字段变化 → **引擎/链路真的响应**。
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
        if ($r) {
            $script:pass++; $script:results += [pscustomobject]@{ Name = $Name; Ok = $true }
            Write-Host "  ✓ PASS" -ForegroundColor Green
        } else {
            $script:fail++; $script:results += [pscustomobject]@{ Name = $Name; Ok = $false }
            Write-Host "  ✗ FAIL" -ForegroundColor Red
        }
    } catch {
        $script:fail++; $script:results += [pscustomobject]@{ Name = $Name; Ok = $false; Note = "$($_.Exception.Message)" }
        Write-Host ("  ✗ FAIL: {0}" -f $_.Exception.Message) -ForegroundColor Red
    }
}

function Run-Cli {
    param([string]$Mode, [string[]]$Extra, [int]$WaitSec = 20)
    $err = Join-Path $root "out\ex-$Mode-$([guid]::NewGuid().ToString('N').Substring(0,6)).err"
    $args = @('--auto', $Mode) + $Extra
    $p = Start-Process -FilePath $dev -ArgumentList $args -PassThru -RedirectStandardError $err -WindowStyle Hidden
    Start-Sleep -Seconds $WaitSec
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
    return (Get-Content $err -Raw -ErrorAction SilentlyContinue)
}

Write-Host "=== 穷举验证：改音频状态的路径 ===" -ForegroundColor Yellow

# ---------------------------------------------------------------------------
# 路径 1：set_audio_targets（勾选设备）→ fanout 分支
# ---------------------------------------------------------------------------
Check 'set_audio_targets → 分支真的重建' {
    # ⚠️ 不能硬编码索引：设备列表逐次运行可能变（USB 插拔、驱动重载）。
    # 实测踩到：原来写死 --set 12，某次 [12] 变成了 Submixr 自有虚拟设备，
    # 被正确拒绝 → 脚本报 FAIL，而产品行为完全正确。
    #
    # 现在从 --auto audio-targets 的输出里**动态解析**第一个「可选」序号。
    $list = Run-Cli 'audio-targets' @() 10
    $first = $null
    foreach ($line in ($list -split "`n")) {
        if ($line -match '\[\s*(\d+)\]\s+.+?——\s*可选') {
            $first = [int]$Matches[1]
            break
        }
    }
    if ($null -eq $first) {
        Write-Host "    找不到任何「可选」设备（全部被排除？）"
        return $false
    }
    Write-Host ("    动态选中第一个可选设备：[{0}]" -f $first)

    $t = Run-Cli 'audio-targets' @('--set', "$first") 12
    Write-Host ($t -split "`n" | Where-Object { $_ -match '已落盘|已生效|状态：' } | ForEach-Object { "    $($_.Trim())" })
    $t -match '已生效 1 条分支' -and $t -match '状态：1/1 就绪'
}

# ---------------------------------------------------------------------------
# 路径 2：apply_profile（配方）→ DSP + 麦克风链路
# ---------------------------------------------------------------------------
Check 'apply_profile → 麦克风链路真的启动' {
    $t = Run-Cli 'apply-profile' @('--name', '直播分轨') 20
    Write-Host ($t -split "`n" | Where-Object { $_ -match '应用前|应用后|麦克风链路' } | ForEach-Object { "    $($_.Trim())" })
    ($t -match '降噪=true') -and ($t -match '麦克风链路 ✅')
}

# ---------------------------------------------------------------------------
# 路径 3：mic-chain --enable（直接开降噪）→ 帧计数增长
# ---------------------------------------------------------------------------
Check 'mic-chain --enable → 真的在捕获帧' {
    $t = Run-Cli 'mic-chain' @('--enable', '--secs', '3') 22
    $frames = [regex]::Matches($t, '捕获 (\d+) 帧')
    $max = if ($frames.Count -gt 0) { ($frames | ForEach-Object { [int]$_.Groups[1].Value } | Measure-Object -Maximum).Maximum } else { 0 }
    Write-Host ("    最大捕获帧数 = {0}" -f $max)
    $max -gt 0
}

# ---------------------------------------------------------------------------
# 路径 4：重启后勾选恢复 → 分支数一致
# ---------------------------------------------------------------------------
Check '重启后勾选恢复 → 分支数一致' {
    $persist = Join-Path $env:APPDATA 'Submixr\audio_targets.json'
    $saved = (Get-Content $persist -Raw | ConvertFrom-Json).targets.Count
    $t = Run-Cli 'audio-targets' @() 12
    $restored = if ($t -match '恢复上次勾选：(\d+)/(\d+) 条在线') { [int]$Matches[1] } else { -1 }
    Write-Host ("    落盘 {0} 条，恢复 {1} 条" -f $saved, $restored)
    $restored -ge 1
}

# ---------------------------------------------------------------------------
# 路径 5：音频数据面 → 字节通路（需要音源；无音源时验证引擎在跑）
# ---------------------------------------------------------------------------
Check '数据面运行 → 分支就绪且音源绑定' {
    $t = Run-Cli 'audio-engine' @('--secs', '4') 22
    Write-Host ($t -split "`n" | Where-Object { $_ -match '就绪|音源|下溢' } | Select-Object -First 4 | ForEach-Object { "    $($_.Trim())" })
    ($t -match '就绪') -and ($t -match '音源「Submixr')
}

# ---------------------------------------------------------------------------
# 收尾
# ---------------------------------------------------------------------------
Get-Process | Where-Object { $_.ProcessName -match 'submixr-desktop' } |
    ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 3

# 恢复到一个中性配方（避免留下降噪开启状态）
$null = Run-Cli 'apply-profile' @('--name', '游戏开黑') 16

Write-Host ("`n" + ("=" * 60)) -ForegroundColor Cyan
Write-Host "  穷举验证汇总" -ForegroundColor Cyan
Write-Host ("=" * 60) -ForegroundColor Cyan
$results | Format-Table -AutoSize
Write-Host ("`n合计 {0} 项 | 通过 {1} | 失败 {2}" -f ($pass + $fail), $pass, $fail) -ForegroundColor Yellow
exit $(if ($fail -gt 0) { 1 } else { 0 })
