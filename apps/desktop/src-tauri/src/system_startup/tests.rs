use std::path::PathBuf;

use super::*;

#[test]
fn task_xml_generation_and_roundtrip_parse() {
    let exe = PathBuf::from(r"C:\Program Files\Submixr\submixr-desktop.exe");
    let xml_admin = build_task_xml(&exe, "S-1-5-21-1000-2000-3000-1001", true, 15);
    assert!(xml_admin.contains("<RunLevel>HighestAvailable</RunLevel>"));
    assert!(xml_admin.contains("<Delay>PT15S</Delay>"));
    assert!(xml_admin.contains("<UserId>S-1-5-21-1000-2000-3000-1001</UserId>"));
    assert!(xml_admin.contains("<Arguments>--autostart</Arguments>"));

    let parsed = parse_task_xml(&xml_admin);
    assert_eq!(
        parsed,
        TaskXmlInfo {
            run_as_admin: true,
            delay_secs: 15,
        }
    );

    let xml_user_instant = build_task_xml(&exe, "S-1-5-21-1-2-3-4", false, 0);
    assert!(xml_user_instant.contains("<RunLevel>LeastPrivilege</RunLevel>"));
    assert!(!xml_user_instant.contains("<Delay>"));
    let parsed2 = parse_task_xml(&xml_user_instant);
    assert_eq!(
        parsed2,
        TaskXmlInfo {
            run_as_admin: false,
            delay_secs: 0,
        }
    );
}

#[test]
fn xml_escapes_special_chars_and_decodes_utf16le_bom() {
    let exe = PathBuf::from(r"C:\A&B\Sub<mixr>\app.exe");
    let xml = build_task_xml(&exe, r"DOMAIN\User&1", true, 30);
    assert!(xml.contains("A&amp;B"));
    assert!(xml.contains("&lt;mixr&gt;"));
    assert!(xml.contains("DOMAIN\\User&amp;1"));

    let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
    for unit in xml.encode_utf16() {
        utf16_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let decoded = decode_schtasks_output(&utf16_bytes);
    let parsed = parse_task_xml(&decoded);
    assert!(parsed.run_as_admin);
    assert_eq!(parsed.delay_secs, 30);
}

#[test]
fn parse_apply_startup_cli_extracts_all_flags() {
    let args = vec![
        "submixr-desktop.exe".into(),
        "--apply-startup".into(),
        "--enable".into(),
        "1".into(),
        "--admin".into(),
        "1".into(),
        "--delay".into(),
        "28".into(),
        "--user-sid".into(),
        "S-1-5-21-99".into(),
        "--exe".into(),
        r"C:\Submixr\submixr-desktop.exe".into(),
    ];
    let parsed = parse_apply_startup_cli(&args).expect("应解析成功");
    assert!(parsed.enable);
    assert!(parsed.run_as_admin);
    assert_eq!(parsed.delay_secs, 30);
    assert_eq!(parsed.user_sid.as_deref(), Some("S-1-5-21-99"));
    assert_eq!(
        parsed.exe_path,
        PathBuf::from(r"C:\Submixr\submixr-desktop.exe")
    );
}
