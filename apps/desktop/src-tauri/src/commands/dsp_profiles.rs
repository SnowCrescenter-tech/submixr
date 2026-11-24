//! DSP（AI 降噪、高级门控、10 段均衡器与 EqualizerAPO 导入）与配方管理 IPC 命令。

use std::sync::Arc;

use crate::audio_engine;
use crate::debug_log;
use crate::dto::DspSettingsDto;
use crate::profiles;
use crate::routing_coordinator::{
    apply_dsp_to_engine, apply_profile_impl, schedule_dsp_apply, sync_dsp_to_settings,
};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;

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
pub fn get_mic_chain_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> audio_engine::MicChainStatusDto {
    let mut dto = state.audio_engine.mic_status();
    if let Ok(s) = state.dsp.lock() {
        dto.denoise_enabled = s.denoise_enabled;
        dto.denoise_mix = if s.denoise_enabled { s.denoise_mix } else { 0 };
    }
    dto
}

#[tauri::command]
pub fn list_profiles() -> Vec<profiles::ProfileSummary> {
    profiles::list_all()
}

#[tauri::command]
pub fn apply_profile(
    state: tauri::State<'_, Arc<AppState>>,
    name: String,
) -> Result<String, String> {
    apply_profile_impl(&state, &name)
}

#[tauri::command]
pub fn save_profile(
    state: tauri::State<'_, Arc<AppState>>,
    name: String,
) -> Result<String, String> {
    use submixr_audio::profile::{DspConfig, MicNoiseSuppression, MultiOutConfig};

    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("配方名不能为空".into());
    }

    let mut p = submixr_audio::profile::Profile::new(trimmed);
    {
        let s = lock_unpoison(&state.dsp);
        p.dsp = DspConfig {
            mic_noise_suppression: MicNoiseSuppression {
                enabled: s.denoise_enabled,
                mix_percent: s.denoise_mix,
            },
            device_eq: Default::default(),
        };
        if s.preamp_db.abs() > f32::EPSILON {
            p.dsp.device_eq.insert(
                "默认设备".into(),
                submixr_audio::profile::DeviceEq {
                    enabled: s.eq_enabled,
                    preamp_db: s.preamp_db,
                    filters: Vec::new(),
                    extra: Default::default(),
                },
            );
        }
    }
    p.multi_out = MultiOutConfig::default();

    let path = profiles::save(&p)?;
    debug_log::info("profile", format!("保存设备配方「{trimmed}」-> {}", path.display()));
    Ok(path.display().to_string())
}

#[tauri::command]
pub fn delete_profile(name: String) -> Result<(), String> {
    debug_log::info("profile", format!("删除用户设备配方「{name}」"));
    profiles::delete(&name)
}
