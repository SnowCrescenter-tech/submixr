//! DSP（AI 降噪、高级门控、10 段均衡器与 EqualizerAPO 导入）与配方管理 IPC 命令。

use std::sync::Arc;

use tauri::Emitter;

use crate::audio_engine;
use crate::debug_log;
use crate::dto::DspSettingsDto;
use crate::profiles;
use crate::routing_coordinator::{
    apply_dsp_to_engine, apply_profile_impl, schedule_dsp_apply, sync_dsp_to_settings,
};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::system_audio;
use crate::tray::sync_tray_icon;

#[tauri::command]
pub fn get_dsp_settings(state: tauri::State<'_, Arc<AppState>>) -> DspSettingsDto {
    let s = lock_unpoison(&state.dsp);
    DspSettingsDto::from(&*s)
}

#[tauri::command]
pub async fn set_denoise(
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
    mix: u8,
) -> Result<DspSettingsDto, String> {
    let (out, toggled) = {
        let mut s = lock_unpoison(&state.dsp);
        let prev_enabled = s.denoise_enabled;
        s.denoise_enabled = enabled;
        s.denoise_mix = mix.min(100);
        (DspSettingsDto::from(&*s), prev_enabled != enabled)
    };
    if toggled {
        debug_log::info(
            "dsp",
            format!(
                "设置 AI 降噪：enabled={} mix={}%",
                out.denoise_enabled, out.denoise_mix
            ),
        );
        let st = Arc::clone(&state);
        tauri::async_runtime::spawn_blocking(move || {
            sync_dsp_to_settings(&st);
            apply_dsp_to_engine(&st);
        })
        .await
        .map_err(|e| format!("应用 AI 降噪开关失败：{e}"))?;
    } else {
        debug_log::debug("dsp", format!("调整 AI 降噪强度：mix={}%", out.denoise_mix));
        schedule_dsp_apply(&state);
    }
    Ok(out)
}

#[tauri::command]
pub fn set_denoise_advanced(
    state: tauri::State<'_, Arc<AppState>>,
    vad_threshold: f32,
    max_attenuation_db: f32,
) -> DspSettingsDto {
    let out = {
        let mut s = lock_unpoison(&state.dsp);
        s.vad_threshold = if vad_threshold.is_finite() {
            vad_threshold.clamp(0.0, 0.95)
        } else {
            0.0
        };
        s.max_attenuation_db = if max_attenuation_db.is_finite() {
            max_attenuation_db.clamp(0.0, 40.0)
        } else {
            24.0
        };
        DspSettingsDto::from(&*s)
    };
    debug_log::debug(
        "dsp",
        format!(
            "设置高级降噪参数：vad={:.2} max_atten={:.1}dB",
            out.vad_threshold, out.max_attenuation_db
        ),
    );
    schedule_dsp_apply(&state);
    out
}

#[tauri::command]
pub async fn set_eq_enabled(
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
    preamp_db: f32,
) -> Result<DspSettingsDto, String> {
    let out = {
        let mut s = lock_unpoison(&state.dsp);
        s.eq_enabled = enabled;
        s.preamp_db = preamp_db.clamp(-20.0, 20.0);
        DspSettingsDto::from(&*s)
    };
    debug_log::info(
        "dsp",
        format!(
            "设置 10 段 EQ：enabled={} preamp={:.1}dB",
            out.eq_enabled, out.preamp_db
        ),
    );
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        sync_dsp_to_settings(&st);
        apply_dsp_to_engine(&st);
    })
    .await
    .map_err(|e| format!("应用均衡器设置失败：{e}"))?;
    Ok(out)
}

#[tauri::command]
pub fn set_eq_preamp(
    state: tauri::State<'_, Arc<AppState>>,
    preamp_db: f32,
) -> DspSettingsDto {
    let out = {
        let mut s = lock_unpoison(&state.dsp);
        s.preamp_db = if preamp_db.is_finite() {
            preamp_db.clamp(-20.0, 20.0)
        } else {
            0.0
        };
        DspSettingsDto::from(&*s)
    };
    schedule_dsp_apply(&state);
    debug_log::trace("dsp", format!("调整 EQ 预放大={:.1}dB", out.preamp_db));
    out
}

