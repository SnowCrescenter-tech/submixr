# Submixr 安装器构建脚本
#
# 做三件事：
#   1. 组装 dist_stage（把 exe / 文档 / 检测脚本 / 第三方声明收拢到一处）
#   2. 复制仓库根权威 THIRD_PARTY_NOTICES.md 与 LICENSE
#   3. 调 makensis 编译安装包
#
# 单一来源约束（用户可见设备名）：
#   本脚本生成的 README.txt 里不写任何设备名字面量。
#   设备名一律从 crates/submixr-virt/src/branding.rs 解析
#   （DEVICE_PREFIX + PRODUCT_KIND + 两位线缆号 = product_name(n)），
#   并在组装前用产物 exe 反查该名字确实存在 —— 解析失败或对不上就硬失败，
#   避免生成与产品注册名不一致的 README。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\build-installer.ps1
#   powershell ... -File .\build-installer.ps1 -SkipBuild     # 跳过 cargo build
#
# 退出码：0 = 成功，1 = 失败（任一关键步骤失败）

param(
    [switch]$SkipBuild,
    [switch]$SkipFrontend,
    [string]$NSISPath = '',
    [string]$Version = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$Stage = Join-Path $PSScriptRoot 'dist_stage'
$Assets = Join-Path $PSScriptRoot 'assets'
$OutDir = Join-Path $RepoRoot 'out'
$DesktopDir = Join-Path $RepoRoot 'apps\desktop'
$SrcTauri = Join-Path $DesktopDir 'src-tauri'
$AppExe = Join-Path $SrcTauri 'target\release\submixr-desktop.exe'

function Write-Step { param([string]$Message) Write-Host "`n>>> $Message" -ForegroundColor Cyan }
function Write-Ok { param([string]$Message) Write-Host "    OK  $Message" -ForegroundColor Green }
function Write-Warn2 { param([string]$Message) Write-Host "    !!  $Message" -ForegroundColor Yellow }
function Write-Fail { param([string]$Message) Write-Host "    XX  $Message" -ForegroundColor Red }

# ─────────────────── 版本单一事实来源与一致性校验 ───────────────────
function Get-TomlSectionVersion {
    param([string]$Path, [string]$SectionName)
    $text = [System.IO.File]::ReadAllText($Path, [System.Text.UTF8Encoding]::new($false))
    $escaped = [regex]::Escape($SectionName)
    $m = [regex]::Match($text, "(?ms)^\s*\[$escaped\][^\[]*?^\s*version\s*=\s*""([^""]+)""")
    if (-not $m.Success) { return $null }
    return $m.Groups[1].Value
}

function Get-JsonTopVersion {
    param([string]$Path)
    $text = [System.IO.File]::ReadAllText($Path, [System.Text.UTF8Encoding]::new($false))
    $m = [regex]::Match($text, '(?m)^\s*"version"\s*:\s*"([^"]+)"')
    if (-not $m.Success) { return $null }
    return $m.Groups[1].Value
}

Write-Step '读取并校验版本清单（单一真源：根 Cargo.toml）'
$RootCargoVer = Get-TomlSectionVersion -Path (Join-Path $RepoRoot 'Cargo.toml') -SectionName 'workspace.package'
$DesktopCargoVer = Get-TomlSectionVersion -Path (Join-Path $SrcTauri 'Cargo.toml') -SectionName 'package'
$TauriConfVer = Get-JsonTopVersion -Path (Join-Path $SrcTauri 'tauri.conf.json')
$PackageJsonVer = Get-JsonTopVersion -Path (Join-Path $DesktopDir 'package.json')

$ManifestMap = [ordered]@{
    'Cargo.toml' = $RootCargoVer
    'apps\desktop\src-tauri\Cargo.toml' = $DesktopCargoVer
    'apps\desktop\src-tauri\tauri.conf.json' = $TauriConfVer
    'apps\desktop\package.json' = $PackageJsonVer
}

$VerInvalid = $false
foreach ($kv in $ManifestMap.GetEnumerator()) {
    if (-not $kv.Value -or ($kv.Value -notmatch '^\d+\.\d+\.\d+$') -or ($kv.Value -ne $RootCargoVer)) {
        $VerInvalid = $true
    }
}
if ($VerInvalid) {
    Write-Fail '源码版本清单不一致或格式不合法（必须同为 X.Y.Z 三段数字）：'
    foreach ($kv in $ManifestMap.GetEnumerator()) {
        Write-Fail ("  {0,-40} = {1}" -f $kv.Key, $(if ($kv.Value) { $kv.Value } else { '<缺失>' }))
    }
    Write-Fail '请先运行：pwsh -File scripts\bump-version.ps1 -Version <X.Y.Z>'
    exit 1
}

if (-not [string]::IsNullOrWhiteSpace($Version)) {
    $Version = $Version.Trim()
    if ($Version -ne $RootCargoVer) {
        Write-Fail "显式传入 -Version '$Version' 与源码清单版本 '$RootCargoVer' 不一致，禁止打出版本分裂的安装包。"
        Write-Fail '如需升版请先运行：pwsh -File scripts\bump-version.ps1 -Version <X.Y.Z>'
        exit 1
    }
} else {
    $Version = $RootCargoVer
}

Write-Ok "版本号校验通过：$Version（四处清单一致）"

# ─────────────────── 写文本文件（编码必须确定）───────────────────
#
# 为什么不用 `Set-Content -Encoding UTF8`：
#   这个参数在 Windows PowerShell 5.1 与 PowerShell 7 下**语义不同** ——
#   5.1 写 UTF-8 **带 BOM**，7.x 写 UTF-8 **不带 BOM**。
#   本脚本的用法注释同时给了 powershell.exe 和 pwsh，所以用 -Encoding UTF8
#   会让同一个脚本在不同宿主下产出不同字节的文件。
#   实测：上一版 README.txt 是带 BOM 的（PS 5.1 产出），本次在 pwsh 7.5 下
#   重跑后变成无 BOM —— 面向中文 Windows 用户用记事本打开时可能乱码。
#
# 所以这里自己写字节：**始终 UTF-8 with BOM**（Windows 记事本/写字板对
# 无 BOM 的 UTF-8 中文仍可能按 ANSI 解释）。
function Write-Utf8BomFile {
    param([string]$Path, [string]$Content)
    $enc = New-Object System.Text.UTF8Encoding($true)   # $true = 带 BOM
    [System.IO.File]::WriteAllText($Path, $Content, $enc)
}

# ─────────────────── 设备名解析（单一来源）───────────────────
#
# 为什么在构建脚本里解析 Rust 源码，而不是在这里再写一遍常量：
#   上一版 README.txt 写死 "Virtual Cable 01"，而产品实际注册的设备名是
#   "Submixr Virtual Audio 01"。用户在声音设置里找不到 README 说的名字 ——
#   这不是笔误，是「同一字符串两处维护」的必然结果。
#   所以这里**只读取** branding.rs，不复制它的值。
#
# 解析对象（crates/submixr-virt/src/branding.rs）：
#   pub const DEVICE_PREFIX: &str = "Submixr";
#   const PRODUCT_KIND: &str = "Virtual Audio";
#   fn product_name(n) -> format!("{DEVICE_PREFIX} {PRODUCT_KIND} {n:02}")
#
# 取舍：为什么不用正则硬啃 Rust 全文
#   只要上面两条 `const` 的书写形式不变就能解析；若将来改写成 `concat!` 之类，
#   这里会**明确报错并打印文件路径**，让维护者立刻知道要改哪儿 ——
#   宁可构建失败，也不要生成一个名字对不上的 README。
function Get-BrandingConst {
    param([string]$Source, [string]$Name)

    # 匹配： [pub] const NAME: &['static] str = "VALUE";
    # 允许 pub 缺省、允许 &'static str、允许额外空白。
    $pattern = '(?m)^\s*(?:pub\s+)?const\s+' + [regex]::Escape($Name) +
               '\s*:\s*&(?:\s*''\w+\s*)?str\s*=\s*"(?<v>(?:[^"\\]|\\.)*)"\s*;'
    $m = [regex]::Match($Source, $pattern)
    if (-not $m.Success) { return $null }
    return $m.Groups['v'].Value
}

$BrandingRs = Join-Path $RepoRoot 'crates\submixr-virt\src\branding.rs'
Write-Step "解析设备名（单一来源：crates\submixr-virt\src\branding.rs）"

if (-not (Test-Path $BrandingRs)) {
    Write-Fail "找不到品牌定义文件：$BrandingRs"
    Write-Fail '  README.txt 里的设备名必须来自它，拒绝生成可能过时的文案。'
    exit 1
}

$brandingSrc = Get-Content $BrandingRs -Raw -Encoding UTF8
$DevicePrefix = Get-BrandingConst -Source $brandingSrc -Name 'DEVICE_PREFIX'
$ProductKind = Get-BrandingConst -Source $brandingSrc -Name 'PRODUCT_KIND'

if (-not $DevicePrefix -or -not $ProductKind) {
    Write-Fail "无法从 $BrandingRs 解析出 DEVICE_PREFIX / PRODUCT_KIND"
    Write-Fail "  DEVICE_PREFIX = $(if ($DevicePrefix) { "'$DevicePrefix'" } else { '<未找到>' })"
    Write-Fail "  PRODUCT_KIND  = $(if ($ProductKind) { "'$ProductKind'" } else { '<未找到>' })"
    Write-Fail '  请检查 branding.rs 里这两个常量的书写形式是否变成了本脚本不认识的样子。'
    exit 1
}

# product_name(n) 的规则："{DEVICE_PREFIX} {PRODUCT_KIND} {NN}"（两位数字）
# 这里只用于 README 举例（01 号线缆），真正的线缆号由产品运行时决定。
function Format-DeviceName {
    param([int]$CableNumber)
    return '{0} {1} {2:D2}' -f $DevicePrefix, $ProductKind, $CableNumber
}

$DeviceName01 = Format-DeviceName -CableNumber 1
$DeviceName02 = Format-DeviceName -CableNumber 2
Write-Ok "DEVICE_PREFIX = '$DevicePrefix'  PRODUCT_KIND = '$ProductKind'"
Write-Ok "示例设备名   = '$DeviceName01' / '$DeviceName02'"

# ── 交叉校验：解析出来的名字必须真的在产物 exe 里 ──
#
# 为什么要多这一步：
#   branding.rs 里 product_name() 的**拼接格式**是代码逻辑（"{P} {K} {n:02}"），
#   只解析常量拿不到格式。若将来格式变（例如加中划线），常量解析仍然成功，
#   README 却会再次与产品不符。用 exe 做一次存在性反查，能把这类漂移挡住。
#   注意：Rust 的 &str 常量以 UTF-8 形式进二进制，因此用 UTF-8 探测。
function Test-ExeContainsString {
    param([string]$ExePath, [string]$Needle)
    if (-not (Test-Path $ExePath)) { return $null }   # null = 无法判定
    $bytes = [System.IO.File]::ReadAllBytes((Resolve-Path $ExePath))
    $utf8 = [System.Text.Encoding]::UTF8.GetString($bytes)
    return $utf8.Contains($Needle)
}

# ─────────────────────────── 1. 找 makensis ───────────────────────────
Write-Step '定位 makensis（NSIS 编译器）'

$makensis = $null
if ($NSISPath -and (Test-Path $NSISPath)) {
    $makensis = $NSISPath
} else {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe'),
        'C:\Program Files (x86)\NSIS\makensis.exe',
        'C:\Program Files\NSIS\makensis.exe'
    )
    foreach ($candidate in $candidates) {
        if (Test-Path $candidate) { $makensis = $candidate; break }
    }
    # 最后试 PATH
    if (-not $makensis) {
        $cmd = Get-Command makensis -ErrorAction SilentlyContinue
        if ($cmd) { $makensis = $cmd.Source }
    }
}
if (-not $makensis) {
    Write-Host '找不到 makensis.exe。请安装 NSIS：winget install NSIS.NSIS' -ForegroundColor Red
    exit 1
}
Write-Ok "makensis = $makensis"

