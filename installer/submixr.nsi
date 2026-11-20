; ============================================================================
;  Submixr 安装器（NSIS）
; ============================================================================
;  编译： makensis /DARCH=x64 submixr.nsi
;  产物： out\Submixr-0.1.0-x64-setup.exe
;
;  设计要点（每一条都有明确理由，不是照抄模板）：
;
;  1. ★ USB 启动检测（硬要求）
;     usbip-win2 Issue #201（open，2026-10 至今）：Windows To Go / USB 启动的
;     机器装完驱动后会在 root hub 残留 usbip2_filter → 无限重启进恢复 = 变砖。
;     上游自己在 issue 里也请求下游安装器做这个检查。
;     → 见 .onInit 里调用 UsbBootGuard.ps1；命中则拒绝安装。
;
;  2. ★ USB 瞬断三行警告（硬要求）
;     usbip-win2 README 原文："All USB 3.0 Hub devices will be restarted during
;     installation: all connected USB devices will stop working for a short time
;     and then resume working."
;     本仓库 M0 实测确认过该行为（见 内部文档架构确认_usbip方案.md §4）。
;     → 安装与卸载都必须警告，且不可用静默模式绕过。
;
;  3. 驱动安装是可选项（PRD §8.1）
;     → 用组件勾选页（MUI_PAGE_COMPONENTS），默认勾选。
;
;  4. 不做静默安装
;     驱动安装会瞬断 USB，必须用户知情。→ 不提供 /S 静默路径给驱动安装。
; ============================================================================

Unicode true
SetCompressor /SOLID lzma

; ---- 版本信息（由构建脚本通过 /DVERSION= 覆盖）----
!ifndef VERSION
    !define VERSION "0.1.0"
!endif
!ifndef ARCH
    !define ARCH "x64"
!endif
!ifndef SRCDIR
    !define SRCDIR "..\dist_stage"
!endif
!ifndef OUTFILE
    !define OUTFILE "..\out\Submixr-${VERSION}-${ARCH}-setup.exe"
!endif

!define APP_NAME        "Submixr"
!define APP_PUBLISHER   "Submixr"
!define APP_EXE         "submixr-desktop.exe"
!define APP_REGKEY      "Software\Microsoft\Windows\CurrentVersion\Uninstall\Submixr"
!define APP_ID          "app.submixr.desktop"

Name "${APP_NAME} ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\${APP_NAME}"
InstallDirRegKey HKLM "${APP_REGKEY}" "InstallLocation"
RequestExecutionLevel admin          ; 需要管理员：装驱动 + 写 HKLM + 创建恢复点
ShowInstDetails show
ShowUninstDetails show

; ============================================================================
;  页面顺序
; ============================================================================
; 注意：MUI_PAGE_WELCOME 之后紧跟自定义的「风险告知页」，
; 保证用户在点任何下一步之前就看到 USB 瞬断警告。
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"

!define MUI_ABORTWARNING
!define MUI_ICON "assets\icon.ico"
!define MUI_UNICON "assets\icon.ico"

!insertmacro MUI_PAGE_WELCOME
Page custom LicensePageShow LicensePageLeave         ; ★ 第三方许可（BSD-2 版权行）
Page custom RiskNoticePageShow RiskNoticePageLeave   ; ★ USB 瞬断三行警告
!insertmacro MUI_PAGE_COMPONENTS                     ; ★ 驱动勾选
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.RiskNoticePageShow un.RiskNoticePageLeave   ; ★ 卸载也警告
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

; ============================================================================
;  变量
; ============================================================================
Var RiskCheckbox
Var RiskChecked

