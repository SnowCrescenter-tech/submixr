//! Windows 无边框纯实底窗口框设置、单层硬件圆角与系统版本探测。

use std::sync::OnceLock;

use serde::Serialize;
use tauri::WebviewWindow;

/// 窗口原生背景材质偏好（保留枚举兼容既有签名，统一渲染为纯实底）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    /// 纯净无模糊实底背景。
    None,
    /// 保留变体名以兼容旧调用点，实际统一走纯实底策略。
    Mica,
    /// 保留变体名以兼容旧调用点，实际统一走纯实底策略。
    Acrylic,
}

/// 窗口原生装饰与圆角状态（透传给前端决定是否取消外边框）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WindowFrameInfoDto {
    /// 是否启用了 Windows 11 原生 DWM 圆角。
    pub native_rounded: bool,
    /// 是否开启系统 DWM 原生材质模糊（方案 A 统一关闭，恒为 false）。
    pub native_backdrop: bool,
    /// 当前材质策略标识：`"solid_round"` | `"solid"`。
    pub backdrop: String,
    /// 检测到的真实 Windows Build 号（如 22631 / 26100）。
    pub os_build: u32,
}

/// 判断当前 Windows Build 是否需要由前端透明合成提供软件圆角（仅 Windows 10）。
#[must_use]
pub const fn needs_software_rounded_window(build: u32) -> bool {
    build > 0 && build < 22_000
}

/// 纯策略函数：根据 Windows Build 号决定 `(mode, native_rounded, native_backdrop)`。
#[must_use]
pub fn resolve_backdrop_strategy(build: u32, _kind: BackdropKind) -> (&'static str, bool, bool) {
    let native_rounded = build >= 22_000;
    if native_rounded {
        ("solid_round", true, false)
    } else {
        ("solid", false, false)
    }
}

/// 从 `System32` 目录安全加载系统动态库中的符号地址（防 DLL 搜索路径劫持）。
#[cfg(windows)]
unsafe fn load_system32_proc(
    dll: windows::core::PCWSTR,
    sym: windows::core::PCSTR,
) -> Option<unsafe extern "system" fn() -> isize> {
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    let lib = LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
    GetProcAddress(lib, sym)
}

/// 通过 `ntdll!RtlGetVersion` 读取不被兼容模式伪造的真实 Windows Build 号。
#[cfg(windows)]
#[must_use]
pub fn windows_build_number() -> u32 {
    static BUILD_CACHE: OnceLock<u32> = OnceLock::new();
    *BUILD_CACHE.get_or_init(|| {
        use windows::core::{s, w};

        #[repr(C)]
        struct RtlOsVersionInfoW {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
        }

        type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;

        // SAFETY: `RtlGetVersion` 来自系统 `ntdll.dll`，结构体大小字段严格匹配。
        unsafe {
            let Some(sym) = load_system32_proc(w!("ntdll.dll"), s!("RtlGetVersion")) else {
                return 0;
            };
            let func: RtlGetVersionFn = std::mem::transmute(sym);
            let mut info: RtlOsVersionInfoW = std::mem::zeroed();
            info.dw_os_version_info_size = std::mem::size_of::<RtlOsVersionInfoW>() as u32;
            if func(&mut info) == 0 {
                info.dw_build_number
            } else {
                0
            }
        }
    })
}

/// 返回真实 Windows Build 号（非 Windows 占位返回 0）。
#[cfg(not(windows))]
#[must_use]
pub fn windows_build_number() -> u32 {
    0
}

/// 返回当前系统原生窗口框能力摘要。
#[must_use]
pub fn current_frame_info(kind: BackdropKind) -> WindowFrameInfoDto {
    let build = windows_build_number();
    let (mode, native_rounded, native_backdrop) = resolve_backdrop_strategy(build, kind);
    WindowFrameInfoDto {
        native_rounded,
        native_backdrop,
        backdrop: mode.to_string(),
        os_build: build,
    }
}

/// 将 RGB 分量编码为 Win32 `COLORREF` (`0x00BBGGRR`) 整数。
#[must_use]
pub const fn colorref_rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// 根据深浅色主题返回与界面谐调的 Win11 DWM 1px 圆角边框色 (`COLORREF`)。
#[must_use]
pub const fn dwm_border_color_for_theme(is_dark: bool) -> u32 {
    if is_dark {
        colorref_rgb(44, 52, 66)
    } else {
        colorref_rgb(203, 212, 224)
    }
}