#[tauri::command]
pub fn set_eq_band(
    state: tauri::State<'_, Arc<AppState>>,
    index: usize,
    gain_db: f32,
) -> Result<DspSettingsDto, String> {
    let out = {
        let mut s = lock_unpoison(&state.dsp);
        if index >= s.band_gains.len() {
            return Err(format!(
                "段索引 {index} 越界（共 {} 段）",
                s.band_gains.len()
            ));
        }
        s.band_gains[index] = gain_db.clamp(-24.0, 24.0);
        DspSettingsDto::from(&*s)
    };
    schedule_dsp_apply(&state);
    debug_log::trace("dsp", format!("调整 EQ 段 #{index} 增益={gain_db:.1}dB"));
    Ok(out)
}

#[tauri::command]
pub async fn set_eq_bands(
    state: tauri::State<'_, Arc<AppState>>,
    gains: Vec<f32>,
) -> Result<DspSettingsDto, String> {
    let out = {
        let mut s = lock_unpoison(&state.dsp);
        if gains.len() != s.band_gains.len() {
            return Err(format!(
                "增益数量 {} 与段数 {} 不一致",
                gains.len(),
                s.band_gains.len()
            ));
        }
        for (dst, src) in s.band_gains.iter_mut().zip(gains.iter()) {
            *dst = src.clamp(-24.0, 24.0);
        }
        DspSettingsDto::from(&*s)
    };
    debug_log::info("dsp", "批量更新 10 段 EQ 曲线");
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        sync_dsp_to_settings(&st);
        apply_dsp_to_engine(&st);
    })
    .await
    .map_err(|e| format!("应用均衡器预置失败：{e}"))?;
    Ok(out)
}

#[tauri::command]
pub fn load_eqapo_config(
    state: tauri::State<'_, Arc<AppState>>,
    text: String,
) -> Result<Vec<String>, String> {
    use submixr_dsp::eq::DynamicEq;
    use submixr_dsp::eq_parser::load_from_config;

    let mut eq = DynamicEq::new(10);
    let warnings = load_from_config(&mut eq, &text).map_err(|e| {
        debug_log::warn("dsp", format!("导入 EqualizerAPO 配置失败：{e}"));
        e.to_string()
    })?;

    {
        let mut s = lock_unpoison(&state.dsp);
        s.preamp_db = eq.preamp_db();
        for i in 0..s.band_gains.len() {
            if let Some((_, _, gain, _, _)) = eq.band_params(i) {
                s.band_gains[i] = gain;
            }
        }
    }

    sync_dsp_to_settings(&state);
    apply_dsp_to_engine(&state);
    debug_log::info(
        "dsp",
        format!("导入 EqualizerAPO 配置完成，警告 {} 条", warnings.len()),
    );

    Ok(warnings.iter().map(|w| w.to_string()).collect())
}

#[tauri::command]
pub async fn get_mic_chain_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<audio_engine::MicChainStatusDto, String> {
    let engine = Arc::clone(&state.audio_engine);
    let mut dto = tauri::async_runtime::spawn_blocking(move || engine.mic_status())
        .await
        .map_err(|e| format!("读取麦克风状态任务失败：{e}"))?;
    if let Ok(s) = state.dsp.lock() {
        dto.denoise_enabled = s.denoise_enabled;
        dto.denoise_mix = if s.denoise_enabled { s.denoise_mix } else { 0 };
    }
    Ok(dto)
}

#[tauri::command]
pub fn list_profiles() -> Vec<profiles::ProfileSummary> {
    profiles::list_all()
}

#[tauri::command]
pub async fn apply_profile(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    name: String,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    let target = name.clone();
    let report = tauri::async_runtime::spawn_blocking(move || apply_profile_impl(&st, &target))
        .await
        .map_err(|e| format!("应用场景方案任务失败：{e}"))??;
    let _ = app.emit("routes-updated", ());
    let _ = app.emit("apps-updated", ());
    let _ = app.emit("settings-updated", ());
    sync_tray_icon(&app);
    Ok(report)
}

