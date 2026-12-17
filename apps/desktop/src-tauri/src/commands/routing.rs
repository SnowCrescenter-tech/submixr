//! 现代 Per-App 自定义多设备路由、分路增益/延迟调节与会话枚举/控音 IPC 命令。

use std::sync::Arc;

use tauri::Emitter;

use crate::app_routing;
use crate::app_settings;
use crate::audio_engine;
use crate::debug_log;
use crate::dto::{
    AppRow, DeviceOption, OutputDevice, PhysicalDeviceDto, PopoverDeviceGroupDto,
    PopoverMixerSnapshotDto,
};
use crate::policy;
use crate::routing_coordinator::{
    build_active_session_app_rows, build_current_app_rows, cached_device_options,
    online_physical_from_eps, reconcile_routes_inner, refresh_device_cache, schedule_routes_save,
};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::tray::sync_tray_icon;

#[tauri::command]
pub async fn set_app_custom_route(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    pid: Option<u32>,
    endpoint_ids: Vec<String>,
) -> Result<Option<AppRow>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<AppRow>, String> {
        let exe_key = app_settings::normalize_blacklist_entry(&exe_name);
        if !exe_key.is_empty() && lock_unpoison(&st.settings).blacklist_set().contains(&exe_key) {
            return Err(format!(
                "应用 {exe_name} 已加入软件黑名单，请先在设置中移除后再配置路由"
            ));
        }
        if endpoint_ids.len() >= 2 {
            let is_mirror_strategy = {
                let mgr = lock_unpoison(&st.app_routes);
                mgr.get(&exe_name)
                    .is_some_and(|r| r.strategy == app_routing::MultiOutStrategy::LoopbackMirror)
            };
            if !is_mirror_strategy {
                let virt_err = st
                    .virt_audio
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|v| v.status()))
                    .and_then(|s| {
                        if s.is_failure() {
                            Some(s.detailed_message())
                        } else {
                            None
                        }
                    });
                if let Some(reason) = virt_err {
                    debug_log::warn(
                        "route",
                        format!("应用 {exe_name} 启用多设备输出失败（虚拟音频不可用）：{reason}"),
                    );
                    let friendly = st
                        .virt_audio
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|v| v.status().user_message().to_string()))
                        .unwrap_or_else(|| {
                            "多设备同时输出暂不可用，请修复虚拟音频或切换为「拷贝镜像」模式".into()
                        });
                    return Err(friendly);
                }
            }
        }

        let mut all_eps = lock_unpoison(&st.device_cache).clone();
        let need_refresh = endpoint_ids.iter().any(|want| {
            !all_eps
                .iter()
                .any(|e| &e.device.endpoint_id == want && audio_engine::is_target_endpoint(e.name()))
        });
        if need_refresh || all_eps.is_empty() {
            all_eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            *lock_unpoison(&st.device_cache) = all_eps.clone();
        }

        let phys_eps: Vec<&submixr_audio::EndpointInfo> = all_eps
            .iter()
            .filter(|e| audio_engine::is_target_endpoint(e.name()))
            .collect();

        let mut specs = Vec::with_capacity(endpoint_ids.len());
        {
            let mgr = lock_unpoison(&st.app_routes);
            let prev_targets = mgr
                .get(&exe_name)
                .map(|r| r.targets.as_slice())
                .unwrap_or(&[]);

            for ep_id in &endpoint_ids {
                if let Some(ep) = phys_eps.iter().find(|e| &e.device.endpoint_id == ep_id) {
                    let fp = submixr_audio::DeviceFingerprint::from_device(&ep.device);
                    let prev = prev_targets
                        .iter()
                        .find(|t| t.fingerprint.endpoint_id == *ep_id)
                        .or_else(|| {
                            prev_targets.iter().find(|t| {
                                crate::device_memory::is_usable_container_id(
                                    &t.fingerprint.container_id,
                                ) && t
                                    .fingerprint
                                    .container_id
                                    .eq_ignore_ascii_case(&fp.container_id)
                                    && t.label.eq_ignore_ascii_case(&ep.device.friendly_name)
                            })
                        });
                    specs.push(app_routing::AppTargetSpec::new(
                        crate::router::StoredFingerprint::from(&fp),
                        ep.device.friendly_name.clone(),
                        prev.map(|p| p.gain).unwrap_or(1.0),
                        prev.map(|p| p.delay_ms).unwrap_or(0),
                    ));
                } else if let Some(prev) =
                    prev_targets.iter().find(|t| t.fingerprint.endpoint_id == *ep_id)
                {
                    specs.push(prev.clone());
                } else {
                    debug_log::warn("route", format!("为 {exe_name} 配置的设备已离线：{ep_id}"));
                    return Err(format!("所选输出设备已离线或不可用：{ep_id}"));
                }
            }
        }

        let spec_labels: Vec<String> = specs.iter().map(|s| s.label.clone()).collect();
        // 同步解析软件友好展示名，便于场景方案明细不再裸露 .exe
        let resolved_display_name = {
            let key = app_routing::normalize_exe_key(&exe_name);
            let session_path = st
                .sessions
                .snapshot()
                .apps
                .into_iter()
                .find(|a| app_routing::normalize_exe_key(&a.exe_name) == key)
                .and_then(|a| a.exe_path);
            let exe_path = session_path
                .or_else(|| pid.and_then(crate::platform::process::exe_path_for_pid))
                .or_else(|| {
                    crate::platform::process::find_pids_by_exe(&exe_name)
                        .into_iter()
                        .find_map(crate::platform::process::exe_path_for_pid)
                });
            exe_path
                .as_deref()
                .and_then(crate::platform::process::friendly_name_for_exe_path)
        };
        let assigned_cable = {
            let mut mgr = lock_unpoison(&st.app_routes);
            let cable = mgr.set_route(&exe_name, specs)?;
            if resolved_display_name.is_some() {
                mgr.set_display_name(&exe_name, resolved_display_name);
            }
            if let Err(e) = mgr.save_to(&app_routing::routes_path()) {
                eprintln!("[routing] 保存应用路由失败：{e}");
                debug_log::error("route", format!("保存应用路由失败：{e}"));
            }
            cable
        };
        debug_log::info(
            "route",
            format!(
                "已更新应用输出路由：exe={exe_name} pid={pid:?} 目标=[{}]",
                spec_labels.join(" + ")
            ),
        );

        if endpoint_ids.is_empty() {
            let key = app_routing::normalize_exe_key(&exe_name);
            let mut release_pids: Vec<u32> = pid.into_iter().filter(|&p| p > 0).collect();
            if !key.is_empty() {
                for (p, name) in crate::platform::process::running_processes_snapshot() {
                    if p > 0
                        && !crate::platform::process::is_current_app_process(p, Some(&name))
                        && app_routing::normalize_exe_key(&name) == key
                        && !release_pids.contains(&p)
                    {
                        release_pids.push(p);
                    }
                }
            }
            let mut bindings = lock_unpoison(&st.last_applied_bindings);
            for p in release_pids {
                let _ = policy::restore_system_default(p);
                bindings.insert(p, None);
            }
        } else {
            // 清除目标应用同名全部运行中进程在内存中的端点缓存，强制重新校准 Windows 端点绑定，避免状态滞后
            let key = app_routing::normalize_exe_key(&exe_name);
            let mut clear_pids: Vec<u32> = pid.into_iter().filter(|&p| p > 0).collect();
            if !key.is_empty() {
                for (p, name) in crate::platform::process::running_processes_snapshot() {
                    if p > 0 && app_routing::normalize_exe_key(&name) == key && !clear_pids.contains(&p) {
                        clear_pids.push(p);
                    }
                }
            }
            let mut bindings = lock_unpoison(&st.last_applied_bindings);
            for p in clear_pids {
                bindings.remove(&p);
            }
        }

        // 先同步刷新最新音频会话，确保多进程或刚迁流产生的新子进程 PID 进入本次协调视野
        st.sessions.refresh_sync();

        let force_virtual_refresh = if endpoint_ids.len() >= 2 {
            true
        } else if let Some(cable_idx) = assigned_cable {
            let prod = submixr_virt::branding::product_name(cable_idx + 1);
            !all_eps.iter().any(|e| {
                audio_engine::is_our_endpoint_name(e.name()) && e.name().contains(&prod)
            })
        } else {
            false
        };
        reconcile_routes_inner(&st, force_virtual_refresh);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);

        let found = build_current_app_rows(&st)
            .into_iter()
            .find(|a| a.exe_name.eq_ignore_ascii_case(&exe_name));
        Ok(found)
    })
    .await
    .map_err(|e| format!("后台更新路由失败：{e}"))?
}

