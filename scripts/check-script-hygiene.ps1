#Requires -Version 7.0
<#
.SYNOPSIS
    脚本卫生检查：PowerShell 脚本的 UTF-8 BOM 与编码一致性。

.DESCRIPTION
    检查 installer/ 与 scripts/ 下所有 .ps1 文件的编码卫生，避免一整类
    "手动跑正常、装机器上才坏"的缺陷。

    # 为什么需要这个检查（每条都是真实踩过的坑）

    ## 1. BOM 缺失 → PS 5.1 按 ANSI 解码 → 中文乱码 → 语法错误

    `nsExec` 在 NSIS 安装器里调用的是 **Windows PowerShell 5.1**。
    5.1 对**无 BOM** 的脚本按当前 ANSI 代码页（中文系统是 GBK）解码，
    文件里的 UTF-8 中文注释会变成乱码，导致**解析阶段就失败**：

        At Install-Driver.ps1:16 char:29  解析失败

    这比脚本里的任何逻辑 bug 都更早崩，而且**只在安装器里复现**——
    开发时用 pwsh 7（默认 UTF-8）跑完全正常。

    实测对照（同一份内容，只差 BOM）：
        无 BOM + PS5.1 → exit=1，第 16 行解析失败
        有 BOM + PS5.1 → exit=0，正常

    2026-11-21 这一天，同一个 BOM 问题被踩了**两次**（由不同人/工具造成），
    所以把检查自动化，而不是靠记性。

    ## 2. 写入工具不一致 → 同一脚本产出不同字节

    `Set-Content -Encoding UTF8` 的行为随宿主版本变化：
        PowerShell 5.1 → 写 BOM
        PowerShell 7   → 不写 BOM
    于是同一份构建脚本在不同机器上产出的文件字节不同，中文可能乱码。
    构建脚本里应统一用 `[System.IO.File]::WriteAllText` + 显式
    `New-Object System.Text.UTF8Encoding $true`。

    # 检查规则

    对 `installer/**/*.ps1`（这些会被 PS 5.1 / nsExec 调用）：
        **必须**有 UTF-8 BOM（`EF BB BF`）

    对 `scripts/**/*.ps1`：
        必须明确声明 `#Requires -Version 7.0`（由 pwsh 7 调用，不需要 BOM），
        或带 BOM。二者至少满足一个，避免"既没有版本声明又没有 BOM"的裸奔状态。

    # 本脚本对源码只读

    只读文件、只打印结论，不修改任何文件。

.PARAMETER RepoRoot
    仓库根目录。默认从本脚本位置推断（scripts/ 的上一级）。

.EXAMPLE
    pwsh -File scripts/check-script-hygiene.ps1
    pwsh -File scripts/check-script-hygiene.ps1 -Verbose
#>
[CmdletBinding()]
param(
    [string]$RepoRoot
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
    $RepoRoot = Split-Path -Parent $PSScriptRoot
}

$UTF8_BOM = [byte[]](0xEF, 0xBB, 0xBF)

function Test-HasBom {
    param([string]$Path)
    $fs = $null
    try {
        $fs = [System.IO.File]::OpenRead($Path)
        if ($fs.Length -lt 3) { return $false }
        $head = New-Object byte[] 3
        $n = $fs.Read($head, 0, 3)
        if ($n -lt 3) { return $false }
        return ($head[0] -eq $UTF8_BOM[0] -and $head[1] -eq $UTF8_BOM[1] -and $head[2] -eq $UTF8_BOM[2])
    } finally {
        if ($fs) { $fs.Dispose() }
    }
}

function Get-FirstBytesHex {
    param([string]$Path, [int]$Count = 3)
    $fs = $null
    try {
        $fs = [System.IO.File]::OpenRead($Path)
        $head = New-Object byte[] $Count
        $n = $fs.Read($head, 0, $Count)
        if ($n -le 0) { return '<empty>' }
        return (($head[0..($n - 1)] | ForEach-Object { '{0:X2}' -f $_ }) -join ' ')
    } finally {
        if ($fs) { $fs.Dispose() }
    }
}

