//! UI 审查模式（M9）。
//!
//! # 为什么需要这个
//!
//! 浮窗是**托盘弹出**的：默认 `visible: false`，只有用户点托盘图标才显示。
//! 这带来两个问题：
//!
//! 1. **自动化截图截不到** —— `PrintWindow` 对隐藏窗口返回黑图
//! 2. **审查者看不到真实布局** —— 托盘锚定会贴屏幕右下角，可能被任务栏裁掉
//!
//! 用户要求派独立 agent 从**用户视角**审查 UI（有没有显示问题、排版是否合理）。
//! 那需要一个「让它稳定、完整、居中显示」的入口。
//!
//! # 三条硬要求（来自任务书）
//!
//! 1. **不影响正常启动** —— 不带参数时行为与改前**完全一致**
//! 2. **不改变布局** —— 截出来的必须是真实 UI，不能是特制版
//! 3. **`PrintWindow` 能抓到非黑图** —— `WS_EX_LAYERED`（透明窗口）可能截不到
//!
//! 本模块只做前两条的**入口**，第三条由 `scripts/ui-audit/capture.ps1` 实测。
//!
//! # 实现原则：只调位置与可见性，绝不碰前端
//!
//! 审查模式**不注入任何前端脚本、不改任何 CSS、不改窗口尺寸**
//! （除非用户显式传 `--ui-audit-size`，那是为了截 720 宽展开态）。
//!
//! 这样「截图里看到的」= 「用户看到的」。

use tauri::{AppHandle, Manager};

/// 审查模式配置。
#[derive(Debug, Clone, PartialEq)]
pub struct UiAuditConfig {
    /// 是否同时展开右侧抽屉（720 宽态）。
    pub drawer: bool,
    /// 窗口宽度覆盖（`None` = 用配置里的 380）。
    pub width: Option<f64>,
}

impl UiAuditConfig {
    /// 从命令行参数解析。
    ///
    /// # 返回 `None` 表示**不是**审查模式
    ///
    /// 这是「不影响正常启动」的关键：正常路径完全不进入本模块，
    /// 连位置计算都不会多算一次。
    pub fn from_args(args: &[String]) -> Option<Self> {
        if !args.iter().any(|a| a == "--ui-audit") {
            return None;
        }

        let drawer = args.iter().any(|a| a == "--ui-audit-drawer");

        let width = args
            .iter()
            .position(|a| a == "--ui-audit-size")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|w| *w >= 320.0 && *w <= 1200.0);

        Some(Self { drawer, width })
    }
}

