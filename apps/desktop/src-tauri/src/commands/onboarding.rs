//! 首次使用引导流程开关与进度持久化 IPC 命令。

use std::sync::Arc;

use crate::app_settings;
use crate::runtime_util::lock_unpoison;
use crate::state::{AppState, OnboardingStep};

#[tauri::command]
pub fn onboarding_begin(state: tauri::State<'_, Arc<AppState>>) {
    state.onboarding.begin();
}

#[tauri::command]
pub fn onboarding_step(state: tauri::State<'_, Arc<AppState>>, step: String) {
    let s = match step.as_str() {
        "ask" => OnboardingStep::AskMultiOut,
        "pick" => OnboardingStep::PickDevices,
        "enable" => OnboardingStep::Enabling,
        "done" => OnboardingStep::Done,
        _ => return,
    };
    state.onboarding.set_step(s);
}

#[tauri::command]
pub fn onboarding_finish(state: tauri::State<'_, Arc<AppState>>) -> u64 {
    let ms = state.onboarding.finish();
    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.onboarding_completed = true;
        let _ = app_settings::save_settings(&cfg);
    }
    ms
}

#[tauri::command]
pub fn skip_onboarding(state: tauri::State<'_, Arc<AppState>>) -> bool {
    let _ = state.onboarding.finish();
    let mut cfg = lock_unpoison(&state.settings);
    cfg.onboarding_completed = true;
    let _ = app_settings::save_settings(&cfg);
    true
}

#[tauri::command]
pub fn reset_onboarding(state: tauri::State<'_, Arc<AppState>>) -> bool {
    state.onboarding.reset();
    let mut cfg = lock_unpoison(&state.settings);
    cfg.onboarding_completed = false;
    let _ = app_settings::save_settings(&cfg);
    true
}

#[tauri::command]
pub fn onboarding_completed(state: tauri::State<'_, Arc<AppState>>) -> bool {
    state.onboarding.completed()
}
