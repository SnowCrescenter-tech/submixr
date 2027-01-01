use super::dwm_backdrop::{
    colorref_rgb, dwm_border_color_for_theme, needs_software_rounded_window,
    resolve_backdrop_strategy, windows_build_number, BackdropKind,
};
use super::frameless::{
    activation_lparam, frameless_ensure_style_mask, frameless_strip_style_mask, WindowRole,
    WS_BORDER_BIT, WS_CAPTION_BIT, WS_DLGFRAME_BIT, WS_MAXIMIZEBOX_BIT, WS_MINIMIZEBOX_BIT,
    WS_SYSMENU_BIT, WS_THICKFRAME_BIT,
};
use super::geometry::{
    clamp_window_to_work_area, compute_anchored_position, compute_expanded_position,
    compute_fit_height, compute_workspace_centered, TRAY_WORK_AREA_MARGIN_Y,
};
use super::state::HEIGHT_MIN;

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
fn activation_suppresses_only_win10_nonclient_repaint() {
    for original in [0, 0x1234] {
        for build in [17_763, 19_045] {
            assert_eq!(activation_lparam(build, false, original), -1);
            assert_eq!(activation_lparam(build, true, original), original);
        }
        for build in [0, 22_000, 26_100] {
            assert_eq!(activation_lparam(build, false, original), original);
        }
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

#[test]
fn tray_fit_height_has_no_hard_cap_within_work_area() {
    let wa_1080p = Some((0, 0, 1920, 1040));
    assert_eq!(
        compute_fit_height(880.0, HEIGHT_MIN, wa_1080p, 1.0, TRAY_WORK_AREA_MARGIN_Y),
        880.0,
        "1080p 工作区内 880px 不得再被 560/620/640 截断"
    );

    let wa_1440p = Some((0, 0, 2560, 1400));
    assert_eq!(
        compute_fit_height(1260.0, HEIGHT_MIN, wa_1440p, 1.0, TRAY_WORK_AREA_MARGIN_Y),
        1260.0,
        "1440p 工作区内高列表应完整展示"
    );

    assert_eq!(
        compute_fit_height(1100.0, HEIGHT_MIN, None, 1.0, TRAY_WORK_AREA_MARGIN_Y),
        1100.0,
        "无工作区信息时不施加 640px 硬编码上限"
    );
}

#[test]
fn tray_fit_height_clamps_to_scaled_work_area_and_min() {
    // 2560x1440 @ 125% 缩放：工作区物理高 1390 -> 逻辑高 1112 -> 扣除 16px 余量后 1096
    let wa_1440p_125 = Some((0, 0, 2560, 1390));
    let fitted = compute_fit_height(1500.0, HEIGHT_MIN, wa_1440p_125, 1.25, TRAY_WORK_AREA_MARGIN_Y);
    assert!((fitted - 1096.0).abs() < 0.01, "应钳位到缩放后工作区可用高度：{fitted}");

    assert_eq!(
        compute_fit_height(120.0, HEIGHT_MIN, wa_1440p_125, 1.25, TRAY_WORK_AREA_MARGIN_Y),
        HEIGHT_MIN,
        "低于下限时保持 HEIGHT_MIN"
    );
    assert_eq!(
        compute_fit_height(f64::NAN, HEIGHT_MIN, wa_1440p_125, 1.25, TRAY_WORK_AREA_MARGIN_Y),
        HEIGHT_MIN,
        "非有限输入安全回退到下限"
    );
}

#[test]
fn anchored_position_keeps_tall_popover_inside_work_area() {
    let wa = Some((0, 0, 1920, 1040));
    // 托盘图标坐标落在任务栏内部 (tray_y=1048 > bottom=1040)，高浮窗接近满屏 (1024px)
    let (_x, y) = compute_anchored_position(1800, 1048, 32, 380, 1024, wa);
    assert_eq!(y, 16, "高浮窗底边应紧贴工作区底边 (16 + 1024 = 1040)，不压入任务栏");

    // 任务栏在顶部时 (work_area top=40)，窗口顶边贴齐 top，底边不超 bottom
    let wa_top_bar = Some((0, 40, 1920, 1080));
    let (_x2, y2) = compute_anchored_position(1800, 8, 32, 380, 960, wa_top_bar);
    assert_eq!(y2, 40);
    assert!(y2 + 960 <= 1080);
}
