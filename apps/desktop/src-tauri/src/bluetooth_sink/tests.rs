//! 蓝牙接收子系统测试，硬件探测需单独指定运行。

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use super::cod::{
    build_recover_adapter_ps_script, build_reload_adapter_ps_script, compute_pending_reload,
    ensure_backup_written_at, parse_apply_cod_cli, summarize_ps_error, CodBackupRecord,
};
use super::dto::CodProfilePreset;
use super::radio::{
    decode_cod_fields, decode_cod_service_flags, describe_cod, format_bt_address, format_cod_hex,
};
use crate::storage::read_json_opt;

#[test]
#[ignore = "需要已开启的经典蓝牙适配器，仅读取设备状态"]
fn probe_local_a2dp_receiver() {
    let manager = super::BluetoothSinkManager::new();
    let snapshot = manager.refresh();
    let adapter = &snapshot.adapter;
    println!(
        "系统版本 {}，蓝牙状态 {}，允许传入 {}，设备类别 {} {}，可用音频源 {} 台",
        adapter.os_build,
        adapter.radio_state,
        adapter.connectable,
        snapshot.cod.live_cod_hex,
        snapshot.cod.live_cod_label,
        snapshot.devices.iter().filter(|d| d.is_enabled).count()
    );
    assert!(snapshot.last_error.is_none(), "{:?}", snapshot.last_error);
    assert!(adapter.os_supported && adapter.has_adapter && adapter.classic_supported);
    assert_eq!(adapter.radio_state, "on", "{:?}", adapter.adapter_error);
    assert!(!snapshot.active);
}

#[test]
fn cod_bitfield_decode_matches_bluetooth_sig() {
    // 0x240414: Service=Audio|Rendering(0x24), Major=4(Audio/Video), Minor=5(Loudspeaker)
    let raw_loudspeaker = (0x24u32 << 16) | (4u32 << 8) | (5u32 << 2);
    assert_eq!(decode_cod_fields(raw_loudspeaker), (4, 5));
    assert!(describe_cod(4, 5).contains("蓝牙音箱"));

    // 0x020104: Major=1(Computer), Minor=1(Desktop)
    let raw_desktop = (1u32 << 8) | (1u32 << 2);
    assert_eq!(decode_cod_fields(raw_desktop), (1, 1));
    assert!(describe_cod(1, 1).contains("台式机"));

    // Headphones: Major=4, Minor=6
    let raw_headphones = (4u32 << 8) | (6u32 << 2);
    assert_eq!(decode_cod_fields(raw_headphones), (4, 6));
    assert!(describe_cod(4, 6).contains("头戴式耳机"));

    // Car Audio & HiFi Audio
    assert!(describe_cod(4, 8).contains("车载音响"));
    assert!(!describe_cod(4, 2).contains("车载"));
    assert!(describe_cod(4, 10).contains("高保真"));

    // Hex 与服务类位解析
    let raw_win11 = 0x2E4418u32;
    assert_eq!(format_cod_hex(raw_win11), "0x2E4418");
    let flags = decode_cod_service_flags(raw_win11);
    assert!(flags.contains(&"Audio".to_string()));
    assert!(flags.contains(&"Rendering".to_string()));
    assert!(flags.contains(&"Capturing".to_string()));
    assert!(flags.contains(&"Networking".to_string()));
    assert!(flags.contains(&"LE Audio".to_string()));
}

#[test]
fn bt_address_formatting_works() {
    assert_eq!(format_bt_address(0), "");
    assert_eq!(format_bt_address(0x0000_A1B2_C3D4_E5F6), "A1:B2:C3:D4:E5:F6");
}

#[test]
fn cod_preset_parsing_and_mapping() {
    assert_eq!(CodProfilePreset::from_str_opt("default"), Some(CodProfilePreset::Default));
    assert_eq!(
        CodProfilePreset::from_str_opt("LOUDSPEAKER"),
        Some(CodProfilePreset::Loudspeaker)
    );
    assert_eq!(
        CodProfilePreset::from_str_opt("headphones"),
        Some(CodProfilePreset::Headphones)
    );
    assert_eq!(
        CodProfilePreset::from_str_opt("headset"),
        Some(CodProfilePreset::WearableHeadset)
    );
    assert_eq!(
        CodProfilePreset::from_str_opt("wearable_headset"),
        Some(CodProfilePreset::WearableHeadset)
    );
    assert_eq!(CodProfilePreset::from_str_opt("invalid"), None);

    assert_eq!(CodProfilePreset::Default.target_major_minor(), None);
    assert_eq!(CodProfilePreset::Loudspeaker.target_major_minor(), Some((4, 5)));
    assert_eq!(CodProfilePreset::Headphones.target_major_minor(), Some((4, 6)));
    assert_eq!(
        CodProfilePreset::WearableHeadset.target_major_minor(),
        Some((4, 1))
    );
}

