//! 蓝牙音频接收（A2DP Sink）与可选 CoD 伪装 Tauri IPC 命令。

use std::sync::Arc;

use tauri::Emitter;

use crate::app_settings;
use crate::bluetooth_sink::{BluetoothSinkStatusDto, CodProfilePreset};
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;

/// 读取蓝牙接收当前状态快照。
#[tauri::command]
pub async fn get_bt_sink_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BluetoothSinkStatusDto, String> {
    let mut dto = state.bt_sink.snapshot();
    if dto.active {
        // 显式选择输出后可能早于默认端点变更通知，直接核对媒体角色。
        dto.multimedia_endpoint_id = tauri::async_runtime::spawn_blocking(crate::system_audio::get_multimedia_render)
            .await.unwrap_or(dto.multimedia_endpoint_id);
    }
    Ok(dto.with_session(&state.sessions))
}

/// 激活或停用蓝牙虚拟耳机接收服务，并持久化启用状态。
#[tauri::command]
pub async fn set_bt_sink_active(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    active: bool,
) -> Result<BluetoothSinkStatusDto, String> {
    let st = Arc::clone(&state);
    let (experimental_enabled, auto_discover, auto_reconnect, last_id) = {
        let cfg = lock_unpoison(&st.settings);
        (
            cfg.experimental_bt_sink,
            cfg.bt_sink_auto_discover,
            cfg.bt_sink_auto_reconnect,
            cfg.bt_sink_last_device_id.clone(),
        )
    };
    if active && !experimental_enabled {
        return Err("请先在「设置 -> 常规 -> 实验性功能」中开启虚拟蓝牙音频接收".to_string());
    }

    let dto = tauri::async_runtime::spawn_blocking(move || -> Result<BluetoothSinkStatusDto, String> {
        if active {
            st.bt_sink
                .activate(auto_discover, auto_reconnect, last_id)
        } else {
            st.bt_sink.deactivate()
        }
    })
    .await
    .map_err(|e| format!("蓝牙任务执行失败：{e}"))??;

    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.bt_sink_enabled = active;
        cfg.sanitize();
        let _ = app_settings::save_settings_to(&app_settings::settings_path(), &cfg);
    }
    let _ = app.emit("settings-updated", ());
    Ok(dto.with_session(&state.sessions))
}

/// 手动开启或关闭蓝牙限时可发现模式。
#[tauri::command]
pub async fn set_bt_discoverable(
    state: tauri::State<'_, Arc<AppState>>,
    discoverable: bool,
    duration_secs: Option<u32>,
) -> Result<BluetoothSinkStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || st.bt_sink.set_discoverable(discoverable, duration_secs))
        .await
        .map_err(|e| format!("蓝牙任务执行失败：{e}"))?
        .map(|dto| dto.with_session(&state.sessions))
}

/// 主动刷新蓝牙适配器与已配对音频源设备列表。
#[tauri::command]
pub async fn refresh_bt_sink_devices(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BluetoothSinkStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || st.bt_sink.refresh())
        .await
        .map(|dto| dto.with_session(&state.sessions))
        .map_err(|e| format!("蓝牙任务执行失败：{e}"))
}

/// 主动发起连接到指定已配对蓝牙音频源设备，并在成功后记录最近连接设备 ID。
#[tauri::command]
pub async fn connect_bt_sink_device(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    device_id: String,
) -> Result<BluetoothSinkStatusDto, String> {
    let trimmed = device_id.trim().to_string();
    if trimmed.is_empty() {
        return Err("设备标识不能为空".to_string());
    }
    let st = Arc::clone(&state);
    let id_for_task = trimmed.clone();
    let dto = tauri::async_runtime::spawn_blocking(move || st.bt_sink.connect_device(&id_for_task))
        .await
        .map_err(|e| format!("蓝牙任务执行失败：{e}"))??;

    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.bt_sink_last_device_id = trimmed;
        cfg.sanitize();
        let _ = app_settings::save_settings_to(&app_settings::settings_path(), &cfg);
    }
    let _ = app.emit("settings-updated", ());
    Ok(dto.with_session(&state.sessions))
}

