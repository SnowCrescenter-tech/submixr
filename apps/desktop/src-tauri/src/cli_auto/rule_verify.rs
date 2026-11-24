//! 自动化规则执行、Ducking 恢复、设备记忆与配方持久化验证 CLI 模式。

use std::sync::Arc;
use std::time::Duration;

use tauri::Manager;

use crate::commands::dsp_profiles::{apply_profile, delete_profile, save_profile};
use crate::device_memory::{self, same_physical_device, DeviceRouter};
use crate::profiles;
use crate::routing_coordinator::apply_profile_impl;
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::{rule_exec, rule_runtime};

use super::{arg_value, parse_arg_u64};

pub(super) fn handle(h: &tauri::AppHandle, mode: &str) -> bool {
    let st = h.state::<Arc<AppState>>();
    match mode {
        "rule-actions" => {
            run_rule_actions(h, &st);
            true
        }
        "profile-verify" => {
            run_profile_verify(h, &st);
            true
        }
        "reset-volumes" => {
            run_reset_volumes(h, &st);
            true
        }
        "rule-restore" => {
            run_rule_restore(h, &st);
            true
        }
        "devtest" => {
            run_devtest();
            true
        }
        "apply-profile" => {
            run_apply_profile(&st);
            true
        }
        _ => false,
    }
}

fn run_rule_actions(h: &tauri::AppHandle, st: &tauri::State<'_, Arc<AppState>>) {
    let exec = rule_exec::RuleActionExecutor::new(&st.sessions);

    eprintln!("[rule] === M7-D 规则动作执行验证 ===");
    eprintln!();

    let target = 0.30f32;
    eprintln!("[rule] --- 动作 1：Ducking → {:.0}% ---", target * 100.0);
    eprintln!("[rule] 等待活跃会话出现（最多 15 秒）…");

    let mut have_sessions = false;
    for i in 0..30 {
        st.sessions.refresh();
        std::thread::sleep(Duration::from_millis(500));
        let snap = st.sessions.snapshot();
        if !snap.apps.is_empty() {
            let names: Vec<String> = snap
                .apps
                .iter()
                .map(|a| format!("{}={:.0}%", a.exe_name, a.volume * 100.0))
                .collect();
            eprintln!("[rule] 第 {} 次轮询发现会话：{}", i + 1, names.join(", "));
            have_sessions = true;
            break;
        }
    }

    if !have_sessions {
        eprintln!("[rule] ⚠️ 15 秒内没有任何活跃音频会话 —— 无法验证 Ducking");
        eprintln!("[rule]   这属于环境限制：需要有应用在发声。");
    }

    let outcome = exec.duck_all_except(0, target);
    eprintln!("[rule] 描述   : {}", outcome.description);
    eprintln!("[rule] 执行前 : {:?}", outcome.before);
    eprintln!("[rule] 读回值 : {:?}", outcome.observed);
    eprintln!("[rule] 成功   : {}", outcome.ok);
    if let Some(n) = &outcome.note {
        eprintln!("[rule] 说明   : {n}");
    }
    eprintln!();

    eprintln!("[rule] --- 动作 2：加载配方 ---");
    let prof = exec.load_profile("游戏开黑");
    eprintln!("[rule] 描述   : {}", prof.description);
    eprintln!("[rule] 读回值 : {:?}", prof.observed);
    eprintln!("[rule] 成功   : {}", prof.ok);
    eprintln!();

    eprintln!("[rule] --- 动作 3：切设备（注意铁律 13）---");
    let my_pid = std::process::id();
    let endpoint = submixr_audio::PhysicalEndpoint::enumerate()
        .ok()
        .and_then(|v| v.into_iter().next())
        .map(|e| e.device.endpoint_id)
        .unwrap_or_default();
    if endpoint.is_empty() {
        eprintln!("[rule] 跳过：没有可用渲染端点");
    } else {
        let sw = exec.switch_device(my_pid, &endpoint);
        eprintln!("[rule] 描述   : {}", sw.description);
        eprintln!("[rule] 执行前 : {:?}", sw.before);
        eprintln!("[rule] 读回值 : {:?}", sw.observed);
        eprintln!("[rule] 成功   : {}", sw.ok);
        eprintln!("[rule] 立即生效: {}", sw.takes_effect_immediately);
        if let Some(n) = &sw.note {
            eprintln!("[rule] 说明   : {n}");
        }
    }

    eprintln!();
    eprintln!("[rule] === 验证结束 ===");

    std::thread::sleep(Duration::from_millis(500));
    h.exit(0);
}

