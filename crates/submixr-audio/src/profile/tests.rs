use std::collections::BTreeMap;

use crate::persist::parse_version;

use super::presets::{game_preset, stream_preset};
use super::types::default_trigger;
use super::*;

#[test]
fn new_profile_has_current_schema() {
    let p = Profile::new("测试");
    assert_eq!(p.schema_version, SCHEMA_VERSION);
    assert_eq!(p.profile_name, "测试");
}

#[test]
fn roundtrip_preserves_everything() {
    let p = game_preset();
    let json = p.to_json().unwrap();
    let (back, compat) = Profile::from_json(&json).unwrap();
    assert_eq!(compat, SchemaCompat::Exact);
    assert_eq!(back, p, "序列化往返必须完全一致");
}

#[test]
fn all_presets_roundtrip_and_validate() {
    for p in builtin_presets() {
        let json = p.to_json().unwrap();
        let (back, _) = Profile::from_json(&json).unwrap();
        assert_eq!(back, p, "预设「{}」往返失败", p.profile_name);

        let warnings = p.validate();
        assert!(
            warnings.is_empty(),
            "预设「{}」应无警告，实际：{warnings:?}",
            p.profile_name
        );
    }
}

#[test]
fn prd_example_parses() {
    let json = r#"{
      "schema_version": "1.0",
      "profile_name": "游戏开黑与双路同步",
      "device_priority": ["头戴式游戏耳机", "桌面有源音箱", "显示器内置扬声器"],
      "pinned_apps": ["Spotify.exe", "Discord.exe"],
      "ignored_apps": ["Cubase13.exe"],
      "app_routes": [
        {
          "process_name": "chrome.exe",
          "target_device_fingerprint": {
            "endpoint_id": "{0.0.0.00000000}.{abc}",
            "container_id": "{def}",
            "friendly_alias": "桌面有源音箱"
          },
          "volume_percent": 70,
          "muted": false
        }
      ],
      "multi_out": {
        "enabled": true,
        "allocation_model": "same_source_fanout",
        "branches": [
          { "device_alias": "头戴式游戏耳机", "gain": 1.0, "delay_ms": 0 },
          { "device_alias": "桌面有源音箱", "gain": 0.65, "delay_ms": 14 }
        ]
      },
      "dsp": {
        "mic_noise_suppression": { "enabled": true, "mix_percent": 85 },
        "device_eq": {
          "头戴式游戏耳机": {
            "enabled": true, "preamp_db": -2.0,
            "filters": [
              { "type": "PK", "freq": 62.0, "gain_db": 2.0, "q": 1.41 },
              { "type": "HS", "freq": 8000.0, "gain_db": 1.5, "q": 0.71 }
            ]
          }
        }
      },
      "automation_rules": [
        {
          "id": "rule_gaming",
          "trigger_on": "audio_session_created",
          "process_name": "cs2.exe",
          "switch_playback_to": "头戴式游戏耳机",
          "duck_other_apps_percent": 50,
          "restore_on_exit": true
        }
      ]
    }"#;

    let (p, compat) = Profile::from_json(json).unwrap();
    assert_eq!(compat, SchemaCompat::Exact);
    assert_eq!(p.profile_name, "游戏开黑与双路同步");
    assert_eq!(p.device_priority.len(), 3);
    assert_eq!(p.app_routes.len(), 1);
    assert_eq!(p.app_routes[0].volume_percent, 70);
    assert!(!p.app_routes[0].muted);
    assert_eq!(p.multi_out.branches.len(), 2);
    assert_eq!(p.multi_out.branches[1].delay_ms, 14);
    assert_eq!(p.dsp.mic_noise_suppression.mix_percent, 85);
    assert_eq!(p.automation_rules[0].duck_other_apps_percent, Some(50));
    assert!(p.validate().is_empty(), "PRD 示例应无警告");
}

#[test]
fn missing_schema_version_gives_friendly_error() {
    let json = r#"{"profile_name": "x"}"#;
    match Profile::from_json(json) {
        Err(ProfileError::SchemaMissing) => {}
        other => panic!("应报 SchemaMissing，实际 {other:?}"),
    }
}

#[test]
fn incompatible_major_version_rejected() {
    let json = r#"{"schema_version": "2.0", "profile_name": "未来配方"}"#;
    match Profile::from_json(json) {
        Err(ProfileError::SchemaIncompatible { found, supported }) => {
            assert_eq!(found, "2.0");
            assert_eq!(supported, SCHEMA_VERSION);
        }
        other => panic!("主版本不同应拒绝，实际 {other:?}"),
    }
}

#[test]
fn newer_minor_version_accepted_with_notice() {
    let json = r#"{"schema_version": "1.9", "profile_name": "较新"}"#;
    let (p, compat) = Profile::from_json(json).unwrap();
    assert_eq!(p.profile_name, "较新");
    match compat {
        SchemaCompat::OlderReader { file, ours } => {
            assert_eq!(file, "1.9");
            assert_eq!(ours, SCHEMA_VERSION);
        }
        other => panic!("次版本更高应给 OlderReader，实际 {other:?}"),
    }
}

#[test]
fn older_minor_version_is_exact() {
    let json = r#"{"schema_version": "1.0", "profile_name": "x"}"#;
    let (_, compat) = Profile::from_json(json).unwrap();
    assert_eq!(compat, SchemaCompat::Exact);
}