# 读文本时跳过 BOM，避免 BOM 本身干扰正则
function Read-TextNoBom {
    param([string]$Path)
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
        return [System.Text.Encoding]::UTF8.GetString($bytes, 3, $bytes.Length - 3)
    }
    return [System.Text.Encoding]::UTF8.GetString($bytes)
}

function Test-HasCjk {
    param([string]$Text)
    return ($Text -match '[\u4e00-\u9fff]')
}

$problems = [System.Collections.Generic.List[object]]::new()
$checked  = 0

# ---------------------------------------------------------------------------
# 规则 1：installer/*.ps1 必须有 BOM（会被 PS 5.1 / nsExec 调用）
# ---------------------------------------------------------------------------
$installerDir = Join-Path $RepoRoot 'installer'
if (Test-Path $installerDir) {
    $files = Get-ChildItem -Path $installerDir -Filter '*.ps1' -File -ErrorAction SilentlyContinue
    foreach ($f in $files) {
        $checked++
        $hasBom = Test-HasBom -Path $f.FullName
        if (-not $hasBom) {
            $head = Get-FirstBytesHex -Path $f.FullName
            $problems.Add([pscustomobject]@{
                Severity = 'FAIL'
                Path     = "installer/$($f.Name)"
                Rule     = 'BOM'
                Detail   = "缺少 UTF-8 BOM（首 3 字节 = $head）。nsExec 调的是 PowerShell 5.1，无 BOM 会按 GBK 解码 → 中文注释乱码 → 解析失败。"
                Fix      = '在文件开头补 EF BB BF 三字节（内容不要动）。'
            })
        }
    }
}

