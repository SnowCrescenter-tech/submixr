//! 兼容旧版多路分路接口、单应用进程持久化定向与设备记忆 IPC 命令。

use std::sync::Arc;

use tauri::Emitter;

use crate::audio_engine;
use crate::debug_log;
use crate::driver_status;
use crate::ipc;
use crate::policy;
use crate::router::{self, AppRoute, BranchConfig};
use crate::routing_coordinator::{reconcile_routes_inner, to_virtual_audio_dto};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::tray::sync_tray_icon;

fn branch_endpoint_id(state: &Arc<AppState>, index: usize) -> Option<String> {
    state
        .router
        .snapshot()
        .branches
        .get(index)
        .map(|b| b.fingerprint.endpoint_id.clone())
}

#[tauri::command]
pub fn set_branch_ratio(
    state: tauri::State<'_, Arc<AppState>>,
    index: usize,
    ratio: f64,
) -> bool {
    let ok = state.router.set_branch_ratio(index, ratio);
    if let Some(ep) = branch_endpoint_id(&state, index) {
        state.audio_engine.set_branch_gain(&ep, ratio);
    }
    ok
}

#[tauri::command]
pub fn set_branch_delay(state: tauri::State<'_, Arc<AppState>>, index: usize, ms: i32) -> bool {
    let ok = state.router.set_branch_delay(index, ms);
    if let Some(ep) = branch_endpoint_id(&state, index) {
        state.audio_engine.set_branch_delay(&ep, ms);
    }
    ok
}

#[tauri::command]
pub fn set_app_branches(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    branches: Vec<usize>,
) -> bool {
    let mut route = state.router.app_route(&exe_name);
    let n = branches.len();
    route.selected_branches = branches;
    route.multi_out = n > 1;
    state.router.set_app(route);
    true
}

#[tauri::command]
pub fn enable_multi_out(
    state: tauri::State<'_, Arc<AppState>>,
    device_indices: Vec<usize>,
) -> Vec<String> {
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    state
        .router
        .set_online(eps.iter().map(|e| e.device.endpoint_id.clone()).collect());

    let mut labels = Vec::new();
    let mut added_indices = Vec::new();
    for &i in &device_indices {
        if let Some(ep) = eps.get(i) {
            let b = BranchConfig::new(
                ep.device.friendly_name.clone(),
                &submixr_audio::DeviceFingerprint::from_device(&ep.device),
            );
            added_indices.push(state.router.upsert_branch(b));
            labels.push(ep.device.friendly_name.clone());
        }
    }

    let snap = state.sessions.snapshot();
    for a in &snap.apps {
        let mut r = AppRoute::default_for(&a.exe_name);
        r.selected_branches = added_indices.clone();
        r.multi_out = added_indices.len() > 1;
        state.router.set_app(r);
    }
    labels
}

#[tauri::command]
pub fn get_audio_engine_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> audio_engine::AudioEngineStatusDto {
    state.audio_engine.status()
}

#[tauri::command]
pub fn set_audio_targets(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    device_indices: Vec<usize>,
) -> Result<bool, String> {
    let table = state.router.snapshot();
    let mut targets = Vec::with_capacity(device_indices.len());
    let mut skipped_own = 0usize;
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    for &i in &device_indices {
        let Some(b) = table.branches.get(i) else {
            continue;
        };
        let label = b.label.clone();
        if !audio_engine::is_target_endpoint(&label) {
            skipped_own += 1;
            continue;
        }
        let Some(ep) = eps
            .iter()
            .find(|e| e.device.endpoint_id == b.fingerprint.endpoint_id)
        else {
            continue;
        };
        if !audio_engine::format_is_supported_for_render(ep.mix_format) {
            continue;
        }
        targets.push(audio_engine::BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: ep.device.friendly_name.clone(),
            format: ep.mix_format,
        });
    }
    if skipped_own > 0 {
        return Err(format!(
            "已排除 {skipped_own} 个 Submixr 虚拟设备：把虚拟线缆再输出到虚拟线缆会自激振荡。\
             请选择物理扬声器/耳机。"
        ));
    }
    if targets.is_empty() {
        return Err("所选设备当前都不在线（或格式不受支持），没有可接的输出".into());
    }
    if let Err(e) = audio_engine::save_targets(&targets) {
        eprintln!("[audio] [WARN] 勾选已生效，但落盘失败（下次启动不会恢复）：{e}");
        debug_log::warn("audio", format!("保存多路输出设备列表失败：{e}"));
    }
    let count = targets.len();
    state.audio_engine.set_targets(targets)?;
    debug_log::info("audio", format!("已切换多路引擎输出目标（{count} 台）"));
    sync_tray_icon(&app);
    Ok(true)
}