#[tauri::command]
pub async fn set_app_route_strategy(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    pid: Option<u32>,
    strategy: String,
) -> Result<Option<AppRow>, String> {
    let parsed = app_routing::MultiOutStrategy::from_str_opt(&strategy)
        .ok_or_else(|| format!("不支持的多设备策略：{strategy}"))?;
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<AppRow>, String> {
        let exe_key = app_settings::normalize_blacklist_entry(&exe_name);
        if !exe_key.is_empty() && lock_unpoison(&st.settings).blacklist_set().contains(&exe_key) {
            return Err(format!(
                "应用 {exe_name} 已加入软件黑名单，请先在设置中移除后再配置策略"
            ));
        }

        if parsed == app_routing::MultiOutStrategy::VirtualCable {
            let has_multi = lock_unpoison(&st.app_routes)
                .get(&exe_name)
                .is_some_and(|r| r.targets.len() >= 2);
            if has_multi {
                let virt_err = st
                    .virt_audio
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|v| v.status()))
                    .and_then(|s| if s.is_failure() { Some(s.user_message().to_string()) } else { None });
                if let Some(msg) = virt_err {
                    return Err(msg);
                }
            }
        }

        let assigned_cable = {
            let mut mgr = lock_unpoison(&st.app_routes);
            let cable = mgr.set_strategy(&exe_name, parsed)?;
            if let Err(e) = mgr.save_to(&app_routing::routes_path()) {
                debug_log::error("route", format!("保存应用策略失败：{e}"));
            }
            cable
        };
        debug_log::info(
            "route",
            format!(
                "已切换应用多设备策略：exe={exe_name} strategy={} assigned_cable={assigned_cable:?}",
                parsed.as_str()
            ),
        );

        let key = app_routing::normalize_exe_key(&exe_name);
        let mut clear_pids: Vec<u32> = pid.into_iter().filter(|&p| p > 0).collect();
        if !key.is_empty() {
            for (p, name) in crate::platform::process::running_processes_snapshot() {
                if p > 0 && app_routing::normalize_exe_key(&name) == key && !clear_pids.contains(&p) {
                    clear_pids.push(p);
                }
            }
        }
        {
            let mut bindings = lock_unpoison(&st.last_applied_bindings);
            for p in clear_pids {
                if parsed == app_routing::MultiOutStrategy::LoopbackMirror {
                    let _ = policy::restore_system_default(p);
                    bindings.insert(p, None);
                } else {
                    bindings.remove(&p);
                }
            }
        }

        st.sessions.refresh_sync();
        reconcile_routes_inner(&st, true);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);

        let found = build_current_app_rows(&st)
            .into_iter()
            .find(|a| a.exe_name.eq_ignore_ascii_case(&exe_name));
        Ok(found)
    })
    .await
    .map_err(|e| format!("切换多设备策略失败：{e}"))?
}

