//! 无边框 Win32 窗口样式守卫与非客户区子类化处理（消除 Win10 标题栏重影）。

use tauri::WebviewWindow;

use super::dwm_backdrop::windows_build_number;

/// 无边框窗口角色，用于区分不同 Windows 版本应剥离的样式掩码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRole {
    /// 托盘紧凑弹出面板（固定不可缩放）。
    Popover,
    /// 独立可调节大小工作区（Win10 保留缩放与最小化；Win11 保留完整框架支持 Mica/Snap）。
    Workspace,
    /// 自制安装与卸载向导窗口。
    Installer,
}

pub(super) const WS_CAPTION_BIT: u32 = 0x00C0_0000;
pub(super) const WS_SYSMENU_BIT: u32 = 0x0008_0000;
pub(super) const WS_THICKFRAME_BIT: u32 = 0x0004_0000;
pub(super) const WS_MINIMIZEBOX_BIT: u32 = 0x0002_0000;
pub(super) const WS_MAXIMIZEBOX_BIT: u32 = 0x0001_0000;

#[cfg(windows)]
const _: () = {
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };
    assert!(WS_CAPTION_BIT == WS_CAPTION.0);
    assert!(WS_SYSMENU_BIT == WS_SYSMENU.0);
    assert!(WS_THICKFRAME_BIT == WS_THICKFRAME.0);
    assert!(WS_MINIMIZEBOX_BIT == WS_MINIMIZEBOX.0);
    assert!(WS_MAXIMIZEBOX_BIT == WS_MAXIMIZEBOX.0);
};

/// 纯策略函数：根据真实 OS Build 与窗口角色计算必须从 `GWL_STYLE` 剥离并封锁的样式掩码。
#[must_use]
pub const fn frameless_strip_style_mask(build: u32, role: WindowRole) -> u32 {
    if build < 22_000 {
        match role {
            WindowRole::Popover => {
                WS_CAPTION_BIT
                    | WS_SYSMENU_BIT
                    | WS_MINIMIZEBOX_BIT
                    | WS_MAXIMIZEBOX_BIT
                    | WS_THICKFRAME_BIT
            }
            WindowRole::Workspace => WS_CAPTION_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT,
            WindowRole::Installer => {
                WS_CAPTION_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT | WS_THICKFRAME_BIT
            }
        }
    } else {
        match role {
            WindowRole::Popover => {
                WS_CAPTION_BIT
                    | WS_SYSMENU_BIT
                    | WS_MINIMIZEBOX_BIT
                    | WS_MAXIMIZEBOX_BIT
                    | WS_THICKFRAME_BIT
            }
            WindowRole::Installer => {
                WS_CAPTION_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT | WS_THICKFRAME_BIT
            }
            // Win11 工作窗保留系统标题样式位以支持 Mica、原生圆角与 Snap，非客户区由子类屏蔽重绘
            WindowRole::Workspace => 0,
        }
    }
}

#[cfg(windows)]
const FRAMELESS_SUBCLASS_ID: usize = 0x5355_424D;

#[cfg(windows)]
unsafe extern "system" fn frameless_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LPARAM, LRESULT};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT, WM_STYLECHANGING,
    };

    match umsg {
        WM_STYLECHANGING => {
            if (wparam.0 as isize) == (GWL_STYLE.0 as isize) && dwrefdata != 0 && lparam.0 != 0 {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                ss.styleNew &= !(dwrefdata as u32);
            }
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        WM_NCPAINT => LRESULT(0),
        WM_NCACTIVATE => DefSubclassProc(hwnd, WM_NCACTIVATE, wparam, LPARAM(-1)),
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(frameless_subclass_proc), uidsubclass);
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, umsg, wparam, lparam),
    }
}

/// 为无边框窗口安装 Win32 子类守卫并立刻剥离残留 `WS_CAPTION` / `WS_SYSMENU`。
pub fn install_frameless_chrome_guard(w: &WebviewWindow, role: WindowRole) {
    let build = windows_build_number();
    let strip_mask = frameless_strip_style_mask(build, role);

    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        use windows::Win32::UI::Shell::SetWindowSubclass;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        };

        // SAFETY: 在已创建窗口句柄上幂等更新固定 subclass ID 并清理非客户区样式位。
        unsafe {
            let ok = SetWindowSubclass(
                hwnd,
                Some(frameless_subclass_proc),
                FRAMELESS_SUBCLASS_ID,
                strip_mask as usize,
            );
            if !ok.as_bool() {
                crate::debug_log::warn(
                    "dwm",
                    format!("安装无边框子类守卫失败：窗口={} role={role:?}", w.label()),
                );
            }
            if strip_mask != 0 {
                let cur = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let next = cur & !((strip_mask as u32) as isize);
                if next != cur {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, next);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOZORDER
                            | SWP_NOACTIVATE
                            | SWP_FRAMECHANGED,
                    );
                }
            }
        }
        crate::debug_log::debug(
            "dwm",
            format!(
                "已挂载无边框样式守卫：窗口={} os_build={} role={role:?} strip=0x{strip_mask:08X}",
                w.label(),
                build
            ),
        );
    }
}