; ============================================================================
;  ★ .onInit —— 静默模式拦截 + USB 启动检测（最关键的一段）
; ============================================================================
Function .onInit
    ; ── 最优先：拒绝静默安装 ──
    ;
    ; 为什么必须拒绝 /S：
    ;   实测发现（本机验证）：用 `setup.exe /S /D=...` 静默安装时，NSIS 会跳过
    ;   所有页面（含风险告知页），并且 —— 更致命的是 —— 实测证明即使 USB 启动
    ;   检测返回 1（应拒绝），静默模式仍然把文件装进了目标目录。
    ;   这意味着：一台 USB 启动的机器如果被静默安装，装完就变砖，而用户完全
    ;   没有看到任何警告。这直接违背 Issue #201 的防护目的。
    ;
    ;   PRD §8.1 也明确要求「不能静默安装，至少装驱动这一步要用户知情」。
    ;   所以：静默模式一律拒绝，退出码 1（非 0 表示失败，脚本/部署工具能感知）。
    ;
    ; IfSilent 的用法：静默时跳转到指定 label。
    IfSilent 0 +2          ; 非静默 → 跳过下一行
    Goto refuse_silent

    ; ── USB 启动检测 ──
    ;
    ; 命中直接拒绝，不给用户绕过机会。
    ; 为什么放在最前面：如果机器是 USB 启动，装完就变砖，
    ; 用户连「卸载」都做不到（进不了系统）。所以必须在任何写操作之前拦截。
    SetOutPath "$PLUGINSDIR"
    File /oname=UsbBootGuard.ps1 "${SRCDIR}\UsbBootGuard.ps1"

    ; 调用检测脚本，拿退出码：
    ;   0 = 非 USB 启动，可以安装
    ;   1 = USB 启动，必须拒绝
    ;   2 = 检测失败，保守拒绝
    nsExec::ExecToStack 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\UsbBootGuard.ps1"'
    Pop $0          ; 退出码
    Pop $1          ; 输出（诊断明细）

    ; 把诊断信息打到安装日志（详细模式可见）
    DetailPrint "=== USB 启动检测 ==="
    DetailPrint "$1"

    ${If} $0 == "1"
        MessageBox MB_ICONSTOP|MB_OK \
            "安装已中止：检测到本系统运行在 USB 设备上。$\r$\n$\r$\n\
             Submixr 的虚拟音频功能依赖 usbip-win2 驱动。已知问题（Issue #201）：$\r$\n\
             在 Windows To Go / USB 启动的机器上安装该驱动，会在 USB root hub$\r$\n\
             残留过滤器，导致系统无法正常启动（变砖）。$\r$\n$\r$\n\
             为保护你的系统，安装程序已停止，未做任何修改。$\r$\n$\r$\n\
             如需在此机器使用 Submixr，请先在内置硬盘上安装 Windows。"
        Abort
    ${EndIf}

    ${If} $0 == "2"
        MessageBox MB_ICONSTOP|MB_OK \
            "安装已中止：无法判断本机是否从 USB 设备启动。$\r$\n$\r$\n\
             为避免 Issue #201（USB 启动机器装驱动后变砖），$\r$\n\
             检测失败时安装程序采取保守策略，拒绝安装。$\r$\n$\r$\n\
             可手动运行诊断确认：$\r$\n\
             powershell -ExecutionPolicy Bypass -File UsbBootGuard.ps1$\r$\n$\r$\n\
             若确认本机为内置硬盘启动，请联系支持。"
        Abort
    ${EndIf}

    DetailPrint "USB 启动检测通过（非 USB 启动），继续安装。"
    Goto done_oninit

    ; ── 静默模式拒绝分支 ──
    refuse_silent:
        ; 静默模式下无法弹窗让用户知情，也无法保证检测的交互确认，
        ; 因此一律拒绝。退出码用 1（非 0）。
        ; 静默模式下 MessageBox 也会被 /SD 吃掉，所以只 SetErrorLevel 不弹窗。
        SetErrorLevel 1
        Quit

    done_oninit:
FunctionEnd