async fn update_target_param<F>(
    state: Arc<AppState>,
    err_ctx: &'static str,
    updater: F,
) -> Result<bool, String>
where
    F: FnOnce(&mut app_routing::AppRouteManager, &[app_routing::OnlinePhysicalDevice]) -> bool
        + Send
        + 'static,
{
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let eps = lock_unpoison(&state.device_cache).clone();
        let online_phys = online_physical_from_eps(&eps);
        let ok = {
            let mut mgr = lock_unpoison(&state.app_routes);
            updater(&mut mgr, &online_phys)
        };
        if ok {
            reconcile_routes_inner(&state, false);
            schedule_routes_save(&state);
        }
        Ok(ok)
    })
    .await
    .map_err(|e| format!("{err_ctx}失败：{e}"))?
}

#[tauri::command]
pub async fn set_app_target_gain(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
    gain: f32,
) -> Result<bool, String> {
    update_target_param(Arc::clone(&state), "调整分路增益", move |mgr, online_phys| {
        let ok = mgr.update_target_gain(&exe_name, &endpoint_id, gain, online_phys);
        if ok {
            debug_log::debug(
                "route",
                format!("调整分路增益 exe={exe_name} ep={endpoint_id} gain={gain:.2}"),
            );
        }
        ok
    })
    .await
}