#[test]
fn pending_reload_matrix_matches_live_hardware() {
    let raw_pc = (1u32 << 8) | (1u32 << 2);
    let raw_speaker = (4u32 << 8) | (5u32 << 2);
    let raw_headphones = (4u32 << 8) | (6u32 << 2);

    assert!(!compute_pending_reload(CodProfilePreset::Default, None));
    assert!(!compute_pending_reload(CodProfilePreset::Default, Some(raw_pc)));
    assert!(compute_pending_reload(CodProfilePreset::Default, Some(raw_speaker)));

    assert!(compute_pending_reload(CodProfilePreset::Loudspeaker, Some(raw_pc)));
    assert!(!compute_pending_reload(CodProfilePreset::Loudspeaker, Some(raw_speaker)));
    assert!(compute_pending_reload(CodProfilePreset::Loudspeaker, Some(raw_headphones)));
}

#[test]
fn backup_written_once_preserving_original_state() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("submixr-bt-test-{stamp}"));
    let path = dir.join("bt_cod_backup.json");

    ensure_backup_written_at(&path, None, None).expect("首次写入空备份应成功");
    ensure_backup_written_at(&path, Some(4), Some(5)).expect("二次写入应跳过以保留初始状态");

    let rec = read_json_opt::<CodBackupRecord>(&path).expect("应能读回备份文件");
    assert!(!rec.had_major);
    assert_eq!(rec.major, None);
    assert!(!rec.had_type);
    assert_eq!(rec.minor_type, None);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_apply_cod_parses_valid_and_rejects_invalid() {
    let args = vec![
        "submixr.exe".to_string(),
        "--apply-bt-cod".to_string(),
        "--preset".to_string(),
        "loudspeaker".to_string(),
        "--reload-adapter".to_string(),
        "--backup".to_string(),
        r"C:\Temp\bt_cod_backup.json".to_string(),
        "--error-file".to_string(),
        r"C:\Temp\bt_cod_err.txt".to_string(),
    ];
    let parsed = parse_apply_cod_cli(&args).expect("合法参数应解析成功");
    assert_eq!(parsed.preset, CodProfilePreset::Loudspeaker);
    assert!(parsed.reload_adapter);
    assert!(!parsed.recover_adapter);
    assert_eq!(
        parsed.backup_path.as_deref(),
        Some(std::path::Path::new(r"C:\Temp\bt_cod_backup.json"))
    );
    assert_eq!(
        parsed.error_file.as_deref(),
        Some(std::path::Path::new(r"C:\Temp\bt_cod_err.txt"))
    );

    let recover_args = vec![
        "submixr.exe".to_string(),
        "--apply-bt-cod".to_string(),
        "--preset".to_string(),
        "default".to_string(),
        "--reload-adapter".to_string(),
        "--recover-adapter".to_string(),
    ];
    let parsed_recover = parse_apply_cod_cli(&recover_args).expect("恢复命令应解析成功");
    assert!(parsed_recover.recover_adapter);
    assert!(parsed_recover.reload_adapter);

    let bad = vec![
        "submixr.exe".to_string(),
        "--apply-bt-cod".to_string(),
        "--preset".to_string(),
        "unknown_kind".to_string(),
    ];
    assert!(parse_apply_cod_cli(&bad).is_none());
}

#[test]
fn adapter_ps_scripts_recover_non_ok_and_guard_enable() {
    let reload = build_reload_adapter_ps_script();
    assert!(!reload.contains("Where-Object { $_.InstanceId -match '^(USB|PCI|ACPI)\\\\' -and $_.Status -eq 'OK' }"));
    assert!(reload.contains("UTF8Encoding"));
    assert!(reload.contains("/restart-device"));
    assert!(reload.contains("try {"));
    assert!(reload.contains("finally {"));
    assert!(reload.contains("/enable-device"));
    assert!(reload.contains("Enable-PnpDevice"));
    assert!(reload.contains("Start-Service -Name 'bthserv'"));
    assert!(reload.contains("SUBMIXR_REBOOT_REQUIRED"));

    let recover = build_recover_adapter_ps_script();
    assert!(recover.contains("UTF8Encoding"));
    assert!(recover.contains("/enable-device"));
    assert!(recover.contains("/restart-device"));
    assert!(recover.contains("Enable-PnpDevice"));
    assert!(recover.contains("bthserv"));

    let summarized = summarize_ps_error("常规失败\r\n所在位置 行:1 字符: 1166\r\n+ throw $failedMsg");
    assert_eq!(summarized, "常规失败");
}