# ─────────────────────────── 2. 构建 exe（可选）───────────────────────────
#
# 前端必须先构建：本安装包分发的是编译进 exe 的前端（tauri.conf.json
# 的 frontendDist=../dist，由 tauri-build 在编译期嵌入）。
# 因此出包前一律重跑 vite build，除非显式传入 -SkipFrontend。
if (-not $SkipBuild -and -not $SkipFrontend) {
    Write-Step '构建前端（npm run build）'
    Push-Location $DesktopDir
    try {
        # vite build 会清空并重写 dist，保证嵌入的是一致快照（不会新旧文件混杂）
        & npm run build
        if ($LASTEXITCODE -ne 0) {
            Write-Host 'npm run build 失败' -ForegroundColor Red
            exit 1
        }
        Write-Ok 'frontend dist 已重建'
    } finally {
        Pop-Location
    }
} elseif (-not $SkipFrontend) {
    Write-Warn2 '跳过前端构建（-SkipBuild）'
} else {
    Write-Warn2 '跳过前端构建（-SkipFrontend），将打包现有 dist'
}

if (-not $SkipBuild) {
    Write-Step '构建 Tauri 应用（rustup run 1.95 cargo build --release）'
    # Cargo.toml 里注明必须用 1.95：tauri-build 2.6.3 要求 rustc >= 1.89，
    # 而本机默认 stable 是 1.88。
    Push-Location $SrcTauri
    try {
        & rustup run 1.95 cargo build --release
        if ($LASTEXITCODE -ne 0) {
            Write-Host 'cargo build 失败' -ForegroundColor Red
            exit 1
        }
        Write-Ok 'cargo build 完成'
    } finally {
        Pop-Location
    }
} else {
    Write-Warn2 '跳过构建（-SkipBuild），使用现有 exe'
}