; ============================================================================
;  ★ 第三方许可页（BSD-2 版权行，合规要求）
; ============================================================================
; 为什么单独一页：
;   我们内嵌分发了 usbip-win2 的驱动文件与 usbip.exe（BSD-2-Clause）。
;   BSD-2 要求分发时**保留版权声明**。把版权行放在安装过程中可见的位置，
;   比只塞进 THIRD_PARTY_NOTICES.md 更稳妥（用户不一定会读文件）。
;
;   同时这一页也用来澄清项目里最容易误解的一点：
;   "exe 未签名 ≠ 驱动无法加载" —— 否则用户会以为整个方案不可用。
Function LicensePageShow
    !insertmacro MUI_HEADER_TEXT "第三方组件与许可" \
        "本安装包包含 BSD-2-Clause 许可的第三方组件"

    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}

    ${NSD_CreateLabel} 0 0 100% 24u \
        "虚拟音频驱动来自 usbip-win2 项目（BSD-2-Clause 许可）。完整许可文本见安装后目录下的 THIRD_PARTY_NOTICES.md。"
    Pop $0

    ; ★ BSD-2 要求保留的版权行（逐字呈现，不改写）
    ${NSD_CreateLabel} 0 30u 100% 16u \
        "usbip-win2  Copyright (c) 2022-2026 Vadym Hrynchyshyn <vadimgrn@gmail.com>"
    Pop $0
    ${NSD_CreateLabel} 0 48u 100% 16u \
        "Virtual Cables  Copyright (c) 2026 Tarek Wasfy and AI"
    Pop $0

    ${NSD_CreateLabel} 0 72u 100% 40u \
        "上述组件以 BSD-2-Clause 许可分发，允许在保留版权声明的前提下再分发。$\r$\n\
         我们未修改任何驱动文件（驱动签名与文件哈希绑定，改动会导致签名失效）。"
    Pop $0

    ; ★ 澄清"未签名"这件事（最容易被误解）
    ${NSD_CreateLabel} 0 118u 100% 56u \
        "关于数字签名：$\r$\n\
         • Submixr 程序本体尚未签名，Windows SmartScreen 会提示（选择「仍要运行」即可）。$\r$\n\
         • 虚拟音频驱动由微软 WHQL 签名（Microsoft Windows Hardware Compatibility Publisher）。$\r$\n\
         • 程序本体未签名【不影响】驱动加载，两者完全独立。"
    Pop $0

    ${NSD_CreateLabel} 0 186u 100% 16u \
        "点击「下一步」表示你已了解上述信息。"
    Pop $0

    nsDialogs::Show
FunctionEnd

Function LicensePageLeave
    ; 无需额外校验
FunctionEnd

; ============================================================================
;  ★ 风险告知页（安装）
; ============================================================================
Function RiskNoticePageShow
    !insertmacro MUI_HEADER_TEXT "重要提示：USB 设备将短暂断开" \
        "请在继续前仔细阅读"

    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}

    ; 三行警告 —— 一字不改地呈现（硬要求）
    ${NSD_CreateLabel} 0 0 100% 40u "此步骤会重启所有 USB 3.0 Hub，所有 USB 设备会瞬间断开再重连。"
    Pop $0
    ${NSD_CreateLabel} 0 42u 100% 30u "请勿在游戏 / 通话 / 文件传输中安装。"
    Pop $0
    ${NSD_CreateLabel} 0 74u 100% 30u "建议先创建系统恢复点。"
    Pop $0

    ${NSD_CreateLabel} 0 112u 100% 56u \
        "具体影响：接在 USB 上的鼠标、键盘、外置声卡、U 盘、摄像头等设备会短暂失效后自动恢复。$\r$\n\
         正在进行的音频录制会中断，游戏可能掉线。$\r$\n$\r$\n\
         该行为来自 usbip-win2 驱动本身，只在安装/卸载驱动时发生一次。"
    Pop $0

    ; 用户必须主动勾选确认（不能默认勾上）
    ${NSD_CreateCheckbox} 0 176u 100% 24u "我已了解上述风险，并确认当前未在进行重要操作"
    Pop $RiskCheckbox
    ${NSD_SetState} $RiskCheckbox ${BST_UNCHECKED}

    ; 提供"现在创建恢复点"的入口（PRD 要求"建议创建恢复点"）
    ${NSD_CreateButton} 0 206u 120u 20u "为我创建系统恢复点"
    Pop $0
    ${NSD_OnClick} $0 CreateRestorePoint

    nsDialogs::Show
FunctionEnd

Function CreateRestorePoint
    DetailPrint "正在创建系统恢复点..."
    ; 用 PowerShell 调 SRClient（WMI SystemRestore）
    ; 注意：系统保护可能被关闭，失败不阻断安装，只提示。
    ;
    ; '$' 在 NSIS 里是变量前缀 —— PowerShell 的 $env:SystemDrive 必须写成
    ; $$env:SystemDrive 才能原样传递给 PowerShell，否则 NSIS 会报
    ; "unknown variable/constant env:SystemDrive"。
    nsExec::ExecToStack 'powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \
        "try { Enable-ComputerRestore -Drive $$env:SystemDrive -ErrorAction Stop; \
               Checkpoint-Computer -Description Submixr-Install -RestorePointType MODIFY_SETTINGS -ErrorAction Stop; \
               exit 0 } catch { exit 1 }"'
    Pop $0
    Pop $1
    ${If} $0 == "0"
        MessageBox MB_ICONINFORMATION|MB_OK "系统恢复点已创建。"
    ${Else}
        MessageBox MB_ICONEXCLAMATION|MB_OK \
            "创建系统恢复点失败（可能系统保护已关闭）。$\r$\n\
             这不影响安装继续，但建议你手动确认系统保护已开启后再装驱动。"
    ${EndIf}
