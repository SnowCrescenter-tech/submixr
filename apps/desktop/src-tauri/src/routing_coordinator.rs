//! 多设备路由协调、设备枚举缓存、DSP 下发防抖、配方落地与虚拟音频子系统调度。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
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
    // Windows 代管的蓝牙会话不继承 svchost 的应用路由，只显示观测到的真实端点。
    let is_bluetooth = a.bluetooth_source.is_some();
    let resolved = if is_bluetooth {
        let actual = a.render_endpoint_id.as_deref().and_then(|id| {
            online_phys.iter().find(|d| d.fingerprint.endpoint_id.eq_ignore_ascii_case(id))
        });
        mgr.resolve_for("", online_phys, actual)
    } else {
        mgr.resolve_for(&a.exe_name, online_phys, default_phys)
    };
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
            muted: t.muted,
            independent: false,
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
                muted: spec.muted,
                independent: false,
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
            effective: if t.muted { 0.0 } else { (a.volume as f64) * (t.gain as f64) },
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
    let display_name = match &a.bluetooth_source {
        Some((_, name)) => name.clone(),
        None => resolve_app_display_name(&a.exe_name, a.exe_path.as_deref(), stored_name),
    };

    AppRow {
        is_bluetooth,
        bluetooth_device_id: a.bluetooth_source.as_ref().map(|(id, _)| id.clone()),
        hash: a.primary_hash,
        exe_name: a.exe_name.clone(),
        display_name,
        exe_readable: a.exe_readable,
        exe_path: a.exe_path.clone(),
        icon_data_url: if is_bluetooth { None } else { state.icon_cache.get_or_extract(a.exe_path.as_deref()) },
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

/// 避免并发协调刚刚写回的缓存覆盖系统清理结果。
pub(crate) fn clear_all_bindings(state: &Arc<AppState>) -> Result<(), String> {
    let _guard = lock_unpoison(&state.reconcile_lock);
    policy::clear_all_persisted()?;
    *lock_unpoison(&state.last_applied_bindings) = policy::BindingCache::default();
    Ok(())
}

/// 自动协调仅使用 WASAPI 已确认的会话。手动操作允许额外指定一个待机应用。
pub fn reconcile_routes_inner(state: &Arc<AppState>, refresh_wasapi: bool) {
    reconcile_app_routes(state, refresh_wasapi, None);
}

pub(crate) fn reconcile_app_routes(
    state: &Arc<AppState>,
    refresh_wasapi: bool,
    requested: Option<(&str, Option<u32>)>,
) {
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

    if refresh_wasapi {
        state.registrations.observe(&cable_ep_map, Instant::now());
    }

    let snap = state.sessions.snapshot();
    let blacklist = lock_unpoison(&state.settings).blacklist_set();
    let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
    let prefer_process_loopback =
        crate::window::windows_build_number() >= submixr_audio::loopback::MIN_PROCESS_LOOPBACK_BUILD;

    let mut plan = matrix_engine::MatrixPlan::new();
    let mut mirror_plan = mirror_engine::MirrorPlan::new();
    let mut desired_policy = Vec::new();
    let mut bindings = lock_unpoison(&state.last_applied_bindings).clone();
    let mut active_render_map: HashMap<String, Option<String>> = HashMap::new();
    let mut route_subjects = HashMap::new();
    for app in &snap.apps {
        if app.bluetooth_source.is_some() || is_current_app_process(app.pid, Some(&app.exe_name)) {
            continue;
        }
        let key = app_routing::normalize_exe_key(&app.exe_name);
        if key.is_empty() {
            continue;
        }
        active_render_map.insert(key.clone(), app.render_endpoint_id.clone());
        route_subjects.insert(key, session_pids(app.pid, &app.pids));
    }

    // 仅在会话消失或用户操作待机应用时核对进程身份，不将同名辅助进程加入策略写入。
    let mut running = None;
    let mut is_live = |pid: u32, key: &str| {
        running
            .get_or_insert_with(running_processes_snapshot)
            .get(&pid)
            .is_some_and(|name| name.eq_ignore_ascii_case(key))
    };
    bindings.retain_live(|pid, key| {
        route_subjects.get(key).is_some_and(|pids| pids.contains(&pid)) || is_live(pid, key)
    });
    let requested_key = requested.map(|(exe, _)| app_routing::normalize_exe_key(exe));
    if let Some(key) = &requested_key {
        let pids = route_subjects.entry(key.clone()).or_default();
        if pids.is_empty() {
            // 待机列表显示的 PID 可能是浏览器辅助进程，优先沿用本次运行中成功绑定的宿主。
            pids.extend(bindings.managed().filter_map(|(pid, exe)| {
                (exe == key && bindings.endpoint(pid, key).is_some()).then_some(pid)
            }));
            if let Some((_, Some(pid))) = requested {
                if pids.is_empty()
                    && pid != 0
                    && !is_current_app_process(pid, Some(key))
                    && is_live(pid, key)
                {
                    pids.push(pid);
                }
            }
        }
    }
    {
        let mgr = lock_unpoison(&state.app_routes);
        // 即使音频会话已销毁，仍应在取消路由或加入黑名单时释放此前管理的进程。
        for (pid, key) in bindings.managed() {
            if blacklist.contains(key) || mgr.get(key).is_none() {
                let pids = route_subjects.entry(key.to_owned()).or_default();
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
            }
        }
        for (exe_name, pids) in route_subjects {
            if pids.is_empty() {
                continue;
            }
            let explicit = requested_key.as_ref() == Some(&exe_name);
            if blacklist.contains(&exe_name) {
                for pid in pids {
                    desired_policy.push(policy::PolicyRequest {
                        exe: exe_name.clone(),
                        pid,
                        target: None,
                        restore_unknown: explicit,
                        virtual_target: false,
                    });
                }
                continue;
            }
            let resolved = mgr.resolve_for(&exe_name, &online_phys, default_phys.as_ref());
            let is_custom = mgr.get(&exe_name).is_some();
            let first_pid = pids.first().copied().unwrap_or(0);
            let mut waiting_virtual_ep = false;
            let mut is_virtual_target = false;
            let target_win_ep: Option<String> = match resolved.mode {
                app_routing::RouteMode::Default => None,
                app_routing::RouteMode::Fallback => {
                    if let (Some(c), Some(prev_ep)) =
                        (resolved.assigned_cable, bindings.endpoint(first_pid, &exe_name))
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
                                            gain: t.output_gain(),
                                            endpoint_id: t.endpoint_id,
                                            label: t.label,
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
                                        gain: t.output_gain(),
                                        delay_ms: t.delay_ms,
                                    });
                            }
                            is_virtual_target = true;
                            Some(vep.clone())
                        } else {
                            // 虚拟线缆尚未在 WASAPI 注册就绪前，不抢跑打开空线缆物理输出分支，待拓扑回调一并切流
                            waiting_virtual_ep = true;
                            None
                        }
                    } else {
                        resolved.effective_targets.first().map(|t| t.endpoint_id.clone())
                    }
                }
            };

            if !waiting_virtual_ep {
                for pid in pids {
                    desired_policy.push(policy::PolicyRequest {
                        exe: exe_name.clone(),
                        pid,
                        target: target_win_ep.clone(),
                        restore_unknown: is_custom || explicit,
                        virtual_target: is_virtual_target,
                    });
                }
            }
        }
    }

    let mut update_descs = Vec::new();
    let mut apply_one_policy = |req: &policy::PolicyRequest| {
        let pid = req.pid;
        let target = req.target.as_deref();
        let result = bindings.apply(req, Instant::now(), || match target {
            Some(ep) => policy::set_persisted_endpoint(pid, ep),
            None => policy::restore_system_default(pid),
        });
        let label = target
            .map(|ep| ep_name_map.get(ep).map(String::as_str).unwrap_or(ep))
            .unwrap_or("系统默认");
        match result {
            Ok(true) => update_descs.push(format!("pid={pid}->{label}")),
            Ok(false) => {}
            Err(e) => {
                debug_log::warn("route", format!("{} pid={pid} 定向至 {label} 失败：{e}", req.exe));
            }
        }
    };

    // 先切入虚拟通道，避免矩阵打开物理设备时目标应用仍占有独占流。
    for req in desired_policy.iter().filter(|req| req.virtual_target) {
        apply_one_policy(req);
    }

    // 不在协调锁内等待固定迁移窗口，避免 80ms 缓冲在拉流开始前就被填满。
    state.matrix_engine.apply_plan(plan, &all_render_eps);
    state
        .mirror_engine
        .apply_plan(mirror_plan, &all_render_eps, buffer_ms);

    for req in desired_policy.iter().filter(|req| !req.virtual_target) {
        apply_one_policy(req);
    }
    *lock_unpoison(&state.last_applied_bindings) = bindings;
    if !update_descs.is_empty() {
        debug_log::info(
            "route",
            format!(
                "成功更新 {} 项进程端点绑定：[{}]",
                update_descs.len(),
                update_descs.join(", ")
            ),
        );
    }
}

