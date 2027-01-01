//! 将蓝牙外设枚举、驱动调用和状态复查隔离到后台线程。

use std::sync::Arc;
use std::time::Instant;

use tauri::Emitter;

use crate::bluetooth_audio::{self, BluetoothAudioSnapshot, OPERATION_TIMEOUT, TIMEOUT_MESSAGE};
use crate::debug_log;
use crate::state::AppState;

#[tauri::command]
pub async fn list_bluetooth_audio_devices() -> Result<BluetoothAudioSnapshot, String> {
    tokio::time::timeout(
        OPERATION_TIMEOUT,
        tauri::async_runtime::spawn_blocking(bluetooth_audio::list),
    )
    .await
    .map_err(|_| "枚举蓝牙音频设备超时，请检查系统蓝牙设置".to_string())?
    .map_err(|e| format!("读取蓝牙音频设备失败：{e}"))?
}

#[tauri::command]
pub async fn set_bluetooth_audio_connected(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    device_id: String,
    connected: bool,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let deadline = Instant::now() + OPERATION_TIMEOUT;
    let task = tauri::async_runtime::spawn_blocking(move || {
        let seq = state.audio_engine.device_event_seq();
        bluetooth_audio::set_connected(&device_id, connected, deadline)?;
        // 正常的端点变更由现有监听线程合并处理，仅在驱动没有发通知时补一次同步。
        if state.audio_engine.device_event_seq() == seq {
            crate::routing_coordinator::reconcile_routes_inner(&state, true);
            crate::tray::sync_tray_icon(&app);
            let _ = app.emit("routes-updated", ());
        }
        Ok::<(), String>(())
    });
    let result = tokio::time::timeout(OPERATION_TIMEOUT, task)
        .await
        .map_err(|_| TIMEOUT_MESSAGE.to_string())?
        .map_err(|e| format!("蓝牙音频操作失败：{e}"))?;
    if let Err(error) = &result {
        debug_log::warn("bt-audio", error);
    }
    result
}
