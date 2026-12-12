//! 窗口几何坐标换算、工作区边界钳位与尺寸锁定。

use tauri::WebviewWindow;

use super::state::POPOVER_WIDTH;

/// 读取当前逻辑尺寸。
pub(super) fn logical_size(w: &WebviewWindow) -> (f64, f64) {
    let sf = w.scale_factor().unwrap_or(1.0);
    match w.inner_size() {
        Ok(s) => {
            let l = s.to_logical::<f64>(sf);
            (l.width, l.height)
        }
        Err(_) => (POPOVER_WIDTH, 420.0),
    }
}

/// 读取当前逻辑尺寸（供验收模式使用）。
pub fn logical_size_for_test(w: &WebviewWindow) -> (f64, f64) {
    logical_size(w)
}

/// 强制禁止用户拖拽缩放与最大化，避免 DWM 透明窗口缩放闪烁。
pub fn lock_resizable(w: &WebviewWindow) {
    let _ = w.set_resizable(false);
    let _ = w.set_maximizable(false);
    let _ = w.set_minimizable(false);
}

/// 读取窗口外框左上角坐标与当前 DPI 缩放倍率。
pub fn current_position(w: &WebviewWindow) -> Option<(i32, i32, f64)> {
    let scale = w.scale_factor().unwrap_or(1.0);
    match w.outer_position() {
        Ok(p) => Some((p.x, p.y, scale)),
        Err(_) => None,
    }
}

/// 托盘浮窗/右键菜单相对显示器工作区保留的上下安全总边距（逻辑像素）。
pub(super) const TRAY_WORK_AREA_MARGIN_Y: f64 = 16.0;

fn monitor_work_area_tuple(monitor: &tauri::Monitor) -> (i32, i32, i32, i32) {
    let wa = monitor.work_area();
    (
        wa.position.x,
        wa.position.y,
        wa.position.x + wa.size.width as i32,
        wa.position.y + wa.size.height as i32,
    )
}

/// 查询窗口所在显示器的可用工作区边界 `(left, top, right, bottom)`（物理像素），
/// 若尚未定位则回退到主显示器。
pub(super) fn work_area_tuple(w: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    work_area_and_scale(w).0
}

/// 查询窗口所在显示器的工作区边界与 DPI 缩放倍率（回退至主显示器）。
pub(super) fn work_area_and_scale(w: &WebviewWindow) -> (Option<(i32, i32, i32, i32)>, f64) {
    let fallback_scale = w.scale_factor().unwrap_or(1.0);
    let monitor = w
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| w.primary_monitor().ok().flatten());
    match monitor {
        Some(m) => (Some(monitor_work_area_tuple(&m)), m.scale_factor()),
        None => (None, fallback_scale),
    }
}

/// 按物理屏幕坐标（如系统托盘图标中心）匹配对应显示器的工作区边界与 DPI 缩放倍率。
/// 使用整块显示器矩形判定，以正确命中位于任务栏内的托盘图标坐标。
pub(super) fn work_area_and_scale_for_point(
    w: &WebviewWindow,
    px: i32,
    py: i32,
) -> (Option<(i32, i32, i32, i32)>, f64) {
    if let Ok(monitors) = w.available_monitors() {
        for m in monitors {
            let pos = m.position();
            let size = m.size();
            let left = pos.x;
            let top = pos.y;
            let right = pos.x + size.width as i32;
            let bottom = pos.y + size.height as i32;
            if px >= left && px < right && py >= top && py < bottom {
                return (Some(monitor_work_area_tuple(&m)), m.scale_factor());
            }
        }
    }
    work_area_and_scale(w)
}