fn run_profile_verify(h: &tauri::AppHandle, st: &tauri::State<'_, Arc<AppState>>) {
    eprintln!("[prof] === 配方管理验证 ===");
    eprintln!();

    let all = profiles::list_all();
    let builtins = all.iter().filter(|p| p.is_builtin).count();
    eprintln!(
        "[prof] 步骤1 list_profiles: 共 {} 个（内置 {})",
        all.len(),
        builtins
    );
    for p in &all {
        eprintln!(
            "[prof]   {}{} — {}",
            p.name,
            if p.is_builtin { " [内置]" } else { "" },
            p.description
        );
    }
    let list_ok = builtins == 4 && !all.is_empty();

    eprintln!();
    eprintln!("[prof] 步骤2 应用「直播分轨」（降噪 100% + 2 分支 + 1 台 EQ）");
    let before = {
        let s = lock_unpoison(&st.dsp);
        (s.denoise_enabled, s.denoise_mix, s.eq_enabled, s.preamp_db)
    };
    eprintln!("[prof]   应用前 DSP: {before:?}");

    let detail = apply_profile(st.clone(), "直播分轨".to_string()).unwrap_or_else(|e| {
        eprintln!("[prof]   ❌ 应用失败：{e}");
        String::new()
    });
    eprintln!("[prof]   后端返回：");
    for line in detail.lines() {
        eprintln!("[prof]     {line}");
    }

    let after = {
        let s = lock_unpoison(&st.dsp);
        (s.denoise_enabled, s.denoise_mix, s.eq_enabled, s.preamp_db)
    };
    eprintln!("[prof]   应用后 DSP: {after:?}");

    let apply_ok = after.0 && after.1 == 100 && after.2 && (after.3 - (-2.0)).abs() < 0.01;
    eprintln!(
        "[prof]   读回判定: 降噪={} ({}%) EQ={} preamp={} → {}",
        after.0,
        after.1,
        after.2,
        after.3,
        if apply_ok { "✅" } else { "❌" }
    );

    eprintln!();
    eprintln!("[prof] 步骤3 应用「纯音乐」（降噪关闭），验证状态确实会变");
    let _ = apply_profile(st.clone(), "纯音乐".to_string());
    let after2 = {
        let s = lock_unpoison(&st.dsp);
        (s.denoise_enabled, s.denoise_mix)
    };
    let toggle_ok = !after2.0;
    eprintln!(
        "[prof]   读回: 降噪={} ({}%) → {}",
        after2.0,
        after2.1,
        if toggle_ok { "✅ 状态确实变了" } else { "❌ 没变" }
    );

    eprintln!();
    eprintln!("[prof] 步骤4 保存当前状态为配方");
    let save_name = "M9验证配方";
    let saved = save_profile(st.clone(), save_name.to_string());
    let save_ok = match &saved {
        Ok(path) => {
            let exists = std::path::Path::new(path).exists();
            eprintln!("[prof]   落盘: {path}（存在={exists}）");
            let reread = std::fs::read_to_string(path).unwrap_or_default();
            eprintln!("[prof]   文件 {} 字节", reread.len());
            exists && !reread.is_empty()
        }
        Err(e) => {
            eprintln!("[prof]   ❌ 保存失败：{e}");
            false
        }
    };

    let all2 = profiles::list_all();
    let has_user = all2.iter().any(|p| p.name == save_name && !p.is_builtin);
    eprintln!(
        "[prof]   重新 list: 共 {} 个，含用户配方={has_user}",
        all2.len()
    );

    let del_ok = match delete_profile(save_name.to_string()) {
        Ok(()) => {
            let gone = !profiles::list_all().iter().any(|p| p.name == save_name);
            eprintln!("[prof]   已删除验证配方（列表中已消失={gone}）");
            gone
        }
        Err(e) => {
            eprintln!("[prof]   ❌ 删除失败：{e}");
            false
        }
    };

    eprintln!();
    eprintln!("[prof] === 判定 ===");
    eprintln!("[prof] 1. 列表有 4 个内置预设 : {}", if list_ok { "✅" } else { "❌" });
    eprintln!("[prof] 2. 应用后读回状态正确 : {}", if apply_ok { "✅" } else { "❌" });
    eprintln!("[prof] 3. 换配方状态确实变化 : {}", if toggle_ok { "✅" } else { "❌" });
    eprintln!("[prof] 4. 保存落盘成功       : {}", if save_ok { "✅" } else { "❌" });
    eprintln!("[prof] 5. 列表含用户配方     : {}", if has_user { "✅" } else { "❌" });
    eprintln!("[prof] 6. 删除生效           : {}", if del_ok { "✅" } else { "❌" });

    let all_ok = list_ok && apply_ok && toggle_ok && save_ok && has_user && del_ok;
    eprintln!(
        "[prof] 结果: {}",
        if all_ok { "✅ 全部通过" } else { "❌ 有失败项" }
    );

    std::thread::sleep(Duration::from_millis(300));
    h.exit(if all_ok { 0 } else { 1 });
}

