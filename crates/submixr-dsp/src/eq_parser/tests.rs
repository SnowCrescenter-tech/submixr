use std::path::Path;

use crate::eq::{DynamicEq, FilterKind};

use super::lexer::{parse_commands, Command};
use super::*;

#[test]
fn parses_preamp() {
    let (cmds, warns) = parse_commands("Preamp: -6 dB");
    assert!(warns.is_empty(), "不应有警告：{warns:?}");
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].1, Command::Preamp(-6.0));
}

#[test]
fn parses_peaking_filter() {
    let (cmds, warns) = parse_commands("Filter: ON PK Fc 62 Hz Gain 2 dB Q 1.41");
    assert!(warns.is_empty(), "不应有警告：{warns:?}");
    assert_eq!(cmds.len(), 1);
    match &cmds[0].1 {
        Command::Filter {
            enabled,
            kind,
            freq,
            gain_db,
            q,
        } => {
            assert!(*enabled);
            assert_eq!(*kind, FilterKind::Peaking);
            assert_eq!(*freq, 62.0);
            assert_eq!(*gain_db, 2.0);
            assert!((*q - 1.41).abs() < 1e-4);
        }
        other => panic!("期望 Filter，实际 {other:?}"),
    }
}

#[test]
fn parses_all_supported_filter_kinds() {
    for (text, expect) in [
        ("Filter: ON PK Fc 100 Hz Gain 0 dB Q 1", FilterKind::Peaking),
        ("Filter: ON LS Fc 105 Hz Gain 4.5 dB Q 0.71", FilterKind::LowShelf),
        ("Filter: ON HS Fc 8000 Hz Gain 1.5 dB Q 0.71", FilterKind::HighShelf),
        ("Filter: ON LP Fc 20000 Hz Q 0.71", FilterKind::LowPass),
        ("Filter: ON HP Fc 20 Hz Q 0.71", FilterKind::HighPass),
        ("Filter: ON BP Fc 1000 Hz Q 2", FilterKind::BandPass),
    ] {
        let (cmds, warns) = parse_commands(text);
        assert!(warns.is_empty(), "{text} 不应有警告：{warns:?}");
        match &cmds[0].1 {
            Command::Filter { kind, .. } => assert_eq!(*kind, expect, "{text}"),
            other => panic!("{text} 解析成 {other:?}"),
        }
    }
}

#[test]
fn parses_off_filter() {
    let (cmds, _) = parse_commands("Filter: OFF PK Fc 100 Hz Gain 3 dB Q 1");
    match &cmds[0].1 {
        Command::Filter { enabled, .. } => assert!(!enabled),
        other => panic!("期望 Filter，实际 {other:?}"),
    }
}

#[test]
fn filter_without_on_off_is_accepted() {
    // 有些配置直接以类型开头
    let (cmds, warns) = parse_commands("Filter: PK Fc 100 Hz Gain 3 dB Q 1");
    assert!(warns.is_empty(), "应宽容接受：{warns:?}");
    assert_eq!(cmds.len(), 1);
}

#[test]
fn missing_q_defaults_to_butterworth() {
    let (cmds, _) = parse_commands("Filter: ON PK Fc 500 Hz Gain 3 dB");
    match &cmds[0].1 {
        Command::Filter { q, .. } => {
            assert!((*q - 0.71).abs() < 1e-6, "Q 应默认 0.71，实际 {q}");
        }
        other => panic!("期望 Filter，实际 {other:?}"),
    }
}

