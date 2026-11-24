use super::dwm_backdrop::{resolve_backdrop_strategy, windows_build_number, BackdropKind};
use super::frameless::{
    frameless_strip_style_mask, WindowRole, WS_CAPTION_BIT, WS_MAXIMIZEBOX_BIT,
    WS_MINIMIZEBOX_BIT, WS_SYSMENU_BIT, WS_THICKFRAME_BIT,
};
use super::geometry::{
    clamp_window_to_work_area, compute_anchored_position, compute_expanded_position,
    compute_workspace_centered,
};

#[test]
fn anchors_above_and_centered() {
    let (x, y) = compute_anchored_position(1800, 1040, 32, 380, 420, None);
    assert_eq!((x, y), (1626, 620));
}

#[test]
fn clamps_into_work_area_on_right_edge() {
    let (x, _y) = compute_anchored_position(1900, 1040, 32, 720, 420, Some((0, 0, 1920, 1040)));
    assert_eq!(x, 1920 - 720, "右边缘夹紧");
}

#[test]
fn clamps_into_work_area_on_left_edge() {
    let (x, _y) = compute_anchored_position(4, 1040, 32, 720, 420, Some((0, 0, 1920, 1040)));
    assert_eq!(x, 0, "左边缘夹紧");
}

#[test]
fn y_never_above_work_area_top() {
    let (_x, y) = compute_anchored_position(960, 100, 32, 380, 420, Some((0, 0, 1920, 1040)));
    assert!(y >= 0, "y 不得为负");
}

#[test]
fn multi_monitor_negative_origin() {
    let (x, _y) = compute_anchored_position(-1600, 1040, 32, 380, 420, Some((-1920, 0, 0, 1080)));
    assert_eq!(x, -1774, "副屏负坐标必须保留，不能被夹到 0");
}

#[test]
fn expanded_position_shifts_left_when_right_edge_overflows() {
    let (nx, ny) = compute_expanded_position(1530, 620, 380, 720, 420, Some((0, 0, 1920, 1040)));
    assert!(nx + 720 <= 1920, "展开后右边界绝不能超出屏幕工作区：{nx}");
    assert_eq!(nx, 1190);
    assert_eq!(ny, 620);
}

#[test]
fn workspace_centered_shrinks_on_small_or_high_dpi_screen() {
    let (x, y, w, h) = compute_workspace_centered(Some((0, 0, 720, 500)), 780, 560, 16);
    assert!(x >= 16 && x + w <= 704);
    assert!(y >= 16 && y + h <= 484);
    assert_eq!(w, 688);
    assert_eq!(h, 468);
}

#[test]
fn clamp_handles_negative_multi_monitor_work_area() {
    let (x, y, w, h) =
        clamp_window_to_work_area(-50, -50, 780, 560, Some((-1920, 0, 0, 1040)), 16);
    assert!(x >= -1904 && x + w <= -16);
    assert!(y >= 16 && y + h <= 1024);
}

#[test]
fn backdrop_strategy_matches_os_build_tiers() {
    assert_eq!(
        resolve_backdrop_strategy(19_045, BackdropKind::Acrylic),
        ("win10_blur", false, true)
    );
    assert_eq!(
        resolve_backdrop_strategy(19_045, BackdropKind::Mica),
        ("solid", false, false)
    );
    assert_eq!(
        resolve_backdrop_strategy(19_045, BackdropKind::None),
        ("solid", false, false)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_000, BackdropKind::Acrylic),
        ("win10_blur", true, true)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_000, BackdropKind::Mica),
        ("solid_round", true, false)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_621, BackdropKind::Acrylic),
        ("win11_acrylic", true, true)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_621, BackdropKind::Mica),
        ("win11_mica", true, true)
    );
    assert_eq!(
        resolve_backdrop_strategy(26_100, BackdropKind::None),
        ("solid_round", true, false)
    );
    #[cfg(windows)]
    assert!(
        windows_build_number() >= 17_763,
        "真实 Windows 环境应能读取到 Build 号"
    );
}

#[test]
fn frameless_strip_mask_removes_caption_on_win10_and_preserves_win11_workspace() {
    let win10_pop = frameless_strip_style_mask(19_045, WindowRole::Popover);
    assert_ne!(win10_pop & WS_CAPTION_BIT, 0);
    assert_ne!(win10_pop & WS_SYSMENU_BIT, 0);
    assert_ne!(win10_pop & WS_MINIMIZEBOX_BIT, 0);
    assert_ne!(win10_pop & WS_MAXIMIZEBOX_BIT, 0);
    assert_ne!(win10_pop & WS_THICKFRAME_BIT, 0);

    let win10_ws = frameless_strip_style_mask(19_045, WindowRole::Workspace);
    assert_ne!(win10_ws & WS_CAPTION_BIT, 0);
    assert_ne!(win10_ws & WS_SYSMENU_BIT, 0);
    assert_ne!(win10_ws & WS_MAXIMIZEBOX_BIT, 0);
    assert_eq!(win10_ws & WS_THICKFRAME_BIT, 0, "Win10 工作窗需保留边缘调整大小");
    assert_eq!(
        win10_ws & WS_MINIMIZEBOX_BIT,
        0,
        "Win10 工作窗需保留任务栏最小化/还原"
    );

    let win10_inst = frameless_strip_style_mask(19_045, WindowRole::Installer);
    assert_ne!(win10_inst & WS_CAPTION_BIT, 0);
    assert_ne!(win10_inst & WS_SYSMENU_BIT, 0);
    assert_eq!(win10_inst & WS_MINIMIZEBOX_BIT, 0);

    assert_eq!(
        frameless_strip_style_mask(22_631, WindowRole::Workspace),
        0,
        "Win11 工作窗保留系统标题样式以支持 Mica 与 Snap"
    );
}