if (-not (Test-Path $AppExe)) {
    Write-Host "找不到主程序：$AppExe" -ForegroundColor Red
    exit 1
}
$exeSize = [math]::Round((Get-Item $AppExe).Length / 1MB, 2)
Write-Ok "主程序 $AppExe ($exeSize MB)"

# ── 设备名一致性交叉校验（解析值 ←→ 真实 exe）──
#
# 找不到 exe 里的名字时**硬失败**：说明 README 会写出产品注册名之外的东西，
# 这正是本次要修的缺陷。用 -SkipBuild 打完包才发现名字不对会更贵。
$nameInExe = Test-ExeContainsString -ExePath $AppExe -Needle $DeviceName01
if ($null -eq $nameInExe) {
    Write-Warn2 "无法读取 $AppExe，跳过设备名反查"
} elseif ($nameInExe) {
    Write-Ok "设备名反查通过：exe 内含 '$DeviceName01'"
} else {
    Write-Fail "设备名反查失败：$AppExe 里找不到 '$DeviceName01'"
    Write-Fail '  README.txt 里写的设备名将与产品实际注册的名字不一致。'
    Write-Fail '  可能原因：branding.rs 的 product_name() 拼接格式变了，或 exe 是旧的。'
    exit 1
}

# ─────────────────────────── 3. 组装 dist_stage ───────────────────────────
Write-Step "组装 dist_stage → $Stage"

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