/// 同步采集当前默认设备、全部应用路由与可选 DSP 参数并保存为场景方案（供 IPC 与自检共调）。
pub fn save_profile_impl(
    state: &Arc<AppState>,
    name: &str,
    include_dsp: bool,
    overwrite: bool,
) -> Result<String, String> {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() {
        return Err("场景方案名称不能为空".into());
    }
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    let default_output_id = system_audio::get_default_render().filter(|id| {
        eps.iter()
            .any(|e| audio_engine::is_target_endpoint(e.name()) && e.device.endpoint_id == *id)
    });
    let default_output_name = default_output_id.as_ref().and_then(|id| {
        eps.iter()
            .find(|e| e.device.endpoint_id == *id)
            .map(|e| e.device.friendly_name.clone())
    });

    let in_eps = submixr_audio::endpoint::enumerate_capture_endpoints().unwrap_or_default();
    let default_input_id = system_audio::get_default_capture()
        .filter(|id| in_eps.iter().any(|e| e.device.endpoint_id == *id));
    let default_input_name = default_input_id.as_ref().and_then(|id| {
        in_eps
            .iter()
            .find(|e| e.device.endpoint_id == *id)
            .map(|e| e.device.friendly_name.clone())
    });

    let mut app_routes = lock_unpoison(&state.app_routes).all_routes();
    // 补齐场景快照中各应用路由的友好软件名（优先会话 PE 元数据，防止明细裸露 .exe）
    let session_snap = state.sessions.snapshot();
    for route in &mut app_routes {
        if route
            .display_name
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            continue;
        }
        let key = crate::app_routing::normalize_exe_key(&route.exe_name);
        let exe_path = session_snap
            .apps
            .iter()
            .find(|a| crate::app_routing::normalize_exe_key(&a.exe_name) == key)
            .and_then(|a| a.exe_path.clone())
            .or_else(|| {
                crate::platform::process::find_pids_by_exe(&route.exe_name)
                    .into_iter()
                    .find_map(crate::platform::process::exe_path_for_pid)
            });
        let friendly = crate::platform::process::display_name_for_exe(
            &route.exe_name,
            exe_path.as_deref(),
        );
        if !friendly.is_empty() {
            route.display_name = Some(friendly);
        }
    }
    let dsp = if include_dsp {
        let s = lock_unpoison(&state.dsp);
        Some(profiles::SceneDspSnapshot {
            denoise_enabled: s.denoise_enabled,
            denoise_mix: s.denoise_mix,
            vad_threshold: s.vad_threshold,
            max_attenuation_db: s.max_attenuation_db,
            eq_enabled: s.eq_enabled,
            preamp_db: s.preamp_db,
            band_gains: s.band_gains.clone(),
        })
    } else {
        None
    };

    let scene = profiles::SceneProfile {
        schema_version: 1,
        name: trimmed.clone(),
        description: String::new(),
        default_output_id,
        default_output_name,
        default_input_id,
        default_input_name,
        apply_routes: true,
        app_routes,
        include_dsp,
        dsp,
        updated_at_epoch_ms: profiles::now_epoch_ms(),
    };

    let path = profiles::save_scene(&scene, overwrite)?;
    debug_log::info(
        "profile",
        format!(
            "保存场景方案「{trimmed}」（overwrite={overwrite}, include_dsp={include_dsp}）-> {}",
            path.display()
        ),
    );
    Ok(path.display().to_string())
}

#[tauri::command]
pub async fn save_profile(
    state: tauri::State<'_, Arc<AppState>>,
    name: String,
    include_dsp: Option<bool>,
    overwrite: Option<bool>,
) -> Result<String, String> {
    let inc_dsp = include_dsp.unwrap_or(true);
    let allow_overwrite = overwrite.unwrap_or(false);
    let st = Arc::clone(&state);

    tauri::async_runtime::spawn_blocking(move || {
        save_profile_impl(&st, &name, inc_dsp, allow_overwrite)
    })
    .await
    .map_err(|e| format!("保存场景方案失败：{e}"))?
}

#[tauri::command]
pub fn rename_profile(old_name: String, new_name: String) -> Result<(), String> {
    debug_log::info(
        "profile",
        format!("重命名场景方案：「{old_name}」->「{new_name}」"),
    );
    profiles::rename_scene(&old_name, &new_name)
}

#[tauri::command]
pub fn duplicate_profile(source_name: String, new_name: Option<String>) -> Result<String, String> {
    let created = profiles::duplicate_scene(&source_name, new_name.as_deref().unwrap_or(""))?;
    debug_log::info(
        "profile",
        format!("复制场景方案：「{source_name}」->「{}」", created.name),
    );
    Ok(created.name)
}

#[tauri::command]
pub fn export_profile_json(name: String) -> Result<String, String> {
    profiles::export_scene_json(&name)
}

#[tauri::command]
pub fn import_profile_json(json_text: String) -> Result<String, String> {
    let created = profiles::import_scene_json(&json_text)?;
    debug_log::info("profile", format!("导入场景方案：「{}」", created.name));
    Ok(created.name)
}

#[tauri::command]
pub fn delete_profile(name: String) -> Result<(), String> {
    debug_log::info("profile", format!("删除用户场景方案「{name}」"));
    profiles::delete(&name)
}