#[test]
fn case_insensitive_parsing() {
    let (cmds, warns) = parse_commands("PREAMPS_UNUSED\npreamp: -3 dB");
    assert!(warns.iter().all(|w| w.line != 2), "第 2 行应成功解析");
    let _ = cmds;

    let (cmds, warns) = parse_commands("filter: on pk fc 200 hz gain 5 db q 1.2");
    assert!(warns.is_empty(), "小写也应能解析：{warns:?}");
    match &cmds[0].1 {
        Command::Filter {
            kind,
            freq,
            gain_db,
            ..
        } => {
            assert_eq!(*kind, FilterKind::Peaking);
            assert_eq!(*freq, 200.0);
            assert_eq!(*gain_db, 5.0);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn khz_unit_is_supported() {
    let (cmds, warns) = parse_commands("Filter: ON LP Fc 8 kHz Q 0.71");
    assert!(warns.is_empty(), "{warns:?}");
    match &cmds[0].1 {
        Command::Filter { freq, .. } => assert_eq!(*freq, 8000.0, "8kHz 应解析成 8000Hz"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn comments_and_blank_lines_are_skipped() {
    let text = "\n# 这是注释\n\nPreamp: -2 dB\n   # 缩进注释\n";
    let (cmds, warns) = parse_commands(text);
    assert!(warns.is_empty(), "{warns:?}");
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, 4, "行号应为 4");
}

#[test]
fn unsupported_command_produces_warning_not_error() {
    let text = "Preamp: -3 dB\nGraphicEQ: 20 -3; 100 -2; 1000 0\nFilter: ON PK Fc 1000 Hz Gain 2 dB Q 1";
    let (cmds, warns) = parse_commands(text);

    assert_eq!(warns.len(), 1, "应有一条警告");
    assert!(matches!(
        warns[0].kind,
        WarningKind::UnsupportedCommand(_)
    ));
    assert!(warns[0].source.contains("GraphicEQ"));
    assert_eq!(warns[0].line, 2);

    // 关键在于：其余两条指令仍然被解析
    assert_eq!(cmds.len(), 2, "不支持的指令不应中断其余解析");
}

#[test]
fn malformed_line_produces_warning() {
    let (_, warns) = parse_commands("Filter: ON PK Gain 3 dB Q 1"); // 缺 Fc
    assert_eq!(warns.len(), 1);
    assert!(matches!(warns[0].kind, WarningKind::Malformed(_)));
}

#[test]
fn known_but_ignored_commands_are_silent() {
    // Channel/Delay/Copy 在真实配置里很常见，报警告会淹没真正问题
    let text = "Channel: L\nDelay: 5 ms\nCopy: L=R\nFilter: ON PK Fc 100 Hz Gain 1 dB Q 1";
    let (cmds, warns) = parse_commands(text);
    assert!(warns.is_empty(), "已知指令应静默跳过：{warns:?}");
    assert_eq!(cmds.len(), 1);
}

// ------------------------------------------------------------------
// Include 路径安全（防止任意文件读取）
// ------------------------------------------------------------------

#[test]
fn include_relative_path_is_accepted() {
    assert!(sanitize_include_path("subfolder/config.txt").is_ok());
    assert!(sanitize_include_path("./a.txt").is_ok());
    assert!(sanitize_include_path("a.txt").is_ok());
}

#[test]
fn include_rejects_absolute_paths() {
    assert!(
        sanitize_include_path("C:\\Windows\\System32\\drivers\\etc\\hosts").is_err(),
        "Windows 绝对路径必须拒绝"
    );
    assert!(
        sanitize_include_path("/etc/passwd").is_err(),
        "Unix 绝对路径必须拒绝"
    );
    assert!(
        sanitize_include_path("\\\\server\\share\\file.txt").is_err(),
        "UNC 路径必须拒绝"
    );
}

#[test]
fn include_rejects_parent_dir_traversal() {
    assert!(
        sanitize_include_path("../../../etc/passwd").is_err(),
        "上跳路径必须拒绝"
    );
    assert!(
        sanitize_include_path("sub/../../secret.txt").is_err(),
        "中途上跳也必须拒绝"
    );
    assert!(sanitize_include_path("..").is_err());
}

#[test]
fn include_rejects_ntfs_stream_syntax() {
    // Windows 备用数据流：file.txt:stream
    assert!(
        sanitize_include_path("config.txt:hidden").is_err(),
        "NTFS ADS 语法必须拒绝"
    );
}

#[test]
fn include_rejects_empty() {
    assert!(sanitize_include_path("").is_err());
    assert!(sanitize_include_path("   ").is_err());
}

// ------------------------------------------------------------------
// 端到端：加载进 DynamicEq
// ------------------------------------------------------------------

#[test]
fn load_applies_preamp_and_filters() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);

    let config = "\
Preamp: -6 dB
Filter: ON PK Fc 1000 Hz Gain 12 dB Q 1.41
";
    let warns = load_from_config(&mut eq, config).unwrap();
    assert!(warns.is_empty(), "{warns:?}");

    assert_eq!(eq.preamp_db(), -6.0);
    // 第 0 段应是 1kHz +12dB
    let (kind, freq, gain, _, enabled) = eq.band_params(0).unwrap();
    assert_eq!(kind, FilterKind::Peaking);
    assert_eq!(freq, 1000.0);
    assert_eq!(gain, 12.0);
    assert!(enabled);
}

#[test]
fn non_finite_parameters_produce_warnings() {
    let (commands, warnings) = parse_commands(
        "Preamp: NaN dB\nFilter: ON PK Fc 100 Hz Gain inf dB\nFilter: ON HP Fc 300 Hz Q NaN",
    );
    assert!(commands.is_empty());
    assert_eq!(warnings.len(), 3);
}

#[test]
fn loading_off_then_on_applies_each_state_once() {
    let mut eq = DynamicEq::default();
    load_from_config(&mut eq, "Filter: OFF PK Fc 500 Hz Gain 6 dB Q 1").unwrap();
    assert!(eq.is_flat(), "关闭的段不应先响起再淡出");
    load_from_config(&mut eq, "Filter: ON PK Fc 500 Hz Gain 6 dB Q 1").unwrap();
    assert!(eq.is_band_enabled(0));
    assert!((eq.magnitude_db(500.0) - 6.0).abs() < 0.01);
}

#[test]
fn load_marks_off_filters_disabled() {
    let mut eq = DynamicEq::new(10);
    let config = "Filter: OFF PK Fc 500 Hz Gain 6 dB Q 1";
    load_from_config(&mut eq, config).unwrap();
    assert!(!eq.is_band_enabled(0), "OFF 的段应被禁用");
}

#[test]
fn load_multiple_bands_in_order() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);

    let config = "\
Preamp: 0 dB
Filter: ON PK Fc 62 Hz Gain 3 dB Q 1.41
Filter: ON PK Fc 125 Hz Gain -2 dB Q 1.41
Filter: ON PK Fc 250 Hz Gain 1 dB Q 1.41
";
    load_from_config(&mut eq, config).unwrap();

    assert_eq!(eq.band_params(0).unwrap().1, 62.0);
    assert_eq!(eq.band_params(1).unwrap().1, 125.0);
    assert_eq!(eq.band_params(2).unwrap().1, 250.0);
    assert_eq!(eq.band_params(1).unwrap().2, -2.0);
}

#[test]
fn load_warns_when_bands_exceeded() {
    let mut eq = DynamicEq::new(2); // 只有 2 段
    let config = "\
Filter: ON PK Fc 100 Hz Gain 1 dB Q 1
Filter: ON PK Fc 200 Hz Gain 1 dB Q 1
Filter: ON PK Fc 300 Hz Gain 1 dB Q 1
";
    let warns = load_from_config(&mut eq, config).unwrap();
    assert_eq!(warns.len(), 1, "第 3 段应产生警告：{warns:?}");
    assert!(matches!(warns[0].kind, WarningKind::TooManyBands));
    assert_eq!(warns[0].line, 3);
}

#[test]
fn load_does_not_fail_on_unsupported() {
    let mut eq = DynamicEq::new(10);
    let config = "\
GraphicEQ: 20 -3; 100 -2
Convolution: IR.wav
Preamp: -3 dB
";
    let warns = load_from_config(&mut eq, config).unwrap();
    assert_eq!(warns.len(), 2, "两条不支持指令应各产生一条警告");
    assert_eq!(eq.preamp_db(), -3.0, "Preamp 仍应生效");
}

#[test]
fn realistic_eqapo_config_parses() {
    // 仿真一个真实的耳机校正配置
    let config = "\
# 我的耳机校正曲线
Preamp: -7.2 dB
Filter: ON LS Fc 105 Hz Gain 5.5 dB Q 0.70
Filter: ON PK Fc 1900 Hz Gain -3.2 dB Q 1.41
Filter: ON PK Fc 3200 Hz Gain 2.8 dB Q 2.0
Filter: ON PK Fc 6000 Hz Gain -1.5 dB Q 1.5
Filter: ON HS Fc 10000 Hz Gain 3.0 dB Q 0.71
Filter: ON HP Fc 20 Hz Q 0.71
";
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    let warns = load_from_config(&mut eq, config).unwrap();

    assert!(warns.is_empty(), "真实配置不应有警告：{warns:?}");
    assert_eq!(eq.preamp_db(), -7.2);
    assert_eq!(eq.band_params(0).unwrap().0, FilterKind::LowShelf);
    assert_eq!(eq.band_params(5).unwrap().0, FilterKind::HighPass);

    let at_20 = eq.magnitude_db(20.0);
    let at_10k = eq.magnitude_db(10_000.0);
    assert!(
        at_20 > at_10k,
        "低架应让 20Hz 相对 10kHz 更高（实际 20Hz={at_20:.2}dB, 10k={at_10k:.2}dB）"
    );
    assert!(
        (-6.0..=-3.0).contains(&at_20),
        "20Hz 净响应应约 -4.7dB（预放大+低架+高通叠加），实际 {at_20:.2}dB"
    );
}

// ------------------------------------------------------------------
// 递归 Include（注入 read_file 便于测试）
// ------------------------------------------------------------------

#[test]
fn include_loads_referenced_file() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);

    let root = Path::new("/managed");
    let main = "Preamp: -3 dB\nInclude: sub.txt\nFilter: ON PK Fc 2000 Hz Gain 3 dB Q 1.41\n";

    let warns = load_with_includes(&mut eq, main, root, |path| {
        if path.ends_with("sub.txt") {
            // 故意含一段 0dB 滤波器以验证段索引贯穿递归（不会与外层段号冲突）
            Ok("Filter: ON PK Fc 1000 Hz Gain 0 dB Q 1.41\n".to_string())
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "nope"))
        }
    })
    .unwrap();

    assert!(warns.is_empty(), "{warns:?}");
    assert_eq!(eq.preamp_db(), -3.0);
    // 第 0 段是 sub.txt 的 1000Hz（即使 gain=0），第 1 段是主文件的 2000Hz
    assert_eq!(eq.band_params(0).unwrap().1, 1000.0);
    assert_eq!(eq.band_params(1).unwrap().1, 2000.0);
}

