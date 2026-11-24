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

/// 查询窗口所在显示器的可用工作区边界 `(left, top, right, bottom)`（物理像素）。
pub(super) fn work_area_tuple(w: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let Ok(Some(monitor)) = w.current_monitor() else {
        return None;
    };
    let wa = monitor.work_area();
    Some((
        wa.position.x,
        wa.position.y,
        wa.position.x + wa.size.width as i32,
        wa.position.y + wa.size.height as i32,
    ))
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
        y = y.clamp(top, (bottom - 8).max(top));
    }
    (x, y)
}