FunctionEnd

Function RiskNoticePageLeave
    ${NSD_GetState} $RiskCheckbox $RiskChecked
    ${If} $RiskChecked != ${BST_CHECKED}
        MessageBox MB_ICONEXCLAMATION|MB_OK \
            "请先勾选确认框，表示你已了解 USB 设备会短暂断开的风险。"
        Abort
    ${EndIf}
FunctionEnd

; ============================================================================
;  安装组件
; ============================================================================
Section "Submixr 主程序（必需）" SecMain
    SectionIn RO

    ; perMachine 安装 → 快捷方式必须放到「所有用户」开始菜单。
    ; 不加这句，$SMPROGRAMS 默认指向当前用户（%APPDATA%\...\Start Menu），
    ; 结果：用管理员账号装完，其他用户看不到快捷方式（实测踩过）。
    SetShellVarContext all

    SetOutPath "$INSTDIR"
    ; 清理旧安装（升级场景）
    Delete "$INSTDIR\${APP_EXE}"

    File "${SRCDIR}\${APP_EXE}"
    File "/oname=Submixr-README.txt" "${SRCDIR}\README.txt"
    File "/oname=THIRD_PARTY_NOTICES.md" "${SRCDIR}\THIRD_PARTY_NOTICES.md"
    File "/oname=LICENSE.txt" "${SRCDIR}\LICENSE.txt"

    ; 卸载器
    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; 开始菜单
    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
    CreateShortCut "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe"

    ; 桌面快捷方式（可选，不强制）
    ; CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"

    ; 注册卸载信息（控制面板 → 程序和功能）
    ;
    ; ⚠️ 必须 SetRegView 64：
    ; NSIS 本体是 32 位程序，默认 HKLM\Software 写入会被 WOW64 重定向到
    ; Software\WOW6432Node\...。64 位 Windows 的「程序和功能」读的是
    ; 非重定向路径，结果就是**装了但在控制面板里看不到、无法卸载**。
    ; 实测第一版就踩了这个坑（卸载项落到了 WOW6432Node）。
    SetRegView 64
    WriteRegStr HKLM "${APP_REGKEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKLM "${APP_REGKEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKLM "${APP_REGKEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKLM "${APP_REGKEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "${APP_REGKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKLM "${APP_REGKEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
    WriteRegDWORD HKLM "${APP_REGKEY}" "NoModify" 1
    WriteRegDWORD HKLM "${APP_REGKEY}" "NoRepair" 1
    WriteRegDWORD HKLM "${APP_REGKEY}" "USBIP_INSTALLED" 0   ; 由驱动 Section 更新
SectionEnd

Section "虚拟音频支持（安装 usbip-win2 驱动）" SecDriver
    ; 说明：这里不再弹二次确认框。
    ;
    ; 为什么去掉（实测踩坑）：
    ;   之前这里有一个 MessageBox 让用户「再次确认」是否安装驱动，
    ;   但由此引入了两处复杂性：
    ;     a) 静默模式 (/S) 下 /SD 默认值会让流程走岔，退出码异常；
    ;     b) 用 Goto 跳过分支时，NSIS 的 Section 控制流容易出现
    ;        「跳过驱动」变成「继续装驱动」或整个 Section 异常退出。
    ;   而「用户已充分知情」这一要求在 **风险告知页** 已经硬性保证了：
    ;   那一页有复选框，不勾选就无法进入下一步（RiskNoticePageLeave 里 Abort）。
    ;   所以这里去掉重复弹窗，控制流变成纯线性，可靠性显著提高。
    SetRegView 64
    DetailPrint "正在安装虚拟音频驱动（最小文件集 + pnputil）..."

    ; ── 为什么不用 usbip-win2 官方安装器 ──
    ; 许可审计（alt-scout U1）指出官方安装器内可能打包 wxWidgets 等未审计组件。
    ; 我们只分发「驱动文件 + usbip.exe」这个最小集合（11 个文件 → 7 个），
    ; 用 pnputil 直接装 INF，完全避开安装器里的未审计第三方组件。
    ;
    ; 铁律：驱动文件一个字节都不能改（签名绑定哈希）。
    ; dist_stage 里的文件是从 DriverStore / Program Files 原样复制的，
    ; Install-Driver.ps1 安装前会用 SHA256SUMS.txt 核对哈希 + 验签名。
    SetOutPath "$PLUGINSDIR"
    ; ⚠️ 必须先建子目录：NSIS 的 File /oname=driver\xxx **不会**自动创建中间目录。
    ; 目录不存在时 File 命令失败，整个 Section 随之中断 —— 实测表现是
    ; 「主程序装好了、注册表也写了，但驱动 Section 静默跳过、USBIP_INSTALLED 恒为 0」。
    ; 这个坑很隐蔽，因为 makensis 编译期不报错，只在运行时失败。
    InitPluginsDir
    CreateDirectory "$PLUGINSDIR\driver"

    File /oname=Install-Driver.ps1 "${SRCDIR}\Install-Driver.ps1"
    ; SHA256SUMS.txt 在 stage 的 driver\ 子目录下；Install-Driver.ps1 默认从
    ; $PSScriptRoot\driver\ 读取，所以释放到 $PLUGINSDIR\driver\ 即可。
    File "/oname=driver\SHA256SUMS.txt"      "${SRCDIR}\driver\SHA256SUMS.txt"
    File "/oname=driver\usbip2_ude.sys"      "${SRCDIR}\driver\usbip2_ude.sys"
    File "/oname=driver\usbip2_ude.inf"      "${SRCDIR}\driver\usbip2_ude.inf"
    File "/oname=driver\usbip2_ude.cat"      "${SRCDIR}\driver\usbip2_ude.cat"
    File "/oname=driver\usbip2_filter.sys"   "${SRCDIR}\driver\usbip2_filter.sys"
    File "/oname=driver\usbip2_filter.inf"   "${SRCDIR}\driver\usbip2_filter.inf"
    File "/oname=driver\usbip2_filter.cat"   "${SRCDIR}\driver\usbip2_filter.cat"
    File "/oname=driver\usbip.exe"           "${SRCDIR}\driver\usbip.exe"

    ; ── 调用驱动安装脚本 ──
    ;
    ; ⚠️ 为什么用「退出码文件」而不是 nsExec::ExecToStack 的栈返回值：
    ;   实测发现 -- 脚本本身退出码是 0（手动跑正常），但 NSIS 里
    ;   `Pop $0` 拿到的不是脚本退出码，导致 USBIP_INSTALLED 被误写成 0，
    ;   进而让 UI 永远认为「驱动未安装」而错误降级。
    ;   根因是 nsExec 对 powershell.exe 的输出/退出码传递不可靠
    ;   （PowerShell 会包一层，且输出过大时栈会截断）。
    ;
    ;   改为：脚本把退出码写进 $PLUGINSDIR\driver-exit.txt，
    ;   安装器读文件判定 —— 这条路径不经过 nsExec 的栈，可靠得多。
    ;   Install-Driver.ps1 结束时总会写这个文件（成功/失败都写）。
    Delete "$PLUGINSDIR\driver-exit.txt"

    nsExec::ExecToStack 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\Install-Driver.ps1" -DriverDir "$PLUGINSDIR\driver" -ExitCodeFile "$PLUGINSDIR\driver-exit.txt"'
    Pop $0
    Pop $1
    DetailPrint "$1"

    ; 读退出码文件。
    ; 文件内容是 "0\r\n" 这种带行尾的字符串，用 INT 比较可以自动忽略
    ; 非数字部分（NSIS 的 IntCmp 会把字符串按前导整数解析），
    ; 因此不需要手工剥离 CR/LF，逻辑更简单、更不容易碰坏栈。
    StrCpy $R1 "-1"
    ${If} ${FileExists} "$PLUGINSDIR\driver-exit.txt"
        FileOpen $R0 "$PLUGINSDIR\driver-exit.txt" r
        FileRead $R0 $R1
        FileClose $R0
        DetailPrint "驱动安装脚本退出码（来自文件）：$R1"
    ${Else}
        StrCpy $R1 $0
        DetailPrint "驱动安装脚本退出码（来自 nsExec）：$R1"
    ${EndIf}

    ; ⚠️ 必须用单等号 `=`（IntCmp），**不能**用双等号 `==`（StrCmp）。
    ;
    ; # 这不是风格问题，是 2026-11-21 真机查出来的第 4 层缺陷
    ;
    ; 本段注释在旧版里就写着"用 IntCmp 做数值比较"，但下面两行代码写的是
    ; `${If} $R1 == "0"` —— 而 LogicLib.nsh 里：
    ;     !macro _== ... StrCmp `${_a}` `${_b}` ...    ; 字符串比较
    ;     !macro _=  ... IntCmp `${_a}` `${_b}` ...    ; 数值比较
    ; 即 `==` 是 StrCmp，与注释声称的 IntCmp 相反。
    ;
    ; 后果：`$R1` 来自 `FileRead`，内容是 `"0\r\n"`（带行尾），
    ; 与 `"0"` 字符串比较**不相等** → 永远落进 ${Else} 的"未成功完成"分支
    ; → `USBIP_INSTALLED` 写不进去（保持 0）→ 桌面端判定 DriverMissing
    ; → 用户装完看不到虚拟声卡。
    ;
    ; 最小复现（用真实字节 30 0D 0A 的退出码文件，同一份输入）：
    ;     A) ${If} $R1 == "0"   → NOT MATCHED   ← 旧代码
    ;     B) ${If} $R1 =  "0"   → MATCHED       ← 现在
    ;
    ; 这是"注释里写了 ≠ 代码里做了"（铁律 17）的又一个实例：
    ; 注释正确描述了做法，代码却没那样做，而且因为注释看起来对，
    ; 三层排查都没人怀疑到这一行。
    ;
    ; 注意：$R1 从**文件**读，带 CR/LF，必须用 IntCmp 自动忽略行尾；
    ; 而本文件其它地方（如恢复点检查）的 `$0 == "0"` 是 `nsExec::Pop`
    ; 拿到的**纯数字无行尾**，那里用 StrCmp 是正确的，不要一起改。
    ${If} $R1 = "0"
        WriteRegDWORD HKLM "${APP_REGKEY}" "USBIP_INSTALLED" 1
        DetailPrint "驱动安装成功（USB 设备应已自动重连）。"
    ${ElseIf} $R1 = "2"
        MessageBox MB_ICONEXCLAMATION|MB_OK \
            "驱动安装需要管理员权限，但当前进程未获得。$\r$\n$\r$\n\
             Submixr 主程序已安装，但「同音源多设备输出」与「虚拟麦克风降噪」不可用。$\r$\n\
             请以管理员身份重新运行本安装程序，或手动执行：$\r$\n\
             powershell -ExecutionPolicy Bypass -File Install-Driver.ps1"
    ${Else}
        MessageBox MB_ICONEXCLAMATION|MB_OK \
            "驱动安装未成功完成（退出码 $R1）。$\r$\n$\r$\n\
             Submixr 主程序已安装，但「同音源多设备输出」与「虚拟麦克风降噪」不可用。$\r$\n\
             可在装好驱动后重新运行本安装程序。"
    ${EndIf}