fn run_reset_volumes(h: &tauri::AppHandle, st: &tauri::State<'_, Arc<AppState>>) {
    st.sessions.refresh();
    std::thread::sleep(Duration::from_millis(500));
    let snap = st.sessions.snapshot();

    eprintln!("[reset] 重置 {} 个会话音量到 100%", snap.apps.len());
    for app in &snap.apps {
        eprintln!("[reset]   {} : {:.0}% → 100%", app.exe_name, app.volume * 100.0);
        st.sessions.set_volume(app.primary_hash, 1.0);
    }
    std::thread::sleep(Duration::from_millis(300));

    st.sessions.refresh();
    std::thread::sleep(Duration::from_millis(400));
    let after = st.sessions.snapshot();
    eprintln!("[reset] 读回：");
    let mut ok = true;
    for app in &after.apps {
        let good = (app.volume - 1.0).abs() <= 0.02;
        if !good {
            ok = false;
        }
        eprintln!(
            "[reset]   {} = {:.0}%{}",
            app.exe_name,
            app.volume * 100.0,
            if good { " ✅" } else { " ❌" }
        );
    }
    eprintln!(
        "[reset] 结果：{}",
        if ok { "✅ 全部 100%" } else { "❌ 有偏差" }
    );

    std::thread::sleep(Duration::from_millis(300));
    h.exit(if ok { 0 } else { 1 });
}

