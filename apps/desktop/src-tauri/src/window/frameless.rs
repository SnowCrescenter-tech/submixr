//! 无边框 Win32 窗口样式守卫与非客户区子类化处理（保留 Win11 `WS_BORDER` 驱动 DWM 圆角，并彻底封锁 `WS_DLGFRAME` 杜绝经典标题栏）。

use tauri::WebviewWindow;

use super::dwm_backdrop::{needs_software_rounded_window, windows_build_number};

/// 无边框窗口角色，用于区分不同窗口角色应剥离与保留的样式掩码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRole {
    /// 托盘紧凑弹出面板（固定不可缩放）。
    Popover,
    /// 独立可调节大小工作区（保留边缘调整大小与任务栏最小化/还原，剥离原生标题栏）。
    Workspace,
    /// 自制安装与卸载向导窗口。
    Installer,
}

pub(super) const WS_CAPTION_BIT: u32 = 0x00C0_0000;
pub(super) const WS_BORDER_BIT: u32 = 0x0080_0000;
pub(super) const WS_DLGFRAME_BIT: u32 = 0x0040_0000;
pub(super) const WS_SYSMENU_BIT: u32 = 0x0008_0000;
pub(super) const WS_THICKFRAME_BIT: u32 = 0x0004_0000;
pub(super) const WS_MINIMIZEBOX_BIT: u32 = 0x0002_0000;
pub(super) const WS_MAXIMIZEBOX_BIT: u32 = 0x0001_0000;
pub(super) const WS_EX_WINDOWEDGE_BIT: u32 = 0x0000_0100;

#[cfg(windows)]
const _: () = {
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
        WS_SYSMENU, WS_THICKFRAME,
    };
    assert!(WS_CAPTION_BIT == WS_CAPTION.0);
    assert!(WS_BORDER_BIT == WS_BORDER.0);
    assert!(WS_DLGFRAME_BIT == WS_DLGFRAME.0);
    assert!(WS_CAPTION_BIT == (WS_BORDER_BIT | WS_DLGFRAME_BIT));
    assert!(WS_SYSMENU_BIT == WS_SYSMENU.0);
    assert!(WS_THICKFRAME_BIT == WS_THICKFRAME.0);
    assert!(WS_MINIMIZEBOX_BIT == WS_MINIMIZEBOX.0);
    assert!(WS_MAXIMIZEBOX_BIT == WS_MAXIMIZEBOX.0);
    assert!(WS_EX_WINDOWEDGE_BIT == WS_EX_WINDOWEDGE.0);
};

#[cfg(windows)]
const _: () = assert!(usize::BITS >= 64);

/// 纯策略函数：根据 Windows Build 与窗口角色计算必须从 `GWL_STYLE` 剥离并封锁的样式掩码。
///
/// - Win11（`build >= 22_000`）：剥离 `WS_DLGFRAME`（而非整个 `WS_CAPTION`），使 `WS_CAPTION` 永不成立以杜绝经典标题栏，同时允许保留 `WS_BORDER` 供 DWM 识别圆角；
/// - Win10（`build < 22_000`）：完整剥离 `WS_CAPTION` 等非客户区标题样式位。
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
                WS_DLGFRAME_BIT
                    | WS_SYSMENU_BIT
                    | WS_MINIMIZEBOX_BIT
                    | WS_MAXIMIZEBOX_BIT
                    | WS_THICKFRAME_BIT
            }
            WindowRole::Workspace => WS_DLGFRAME_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT,
            WindowRole::Installer => {
                WS_DLGFRAME_BIT | WS_SYSMENU_BIT | WS_MAXIMIZEBOX_BIT | WS_THICKFRAME_BIT
            }
        }
    }
}

/// 纯策略函数：计算必须在 `GWL_STYLE` 中强制保留的样式掩码（Win11 保留 `WS_BORDER` 以激活 `DWMWCP_ROUND`）。
#[must_use]
pub const fn frameless_ensure_style_mask(build: u32, _role: WindowRole) -> u32 {
    if build < 22_000 {
        0
    } else {
        WS_BORDER_BIT
    }
}

#[cfg(windows)]
const FRAMELESS_SUBCLASS_ID: usize = 0x5355_424D;

/// Win10 仍需向 Tao 传递激活与失焦，传 -1 只跳过系统框重绘。最小化时交回系统处理。
pub(super) const fn activation_lparam(build: u32, minimized: bool, original: isize) -> isize {
    if needs_software_rounded_window(build) && !minimized {
        -1
    } else {
        original
    }
}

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
        IsIconic, GWL_EXSTYLE, GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT,
        WM_STYLECHANGING,
    };

    match umsg {
        WM_STYLECHANGING => {
            if lparam.0 != 0 {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                if (wparam.0 as isize) == (GWL_STYLE.0 as isize) {
                    let strip = (dwrefdata & 0xFFFF_FFFF) as u32;
                    let ensure = ((dwrefdata >> 32) & 0xFFFF_FFFF) as u32;
                    ss.styleNew = (ss.styleNew & !strip) | ensure;
                } else if (wparam.0 as isize) == (GWL_EXSTYLE.0 as isize) {
                    ss.styleNew &= !WS_EX_WINDOWEDGE_BIT;
                }
            }
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        WM_NCACTIVATE => {
            let param =
                activation_lparam(windows_build_number(), IsIconic(hwnd).as_bool(), lparam.0);
            DefSubclassProc(hwnd, umsg, wparam, LPARAM(param))
        }
        WM_NCPAINT => LRESULT(0),
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(frameless_subclass_proc), uidsubclass);
            DefSubclassProc(hwnd, umsg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, umsg, wparam, lparam),
    }
}

/// 为无边框窗口安装 Win32 子类守卫，剥离 `WS_DLGFRAME` / `WS_SYSMENU` / `WS_EX_WINDOWEDGE` 并在 Win11 保留 `WS_BORDER`。
pub fn install_frameless_chrome_guard(w: &WebviewWindow, role: WindowRole) {
    let build = windows_build_number();
    let strip_mask = frameless_strip_style_mask(build, role);
    let ensure_mask = frameless_ensure_style_mask(build, role);

    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        use windows::Win32::UI::Shell::SetWindowSubclass;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        };

        let ref_data = ((ensure_mask as usize) << 32) | (strip_mask as usize);

        // SAFETY: 在已创建窗口句柄上幂等更新固定 subclass ID 并同步非客户区样式位。
        unsafe {
            let ok = SetWindowSubclass(
                hwnd,
                Some(frameless_subclass_proc),
                FRAMELESS_SUBCLASS_ID,
                ref_data,
            );
            if !ok.as_bool() {
                crate::debug_log::warn(
                    "dwm",
                    format!("安装无边框子类守卫失败：窗口={} role={role:?}", w.label()),
                );
            }
            let mut changed = false;
            if strip_mask != 0 || ensure_mask != 0 {
                let cur = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let next = (cur & !((strip_mask as u32) as isize)) | ((ensure_mask as u32) as isize);
                if next != cur {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, next);
                    changed = true;
                }
            }
            let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next_ex = cur_ex & !(WS_EX_WINDOWEDGE_BIT as isize);
            if next_ex != cur_ex {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
                changed = true;
            }
            if changed {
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
        crate::debug_log::debug(
            "dwm",
            format!(
                "已挂载无边框样式守卫：窗口={} os_build={} role={role:?} strip=0x{strip_mask:08X} ensure=0x{ensure_mask:08X}",
                w.label(),
                build
            ),
        );
    }
}
