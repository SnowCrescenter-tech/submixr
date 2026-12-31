//! `audio_engine` 单元测试与麦克风选择逻辑测试。

use std::sync::Arc;
use std::time::{Duration, Instant};

use submixr_audio::endpoint::EndpointInfo;
use submixr_audio::fingerprint::DeviceId;
use submixr_audio::format::{AudioFormat, SampleBits};
use submixr_virt::branding;

use crate::audio_common::{
    explain_audio_error, is_our_endpoint_name, is_target_endpoint, BranchState, DELAY_LIMIT_MS,
};

use super::dsp::{apply_gain, BranchControl, DelayLine, GAIN_UNITY_Q16};
use super::dto::AudioBranchStatusDto;
use super::engine::AudioEngine;
use super::mic::{pick_microphone, MicChainStatusDto, MicPreview};
use super::monitor::{BRANCH_RETRY_DELAYS_MS, FAILED_RETRY_INTERVAL};
use super::persistence::{
    load_targets, persist_path, resolve_saved_targets, save_targets, PersistedTarget,
};
use super::targets::{
    select_default_target, select_targets, BranchTarget, DefaultTargetSource, MAX_BRANCHES,
    SOURCE_CABLE_INDEX,
};

mod mic_tests {
    use super::*;

    #[test]
    fn bypass_does_not_require_a_microphone() {
        let mut params = super::super::mic::DspParams::default();
        assert!(!params.needs_microphone());
        params.eq_enabled = true;
        assert!(!params.needs_microphone());
        params.band_gains.push(1.0);
        assert!(params.needs_microphone());
        params.eq_enabled = false;
        assert!(!params.needs_microphone());
        params.denoise_mix = 50;
        assert!(params.needs_microphone());
    }

    fn cap(name: &str) -> EndpointInfo {
        EndpointInfo {
            device: DeviceId::new(format!("{{cap-{name}}}"), String::new(), name, true),
            mix_format: AudioFormat::cd_quality(),
            buffer_frames: 0,
        }
    }

    #[test]
    fn idle_preview_rechecks_default_without_polling_all_devices_every_tick() {
        use crate::device_events::DeviceEventSignal;

        let mut cache = None;
        let now = Instant::now();
        let listener = Arc::new(DeviceEventSignal::default());
        let mut calls = 0;
        for tick in 0..100 {
            let at = now + Duration::from_millis(600 * tick);
            let result = MicPreview::read(&mut cache, Some(listener.clone()), at, || {
                calls += 1;
                Some((vec![cap("主麦")], Some("{cap-主麦}".into())))
            });
            assert_eq!(result.1, "主麦");
        }
        assert_eq!(calls, 8);

        // 重启监听后即使事件序号碰巧相同，也必须丢弃旧端点。临时备用设备不能被缓存。
        let at = now + Duration::from_secs(60);
        let signal = Some(Arc::new(DeviceEventSignal::default()));
        let alt = MicPreview::read(&mut cache, signal.clone(), at, || {
            Some((vec![cap("备用")], Some("{cap-主麦}".into())))
        });
        assert_eq!(alt.1, "备用");
        assert!(cache.is_none());
        let failed = MicPreview::read(&mut cache, signal, at, || None);
        assert!(failed.0.is_empty());
        assert!(cache.is_none());
        MicPreview::read(&mut cache, None, at, || {
            Some((vec![cap("主麦")], Some("{cap-主麦}".into())))
        });
        assert!(cache.is_none());
    }

    #[test]
    fn prefers_system_default_microphone() {
        let eps = vec![cap("麦克风 (Realtek)"), cap("麦克风 (USB DAC)")];
        let default_id = eps[1].device.endpoint_id.clone();
        let picked = pick_microphone(&eps, Some(&default_id)).expect("应选中");
        assert_eq!(picked.name(), "麦克风 (USB DAC)");
    }

    #[test]
    fn rejects_own_virtual_microphone() {
        let eps = vec![
            cap("麦克风 (Submixr Virtual Audio 01)"),
            cap("麦克风 (Submixr Virtual Microphone)"),
            cap("麦克风 (Realtek)"),
        ];
        let own_id = eps[0].device.endpoint_id.clone();
        let picked = pick_microphone(&eps, Some(&own_id)).expect("应退化到真实麦");
        assert_eq!(
            picked.name(),
            "麦克风 (Realtek)",
            "不能选自有虚拟设备 —— 会自激振荡"
        );
    }

