//! 系统默认输出/输入设备、端点主音量、静音控制与提示音 IPC 命令。

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::Emitter;

use crate::audio_engine;
use crate::debug_log;
use crate::dto::{EndpointItem, PhysicalDeviceDto, SystemAudioSupport};
use crate::routing_coordinator::reconcile_routes_inner;
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::system_audio;
use crate::tray::sync_tray_icon;

#[tauri::command]
pub fn play_volume_preview_tone(endpoint_id: Option<String>) -> Result<bool, String> {
    let res = system_audio::play_volume_preview_tone(endpoint_id.as_deref());
    if let Err(ref e) = res {
        debug_log::warn("sysaudio", format!("播放音量测试反馈音失败：{e}"));
    }
    res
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
            if !dtos.iter().any(|d| d.endpoint_id == id) {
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

        let effective_def = def_id
            .as_ref()
            .filter(|id| dtos.iter().any(|d| &d.endpoint_id == *id))
            .cloned()
            .or_else(|| dtos.first().map(|d| d.endpoint_id.clone()));
        *lock_unpoison(&st.default_render_cache) = effective_def.clone();

        for dto in &mut dtos {
            dto.is_default = effective_def.as_ref() == Some(&dto.endpoint_id);
        }
        dtos
    })
    .await
    .map_err(|e| format!("枚举物理输出设备失败：{e}"))
}

#[tauri::command]
pub async fn list_physical_inputs() -> Result<Vec<PhysicalDeviceDto>, String> {
    tauri::async_runtime::spawn_blocking(|| {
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
