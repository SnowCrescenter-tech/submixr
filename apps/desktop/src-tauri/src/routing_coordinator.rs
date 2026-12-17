//! 多设备路由协调、设备枚举缓存、DSP 下发防抖、配方落地与虚拟音频子系统调度。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use tauri::Emitter;

use crate::app_routing;
use crate::app_settings;
use crate::audio_engine;
use crate::debug_log;
use crate::driver_status;
use crate::dto::{AppRow, AppTargetStatusDto, BranchGain, DeviceOption, VirtualAudioStatusDto};
use crate::matrix_engine;
use crate::mirror_engine;
use crate::platform::process::{
    display_name_for_exe, exe_path_for_pid, friendly_name_for_exe_path, is_current_app_process,
    running_processes_snapshot,
};
use crate::policy;
use crate::profiles;
use crate::runtime_util::lock_unpoison;
use crate::session::{AggregatedApp, SessionState};
use crate::state::{AppState, DspSettings};
use crate::system_audio;
use crate::tray::sync_tray_icon;
use crate::virtual_audio;

/// 通用后台防抖线程唤醒器：合并连续高频调节（分路增益、EQ 曲线等），静默满 `delay_ms` 后执行且不丢尾次更新。
fn spawn_debounced_job(
    gen: &'static AtomicU64,
    pending: &'static AtomicBool,
    thread_name: &str,
    delay_ms: u64,
    state: &Arc<AppState>,
    action: fn(&Arc<AppState>),
) {
    gen.fetch_add(1, Ordering::SeqCst);
    if pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let st = Arc::clone(state);
    std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || loop {
            let seen = gen.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(delay_ms));
            if gen.load(Ordering::SeqCst) != seen {
                continue;
            }
            action(&st);
            pending.store(false, Ordering::SeqCst);
            if gen.load(Ordering::SeqCst) != seen && !pending.swap(true, Ordering::SeqCst) {
                continue;
            }
            break;
        })
        .ok();
}

/// 延迟落盘自定义应用路由的增益与延迟改动。
pub fn schedule_routes_save(state: &Arc<AppState>) {
    static SAVE_GEN: AtomicU64 = AtomicU64::new(0);
    static SAVE_PENDING: AtomicBool = AtomicBool::new(false);

    fn persist_routes(st: &Arc<AppState>) {
        let mgr = lock_unpoison(&st.app_routes);
        if let Err(e) = mgr.save_to(&app_routing::routes_path()) {
            eprintln!("[routing] 保存路由增益/延迟失败：{e}");
            debug_log::error("route", format!("保存路由增益/延迟失败：{e}"));
        }
    }

    spawn_debounced_job(
        &SAVE_GEN,
        &SAVE_PENDING,
        "submixr-routes-save",
        300,
        state,
        persist_routes,
    );
}

/// 刷新设备缓存（会做一次 WASAPI 枚举，仅在显式刷新时调用）。
pub fn refresh_device_cache(state: &Arc<AppState>) {
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    state
        .router
        .set_online(eps.iter().map(|e| e.device.endpoint_id.clone()).collect());
    *lock_unpoison(&state.device_cache) = eps;
}

/// 从缓存生成设备选项 DTO（零 WASAPI 开销）。
#[must_use]
pub fn cached_device_options(state: &Arc<AppState>) -> Vec<DeviceOption> {
    let cache = lock_unpoison(&state.device_cache);
    state
        .router
        .snapshot()
        .branches
        .iter()
        .enumerate()
        .map(|(i, b)| DeviceOption {
            index: i,
            label: b.label.clone(),
            endpoint_id: b.fingerprint.endpoint_id.clone(),
            online: cache
                .iter()
                .any(|e| e.device.endpoint_id == b.fingerprint.endpoint_id),
        })
        .collect()
}