#[tauri::command]
pub fn restart_audio_engine(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<usize, String> {
    let registry = lock_unpoison(&state.virt_audio)
        .as_ref()
        .and_then(|s| s.registry());
    let Some(registry) = registry else {
        let max_cables = state
            .settings
            .lock()
            .map(|s| s.virtual_cable_count)
            .unwrap_or(4);
        let dto = state
            .virt_audio
            .lock()
            .ok()
            .map(|g| to_virtual_audio_dto(g.as_ref(), max_cables));
        let detail_hint = dto
            .and_then(|d| d.detail.or(Some(d.message)))
            .unwrap_or_else(|| "虚拟音频未初始化".into());
        debug_log::warn("engine", format!("重连数据面失败（虚拟音频未就绪）：{detail_hint}"));
        sync_tray_icon(&app);
        return Err("多设备引擎尚未就绪，请先修复或启用虚拟音频组件".into());
    };
    let buffer_ms = lock_unpoison(&state.settings).buffer_ms();
    state.matrix_engine.start_with_registry(registry, buffer_ms);
    reconcile_routes_inner(&state, true);
    let (limit, active) = {
        let m = lock_unpoison(&state.app_routes);
        (m.cable_limit(), m.active_cable_count())
    };
    let outs = state.matrix_engine.status(limit, active).outputs.len();
    debug_log::info(
        "engine",
        format!("已重连音频矩阵数据面：物理输出 {outs} 台，缓冲 {buffer_ms}ms"),
    );
    let _ = app.emit("routes-updated", ());
    sync_tray_icon(&app);
    Ok(outs)
}

#[tauri::command]
pub fn retry_failed_branches(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<usize, String> {
    reconcile_routes_inner(&state, true);
    let (limit, active) = {
        let m = lock_unpoison(&state.app_routes);
        (m.cable_limit(), m.active_cable_count())
    };
    let failed = state
        .matrix_engine
        .status(limit, active)
        .outputs
        .iter()
        .filter(|o| o.state == "failed")
        .count();
    debug_log::info("engine", format!("重试异常分支完成，剩余失败 {failed} 台"));
    let _ = app.emit("routes-updated", ());
    sync_tray_icon(&app);
    Ok(failed)
}

#[tauri::command]
pub fn effective_gain(
    state: tauri::State<'_, Arc<AppState>>,
    hash: u32,
    branch: usize,
) -> f64 {
    let (vol, muted) = {
        let snap = state.sessions.snapshot();
        snap.apps
            .iter()
            .find(|a| a.primary_hash == hash)
            .map(|a| (a.volume, a.muted))
            .unwrap_or((1.0, false))
    };
    let ratio = state
        .router
        .snapshot()
        .branches
        .get(branch)
        .map(|b| b.ratio)
        .unwrap_or(1.0);
    router::effective_gain(vol, muted, ratio)
}

#[tauri::command]
pub fn route_app(
    state: tauri::State<'_, Arc<AppState>>,
    pid: u32,
    endpoint_id: String,
) -> ipc::RouteResult {
    if let Err(e) = policy::probe_factory() {
        return ipc::RouteResult {
            ok: false,
            degraded: false,
            endpoint_id: String::new(),
            wanted_label: None,
            notice: format!("定向路由不可用：{e}"),
        };
    }

    let devices = state.enumerate_devices_cached();
    let target = devices.iter().find(|d| d.device.endpoint_id == endpoint_id);
    let online = target.is_some();
    let label = target.map(|d| d.device.friendly_name.clone());

    if !online {
        let fallback = devices
            .first()
            .map(|d| d.device.endpoint_id.clone())
            .unwrap_or_default();
        let fallback_label = devices.first().map(|d| d.device.friendly_name.clone());
        let wanted_text = label.clone().unwrap_or_else(|| "所选设备".into());
        return ipc::RouteResult {
            ok: false,
            degraded: true,
            endpoint_id: fallback,
            wanted_label: label,
            notice: format!(
                "「{}」当前未连接，已降级到默认设备「{}」。设备重新连接后会自动恢复。",
                wanted_text,
                fallback_label.unwrap_or_else(|| "系统默认".into()),
            ),
        };
    }

    match policy::set_persisted_endpoint(pid, &endpoint_id) {
        Ok(()) => {
            let exe = state
                .exe_name_for_pid(pid)
                .unwrap_or_else(|| format!("pid:{pid}"));
            state.remember_route(&exe, &endpoint_id);

            ipc::RouteResult {
                ok: true,
                degraded: false,
                endpoint_id,
                wanted_label: label.clone(),
                notice: format!(
                    "已设为「{}」。**正在播放的声音需重启该应用后才会走新设备**\
                     （系统按应用持久化偏好，不迁移已在播放的流）。",
                    label.as_deref().unwrap_or("所选设备")
                ),
            }
        }
        Err(e) => ipc::RouteResult {
            ok: false,
            degraded: false,
            endpoint_id: String::new(),
            wanted_label: label,
            notice: format!("设置失败：{e}"),
        },
    }
}

#[tauri::command]
pub fn restore_app_routing(state: tauri::State<'_, Arc<AppState>>, pid: u32) -> bool {
    let ok = policy::restore_system_default(pid).is_ok();
    if ok {
        if let Some(exe) = state.exe_name_for_pid(pid) {
            state.forget_route(&exe);
        }
    }
    ok
}

#[tauri::command]
pub fn clear_all_routing(state: tauri::State<'_, Arc<AppState>>) -> bool {
    let ok = policy::clear_all_persisted().is_ok();
    if ok {
        state.clear_route_memory();
    }
    ok
}

#[tauri::command]
pub fn probe_route_support() -> ipc::RouteSupport {
    let usbip = driver_status::usbip_driver_installed();
    match policy::probe_factory() {
        Ok(info) => ipc::RouteSupport {
            available: true,
            iid: Some(info.iid),
            variant: Some(info.variant.to_string()),
            reason: None,
            usbip_driver_installed: usbip,
        },
        Err(e) => ipc::RouteSupport {
            available: false,
            iid: None,
            variant: None,
            reason: Some(format!("{e}")),
            usbip_driver_installed: usbip,
        },
    }
}

#[tauri::command]
pub fn get_app_route(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
) -> Option<ipc::AppRouteInfo> {
    let mem = state.route_memory_for(&exe_name)?;
    let devices = state.enumerate_devices_cached();
    let online = devices.iter().any(|d| d.device.endpoint_id == mem.endpoint_id);
    let label = devices
        .iter()
        .find(|d| d.device.endpoint_id == mem.endpoint_id)
        .map(|d| d.device.friendly_name.clone())
        .unwrap_or_else(|| mem.friendly_alias.clone());
    Some(ipc::AppRouteInfo {
        exe_name,
        endpoint_id: mem.endpoint_id.clone(),
        endpoint_label: label,
        online,
        degraded: !online,
    })
}

#[tauri::command]
pub fn remember_app_route(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
) -> bool {
    state.remember_route(&exe_name, &endpoint_id);
    true
}

#[tauri::command]
pub fn list_route_memory(state: tauri::State<'_, Arc<AppState>>) -> Vec<ipc::AppRouteInfo> {
    let devices = state.enumerate_devices_cached();
    state
        .all_routes()
        .into_iter()
        .map(|(exe, mem)| {
            let online = devices.iter().any(|d| d.device.endpoint_id == mem.endpoint_id);
            let label = devices
                .iter()
                .find(|d| d.device.endpoint_id == mem.endpoint_id)
                .map(|d| d.device.friendly_name.clone())
                .unwrap_or_else(|| mem.friendly_alias.clone());
            ipc::AppRouteInfo {
                exe_name: exe,
                endpoint_id: mem.endpoint_id.clone(),
                endpoint_label: label,
                online,
                degraded: !online,
            }
        })
        .collect()
}