#[test]
fn include_rejects_traversal_at_load_time() {
    let mut eq = DynamicEq::new(10);
    let root = Path::new("/managed");

    let warns = load_with_includes(
        &mut eq,
        "Include: ../../etc/passwd\n",
        root,
        |_| Ok("Preamp: 99 dB".to_string()),
    )
    .unwrap();

    assert_eq!(warns.len(), 1);
    assert!(
        matches!(warns[0].kind, WarningKind::IncludeRejected(_)),
        "上跳路径应在加载阶段被拒绝：{warns:?}"
    );
    // 关键：恶意文件的内容没有被应用
    assert_eq!(eq.preamp_db(), 0.0, "被拒绝的 include 不应生效");
}

#[test]
fn include_handles_read_failure_gracefully() {
    let mut eq = DynamicEq::new(10);
    let warns = load_with_includes(
        &mut eq,
        "Include: missing.txt\n",
        Path::new("/managed"),
        |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "file not found",
            ))
        },
    )
    .unwrap();

    assert_eq!(warns.len(), 1);
    assert!(matches!(warns[0].kind, WarningKind::IncludeRejected(_)));
}

#[test]
fn include_cycle_is_broken() {
    let mut eq = DynamicEq::new(10);
    let warns = load_with_includes(
        &mut eq,
        "Include: a.txt\n",
        Path::new("/managed"),
        |path| {
            if path.ends_with("a.txt") {
                Ok("Include: a.txt\n".to_string()) // 自我引用
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "nope"))
            }
        },
    )
    .unwrap();

    // 应检测到循环并警告，而不是无限递归
    assert!(
        warns
            .iter()
            .any(|w| matches!(&w.kind, WarningKind::IncludeRejected(r) if r.contains("循环"))),
        "应检测到循环引用：{warns:?}"
    );
}

#[test]
fn warning_display_is_readable() {
    let w = Warning {
        line: 3,
        source: "GraphicEQ: 20 -3".into(),
        kind: WarningKind::UnsupportedCommand("GraphicEQ".into()),
    };
    let s = w.to_string();
    assert!(s.contains('3'), "{s}");
    assert!(s.contains("GraphicEQ"), "{s}");
    assert!(s.contains("不支持"), "{s}");
}