pub fn display_name_from_exe(exe_name: &str) -> String {
    let trimmed = exe_name.trim();
    if trimmed.len() > 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe") {
        trimmed[..trimmed.len() - 4].to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn online_physical_from_eps(
    eps: &[submixr_audio::EndpointInfo],
) -> Vec<app_routing::OnlinePhysicalDevice> {
    eps.iter()
        .filter(|e| audio_engine::is_target_endpoint(e.name()))
        .map(|e| app_routing::OnlinePhysicalDevice {
            fingerprint: submixr_audio::DeviceFingerprint::from_device(&e.device),
            label: e.device.friendly_name.clone(),
        })
        .collect()
}

/// 收集当前后台在途进程按小写可执行文件名分组的 `(原始名, 已排序去重 PID 列表)`（已排除 Submixr 自身）。
fn collect_running_exe_pids() -> HashMap<String, (String, Vec<u32>)> {
    let mut map: HashMap<String, (String, Vec<u32>)> = HashMap::new();
    for (pid, name) in running_processes_snapshot() {
        if pid == 0 || is_current_app_process(pid, Some(&name)) {
            continue;
        }
        let key = app_routing::normalize_exe_key(&name);
        if key.is_empty() {
            continue;
        }
        let entry = map.entry(key).or_insert_with(|| (name, Vec::new()));
        if !entry.1.contains(&pid) {
            entry.1.push(pid);
        }
    }
    for (_, pids) in map.values_mut() {
        pids.sort_unstable();
    }
    map
}

/// 结合可执行文件路径与历史持久化友好名解析展示名（优先 PE 友好名，次选持久化友好名，最后去 `.exe`）。
#[must_use]
pub fn resolve_app_display_name(
    exe_name: &str,
    exe_path: Option<&str>,
    stored_display_name: Option<&str>,
) -> String {
    if let Some(pe_name) = exe_path.and_then(friendly_name_for_exe_path) {
        return pe_name;
    }
    if let Some(stored) = stored_display_name.map(str::trim).filter(|s| !s.is_empty()) {
        return stored.to_string();
    }
    display_name_for_exe(exe_name, None)
}

/// 解析默认物理设备并组装面向前端的 `AppRow` 视图对象。
pub fn build_app_row(
    state: &Arc<AppState>,
    a: &AggregatedApp,
    mgr: &app_routing::AppRouteManager,
    online_phys: &[app_routing::OnlinePhysicalDevice],
    default_phys: Option<&app_routing::OnlinePhysicalDevice>,
    mem_routed_ep: Option<String>,
) -> AppRow {
    let resolved = mgr.resolve_for(&a.exe_name, online_phys, default_phys);
    let mode_str = match resolved.mode {
        app_routing::RouteMode::Default => "default",
        app_routing::RouteMode::Single => "single",
        app_routing::RouteMode::Multi => "multi",
        app_routing::RouteMode::Fallback => "fallback",
    }
    .to_string();

    let effective_targets: Vec<AppTargetStatusDto> = resolved
        .effective_targets
        .iter()
        .map(|t| AppTargetStatusDto {
            endpoint_id: t.endpoint_id.clone(),
            label: t.label.clone(),
            gain: t.gain,
            delay_ms: t.delay_ms,
            online: t.online,
            is_fallback: t.is_fallback,
        })
        .collect();

    let desired_targets: Vec<AppTargetStatusDto> = resolved
        .desired_targets
        .iter()
        .map(|spec| {
            let matched = app_routing::match_online_device(&spec.fingerprint, online_phys);
            AppTargetStatusDto {
                endpoint_id: matched
                    .map(|m| m.fingerprint.endpoint_id.clone())
                    .unwrap_or_else(|| spec.fingerprint.endpoint_id.clone()),
                label: matched
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| spec.label.clone()),
                gain: spec.gain,
                delay_ms: spec.delay_ms,
                online: matched.is_some(),
                is_fallback: false,
            }
        })
        .collect();

    let active_labels: Vec<String> = effective_targets.iter().map(|t| t.label.clone()).collect();

    let routed_endpoint_id = match resolved.mode {
        app_routing::RouteMode::Single => effective_targets.first().map(|t| t.endpoint_id.clone()),
        app_routing::RouteMode::Multi | app_routing::RouteMode::Fallback => mem_routed_ep,
        app_routing::RouteMode::Default => None,
    };

    let branch_gains: Vec<BranchGain> = effective_targets
        .iter()
        .enumerate()
        .map(|(k, t)| BranchGain {
            index: k,
            label: t.label.clone(),
            ratio: t.gain as f64,
            effective: (a.volume as f64) * (t.gain as f64),
            delay_ms: t.delay_ms,
        })
        .collect();

    let multi_out = desired_targets.len() >= 2 || effective_targets.len() >= 2;
    let session_state = if a.state == SessionState::Active {
        "active"
    } else {
        "inactive"
    }
    .to_string();
    let exe_key = app_routing::normalize_exe_key(&a.exe_name);
    let mirror_st = state.mirror_engine.status_for(&exe_key);
    let process_loopback_supported =
        crate::window::windows_build_number() >= submixr_audio::loopback::MIN_PROCESS_LOOPBACK_BUILD;
    let driver_ready = lock_unpoison(&state.virt_audio)
        .as_ref()
        .is_some_and(|s| s.status().is_available());
    let waiting_driver = resolved.mode == app_routing::RouteMode::Multi
        && resolved.strategy == app_routing::MultiOutStrategy::VirtualCable
        && !driver_ready;
    let stored_name = mgr.get(&a.exe_name).and_then(|r| r.display_name.as_deref());
    let display_name = resolve_app_display_name(&a.exe_name, a.exe_path.as_deref(), stored_name);

    AppRow {
        hash: a.primary_hash,
        exe_name: a.exe_name.clone(),
        display_name,
        exe_readable: a.exe_readable,
        exe_path: a.exe_path.clone(),
        icon_data_url: state.icon_cache.get_or_extract(a.exe_path.as_deref()),
        session_count: a.session_count,
        pid: a.pid,
        routed_endpoint_id,
        active: a.state == SessionState::Active,
        has_session: true,
        session_state,
        session_volume: a.volume,
        session_muted: a.muted,
        multi_out,
        route_mode: mode_str,
        multi_out_strategy: resolved.strategy.as_str().to_string(),
        assigned_cable: resolved.assigned_cable,
        active_render_endpoint_id: a.render_endpoint_id.clone(),
        loopback_backend: mirror_st.and_then(|s| s.backend),
        process_loopback_supported,
        active_labels,
        offline_labels: resolved.offline_labels,
        effective_targets,
        desired_targets,
        degraded: resolved.degraded,
        notice: resolved.notice,
        driver_ready,
        waiting_driver,
        branch_gains,
    }
}

