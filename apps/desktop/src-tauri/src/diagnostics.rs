//! 诊断报告快照组装：系统环境、驱动健康度、虚拟通道状态、矩阵引擎与物理设备枚举。

use std::sync::Arc;

use crate::app_settings;
use crate::audio_engine;
use crate::debug_log;
use crate::driver_status;
use crate::routing_coordinator::to_virtual_audio_dto;
use crate::state::AppState;
use crate::system_startup;
use crate::window;

/// 生成供“一键导出完整诊断报告”写入的即时运行时状态快照文本。
#[must_use]
pub fn build_diagnostic_snapshot_text(state: &Arc<AppState>) -> String {
    let mut out = String::with_capacity(4096);
    let exe_path = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".into());
    let elevated = system_startup::is_process_elevated();
    let frame = window::current_frame_info(window::BackdropKind::None);
    let startup = system_startup::get_startup_status();

    out.push_str(&format!(
        "应用版本: {}\nOS Build: {}\n管理员权限: {}\n自启模式: {} (admin={}, delay={}s)\n程序路径: {}\n配置目录: {}\n日志目录: {}\n\n",
        env!("CARGO_PKG_VERSION"),
        frame.os_build,
        elevated,
        startup.backend,
        startup.run_as_admin,
        startup.delay_secs,
        exe_path,
        app_settings::config_dir().display(),
        debug_log::log_dir().display()
    ));

    if let Ok(cfg) = state.settings.lock() {
        out.push_str(&format!(
            "全局设置: buffer={} ({}ms), max_cables={}, denoise={} ({}%), eq={}, log_enabled={}, log_level={}, blacklisted_apps={}\n\n",
            cfg.buffer_profile,
            cfg.buffer_ms(),
            cfg.virtual_cable_count,
            cfg.denoise_enabled,
            cfg.denoise_mix,
            cfg.eq_enabled,
            cfg.debug_logging,
            cfg.debug_log_level,
            cfg.blacklisted_apps.len()
        ));
    }

    let health = driver_status::probe_driver_health_fresh();
    out.push_str(&format!(
        "[驱动全链路自检]\nstate: {}\nhealthy: {}\nsummary: {}\ndetail: {}\ninstaller_flag: {:?}\nservice_registered: {}\ndriver_files_present: {}\nvhci_interface_present: {}\nvhci_interface_path: {:?}\nvhci_accessible: {}\nvhci_open_error_code: {:?}\nvc_runtime_ok: {}\nmissing_vc_dlls: {:?}\nusbip_exe_path: {:?}\nusbip_tools_complete: {}\ndevnode_available: {}\nrepairable: {}\n\n",
        health.state,
        health.healthy,
        health.summary,
        health.detail,
        health.installer_flag,
        health.service_registered,
        health.driver_files_present,
        health.vhci_interface_present,
        health.vhci_interface_path,
        health.vhci_accessible,
        health.vhci_open_error_code,
        health.vc_runtime_ok,
        health.missing_vc_dlls,
        health.usbip_exe_path,
        health.usbip_tools_complete,
        health.devnode_available,
        health.repairable
    ));

    let max_cables = state
        .settings
        .lock()
        .map(|s| s.virtual_cable_count)
        .unwrap_or(4);
    let virt_dto = state
        .virt_audio
        .lock()
        .ok()
        .map(|g| to_virtual_audio_dto(g.as_ref(), max_cables));
    if let Some(v) = virt_dto {
        out.push_str(&format!(
            "[虚拟音频子系统]\nstatus: {} (available={}, cables={}/{}, port={}, repairable={})\nmessage: {}\ndetail: {:?}\n\n",
            v.status,
            v.available,
            v.cable_count,
            v.max_cables,
            v.port,
            v.repairable,
            v.message,
            v.detail
        ));
    }

    let (limit, active) = state
        .app_routes
        .lock()
        .map(|m| (m.cable_limit(), m.active_cable_count()))
        .unwrap_or((max_cables, 0));
    let mx = state.matrix_engine.status(limit, active);
    out.push_str(&format!(
        "[矩阵混音引擎]\nrunning: {}, buffer_ms: {}, active_cables: {}/{}\n",
        mx.running, mx.buffer_ms, mx.active_cables, mx.total_cables
    ));
    for o in &mx.outputs {
        out.push_str(&format!(
            "  - {} | state={} | feeds={} | fill={:.1}% | lat={:.1}ms | err={:?}\n",
            o.label,
            o.state,
            o.feed_count,
            o.fill_ratio * 100.0,
            o.buffer_latency_ms,
            o.error
        ));
    }

    out.push_str("\n[物理输出设备]\n");
    let def_ep = state
        .default_render_cache
        .lock()
        .ok()
        .and_then(|g| g.clone());
    if let Ok(eps) = state.device_cache.lock() {
        for e in eps.iter().filter(|ep| audio_engine::is_target_endpoint(ep.name())) {
            let mark = if def_ep.as_ref() == Some(&e.device.endpoint_id) {
                " [默认]"
            } else {
                ""
            };
            out.push_str(&format!(
                "  - {}{} | {} | id={}\n",
                e.device.friendly_name, mark, e.mix_format, e.device.endpoint_id
            ));
        }
    }

    let bt = state.bt_sink.snapshot().with_session(&state.sessions);
    if bt.active {
        out.push_str(&format!(
            "\n蓝牙输出核对 | Windows 常规={:?} | 多媒体={:?} | 活动会话={:?}\n",
            crate::system_audio::get_default_render(), bt.multimedia_endpoint_id, bt.render_endpoint_id
        ));
    }
    out.push_str(&format!(
        "\n[蓝牙音频接收 (A2DP Sink)]\nactive: {} | state: {} | mode: {} | os_supported: {} | has_adapter: {} | classic: {} | radio: {} | name: {} | addr: {}\nconnectable: {} | discoverable: {} ({}s)\ncod_preset: {:?} (reg_major={:?}, reg_type={:?}) | live_cod: {} (pending_reload={})\nconnected: {:?} | devices: {}\n",
        bt.active,
        bt.overall_state,
        bt.output_routing_mode,
        bt.adapter.os_supported,
        bt.adapter.has_adapter,
        bt.adapter.classic_supported,
        bt.adapter.radio_state,
        bt.adapter.local_name,
        bt.adapter.local_address,
        bt.adapter.connectable,
        bt.adapter.discoverable,
        bt.adapter.discoverable_remaining_secs,
        bt.cod.configured_preset,
        bt.cod.reg_cod_major,
        bt.cod.reg_cod_type,
        bt.cod.live_cod_label,
        bt.cod.pending_reload,
        bt.connected_device_name,
        bt.devices.len()
    ));
    for d in &bt.devices {
        out.push_str(&format!(
            "  - {} | state={} | enabled={} | last={} | err={:?}\n",
            d.name, d.state, d.is_enabled, d.is_last_connected, d.last_error
        ));
    }
    out
}