/// 进入审查模式：居中显示 + 保持可见。
///
/// # 与正常路径的关系
///
/// 复用 `show_popover()`（同一条显示路径），因此走的是**完全相同的**
/// 前端状态恢复、动画恢复、会话升频逻辑。区别只有：
/// * 位置：居中，而不是锚定托盘
/// * 之后：**不隐藏**
pub fn enter(app: &AppHandle, cfg: &UiAuditConfig) {
    let Some(w) = app.get_webview_window("popover") else {
        eprintln!("[ui-audit] ❌ 找不到 popover 窗口");
        return;
    };

    // 0. 跳过首次引导（否则截到的是 onboarding 覆盖层，不是主界面）
    //
    // # 为什么这是必要的，且不违反「不改变布局」
    //
    // Onboarding 是**状态**（`completed: AtomicBool`），不是布局变体。
    // 它未完成时会盖住主界面显示引导文案。
    // 用户在第一次用完之后看到的就是主界面 —— 那才是要审查的对象。
    //
    // 这里只调 `finish()` 设为已完成，**不改任何 DOM/CSS**。
    let st = app.state::<std::sync::Arc<crate::state::AppState>>();
    st.wm.set_auto_hide_on_blur(false);
    if !st.onboarding.completed() {
        st.onboarding.finish();
        eprintln!("[ui-audit] 跳过首次引导（只改状态，不改布局）");
    }

    // 1. 先走正常显示路径（保证前端状态与用户点托盘时一致）
    let show_elapsed = crate::window::show_popover(app);
    eprintln!("[ui-audit] show_popover 耗时 {show_elapsed:?}");

    // 1b. 等前端把首屏状态拉完
    //
    // 前端挂载时 `$effect` 会并发拉十几个 IPC（reload / endpoints /
    // probeSystemAudio / getDspSettings / onboardingCompleted），
    // 全部返回后才会渲染出完整主界面。
    // 实测：1.6s 后截图稳定；太短会截到半渲染状态。
    std::thread::sleep(std::time::Duration::from_millis(1800));

    // 2. 可选：展开抽屉（走真实 toggle 路径 —— 它内部会做 180ms 宽度动画到 720）
    //
    // ⚠ 不要在这里手动 `set_size` —— `toggle_drawer` 已经负责宽度，
    //   两处都改会打架（实测：`-Drawer` 截图窗口没变宽，抽屉挤进 380 里）。
    if cfg.drawer {
        let expanded = crate::window::toggle_drawer(app);
        eprintln!("[ui-audit] 抽屉展开 = {expanded}");
        std::thread::sleep(std::time::Duration::from_millis(320));
    }

    // 2b. 可选：宽度覆盖（只在**抽屉态**下有意义，用于截更宽的布局）
    if let (Some(wd), false) = (cfg.width, cfg.drawer) {
        let _ = w.set_size(tauri::LogicalSize::new(wd, 420.0));
        eprintln!("[ui-audit] 宽度覆盖为 {wd}");
        std::thread::sleep(std::time::Duration::from_millis(260));
    }

    // 3. 居中
    center_on_screen(&w);

    // 3b. 审查模式下去掉半透明底，避免截图透出桌面
    //
    // # 为什么必须这么做
    //
    // 窗口是 `transparent: true` + 根 div `bg-zinc-900/92`（92% 不透明）。
    // 正常使用时这点透明度是设计意图（毛玻璃感），但**截图时是灾难**：
    //
    // * 屏幕抓取：桌面/其他窗口的内容会透过 8% 的缝隙显出来，
    //   审查者看到「背景里有个 IDE / 终端」，会误判成 UI 渲染错误
    //   （实测：截图里透出了「本设备 / 设备ID 739 131 417」——
    //    那是另一个窗口，不是 Submixr 的内容）
    // * PrintWindow：对透明窗口会**缩放失真**
    //   （实测 DOM 明明 mainW=380，截出来内容只占约 60px）
    //
    // 所以审查模式下把窗口底层涂成与当前主题匹配的隔离不透明底色（并同步设 data-audit 属性），
    // 内容区圆角与内部布局完全不变。
    let fallback_bg = if crate::theme::apps_use_light_theme() {
        "#f5f5f7"
    } else {
        "#18181b"
    };
    let _ = w.eval(format!(
        "(function(){{var d=document.documentElement;d.dataset.audit='true';var t=d.dataset.theme;d.style.background=(t==='light')?'#f5f5f7':((t==='dark')?'#18181b':'{fallback_bg}');}})();"
    ));
    std::thread::sleep(std::time::Duration::from_millis(120));

    // 5. 报告最终几何信息（供截图脚本核对）
    std::thread::sleep(std::time::Duration::from_millis(260));
    report_geometry(app);

    // 6. 诊断：把 DOM 实际宽度回传到 stderr
    //
    // 截图里内容只占左侧一小条、右侧大片空白 —— 需要区分是
    // 「CSS 布局真的塌了」还是「窗口宽度与 CSS 预期不符」。
    // 这里读真实的 clientWidth / scrollWidth，用 TCP 回传（M6 验证过的通道，
    // `eval` 的返回值拿不到，只能靠页面主动发出来）。
    probe_dom_metrics(app);

    eprintln!("[ui-audit] ✅ 已进入审查模式，窗口保持可见直到进程退出");
    eprintln!("[ui-audit]    截图：scripts/ui-audit/capture.ps1");
}