#[tauri::command]
pub async fn set_app_target_delay(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
    delay_ms: i32,
) -> Result<bool, String> {
    update_target_param(Arc::clone(&state), "调整分路延迟", move |mgr, online_phys| {
        let ok = mgr.update_target_delay(&exe_name, &endpoint_id, delay_ms, online_phys);
        if ok {
            debug_log::debug(
                "route",
                format!("调整分路延迟 exe={exe_name} ep={endpoint_id} delay={delay_ms}ms"),
            );
        }
        ok
    })
    .await
}

#[tauri::command]
pub async fn reset_app_route(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    pid: Option<u32>,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let removed = {
            let mut mgr = lock_unpoison(&st.app_routes);
            let c = mgr.clear_route(&exe_name);
            mgr.save_to(&app_routing::routes_path())?;
            c.is_some()
        };
        let key = app_routing::normalize_exe_key(&exe_name);
        let mut release_pids: Vec<u32> = pid.into_iter().filter(|&p| p > 0).collect();
        if !key.is_empty() {
            for (p, name) in crate::platform::process::running_processes_snapshot() {
                if p > 0
                    && !crate::platform::process::is_current_app_process(p, Some(&name))
                    && app_routing::normalize_exe_key(&name) == key
                    && !release_pids.contains(&p)
                {
                    release_pids.push(p);
                }
            }
        }
        {
            let mut bindings = lock_unpoison(&st.last_applied_bindings);
            for p in release_pids {
                let _ = policy::restore_system_default(p);
                bindings.insert(p, None);
            }
        }
        st.sessions.refresh_sync();
        debug_log::info(
            "route",
            format!("重置应用路由为跟随默认：exe={exe_name} removed={removed}"),
        );
        reconcile_routes_inner(&st, false);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);
        Ok(removed)
    })
    .await
    .map_err(|e| format!("重置应用路由失败：{e}"))?
}

#[tauri::command]
pub async fn clear_all_custom_routes(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        {
            let mut mgr = lock_unpoison(&st.app_routes);
            mgr.clear_all();
            mgr.save_to(&app_routing::routes_path())?;
        }
        let _ = policy::clear_all_persisted();
        lock_unpoison(&st.last_applied_bindings).clear();
        debug_log::info("route", "已清空全部应用自定义输出路由并恢复默认");
        reconcile_routes_inner(&st, false);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);
        Ok(true)
    })
    .await
    .map_err(|e| format!("清空应用路由失败：{e}"))?
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PopoverAppCounts {
    /// 可见应用总条目数（读取当前会话快照与已配路由，零进程/注册表/图标开销）
    pub total: usize,
    /// 已配置自定义多设备/指定路由的应用数
    pub custom: usize,
}

