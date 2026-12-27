//! 系统默认输出/输入设备、端点主音量、静音控制与提示音 IPC 命令。

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::Emitter;

use crate::audio_engine;
use crate::debug_log;
use crate::dto::{
    EndpointItem, ManagedAudioDeviceDto, ManagedAudioDevicesResponse, PhysicalDeviceDto,
    SystemAudioSupport,
};
use crate::routing_coordinator::{reconcile_routes_inner, refresh_device_cache};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::system_audio;
use crate::tray::sync_tray_icon;
use crate::wireless_battery;

#[tauri::command]
pub fn play_volume_preview_tone(endpoint_id: Option<String>) -> Result<bool, String> {
    let res = system_audio::play_volume_preview_tone(endpoint_id.as_deref());
    if let Err(ref e) = res {
        debug_log::warn("sysaudio", format!("播放音量测试反馈音失败：{e}"));
    }
    res
}

/// Windows 默认输出可以是虚拟端点，内部路由的回退设备不能标成用户的默认输出。
pub(super) fn mark_default_output(outputs: &mut [PhysicalDeviceDto], default_id: Option<&str>) -> Option<String> {
    let mut matched = None;
    for output in outputs {
        output.is_default = default_id.is_some_and(|id| output.endpoint_id.eq_ignore_ascii_case(id));
        if output.is_default {
            matched = Some(output.endpoint_id.clone());
        }
    }
    matched
}

#[tauri::command]
pub async fn list_physical_outputs(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<PhysicalDeviceDto>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let eps = match submixr_audio::PhysicalEndpoint::enumerate() {
            Ok(list) => list,
            Err(e) => {
                debug_log::warn(
                    "sysaudio",
                    format!("PhysicalEndpoint::enumerate 失败：{e}，回退基础渲染枚举"),
                );
                Vec::new()
            }
        };
        *lock_unpoison(&st.device_cache) = eps.clone();
        let def_id = system_audio::get_default_render();
        let phys_only: Vec<&submixr_audio::EndpointInfo> = eps
            .iter()
            .filter(|e| audio_engine::is_target_endpoint(e.name()))
            .collect();

        let mut dtos: Vec<PhysicalDeviceDto> = phys_only
            .iter()
            .map(|e| PhysicalDeviceDto {
                endpoint_id: e.device.endpoint_id.clone(),
                friendly_name: e.device.friendly_name.clone(),
                format: format!("{}", e.mix_format),
                container_id: e.device.container_id.clone(),
                is_default: false,
            })
            .collect();

        // 若某些物理输出因独占占用等原因在主枚举中缺失，通过基础渲染枚举补齐展示，避免面板找不到设备
        for (id, name) in system_audio::list_render_devices() {
            if !audio_engine::is_target_endpoint(&name) {
                continue;
            }
            if !dtos.iter().any(|d| d.endpoint_id.eq_ignore_ascii_case(&id)) {
                debug_log::warn(
                    "sysaudio",
                    format!("物理输出端点「{name}」(id={id}) 未在主枚举中出现，使用基础枚举补齐"),
                );
                dtos.push(PhysicalDeviceDto {
                    endpoint_id: id,
                    friendly_name: name,
                    format: "48kHz / 32bit".to_string(),
                    container_id: String::new(),
                    is_default: false,
                });
            }
        }

        let effective_def = mark_default_output(&mut dtos, def_id.as_deref())
            .or_else(|| dtos.first().map(|d| d.endpoint_id.clone()));
        *lock_unpoison(&st.default_render_cache) = effective_def;
        dtos
    })
    .await
    .map_err(|e| format!("枚举物理输出设备失败：{e}"))
}

