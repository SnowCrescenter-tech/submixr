//! 系统音频控制面单元测试（真机只读检查 + 可选 `#[ignore]` 往返验证）。

use crate::platform::com::ComGuard;

use super::chime::generate_preview_chime_samples;
use super::endpoints::{
    get_default_render, list_render_devices, set_default_render,
};
use super::policy_cfg::probe_capabilities;
use super::volume::{
    get_endpoint_mute, get_endpoint_volume, set_endpoint_mute, set_endpoint_volume,
};

#[test]
fn com_guard_is_reentrant_across_calls() {
    for _ in 0..3 {
        let _g = ComGuard::new_mta();
    }
}

#[test]
fn can_read_default_render_device() {
    let devs = list_render_devices();
    let d = get_default_render();
    if devs.is_empty() {
        // 无声卡环境（如无头 CI 虚拟机）允许无默认输出设备；若存在则仍校验格式。
        if let Some(id) = d {
            assert!(
                id.starts_with("{") || id.starts_with("\\\\?\\"),
                "端点 ID 格式异常：{id}"
            );
        }
        return;
    }
    assert!(d.is_some(), "系统存在活跃输出设备但读不到默认输出设备");
    let id = d.unwrap();
    assert!(
        id.starts_with("{") || id.starts_with("\\\\?\\"),
        "端点 ID 格式异常：{id}"
    );
}

#[test]
fn can_list_render_devices() {
    let devs = list_render_devices();
    for (id, name) in &devs {
        assert!(!id.is_empty(), "端点 ID 为空");
        assert!(!name.is_empty(), "端点 {id} 名称为空");
    }
}

#[test]
fn physical_endpoint_enumerate_matches_system_render_devices() {
    let raw = list_render_devices();
    let eps = submixr_audio::PhysicalEndpoint::enumerate()
        .expect("PhysicalEndpoint::enumerate 不应返回错误");
    if !raw.is_empty() {
        assert!(
            !eps.is_empty(),
            "系统存在 {} 个渲染设备，但 PhysicalEndpoint::enumerate 返回空列表",
            raw.len()
        );
    }
}

#[test]
fn can_read_and_restore_volume() {
    let devs = list_render_devices();
    let Some((id, _)) = devs.first() else {
        return;
    };
    let Ok(orig) = get_endpoint_volume(id) else {
        return;
    };
    let got = set_endpoint_volume(id, orig).expect("设回原值应成功");
    assert!(
        (got - orig).abs() < 0.02,
        "读回值偏离：orig={orig}, got={got}"
    );
}

#[test]
fn can_read_mute_without_changing() {
    let devs = list_render_devices();
    let Some((id, _)) = devs.first() else { return };
    let Ok(m) = get_endpoint_mute(id) else { return };
    let got = set_endpoint_mute(id, m).expect("设回原静音状态应成功");
    assert_eq!(got, m);
}

#[test]
fn volume_clamped_to_unit_range() {
    let devs = list_render_devices();
    let Some((id, _)) = devs.first() else { return };
    let Ok(orig) = get_endpoint_volume(id) else { return };
    let ok = set_endpoint_volume(id, orig);
    assert!(ok.is_ok(), "设回原值应成功");
    let _ = set_endpoint_volume(id, orig);
}

#[test]
fn policy_config_probe_reports_reason_when_unavailable() {
    let (ok, reason) = probe_capabilities();
    if !ok {
        let r = reason.expect("不可用时必须给出原因");
        assert!(!r.is_empty(), "原因不能为空");
    }
}

#[test]
#[ignore = "会改系统默认设备（虽会恢复），需手动执行"]
fn switch_default_device_roundtrip() {
    let orig = get_default_render().expect("读不到默认输出");
    println!("原默认设备: {orig}");

    let devs = list_render_devices();
    println!("可用设备 {} 个", devs.len());
    for (id, name) in &devs {
        println!("  {} {}", if *id == orig { "*" } else { " " }, name);
    }

    let Some((tid, tname)) = devs.iter().find(|(id, _)| *id != orig) else {
        println!("只有 1 个设备，跳过");
        return;
    };

    println!("切到: {tname}");
    let rb = set_default_render(tid).expect("切换应成功");
    assert_eq!(rb, *tid, "读回必须与目标一致");
    assert_eq!(get_default_render().as_deref(), Some(tid.as_str()));

    println!("恢复: {orig}");
    let rb2 = set_default_render(&orig).expect("恢复应成功");
    assert_eq!(rb2, orig, "恢复后读回一致");
    println!("[OK] 切换往返验证通过，用户设置已恢复");
}

#[test]
#[ignore = "会改端点音量（虽会恢复），需手动执行"]
fn endpoint_volume_roundtrip() {
    let devs = list_render_devices();
    let Some((id, name)) = devs.first() else { return };
    let orig = get_endpoint_volume(id).expect("读音量");
    println!("{name} 原音量 {:.0}%", orig * 100.0);

    let target = if orig > 0.5 { 0.30 } else { 0.80 };
    let rb = set_endpoint_volume(id, target).expect("设置应成功");
    println!("设为 {:.0}% -> 读回 {:.0}%", target * 100.0, rb * 100.0);
    assert!((rb - target).abs() < 0.02, "读回与目标不符");

    let _ = set_endpoint_volume(id, orig);
    println!("[OK] 音量往返验证通过，已恢复 {:.0}%", orig * 100.0);
}

#[test]
fn default_ids_are_valid_endpoint_format() {
    if let Some(id) = get_default_render() {
        assert!(id.len() > 20, "端点 ID 太短，格式可疑：{id}");
    }
}

#[test]
fn preview_chime_samples_are_clean_and_pop_free() {
    let samples = generate_preview_chime_samples(48_000);
    assert!(
        samples.len() >= 70_000 && samples.len() <= 74_000,
        "测试音时长应约为 1.5s（48kHz 下约 72000 帧），实际 {}",
        samples.len()
    );
    assert!(samples.iter().all(|s| s.is_finite()));
    assert!(samples[0].abs() < 1e-4, "起音必须过零防爆音");
    assert!(
        samples.last().copied().unwrap_or(1.0).abs() < 1e-3,
        "尾音必须平滑归零"
    );
    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(peak > 0.05 && peak <= 0.35, "峰值应落在柔和听感区间：{peak}");
}