# ---------------------------------------------------------------------------
# 规则 2：scripts/*.ps1 要么声明 #Requires -Version 7.0，要么带 BOM
# ---------------------------------------------------------------------------
$scriptsDirs = @(
    (Join-Path $RepoRoot 'scripts')
)
foreach ($dir in $scriptsDirs) {
    if (-not (Test-Path $dir)) { continue }
    $files = Get-ChildItem -Path $dir -Filter '*.ps1' -File -Recurse -ErrorAction SilentlyContinue
    foreach ($f in $files) {
        # 跳过本脚本自身（它自己就是 #Requires 7.0，无需自检）
        if ($f.FullName -eq $PSCommandPath) { continue }
        $checked++
        $hasBom = Test-HasBom -Path $f.FullName
        if ($hasBom) { continue }   # 有 BOM 即可，PS 5.1 也能正确解码

        $text = Read-TextNoBom -Path $f.FullName
        $declares7 = ($text -match '(?m)^\s*#Requires\s+-Version\s+7')
        if (-not $declares7) {
            $hasCjk = Test-HasCjk -Text $text
            $rel = $f.FullName.Substring($RepoRoot.Length).TrimStart('\', '/')
            $problems.Add([pscustomobject]@{
                Severity = 'WARN'
                Path     = $rel
                Rule     = 'ENCODING'
                Detail   = ("既无 UTF-8 BOM，也未声明 '#Requires -Version 7.0'" +
                            $(if ($hasCjk) { '；文件含中文，若被 PS 5.1 调用会乱码。' } else { '。' }))
                Fix      = '加 `#Requires -Version 7.0`（推荐，明确要求 pwsh 7）或补 BOM。'
            })
        }
    }
}

# ---------------------------------------------------------------------------
# 规则 3：NSIS 脚本里「来自 FileRead 的变量」不得用 `==` 比较
#
# # 这条规则防的是 2026-11-21 查出来的第 4 层缺陷
#
# NSIS LogicLib 的宏映射（见 <NSIS>\Include\LogicLib.nsh）：
#     !macro _==  →  StrCmp   （字符串比较）
#     !macro _=   →  IntCmp   （数值比较）
#
# `FileRead` 读到的内容**带行尾**（如 "0\r\n"）。用 `==` 做 StrCmp 时
# "0\r\n" ≠ "0" → 永远不匹配。
#
# 实际后果：`submixr.nsi` 旧版用 `${If} $R1 == "0"` 判驱动安装退出码，
# 而注释里写着"用 IntCmp 做数值比较"（注释与代码相反，铁律 17）。
# 于是驱动明明装成功（脚本 exit 0），NSIS 仍判失败 →
# `USBIP_INSTALLED` 写不进去（保持 0）→ 桌面端判 DriverMissing →
# **用户装完看不到虚拟声卡**。
#
# 这个缺陷在东窗事发前躲过了三层排查，因为：
#   * 注释看起来完全正确（写着用 IntCmp）
#   * 手动跑脚本是 exit 0（看不到 NSIS 那层）
#   * 症状离根因极远（"驱动装失败" ↔ "一个等号")
#
# 检测方法：找出所有 `FileRead ... $VAR`，若该 VAR 后续被 `==` 比较则报警。
# ---------------------------------------------------------------------------
$nsiDir = Join-Path $RepoRoot 'installer'
$nsiFiles = @()
if (Test-Path $nsiDir) {
    $nsiFiles = Get-ChildItem -Path $nsiDir -Filter '*.nsi' -File -ErrorAction SilentlyContinue
}
foreach ($nsi in $nsiFiles) {
    $checkedNsi = $true
    $text = Read-TextNoBom -Path $nsi.FullName
    $lines = $text -split "`r?`n"

    # 收集「哪些变量被 FileRead 灌过值」
    $fileReadVars = [System.Collections.Generic.HashSet[string]]::new()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        # FileRead <handle> <var>   —— 第二个参数是目标变量
        if ($lines[$i] -match '^\s*FileRead\s+\$\w+\s+(\$\w+)') {
            [void]$fileReadVars.Add($Matches[1])
        }
    }

    if ($fileReadVars.Count -eq 0) { continue }

    # 逐行找 `$VAR ==` 且 VAR 在 fileReadVars 里
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $line = $lines[$i]
        # 跳过注释行（以 ; 开头，允许前导空白）
        if ($line -match '^\s*;') { continue }

        foreach ($v in $fileReadVars) {
            # ⚠️ 必须用 ${escaped}（花括号），不能用 \$escaped。
            # PowerShell 字符串里反斜杠不是转义符，"\$escaped" 会被原样插值成
            # "\$R1"（一个反斜杠 + 变量值），正则就变成 `\\$R1\s*==`
            # （匹配字面反斜杠），永远不命中 —— 这个 bug 让本检查第一版静默失效。
            $escaped = (($v -replace '^\$', '') -replace '([\\\.\+\*\?\(\)\|\[\]\{\}\^\$])', '\$1')
            # 形如：${If} $R1 == "0"   或   ${ElseIf} $R1 == "2"
            # 只要该变量后面跟着 `==` 就算命中（不看右侧字面量，简化正则）
            if ($line -match "\`$${escaped}\s*==") {
                $rel = $nsi.FullName.Substring($RepoRoot.Length).TrimStart('\', '/')
                $problems.Add([pscustomobject]@{
                    Severity = 'FAIL'
                    Path     = "$rel : line $($i + 1)"
                    Rule     = 'NSIS-INTCMP'
                    Detail   = ("变量 $v 来自 FileRead（内容带 CR/LF），却用 '==' 做比较。" +
                                "'==' 在 LogicLib 里是 StrCmp（字符串），'=' 才是 IntCmp（数值）。" +
                                "带行尾的值永远不会等于纯数字 → 判定恒为假。")
                    Fix      = "把 '==' 改成 '='（单等号 = IntCmp，自动忽略行尾非数字字符）。"
                })
                break
            }
        }
    }
}