    #[test]
    fn returns_none_when_no_usable_microphone() {
        let eps = vec![cap("麦克风 (Submixr Virtual Audio 01)")];
        assert!(pick_microphone(&eps, None).is_none());
        assert!(pick_microphone(&[], None).is_none());
    }

    #[test]
    fn falls_back_when_default_missing() {
        let eps = vec![cap("麦克风 (Realtek)")];
        let picked = pick_microphone(&eps, Some("{不存在}")).expect("应退化");
        assert_eq!(picked.name(), "麦克风 (Realtek)");
    }

    #[test]
    fn mic_status_dto_is_serializable() {
        let dto = MicChainStatusDto {
            running: true,
            reason: None,
            endpoint_id: "{x}".into(),
            endpoint_label: "USB 桌面麦克风 (Shure MV7)".into(),
            captured_frames: 100,
            written_bytes: 19200,
            denoise_frames: 100,
            dropped_frames: 0,
            denoise_enabled: true,
            denoise_mix: 80,
            last_vad: 0.65,
        };
        let j = serde_json::to_value(&dto).unwrap();
        for k in [
            "running",
            "endpoint_id",
            "endpoint_label",
            "captured_frames",
            "written_bytes",
            "denoise_frames",
            "denoise_enabled",
            "denoise_mix",
            "last_vad",
        ] {
            assert!(j.get(k).is_some(), "DTO 缺字段 {k}");
        }
    }
}

fn ep(name: &str, fmt: AudioFormat) -> EndpointInfo {
    EndpointInfo {
        device: DeviceId::new(format!("{{{name}}}"), String::new(), name, true),
        mix_format: fmt,
        buffer_frames: 0,
    }
}

#[test]
fn our_own_virtual_devices_are_never_targets() {
    let endpoints = vec![
        ep(
            "扬声器 (Submixr Virtual Audio 01)",
            AudioFormat::float32_stereo(),
        ),
        ep(
            "扬声器 (Submixr Virtual Audio 02)",
            AudioFormat::float32_stereo(),
        ),
        ep(
            "扬声器 (Realtek High Definition Audio)",
            AudioFormat::float32_stereo(),
        ),
    ];
    let sel = select_targets(&endpoints, MAX_BRANCHES);
    assert_eq!(sel.excluded_own, 2, "两个自有虚拟设备必须被排除");
    assert_eq!(sel.targets.len(), 1, "只剩物理设备");
    assert_eq!(sel.targets[0].label, "扬声器 (Realtek High Definition Audio)");
    assert!(sel.targets.iter().all(|t| !is_our_endpoint_name(&t.label)));
}

#[test]
fn our_device_detected_in_windows_friendly_name_form() {
    assert!(is_our_endpoint_name("扬声器 (Submixr Virtual Audio 01)"));
    assert!(is_our_endpoint_name("麦克风 (Submixr Virtual Audio 02)"));
    assert!(!branding::is_our_device("扬声器 (Submixr Virtual Audio 01)"));
    assert!(is_our_endpoint_name("Submixr Virtual Audio 03"));
    assert!(is_our_endpoint_name(
        "扬声器 (Realtek) (Submixr Virtual Audio 04)"
    ));
    assert!(!is_our_endpoint_name(
        "GENERIC.DISPLAY (NVIDIA High Definition Audio)"
    ));
    assert!(!is_our_endpoint_name(
        "U34G2G4R3 (NVIDIA High Definition Audio)"
    ));
    assert!(!is_our_endpoint_name("扬声器 (Steam Streaming Speakers)"));
    assert!(!is_our_endpoint_name("CABLE Input (VB-Audio Virtual Cable)"));
    assert!(!is_our_endpoint_name("扬声器 (My Submixr Test)"));
    assert!(!is_our_endpoint_name(""));
}

#[test]
fn is_target_endpoint_rejects_foreign_but_keeps_user_renamed() {
    assert!(is_target_endpoint("扬声器 (Realtek High Definition Audio)"));
    assert!(is_target_endpoint("CABLE Input (VB-Audio Virtual Cable)"));
    assert!(is_target_endpoint(
        "Voicemeeter Out A1 (VB-Audio Voicemeeter VAIO)"
    ));
    assert!(!is_target_endpoint("扬声器 (Submixr Virtual Audio 01)"));
    assert!(!is_target_endpoint("Submixr Virtual Audio 02"));
    assert!(is_target_endpoint("My Submixr Test"));
    assert!(is_target_endpoint(""));
}