#[tauri::command]
pub async fn list_physical_inputs() -> Result<Vec<PhysicalDeviceDto>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        if let Ok(managed) = system_audio::list_managed_endpoints("capture", false) {
            return managed
                .into_iter()
                .filter(|e| audio_engine::is_target_endpoint(&e.friendly_name))
                .map(|e| PhysicalDeviceDto {
                    endpoint_id: e.endpoint_id,
                    friendly_name: e.friendly_name,
                    format: if e.format.is_empty() {
                        "48kHz / 16bit".to_string()
                    } else {
                        e.format
                    },
                    container_id: e.container_id,
                    is_default: e.is_default,
                })
                .collect();
        }
        let def_id = system_audio::get_default_capture();
        system_audio::list_capture_devices()
            .into_iter()
            .filter(|(_, name)| audio_engine::is_target_endpoint(name))
            .map(|(id, name)| PhysicalDeviceDto {
                is_default: def_id.as_ref() == Some(&id),
                endpoint_id: id,
                friendly_name: name,
                format: "48kHz / 16bit".to_string(),
                container_id: String::new(),
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举物理输入设备失败：{e}"))
}

#[tauri::command]
pub async fn list_output_endpoints() -> Result<Vec<EndpointItem>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        system_audio::list_render_devices()
            .into_iter()
            .filter(|(_, name)| audio_engine::is_target_endpoint(name))
            .map(|(id, name)| EndpointItem {
                endpoint_id: id,
                friendly_name: name,
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举输出端点失败：{e}"))
}

#[tauri::command]
pub async fn list_input_endpoints() -> Result<Vec<EndpointItem>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        system_audio::list_capture_devices()
            .into_iter()
            .filter(|(_, name)| audio_engine::is_target_endpoint(name))
            .map(|(id, name)| EndpointItem {
                endpoint_id: id,
                friendly_name: name,
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举输入端点失败：{e}"))
}

#[tauri::command]
pub async fn get_default_output() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(system_audio::get_default_render)
        .await
        .map_err(|e| format!("读取系统默认输出失败：{e}"))
}

#[tauri::command]
pub async fn get_default_input() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(system_audio::get_default_capture)
        .await
        .map_err(|e| format!("读取系统默认输入失败：{e}"))
}

#[tauri::command]
pub async fn set_default_output(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    endpoint_id: String,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let actual = system_audio::set_default_render(&endpoint_id)?;
        if let Ok(muted) = system_audio::get_endpoint_mute(&actual) {
            st.default_out_muted.store(muted, Ordering::SeqCst);
        }
        reconcile_routes_inner(&st, true);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);
        Ok(actual)
    })
    .await
    .map_err(|e| format!("设置默认输出失败：{e}"))?
}

#[tauri::command]
pub async fn set_default_input(endpoint_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || system_audio::set_default_capture(&endpoint_id))
        .await
        .map_err(|e| format!("设置默认输入失败：{e}"))?
}

#[tauri::command]
pub async fn set_endpoint_volume(endpoint_id: String, volume: f32) -> Result<f32, String> {
    tauri::async_runtime::spawn_blocking(move || {
        system_audio::set_endpoint_volume(&endpoint_id, volume)
    })
    .await
    .map_err(|e| format!("设置设备音量失败：{e}"))?
}

#[tauri::command]
pub async fn get_endpoint_volume(endpoint_id: String) -> Result<f32, String> {
    tauri::async_runtime::spawn_blocking(move || system_audio::get_endpoint_volume(&endpoint_id))
        .await
        .map_err(|e| format!("读取设备音量失败：{e}"))?
}

#[tauri::command]
pub async fn set_endpoint_mute(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    endpoint_id: String,
    mute: bool,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let actual = system_audio::set_endpoint_mute(&endpoint_id, mute)?;
        if let Some(def_out) = system_audio::get_default_render() {
            if def_out == endpoint_id {
                st.default_out_muted.store(actual, Ordering::SeqCst);
            }
        }
        sync_tray_icon(&app);
        Ok(actual)
    })
    .await
    .map_err(|e| format!("设置设备静音失败：{e}"))?
}

#[tauri::command]
pub async fn get_endpoint_mute(endpoint_id: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || system_audio::get_endpoint_mute(&endpoint_id))
        .await
        .map_err(|e| format!("读取设备静音失败：{e}"))?
}

#[tauri::command]
pub async fn probe_system_audio() -> Result<SystemAudioSupport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let (ok, reason) = system_audio::probe_capabilities();
        SystemAudioSupport {
            available: ok,
            reason,
        }
    })
    .await
    .map_err(|e| format!("探测系统音频能力失败：{e}"))
}

