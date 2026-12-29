//! 托盘窗口刚弹出时可能短暂失焦。保留保护期内的第一次失焦，到期只复查一次。

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::Manager;

use super::{hide_popover, hide_tray_menu, PopoverState, WindowManager};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;

#[derive(Default)]
pub(super) struct BlurGuard {
    deadline: Option<Instant>,
    pending: bool,
}

#[derive(Debug, PartialEq)]
enum Action {
    Ignore,
    Hide,
    Recheck(Instant),
}

#[derive(Clone, Copy)]
pub(super) enum Popup {
    Popover,
    TrayMenu,
}

impl Popup {
    fn guard(self, wm: &WindowManager) -> &Mutex<BlurGuard> {
        match self {
            Self::Popover => &wm.popover_blur,
            Self::TrayMenu => &wm.tray_menu_blur,
        }
    }

    pub(super) fn on_show(self, wm: &WindowManager) {
        let delay_ms = match self {
            Self::Popover => 200,
            Self::TrayMenu => 180,
        };
        *lock_unpoison(self.guard(wm)) = BlurGuard {
            deadline: Some(Instant::now() + Duration::from_millis(delay_ms)),
            pending: false,
        };
    }

    fn can_hide(self, wm: &WindowManager) -> bool {
        wm.auto_hide_on_blur.load(Ordering::Acquire)
            && match self {
                Self::Popover => wm.state() != PopoverState::Hidden,
                Self::TrayMenu => wm.is_tray_menu_visible(),
            }
    }

    fn action(self, wm: &WindowManager, now: Instant) -> Action {
        if !self.can_hide(wm) {
            return Action::Ignore;
        }
        let mut guard = lock_unpoison(self.guard(wm));
        let Some(end) = guard.deadline.filter(|&end| now < end) else {
            guard.pending = false;
            return Action::Hide;
        };
        if guard.pending {
            return Action::Ignore;
        }
        guard.pending = true;
        Action::Recheck(end)
    }

    fn should_hide_after(self, wm: &WindowManager, end: Instant, focused: Option<bool>) -> bool {
        // 再次弹出会替换截止时间。旧回调不可清掉新窗口等待中的复查。
        let mut guard = lock_unpoison(self.guard(wm));
        if guard.deadline != Some(end) || !std::mem::take(&mut guard.pending) {
            return false;
        }
        drop(guard);
        self.can_hide(wm) && focused == Some(false)
    }

    fn focused(self, app: &tauri::AppHandle) -> Option<bool> {
        let label = match self {
            Self::Popover => "popover",
            Self::TrayMenu => "tray-menu",
        };
        let window = app.get_webview_window(label)?;
        #[cfg(windows)]
        {
            // WebView2 子窗口可能持有键盘焦点，需比较顶层前台窗口。
            let hwnd = window.hwnd().ok()?;
            // 仅读取当前前台句柄，不解引用。切换期间无前台窗口时保留原窗口。
            let foreground =
                unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            (!foreground.0.is_null()).then_some(foreground == hwnd)
        }
        #[cfg(not(windows))]
        {
            window.is_focused().ok()
        }
    }

    fn hide(self, app: &tauri::AppHandle, wm: &WindowManager) {
        match self {
            Self::Popover => {
                *lock_unpoison(&wm.last_blur_hide_at) = Some(Instant::now());
                hide_popover(app);
            }
            Self::TrayMenu => hide_tray_menu(app),
        }
    }

    pub(super) fn on_blur(self, app: &tauri::AppHandle) {
        let wm = app.state::<Arc<AppState>>().wm.clone();
        match self.action(&wm, Instant::now()) {
            Action::Ignore => {}
            Action::Hide => self.hide(app, &wm),
            Action::Recheck(end) => {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    std::thread::sleep(end.saturating_duration_since(Instant::now()));
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        if self.should_hide_after(&wm, end, self.focused(&handle)) {
                            self.hide(&handle, &wm);
                        }
                    });
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible_windows() -> WindowManager {
        let wm = WindowManager::new();
        *lock_unpoison(&wm.state) = PopoverState::VisibleCollapsed;
        wm.tray_menu_visible.store(true, Ordering::SeqCst);
        wm
    }

    fn early_blur(popup: Popup, wm: &WindowManager) -> Instant {
        let now = Instant::now();
        popup.on_show(wm);
        let Action::Recheck(end) = popup.action(wm, now) else {
            panic!("保护期内第一次失焦应安排复查");
        };
        assert_eq!(popup.action(wm, now), Action::Ignore);
        end
    }

    #[test]
    fn early_blur_closes_only_once_if_focus_stays_lost() {
        let wm = visible_windows();
        for popup in [Popup::Popover, Popup::TrayMenu] {
            let end = early_blur(popup, &wm);
            assert!(popup.should_hide_after(&wm, end, Some(false)));
            assert!(!popup.should_hide_after(&wm, end, Some(false)));
        }
    }

    #[test]
    fn stale_blur_does_not_cancel_current_recheck_or_close_refocused_window() {
        let wm = visible_windows();
        for popup in [Popup::Popover, Popup::TrayMenu] {
            let end = early_blur(popup, &wm);
            let old = end - Duration::from_millis(10);
            assert!(!popup.should_hide_after(&wm, old, Some(false)));
            assert!(popup.should_hide_after(&wm, end, Some(false)));
            for focus in [Some(true), None] {
                let end = early_blur(popup, &wm);
                assert!(!popup.should_hide_after(&wm, end, focus));
                assert_eq!(popup.action(&wm, end), Action::Hide);
            }
        }
    }

    #[test]
    fn disabled_hidden_and_already_handled_windows_ignore_rechecks() {
        for popup in [Popup::Popover, Popup::TrayMenu] {
            let wm = visible_windows();
            let end = early_blur(popup, &wm);
            wm.set_auto_hide_on_blur(false);
            assert!(!popup.should_hide_after(&wm, end, Some(false)));
            assert_eq!(popup.action(&wm, end), Action::Ignore);
            wm.set_auto_hide_on_blur(true);
            let end = early_blur(popup, &wm);
            assert_eq!(popup.action(&wm, end), Action::Hide);
            assert!(!popup.should_hide_after(&wm, end, Some(false)));
            let end = early_blur(popup, &wm);
            *lock_unpoison(&wm.state) = PopoverState::Hidden;
            wm.tray_menu_visible.store(false, Ordering::SeqCst);
            assert!(!popup.should_hide_after(&wm, end, Some(false)));
        }
    }
}
