; ============================================================================
;  Submixr 自提取加载器（NSIS 瘦壳封装）
; ============================================================================
;  构建： makensis /DVERSION=0.1.0 /DARCH=x64 /DSRCDIR=dist_stage /DOUTFILE=..\out\Submixr-0.1.0-x64-setup.exe submixr.nsi
;
;  职责边界：
;    1. 提权（RequestExecutionLevel admin）与高 DPI 声明（ManifestDPIAware true）
;    2. 严格拦截任何静默参数（/S、/s、/silent、/quiet），返回退出码 1
;       原因：安装/卸载虚拟音频驱动会瞬断所有 USB 设备，且需在 USB 启动盘上阻止安装，
;       必须确保用户亲眼看到风险警告并勾选确认，绝不允许静默绕过。
;    3. 预检 64 位系统与 Edge WebView2 运行时可用性
;    4. 无窗口静默将 dist_stage 释放至临时目录 $PLUGINSDIR\stage
;    5. 拉起自制现代向导：
;       `submixr-desktop.exe --setup-stage "$PLUGINSDIR\stage" --version "${VERSION}"`
;       卸载同样不依赖老旧 Uninstall.exe，而由注册表注册 `--uninstall-mode` 直接启动现代向导。
; ============================================================================

Unicode true
SetCompressor /SOLID lzma
ManifestDPIAware true

!ifndef VERSION
    !error "必须通过 /DVERSION=X.Y.Z 传入版本号，请通过 installer\build-installer.ps1 构建"
!endif
!ifndef ARCH
    !define ARCH "x64"
!endif
!ifndef SRCDIR
    !define SRCDIR "dist_stage"
!endif
!ifndef OUTFILE
    !define OUTFILE "..\out\Submixr-${VERSION}-${ARCH}-setup.exe"
!endif

!define APP_NAME "Submixr"

Name "${APP_NAME} ${VERSION}"
OutFile "${OUTFILE}"
Icon "assets\icon.ico"
RequestExecutionLevel admin
ShowInstDetails nevershow
AutoCloseWindow true

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME} 安装程序"
VIAddVersionKey "CompanyName" "Submixr"
VIAddVersionKey "FileDescription" "Submixr 多路音频分流与智能降噪安装向导"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Submixr"

!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

; 只使用极简隐藏进度区，真正的 GUI 全交由 submixr-desktop.exe --setup-stage 渲染
Page instfiles

Function .onInit
    ; ── 1. 静默参数拦截（必须在调用 SetSilent silent 之前执行）──
    ; NSIS 会在 .onInit 前把 /S 剥离并置位 IfSilent；其余别名通过 GetOptions 检查。
    IfSilent 0 +3
        SetErrorLevel 1
        Quit

    ${GetParameters} $R0
    ClearErrors
    ${GetOptions} $R0 "/S" $R1
    ${IfNot} ${Errors}
        SetErrorLevel 1
        Quit
    ${EndIf}

    ClearErrors
    ${GetOptions} $R0 "/silent" $R1
    ${IfNot} ${Errors}
        SetErrorLevel 1
        Quit
    ${EndIf}

    ClearErrors
    ${GetOptions} $R0 "/quiet" $R1
    ${IfNot} ${Errors}
        SetErrorLevel 1
        Quit
    ${EndIf}

    ; ── 2. 架构与系统要求检查 ──
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP|MB_OK "Submixr 仅支持 64 位（x64）Windows 10 / 11 系统。"
        SetErrorLevel 2
        Quit
    ${EndIf}

    ; ── 3. Edge WebView2 运行时检查 ──
    StrCpy $0 ""
    SetRegView 64
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 == ""
        ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${EndIf}
    ${If} $0 == ""
        SetRegView 32
        ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${EndIf}
    ${If} $0 == ""
        ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${EndIf}
    SetRegView 64

    ${If} $0 == ""
        MessageBox MB_ICONEXCLAMATION|MB_YESNO \
            "未检测到 Microsoft Edge WebView2 运行时，现代安装向导无法加载。$\r$\n$\r$\n是否立即打开微软官方下载页获取 WebView2 运行时？" \
            IDYES open_wv2 IDNO abort_wv2
        open_wv2:
            ExecShell "open" "https://developer.microsoft.com/en-us/microsoft-edge/webview2/"
        abort_wv2:
            SetErrorLevel 2
            Quit
    ${EndIf}

    ; ── 4. 隐藏老式灰色 NSIS 解压框，由现代向导接管全部界面 ──
    InitPluginsDir
    SetSilent silent
FunctionEnd

Section "Bootstrap"
    SetOutPath "$PLUGINSDIR\stage"
    File /r "${SRCDIR}\*.*"

    ExecWait '"$PLUGINSDIR\stage\submixr-desktop.exe" --setup-stage "$PLUGINSDIR\stage" --version "${VERSION}"' $0
    SetErrorLevel $0
SectionEnd
