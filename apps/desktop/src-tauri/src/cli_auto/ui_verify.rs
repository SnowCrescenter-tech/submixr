//! 自动化窗口/UI/DSP 点验模式（`ui-dsp`、`height`、`anchor`、`expanded*`）。

use std::sync::Arc;
use std::time::Duration;

use tauri::Manager;

use crate::state::AppState;
use crate::window;

pub(super) fn handle(h: &tauri::AppHandle, mode: &str) -> bool {
    let st = h.state::<Arc<AppState>>();
    match mode {
        "ui-dsp" => {
            run_ui_dsp(h);
            true
        }
        "height" => {
            run_height(h);
            true
        }
        "anchor" => {
            run_anchor(h);
            true
        }
        "expanded-frozen" => {
            window::show_popover(h);
            if !st.wm.is_expanded() {
                window::toggle_drawer(h);
            }
            std::thread::sleep(Duration::from_millis(500));
            if let Some(w) = h.get_webview_window("popover") {
                let _ = w.eval("window.__run = false;".to_string());
            }
            eprintln!("[auto] expanded-frozen: 可见但 rAF 已停");
            true
        }
        "expanded-notoggle" => {
            window::show_popover(h);
            eprintln!("[auto] expanded-notoggle: 可见，不展开抽屉");
            true
        }
        "expanded" => {
            window::show_popover(h);
            if !st.wm.is_expanded() {
                window::toggle_drawer(h);
            }
            eprintln!("[auto] expanded: 可见 + 抽屉展开 + rAF");
            true
        }
        _ => false,
    }
}