/// 根据缓存或最新枚举计算全局路由矩阵并应用到 Windows AudioPolicy 与矩阵引擎。
pub fn reconcile_routes_inner(state: &Arc<AppState>, refresh_wasapi: bool) {
    let _reconcile_guard = lock_unpoison(&state.reconcile_lock);

    let required_cables = {
        let mut set = lock_unpoison(&state.app_routes).required_cables();
        set.insert(0);
        set
    };
    if let Ok(guard) = state.virt_audio.lock() {
        if let Some(sub) = guard.as_ref() {
            sub.sync_needed_cables(required_cables);
        }
    }

    let all_render_eps = if refresh_wasapi {
        let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
        *lock_unpoison(&state.device_cache) = eps.clone();
        let def_raw = system_audio::get_default_render();
        let online_tmp = online_physical_from_eps(&eps);
        let phys_def = def_raw
            .as_ref()
            .and_then(|id| online_tmp.iter().find(|d| &d.fingerprint.endpoint_id == id))
            .or_else(|| online_tmp.first())
            .map(|d| d.fingerprint.endpoint_id.clone());
        *lock_unpoison(&state.default_render_cache) = phys_def;
        eps
    } else {
        lock_unpoison(&state.device_cache).clone()
    };

    let online_phys = online_physical_from_eps(&all_render_eps);
    let def_id_opt = lock_unpoison(&state.default_render_cache).clone();
    let default_phys = def_id_opt
        .as_ref()
        .and_then(|id| online_phys.iter().find(|d| &d.fingerprint.endpoint_id == id))
        .or_else(|| online_phys.first())
        .cloned();

    let mut cable_ep_map: HashMap<usize, String> = HashMap::new();
    let mut ep_name_map: HashMap<String, String> = HashMap::new();
    for ep in &all_render_eps {
        ep_name_map.insert(ep.device.endpoint_id.clone(), ep.device.friendly_name.clone());
        if audio_engine::is_our_endpoint_name(ep.name()) {
            for idx in 0..app_settings::MAX_CABLE_COUNT {
                let prod = submixr_virt::branding::product_name(idx + 1);
                if ep.name().contains(&prod) {
                    cable_ep_map.insert(idx, ep.device.endpoint_id.clone());
                    break;
                }
            }
        }
    }

    let snap = state.sessions.snapshot();
    let blacklist = lock_unpoison(&state.settings).blacklist_set();
    let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
    let prefer_process_loopback =
        crate::window::windows_build_number() >= submixr_audio::loopback::MIN_PROCESS_LOOPBACK_BUILD;

    let mut plan = matrix_engine::MatrixPlan::new();
    let mut mirror_plan = mirror_engine::MirrorPlan::new();
    let mut desired_policy: Vec<(u32, Option<String>, bool, bool)> = Vec::new();
    let applied_snap = lock_unpoison(&state.last_applied_bindings).clone();
    let mut active_render_map: HashMap<String, Option<String>> = HashMap::new();
    for a in &snap.apps {
        let key = app_routing::normalize_exe_key(&a.exe_name);
        if !key.is_empty() {
            active_render_map.insert(key, a.render_endpoint_id.clone());
        }
    }

    {
        let mgr = lock_unpoison(&state.app_routes);
        let all_routes = mgr.all_routes();
        let running_map = if all_routes.is_empty() {
            HashMap::new()
        } else {
            collect_running_exe_pids()
        };

        let mut route_subjects: Vec<(String, Vec<u32>)> = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();

        for app in &snap.apps {
            if is_current_app_process(app.pid, Some(&app.exe_name)) {
                continue;
            }
            let key = app_routing::normalize_exe_key(&app.exe_name);
            let mut pids: Vec<u32> = if !app.pids.is_empty() {
                app.pids.iter().copied().filter(|&p| p > 0).collect()
            } else if app.pid > 0 {
                vec![app.pid]
            } else {
                Vec::new()
            };
            // 黑名单应用不参与路由矩阵：若历史上残留自定义端点绑定，同步释放回系统默认
            if !key.is_empty() && blacklist.contains(&key) {
                for p in pids {
                    if applied_snap.get(&p).and_then(|v| v.as_ref()).is_some() {
                        desired_policy.push((p, None, false, false));
                    }
                }
                continue;
            }
            // 若该应用配置了自定义路由，合并全系统在途同名进程全部 PID（防止切流后派生的新音频子进程漏绑定）
            if !key.is_empty() {
                seen_keys.insert(key.clone());
                if mgr.get(&key).is_some() {
                    if let Some((_, live_pids)) = running_map.get(&key) {
                        for &lp in live_pids {
                            if lp > 0 && !pids.contains(&lp) {
                                pids.push(lp);
                            }
                        }
                    }
                }
            }
            route_subjects.push((app.exe_name.clone(), pids));
        }

        if !all_routes.is_empty() {
            for route in all_routes {
                let key = app_routing::normalize_exe_key(&route.exe_name);
                if key.is_empty()
                    || blacklist.contains(&key)
                    || is_current_app_process(0, Some(&route.exe_name))
                    || !seen_keys.insert(key.clone())
                {
                    continue;
                }
                if let Some((_, pids)) = running_map.get(&key) {
                    route_subjects.push((route.exe_name, pids.clone()));
                }
            }
        }

        for (exe_name, pids) in route_subjects {
            let resolved = mgr.resolve_for(&exe_name, &online_phys, default_phys.as_ref());
            let is_custom = mgr.get(&exe_name).is_some();
            let first_pid = pids.first().copied().unwrap_or(0);

            let mut waiting_virtual_ep = false;
            let mut is_virtual_target = false;
            let target_win_ep: Option<String> = match resolved.mode {
                app_routing::RouteMode::Default => None,
                app_routing::RouteMode::Fallback => {
                    if let (Some(c), Some(Some(prev_ep))) =
                        (resolved.assigned_cable, applied_snap.get(&first_pid))
                    {
                        if cable_ep_map.get(&c) == Some(prev_ep) {
                            if let Some(def) = &default_phys {
                                plan.entry(def.fingerprint.endpoint_id.clone())
                                    .or_default()
                                    .push(matrix_engine::MatrixFeed {
                                        cable_idx: c,
                                        gain: 1.0,
                                        delay_ms: 0,
                                    });
                            }
                        }
                    }
                    None
                }
                app_routing::RouteMode::Single => {
                    resolved.effective_targets.first().map(|t| t.endpoint_id.clone())
                }
                app_routing::RouteMode::Multi => {
                    if resolved.strategy == app_routing::MultiOutStrategy::LoopbackMirror {
                        let key = app_routing::normalize_exe_key(&exe_name);
                        // 确定应用原生发声物理主设备（仅接受真实在线物理设备，排除虚拟线缆）
                        let session_phys_ep = active_render_map
                            .get(&key)
                            .and_then(|opt| opt.as_ref())
                            .filter(|ep_id| {
                                online_phys
                                    .iter()
                                    .any(|d| d.fingerprint.endpoint_id.eq_ignore_ascii_case(ep_id))
                            })
                            .cloned();
                        let source_ep = session_phys_ep
                            .or_else(|| {
                                default_phys
                                    .as_ref()
                                    .map(|d| d.fingerprint.endpoint_id.clone())
                            })
                            .or_else(|| {
                                resolved
                                    .effective_targets
                                    .first()
                                    .map(|t| t.endpoint_id.clone())
                            });
                        let secondary = mirror_engine::resolve_mirror_secondary_targets(
                            &resolved.effective_targets,
                            source_ep.as_deref(),
                        );
                        if !secondary.is_empty() && (first_pid > 0 || source_ep.is_some()) {
                            mirror_plan.insert(
                                key.clone(),
                                mirror_engine::MirrorTaskSpec {
                                    exe_key: key,
                                    exe_name: exe_name.clone(),
                                    target_pid: first_pid,
                                    source_endpoint_id: source_ep,
                                    prefer_process_loopback,
                                    targets: secondary
                                        .into_iter()
                                        .map(|t| mirror_engine::MirrorTargetSpec {
                                            endpoint_id: t.endpoint_id,
                                            label: t.label,
                                            gain: t.gain,
                                            delay_ms: t.delay_ms,
                                        })
                                        .collect(),
                                },
                            );
                        }
                        // 镜像模式不强迫修改应用自身绑定，释放先前可能写过的虚拟线缆重定向
                        None
                    } else if let Some(c) = resolved.assigned_cable {
                        if let Some(vep) = cable_ep_map.get(&c) {
                            for t in &resolved.effective_targets {
                                plan.entry(t.endpoint_id.clone())
                                    .or_default()
                                    .push(matrix_engine::MatrixFeed {
                                        cable_idx: c,
                                        gain: t.gain,
                                        delay_ms: t.delay_ms,
                                    });
                            }
                            is_virtual_target = true;
                            Some(vep.clone())
                        } else {
                            // 虚拟线缆尚未在 WASAPI 注册就绪前，不抢跑打开空线缆物理输出分支，待拓扑回调一并切流
                            waiting_virtual_ep = true;
                            debug_log::warn(
                                "route",
                                format!(
                                    "应用 {} 的虚拟通道 {:02} 尚未在 WASAPI 中出现，暂保留已有进程绑定等待注册完成",
                                    exe_name,
                                    c + 1
                                ),
                            );
                            None
                        }
                    } else {
                        resolved.effective_targets.first().map(|t| t.endpoint_id.clone())
                    }
                }
            };

            if !waiting_virtual_ep {
                for p in pids {
                    if p > 0 {
                        desired_policy.push((p, target_win_ep.clone(), is_custom, is_virtual_target));
                    }
                }
            }
        }
    }

    let mut updates: Vec<(u32, Option<String>)> = Vec::new();
    let mut update_descs: Vec<String> = Vec::new();
    let apply_one_policy = |pid: u32,
                            want_ep: Option<&String>,
                            is_custom: bool,
                            updates: &mut Vec<(u32, Option<String>)>,
                            update_descs: &mut Vec<String>| {
        let prev = applied_snap.get(&pid).cloned().flatten();
        match (want_ep, is_custom) {
            (Some(target_ep), _) => {
                if prev.as_ref() != Some(target_ep) {
                    if let Err(e) = policy::set_persisted_endpoint(pid, target_ep) {
                        eprintln!("[routing] pid={pid} 定向失败：{e}");
                        debug_log::warn("route", format!("pid={pid} 定向至 {target_ep} 失败：{e}"));
                    } else {
                        let label = ep_name_map
                            .get(target_ep)
                            .map(String::as_str)
                            .unwrap_or(target_ep);
                        update_descs.push(format!("pid={pid}->{label}"));
                        updates.push((pid, Some(target_ep.clone())));
                    }
                }
            }
            (None, true) => {
                if !applied_snap.contains_key(&pid) || prev.is_some() {
                    if let Err(e) = policy::restore_system_default(pid) {
                        debug_log::warn("route", format!("pid={pid} 回退清理默认端点失败：{e}"));
                    }
                    update_descs.push(format!("pid={pid}->系统默认"));
                    updates.push((pid, None));
                }
            }
            (None, false) => {
                if prev.is_some() {
                    if let Err(e) = policy::restore_system_default(pid) {
                        debug_log::warn("route", format!("pid={pid} 释放端点重定向失败：{e}"));
                    }
                    update_descs.push(format!("pid={pid}->释放"));
                    updates.push((pid, None));
                }
            }
        }
    };

    // 先将切入多设备的应用迁至虚拟线缆释放原物理设备（避免独占应用在矩阵打开瞬间触发 DEVICE_IN_USE）
    let mut migrated_to_virtual = false;
    for &(pid, ref want_ep, is_custom, is_virtual_target) in &desired_policy {
        if is_virtual_target {
            let before_len = updates.len();
            apply_one_policy(pid, want_ep.as_ref(), is_custom, &mut updates, &mut update_descs);
            if updates.len() > before_len {
                migrated_to_virtual = true;
            }
        }
    }
    if migrated_to_virtual {
        // 给予 Windows AudioSrv 与目标应用短暂迁移窗口以释放原物理输出设备，消除勾选顺序敏感竞态
        std::thread::sleep(Duration::from_millis(120));
    }

    state.matrix_engine.apply_plan(plan, &all_render_eps);
    state
        .mirror_engine
        .apply_plan(mirror_plan, &all_render_eps, buffer_ms);

    for (pid, want_ep, is_custom, is_virtual_target) in desired_policy {
        if !is_virtual_target {
            apply_one_policy(pid, want_ep.as_ref(), is_custom, &mut updates, &mut update_descs);
        }
    }

    if !updates.is_empty() {
        debug_log::info(
            "route",
            format!(
                "坐标协同下发了 {} 项进程端点重定向：[{}]",
                updates.len(),
                update_descs.join(", ")
            ),
        );
        let mut map = lock_unpoison(&state.last_applied_bindings);
        for (pid, ep) in updates {
            map.insert(pid, ep);
        }
    }
}