/// 主会话优先用于镜像采集，暂停但未过期的会话也保留，避免恢复播放时错过切换。
fn session_pids(primary: u32, sessions: &[u32]) -> Vec<u32> {
    let mut pids = Vec::with_capacity(sessions.len().max(1));
    for pid in std::iter::once(primary).chain(sessions.iter().copied()) {
        if pid != 0 && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids
}

#[test]
fn route_only_audio_hosts_and_prefer_primary_session() {
    assert_eq!(session_pids(23720, &[6720, 0, 23720, 6720]), [23720, 6720]);
    assert_eq!(session_pids(23720, &[]), [23720]);
    assert!(session_pids(0, &[]).is_empty());
}

/// 自定义路由优先使用首个可读进程，系统路由还需核对路径，避免误选同名程序。
fn standby_process(
    pids: &[u32],
    nt_path: Option<&str>,
    mut read_path: impl FnMut(u32) -> Option<String>,
) -> Option<(u32, Option<String>)> {
    let mut fallback = Some((*pids.first()?, None));
    for &pid in pids {
        if let Some(path) = read_path(pid) {
            if nt_path.is_none_or(|expected| policy::same_nt_and_dos_exe_path(expected, &path)) {
                return Some((pid, Some(path)));
            }
            // 只有全部路径都不可读时才允许按名称回退。
            fallback = None;
        }
    }
    fallback
}

#[test]
fn standby_process_reuses_the_first_readable_path() {
    let mut reads = Vec::new();
    let result = standby_process(&[1, 2, 3], None, |pid| {
        reads.push(pid);
        (pid >= 2).then(|| r"C:\Apps\player.exe".to_string())
    });
    assert_eq!(result, Some((2, Some(r"C:\Apps\player.exe".to_string()))));
    assert_eq!(reads, [1, 2]);
}

#[test]
fn standby_process_respects_persisted_paths_and_unreadable_processes() {
    let expected = Some(r"\Device\HarddiskVolume4\Apps\player.exe");
    let read = |pid| match pid {
        2 => Some(r"C:\Other\player.exe".to_string()),
        3 => Some(r"C:\Apps\player.exe".to_string()),
        _ => None,
    };
    assert_eq!(standby_process(&[], expected, read), None);
    assert_eq!(standby_process(&[1, 4], expected, read), Some((1, None)));
    assert_eq!(standby_process(&[1, 2], expected, read), None);
    assert_eq!(
        standby_process(&[1, 2, 3], expected, read),
        Some((3, Some(r"C:\Apps\player.exe".to_string())))
    );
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
        if a.bluetooth_source.is_none() && !key.is_empty() && blacklist.contains(&key) {
            continue;
        }
        if !key.is_empty() {
            seen_exe.insert(key);
        }
        let bound = applied.endpoint(a.pid, &a.exe_name).cloned();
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
        // 两种路由共用本次快照。没有待机候选时无需遍历系统进程。
        let running_map = std::cell::LazyCell::new(collect_running_exe_pids);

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
            let Some((pid, exe_path)) = standby_process(pids, None, exe_path_for_pid) else {
                continue;
            };
            let synthetic = AggregatedApp {
                bluetooth_source: None,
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
            let bound = applied.endpoint(pid, &key).cloned();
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
            let Some(dev) = online_phys
                .iter()
                .find(|d| d.fingerprint.endpoint_id.eq_ignore_ascii_case(&entry.endpoint_id))
            else {
                continue;
            };
            let Some((live_name, pids)) = running_map.get(&key) else {
                continue;
            };
            let Some((pid, exe_path)) =
                standby_process(pids, Some(&entry.nt_exe_path), exe_path_for_pid)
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
                is_bluetooth: false,
                bluetooth_device_id: None,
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
                    muted: false,
                    independent: false,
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
    state: &Arc<AppState>,
) -> virtual_audio::VirtualAudioSubsystem {
    let initial_cables = {
        let mut set = lock_unpoison(&state.app_routes).required_cables();
        set.insert(0);
        set
    };
    let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
    let registrations = Arc::clone(&state.registrations);
    registrations.reset();
    let topo_cb: virtual_audio::TopologyCallback = Arc::new(move |attached| {
        // USB 挂载成功不等于 WASAPI 端点已可用，挂载线程只负责登记超时。
        registrations.update(attached, Instant::now());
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
    stop_virtual_audio(state);

    let sub = spawn_virtual_audio_subsystem(state);
    let signal = sub.startup_signal();
    *lock_unpoison(&state.virt_audio) = Some(sub);

    if signal.wait(Duration::from_secs(12)).is_available() {
        let registry = lock_unpoison(&state.virt_audio)
            .as_ref()
            .filter(|s| Arc::ptr_eq(&s.startup_signal(), &signal))
            .and_then(|s| s.registry());
        if let Some(registry) = registry {
            let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
            state.matrix_engine.start_with_registry(registry, buffer_ms);
            reconcile_routes_inner(state, true);
            apply_dsp_to_engine(state);
        }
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

// 重启与退出也必须和 DSP 下发串行，防止采集线程在设备卸载后重新打开物理输入。
static MIC_LIFECYCLE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn stop_virtual_audio(state: &AppState) {
    let old = {
        let _guard = lock_unpoison(&MIC_LIFECYCLE);
        let old = lock_unpoison(&state.virt_audio).take();
        state.audio_engine.stop_mic();
        old
    };
    // 释放锁后再由 Drop 卸载并回收驱动工作线程。
    drop(old);
}

/// 将当前 DSP 设置实际下发至麦克风链路。
pub fn apply_dsp_to_engine(state: &Arc<AppState>) {
    // 防抖线程、场景切换和启动任务可能并发下发。串行读取最新参数，避免关闭后旧任务重开采集。
    let _apply = lock_unpoison(&MIC_LIFECYCLE);
    let params = dsp_params_from(&lock_unpoison(&state.dsp));
    if !params.needs_microphone() {
        state.audio_engine.stop_mic();
        return;
    }

    let mic = lock_unpoison(&state.virt_audio)
        .as_ref()
        .and_then(|s| s.acquire_microphone());
    let Some((registry, lease)) = mic else {
        state.audio_engine.stop_mic();
        return;
    };

    if let Err(e) = state.audio_engine.start_mic(&registry, params, lease) {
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
        if let Err(e) = clear_all_bindings(state) {
            warnings += 1;
            lines.push(format!("清理系统端点偏好失败：{e}"));
        }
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

/// 设备和会话共用唤醒通道，只有待注册端点和失败分支需要超时复查。
pub fn spawn_route_watcher(app: &tauri::AppHandle, state: &Arc<AppState>) {
    let st_watch = Arc::clone(state);
    let h_watch = app.clone();
    let engine_watch = Arc::clone(&state.audio_engine);
    std::thread::Builder::new()
        .name("submixr-route-watcher".into())
        .spawn(move || {
            let mut last_dev_seq = 0;
            let mut last_def_render_seq = engine_watch
                .device_event_signal()
                .map(|s| s.default_render_seq())
                .unwrap_or(0);
            let mut last_sess_seq = st_watch.sessions.change_seq();

            let (tx, rx) = mpsc::sync_channel(1);
            if let Some(sig) = engine_watch.device_event_signal() {
                sig.bind_extra_wake(tx.clone());
            }
            st_watch.sessions.bind_watcher_wake(tx.clone());
            st_watch.registrations.wake.bind(tx.clone());
            st_watch.matrix_engine.bind_failure_wake(tx);
            let mut retry_at = None;
            // 属性通知不会单独触发路由协调，下一次会话变更仍需带上已改变的设备信息。
            let endpoint_revision = || engine_watch.device_event_signal().map(|s| s.endpoint_revision());
            let mut last_outputs = endpoint_revision();
            // 在订阅完成后建立初始快照，启动时的策略调用也留在后台线程。
            reconcile_routes_inner(&st_watch, true);
            let _ = h_watch.emit("routes-updated", ());
            sync_tray_icon(&h_watch);

            loop {
                // 注册前后可能已有事件。首次失败通知只启动重试计时，避免坏设备反复立即重连。
                let changed = engine_watch.device_event_seq().unwrap_or(last_dev_seq) != last_dev_seq
                    || st_watch.sessions.change_seq() != last_sess_seq;
                if st_watch.matrix_engine.has_failed_outputs() {
                    retry_at.get_or_insert_with(|| Instant::now() + Duration::from_secs(5));
                } else {
                    retry_at = None;
                }
                if !changed {
                    let deadline = st_watch.registrations.deadline().into_iter().chain(retry_at).min();
                    if let Some(at) = deadline {
                        let wait = at.saturating_duration_since(Instant::now());
                        if let Err(mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(wait) {
                            break;
                        }
                    } else if rx.recv().is_err() {
                        break;
                    }
                }

                let now = Instant::now();
                let registration_due = st_watch.registrations.deadline().is_some_and(|at| now >= at);
                let retry_due = retry_at.is_some_and(|at| now >= at);
                if retry_due {
                    retry_at = None;
                }
                let cur_dev_seq = engine_watch.device_event_seq().unwrap_or(last_dev_seq);
                let dev_changed = cur_dev_seq != last_dev_seq;
                let cur_sess_seq = st_watch.sessions.change_seq();
                let sess_changed = cur_sess_seq != last_sess_seq;

                if dev_changed {
                    let start_seq = last_dev_seq;
                    // 防抖合并同一次热插拔/切换引发的连续系统回调（如扬声器+麦克风+默认切换），
                    // 避免单次插拔拆成两次重复协调与重复刷日志。
                    let mut settled_seq = cur_dev_seq;
                    let limit = Instant::now() + Duration::from_millis(450);
                    let mut until = Instant::now() + Duration::from_millis(160);
                    while Instant::now() < until {
                        let wait = until.saturating_duration_since(Instant::now());
                        if rx.recv_timeout(wait).is_err() {
                            break;
                        }
                        let latest = engine_watch.device_event_seq().unwrap_or(settled_seq);
                        if latest != settled_seq {
                            settled_seq = latest;
                            until = (Instant::now() + Duration::from_millis(160)).min(limit);
                        }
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
                }

                let refresh = dev_changed || registration_due || retry_due;
                if refresh || sess_changed {
                    if dev_changed || registration_due {
                        st_watch.sessions.refresh();
                    }
                    last_sess_seq = st_watch.sessions.change_seq();
                    reconcile_routes_inner(&st_watch, refresh);
                    let outputs = endpoint_revision();
                    if !refresh && outputs.is_some() && outputs == last_outputs {
                        // 纯会话变化不需要工作区再次激活每个物理端点。
                        let _ = h_watch.emit("routes-updated", "sessions");
                    } else {
                        let _ = h_watch.emit("routes-updated", ());
                    }
                    last_outputs = outputs;
                    let _ = h_watch.emit("apps-updated", ());
                    sync_tray_icon(&h_watch);
                }
            }
        })
        .ok();
}