fn run_ui_dsp(h: &tauri::AppHandle) {
    let Some(w) = h.get_webview_window("popover") else {
        eprintln!("[ui-dsp] ❌ 找不到 popover 窗口");
        return;
    };
    let _ = w.show();

    let mut ready = false;
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(50));
        let _ = w.eval("window.__dsh_ready = (window.__dsh_ready||0)+1;".to_string());
        std::thread::sleep(Duration::from_millis(20));
        if w.eval("1").is_ok() {
            ready = true;
            break;
        }
    }
    eprintln!("[ui-dsp] WebView2 就绪轮询: {ready}");
    std::thread::sleep(Duration::from_millis(600));

    let _ = w.eval(
        "(function(){\
           var T = window.__TAURI__;\
           var hasInvoke = !!(T && T.core && T.core.invoke);\
           var keys = T ? Object.keys(T).join(',') : '<undefined>';\
           window.__dsh_probe = {hasInvoke: hasInvoke, keys: keys};\
           if (hasInvoke) {\
             try { T.core.invoke('report_diag', {\
               kind: 'uidsp-probe', frames_delta: 1, run: true, anim: false,\
               note: 'hasInvoke=true keys=' + keys\
             }); } catch(e) {}\
           }\
         })();"
            .to_string(),
    );
    std::thread::sleep(Duration::from_millis(400));
    let script = r#"
      (function(){
        var T = window.__TAURI__;
        var inv = T && T.core && T.core.invoke;
        if (!inv) { return; }
        var out = [];
        window.__dsp_log = out;
        function log(s){ out.push(s); console.log("[ui-dsp] " + s); }
        function done(){
          window.__dsp_done = true;
          try {
            inv('report_diag',{
              kind: 'ui-dsp',
              frames_delta: out.length,
              run: true,
              anim: false
            });
          } catch(e){}
          for (var i=0;i<out.length;i++){
            try { inv('report_diag',{kind:'ui-dsp-'+i,frames_delta:i,run:true,anim:false, note:out[i]}); } catch(e){}
          }
        }

        inv('get_dsp_settings').then(function(s){
          log('get_dsp_settings: denoise=' + s.denoise_enabled +
              ' mix=' + s.denoise_mix +
              ' eq=' + s.eq_enabled +
              ' bands=' + s.band_gains.length +
              ' freqs=' + s.band_freqs.join(','));
          return inv('set_denoise', {enabled:true, mix:80});
        }).then(function(s){
          log('set_denoise(80): enabled=' + s.denoise_enabled + ' mix=' + s.denoise_mix);
          return inv('set_eq_enabled', {enabled:true, preampDb:-3.5});
        }).then(function(s){
          log('set_eq_enabled: eq=' + s.eq_enabled + ' preamp=' + s.preamp_db);
          return inv('set_eq_band', {index:0, gainDb:6.0});
        }).then(function(s){
          log('set_eq_band(0,+6): band0=' + s.band_gains[0]);
          return inv('set_eq_band', {index:4, gainDb:-4.5});
        }).then(function(s){
          log('set_eq_band(4,-4.5): band4=' + s.band_gains[4]);
          return inv('set_eq_band', {index:99, gainDb:1.0})
            .then(function(){ log('set_eq_band(99): 意外成功（应该有错）'); })
            .catch(function(e){ log('set_eq_band(99): 正确拒绝 — ' + e); });
        }).then(function(){
          return inv('set_eq_bands', {gains:[0,1,2,3,4,5,4,3,2,1]});
        }).then(function(s){
          log('set_eq_bands(预置): ' + s.band_gains.join(','));
          var cfg = 'Preamp: -6 dB\nFilter: ON PK Fc 1000 Hz Gain 4 dB Q 1.41\nGraphicEQ: 20 -3; 100 -2\n';
          return inv('load_eqapo_config', {text: cfg});
        }).then(function(ws){
          log('load_eqapo_config: 警告 ' + ws.length + ' 条 — ' + (ws[0]||'无'));
          return inv('get_dsp_settings');
        }).then(function(s){
          log('最终: eq=' + s.eq_enabled +
              ' preamp=' + s.preamp_db +
              ' bands=' + s.band_gains.join(','));
          log('RESULT=OK');
          done();
        }).catch(function(e){
          log('RESULT=FAIL ' + e);
          done();
        });
      })();
    "#;

    let _ = w.eval(script.to_string());
    std::thread::sleep(Duration::from_millis(2500));

    let _ = w.eval(
        "(function(){\
           window.__dsp_done = true;\
           var L = window.__dsp_log || [];\
           document.title = 'DSPLOG::' + L.join(' ~~ ');\
           return document.title;\
         })();"
            .to_string(),
    );
    std::thread::sleep(Duration::from_millis(500));

    let _ = w.eval(
        "(function(){\
           var T = window.__TAURI__;\
           var inv = T && T.core && T.core.invoke;\
           if (!inv) { return; }\
           try { inv('report_diag', {kind:'uidsp-ping', frames_delta:0, run:true, anim:false}); } catch(e){}\
           var L = window.__dsp_log || ['<no-log>'];\
           for (var i = 0; i < L.length; i++) {\
             try { inv('report_diag', {\
               kind: 'uidsp',\
               frames_delta: i,\
               run: true,\
               anim: false,\
               note: String(L[i])\
             }); } catch(e) {}\
           }\
         })();"
            .to_string(),
    );
    std::thread::sleep(Duration::from_millis(800));

    let listener = std::net::TcpListener::bind("127.0.0.1:34567");
    let _ = w.eval(
        "(function(){\
           var r = {ran: true, hasTauri: !!window.__TAURI__, \
                    hasInvoke: !!(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke), \
                    logLen: (window.__dsp_log || []).length, \
                    log: (window.__dsp_log || []).slice(0, 20)};\
           try { \
             fetch('http://127.0.0.1:34567/report', {method:'POST', body: JSON.stringify(r)}); \
           } catch(e) {}\
         })();"
            .to_string(),
    );

    match listener {
        Ok(l) => {
            l.set_nonblocking(true).ok();
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let mut got = false;
            while std::time::Instant::now() < deadline && !got {
                match l.accept() {
                    Ok((mut stream, _)) => {
                        use std::io::Read;
                        let mut buf = [0u8; 8192];
                        std::thread::sleep(Duration::from_millis(50));
                        if let Ok(n) = stream.read(&mut buf) {
                            let text = String::from_utf8_lossy(&buf[..n]);
                            if let Some(body) = text.split("\r\n\r\n").nth(1) {
                                eprintln!("[ui-dsp] ===== 前端回传 =====");
                                eprintln!("[ui-dsp] {body}");
                                eprintln!("[ui-dsp] ====================");
                                got = true;
                            }
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
            if !got {
                eprintln!("[ui-dsp] ⚠️ 端口回传超时 —— eval 未真正执行");
            }
        }
        Err(e) => eprintln!("[ui-dsp] ⚠️ 无法绑定诊断端口：{e}"),
    }

    let _ = w.hide();
}

fn run_height(h: &tauri::AppHandle) {
    let Some(w) = h.get_webview_window("popover") else {
        eprintln!("[height] 无浮窗");
        return;
    };
    eprintln!(
        "[height] 活跃数 → 期望高度 → 实际高度（范围 {}-{}）",
        window::HEIGHT_MIN,
        window::HEIGHT_MAX
    );
    let mut all_ok = true;
    for n in [0usize, 1, 2, 3, 5, 7, 8, 10, 12] {
        let expect =
            (130.0 + n as f64 * 64.0 + 48.0).clamp(window::HEIGHT_MIN, window::HEIGHT_MAX);
        window::set_content_height(&w, n);
        std::thread::sleep(Duration::from_millis(180));
        let (_, actual) = window::logical_size_for_test(&w);
        let ok = (actual - expect).abs() < 1.0;
        if !ok {
            all_ok = false;
        }
        eprintln!(
            "[height] {n:>2} 个活跃 → {expect:>5.0} → {actual:>5.0} {}",
            if ok { "✅" } else { "❌" }
        );
    }
    eprintln!(
        "[height] 结论: {}",
        if all_ok {
            "✅ 全部符合 clamp 预期（含 0 与 >7 边界）"
        } else {
            "❌ 有偏差"
        }
    );
}

fn run_anchor(h: &tauri::AppHandle) {
    let Some(w) = h.get_webview_window("popover") else {
        eprintln!("[anchor] 无浮窗");
        return;
    };

    let scale = w.scale_factor().unwrap_or(1.0);
    let monitor = w.current_monitor().ok().flatten();
    let (wa, mon) = match monitor {
        Some(m) => {
            let wa = m.work_area();
            (
                (
                    wa.position.x,
                    wa.position.y,
                    wa.size.width as i32,
                    wa.size.height as i32,
                ),
                (
                    m.position().x,
                    m.position().y,
                    m.size().width as i32,
                    m.size().height as i32,
                ),
            )
        }
        None => ((0, 0, 1920, 1040), (0, 0, 1920, 1080)),
    };
    let taskbar_h = (mon.3 - wa.3).max(0);
    let tray_x = wa.2 - 120;
    let tray_y = wa.3;
    let tray_w = 32;

    eprintln!(
        "[anchor] 显示器 = {}x{} @({}, {})",
        mon.2, mon.3, mon.1, mon.0
    );
    eprintln!(
        "[anchor] work_area = ({}, {}) {}x{}",
        wa.0, wa.1, wa.2, wa.3
    );
    eprintln!(
        "[anchor] 推算任务栏高度 = {taskbar_h}px（屏幕高 {}-工作区高 {}）",
        mon.3, wa.3
    );
    eprintln!(
        "[anchor] 模拟托盘矩形 = ({tray_x}, {tray_y}) {tray_w}x{taskbar_h}"
    );

    let (lw, lh) = window::logical_size_for_test(&w);
    let pw = (lw * scale).round() as i32;
    let ph = (lh * scale).round() as i32;
    let (ex, ey) =
        window::compute_anchored_position(tray_x, tray_y, tray_w, pw, ph, Some(wa));
    eprintln!("[anchor] 期望浮窗位置 = ({ex}, {ey})，尺寸 {pw}x{ph}（scale {scale}）");

    let _ = w.set_position(tauri::PhysicalPosition::new(ex, ey));
    std::thread::sleep(Duration::from_millis(400));
    let got = window::current_position(&w);
    match got {
        Some((gx, gy, _)) => {
            eprintln!("[anchor] 实际浮窗位置 = ({gx}, {gy})");
            let dx = (gx - ex).abs();
            let dy = (gy - ey).abs();
            let win_cx = gx + pw / 2;
            let tray_cx = tray_x + tray_w / 2;
            let center_err = (win_cx - tray_cx).abs();

            let clamped_right = gx + pw >= wa.0 + wa.2;
            let clamped_left = gx <= wa.0;
            let clamped = clamped_right || clamped_left;

            let vgap = tray_y - (gy + ph);

            eprintln!(
                "[anchor] 设置误差 dx={dx} dy={dy}px（应 ≤1：坐标已精确落位）"
            );
            eprintln!(
                "[anchor] 底边 {} vs 任务栏上沿 {}；垂直间隙 {vgap}px（应 =0）",
                gy + ph,
                tray_y
            );
            if clamped {
                eprintln!(
                    "[anchor] 水平: 因托盘贴{}边缘，居中会被夹回 work_area（clamp 生效，属正确行为）",
                    if clamped_right { "右" } else { "左" }
                );
                eprintln!(
                    "[anchor]        窗外右边界 {} = work_area 右界 {}",
                    gx + pw,
                    wa.0 + wa.2
                );
            } else {
                eprintln!("[anchor] 水平: 浮窗中心与托盘中心偏移={center_err}px（应 ≤1）");
            }

            let ok = dx <= 1 && dy <= 1 && vgap.abs() <= 1 && (clamped || center_err <= 1);
            eprintln!(
                "[anchor] 锚定{}",
                if ok { "✅ 通过" } else { "❌ 失败" }
            );
        }
        None => eprintln!("[anchor] ❌ 读不到实际位置"),
    }

    window::show_popover(h);
    std::thread::sleep(Duration::from_millis(800));
    window::hide_popover(h);
}