fn run_rule_restore(h: &tauri::AppHandle, st: &tauri::State<'_, Arc<AppState>>) {
    let exec = rule_exec::RuleActionExecutor::new(&st.sessions);
    let rt = rule_runtime::RuleRuntime::new(Vec::new());

    eprintln!("[restore] === Ducking 恢复验证 ===");
    eprintln!();

    let mut snap = st.sessions.snapshot();
    for _ in 0..30 {
        st.sessions.refresh();
        std::thread::sleep(Duration::from_millis(500));
        snap = st.sessions.snapshot();
        if !snap.apps.is_empty() {
            break;
        }
    }
    if snap.apps.is_empty() {
        eprintln!("[restore] ⚠️ 没有活跃会话，无法验证恢复");
        std::thread::sleep(Duration::from_millis(300));
        h.exit(1);
        return;
    }

    let before: Vec<(String, u32, f32)> = snap
        .apps
        .iter()
        .map(|a| (a.exe_name.clone(), a.primary_hash, a.volume))
        .collect();
    eprintln!("[restore] 步骤1 原始音量：");
    for (n, _, v) in &before {
        eprintln!("[restore]   {n} = {:.0}%", v * 100.0);
    }

    let o = exec.duck_all_except(0, 0.30);
    eprintln!("[restore] 步骤2 Ducking → 30%");
    eprintln!("[restore]   读回：{:?}", o.observed);

    let mut original = std::collections::BTreeMap::new();
    for (n, hsh, v) in &before {
        original.insert(format!("{n}#{hsh}"), *v);
    }
    let record = rule_runtime::DuckingRecord {
        triggered_by: "verify.exe".into(),
        original_volumes: original,
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    let path = rule_runtime::DuckingRecord::default_path();
    match record.save(&path) {
        Ok(()) => eprintln!("[restore] 步骤3 快照已落盘：{}", path.display()),
        Err(e) => eprintln!("[restore] 步骤3 ⚠️ 落盘失败：{e}"),
    }

    st.sessions.refresh();
    std::thread::sleep(Duration::from_millis(200));
    let after_duck = st.sessions.snapshot();
    let ducked_ok = after_duck
        .apps
        .iter()
        .all(|a| (a.volume - 0.30).abs() <= 0.02);

    let restored = rt.recover_from_crash(&st.sessions);
    st.sessions.refresh();
    std::thread::sleep(Duration::from_millis(300));

    let final_snap = st.sessions.snapshot();
    eprintln!("[restore] 步骤4 恢复后读回：");
    let mut restore_ok = true;
    for (n, hsh, orig) in &before {
        let cur = final_snap
            .apps
            .iter()
            .find(|a| a.primary_hash == *hsh)
            .map(|a| a.volume);
        match cur {
            Some(v) => {
                let diff = (v - orig).abs();
                let ok = diff <= 0.02;
                if !ok {
                    restore_ok = false;
                }
                eprintln!(
                    "[restore]   {n} = {:.0}%（原始 {:.0}%）{}",
                    v * 100.0,
                    orig * 100.0,
                    if ok { " ✅" } else { " ❌" }
                );
            }
            None => {
                eprintln!("[restore]   {n} = <会话已消失>");
            }
        }
    }

    let file_gone = !path.exists();

    eprintln!();
    eprintln!("[restore] === 判定 ===");
    eprintln!("[restore] Ducking 生效     : {ducked_ok}");
    eprintln!("[restore] 恢复读回一致     : {restore_ok}");
    eprintln!("[restore] 落盘文件已清理   : {file_gone}");
    eprintln!("[restore] 恢复记录存在     : {}", restored.is_some());
    eprintln!(
        "[restore] 结果：{}",
        if ducked_ok && restore_ok && file_gone {
            "✅ 全部通过"
        } else {
            "❌ 有失败项"
        }
    );

    std::thread::sleep(Duration::from_millis(300));
    h.exit(if ducked_ok && restore_ok && file_gone { 0 } else { 1 });
}

fn run_devtest() {
    let mut r = DeviceRouter::new();
    let secs = parse_arg_u64("--secs", 30);

    let eps = match submixr_audio::PhysicalEndpoint::enumerate() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[dev] ❌ 枚举失败: {e}");
            return;
        }
    };
    let devices: Vec<submixr_audio::DeviceFingerprint> = eps
        .iter()
        .map(|e| submixr_audio::DeviceFingerprint::from_device(&e.device))
        .collect();
    eprintln!("[dev] 初始在线设备 = {} 个", devices.len());
    for d in &devices {
        eprintln!(
            "[dev]   {} cid={}",
            d.friendly_alias,
            if device_memory::is_usable_container_id(&d.container_id) {
                &d.container_id
            } else {
                "<哨兵/不可用>"
            }
        );
    }
    if devices.is_empty() {
        eprintln!("[dev] ❌ 无设备");
        return;
    }

    let want = arg_value("--target");
    let target = match &want {
        Some(sub) => devices
            .iter()
            .find(|d| d.friendly_alias.contains(sub.as_str()))
            .cloned()
            .unwrap_or_else(|| devices[0].clone()),
        None => devices[0].clone(),
    };
    eprintln!("[dev] 记忆目标 = {}", target.friendly_alias);

    r.update_presence(devices.clone(), Some(devices[0].clone()));
    r.remember("test.exe", target.clone(), 1);
    eprintln!("[dev] 已记住 test.exe → {}", target.friendly_alias);
    let d0 = r.decide("test.exe");
    eprintln!(
        "[dev] 初始决策: endpoint={} degraded={} reason={:?}",
        d0.endpoint_id, d0.degraded, d0.reason
    );

    eprintln!("[dev] 开始监视 {secs}s，请在此期间**拔掉/插回**一个 USB 音频设备…");
    let mut prev: Vec<_> = devices.clone();
    let start = std::time::Instant::now();
    while start.elapsed().as_secs() < secs {
        std::thread::sleep(Duration::from_millis(1000));
        let Ok(now_eps) = submixr_audio::PhysicalEndpoint::enumerate() else {
            continue;
        };
        let now: Vec<submixr_audio::DeviceFingerprint> = now_eps
            .iter()
            .map(|e| submixr_audio::DeviceFingerprint::from_device(&e.device))
            .collect();
        if now.len() != prev.len() {
            let removed: Vec<_> = prev
                .iter()
                .filter(|p| !now.iter().any(|n| same_physical_device(p, n)))
                .collect();
            let added: Vec<_> = now
                .iter()
                .filter(|n| !prev.iter().any(|p| same_physical_device(p, n)))
                .collect();
            eprintln!("[dev] ★ 设备变化: {} → {} 个", prev.len(), now.len());
            for x in &removed {
                eprintln!("[dev]   - 移除: {}", x.friendly_alias);
            }
            for x in &added {
                eprintln!("[dev]   + 新增: {}", x.friendly_alias);
            }

            let reconnected = r.update_presence(now.clone(), now.first().cloned());
            if !reconnected.is_empty() {
                for x in &reconnected {
                    eprintln!("[dev]   ↻ 重连: {}", x.friendly_alias);
                }
                let rec = r.recoveries_for(&reconnected);
                if !rec.is_empty() {
                    eprintln!("[dev]   ✅ 恢复 {} 条路由: {:?}", rec.len(), rec);
                }
            }
            let dd = r.decide("test.exe");
            eprintln!(
                "[dev]   当前决策: endpoint={} degraded={} reason={:?}",
                dd.endpoint_id, dd.degraded, dd.reason
            );
            prev = now;
        }
    }
    eprintln!(
        "[dev] 结束。降级次数={} 恢复次数={}",
        r.degradation_count(),
        r.recovery_count()
    );
}