SectionEnd

; 组件描述（鼠标悬停提示）
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} \
        "Submixr 桌面程序本体。必需。约 8 MB。"
    !insertmacro MUI_DESCRIPTION_TEXT ${SecDriver} \
        "安装 usbip-win2 虚拟 USB 设备驱动，用于生成虚拟声卡。$\r$\n\
         ⚠ 安装/卸载时会重启所有 USB 3.0 Hub，USB 设备会瞬断。$\r$\n\
         不装也能用：单应用音量、路由、EQ 可用；多设备同播与虚拟麦克风不可用。"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; ============================================================================
;  .onInstSuccess —— 首次启动提示
; ============================================================================
Function .onInstSuccess
    ; 不自动启动（避免安装器结束后立刻弹窗打扰）
    MessageBox MB_ICONINFORMATION|MB_YESNO \
        "Submixr 安装完成。$\r$\n$\r$\n\
         首次启动会自动创建 2 条虚拟音频线缆（可在设置中修改，最多 30 条）。$\r$\n\
         程序以托盘常驻方式运行，可设开机自启。$\r$\n$\r$\n\
         是否现在启动 Submixr？" \
        /SD IDNO IDYES launch_now IDNO end_launch
    launch_now:
        Exec '"$INSTDIR\${APP_EXE}"'
    end_launch:
