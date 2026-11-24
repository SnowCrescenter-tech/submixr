//! 内置的 4 个预设场景配方构造。

use std::collections::BTreeMap;

use super::types::{
    default_allocation, default_trigger, AutomationRule, DeviceEq, EqFilter, MicNoiseSuppression,
    MultiOutBranch, MultiOutConfig, Profile,
};

/// 内置预设配方。
///
/// 这些是 `Profile` 的静态构造，不依赖任何设备 ——
/// 用户首次启动时看到的是「对着已装设备解析过的」实例。
pub fn builtin_presets() -> Vec<Profile> {
    vec![
        game_preset(),
        stream_preset(),
        music_preset(),
        night_preset(),
    ]
}

fn eq_filter(kind: &str, freq: f32, gain_db: f32, q: f32) -> EqFilter {
    EqFilter {
        kind: kind.into(),
        freq,
        gain_db,
        q,
        extra: BTreeMap::new(),
    }
}

/// 游戏开黑：头戴耳机优先，语音压低背景音乐。
pub(super) fn game_preset() -> Profile {
    let mut p = Profile::new("游戏开黑");
    p.device_priority = vec!["头戴式游戏耳机".into(), "桌面有源音箱".into()];
    p.pinned_apps = vec!["discord.exe".into()];
    p.ignored_apps = vec!["obs64.exe".into()];

    p.multi_out = MultiOutConfig {
        enabled: false,
        allocation_model: default_allocation(),
        branches: vec![
            MultiOutBranch {
                device_alias: "头戴式游戏耳机".into(),
                gain: 1.0,
                delay_ms: 0,
                extra: BTreeMap::new(),
            },
            MultiOutBranch {
                device_alias: "桌面有源音箱".into(),
                gain: 0.65,
                delay_ms: 14,
                extra: BTreeMap::new(),
            },
        ],
    };

    p.dsp.mic_noise_suppression = MicNoiseSuppression {
        enabled: true,
        mix_percent: 85,
    };

    p.automation_rules = vec![AutomationRule {
        id: "rule_gaming".into(),
        trigger_on: default_trigger(),
        process_name: Some("cs2.exe".into()),
        switch_playback_to: Some("头戴式游戏耳机".into()),
        duck_other_apps_percent: Some(50),
        restore_on_exit: true,
        extra: BTreeMap::new(),
    }];

    p
}

/// 直播分轨：游戏声和麦克风分开送。
pub(super) fn stream_preset() -> Profile {
    let mut p = Profile::new("直播分轨");
    p.device_priority = vec![
        "头戴式游戏耳机".into(),
        submixr_virt::branding::product_name(1).into(),
        submixr_virt::branding::product_name(2).into(),
    ];
    p.pinned_apps = vec!["obs64.exe".into()];
    p.ignored_apps = Vec::new();

    p.multi_out = MultiOutConfig {
        enabled: true,
        allocation_model: default_allocation(),
        branches: vec![
            MultiOutBranch {
                device_alias: "头戴式游戏耳机".into(),
                gain: 1.0,
                delay_ms: 0,
                extra: BTreeMap::new(),
            },
            MultiOutBranch {
                device_alias: submixr_virt::branding::product_name(1).into(),
                gain: 1.0,
                delay_ms: 0,
                extra: BTreeMap::new(),
            },
        ],
    };

    // 直播对麦克风质量要求最高
    p.dsp.mic_noise_suppression = MicNoiseSuppression {
        enabled: true,
        mix_percent: 100,
    };
    p.dsp.device_eq.insert(
        "头戴式游戏耳机".into(),
        DeviceEq {
            enabled: true,
            preamp_db: -2.0,
            filters: vec![
                eq_filter("PK", 62.0, 2.0, 1.41),
                eq_filter("HS", 8000.0, 1.5, 0.71),
            ],
            extra: BTreeMap::new(),
        },
    );

    p
}

/// 纯音乐：接近平直，只做轻微高低频修饰。
fn music_preset() -> Profile {
    let mut p = Profile::new("纯音乐");
    p.device_priority = vec!["桌面有源音箱".into(), "头戴式游戏耳机".into()];
    p.multi_out = MultiOutConfig {
        enabled: false,
        allocation_model: default_allocation(),
        branches: Vec::new(),
    };
    // 纯音乐不降噪（会损伤音乐细节）
    p.dsp.mic_noise_suppression = MicNoiseSuppression {
        enabled: false,
        mix_percent: 0,
    };
    p
}

/// 深夜不扰民：压低低频（穿透力最强），多设备只留耳机。
fn night_preset() -> Profile {
    let mut p = Profile::new("深夜不扰民");
    p.device_priority = vec!["头戴式游戏耳机".into()];
    p.multi_out = MultiOutConfig {
        enabled: false,
        allocation_model: default_allocation(),
        branches: Vec::new(),
    };
    // 削掉 80Hz 以下：低频最容易穿墙
    p.dsp.device_eq.insert(
        "头戴式游戏耳机".into(),
        DeviceEq {
            enabled: true,
            preamp_db: 0.0,
            filters: vec![
                eq_filter("HP", 80.0, 0.0, 0.71),
                eq_filter("PK", 200.0, -3.0, 1.0),
            ],
            extra: BTreeMap::new(),
        },
    );
    p
}
