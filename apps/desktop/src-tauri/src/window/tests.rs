use super::dwm_backdrop::{
    colorref_rgb, dwm_border_color_for_theme, needs_software_rounded_window,
    resolve_backdrop_strategy, windows_build_number, BackdropKind,
};
use super::frameless::{
    frameless_ensure_style_mask, frameless_strip_style_mask, WindowRole, WS_BORDER_BIT,
    WS_CAPTION_BIT, WS_DLGFRAME_BIT, WS_MAXIMIZEBOX_BIT, WS_MINIMIZEBOX_BIT, WS_SYSMENU_BIT,
    WS_THICKFRAME_BIT,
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
        ("solid", false, false)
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
        ("solid_round", true, false)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_000, BackdropKind::Mica),
        ("solid_round", true, false)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_621, BackdropKind::Acrylic),
        ("solid_round", true, false)
    );
    assert_eq!(
        resolve_backdrop_strategy(22_621, BackdropKind::Mica),
        ("solid_round", true, false)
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
fn frameless_strip_and_ensure_masks_match_os_tiers() {
    let win10 = 19_045;
    let pop10 = frameless_strip_style_mask(win10, WindowRole::Popover);
    assert_ne!(pop10 & WS_CAPTION_BIT, 0);
    assert_ne!(pop10 & WS_SYSMENU_BIT, 0);
    assert_ne!(pop10 & WS_MINIMIZEBOX_BIT, 0);
    assert_ne!(pop10 & WS_MAXIMIZEBOX_BIT, 0);
    assert_ne!(pop10 & WS_THICKFRAME_BIT, 0);
    assert_eq!(frameless_ensure_style_mask(win10, WindowRole::Popover), 0);

    let ws10 = frameless_strip_style_mask(win10, WindowRole::Workspace);
    assert_ne!(ws10 & WS_CAPTION_BIT, 0);
    assert_ne!(ws10 & WS_SYSMENU_BIT, 0);
    assert_ne!(ws10 & WS_MAXIMIZEBOX_BIT, 0);
    assert_eq!(ws10 & WS_THICKFRAME_BIT, 0, "工作窗需保留边缘调整大小");
    assert_eq!(ws10 & WS_MINIMIZEBOX_BIT, 0, "工作窗需保留任务栏最小化/还原");
    assert_eq!(frameless_ensure_style_mask(win10, WindowRole::Workspace), 0);

    let inst10 = frameless_strip_style_mask(win10, WindowRole::Installer);
    assert_ne!(inst10 & WS_CAPTION_BIT, 0);
    assert_ne!(inst10 & WS_SYSMENU_BIT, 0);
    assert_ne!(inst10 & WS_MAXIMIZEBOX_BIT, 0);
    assert_ne!(inst10 & WS_THICKFRAME_BIT, 0);
    assert_eq!(inst10 & WS_MINIMIZEBOX_BIT, 0);
    assert_eq!(frameless_ensure_style_mask(win10, WindowRole::Installer), 0);

    for win11 in [22_631, 26_100] {
        for role in [
            WindowRole::Popover,
            WindowRole::Workspace,
            WindowRole::Installer,
        ] {
            let strip = frameless_strip_style_mask(win11, role);
            let ensure = frameless_ensure_style_mask(win11, role);
            assert_ne!(strip & WS_DLGFRAME_BIT, 0, "Win11 必须剥离 WS_DLGFRAME");
            assert_ne!(strip & WS_SYSMENU_BIT, 0, "Win11 必须剥离 WS_SYSMENU");
            assert_eq!(strip & WS_BORDER_BIT, 0, "Win11 不得剥离 WS_BORDER");
            assert_eq!(ensure, WS_BORDER_BIT, "Win11 必须保留 WS_BORDER 以触发圆角");
            assert_eq!(strip & ensure, 0, "strip 与 ensure 不得存在交集");
        }
        let ws11 = frameless_strip_style_mask(win11, WindowRole::Workspace);
        assert_eq!(ws11 & WS_THICKFRAME_BIT, 0);
        assert_eq!(ws11 & WS_MINIMIZEBOX_BIT, 0);
    }
}

#[test]
fn colorref_and_theme_border_colors_pack_bgr_bytes() {
    assert_eq!(colorref_rgb(0x12, 0x34, 0x56), 0x0056_3412);
    assert_eq!(dwm_border_color_for_theme(true), colorref_rgb(44, 52, 66));
    assert_eq!(dwm_border_color_for_theme(false), colorref_rgb(203, 212, 224));
}

#[test]
fn software_rounded_window_only_enabled_on_win10_builds() {
    assert!(!needs_software_rounded_window(0));
    assert!(needs_software_rounded_window(17_763));
    assert!(needs_software_rounded_window(19_045));
    assert!(!needs_software_rounded_window(22_000));
    assert!(!needs_software_rounded_window(26_100));
}