/// 枚举实验性“音频设备管理”页面所需的全状态音频设备列表与关联无线电量。
#[tauri::command]
pub async fn list_managed_audio_devices(
    state: tauri::State<'_, Arc<AppState>>,
    flow: String,
    include_inactive: bool,
    refresh_battery: Option<bool>,
) -> Result<ManagedAudioDevicesResponse, String> {
    let st = Arc::clone(&state);
    let normalized_flow = if flow.eq_ignore_ascii_case("capture") {
        "capture".to_string()
    } else {
        "render".to_string()
    };
    let force_battery = refresh_battery.unwrap_or(false);

    tauri::async_runtime::spawn_blocking(move || -> Result<ManagedAudioDevicesResponse, String> {
        let raw_list = system_audio::list_managed_endpoints(&normalized_flow, include_inactive)?;
        let (policy_ok, _) = system_audio::probe_capabilities();

        // 惰性原则：仅在用户开启实验性音频设备管理功能后才触发无线外设电量探测
        let exp_enabled = lock_unpoison(&st.settings).experimental_audio_devices;
        let bat_snap = if exp_enabled {
            st.wireless_battery.snapshot_or_poll(force_battery)
        } else {
            wireless_battery::BatteryCacheSnapshot::default()
        };

        let mut matched_keys: HashSet<String> = HashSet::new();
        let mut devices = Vec::with_capacity(raw_list.len());

        for ep in raw_list {
            if !audio_engine::is_target_endpoint(&ep.friendly_name) {
                continue;
            }
            let battery = wireless_battery::match_battery_for_audio_endpoint(
                &ep.friendly_name,
                &ep.device_desc,
                &ep.container_id,
                &bat_snap.items,
            )
            .cloned();
            if let Some(ref b) = battery {
                matched_keys.insert(b.key.clone());
            }
            devices.push(ManagedAudioDeviceDto {
                endpoint_id: ep.endpoint_id,
                flow: ep.flow,
                friendly_name: ep.friendly_name,
                device_desc: ep.device_desc,
                container_id: ep.container_id,
                state: ep.state,
                format: ep.format,
                volume: ep.volume,
                muted: ep.muted,
                is_default: ep.is_default,
                is_default_comm: ep.is_default_comm,
                battery,
            });
        }

        if normalized_flow == "render" {
            if let Some(def) = devices
                .iter()
                .find(|d| d.is_default && d.state == "active")
                .map(|d| d.endpoint_id.clone())
            {
                *lock_unpoison(&st.default_render_cache) = Some(def);
            }
        }

        let other_batteries = bat_snap
            .items
            .into_iter()
            .filter(|b| !matched_keys.contains(&b.key))
            .collect();

        Ok(ManagedAudioDevicesResponse {
            flow: normalized_flow,
            devices,
            other_batteries,
            battery_updated_at_ms: bat_snap.updated_at_epoch_ms,
            policy_config_available: policy_ok,
        })
    })
    .await
    .map_err(|e| format!("枚举音频设备管理列表失败：{e}"))?
}

/// 按角色设置默认音频设备（`flow`: `"render"` | `"capture"`, `role`: `"default"` | `"communications"` | `"all"`）。
#[tauri::command]
pub async fn set_device_default_role(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    endpoint_id: String,
    flow: String,
    role: String,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    let is_capture = flow.eq_ignore_ascii_case("capture");
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let actual = if is_capture {
            system_audio::set_default_capture_for_role(&endpoint_id, &role)?
        } else {
            system_audio::set_default_render_for_role(&endpoint_id, &role)?
        };
        if !is_capture {
            if let Some(def_out) = system_audio::get_default_render() {
                if let Ok(muted) = system_audio::get_endpoint_mute(&def_out) {
                    st.default_out_muted.store(muted, Ordering::SeqCst);
                }
            }
            reconcile_routes_inner(&st, true);
            sync_tray_icon(&app);
        }
        let _ = app.emit("routes-updated", ());
        Ok(actual)
    })
    .await
    .map_err(|e| format!("设置默认音频设备角色失败：{e}"))?
}

/// 一键启用或禁用指定物理音频端点，并触发路由与设备缓存同步。
#[tauri::command]
pub async fn set_audio_device_enabled(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    endpoint_id: String,
    enabled: bool,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let new_state = system_audio::set_endpoint_enabled(&endpoint_id, enabled)?;
        refresh_device_cache(&st);
        if let Some(def_out) = system_audio::get_default_render() {
            if let Ok(muted) = system_audio::get_endpoint_mute(&def_out) {
                st.default_out_muted.store(muted, Ordering::SeqCst);
            }
        }
        reconcile_routes_inner(&st, true);
        sync_tray_icon(&app);
        let _ = app.emit("routes-updated", ());
        Ok(new_state)
    })
    .await
    .map_err(|e| format!("切换音频设备启停状态失败：{e}"))?
}

/// 打开 Windows 经典声音控制面板（`tab`: `"render"` 播放页 / `"capture"` 录制页）。
#[tauri::command]
pub fn open_windows_sound_panel(tab: Option<String>) -> Result<(), String> {
    system_audio::open_windows_sound_panel(tab.as_deref().unwrap_or("render"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(id: &str) -> PhysicalDeviceDto {
        PhysicalDeviceDto {
            endpoint_id: id.into(),
            friendly_name: "音箱".into(),
            format: String::new(),
            container_id: String::new(),
            is_default: false,
        }
    }

    #[test]
    fn default_matches_canonical_id_even_for_identically_named_devices() {
        let mut outputs = [output("{A}"), output("{B}")];
        assert_eq!(
            mark_default_output(&mut outputs, Some("{b}")).as_deref(),
            Some("{B}")
        );
        assert!(!outputs[0].is_default && outputs[1].is_default);
    }

    #[test]
    fn missing_default_never_marks_first_physical_device() {
        let mut outputs = [output("{A}"), output("{B}")];
        for id in [None, Some("{virtual}")] {
            outputs[0].is_default = true;
            assert_eq!(mark_default_output(&mut outputs, id), None);
            assert!(outputs.iter().all(|d| !d.is_default));
        }
    }
}