#[test]
fn unsupported_sample_rate_is_skipped_not_fatal() {
    let ep4k = EndpointInfo {
        device: DeviceId::new("{4k}", String::new(), "异常设备 (4k)", true),
        mix_format: AudioFormat::new(4_000, 2, SampleBits::Float32).unwrap(),
        buffer_frames: 0,
    };
    let ep44 = EndpointInfo {
        device: DeviceId::new("{44}", String::new(), "耳机 (蓝牙 44.1k)", true),
        mix_format: AudioFormat::new(44_100, 2, SampleBits::Float32).unwrap(),
        buffer_frames: 0,
    };
    let endpoints = vec![
        ep4k,
        ep44,
        ep("扬声器 (48k)", AudioFormat::float32_stereo()),
    ];
    let sel = select_targets(&endpoints, MAX_BRANCHES);
    assert_eq!(sel.unsupported_format, 1);
    assert_eq!(sel.targets.len(), 2);
    assert_eq!(sel.targets[0].label, "耳机 (蓝牙 44.1k)");
    assert_eq!(sel.targets[1].label, "扬声器 (48k)");
}

#[test]
fn capacity_is_capped() {
    let endpoints: Vec<EndpointInfo> = (0..20)
        .map(|i| ep(&format!("扬声器 {i}"), AudioFormat::float32_stereo()))
        .collect();
    let sel = select_targets(&endpoints, MAX_BRANCHES);
    assert_eq!(sel.targets.len(), MAX_BRANCHES);
    assert_eq!(sel.over_capacity, 20 - MAX_BRANCHES);
}

#[test]
fn gain_unity_is_identity() {
    let mut pcm = vec![0x11u8; 64];
    let before = pcm.clone();
    apply_gain(&mut pcm, AudioFormat::cd_quality(), GAIN_UNITY_Q16);
    assert_eq!(pcm, before);
}

#[test]
fn gain_zero_is_silence() {
    let mut pcm = vec![0x7Fu8; 64];
    apply_gain(&mut pcm, AudioFormat::cd_quality(), 0);
    assert!(pcm.iter().all(|&b| b == 0), "增益 0 必须是数字静音");
}

#[test]
fn gain_half_halves_int16() {
    let mut pcm = Vec::new();
    pcm.extend_from_slice(&1000i16.to_le_bytes());
    pcm.extend_from_slice(&(-1000i16).to_le_bytes());
    apply_gain(&mut pcm, AudioFormat::cd_quality(), GAIN_UNITY_Q16 / 2);
    let l = i16::from_le_bytes([pcm[0], pcm[1]]);
    let r = i16::from_le_bytes([pcm[2], pcm[3]]);
    assert_eq!(l, 500);
    assert_eq!(r, -500);
}

#[test]
fn gain_applies_to_float32() {
    let mut pcm = Vec::new();
    pcm.extend_from_slice(&1.0f32.to_le_bytes());
    pcm.extend_from_slice(&(-0.5f32).to_le_bytes());
    apply_gain(&mut pcm, AudioFormat::float32_stereo(), GAIN_UNITY_Q16 / 4);
    let l = f32::from_le_bytes([pcm[0], pcm[1], pcm[2], pcm[3]]);
    let r = f32::from_le_bytes([pcm[4], pcm[5], pcm[6], pcm[7]]);
    assert!((l - 0.25).abs() < 1e-6, "实际 {l}");
    assert!((r + 0.125).abs() < 1e-6, "实际 {r}");
}

#[test]
fn gain_does_not_panic_on_partial_frame() {
    let mut pcm = vec![1u8; 5];
    apply_gain(&mut pcm, AudioFormat::cd_quality(), GAIN_UNITY_Q16 / 2);
    assert_eq!(pcm[4], 1);
}

