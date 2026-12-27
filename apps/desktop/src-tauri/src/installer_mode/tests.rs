use std::path::PathBuf;

use crate::platform::win_str::{decode_console_bytes, read_console_lines};

#[cfg(windows)]
use crate::platform::win_str::decode_with_codepage;

use super::dto::MAX_PROGRESS_LOG_LINES;
use super::*;

#[test]
fn parses_install_and_uninstall_cli_flags() {
    let install_args = vec![
        "submixr-desktop.exe".into(),
        "--setup-stage".into(),
        r"C:\Temp\stage".into(),
        "--version".into(),
        "0.2.0".into(),
    ];
    assert_eq!(
        parse_installer_cli(&install_args),
        Some(InstallerCli::Install {
            stage_dir: PathBuf::from(r"C:\Temp\stage"),
            version: "0.2.0".into(),
        })
    );

    let boot_args = vec!["submixr-desktop.exe".into(), "--uninstall-mode".into()];
    assert_eq!(
        parse_installer_cli(&boot_args),
        Some(InstallerCli::UninstallBootstrap)
    );

    let run_args = vec![
        "Submixr-Uninstall-123.exe".into(),
        "--uninstall-runner".into(),
        r"C:\Program Files\Submixr".into(),
    ];
    assert_eq!(
        parse_installer_cli(&run_args),
        Some(InstallerCli::UninstallRun {
            install_dir: PathBuf::from(r"C:\Program Files\Submixr"),
        })
    );

    let normal_args = vec!["submixr-desktop.exe".into()];
    assert_eq!(parse_installer_cli(&normal_args), None);
}

#[test]
fn install_request_requires_risk_ack_only_when_driver_selected() {
    let without_ack_with_driver = InstallRequestDto {
        install_dir: r"C:\Program Files\Submixr".into(),
        install_driver: true,
        risk_acknowledged: false,
        create_desktop_shortcut: true,
    };
    assert!(validate_install_request(&without_ack_with_driver).is_err());

    let without_ack_without_driver = InstallRequestDto {
        install_dir: r"C:\Program Files\Submixr".into(),
        install_driver: false,
        risk_acknowledged: false,
        create_desktop_shortcut: false,
    };
    assert!(validate_install_request(&without_ack_without_driver).is_ok());

    let relative_path = InstallRequestDto {
        install_dir: r"Submixr".into(),
        install_driver: false,
        risk_acknowledged: false,
        create_desktop_shortcut: false,
    };
    assert!(validate_install_request(&relative_path).is_err());
}

#[test]
fn uninstall_request_requires_risk_ack_when_driver_removal_selected() {
    let bad = UninstallRequestDto {
        uninstall_driver: true,
        risk_acknowledged: false,
        purge_config: false,
    };
    assert!(validate_uninstall_request(&bad).is_err());

    let keep_driver = UninstallRequestDto {
        uninstall_driver: false,
        risk_acknowledged: false,
        purge_config: true,
    };
    assert!(validate_uninstall_request(&keep_driver).is_ok());
}

#[test]
fn uninstall_registry_command_quotes_path() {
    let p = PathBuf::from(r"C:\Program Files\Submixr");
    assert_eq!(
        format_uninstall_string(&p),
        "\"C:\\Program Files\\Submixr\\submixr-desktop.exe\" --uninstall-mode"
    );
}

#[test]
fn progress_snapshot_records_logs_and_caps_history() {
    let mut snap = InstallerProgressSnapshot::idle();
    assert_eq!(snap.seq, 0);
    assert_eq!(snap.kind, "idle");

    snap.begin_task(5, "初始化", "校验路径");
    assert_eq!(snap.seq, 1);
    assert_eq!(snap.kind, "running");
    assert!(snap.logs.is_empty());

    for i in 0..210 {
        snap.record(
            "log",
            50,
            "执行中",
            &format!("步骤日志 #{i}"),
            None,
            None,
        );
    }
    assert_eq!(snap.seq, 211);
    assert_eq!(snap.logs.len(), MAX_PROGRESS_LOG_LINES);
    assert_eq!(snap.logs.first().unwrap(), "[50%] 步骤日志 #10");
    assert_eq!(snap.logs.last().unwrap(), "[50%] 步骤日志 #209");

    snap.record(
        "done",
        100,
        "安装已完成",
        "Submixr 已成功安装并就绪。",
        Some(true),
        Some("测试提示".into()),
    );
    assert_eq!(snap.seq, 212);
    assert_eq!(snap.kind, "done");
    assert_eq!(snap.driver_installed, Some(true));
    assert_eq!(snap.warning.as_deref(), Some("测试提示"));
    assert_eq!(snap.logs.len(), MAX_PROGRESS_LOG_LINES);
}

#[test]
fn decode_console_preserves_utf8_and_gbk_bytes_without_dropping() {
    let utf8 = "正常中文提示 line2".as_bytes();
    assert_eq!(decode_console_bytes(utf8), "正常中文提示 line2");

    let gbk = [0xD5u8, 0xD2, 0xB2, 0xBB, 0xB5, 0xBD, b':', b' ', b'I', b'D'];
    #[cfg(windows)]
    {
        assert_eq!(
            decode_with_codepage(&gbk, 936).as_deref(),
            Some("找不到: ID")
        );
        let decoded = decode_console_bytes(&gbk);
        assert!(decoded.ends_with(": ID"), "绝不能因前段非 UTF-8 字节丢失后续信息");
    }
    let cursor = std::io::Cursor::new(b"\xd5\xd2\nnext_line\n".to_vec());
    let mut lines = Vec::new();
    read_console_lines(cursor, |l| lines.push(l.to_string()));
    assert_eq!(lines.len(), 2, "遇到非 UTF-8 行后不得终止后续管道行读取");
    assert_eq!(lines[1], "next_line");
}

#[test]
fn usb_boot_details_formatter_extracts_clean_summary_without_ascii_dividers() {
    let raw_ok = "\
========================================
 Submixr 安装前置检查：USB 启动检测
========================================

诊断明细：
  PortableOperatingSystem = 1  [仅旁证，不参与判定]
  SystemDrive = C:
  Model         = WD_BLACK SN7100 1TB
  InterfaceType = SCSI
  BusType (Get-Disk) = NVMe

结论：非 USB 启动，可以安装
说明：系统盘 WD_BLACK SN7100 1TB（SCSI / Fixed hard disk media）不是 USB 设备";

    let details = super::ps_runner::format_usb_boot_details("ok", raw_ok);
    assert_eq!(details[0], "系统盘检测：NVMe 本地磁盘（校验通过）");
    assert!(details.iter().all(|l| !l.contains("====")));
    assert!(details.iter().any(|l| l.contains("WD_BLACK SN7100 1TB")));

    let raw_usb = "\
========================================
  BusType (Get-Disk) = USB
结论：检测到 USB 启动（拒绝安装）
原因：检测到系统运行在 USB 设备上：系统盘 BusType=USB";
    let usb_details = super::ps_runner::format_usb_boot_details("usb_boot", raw_usb);
    assert!(usb_details[0].contains("USB"));
    assert!(usb_details.iter().all(|l| !l.contains("====")));

    let raw_unknown = "原因：WMI 无法查询 C:，无法判断是否为 USB 启动";
    let unk_details = super::ps_runner::format_usb_boot_details("unknown", raw_unknown);
    assert!(unk_details[0].contains("无法确认系统盘总线类型"));
    assert!(unk_details.iter().any(|l| l.contains("WMI 无法查询")));
}