# 3.1 主程序
Copy-Item $AppExe (Join-Path $Stage 'submixr-desktop.exe') -Force
Write-Ok 'submixr-desktop.exe'

# 3.2 USB 启动检测脚本（安装器运行时从 stage 取，再释放到 $PLUGINSDIR）
Copy-Item (Join-Path $PSScriptRoot 'UsbBootGuard.ps1') $Stage -Force
Write-Ok 'UsbBootGuard.ps1'

# 3.3 驱动最小文件集（BSD-2，内嵌分发）
#
# 为什么是最小文件集而不是上游安装器：
#   只取「驱动文件 + usbip.exe 及最小依赖」可保持分发体积精简并确保许可边界清晰。
#
# 签名完整性约束：驱动文件一个字节都不能改。
#   这里只做 Copy-Item（不重编码、不重新签名），并保留 SHA256SUMS.txt
#   供安装时核对；Install-Driver.ps1 会在安装前验证哈希 + 数字签名。
$driverSrc = Join-Path $PSScriptRoot 'driver'
$requiredDriverFiles = @(
    'usbip2_ude.sys', 'usbip2_ude.inf', 'usbip2_ude.cat',
    'usbip2_filter.sys', 'usbip2_filter.inf', 'usbip2_filter.cat',
    'usbip.exe', 'libusbip.dll', 'resources.dll', 'devnode.exe'
)
if (Test-Path $driverSrc) {
    $stageDriver = Join-Path $Stage 'driver'
    New-Item -ItemType Directory -Force -Path $stageDriver | Out-Null

    $missingDriverFiles = @()
    foreach ($name in $requiredDriverFiles) {
        $src = Join-Path $driverSrc $name
        if (Test-Path $src) {
            Copy-Item $src $stageDriver -Force
        } else {
            $missingDriverFiles += $name
        }
    }

    if ($missingDriverFiles.Count -gt 0) {
        Write-Warn2 "驱动文件缺失：$($missingDriverFiles -join ', ')"
        Write-Warn2 '  安装器会跳过驱动安装（降级模式）'
    } else {
        $driverBytes = (Get-ChildItem $stageDriver -File | Measure-Object -Property Length -Sum).Sum
        Write-Ok ("驱动最小集 10 个文件 ($([math]::Round($driverBytes/1MB,2)) MB)")

        # SHA256SUMS.txt 用于安装期防篡改核对
        $sumLines = foreach ($name in $requiredDriverFiles) {
            "$((Get-FileHash (Join-Path $stageDriver $name) -Algorithm SHA256).Hash)  $name"
        }
        $sumLines | Set-Content -Path (Join-Path $stageDriver 'SHA256SUMS.txt') -Encoding ASCII
        Write-Ok 'SHA256SUMS.txt（安装前会核对哈希，保证驱动未被篡改）'
    }

    # 驱动安装脚本
    Copy-Item (Join-Path $PSScriptRoot 'Install-Driver.ps1') $Stage -Force
    Write-Ok 'Install-Driver.ps1'
} else {
    Write-Warn2 "未找到驱动目录：$driverSrc"
    Write-Warn2 '  如需内嵌驱动：运行 installer\stage-driver.ps1 从本机 DriverStore 提取'
}