/// 获取在线物理设备与默认物理设备快照并生成全部应用行视图（合并 WASAPI 会话与后台已选输出设备待机应用）。
#[must_use]
pub fn build_current_app_rows(state: &Arc<AppState>) -> Vec<AppRow> {
    build_current_app_rows_inner(state, true)
}

/// 仅基于当前 WASAPI 活跃/非活跃音频会话生成应用行（供托盘浮窗使用，零进程快照与零注册表扫描开销）。
#[must_use]
pub fn build_active_session_app_rows(state: &Arc<AppState>) -> Vec<AppRow> {
    build_current_app_rows_inner(state, false)
}

fn build_current_app_rows_inner(state: &Arc<AppState>, include_standby: bool) -> Vec<AppRow> {
    let eps = lock_unpoison(&state.device_cache).clone();
    let online_phys = online_physical_from_eps(&eps);
    let def_id_opt = lock_unpoison(&state.default_render_cache).clone();
    let default_phys = def_id_opt
        .as_ref()
        .and_then(|id| online_phys.iter().find(|d| &d.fingerprint.endpoint_id == id))
        .or_else(|| online_phys.first())
        .cloned();

    let snap = state.sessions.snapshot();
    let blacklist = lock_unpoison(&state.settings).blacklist_set();
    let applied = lock_unpoison(&state.last_applied_bindings).clone();
    let mgr = lock_unpoison(&state.app_routes);

    let mut rows: Vec<AppRow> = Vec::with_capacity(snap.apps.len());
    let mut seen_exe: HashSet<String> = HashSet::new();

    for a in &snap.apps {
        if is_current_app_process(a.pid, Some(&a.exe_name)) {
            continue;
        }
        let key = app_routing::normalize_exe_key(&a.exe_name);
        if !key.is_empty() && blacklist.contains(&key) {
            continue;
        }
        if !key.is_empty() {
            seen_exe.insert(key);
        }
        let bound = applied.get(&a.pid).cloned().flatten();
        rows.push(build_app_row(
            state,
            a,
            &mgr,
            &online_phys,
            default_phys.as_ref(),
            bound,
        ));
    }

    if include_standby {
        let running_map = collect_running_exe_pids();

        // 补充通道 A：已在 Submixr 配置自定义输出路线且当前在后台运行的应用（即使尚未开始发声）
        for route in mgr.all_routes() {
            let key = app_routing::normalize_exe_key(&route.exe_name);
            if key.is_empty()
                || blacklist.contains(&key)
                || is_current_app_process(0, Some(&route.exe_name))
                || seen_exe.contains(&key)
            {
                continue;
            }
            let Some((live_name, pids)) = running_map.get(&key) else {
                continue;
            };
            let pid = pids
                .iter()
                .copied()
                .find(|&p| exe_path_for_pid(p).is_some())
                .unwrap_or(pids[0]);
            let exe_path = exe_path_for_pid(pid);
            let synthetic = AggregatedApp {
                exe_name: if route.exe_name.trim().is_empty() {
                    live_name.clone()
                } else {
                    route.exe_name.clone()
                },
                exe_path,
                exe_readable: true,
                primary_hash: 0,
                pid,
                pids: pids.clone(),
                volume: 1.0,
                muted: false,
                session_count: 0,
                state: SessionState::Inactive,
                child_hashes: Vec::new(),
                child_volumes: Vec::new(),
                peak: 0.0,
                render_endpoint_id: None,
            };
            let bound = applied.get(&pid).cloned().flatten();
            let mut row = build_app_row(
                state,
                &synthetic,
                &mgr,
                &online_phys,
                default_phys.as_ref(),
                bound,
            );
            row.has_session = false;
            row.session_state = "standby".to_string();
            rows.push(row);
            seen_exe.insert(key);
        }

        // 补充通道 B：已在 Windows「应用音量和设备首选项」指定物理输出设备且正在后台运行的应用
        for entry in policy::list_windows_persisted_render_endpoints() {
            let key = app_routing::normalize_exe_key(&entry.exe_name);
            if key.is_empty()
                || blacklist.contains(&key)
                || is_current_app_process(0, Some(&entry.exe_name))
                || seen_exe.contains(&key)
            {
                continue;
            }
            let Some((live_name, pids)) = running_map.get(&key) else {
                continue;
            };
            let mut matched_pid: Option<(u32, Option<String>)> = None;
            let mut any_path_readable = false;
            for &p in pids {
                if let Some(dos_path) = exe_path_for_pid(p) {
                    any_path_readable = true;
                    if policy::same_nt_and_dos_exe_path(&entry.nt_exe_path, &dos_path) {
                        matched_pid = Some((p, Some(dos_path)));
                        break;
                    }
                }
            }
            if matched_pid.is_none() && !any_path_readable {
                matched_pid = Some((pids[0], None));
            }
            let Some((pid, exe_path)) = matched_pid else {
                continue;
            };
            let Some(dev) = online_phys
                .iter()
                .find(|d| d.fingerprint.endpoint_id.eq_ignore_ascii_case(&entry.endpoint_id))
            else {
                continue;
            };

            let icon_data_url = state.icon_cache.get_or_extract(exe_path.as_deref());
            let display_name = resolve_app_display_name(live_name, exe_path.as_deref(), None);
            let process_loopback_supported = crate::window::windows_build_number()
                >= submixr_audio::loopback::MIN_PROCESS_LOOPBACK_BUILD;
            let driver_ready = lock_unpoison(&state.virt_audio)
                .as_ref()
                .is_some_and(|s| s.status().is_available());
            rows.push(AppRow {
                hash: 0,
                exe_name: live_name.clone(),
                display_name,
                exe_readable: true,
                exe_path,
                icon_data_url,
                session_count: 0,
                pid,
                routed_endpoint_id: Some(dev.fingerprint.endpoint_id.clone()),
                active: false,
                has_session: false,
                session_state: "standby".to_string(),
                session_volume: 1.0,
                session_muted: false,
                multi_out: false,
                route_mode: "single".to_string(),
                multi_out_strategy: app_routing::MultiOutStrategy::VirtualCable
                    .as_str()
                    .to_string(),
                assigned_cable: None,
                active_render_endpoint_id: Some(dev.fingerprint.endpoint_id.clone()),
                loopback_backend: None,
                process_loopback_supported,
                active_labels: vec![dev.label.clone()],
                offline_labels: Vec::new(),
                effective_targets: vec![AppTargetStatusDto {
                    endpoint_id: dev.fingerprint.endpoint_id.clone(),
                    label: dev.label.clone(),
                    gain: 1.0,
                    delay_ms: 0,
                    online: true,
                    is_fallback: false,
                }],
                desired_targets: Vec::new(),
                degraded: false,
                notice: Some(
                    "检测到该应用已在系统中指定输出设备，勾选下方设备可交由 Submixr 统一管理或多设备同播"
                        .to_string(),
                ),
                driver_ready,
                waiting_driver: false,
                branch_gains: Vec::new(),
            });
            seen_exe.insert(key);
        }
    }

    rows.sort_by(|a, b| {
        let rank = |st: &str| match st {
            "active" => 0u8,
            "inactive" => 1,
            "standby" => 2,
            _ => 3,
        };
        rank(&a.session_state)
            .cmp(&rank(&b.session_state))
            .then_with(|| {
                a.exe_name
                    .to_ascii_lowercase()
                    .cmp(&b.exe_name.to_ascii_lowercase())
            })
    });
    rows
}