#[tauri::command]
pub fn get_popover_app_counts(state: tauri::State<'_, Arc<AppState>>) -> PopoverAppCounts {
    let snap = state.sessions.snapshot();
    let blacklist = lock_unpoison(&state.settings).blacklist_set();
    let mgr = lock_unpoison(&state.app_routes);
    let mut seen = std::collections::HashSet::with_capacity(snap.apps.len());
    let mut custom = 0usize;
    for a in &snap.apps {
        if crate::platform::process::is_current_app_process(a.pid, Some(&a.exe_name)) {
            continue;
        }
        let key = app_routing::normalize_exe_key(&a.exe_name);
        if key.is_empty() || blacklist.contains(&key) || !seen.insert(key.clone()) {
            continue;
        }
        if mgr.get(&key).is_some_and(|r| !r.targets.is_empty()) {
            custom += 1;
        }
    }
    PopoverAppCounts {
        total: seen.len(),
        custom,
    }
}

/// 一次性聚合托盘左键浮窗所需的活跃输出设备分组、下挂应用与默认麦克风静音状态。
#[tauri::command]
pub async fn get_popover_mixer_snapshot(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<PopoverMixerSnapshotDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || build_popover_mixer_snapshot(&st))
        .await
        .map_err(|e| format!("读取托盘混音快照失败：{e}"))
}

fn build_popover_mixer_snapshot(state: &Arc<AppState>) -> PopoverMixerSnapshotDto {
    let mut eps = lock_unpoison(&state.device_cache).clone();
    if eps.is_empty() {
        eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
        *lock_unpoison(&state.device_cache) = eps.clone();
    }

    let raw_def_out = crate::system_audio::get_default_render();
    let phys_eps: Vec<&submixr_audio::EndpointInfo> = eps
        .iter()
        .filter(|e| audio_engine::is_target_endpoint(e.name()))
        .collect();

    let default_output_id = raw_def_out
        .as_ref()
        .filter(|id| phys_eps.iter().any(|e| &e.device.endpoint_id == *id))
        .cloned()
        .or_else(|| phys_eps.first().map(|e| e.device.endpoint_id.clone()));

    let all_outputs: Vec<PhysicalDeviceDto> = phys_eps
        .iter()
        .map(|e| PhysicalDeviceDto {
            endpoint_id: e.device.endpoint_id.clone(),
            friendly_name: e.device.friendly_name.clone(),
            format: format!("{}", e.mix_format),
            container_id: e.device.container_id.clone(),
            is_default: default_output_id.as_deref() == Some(e.device.endpoint_id.as_str()),
        })
        .collect();

    // 托盘浮窗仅需存在真实音频会话的应用，跳过后台进程枚举与注册表待机应用扫描
    let all_apps = build_active_session_app_rows(state);
    let total_app_count = all_apps.len();
    let custom_app_count = all_apps
        .iter()
        .filter(|a| a.route_mode != "default")
        .count();

    // 仅将存在真实音频会话的应用挂载到托盘对应物理输出设备下（支持多路同播在各自目标设备下出现）
    let mut grouped_apps: std::collections::HashMap<String, Vec<AppRow>> =
        std::collections::HashMap::new();
    for app in all_apps.into_iter().filter(|a| a.has_session) {
        let mut target_ids: Vec<String> = app
            .effective_targets
            .iter()
            .filter(|t| t.online)
            .map(|t| t.endpoint_id.clone())
            .collect();

        if target_ids.is_empty() {
            if let Some(ep) = app
                .active_render_endpoint_id
                .as_ref()
                .filter(|id| all_outputs.iter().any(|o| o.endpoint_id.eq_ignore_ascii_case(id)))
            {
                target_ids.push(ep.clone());
            } else if let Some(def) = default_output_id.as_ref() {
                target_ids.push(def.clone());
            }
        }

        let mut dedup: Vec<String> = Vec::new();
        for tid in target_ids {
            if let Some(matched) = all_outputs
                .iter()
                .find(|o| o.endpoint_id.eq_ignore_ascii_case(&tid))
            {
                if !dedup.contains(&matched.endpoint_id) {
                    dedup.push(matched.endpoint_id.clone());
                }
            }
        }
        if dedup.is_empty() {
            if let Some(def) = default_output_id.as_ref() {
                dedup.push(def.clone());
            }
        }
        for ep_id in dedup {
            grouped_apps.entry(ep_id).or_default().push(app.clone());
        }
    }

    // 返回全部在线物理输出设备，单次 COM 枚举批量读出各设备主音量与静音状态
    let out_ids: Vec<&str> = all_outputs.iter().map(|d| d.endpoint_id.as_str()).collect();
    let vol_map = crate::system_audio::get_endpoints_volume_and_mute(&out_ids);
    let mut device_groups: Vec<PopoverDeviceGroupDto> = Vec::with_capacity(all_outputs.len());
    for dev in &all_outputs {
        let apps = grouped_apps.remove(&dev.endpoint_id).unwrap_or_default();
        let (volume, muted) = vol_map.get(&dev.endpoint_id).copied().unwrap_or((0.8, false));
        device_groups.push(PopoverDeviceGroupDto {
            endpoint_id: dev.endpoint_id.clone(),
            friendly_name: dev.friendly_name.clone(),
            is_default: dev.is_default,
            volume,
            muted,
            apps,
        });
    }

    // 系统默认输出始终排首位，其余设备按有活跃应用优先、应用数降序、名称升序排列
    device_groups.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| (!b.apps.is_empty()).cmp(&(!a.apps.is_empty())))
            .then_with(|| b.apps.len().cmp(&a.apps.len()))
            .then_with(|| a.friendly_name.to_lowercase().cmp(&b.friendly_name.to_lowercase()))
    });

    // 读取默认麦克风最小信息（单次按 ID 定位属性与静音态，零全量麦克风 IAudioClient 激活开销）
    let default_input_id = crate::system_audio::get_default_capture();
    let (default_input_name, default_input_muted) = if let Some(in_id) = default_input_id.as_deref() {
        crate::system_audio::get_endpoint_friendly_name_and_mute(in_id)
    } else {
        (None, false)
    };

    PopoverMixerSnapshotDto {
        default_output_id,
        all_outputs,
        device_groups,
        default_input_id,
        default_input_name,
        default_input_muted,
        total_app_count,
        custom_app_count,
    }
}