# 3.4 README（安装后可见）
#
# 这里不允许出现设备名字面量 —— 一律使用从 branding.rs 解析出的
# $DeviceName01 / $DeviceName02，确保文档与产品注册名单一来源一致。
@"
Submixr ${Version}
====================

面向 Windows 10/11 的单应用多设备音频分流、每路独立音量与延迟控制、路由场景与麦克风实时 AI 降噪。

## 快速开始

1. 启动 Submixr（系统托盘图标常驻）
2. 单击托盘图标打开快捷控音浮窗，按活跃设备与应用分组快速调节音量、静音或切换默认设备；右键托盘可唤出快捷菜单
3. 点击「多媒体控制」打开完整工作区窗口（支持列表 / 网格视图切换）：
   - 为任意应用勾选多台输出设备组合（支持 WASAPI 多设备镜像与虚拟声卡多路输出）
   - 分别调节应用主音量及每台目标设备的独立音量与毫秒级延迟对齐
   - 通过「路由场景」一键保存/切换全局路由方案，支持应用黑名单管理与隐藏撤销保护
   - 在「设备管理」中调节播放和录音设备、查看电量，或进入「蓝牙音频」连接和断开兼容的已配对耳机与音箱
   - 在「蓝牙接收」中开启接收服务，让电脑播放手机、平板等设备传来的音频