/// 从 `VirtualAudioSubsystem` 状态构建前端 DTO。
#[must_use]
pub fn to_virtual_audio_dto(
    sub: Option<&virtual_audio::VirtualAudioSubsystem>,
    max_cables: usize,
) -> VirtualAudioStatusDto {
    let repair_payload_ok = driver_status::find_repair_driver_payload().is_some();
    match sub {
        None => VirtualAudioStatusDto {
            status: "not_started".into(),
            available: false,
            message: "虚拟音频尚未启动".into(),
            detail: None,
            repairable: repair_payload_ok,
            cable_count: 0,
            max_cables,
            dynamic_mode: true,
            port: 0,
        },
        Some(subsystem) => {
            let st = subsystem.status();
            let (cables, port) = match &st {
                virtual_audio::VirtualAudioStatus::Ready { cables, port } => (*cables, *port),
                _ => (0, 0),
            };
            VirtualAudioStatusDto {
                status: st.status_code().into(),
                available: st.is_available(),
                message: st.user_message().into(),
                detail: st.detail(),
                repairable: st.is_repairable_kind() && repair_payload_ok,
                cable_count: cables,
                max_cables,
                dynamic_mode: true,
                port,
            }
        }
    }
}

/// 按方案 B 启动动态虚拟音频子系统并注册拓扑变更回调。
pub fn spawn_virtual_audio_subsystem(
    app: &tauri::AppHandle,
    state: &Arc<AppState>,
) -> virtual_audio::VirtualAudioSubsystem {
    let initial_cables = {
        let mut set = lock_unpoison(&state.app_routes).required_cables();
        set.insert(0);
        set
    };
    let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
    let st_topo = Arc::clone(state);
    let h_topo = app.clone();
    let topo_cb: virtual_audio::TopologyCallback = Arc::new(move || {
        std::thread::sleep(Duration::from_millis(1200));
        st_topo.sessions.refresh();
        reconcile_routes_inner(&st_topo, true);
        let _ = h_topo.emit("routes-updated", ());
        let _ = h_topo.emit("apps-updated", ());
        sync_tray_icon(&h_topo);
    });
    virtual_audio::start_dynamic(
        app_settings::MAX_CABLE_COUNT,
        initial_cables,
        virtual_audio::DEFAULT_PORT,
        buffer_ms,
        Some(topo_cb),
    )
}