/// 计算托盘窗口的目标逻辑高度：不施加固定像素上限，仅在已知显示器工作区时钳位到可用工作区高度内，
/// 使所有设备尽可能完整展开展示，同时绝不超出屏幕上下边界。
#[must_use]
pub fn compute_fit_height(
    logical_h: f64,
    min_h: f64,
    work_area: Option<(i32, i32, i32, i32)>,
    scale: f64,
    margin_y: f64,
) -> f64 {
    let safe_min = if min_h.is_finite() && min_h > 0.0 {
        min_h
    } else {
        160.0
    };
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let safe_margin = if margin_y.is_finite() && margin_y >= 0.0 {
        margin_y
    } else {
        0.0
    };
    let requested = if logical_h.is_finite() {
        logical_h.max(safe_min)
    } else {
        safe_min
    };
    match work_area {
        Some((_l, top, _r, bottom)) => {
            let max_h = ((bottom - top) as f64 / safe_scale - safe_margin).max(safe_min);
            requested.min(max_h)
        }
        None => requested,
    }
}

/// 将任意矩形尺寸与坐标约束到显示器工作区内（防止超屏与右/下溢出）。
#[must_use]
pub fn clamp_window_to_work_area(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    work_area: Option<(i32, i32, i32, i32)>,
    margin: i32,
) -> (i32, i32, i32, i32) {
    let Some((left, top, right, bottom)) = work_area else {
        return (x, y, w.max(200), h.max(200));
    };
    let m = margin.max(0);
    let avail_w = (right - left - m * 2).max(200);
    let avail_h = (bottom - top - m * 2).max(200);
    let cw = w.min(avail_w).max(200);
    let ch = h.min(avail_h).max(200);

    let min_x = left + m;
    let max_x = (right - m - cw).max(min_x);
    let min_y = top + m;
    let max_y = (bottom - m - ch).max(min_y);

    (x.clamp(min_x, max_x), y.clamp(min_y, max_y), cw, ch)
}

/// 计算工作窗口在显示器工作区内的居中且绝不溢出的坐标与尺寸。
#[must_use]
pub fn compute_workspace_centered(
    work_area: Option<(i32, i32, i32, i32)>,
    desired_w: i32,
    desired_h: i32,
    margin: i32,
) -> (i32, i32, i32, i32) {
    let Some((left, top, right, bottom)) = work_area else {
        return (120, 80, desired_w, desired_h);
    };
    let m = margin.max(0);
    let avail_w = (right - left - m * 2).max(320);
    let avail_h = (bottom - top - m * 2).max(240);
    let cw = desired_w.min(avail_w);
    let ch = desired_h.min(avail_h);
    let cx = left + ((right - left - cw) / 2).max(m);
    let cy = top + ((bottom - top - ch) / 2).max(m);
    (cx, cy, cw, ch)
}

/// 计算从 `cur_w` 切换至 `next_w` 时防右侧溢出的目标左上角坐标：
/// 右侧够放保持左缘不动；右侧不够放则优先保持右缘对齐向左平移。
#[must_use]
pub fn compute_expanded_position(
    cur_x: i32,
    cur_y: i32,
    cur_w: i32,
    next_w: i32,
    h: i32,
    work_area: Option<(i32, i32, i32, i32)>,
) -> (i32, i32) {
    let Some((left, top, right, bottom)) = work_area else {
        return (cur_x, cur_y);
    };
    let mut nx = cur_x;
    if cur_x + next_w > right {
        let right_edge = (cur_x + cur_w).min(right);
        nx = right_edge - next_w;
    }
    nx = nx.clamp(left, (right - next_w).max(left));
    let ny = cur_y.clamp(top, (bottom - h).max(top));
    (nx, ny)
}

/// 计算锚定在给定物理托盘图标矩形正上方居中对齐的窗口物理坐标 `(x, y)`。
pub fn compute_anchored_position(
    tray_x: i32,
    tray_y: i32,
    tray_w: i32,
    win_w: i32,
    win_h: i32,
    work_area: Option<(i32, i32, i32, i32)>,
) -> (i32, i32) {
    let tray_cx = tray_x + tray_w / 2;
    let mut x = tray_cx - win_w / 2;
    let mut y = tray_y - win_h;

    if let Some((left, top, right, bottom)) = work_area {
        x = x.clamp(left, (right - win_w).max(left));
        // 钳位窗口顶边与底边均保持在工作区内，防止高浮窗顶破屏幕上沿或压入任务栏
        y = y.clamp(top, (bottom - win_h).max(top));
    }
    (x, y)
}
