//! Submixr 桌面端入口：托盘常驻 + 浮窗 + 路由抽屉。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_icon;
mod app_routing;
mod app_settings;
mod art_tokens;
mod audio_common;
mod audio_engine;
mod bluetooth_audio;
mod bluetooth_sink;
mod bootstrap;
mod cli_auto;
mod commands;
mod debug_log;
mod device_events;
mod device_memory;
mod diagnostics;
mod driver_repair;
mod driver_status;
mod dto;
mod hotkeys;
mod installer_mode;
mod ipc;
mod matrix_engine;
mod mirror_engine;
mod platform;
mod policy;
mod profiles;
mod router;
mod routing_coordinator;
mod rule_exec;
mod rule_runtime;
mod rules;
mod runtime_util;
mod session;
mod state;
mod storage;
mod system_audio;
mod system_startup;
mod theme;
mod tray;
mod ui_audit;
mod virtual_audio;
mod window;
mod wireless_battery;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--dump-sessions") {
        println!("{}", session::dump_sessions());
        return;
    }
    if args.iter().any(|a| a == "--verify-exe-names") {
        println!("{}", session::verify_exe_name_fallback());
        return;
    }

    if let Some(cli) = installer_mode::parse_installer_cli(&args) {
        installer_mode::run(cli);
        return;
    }

    if let Some(startup_cli) = system_startup::parse_apply_startup_cli(&args) {
        let code = system_startup::run_apply_startup_cli(&startup_cli);
        std::process::exit(code);
    }

    if let Some(cod_cli) = bluetooth_sink::parse_apply_cod_cli(&args) {
        let code = bluetooth_sink::run_apply_cod_cli(&cod_cli);
        std::process::exit(code);
    }

    if let Some(pid) = args
        .iter()
        .position(|a| a == "--wait-pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<u32>().ok())
    {
        system_startup::wait_for_pid_exit(pid, 4_000);
    }

    bootstrap::run(args);
}