/// 为指定窗口配置纯实底主题与 Windows 11 硬件圆角（含 1px 主题描边与底部 1px 帧阴影激活，不使用 `-1` 全客户区扩展或模糊）。
pub fn apply_window_backdrop(
    w: &WebviewWindow,
    kind: BackdropKind,
    is_dark: bool,
) -> WindowFrameInfoDto {
    let build = windows_build_number();
    let (strategy, mut native_rounded, native_backdrop) =
        resolve_backdrop_strategy(build, kind);
    let mut final_mode = strategy.to_string();

    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        use windows::Win32::Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMNCRP_DISABLED,
            DWMWA_BORDER_COLOR, DWMWA_NCRENDERING_POLICY, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWM_WINDOW_CORNER_PREFERENCE,
        };
        use windows::Win32::UI::Controls::MARGINS;
        use windows_core::BOOL;

        // SAFETY: 对合法窗口句柄应用沉浸深浅色、硬件圆角、柔和描边及底部 1px 阴影激活边距。
        unsafe {
            let dark_val = BOOL::from(is_dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );

            // Win10 的工作区仍需 WS_THICKFRAME 响应缩放。仅禁止 DWM 绘制非客户区，
            // 避免窗口重获焦点或主题变更时在软件圆角外重新绘制系统边框。
            if needs_software_rounded_window(build) {
                let policy = DWMNCRP_DISABLED;
                if let Err(e) = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_NCRENDERING_POLICY,
                    std::ptr::from_ref(&policy).cast(),
                    std::mem::size_of_val(&policy) as u32,
                ) {
                    crate::debug_log::warn(
                        "dwm",
                        format!(
                            "禁用原生边框绘制失败，窗口={} build={build}：{e}",
                            w.label()
                        ),
                    );
                }
            }

            if native_rounded {
                let corner_pref = DWMWCP_ROUND;
                if let Err(e) = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&corner_pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                    std::mem::size_of_val(&corner_pref) as u32,
                ) {
                    crate::debug_log::warn(
                        "dwm",
                        format!("设置原生圆角失败（build={build}）：{e}，降级为纯直角实底"),
                    );
                    native_rounded = false;
                    final_mode = "solid".to_string();
                } else {
                    let border_color = dwm_border_color_for_theme(is_dark);
                    let _ = DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_BORDER_COLOR,
                        (&border_color as *const u32).cast(),
                        std::mem::size_of::<u32>() as u32,
                    );
                    // 仅底部扩展 1px 以激活 Win11 DWM 原生柔和阴影与圆角合成，绝不传入 -1 避免整窗透明重影
                    let margins = MARGINS {
                        cxLeftWidth: 0,
                        cxRightWidth: 0,
                        cyTopHeight: 0,
                        cyBottomHeight: 1,
                    };
                    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
                }
            }
        }

        let _ = w.eval(format!(
            "document.documentElement.dataset.nativeFrame='{}';\
             document.documentElement.dataset.nativeBackdrop='false';",
            if native_rounded { "true" } else { "false" }
        ));

        let info = WindowFrameInfoDto {
            native_rounded,
            native_backdrop,
            backdrop: final_mode.clone(),
            os_build: build,
        };

        crate::debug_log::info(
            "dwm",
            format!(
                "窗口={} os_build={} is_dark={} native_rounded={} native_backdrop={} mode={}",
                w.label(),
                build,
                is_dark,
                native_rounded,
                native_backdrop,
                final_mode
            ),
        );
        return info;
    }

    WindowFrameInfoDto {
        native_rounded,
        native_backdrop,
        backdrop: final_mode,
        os_build: build,
    }
}

/// 在窗口 `show()` 之后重新确认 Win11 `DWMWCP_ROUND` 与 1px 阴影边距，防止隐藏创建或首次 `SWP_FRAMECHANGED` 导致圆角丢失。
pub fn refresh_window_corners(w: &WebviewWindow) {
    let build = windows_build_number();
    if build < 22_000 {
        return;
    }
    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        use windows::Win32::Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWM_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        };
        use windows::Win32::UI::Controls::MARGINS;

        // SAFETY: 窗口句柄有效时幂等补写 Win11 圆角偏好与底部 1px 帧阴影激活边距。
        unsafe {
            let corner_pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner_pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                std::mem::size_of_val(&corner_pref) as u32,
            );
            let margins = MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
    }
}