#[tauri::command]
pub async fn list_apps(state: tauri::State<'_, Arc<AppState>>) -> Result<Vec<AppRow>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || build_current_app_rows(&st))
        .await
        .map_err(|e| format!("读取应用列表失败：{e}"))
}

#[tauri::command]
pub fn set_session_volume(
    state: tauri::State<'_, Arc<AppState>>,
    hash: u32,
    volume: f32,
) -> bool {
    debug_log::trace(
        "session",
        format!("设置应用会话音量 hash=0x{hash:08X} vol={volume:.2}"),
    );
    state.sessions.set_volume(hash, volume);
    true
}

#[tauri::command]
pub fn set_session_mute(state: tauri::State<'_, Arc<AppState>>, hash: u32, mute: bool) -> bool {
    debug_log::info(
        "session",
        format!("切换应用会话静音 hash=0x{hash:08X} mute={mute}"),
    );
    state.sessions.set_mute(hash, mute);
    true
}

#[tauri::command]
pub fn refresh_sessions(state: tauri::State<'_, Arc<AppState>>) -> usize {
    state.sessions.refresh();
    state.sessions.active_count()
}

#[tauri::command]
pub fn enumerate_outputs() -> Vec<OutputDevice> {
    match submixr_audio::PhysicalEndpoint::enumerate() {
        Ok(eps) => eps
            .iter()
            .map(|e| OutputDevice {
                endpoint_id: e.device.endpoint_id.clone(),
                friendly_name: e.device.friendly_name.clone(),
                format: format!("{}", e.mix_format),
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[tauri::command]
pub fn list_devices(state: tauri::State<'_, Arc<AppState>>) -> Vec<DeviceOption> {
    refresh_device_cache(&state);
    cached_device_options(&state)
}

#[tauri::command]
pub fn list_devices_cached(state: tauri::State<'_, Arc<AppState>>) -> Vec<DeviceOption> {
    cached_device_options(&state)
}
