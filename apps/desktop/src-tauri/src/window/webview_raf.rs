//! WebView2 受控 `requestAnimationFrame` 循环、可见性事件广播与内存档位挂起/恢复。

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::WebviewWindow;
use windows_core::Interface;

use super::state::WindowManager;

// 直接注入可执行表达式，避免把匿名函数作为语句嵌套而导致整个脚本解析失败。
const ANIM_JS: &str = r#"
(function () {
  if (window.__submixr_anim) return "already";
  window.__submixr_anim = true;
  window.__run = window.__run === true;
  window.__visible = window.__visible === true;
  window.__visListeners = window.__visListeners || [];
  window.__frames = 0;
  window.__fps = 0;
  window.__tickHandlers = [];
  window.__lastFpsAt = performance.now();
  window.__fpsAcc = 0;
  window.__rafId = 0;

  window.__tickRef = function tick(now) {
    window.__rafId = 0;
    window.__frames++;
    if (!window.__run) { return; }

    var hs = window.__tickHandlers;
    var needMore = false;
    for (var i = 0; i < hs.length; i++) {
      try {
        if (hs[i](now) !== false) { needMore = true; }
      } catch (e) { }
    }

    window.__fpsAcc++;
    if (now - window.__lastFpsAt >= 1000) {
      window.__fps = Math.round(window.__fpsAcc * 1000 / (now - window.__lastFpsAt));
      window.__fpsAcc = 0;
      window.__lastFpsAt = now;
    }
    if (needMore) {
      window.__scheduleTick();
    }
  };

  window.__scheduleTick = function() {
    if (window.__run && !window.__rafId && window.__tickHandlers && window.__tickHandlers.length > 0) {
      window.__rafId = requestAnimationFrame(window.__tickRef);
    }
  };
  return "installed";
})();
"#;

const SET_VISIBLE_JS: &str = "\
(function(v){\
  window.__visible = v;\
  var ls = window.__visListeners;\
  if(ls){ for(var i=0;i<ls.length;i++){ try{ls[i](v);}catch(e){} } }\
})";

/// 为浮窗安装受控动画循环（幂等）。
pub fn install_animation(w: &WebviewWindow, wm: &Arc<WindowManager>) {
    wm.anim_installed.store(true, Ordering::SeqCst);
    let _ = w.eval(ANIM_JS);
}

/// 为独立工作窗口安装受控动画循环（幂等）。
pub fn install_workspace_animation(w: &WebviewWindow, wm: &Arc<WindowManager>) {
    wm.workspace_anim_installed.store(true, Ordering::SeqCst);
    let _ = w.eval(ANIM_JS);
}

/// 恢复动画与可见标记，防重入拉起唯一受控 `tick` 链。
pub fn resume_animation(w: &WebviewWindow) {
    let _ = w.eval(format!(
        "window.__run = true; \
         if (window.__submixr_anim && window.__scheduleTick) {{ window.__scheduleTick(); }} \
         {} (true);",
        SET_VISIBLE_JS
    ));
}

/// 暂停前端动画与可见标记，立刻取消待定 rAF 确保窗口隐藏态常驻 CPU 归零。
pub fn pause_animation(w: &WebviewWindow) {
    let _ = w.eval(format!(
        "window.__run = false; \
         if (window.__rafId) {{ cancelAnimationFrame(window.__rafId); window.__rafId = 0; }} \
         {} (false);",
        SET_VISIBLE_JS
    ));
}

/// 统一切换 WebView2 控制器的合成可见性与内存目标档位（Low/Normal）。
fn set_webview_visibility_and_memory(w: &WebviewWindow, visible: bool) {
    let _ = w.with_webview(move |pw| {
        #[cfg(windows)]
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
            };
            let level = if visible {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            };
            // SAFETY: 在所属 UI 线程 WebView2 回调中安全调用控制器接口。
            unsafe {
                if visible {
                    if let Ok(core) = pw.controller().CoreWebView2() {
                        if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                            let _ = v19.SetMemoryUsageTargetLevel(level);
                        }
                    }
                    let _ = pw.controller().SetIsVisible(true);
                } else {
                    let r = pw.controller().SetIsVisible(false);
                    if r.is_err() {
                        crate::debug_log::warn(
                            "wv2",
                            format!("controller.SetIsVisible(false) 失败：{r:?}"),
                        );
                    }
                    if let Ok(core) = pw.controller().CoreWebView2() {
                        if let Ok(v19) = core.cast::<ICoreWebView2_19>() {
                            let _ = v19.SetMemoryUsageTargetLevel(level);
                        }
                    }
                }
            }
        }
    });
}

/// 统一挂起 WebView2：停前端 rAF/定时器 + 隐藏合成器 + 降内存档位至 Low。
pub fn suspend_webview(w: &WebviewWindow) {
    pause_animation(w);
    set_webview_visibility_and_memory(w, false);
}

/// 统一唤醒 WebView2：恢复 Normal 内存档位再显示合成器并重启 rAF。
pub(super) fn resume_webview(w: &WebviewWindow) {
    set_webview_visibility_and_memory(w, true);
    resume_animation(w);
}