# ---------------------------------------------------------------------------
# 规则 4：四处版本清单必须满足 X.Y.Z 格式且完全一致（VERSION-SYNC）
# ---------------------------------------------------------------------------
$versionTargets = @(
    @{ Rel = 'Cargo.toml'; Kind = 'toml'; Section = 'workspace.package' },
    @{ Rel = 'apps\desktop\src-tauri\Cargo.toml'; Kind = 'toml'; Section = 'package' },
    @{ Rel = 'apps\desktop\src-tauri\tauri.conf.json'; Kind = 'json'; Section = '' },
    @{ Rel = 'apps\desktop\package.json'; Kind = 'json'; Section = '' }
)
$foundVersions = [ordered]@{}
foreach ($vt in $versionTargets) {
    $full = Join-Path $RepoRoot $vt.Rel
    if (-not (Test-Path $full)) {
        $foundVersions[$vt.Rel] = $null
        continue
    }
    $raw = Read-TextNoBom -Path $full
    if ($vt.Kind -eq 'toml') {
        $escSec = [regex]::Escape($vt.Section)
        $m = [regex]::Match($raw, "(?ms)^\s*\[$escSec\][^\[]*?^\s*version\s*=\s*""([^""]+)""")
        $foundVersions[$vt.Rel] = if ($m.Success) { $m.Groups[1].Value } else { $null }
    } else {
        $m = [regex]::Match($raw, '(?m)^\s*"version"\s*:\s*"([^"]+)"')
        $foundVersions[$vt.Rel] = if ($m.Success) { $m.Groups[1].Value } else { $null }
    }
}

$expectedVer = $foundVersions['Cargo.toml']
$verMismatch = $false
foreach ($kv in $foundVersions.GetEnumerator()) {
    if (-not $kv.Value -or ($kv.Value -notmatch '^\d+\.\d+\.\d+$') -or ($kv.Value -ne $expectedVer)) {
        $verMismatch = $true
        break
    }
}
if ($verMismatch) {
    $summaryStr = ($foundVersions.GetEnumerator() | ForEach-Object {
        "{0}={1}" -f $_.Key, $(if ($_.Value) { $_.Value } else { '<缺失>' })
    }) -join '; '
    $problems.Add([pscustomobject]@{
        Severity = 'FAIL'
        Path     = 'Cargo.toml / tauri.conf.json / package.json'
        Rule     = 'VERSION-SYNC'
        Detail   = "源码版本清单不一致或非三段数字 X.Y.Z：$summaryStr"
        Fix      = '运行 pwsh -File scripts/bump-version.ps1 -Version <X.Y.Z> 统一同步。'
    })
}

# ---------------------------------------------------------------------------
# 输出
# ---------------------------------------------------------------------------
Write-Host ''
Write-Host '=== 脚本卫生检查 ===' -ForegroundColor Cyan
Write-Host ("检查 .ps1 文件：{0} 个｜.nsi 文件：{1} 个" -f $checked, $nsiFiles.Count)

if ($problems.Count -eq 0) {
    Write-Host "[OK] 全部通过（installer/ 有 BOM；scripts/ 有版本声明或 BOM；NSIS 无 StrCmp 误用；版本清单一致：$expectedVer）" -ForegroundColor Green
    exit 0
}

$fails = @($problems | Where-Object { $_.Severity -eq 'FAIL' })
$warns = @($problems | Where-Object { $_.Severity -eq 'WARN' })

foreach ($p in ($fails + $warns)) {
    $color = if ($p.Severity -eq 'FAIL') { 'Red' } else { 'Yellow' }
    Write-Host ''
    Write-Host ("[{0}] {1}  ({2})" -f $p.Severity, $p.Path, $p.Rule) -ForegroundColor $color
    Write-Host ("       问题：{0}" -f $p.Detail)
    Write-Host ("       修法：{0}" -f $p.Fix)
}

Write-Host ''
if ($fails.Count -gt 0) {
    Write-Host ("❌ FAIL {0} 项（阻塞）｜WARN {1} 项" -f $fails.Count, $warns.Count) -ForegroundColor Red
    exit 1
}

Write-Host ("⚠️  WARN {0} 项（不阻塞，但建议修）" -f $warns.Count) -ForegroundColor Yellow
exit 0