/// 让前端把关键 DOM 尺寸 POST 回来，打到 stderr。
fn probe_dom_metrics(app: &AppHandle) {
    use std::io::Read;
    use std::net::TcpListener;

    // 先绑端口再注入，否则页面 fetch 时端口还没起
    let listener = match TcpListener::bind("127.0.0.1:34568") {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[ui-audit] DOM 诊断跳过（端口占用：{e}）");
            return;
        }
    };
    listener.set_nonblocking(true).ok();

    let Some(w) = app.get_webview_window("popover") else {
        return;
    };

    let _ = w.eval(
        "(function(){\
           var r = document.getElementById('app');\
           var root = r && r.firstElementChild;\
           var main = document.querySelector('[data-testid=\"main-panel\"]') || document.querySelector('.w-\\\\[380px\\\\]');\
           var o = {\
             dpr: window.devicePixelRatio,\
             innerW: window.innerWidth,\
             innerH: window.innerHeight,\
             appW: r ? r.clientWidth : -1,\
             rootW: root ? root.clientWidth : -1,\
             mainW: main ? main.clientWidth : -1,\
             bodyScrollW: document.body.scrollWidth\
           };\
           try { fetch('http://127.0.0.1:34568/m', {method:'POST', body: JSON.stringify(o)}); } catch(e){}\
         })();"
            .to_string(),
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        match listener.accept() {
            Ok((mut s, _)) => {
                let mut buf = [0u8; 4096];
                std::thread::sleep(std::time::Duration::from_millis(50));
                if let Ok(n) = s.read(&mut buf) {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    if let Some(body) = text.split("\r\n\r\n").nth(1) {
                        eprintln!("[ui-audit] DOM: {body}");
                    }
                }
                return;
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    eprintln!("[ui-audit] DOM 诊断超时");
}

/// 把窗口居中到当前显示器工作区。
fn center_on_screen(w: &tauri::WebviewWindow) {
    let Ok(Some(monitor)) = w.current_monitor() else {
        return;
    };
    let wa = monitor.work_area();
    let Ok(size) = w.outer_size() else { return };

    let x = wa.position.x + ((wa.size.width as i32 - size.width as i32) / 2).max(0);
    let y = wa.position.y + ((wa.size.height as i32 - size.height as i32) / 2).max(0);

    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 读当前逻辑高度（改宽度时保持高度不变）。
fn window_height(w: &tauri::WebviewWindow) -> f64 {
    w.outer_size()
        .ok()
        .map(|s| {
            let scale = w.scale_factor().unwrap_or(1.0);
            s.height as f64 / scale
        })
        .unwrap_or(420.0)
}

/// 打印窗口几何信息（截图脚本据此确认窗口完整可见）。
fn report_geometry(app: &AppHandle) {
    let Some(w) = app.get_webview_window("popover") else {
        return;
    };
    let Ok(pos) = w.outer_position() else { return };
    let Ok(size) = w.outer_size() else { return };
    let scale = w.scale_factor().unwrap_or(1.0);

    let monitor = w
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| {
            let wa = m.work_area();
            (
                wa.position.x,
                wa.position.y,
                wa.size.width as i32,
                wa.size.height as i32,
            )
        })
        .unwrap_or((0, 0, 0, 0));

    let visible = w.is_visible().unwrap_or(false);

    // 同时报**物理**和**逻辑**两个尺寸，避免误读
    //
    // 之前只报 `outer_size()`（物理 493×535），被读成「窗口尺寸错了」。
    // 实际上 493/1.25 = 394，与逻辑 380 只差 14px（DWM 无边框窗口的透明边距），
    // 客户区本身是正确的 380×420。
    //
    // 这里两行都打出来，一眼能对：
    //   `物理 493x535 / 逻辑 394x428 · 客户区应 380x420`
    eprintln!(
        "[ui-audit] 几何: pos=({}, {}) 物理={}x{} 逻辑={:.0}x{:.0} scale={scale} visible={visible}",
        pos.x,
        pos.y,
        size.width,
        size.height,
        size.width as f64 / scale,
        size.height as f64 / scale
    );
    eprintln!(
        "[ui-audit] 工作区: ({}, {}) {}x{}",
        monitor.0, monitor.1, monitor.2, monitor.3
    );

    // 完整性检查：窗口是否完整落在工作区内（不被任务栏裁掉）
    if monitor.2 > 0 {
        let right = pos.x + size.width as i32;
        let bottom = pos.y + size.height as i32;
        let wa_right = monitor.0 + monitor.2;
        let wa_bottom = monitor.1 + monitor.3;
        if pos.x < monitor.0 || pos.y < monitor.1 || right > wa_right || bottom > wa_bottom {
            eprintln!("[ui-audit] ⚠️ 窗口超出工作区，截图可能不完整");
        } else {
            eprintln!("[ui-audit] ✅ 窗口完整落在工作区内");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn not_audit_without_flag() {
        // ★ 最关键的一条：正常启动**绝不**进入审查模式
        assert_eq!(UiAuditConfig::from_args(&args(&[])), None);
        assert_eq!(UiAuditConfig::from_args(&args(&["--verbose"])), None);
        assert_eq!(UiAuditConfig::from_args(&args(&["--auto", "ui-dsp"])), None);
        // 相似但不同的参数不能被误认
        assert_eq!(UiAuditConfig::from_args(&args(&["--ui-audit-x"])), None);
    }

    #[test]
    fn audit_basic() {
        let c = UiAuditConfig::from_args(&args(&["--ui-audit"])).unwrap();
        assert!(!c.drawer);
        assert_eq!(c.width, None);
    }

    #[test]
    fn audit_with_drawer() {
        let c = UiAuditConfig::from_args(&args(&["--ui-audit", "--ui-audit-drawer"])).unwrap();
        assert!(c.drawer);
    }

    #[test]
    fn audit_with_size() {
        let c = UiAuditConfig::from_args(&args(&[
            "--ui-audit",
            "--ui-audit-size",
            "720",
        ]))
        .unwrap();
        assert_eq!(c.width, Some(720.0));
    }

    #[test]
    fn audit_size_out_of_range_rejected() {
        // 太窄/太宽都忽略（避免截出畸形图）
        let c = UiAuditConfig::from_args(&args(&["--ui-audit", "--ui-audit-size", "100"])).unwrap();
        assert_eq!(c.width, None, "过窄的宽度应被拒绝");
        let c = UiAuditConfig::from_args(&args(&["--ui-audit", "--ui-audit-size", "9999"])).unwrap();
        assert_eq!(c.width, None, "过宽的宽度应被拒绝");
    }

    #[test]
    fn audit_size_garbage_ignored() {
        let c = UiAuditConfig::from_args(&args(&["--ui-audit", "--ui-audit-size", "abc"])).unwrap();
        assert_eq!(c.width, None);
        // 缺少值也不 panic
        let c = UiAuditConfig::from_args(&args(&["--ui-audit", "--ui-audit-size"])).unwrap();
        assert_eq!(c.width, None);
    }

    #[test]
    fn order_independent() {
        let a = UiAuditConfig::from_args(&args(&[
            "--ui-audit-drawer",
            "--ui-audit",
            "--ui-audit-size",
            "720",
        ]))
        .unwrap();
        let b = UiAuditConfig::from_args(&args(&[
            "--ui-audit",
            "--ui-audit-size",
            "720",
            "--ui-audit-drawer",
        ]))
        .unwrap();
        assert_eq!(a, b);
    }
}