FunctionEnd

; ============================================================================
;  卸载
; ============================================================================
Function un.onInit
    ; 卸载同样会重启 USB Hub → 必须警告
    SetOutPath "$PLUGINSDIR"
FunctionEnd

Function un.RiskNoticePageShow
    !insertmacro MUI_HEADER_TEXT "重要提示：卸载也会让 USB 设备短暂断开" \
        "请在继续前仔细阅读"

    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}

    ${NSD_CreateLabel} 0 0 100% 40u "如果你选择一并卸载虚拟音频驱动，此步骤会重启所有 USB 3.0 Hub，所有 USB 设备会瞬间断开再重连。"
    Pop $0
    ${NSD_CreateLabel} 0 44u 100% 30u "请勿在游戏 / 通话 / 文件传输中卸载。"
    Pop $0
    ${NSD_CreateLabel} 0 76u 100% 30u "建议先创建系统恢复点。"
    Pop $0

    ${NSD_CreateLabel} 0 116u 100% 40u \
        "仅卸载 Submixr 主程序、保留驱动时，不会触发 USB 瞬断。"
    Pop $0

    ; 卸载时询问是否连带卸载驱动
    ${NSD_CreateCheckbox} 0 164u 100% 24u "同时卸载 usbip-win2 虚拟音频驱动（会触发 USB 瞬断）"
    Pop $RiskCheckbox
    ${NSD_SetState} $RiskCheckbox ${BST_UNCHECKED}

    nsDialogs::Show
