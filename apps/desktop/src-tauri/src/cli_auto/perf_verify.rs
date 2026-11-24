//! 性能、常驻态、首次引导与精度自检 CLI 模式。

use std::sync::Arc;
use std::time::Duration;

use tauri::Manager;

use crate::router::{AppRoute, BranchConfig};
use crate::state::{AppState, OnboardingStep};
use crate::window;

pub(super) fn handle(h: &tauri::AppHandle, mode: &str, verbose: bool) -> bool {
    let st = h.state::<Arc<AppState>>();
    match mode {
        "resident" => {
            window::hide_popover(h);
            eprintln!("[auto] resident: 隐藏 + 停 rAF");
            if let Some(w) = h.get_webview_window("popover") {
                std::thread::sleep(Duration::from_millis(800));
                let _ = w.eval(
                    "(function(){\
                       var f0 = window.__frames|0;\
                       setTimeout(function(){\
                         var f1 = window.__frames|0;\
                         try{var T=window.__TAURI__;\
                           var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                           if(inv)inv('report_diag',{kind:'raf',frames_delta:(f1-f0),run:!!window.__run,anim:!!window.__submixr_anim});\
                         }catch(e){}\
                       }, 2000);\
                     })();"
                        .to_string(),
                );
                std::thread::sleep(Duration::from_millis(3200));
            }
            true
        }
        "resident-buggy" => {
            if let Some(w) = h.get_webview_window("popover") {
                let _ = w.hide();
                let _ = w.eval("window.__run = true;".to_string());
            }
            eprintln!("[auto] resident-buggy: 隐藏但 rAF 仍在跑（反例）");
            true
        }
        "warm" => {
            for i in 0..5 {
                let d = window::show_popover(h);
                std::thread::sleep(Duration::from_millis(700));
                window::hide_popover(h);
                std::thread::sleep(Duration::from_millis(500));
                eprintln!("[perf] warm run{i}: show()={:?}", d);
            }
            true
        }
        "onboarding" => {
            st.onboarding.begin();

            st.onboarding.set_step(OnboardingStep::Detecting);
            let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            eprintln!("[onboarding] 检测到 {} 个输出设备", eps.len());

            st.onboarding.set_step(OnboardingStep::AskMultiOut);
            std::thread::sleep(Duration::from_millis(400));

            st.onboarding.set_step(OnboardingStep::PickDevices);
            let mut idx = Vec::new();
            for (i, ep) in eps.iter().take(2).enumerate() {
                let b = BranchConfig::new(
                    ep.device.friendly_name.clone(),
                    &submixr_audio::DeviceFingerprint::from_device(&ep.device),
                );
                idx.push(st.router.upsert_branch(b));
                eprintln!("[onboarding] 勾选 {i}: {}", ep.device.friendly_name);
            }

            st.onboarding.set_step(OnboardingStep::Enabling);
            let snap = st.sessions.snapshot();
            for a in &snap.apps {
                let mut r = AppRoute::default_for(&a.exe_name);
                r.selected_branches = idx.clone();
                r.multi_out = idx.len() > 1;
                st.router.set_app(r);
            }

            let ms = st.onboarding.finish();
            eprintln!("[onboarding] 完成，耗时 {ms} ms");
            if verbose {
                eprintln!(
                    "[onboarding] 路由表：{}",
                    st.router.to_json().unwrap_or_default()
                );
            }
            true
        }
        "sanity" => {
            let snap = st.sessions.snapshot();
            eprintln!("[sanity] sessions_ok={} apps={}", snap.ok, snap.apps.len());
            for a in &snap.apps {
                eprintln!(
                    "[sanity]   {} vol={:.0}% muted={} sessions={} state={:?}",
                    a.exe_name,
                    a.volume * 100.0,
                    a.muted,
                    a.session_count,
                    a.state
                );
            }
            let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            eprintln!("[sanity] 输出设备 {} 个", eps.len());
            window::show_popover(h);
            std::thread::sleep(Duration::from_millis(1500));
            eprintln!(
                "[sanity] perf: cold_start={}ms warm_show={}us",
                st.wm.cold_start_ms(),
                st.wm.warm_show_micros()
            );
            if let Some(w) = h.get_webview_window("popover") {
                let _ = w.eval(
                    "window.__diag={};\
                     (function(){\
                       var ok = (window.__TAURI__ !== undefined);\
                       window.__diag='eval可写; __TAURI__='+ok+'; url='+location.href;\
                       try{var T=window.__TAURI__;\
                         var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                         if(inv)inv('report_first_frame',{ms:7});}catch(e){}\
                     })();"
                        .to_string(),
                );
                std::thread::sleep(Duration::from_millis(700));
                let _ = w.eval(
                    "try{var T=window.__TAURI__;\
                       var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                       if(inv)inv('report_first_frame',{ms:800000+(window.__diag?window.__diag.length:0)});\
                     }catch(e){}"
                        .to_string(),
                );
                std::thread::sleep(Duration::from_millis(700));
                eprintln!("[sanity] eval 诊断后 cold_start={}ms", st.wm.cold_start_ms());
            }
            window::hide_popover(h);
            true
        }
        _ => false,
    }
}