/// 阻塞重启虚拟音频子系统并在基础线缆就绪后恢复矩阵数据面与麦克风链路。
pub fn restart_virtual_audio_blocking(
    app: &tauri::AppHandle,
    state: &Arc<AppState>,
) -> VirtualAudioStatusDto {
    debug_log::info("virt", "开始重启虚拟音频子系统并重新挂载基础通道...");
    let old_sub = lock_unpoison(&state.virt_audio).take();
    if let Some(old) = old_sub {
        old.detach_all_on_exit();
        drop(old);
    }

    let sub = spawn_virtual_audio_subsystem(app, state);
    *lock_unpoison(&state.virt_audio) = Some(sub);

    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let (done, reg) = {
            let g = lock_unpoison(&state.virt_audio);
            match g.as_ref() {
                Some(s) => {
                    let st = s.status();
                    (st.is_available() || st.is_failure(), s.registry())
                }
                None => (true, None),
            }
        };
        if done || Instant::now() >= deadline {
            if let Some(registry) = reg {
                let is_avail = lock_unpoison(&state.virt_audio)
                    .as_ref()
                    .is_some_and(|s| s.status().is_available());
                if is_avail {
                    let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
                    state.matrix_engine.start_with_registry(registry, buffer_ms);
                    reconcile_routes_inner(state, true);
                    apply_dsp_to_engine(state);
                }
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    let _ = app.emit("routes-updated", ());
    sync_tray_icon(app);
    let max_cables = lock_unpoison(&state.settings).virtual_cable_count;
    let g = lock_unpoison(&state.virt_audio);
    let dto = to_virtual_audio_dto(g.as_ref(), max_cables);
    debug_log::info(
        "virt",
        format!(
            "虚拟音频重载完成：state={} available={} detail={:?}",
            dto.status, dto.available, dto.detail
        ),
    );
    dto
}

/// 将内存 DSP 设置同步写回全局配置文件。
pub fn sync_dsp_to_settings(state: &Arc<AppState>) {
    let dsp = lock_unpoison(&state.dsp).clone();
    let mut cfg = lock_unpoison(&state.settings);
    cfg.denoise_enabled = dsp.denoise_enabled;
    cfg.denoise_mix = dsp.denoise_mix.min(100);
    cfg.denoise_vad_threshold = dsp.vad_threshold.clamp(0.0, 0.95);
    cfg.denoise_max_attenuation_db = dsp.max_attenuation_db.clamp(0.0, 40.0);
    cfg.eq_enabled = dsp.eq_enabled;
    cfg.preamp_db = dsp.preamp_db.clamp(-20.0, 20.0);
    cfg.band_gains = dsp.band_gains;
    cfg.sanitize();
    let _ = app_settings::save_settings(&cfg);
}

/// 将当前 DSP 设置实际下发至麦克风链路。
pub fn apply_dsp_to_engine(state: &Arc<AppState>) {
    let (enabled, mix, eq_on) = {
        let s = lock_unpoison(&state.dsp);
        (s.denoise_enabled, s.denoise_mix, s.eq_enabled)
    };
    let want_mic = (enabled && mix > 0) || eq_on;

    if !want_mic {
        state.audio_engine.stop_mic();
        return;
    }

    let registry = lock_unpoison(&state.virt_audio)
        .as_ref()
        .and_then(|s| s.registry());
    let Some(registry) = registry else {
        return;
    };

    let params = {
        let s = lock_unpoison(&state.dsp);
        dsp_params_from(&s)
    };
    if let Err(e) = state.audio_engine.start_mic(&registry, params) {
        debug_log::warn("mic", format!("下发 DSP 至麦克风链路失败：{e}"));
    }
}

/// `DspSettings` -> `audio_engine::DspParams`（最小必要集）。
#[must_use]
pub fn dsp_params_from(s: &DspSettings) -> audio_engine::DspParams {
    audio_engine::DspParams {
        denoise_mix: if s.denoise_enabled { s.denoise_mix } else { 0 },
        vad_threshold: s.vad_threshold.clamp(0.0, 0.95),
        max_attenuation_db: s.max_attenuation_db.clamp(0.0, 40.0),
        eq_enabled: s.eq_enabled,
        preamp_db: s.preamp_db,
        band_gains: s.band_gains.clone(),
    }
}

/// DSP 滑块防抖下发调度（静默 250ms 后落盘并重启麦克风链路）。
pub fn schedule_dsp_apply(state: &Arc<AppState>) {
    static GEN: AtomicU64 = AtomicU64::new(0);
    static SCHEDULED: AtomicBool = AtomicBool::new(false);

    fn flush_dsp(st: &Arc<AppState>) {
        sync_dsp_to_settings(st);
        apply_dsp_to_engine(st);
    }

    spawn_debounced_job(&GEN, &SCHEDULED, "submixr-dsp-debounce", 250, state, flush_dsp);
}

/// 将场景方案中的默认设备、全量应用路由表及完整 DSP 参数落地生效，并返回清晰执行报告。
pub fn apply_profile_impl(state: &Arc<AppState>, name: &str) -> Result<String, String> {
    let Some((scene, _is_builtin)) = profiles::find(name) else {
        return Err(format!("找不到场景方案「{name}」"));
    };

    let mut lines: Vec<String> = Vec::new();
    let mut warnings = 0usize;

    // 1. 恢复系统默认播放设备（仅当方案中记录且该设备当前在线时切换）
    if let Some(target_out_id) = scene.default_output_id.as_deref().filter(|s| !s.is_empty()) {
        let out_eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
        let matched = out_eps
            .iter()
            .find(|e| e.device.endpoint_id.eq_ignore_ascii_case(target_out_id))
            .or_else(|| {
                scene.default_output_name.as_deref().and_then(|label| {
                    out_eps.iter().find(|e| {
                        audio_engine::is_target_endpoint(e.name())
                            && e.device.friendly_name.eq_ignore_ascii_case(label)
                    })
                })
            });
        if let Some(ep) = matched {
            match system_audio::set_default_render(&ep.device.endpoint_id) {
                Ok(_) => {
                    *lock_unpoison(&state.default_render_cache) =
                        Some(ep.device.endpoint_id.clone());
                    lines.push(format!("默认播放：已切换至「{}」", ep.device.friendly_name));
                }
                Err(e) => {
                    warnings += 1;
                    lines.push(format!("默认播放切换失败：{e}"));
                }
            }
        } else {
            warnings += 1;
            let label = scene
                .default_output_name
                .as_deref()
                .unwrap_or(target_out_id);
            lines.push(format!("默认播放：「{label}」当前离线，保持现状"));
        }
    }

    // 2. 恢复系统默认录音设备（若方案中记录且当前在线）
    if let Some(target_in_id) = scene.default_input_id.as_deref().filter(|s| !s.is_empty()) {
        let in_eps = submixr_audio::endpoint::enumerate_capture_endpoints().unwrap_or_default();
        let matched = in_eps
            .iter()
            .find(|e| e.device.endpoint_id.eq_ignore_ascii_case(target_in_id))
            .or_else(|| {
                scene.default_input_name.as_deref().and_then(|label| {
                    in_eps
                        .iter()
                        .find(|e| e.device.friendly_name.eq_ignore_ascii_case(label))
                })
            });
        if let Some(ep) = matched {
            match system_audio::set_default_capture(&ep.device.endpoint_id) {
                Ok(_) => {
                    lines.push(format!("默认录音：已切换至「{}」", ep.device.friendly_name));
                }
                Err(e) => {
                    warnings += 1;
                    lines.push(format!("默认录音切换失败：{e}"));
                }
            }
        } else {
            warnings += 1;
            let label = scene
                .default_input_name
                .as_deref()
                .unwrap_or(target_in_id);
            lines.push(format!("默认录音：「{label}」当前离线，保持现状"));
        }
    }

    // 3. 恢复全量应用定向/多路分流路由表
    if scene.apply_routes {
        let route_count = scene.app_routes.len();
        {
            let mut mgr = lock_unpoison(&state.app_routes);
            mgr.replace_all_routes(scene.app_routes.clone());
            if let Err(e) = mgr.save_to(&app_routing::routes_path()) {
                warnings += 1;
                lines.push(format!("应用路由落盘失败：{e}"));
            }
        }
        let _ = policy::clear_all_persisted();
        lock_unpoison(&state.last_applied_bindings).clear();
        state.sessions.refresh_sync();
        reconcile_routes_inner(state, true);
        if route_count == 0 {
            lines.push("应用路由：已清空全部自定义分流，恢复跟随系统默认".to_string());
        } else {
            lines.push(format!("应用路由：已恢复 {route_count} 项独立/多路输出路由"));
        }
    } else {
        lines.push("应用路由：保持当前路由配置不变".to_string());
    }

    // 4. 恢复完整 DSP（AI 降噪 + 完整 10 段 EQ）
    if scene.include_dsp {
        if let Some(dsp) = &scene.dsp {
            {
                let mut s = lock_unpoison(&state.dsp);
                s.denoise_enabled = dsp.denoise_enabled;
                s.denoise_mix = dsp.denoise_mix.min(100);
                s.vad_threshold = dsp.vad_threshold.clamp(0.0, 0.95);
                s.max_attenuation_db = dsp.max_attenuation_db.clamp(0.0, 40.0);
                s.eq_enabled = dsp.eq_enabled;
                s.preamp_db = dsp.preamp_db.clamp(-20.0, 20.0);
                for (dst, src) in s.band_gains.iter_mut().zip(dsp.band_gains.iter()) {
                    *dst = src.clamp(-24.0, 24.0);
                }
            }
            sync_dsp_to_settings(state);
            apply_dsp_to_engine(state);
            lines.push(format!(
                "DSP：降噪 {} / 10 段 EQ {}",
                if dsp.denoise_enabled && dsp.denoise_mix > 0 {
                    format!("{}%", dsp.denoise_mix)
                } else {
                    "关闭".to_string()
                },
                if dsp.eq_enabled { "开启" } else { "关闭" }
            ));
        }
    }

    debug_log::info(
        "profile",
        format!("应用场景方案「{name}」完成：warnings={warnings}"),
    );

    let head = if warnings == 0 {
        format!("已切换至场景方案「{}」", scene.name)
    } else {
        format!("已应用场景方案「{}」（含 {warnings} 项提示）", scene.name)
    };
    Ok(format!("{head}：{}", lines.join("；")))
}

/// 后台路由监视器线程（纯事件驱动唤醒，仅在存在失败物理输出分支时按 5s 兜底重连）。
pub fn spawn_route_watcher(app: &tauri::AppHandle, state: &Arc<AppState>) {
    let st_watch = Arc::clone(state);
    let h_watch = app.clone();
    let engine_watch = Arc::clone(&state.audio_engine);
    std::thread::Builder::new()
        .name("submixr-route-watcher".into())
        .spawn(move || {
            let watcher_wake = Arc::new((Mutex::new(()), Condvar::new()));
            if let Some(sig) = engine_watch.device_event_signal() {
                sig.bind_extra_wake(Arc::clone(&watcher_wake));
            }
            st_watch.sessions.bind_watcher_wake(Arc::clone(&watcher_wake));
            st_watch.matrix_engine.bind_failure_wake(Arc::clone(&watcher_wake));

            let mut last_dev_seq = engine_watch.device_event_seq().unwrap_or(0);
            let mut last_def_render_seq = engine_watch
                .device_event_signal()
                .map(|s| s.default_render_seq())
                .unwrap_or(0);
            let mut last_sess_seq = st_watch.sessions.change_seq();

            loop {
                let (limit, active) = st_watch
                    .app_routes
                    .lock()
                    .map(|m| (m.cable_limit(), m.active_cable_count()))
                    .unwrap_or((4, 0));
                let has_failed = st_watch
                    .matrix_engine
                    .status(limit, active)
                    .outputs
                    .iter()
                    .any(|o| o.state == "failed");

                let should_wait = || {
                    engine_watch.device_event_seq().unwrap_or(last_dev_seq) == last_dev_seq
                        && st_watch.sessions.change_seq() == last_sess_seq
                };

                let guard = watcher_wake.0.lock().unwrap_or_else(|p| p.into_inner());
                if has_failed {
                    drop(
                        watcher_wake
                            .1
                            .wait_timeout_while(guard, Duration::from_secs(5), |_| should_wait())
                            .unwrap_or_else(|p| p.into_inner()),
                    );
                } else {
                    drop(
                        watcher_wake
                            .1
                            .wait_while(guard, |_| should_wait())
                            .unwrap_or_else(|p| p.into_inner()),
                    );
                }

                let cur_dev_seq = engine_watch.device_event_seq().unwrap_or(last_dev_seq);
                let dev_changed = cur_dev_seq != last_dev_seq;
                let cur_sess_seq = st_watch.sessions.change_seq();
                let sess_changed = cur_sess_seq != last_sess_seq;

                let has_failed_now = st_watch
                    .matrix_engine
                    .status(limit, active)
                    .outputs
                    .iter()
                    .any(|o| o.state == "failed");

                if dev_changed {
                    let start_seq = last_dev_seq;
                    // 防抖合并同一次热插拔/切换引发的连续系统回调（如扬声器+麦克风+默认切换），
                    // 避免单次插拔拆成两次重复协调与重复刷日志。
                    let mut settled_seq = cur_dev_seq;
                    let debounce_deadline = Instant::now() + Duration::from_millis(450);
                    loop {
                        std::thread::sleep(Duration::from_millis(160));
                        let latest = engine_watch.device_event_seq().unwrap_or(settled_seq);
                        if latest == settled_seq || Instant::now() >= debounce_deadline {
                            settled_seq = latest;
                            break;
                        }
                        settled_seq = latest;
                    }

                    last_dev_seq = settled_seq;
                    let merged_events = settled_seq.saturating_sub(start_seq);
                    let cur_def_render_seq = engine_watch
                        .device_event_signal()
                        .map(|s| s.default_render_seq())
                        .unwrap_or(last_def_render_seq);
                    if cur_def_render_seq != last_def_render_seq {
                        last_def_render_seq = cur_def_render_seq;
                        st_watch.bt_sink.on_default_output_changed();
                    }
                    debug_log::info(
                        "events",
                        format!(
                            "检测到音频设备拓扑变更（seq {start_seq} -> {settled_seq}，合并 {merged_events} 条通知），重新协调多设备路由"
                        ),
                    );
                    st_watch.sessions.refresh();
                    last_sess_seq = st_watch.sessions.change_seq();
                    reconcile_routes_inner(&st_watch, true);
                    let _ = h_watch.emit("routes-updated", ());
                    let _ = h_watch.emit("apps-updated", ());
                    sync_tray_icon(&h_watch);
                } else if has_failed_now && !sess_changed {
                    reconcile_routes_inner(&st_watch, true);
                    let _ = h_watch.emit("routes-updated", ());
                    sync_tray_icon(&h_watch);
                }

                if sess_changed {
                    last_sess_seq = cur_sess_seq;
                    reconcile_routes_inner(&st_watch, false);
                    let _ = h_watch.emit("routes-updated", ());
                    let _ = h_watch.emit("apps-updated", ());
                    sync_tray_icon(&h_watch);
                }
            }
        })
        .ok();
}
