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
use crate::routing_coordinator::{
    build_active_session_app_rows, build_current_app_rows, cached_device_options, clear_all_bindings,
    online_physical_from_eps, reconcile_app_routes, reconcile_routes_inner, refresh_device_cache,
    schedule_routes_save,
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
    expected_endpoint_ids: Option<Vec<String>>,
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
        // 清单打开期间设备可能掉线，新增的端点必须仍在线，原有离线目标可继续保留。
        let added = expected_endpoint_ids.as_ref().is_some_and(|original| {
            endpoint_ids.iter().any(|id| !original.contains(id))
        });
        if added || need_refresh || all_eps.is_empty() {
            all_eps = submixr_audio::PhysicalEndpoint::enumerate()
                .map_err(|e| format!("无法核对当前输出设备：{e}"))?;
            *lock_unpoison(&st.device_cache) = all_eps.clone();
        }

        let online = online_physical_from_eps(&all_eps);

        let mut specs = Vec::with_capacity(endpoint_ids.len());
        let previous;
        {
            let mgr = lock_unpoison(&st.app_routes);
            previous = mgr.get(&exe_name).cloned();
            if let Some(expected) = &expected_endpoint_ids {
                let ids = previous.iter().flat_map(|r| &r.targets).map(|t| {
                    app_routing::match_online_device(&t.fingerprint, &online)
                        .map_or(&t.fingerprint.endpoint_id, |m| &m.fingerprint.endpoint_id)
                });
                if !ids.eq(expected.iter()) {
                    return Err("输出设备已变化，请重新打开设备清单".into());
                }
            }
            let prev_targets = mgr
                .get(&exe_name)
                .map(|r| r.targets.as_slice())
                .unwrap_or(&[]);

            for ep_id in &endpoint_ids {
                if let Some(device) = online.iter().find(|d| &d.fingerprint.endpoint_id == ep_id) {
                    specs.push(app_routing::AppTargetSpec::for_device(device, prev_targets, &online));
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
            let settings = lock_unpoison(&st.settings);
            let mut mgr = lock_unpoison(&st.app_routes);
            if settings.blacklist_set().contains(&exe_key) || mgr.get(&exe_name) != previous.as_ref() {
                return Err("应用配置已更新，请刷新后重试".into());
            }
            // 落盘前保持原路由可用，失败时不能让界面与实际声音分离。
            let mut next = mgr.clone();
            let cable = next.set_route(&exe_name, specs)?;
            if resolved_display_name.is_some() {
                next.set_display_name(&exe_name, resolved_display_name);
            }
            next.save_to(&app_routing::routes_path())?;
            *mgr = next;
            cable
        };
        debug_log::info(
            "route",
            format!(
                "已更新应用输出路由：exe={exe_name} pid={pid:?} 目标=[{}]",
                spec_labels.join(" + ")
            ),
        );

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
        reconcile_app_routes(&st, force_virtual_refresh, Some((&exe_name, pid)));
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);

        let found = build_current_app_rows(&st)
            .into_iter()
            .find(|a| !a.is_bluetooth && a.exe_name.eq_ignore_ascii_case(&exe_name));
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

        st.sessions.refresh_sync();
        reconcile_app_routes(&st, true, Some((&exe_name, pid)));
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);

        let found = build_current_app_rows(&st)
            .into_iter()
            .find(|a| !a.is_bluetooth && a.exe_name.eq_ignore_ascii_case(&exe_name));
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

// 只推送给对侧窗口，避免拖动音量时触发两窗全量设备枚举。
fn publish_volume(window: &tauri::WebviewWindow, payload: serde_json::Value) {
    let peer = match window.label() {
        "workspace" => "popover",
        "popover" => "workspace",
        _ => return,
    };
    if let Err(err) = window.emit_to(peer, "target-volume-updated", payload) {
        debug_log::warn("volume", format!("同步音量到另一窗口失败：{err}"));
    }
}

#[tauri::command]
pub async fn set_app_target_gain(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
    gain: f32,
) -> Result<bool, String> {
    update_target_param(Arc::clone(&state), "调整分路增益", move |mgr, online_phys| {
        let ok = mgr.update_target_gain(&exe_name, &endpoint_id, gain, online_phys);
        if ok {
            publish_volume(&window, serde_json::json!({
                "exe": exe_name, "endpoint": endpoint_id, "gain": gain
            }));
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
pub async fn set_app_target_mute(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
    muted: bool,
) -> Result<bool, String> {
    update_target_param(Arc::clone(&state), "切换分路静音", move |mgr, online_phys| {
        let ok = mgr.update_target_mute(&exe_name, &endpoint_id, muted, online_phys);
        if ok {
            publish_volume(&window, serde_json::json!({
                "exe": exe_name, "endpoint": endpoint_id, "muted": muted
            }));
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
            let existed = mgr.get(&exe_name).is_some();
            mgr.clear_route(&exe_name);
            mgr.save_to(&app_routing::routes_path())?;
            existed
        };
        st.sessions.refresh_sync();
        debug_log::info(
            "route",
            format!("重置应用路由为跟随默认：exe={exe_name} removed={removed}"),
        );
        reconcile_app_routes(&st, false, Some((&exe_name, pid)));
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
        let cleared = clear_all_bindings(&st);
        reconcile_routes_inner(&st, false);
        cleared?;
        debug_log::info("route", "已清空全部应用自定义输出路由并恢复默认");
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
        if a.bluetooth_source.is_some() {
            seen.insert("bluetooth:a2dp".to_string());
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

    let mut all_outputs: Vec<PhysicalDeviceDto> = phys_eps
        .iter()
        .map(|e| PhysicalDeviceDto {
            endpoint_id: e.device.endpoint_id.clone(),
            friendly_name: e.device.friendly_name.clone(),
            format: format!("{}", e.mix_format),
            container_id: e.device.container_id.clone(),
            is_default: false,
        })
        .collect();

    let default_output_id = super::system_audio::mark_default_output(&mut all_outputs, raw_def_out.as_deref());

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
    let mut ungrouped_bluetooth = None;
    for mut app in all_apps.into_iter().filter(|a| a.has_session) {
        if app.is_bluetooth {
            // 未列出的虚拟端点不能借用默认音箱。此时托盘蓝牙卡片仍可单独调音。
            if let Some(output) = all_outputs.iter().find(|out| {
                app.active_render_endpoint_id.as_deref().is_some_and(|id| out.endpoint_id.eq_ignore_ascii_case(id))
            }) {
                grouped_apps.entry(output.endpoint_id.clone()).or_default().push(app);
            } else {
                ungrouped_bluetooth = Some(app);
            }
            continue;
        }
        let mut target_ids: Vec<String> = app
            .effective_targets
            .iter()
            .filter(|t| t.online)
            .map(|t| t.endpoint_id.clone())
            .collect();

        if app.route_mode == "multi" {
            // 与引擎规划一致。源设备可能不在用户勾选的镜像副设备中。
            if app.multi_out_strategy == "loopback_mirror" {
                let source = app.active_render_endpoint_id.as_ref()
                    .filter(|id| all_outputs.iter().any(|o| o.endpoint_id.eq_ignore_ascii_case(id)))
                    .or(default_output_id.as_ref())
                    .or_else(|| target_ids.first())
                    .cloned();
                if let Some(id) = source {
                    for target in &mut app.effective_targets {
                        target.independent = target.online && !target.endpoint_id.eq_ignore_ascii_case(&id);
                    }
                    target_ids.push(id);
                }
            } else if app.assigned_cable.is_some_and(|idx| {
                let name = submixr_virt::branding::product_name(idx + 1);
                eps.iter().any(|ep| audio_engine::is_our_endpoint_name(ep.name()) && ep.name().contains(&name))
            }) && app.driver_ready {
                for target in &mut app.effective_targets {
                    target.independent = target.online && !target.is_fallback;
                }
            }
        }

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
        // 最后一个目标接管原始行，单路输出无需复制图标和路由列表。
        if let Some(last) = dedup.pop() {
            for ep_id in dedup {
                grouped_apps.entry(ep_id).or_default().push(app.clone());
            }
            grouped_apps.entry(last).or_default().push(app);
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
        ungrouped_bluetooth,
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

async fn await_session_write(reply: std::sync::mpsc::Receiver<bool>) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        match reply.recv_timeout(std::time::Duration::from_millis(1500)) {
            Ok(ok) => Ok(ok),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Ok(false),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err("等待音频会话写入超时".into()),
        }
    })
    .await
    .map_err(|e| format!("等待音频会话写入失败：{e}"))?
}

#[tauri::command]
pub async fn set_session_volume(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    hash: u32,
    volume: f32,
) -> Result<bool, String> {
    if !volume.is_finite() {
        return Ok(false);
    }
    let volume = volume.clamp(0.0, 1.0);
    debug_log::trace(
        "session",
        format!("设置应用会话音量 hash=0x{hash:08X} vol={volume:.2}"),
    );
    if !await_session_write(state.sessions.request_volume(hash, volume)).await? {
        return Ok(false);
    }
    publish_volume(&window, serde_json::json!({"hash": hash, "volume": volume}));
    Ok(true)
}

#[tauri::command]
pub async fn set_session_mute(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    hash: u32,
    mute: bool,
) -> Result<bool, String> {
    debug_log::info(
        "session",
        format!("切换应用会话静音 hash=0x{hash:08X} mute={mute}"),
    );
    if !await_session_write(state.sessions.request_mute(hash, mute)).await? {
        return Ok(false);
    }
    publish_volume(&window, serde_json::json!({"hash": hash, "muted": mute}));
    Ok(true)
}

#[tauri::command]
pub async fn refresh_sessions(state: tauri::State<'_, Arc<AppState>>) -> Result<usize, String> {
    let sessions = state.sessions.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !sessions.try_refresh_sync() {
            return Err("音频会话刷新超时或线程已退出".into());
        }
        sessions.active_count()
    })
    .await
    .map_err(|e| format!("刷新音频会话失败：{e}"))?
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