4. 安装虚拟音频驱动后，软件会按需在后端就绪虚拟声卡通道（设备名如 ${DeviceName01}）

> 设备名说明：Windows 声音设置里显示的名称以 "${DevicePrefix}" 开头（例如 "${DeviceName01}"）。
> 若虚拟设备未就绪，可重新运行安装程序并勾选「安装虚拟音频驱动（usbip-win2）」。

## 热插拔自动流转与回退

当您为某个应用绑定了多个目标设备（例如 B 与 C）：
  - 若设备 B 断开连接，引擎会自动隔离失效输出并保持设备 C 稳定出声；待 B 重连后自动恢复为 B + C
  - 若应用启动时曾经绑定的所有自定义设备均离线，引擎将自动回退至当前系统默认设备输出，确保不会静音

## 功能可用性

| 功能 | 已安装虚拟驱动 | 未安装虚拟驱动 |
|---|---|---|
| 托盘分组控音、应用独立会话音量 / 静音 | 可用 | 可用 |
| 单应用绑定单一物理输出设备与路由场景 | 可用 | 可用 |
| 单应用多设备同步输出（虚拟声卡 / 镜像策略） | 完整可用 | 可用（仅物理端点镜像模式） |
| 10 段参量均衡器（EQ）与预设导入 | 可用 | 可用 |
| 虚拟麦克风 AI 降噪（nnnoiseless） | 可用（需本机有物理麦克风） | 不可用（无虚拟麦克风可写） |
| 音频设备管理 / 无线外设电量 / 蓝牙接收 | 可用 | 可用 |

## 时钟漂移与缓冲说明

不同物理声卡的硬件晶振与标称 48000 Hz 可能存在细微时钟偏差。Submixr 内置按设备独立的单 ppm 级
时钟漂移微调与自适应重采样机制；若在极长连续播放或特殊外置声卡下遇到爆音/断续，可在「设置 → 性能与通道」
中切换缓冲性能档位，或导出诊断日志协助排查。

## 【重要】关于 USB 设备瞬断

安装或卸载虚拟音频驱动（usbip-win2）时：
  - 所有 USB 3.0 Hub 会被重启
  - 所有 USB 设备（鼠标、键盘、U 盘、外置声卡、摄像头）会瞬间断开再重连
  - 请勿在游戏 / 通话 / 文件传输中执行
  - 安装向导已在对应步骤提供显式确认选项与系统恢复点创建按钮

这是 usbip-win2 驱动本身的行为，只在装/卸驱动时发生一次。

## 【重要】不支持从 USB 设备启动的系统

如果你的 Windows 运行在 USB 移动硬盘上（Windows To Go），
请勿安装本软件的虚拟音频驱动。已知问题（usbip-win2 Issue #201）：
在此类机器上安装会导致系统无法启动。

安装向导会在进入设置页前自动执行检测并阻止继续安装。

## 卸载

Windows 设置 → 应用 → 安装的应用（或控制面板 → 程序和功能）→ Submixr → 卸载

卸载同样使用可视化图形向导，可自行选择是否同步卸载虚拟音频驱动及清理用户配置，并在完成后查看卸载日志。

## 许可证

Submixr 桌面端本体：GPL-3.0-only
核心底层库（submixr-audio / submixr-dsp / submixr-virt）：Apache-2.0
第三方组件：见 THIRD_PARTY_NOTICES.md
"@ | ForEach-Object { Write-Utf8BomFile -Path (Join-Path $Stage 'README.txt') -Content $_ }
Write-Ok 'README.txt'