fn run_apply_profile(st: &Arc<AppState>) {
    let name = arg_value("--name").unwrap_or_else(|| "直播分轨".to_string());

    eprintln!("[profile] === 应用配方「{name}」 ===");
    let before = {
        let s = lock_unpoison(&st.dsp);
        (s.denoise_enabled, s.denoise_mix, s.eq_enabled)
    };
    eprintln!(
        "[profile] 应用前：降噪={} mix={} EQ={}",
        before.0, before.1, before.2
    );

    match apply_profile_impl(st, &name) {
        Ok(report) => {
            eprintln!("[profile] {report}");
        }
        Err(e) => {
            eprintln!("[profile] ❌ {e}");
            std::thread::sleep(Duration::from_millis(300));
            return;
        }
    }

    let after = {
        let s = lock_unpoison(&st.dsp);
        (s.denoise_enabled, s.denoise_mix, s.eq_enabled)
    };
    eprintln!(
        "[profile] 应用后：降噪={} mix={} EQ={}",
        after.0, after.1, after.2
    );

    std::thread::sleep(Duration::from_millis(800));
    let mic = st.audio_engine.mic_status();
    let want_mic = after.1 > 0 || after.2;
    eprintln!("[profile] === 判定 ===");
    if want_mic {
        if mic.running {
            eprintln!(
                "[profile] 麦克风链路 ✅ 已随配方启动（捕获 {} 帧）",
                mic.captured_frames
            );
        } else {
            eprintln!(
                "[profile] 麦克风链路 ⚠️ 未启动（预期降级）：{}",
                mic.reason.as_deref().unwrap_or("原因未知")
            );
        }
    } else {
        eprintln!("[profile] 配方未启用降噪/EQ，麦克风链路不需要启动 ✅");
    }
    std::thread::sleep(Duration::from_millis(300));
}
