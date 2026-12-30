//! 窗口管理：浮窗与独立工作区生命周期、WebView2 rAF 控制、无边框子类守卫与 DWM 材质设置。
//!
//! 职责拆分：
//! * [`state`]：尺寸常量、状态机枚举与 [`WindowManager`]
//! * [`geometry`]：显示器工作区钳位、托盘定位与抽屉防溢出坐标计算
//! * [`webview_raf`]：前端受控动画循环挂载与 WebView2 挂起/恢复
//! * [`frameless`]：无边框 Win32 样式剥离守卫
//! * [`dwm_backdrop`]：Windows Build 检测与 Mica / Acrylic / BlurBehind 材质适配
//! * [`popover`]：托盘浮窗开关、失焦收起、高度自适应与托盘锚定
//! * [`workspace`]：独立工作窗口打开、隐藏、最小化与还原

mod blur;
mod dwm_backdrop;
mod frameless;
mod geometry;
mod popover;
mod state;
mod tray_menu;
mod webview_raf;
mod workspace;

#[cfg(test)]
mod tests;

pub use dwm_backdrop::{
    apply_window_backdrop, current_frame_info, needs_software_rounded_window,
    refresh_window_corners, windows_build_number, BackdropKind, WindowFrameInfoDto,
};
pub use frameless::{install_frameless_chrome_guard, WindowRole};
pub use geometry::{
    compute_anchored_position, compute_workspace_centered, current_position, lock_resizable,
    logical_size_for_test,
};
pub use popover::{
    anchor_to_last_or_bottom_right, anchor_to_tray, handle_popover_blur, hide_popover,
    set_content_height, set_popover_height, show_popover, toggle_drawer,
};
pub use state::{PopoverState, WindowManager, HEIGHT_MAX, HEIGHT_MIN};
pub use tray_menu::{handle_tray_menu_blur, hide_tray_menu, set_tray_menu_height, show_tray_menu};
pub use webview_raf::{install_animation, install_workspace_animation, suspend_webview};
pub use workspace::{
    hide_workspace, minimize_workspace, open_workspace, resume_workspace_on_restore,
    suspend_workspace_on_minimize,
};