/// 断开指定远程蓝牙音频源设备（保持接收服务继续待命）。
#[tauri::command]
pub async fn disconnect_bt_sink_device(
    state: tauri::State<'_, Arc<AppState>>,
    device_id: String,
) -> Result<BluetoothSinkStatusDto, String> {
    let trimmed = device_id.trim().to_string();
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || st.bt_sink.disconnect_device(&trimmed))
        .await
        .map_err(|e| format!("蓝牙任务执行失败：{e}"))?
}

/// 热重连当前已连接的蓝牙音频流（释放旧流后重建并重新绑定当前系统默认输出设备）。
#[tauri::command]
pub async fn reconnect_bt_sink_stream(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BluetoothSinkStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || st.bt_sink.reconnect_active_stream())
        .await
        .map_err(|e| format!("蓝牙音频通路刷新任务失败：{e}"))?
        .map(|dto| dto.with_session(&state.sessions))
}

/// 保存蓝牙接收行为偏好（自动开放发现、自动重连）。
#[tauri::command]
pub fn set_bt_sink_preferences(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    auto_discover: bool,
    auto_reconnect: bool,
) -> Result<app_settings::AppSettings, String> {
    let (snapshot, last_id) = {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.bt_sink_auto_discover = auto_discover;
        cfg.bt_sink_auto_reconnect = auto_reconnect;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        (cfg.clone(), cfg.bt_sink_last_device_id.clone())
    };
    state.bt_sink.set_preferences(auto_reconnect, last_id);
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

/// 打开 Windows 系统“蓝牙和其他设备”设置页以便配对新设备。
#[tauri::command]
pub fn open_bt_system_settings(state: tauri::State<'_, Arc<AppState>>) -> Result<(), String> {
    state.bt_sink.open_system_settings()
}

/// 打开 Windows 系统“关于”设置页以便修改计算机名称（本机蓝牙广播名）。
#[tauri::command]
pub fn open_bt_about_settings(state: tauri::State<'_, Arc<AppState>>) -> Result<(), String> {
    state.bt_sink.open_about_settings()
}

/// 应用蓝牙耳机身份（CoD）伪装预设（需管理员授权写入驱动注册表，并可选立即重载适配器）。
#[tauri::command]
pub async fn apply_bt_cod_preset(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    preset: String,
    reload_adapter: bool,
) -> Result<BluetoothSinkStatusDto, String> {
    let parsed = CodProfilePreset::from_str_opt(&preset)
        .ok_or_else(|| format!("不支持的蓝牙设备类别预设：{preset}"))?;
    let (auto_reconnect, last_device_id) = {
        let cfg = lock_unpoison(&state.settings);
        (cfg.bt_sink_auto_reconnect, cfg.bt_sink_last_device_id.clone())
    };
    let st = Arc::clone(&state);
    let dto = tauri::async_runtime::spawn_blocking(move || {
        st.bt_sink
            .apply_cod_preset_with_prefs(parsed, reload_adapter, auto_reconnect, last_device_id)
    })
    .await
    .map_err(|e| format!("蓝牙身份配置任务执行失败：{e}"))??;

    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.bt_sink_cod_preset = parsed.as_str().to_string();
        cfg.sanitize();
        let _ = app_settings::save_settings_to(&app_settings::settings_path(), &cfg);
    }
    let _ = app.emit("settings-updated", ());
    Ok(dto)
}

/// 一键重置 CoD 注册表为默认并强行拉起异常/禁用态本机蓝牙适配器。
#[tauri::command]
pub async fn recover_bt_adapter(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BluetoothSinkStatusDto, String> {
    let (auto_reconnect, last_device_id) = {
        let cfg = lock_unpoison(&state.settings);
        (cfg.bt_sink_auto_reconnect, cfg.bt_sink_last_device_id.clone())
    };
    let st = Arc::clone(&state);
    let dto = tauri::async_runtime::spawn_blocking(move || {
        st.bt_sink.recover_adapter(auto_reconnect, last_device_id)
    })
    .await
    .map_err(|e| format!("恢复蓝牙适配器任务执行失败：{e}"))??;

    {
        let mut cfg = lock_unpoison(&state.settings);
        cfg.bt_sink_cod_preset = CodProfilePreset::Default.as_str().to_string();
        cfg.sanitize();
        let _ = app_settings::save_settings_to(&app_settings::settings_path(), &cfg);
    }
    let _ = app.emit("settings-updated", ());
    Ok(dto)
}