#[test]
fn unknown_fields_are_preserved() {
    let json = r#"{
        "schema_version": "1.0",
        "profile_name": "带新字段",
        "future_feature": { "nested": [1, 2, 3] },
        "app_routes": [{
            "process_name": "a.exe",
            "volume_percent": 50,
            "future_route_flag": true
        }]
    }"#;
    let (p, _) = Profile::from_json(json).unwrap();
    assert!(p.extra.contains_key("future_feature"), "顶层未知字段应保留");
    assert!(
        p.app_routes[0].extra.contains_key("future_route_flag"),
        "嵌套未知字段也应保留"
    );

    let out = p.to_json().unwrap();
    assert!(out.contains("future_feature"));
    assert!(out.contains("nested"));
    assert!(out.contains("future_route_flag"));
}

#[test]
fn minimal_json_uses_defaults() {
    let json = r#"{"schema_version": "1.0"}"#;
    let (p, _) = Profile::from_json(json).unwrap();
    assert_eq!(p.profile_name, "");
    assert!(p.device_priority.is_empty());
    assert!(!p.multi_out.enabled);
    assert_eq!(p.multi_out.allocation_model, "same_source_fanout");
    assert!(!p.dsp.mic_noise_suppression.enabled);
}

#[test]
fn validate_catches_duplicate_rule_ids() {
    let mut p = Profile::new("x");
    p.automation_rules = vec![
        AutomationRule {
            id: "same".into(),
            ..make_rule("same")
        },
        AutomationRule {
            id: "same".into(),
            ..make_rule("same")
        },
    ];
    let w = p.validate();
    assert!(w.iter().any(|s| s.contains("重复")), "应检出重复 ID：{w:?}");
}

fn make_rule(id: &str) -> AutomationRule {
    AutomationRule {
        id: id.into(),
        trigger_on: default_trigger(),
        process_name: None,
        switch_playback_to: None,
        duck_other_apps_percent: None,
        restore_on_exit: false,
        extra: BTreeMap::new(),
    }
}

#[test]
fn validate_catches_bad_gain_and_delay() {
    let mut p = Profile::new("x");
    p.multi_out.enabled = true;
    p.multi_out.branches = vec![MultiOutBranch {
        device_alias: "音箱".into(),
        gain: 5.0,
        delay_ms: 500,
        extra: BTreeMap::new(),
    }];
    let w = p.validate();
    assert!(w.iter().any(|s| s.contains("增益")), "{w:?}");
    assert!(w.iter().any(|s| s.contains("延迟")), "{w:?}");
}

#[test]
fn validate_catches_unknown_filter_type() {
    let mut p = Profile::new("x");
    p.dsp.device_eq.insert(
        "x".into(),
        DeviceEq {
            enabled: true,
            preamp_db: 0.0,
            filters: vec![EqFilter {
                kind: "NOT_A_TYPE".into(),
                freq: 100.0,
                gain_db: 0.0,
                q: 1.0,
                extra: BTreeMap::new(),
            }],
            extra: BTreeMap::new(),
        },
    );
    let w = p.validate();
    assert!(w.iter().any(|s| s.contains("不支持")), "{w:?}");
}

#[test]
fn save_and_load_file_roundtrip() {
    let dir = std::env::temp_dir().join(format!("submixr-profile-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let p = stream_preset();
    let path = p.save_to(dir.join("mystream")).unwrap();
    assert!(path.exists(), "文件应已创建");
    assert!(
        path.to_string_lossy().ends_with(".submixr.json"),
        "应自动补后缀，实际 {path:?}"
    );
    assert!(
        !path.with_extension("json.tmp").exists(),
        "原子写不应残留 .tmp 文件"
    );

    let (back, compat) = Profile::load_from(&path).unwrap();
    assert_eq!(compat, SchemaCompat::Exact);
    assert_eq!(back, p);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_keeps_existing_json_extension() {
    let dir = std::env::temp_dir().join(format!("submixr-profile-test2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let p = Profile::new("x");
    let path = p.save_to(dir.join("explicit.json")).unwrap();
    assert!(path.to_string_lossy().ends_with("explicit.json"));
    assert!(!path.to_string_lossy().ends_with(".submixr.json"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preset_names_are_distinct_and_nonempty() {
    let presets = builtin_presets();
    assert_eq!(presets.len(), 4, "PRD 要求 3-5 个预设");
    let mut seen = std::collections::HashSet::new();
    for p in &presets {
        assert!(!p.profile_name.is_empty());
        assert!(seen.insert(p.profile_name.clone()), "预设名重复");
    }
}

#[test]
fn parse_version_handles_variants() {
    assert_eq!(parse_version("1.0"), Some((1, 0)));
    assert_eq!(parse_version("2.15"), Some((2, 15)));
    assert_eq!(parse_version("3"), Some((3, 0)));
    assert_eq!(parse_version("abc"), None);
}

#[test]
fn check_schema_rejects_garbage_version() {
    assert!(check_schema("not-a-version").is_err());
    assert!(check_schema("").is_err());
}

#[test]
fn json_is_human_readable() {
    let json = game_preset().to_json().unwrap();
    assert!(json.contains('\n'), "应带缩进（便于分享和 diff）");
    assert!(json.contains("\"schema_version\""));
    assert!(json.contains("游戏开黑"));
}