# 3.5 第三方声明（使用仓库根权威 THIRD_PARTY_NOTICES.md）
$rootNotices = Join-Path $RepoRoot 'THIRD_PARTY_NOTICES.md'
$noticesPath = Join-Path $Stage 'THIRD_PARTY_NOTICES.md'
if (Test-Path -LiteralPath $rootNotices) {
    $noticesText = [System.IO.File]::ReadAllText($rootNotices, [System.Text.UTF8Encoding]::new($false))
    Write-Utf8BomFile -Path $noticesPath -Content $noticesText
    Write-Ok 'THIRD_PARTY_NOTICES.md（来自仓库根完整第三方声明）'
} else {
    Write-Fail "找不到仓库根第三方声明文件：$rootNotices"
    exit 1
}

# 3.6 LICENSE
$licenseSrc = Join-Path $RepoRoot 'LICENSE'
if (Test-Path $licenseSrc) {
    # 仓库根的 LICENSE 原样复制（字节不动），不重新编码
    Copy-Item $licenseSrc (Join-Path $Stage 'LICENSE.txt') -Force
    Write-Ok 'LICENSE.txt'
} else {
    Write-Utf8BomFile -Path (Join-Path $Stage 'LICENSE.txt') `
        -Content 'Submixr 本体采用 GPL-3.0-only 许可证。完整文本见 https://www.gnu.org/licenses/gpl-3.0.txt'
    Write-Warn2 'LICENSE.txt 为占位（仓库根无 LICENSE 文件）'
}

# ─────────────────────────── 4. 准备图标 ───────────────────────────
Write-Step '准备安装器图标'
if (-not (Test-Path $Assets)) { New-Item -ItemType Directory -Force -Path $Assets | Out-Null }
$iconSrc = Join-Path $SrcTauri 'icons\icon.ico'
if (Test-Path $iconSrc) {
    Copy-Item $iconSrc (Join-Path $Assets 'icon.ico') -Force
    Write-Ok 'assets\icon.ico'
} else {
    Write-Warn2 '找不到 icons\icon.ico，安装器将使用 NSIS 默认图标'
}

# ─────────────────────────── 5. 编译安装包 ───────────────────────────
Write-Step '编译安装包（makensis）'

if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }

Push-Location $PSScriptRoot
try {
    & $makensis "/DVERSION=$Version" '/DARCH=x64' '/DSRCDIR=dist_stage' `
        "/DOUTFILE=$OutDir\Submixr-$Version-x64-setup.exe" `
        'submixr.nsi'
    $nsisExit = $LASTEXITCODE
} finally {
    Pop-Location
}

if ($nsisExit -ne 0) {
    Write-Host "makensis 失败（退出码 $nsisExit）" -ForegroundColor Red
    exit 1
}

$installer = Join-Path $OutDir "Submixr-$Version-x64-setup.exe"
if (-not (Test-Path $installer)) {
    Write-Host "makensis 报告成功但找不到产物：$installer" -ForegroundColor Red
    exit 1
}

# ─────────────────────────── 6. 产物信息 ───────────────────────────
Write-Step '产物'
$info = Get-Item $installer
Write-Host "    路径: $($info.FullName)" -ForegroundColor Green
Write-Host "    大小: $([math]::Round($info.Length / 1MB, 2)) MB" -ForegroundColor Green
$sig = Get-AuthenticodeSignature $installer
Write-Host "    签名: $($sig.Status)  (未签名 → SmartScreen 会警告，详见报告)" -ForegroundColor Yellow

# SHA256（便于分发校验）
$hash = (Get-FileHash $installer -Algorithm SHA256).Hash
Write-Host "    SHA256: $hash" -ForegroundColor Green
"$hash  $(Split-Path $installer -Leaf)" | Set-Content (Join-Path $OutDir 'Submixr-setup.sha256') -Encoding ASCII
Write-Ok "SHA256 已写入 out\Submixr-setup.sha256"

Write-Host "`n=== 构建成功 ===" -ForegroundColor Green
exit 0
