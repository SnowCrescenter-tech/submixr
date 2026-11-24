//! Windows 原生 DWM 材质设置（Mica / Acrylic / BlurBehind）、单层原生圆角与系统版本探测。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tauri::WebviewWindow;

use crate::runtime_util::lock_unpoison;

/// 窗口原生背景材质偏好。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    /// 纯净无模糊背景（例如安装向导 SVG 背景）。
    None,
    /// Win11 原生云母 Mica（仅采样桌面壁纸，拖动满帧）。
    Mica,
    /// 亚克力 / 轻量模糊（适合紧凑固定托盘浮窗）。
    Acrylic,
}

/// 窗口原生装饰与材质状态（透传给前端决定是否让位 Win11 原生圆角与取消 CSS 双重模糊）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WindowFrameInfoDto {
    /// 是否启用了 Windows 11 原生 DWM 圆角。
    pub native_rounded: bool,
    /// 是否已开启系统 DWM 原生材质模糊。
    pub native_backdrop: bool,
    /// 当前材质策略标识：`"win11_mica"` | `"win11_acrylic"` | `"win10_blur"` | `"solid_round"` | `"solid"`。
    pub backdrop: String,
    /// 检测到的真实 Windows Build 号（如 22631 / 26100）。
    pub os_build: u32,
}