FunctionEnd

Function un.RiskNoticePageLeave
    ${NSD_GetState} $RiskCheckbox $RiskChecked
FunctionEnd

Section "Uninstall"
    ; 与安装段一致：必须切到 64 位视图，否则删不到安装时写的卸载项。
    SetRegView 64
    ; 与安装段一致：快捷方式在「所有用户」开始菜单，否则删不掉。
    SetShellVarContext all

    ; 结束正在运行的进程
    ExecWait 'taskkill /IM "${APP_EXE}" /F'

    ; 可选：卸载驱动
    ${If} $RiskChecked == ${BST_CHECKED}
        MessageBox MB_ICONEXCLAMATION|MB_YESNO \
            "即将卸载 usbip-win2 驱动。$\r$\n$\r$\n\
             此步骤会重启所有 USB 3.0 Hub，所有 USB 设备会瞬间断开再重连。$\r$\n$\r$\n\
             确认继续？" \
            /SD IDNO IDYES driver_uninstall IDNO skip_driver
        driver_uninstall:
            DetailPrint "正在卸载 usbip-win2 驱动..."
            ; usbip-win2 的正规卸载入口（注册表 UninstallString）
            ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\usbip-win2" "UninstallString"
            ${If} $0 == ""
                DetailPrint "未找到 usbip-win2 卸载入口，跳过。"
                MessageBox MB_ICONINFORMATION|MB_OK \
                    "未检测到已安装的 usbip-win2 驱动，跳过驱动卸载。"
            ${Else}
                ExecWait '$0' $1
                DetailPrint "驱动卸载退出码：$1"
            ${EndIf}
            Goto driver_done
        skip_driver:
            DetailPrint "用户选择保留驱动。"
        driver_done:
    ${EndIf}

    ; 删除程序文件
    Delete "$INSTDIR\${APP_EXE}"
    Delete "$INSTDIR\Submixr-README.txt"
    Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
    Delete "$INSTDIR\LICENSE.txt"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"

    ; 快捷方式
    Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
    Delete "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk"
    RMDir "$SMPROGRAMS\${APP_NAME}"

    ; 配置与虚拟线缆状态（保留用户设置？PRD 未明确，这里询问）
    MessageBox MB_ICONQUESTION|MB_YESNO \
        "是否同时删除 Submixr 的用户配置（虚拟线缆设置、路由规则、EQ 预设）？" \
        /SD IDNO IDYES purge_config IDNO keep_config
    purge_config:
        RMDir /r "$APPDATA\Submixr"
        RMDir /r "$LOCALAPPDATA\Submixr"
        DetailPrint "已删除用户配置。"
    keep_config:
        DetailPrint "已保留用户配置。"

    ; 注册表
    DeleteRegKey HKLM "${APP_REGKEY}"
SectionEnd