#[test]
fn delay_zero_is_passthrough() {
    let mut line = DelayLine::new(4, 16, 4);
    line.set_delay(0);
    let mut out = vec![0u8; 16];
    out[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let n = line.process(&mut out, 8);
    assert_eq!(n, 8);
    assert_eq!(&out[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn delay_holds_back_exactly_delay_bytes() {
    let mut line = DelayLine::new(32, 32, 4);
    line.set_delay(8);

    let mut out = vec![0u8; 8];
    out.copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(line.process(&mut out, 8), 0, "刚进延迟线时没有可输出的");
    assert!(out.iter().all(|&b| b == 0), "输出必须是静音而不是脏数据");

    out.copy_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
    assert_eq!(line.process(&mut out, 8), 8);
    assert_eq!(&out[..8], &[1, 2, 3, 4, 5, 6, 7, 8], "应输出上一块");
}

#[test]
fn delay_line_never_grows_past_capacity() {
    let mut line = DelayLine::new(8, 8, 4);
    line.set_delay(8);
    for _ in 0..100 {
        let mut out = vec![0xAAu8; 4096];
        let n = line.process(&mut out, 4096);
        assert!(n <= 4096);
        assert!(
            line.buf.len() <= line.delay_bytes,
            "延迟线内部积压不得超过 delay"
        );
    }
}

#[test]
fn delay_change_clears_stale_data() {
    let mut line = DelayLine::new(32, 32, 4);
    line.set_delay(16);
    let mut out = vec![1u8; 8];
    line.process(&mut out, 8);
    assert!(!line.buf.is_empty());
    line.set_delay(0);
    assert!(line.buf.is_empty(), "延迟变化后旧数据必须丢弃（对应的是别的延迟）");
}

#[test]
fn unavailable_status_always_carries_reason() {
    let engine = AudioEngine::new();
    let st = engine.status();
    assert!(!st.running);
    assert!(!st.available);
    assert!(st.reason.is_some(), "不可用必须给原因");
    assert!(!st.reason.unwrap().is_empty());
    assert!(st.branches.is_empty());
}

#[test]
fn status_dto_serializes_with_required_fields() {
    let engine = AudioEngine::new();
    let json = serde_json::to_value(engine.status()).expect("DTO 必须能序列化");
    for key in [
        "running",
        "branches",
        "drift_ratios",
        "source_buffered",
        "reason",
        "source_active",
    ] {
        assert!(json.get(key).is_some(), "DTO 缺字段 {key}");
    }
}

#[test]
fn branch_dto_has_spec_fields() {
    let dto = AudioBranchStatusDto {
        index: 0,
        label: "扬声器".into(),
        endpoint_id: "{0.0.0}".into(),
        state: "running".into(),
        error: None,
        attempts: 1,
        is_default_derived: true,
        format: "48kHz".into(),
        fill_ratio: 0.5,
        underflows: 0,
        overflows: 1,
        written_bytes: 2,
        consumed_bytes: 3,
        gain: 0.65,
        delay_ms: -5,
        capacity_bytes: 100,
        buffer_latency_ms: 1.5,
        running: true,
    };
    let json = serde_json::to_value(&dto).unwrap();
    for key in [
        "label",
        "fill_ratio",
        "underflows",
        "overflows",
        "written_bytes",
        "consumed_bytes",
        "gain",
        "delay_ms",
        "state",
        "error",
        "attempts",
        "is_default_derived",
    ] {
        assert!(json.get(key).is_some(), "分支 DTO 缺字段 {key}");
    }
}

#[test]
fn start_without_registry_degrades_without_panicking() {
    let engine = Arc::new(AudioEngine::new());
    let err = engine
        .set_targets(vec![BranchTarget {
            endpoint_id: "{x}".into(),
            label: "扬声器".into(),
            format: AudioFormat::float32_stereo(),
        }])
        .unwrap_err();
    assert!(err.contains("音源未就绪"), "实际：{err}");
    let st = engine.status();
    assert!(!st.running);
    assert!(st.reason.is_some());
}

#[test]
fn stop_is_idempotent_on_never_started_engine() {
    let engine = Arc::new(AudioEngine::new());
    engine.stop();
    engine.stop();
    let st = engine.status();
    assert!(!st.running);
    assert!(st.reason.as_deref().unwrap_or("").contains("已停止"));
}

#[test]
fn set_targets_empty_list_stops_but_honours_reason() {
    let engine = Arc::new(AudioEngine::new());
    engine.set_targets(Vec::new()).expect("空集合不应 panic");
    let st = engine.status();
    assert!(!st.running);
    assert!(
        st.reason.as_deref().unwrap_or("").contains("没有任何目标设备"),
        "实际：{:?}",
        st.reason
    );
}

#[test]
fn branch_gain_and_delay_are_recorded_even_when_stopped() {
    let engine = Arc::new(AudioEngine::new());
    assert!(!engine.set_branch_gain("{ep-a}", 0.5));
    assert!(!engine.set_branch_delay("{ep-a}", 25));
    let controls = engine.lock_controls();
    let c = controls.get("{ep-a}").expect("控制量应被记住");
    assert!((c.gain() - 0.5).abs() < 1e-9);
    assert_eq!(c.delay_ms(), 25);
}

#[test]
fn branch_control_clamps_input() {
    let c = BranchControl::default();
    assert_eq!(c.gain(), 1.0);
    assert_eq!(c.delay_ms(), 0);
    c.set_gain(5.0);
    assert_eq!(c.gain(), 1.0, "增益必须钳到 1.0");
    c.set_gain(-1.0);
    assert_eq!(c.gain(), 0.0, "增益必须钳到 0.0");
    c.set_gain(f64::NAN);
    assert_eq!(c.gain(), 1.0, "NaN 不能污染控制量");
    c.set_delay_ms(9_999);
    assert_eq!(c.delay_ms(), DELAY_LIMIT_MS);
    c.set_delay_ms(-9_999);
    assert_eq!(c.delay_ms(), -DELAY_LIMIT_MS);
}

#[test]
fn set_targets_bookkeeping_is_observable_in_status() {
    let engine = Arc::new(AudioEngine::new());
    let targets = vec![
        BranchTarget {
            endpoint_id: "{a}".into(),
            label: "耳机".into(),
            format: AudioFormat::float32_stereo(),
        },
        BranchTarget {
            endpoint_id: "{b}".into(),
            label: "音箱".into(),
            format: AudioFormat::cd_quality(),
        },
    ];
    assert!(engine.set_targets(targets).is_err());
    let st = engine.status();
    assert_eq!(st.branches.len(), 2, "期望集合应反映到 DTO（增）");
    assert_eq!(st.branches[0].label, "耳机");
    assert_eq!(st.branches[1].label, "音箱");
    assert_eq!(st.drift_ratios.len(), 2);
    assert!(st.branches.iter().all(|b| !b.running));

    assert!(engine
        .set_targets(vec![BranchTarget {
            endpoint_id: "{b}".into(),
            label: "音箱".into(),
            format: AudioFormat::cd_quality(),
        }])
        .is_err());
    let st = engine.status();
    assert_eq!(st.branches.len(), 1, "期望集合应反映到 DTO（删）");
    assert_eq!(st.branches[0].label, "音箱");
}

#[test]
fn set_targets_by_indices_filters_own_devices() {
    let engine = Arc::new(AudioEngine::new());
    let endpoints = vec![
        ep(
            "扬声器 (Submixr Virtual Audio 01)",
            AudioFormat::float32_stereo(),
        ),
        ep("扬声器 (Realtek)", AudioFormat::float32_stereo()),
    ];
    let err = engine.set_targets_by_indices(&endpoints, &[0]).unwrap_err();
    assert!(
        err.contains("自有虚拟设备") || err.contains("没有可用"),
        "实际：{err}"
    );
    let err = engine.set_targets_by_indices(&endpoints, &[1]).unwrap_err();
    assert!(err.contains("音源未就绪"), "实际：{err}");
}

#[test]
fn real_world_endpoint_list_excludes_all_own_devices() {
    let endpoints = vec![
        ep(
            "GENERIC.DISPLAY (NVIDIA High Definition Audio)",
            AudioFormat::float32_stereo(),
        ),
        ep(
            "扬声器 (Submixr Virtual Audio 01)",
            AudioFormat::float32_stereo(),
        ),
        ep(
            "扬声器 (Submixr Virtual Audio 02)",
            AudioFormat::float32_stereo(),
        ),
        ep(
            "扬声器 (2- Submixr Virtual Audio 01)",
            AudioFormat::float32_stereo(),
        ),
        ep("扬声器 (Steam Streaming Speakers)", AudioFormat::float32_stereo()),
        ep("CABLE Input (VB-Audio Virtual Cable)", AudioFormat::float32_stereo()),
        ep(
            "U34G2G4R3 (NVIDIA High Definition Audio)",
            AudioFormat::float32_stereo(),
        ),
        ep(
            "扬声器 (ToDesk Virtual Audio)",
            AudioFormat::new(44_100, 2, SampleBits::Float32).unwrap(),
        ),
    ];
    let sel = select_targets(&endpoints, MAX_BRANCHES);
    assert_eq!(
        sel.excluded_own, 3,
        "三条 Submixr 线缆（含 Windows 重枚举前缀）必须被排除"
    );
    assert_eq!(sel.unsupported_format, 0, "44.1k 合法采样率应正常放行");
    assert_eq!(
        sel.targets.len(),
        5,
        "物理端点：{:?}",
        sel.targets.iter().map(|t| &t.label).collect::<Vec<_>>()
    );
    for t in &sel.targets {
        assert!(!is_our_endpoint_name(&t.label), "泄露了自有设备：{}", t.label);
    }
}

#[test]
fn source_cable_index_is_first_cable() {
    assert_eq!(SOURCE_CABLE_INDEX, 0);
    assert_eq!(
        branding::product_name(SOURCE_CABLE_INDEX + 1),
        "Submixr Virtual Audio 01"
    );
}

#[test]
fn default_target_is_system_default_device() {
    let endpoints = vec![
        ep("GENERIC.DISPLAY (NVIDIA)", AudioFormat::float32_stereo()),
        ep("扬声器 (Realtek)", AudioFormat::float32_stereo()),
        ep("Voicemeeter In 1 (VB-Audio)", AudioFormat::float32_stereo()),
    ];
    let sel = select_default_target(&endpoints, Some("{扬声器 (Realtek)}"));
    assert_eq!(sel.source, DefaultTargetSource::SystemDefault);
    assert_eq!(sel.target.unwrap().label, "扬声器 (Realtek)");
    assert!(!sel.source.is_degraded());
    assert!(sel.source.note().is_none(), "正常情况不该打扰用户");
}

#[test]
fn default_selection_picks_exactly_one_not_all() {
    let endpoints: Vec<EndpointInfo> = (0..8)
        .map(|i| ep(&format!("扬声器 {i}"), AudioFormat::float32_stereo()))
        .collect();
    let sel = select_default_target(&endpoints, Some("{扬声器 3}"));
    assert_eq!(
        sel.target.iter().count(),
        1,
        "默认目标必须恰好 1 条，绝不能自动全选"
    );
    assert_eq!(sel.target.unwrap().label, "扬声器 3");
}

#[test]
fn system_default_being_our_device_falls_back_and_says_why() {
    let endpoints = vec![
        ep(
            "扬声器 (Submixr Virtual Audio 01)",
            AudioFormat::float32_stereo(),
        ),
        ep("扬声器 (Realtek)", AudioFormat::float32_stereo()),
    ];
    let sel = select_default_target(&endpoints, Some("{扬声器 (Submixr Virtual Audio 01)}"));
    assert!(sel.source.is_degraded());
    assert_eq!(sel.target.unwrap().label, "扬声器 (Realtek)");
    let note = sel.source.note().expect("退化必须给原因");
    assert!(note.contains("自激振荡"), "原因要说清为什么跳过：{note}");
    assert!(note.contains("手动选择"), "要给用户可执行动作：{note}");
}

#[test]
fn no_system_default_falls_back_with_reason() {
    let endpoints = vec![ep("扬声器 (Realtek)", AudioFormat::float32_stereo())];
    let sel = select_default_target(&endpoints, None);
    assert!(sel.source.is_degraded());
    assert_eq!(sel.target.unwrap().label, "扬声器 (Realtek)");
    assert!(sel.source.note().unwrap().contains("读不到系统默认"));
}

#[test]
fn no_usable_endpoint_yields_no_target() {
    let endpoints = vec![ep(
        "扬声器 (Submixr Virtual Audio 01)",
        AudioFormat::float32_stereo(),
    )];
    let sel = select_default_target(&endpoints, Some("{扬声器 (Submixr Virtual Audio 01)}"));
    assert!(sel.target.is_none(), "没有任何物理设备时不能硬接");
}

#[test]
fn branch_state_reports_honestly() {
    assert_eq!(BranchState::Starting.as_str(), "starting");
    assert_eq!(BranchState::Running.as_str(), "running");
    assert_eq!(BranchState::Stopped.as_str(), "stopped");

    let failed = BranchState::Failed {
        reason: "设备被占用".into(),
        attempts: 4,
    };
    assert_eq!(failed.as_str(), "failed");
    assert!(!failed.is_ready(), "失败分支绝不能算就绪");
    assert!(failed.is_failed());
    assert_eq!(failed.reason(), Some("设备被占用"));
    assert!(BranchState::Running.reason().is_none());
    assert!(BranchState::Starting.reason().is_none());
}

#[test]
fn device_in_use_error_explains_what_user_should_do() {
    let e = submixr_audio::AudioError::wasapi("Initialize", 0x8889_000A_u32 as i32);
    let msg = explain_audio_error(&e);
    assert!(msg.contains("独占"), "要说清是设备被占用：{msg}");
    assert!(
        msg.contains("关掉") || msg.contains("重试"),
        "要给可执行动作：{msg}"
    );
    assert!(msg.contains("0x8889000A"), "保留原始码供排查：{msg}");
}

#[test]
fn other_errors_still_explain_and_keep_code() {
    let e = submixr_audio::AudioError::wasapi("GetDevice", 0x8889_0004_u32 as i32);
    let msg = explain_audio_error(&e);
    assert!(msg.contains("0x88890004"), "实际：{msg}");
    let e2 = submixr_audio::AudioError::EndpointNotFound("x".into());
    assert!(explain_audio_error(&e2).contains('x'));
}

#[test]
fn retry_plan_is_bounded_not_infinite() {
    assert!(
        BRANCH_RETRY_DELAYS_MS.len() >= 3 && BRANCH_RETRY_DELAYS_MS.len() <= 5,
        "退避重试次数应在 3..=5（实际 {}）",
        BRANCH_RETRY_DELAYS_MS.len()
    );
    assert_eq!(BRANCH_RETRY_DELAYS_MS[0], 0, "首次应立即尝试");
    assert!(
        BRANCH_RETRY_DELAYS_MS.windows(2).all(|w| w[1] >= w[0]),
        "退避间隔必须单调不减：{BRANCH_RETRY_DELAYS_MS:?}"
    );
}

#[test]
fn status_reports_ready_and_failed_counts() {
    let engine = Arc::new(AudioEngine::new());
    let st = engine.status();
    assert_eq!(st.ready_branches, 0);
    assert_eq!(st.failed_branches, 0);
    assert_eq!(st.ready_branches, st.branches.iter().filter(|b| b.running).count());
    let json = serde_json::to_value(&st).unwrap();
    for key in ["ready_branches", "failed_branches", "default_source", "notice"] {
        assert!(json.get(key).is_some(), "DTO 缺字段 {key}");
    }
}

static PERSIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn with_isolated_appdata(tag: &str, f: impl FnOnce()) {
    let _guard = PERSIST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = std::env::temp_dir().join(format!("submixr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let old = std::env::var("APPDATA").ok();
    std::env::set_var("APPDATA", &dir);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));

    match old {
        Some(v) => std::env::set_var("APPDATA", v),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn save_then_load_targets_roundtrip() {
    with_isolated_appdata("persist", || {
        let targets = vec![
            BranchTarget {
                endpoint_id: "{0.0.0.00000000}.{aaa}".into(),
                label: "扬声器 (Realtek)".into(),
                format: AudioFormat::float32_stereo(),
            },
            BranchTarget {
                endpoint_id: "{0.0.0.00000000}.{bbb}".into(),
                label: "耳机 (USB DAC)".into(),
                format: AudioFormat::float32_stereo(),
            },
        ];

        save_targets(&targets).expect("保存应成功");

        assert!(
            persist_path().exists(),
            "落盘文件应存在：{:?}",
            persist_path()
        );

        let loaded = load_targets().expect("应能读回");
        assert_eq!(loaded.len(), 2, "条数应一致");
        assert_eq!(loaded[0].endpoint_id, "{0.0.0.00000000}.{aaa}");
        assert_eq!(loaded[0].label, "扬声器 (Realtek)");
        assert_eq!(loaded[1].endpoint_id, "{0.0.0.00000000}.{bbb}");
    });
}

#[test]
fn load_returns_none_when_never_saved() {
    with_isolated_appdata("nofile", || {
        assert!(load_targets().is_none(), "首次启动应返回 None");
    });
}

#[test]
fn corrupted_file_is_backed_up_not_fatal() {
    with_isolated_appdata("bad", || {
        let p = persist_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{ this is not json ").unwrap();

        let r = load_targets();
        assert!(r.is_none(), "损坏文件应按 None 处理，不能 panic");
        assert!(!p.exists(), "坏文件应被改名移走");
        let bad = p.with_extension("json.bad");
        assert!(bad.exists(), "应留下 .bad 备份供排查：{bad:?}");
    });
}

#[test]
fn empty_targets_roundtrip_is_some_not_none() {
    with_isolated_appdata("empty", || {
        save_targets(&[]).expect("保存空列表应成功");
        let loaded = load_targets();
        assert!(loaded.is_some(), "保存过（哪怕是空的）就不是 None");
        assert_eq!(loaded.unwrap().len(), 0);
    });
}

#[test]
fn resolve_rejects_own_virtual_device_from_file() {
    let saved = vec![PersistedTarget {
        endpoint_id: "{0.0.0.00000000}.{own}".into(),
        label: "扬声器 (Submixr Virtual Audio 01)".into(),
    }];
    let (targets, missing) = resolve_saved_targets(&saved);
    assert!(targets.is_empty(), "自有虚拟设备不得成为目标");
    assert_eq!(missing.len(), 1, "应记录为什么被跳过");
    assert!(missing[0].contains("自有虚拟设备"), "实际：{}", missing[0]);
}

#[test]
fn initial_event_seq_matches_signal_initial_seq() {
    let sig = crate::device_events::DeviceEventSignal::default();
    assert_eq!(sig.seq(), 0, "信号初值必须是 0");

    let engine = AudioEngine::new();
    let g = engine.lock();
    assert_eq!(
        g.last_device_event_seq, 0,
        "引擎已处理序号初值也必须 0，否则启动即误判"
    );
}

#[test]
fn device_event_seq_is_none_without_listener() {
    let engine = AudioEngine::new();
    assert!(
        engine.device_event_seq().is_none(),
        "没启动监听就该返回 None，不能装作有信号"
    );
}

#[test]
fn start_device_events_is_idempotent_or_degrades_gracefully() {
    let engine = AudioEngine::new();
    let first = engine.start_device_events();
    let second = engine.start_device_events();
    if first {
        assert!(!second, "第二次应是幂等的 false");
        assert!(
            engine.device_event_seq().is_some(),
            "启动成功后应能读到信号序号"
        );
    } else {
        assert!(!second, "起不来时也应稳定返回 false（不 panic）");
        assert!(
            engine.device_event_seq().is_none(),
            "没起来就不能假装有信号"
        );
    }
    engine.stop_device_events();
    assert!(
        engine.device_event_seq().is_none(),
        "停止后必须回到 None"
    );
}

#[test]
fn failed_retry_interval_is_sane() {
    assert!(
        FAILED_RETRY_INTERVAL >= Duration::from_secs(2),
        "兜底过短会在设备长期独占时反复重建，实际 {:?}",
        FAILED_RETRY_INTERVAL
    );
    assert!(
        FAILED_RETRY_INTERVAL <= Duration::from_secs(30),
        "兜底过长会让 OBS 释放后恢复变慢，实际 {:?}",
        FAILED_RETRY_INTERVAL
    );
}

#[test]
fn last_failed_retry_starts_none() {
    let engine = AudioEngine::new();
    let g = engine.lock();
    assert!(
        g.last_failed_retry.is_none(),
        "初值必须是 None：首次失败应立即兜底，而不是等 5 秒"
    );
}

#[test]
fn fallback_judgement_cases() {
    let judge = |last: Option<Instant>, interval: Duration| match last {
        None => true,
        Some(prev) => prev.elapsed() >= interval,
    };
    assert!(judge(None, Duration::from_secs(5)));
    assert!(!judge(Some(Instant::now()), Duration::from_secs(5)));
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("60 秒前应可表示");
    assert!(judge(Some(long_ago), Duration::from_secs(5)));
}