/// 纯策略函数：根据 Windows Build 号与目标材质决定 `(mode, native_rounded, native_backdrop)`。
#[must_use]
pub fn resolve_backdrop_strategy(build: u32, kind: BackdropKind) -> (&'static str, bool, bool) {
    let native_rounded = build >= 22_000;
    match kind {
        BackdropKind::None => (
            if native_rounded { "solid_round" } else { "solid" },
            native_rounded,
            false,
        ),
        BackdropKind::Mica => {
            if build >= 22_621 {
                ("win11_mica", true, true)
            } else if native_rounded {
                ("solid_round", true, false)
            } else {
                ("solid", false, false)
            }
        }
        BackdropKind::Acrylic => {
            if build >= 22_621 {
                ("win11_acrylic", true, true)
            } else if build >= 17_763 {
                ("win10_blur", native_rounded, true)
            } else if native_rounded {
                ("solid_round", true, false)
            } else {
                ("solid", false, false)
            }
        }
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

/// Windows 10/11 旧版降级路径：使用单 pass 轻量 `ACCENT_ENABLE_BLURBEHIND`。
#[cfg(windows)]
fn apply_legacy_blur_behind(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use std::ffi::c_void;
    use windows::core::{s, w};
    use windows::Win32::Foundation::HWND;

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    type SetWindowCompositionAttribFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_BLURBEHIND: u32 = 3;

    // SAFETY: 结构体内存布局匹配未文档化 User32 合成属性接口，生命周期覆盖调用。
    unsafe {
        let Some(sym) =
            load_system32_proc(w!("user32.dll"), s!("SetWindowCompositionAttribute"))
        else {
            return false;
        };
        let func: SetWindowCompositionAttribFn = std::mem::transmute(sym);
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_BLURBEHIND,
            accent_flags: 2,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        func(hwnd, &mut data) != 0
    }
}

#[cfg(windows)]
fn backdrop_cache(
) -> &'static Mutex<HashMap<isize, (BackdropKind, bool, WindowFrameInfoDto)>> {
    static CACHE: OnceLock<Mutex<HashMap<isize, (BackdropKind, bool, WindowFrameInfoDto)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 为指定窗口配置原生 DWM 材质与 Windows 11 单一原生圆角（内置 HWND 级去重缓存）。
pub fn apply_window_backdrop(
    w: &WebviewWindow,
    kind: BackdropKind,
    is_dark: bool,
) -> WindowFrameInfoDto {
    let build = windows_build_number();
    let (strategy, native_rounded, mut final_native_backdrop) =
        resolve_backdrop_strategy(build, kind);
    let mut final_mode = strategy.to_string();

    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        let hwnd_key = hwnd.0 as isize;
        if let Some((prev_kind, prev_dark, prev_dto)) =
            lock_unpoison(backdrop_cache()).get(&hwnd_key)
        {
            if *prev_kind == kind && *prev_dark == is_dark {
                return prev_dto.clone();
            }
        }

        use windows::Win32::Foundation::FALSE;
        use windows::Win32::Graphics::Dwm::{
            DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
            DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWM_BB_ENABLE, DWM_BLURBEHIND,
            DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW, DWMSBT_NONE,
            DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND,
        };
        use windows::Win32::UI::Controls::MARGINS;
        use windows_core::BOOL;

        let solid_fallback = || {
            if native_rounded {
                "solid_round".to_string()
            } else {
                "solid".to_string()
            }
        };

        // SAFETY: 对合法窗口句柄应用标准 DWM 属性设置。
        unsafe {
            let dark_val = BOOL::from(is_dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );

            if native_rounded {
                let corner_pref = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&corner_pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                    std::mem::size_of_val(&corner_pref) as u32,
                );
                let _ = w.eval("document.documentElement.dataset.nativeFrame='true';");
            }

            if final_native_backdrop && build >= 22_621 {
                let bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE,
                    fEnable: FALSE,
                    ..Default::default()
                };
                let _ = DwmEnableBlurBehindWindow(hwnd, &bb);

                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

                match kind {
                    BackdropKind::Mica => {
                        let backdrop_type = DWMSBT_MAINWINDOW;
                        if let Err(e) = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                            std::mem::size_of_val(&backdrop_type) as u32,
                        ) {
                            crate::debug_log::warn(
                                "dwm",
                                format!("DWMWA_SYSTEMBACKDROP_TYPE(Mica) 失败（build={build}）：{e}"),
                            );
                            final_native_backdrop = false;
                            final_mode = solid_fallback();
                        }
                    }
                    BackdropKind::Acrylic => {
                        let backdrop_type = DWMSBT_TRANSIENTWINDOW;
                        if let Err(e) = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_SYSTEMBACKDROP_TYPE,
                            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                            std::mem::size_of_val(&backdrop_type) as u32,
                        ) {
                            crate::debug_log::warn(
                                "dwm",
                                format!("DWMWA_SYSTEMBACKDROP_TYPE(Acrylic) 失败（build={build}）：{e}，降级 BlurBehind"),
                            );
                            if apply_legacy_blur_behind(hwnd) {
                                final_mode = "win10_blur".to_string();
                            } else {
                                final_native_backdrop = false;
                                final_mode = solid_fallback();
                            }
                        }
                    }
                    BackdropKind::None => {}
                }
            } else if final_native_backdrop && matches!(kind, BackdropKind::Acrylic) {
                if !apply_legacy_blur_behind(hwnd) {
                    final_native_backdrop = false;
                    final_mode = solid_fallback();
                }
            } else if build >= 22_621 {
                let backdrop_none = DWMSBT_NONE;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&backdrop_none as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                    std::mem::size_of_val(&backdrop_none) as u32,
                );
            }
        }
        let _ = w.eval(format!(
            "document.documentElement.dataset.nativeBackdrop='{}';",
            if final_native_backdrop { "true" } else { "false" }
        ));

        let info = WindowFrameInfoDto {
            native_rounded,
            native_backdrop: final_native_backdrop,
            backdrop: final_mode.clone(),
            os_build: build,
        };
        lock_unpoison(backdrop_cache()).insert(hwnd_key, (kind, is_dark, info.clone()));

        crate::debug_log::info(
            "dwm",
            format!(
                "窗口={} os_build={} kind={:?} is_dark={} native_rounded={} native_backdrop={} mode={}",
                w.label(),
                build,
                kind,
                is_dark,
                native_rounded,
                final_native_backdrop,
                final_mode
            ),
        );
        return info;
    }

    WindowFrameInfoDto {
        native_rounded,
        native_backdrop: final_native_backdrop,
        backdrop: final_mode,
        os_build: build,
    }
}
