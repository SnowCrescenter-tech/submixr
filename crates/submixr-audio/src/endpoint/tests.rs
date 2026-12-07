use windows::core::GUID;
use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVEFORMATEXTENSIBLE};

use crate::fingerprint::DeviceId;
use crate::format::SampleBits;

use super::com::com_init;
use super::enumerate::enumerate_render_endpoints;
use super::render::{compute_request_frames, next_sleep_ms};
use super::waveformat::{default_mix_format, waveformat_to_audio_format};
use super::{EndpointInfo, PhysicalEndpoint, TimerResolutionGuard};

#[test]
fn wavformat_float32_is_detected() {
    let fmt = WAVEFORMATEX {
        wFormatTag: 0x0003,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        wBitsPerSample: 32,
        ..Default::default()
    };
    let af = unsafe { waveformat_to_audio_format(&fmt) }.unwrap();
    assert_eq!(af.bits, SampleBits::Float32);
    assert_eq!(af.sample_rate, 48_000);
    assert_eq!(af.channels, 2);
}

#[test]
fn wavformat_int16_is_detected() {
    let fmt = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        wBitsPerSample: 16,
        ..Default::default()
    };
    let af = unsafe { waveformat_to_audio_format(&fmt) }.unwrap();
    assert_eq!(af.bits, SampleBits::Int16);
}

#[test]
fn wavformat_rejects_32bit_integer() {
    // 32-bit 整数 PCM（tag=1, bits=32）必须拒绝：当 f32 解释会变成噪声
    let fmt = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        wBitsPerSample: 32,
        ..Default::default()
    };
    assert!(unsafe { waveformat_to_audio_format(&fmt) }.is_err());
}

#[test]
fn wavformat_rejects_unsupported_bit_depth() {
    let fmt = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: 44_100,
        wBitsPerSample: 8,
        ..Default::default()
    };
    assert!(unsafe { waveformat_to_audio_format(&fmt) }.is_err());
}

#[test]
fn waveformat_rejects_null_pointer() {
    assert!(unsafe { waveformat_to_audio_format(std::ptr::null()) }.is_err());
}

#[test]
fn default_mix_format_is_valid() {
    let f = default_mix_format();
    assert_eq!(f.sample_rate, 48_000);
    assert_eq!(f.channels, 2);
    assert_eq!(f.bits, SampleBits::Float32);
    assert_eq!(f.frame_bytes(), 8);
}

#[test]
fn buffer_latency_calculation() {
    // 960 帧 @48kHz = 20ms
    assert!((PhysicalEndpoint::buffer_latency_ms(960) - 20.0).abs() < 0.01);
    assert!((PhysicalEndpoint::buffer_latency_ms(0) - 0.0).abs() < 0.01);
    // 441 帧 @44.1kHz = 10ms
    assert!((PhysicalEndpoint::buffer_latency_ms_at(441, 44_100) - 10.0).abs() < 0.01);
}

#[test]
fn waveformat_extensible_subformat_is_checked() {
    const KSDATAFORMAT_SUBTYPE_PCM: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    let mut ext_f32 = WAVEFORMATEXTENSIBLE::default();
    ext_f32.Format.wFormatTag = 0xFFFE;
    ext_f32.Format.nChannels = 2;
    ext_f32.Format.nSamplesPerSec = 44_100;
    ext_f32.Format.wBitsPerSample = 32;
    ext_f32.Format.cbSize = 22;
    ext_f32.SubFormat = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    let af = unsafe { waveformat_to_audio_format(&ext_f32.Format) }.unwrap();
    assert_eq!(af.sample_rate, 44_100);
    assert_eq!(af.bits, SampleBits::Float32);

    let mut ext_int32 = ext_f32;
    ext_int32.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
    assert!(
        unsafe { waveformat_to_audio_format(&ext_int32.Format) }.is_err(),
        "32-bit 整数扩展 PCM 必须拒绝，绝不能误当 float32"
    );
}

#[test]
fn waveformat_extensible_24_in_32_pcm_is_accepted() {
    const KSDATAFORMAT_SUBTYPE_PCM: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    let mut ext_24_in_32 = WAVEFORMATEXTENSIBLE::default();
    ext_24_in_32.Format.wFormatTag = 0xFFFE;
    ext_24_in_32.Format.nChannels = 2;
    ext_24_in_32.Format.nSamplesPerSec = 48_000;
    ext_24_in_32.Format.wBitsPerSample = 32;
    ext_24_in_32.Format.cbSize = 22;
    ext_24_in_32.Samples.wValidBitsPerSample = 24;
    ext_24_in_32.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;

    let af = unsafe { waveformat_to_audio_format(&ext_24_in_32.Format) }.unwrap();
    assert_eq!(af.sample_rate, 48_000);
    assert_eq!(af.channels, 2);
    assert_eq!(af.bits, SampleBits::Int24);
}

#[test]
fn enumerate_render_endpoints_returns_ok() {
    let res = enumerate_render_endpoints();
    assert!(res.is_ok(), "enumerate_render_endpoints 不应报错：{res:?}");
}

#[test]
fn timer_resolution_guard_is_safe() {
    let g = TimerResolutionGuard::acquire();
    drop(g);
}

#[test]
fn endpoint_info_accessors() {
    let info = EndpointInfo {
        device: DeviceId::new("ep", "cid", "扬声器", true),
        mix_format: default_mix_format(),
        buffer_frames: 960,
    };
    assert_eq!(info.name(), "扬声器");
    assert_eq!(info.buffer_frames, 960);
}

#[test]
fn com_init_is_idempotent() {
    // 连续初始化不应报错（S_FALSE 也当成功）
    com_init().unwrap();
    com_init().unwrap();
}

// ---- 静音时的睡眠间隔 ----

#[test]
fn data_keeps_tight_cadence_and_resets_streak() {
    let mut streak = 999; // 之前静音很久
    let ms = next_sleep_ms(&mut streak, 512, 100.0);
    assert_eq!(streak, 0, "有数据必须把静音 streak 归零");
    assert!(
        (1.0..=10.0).contains(&ms),
        "有数据时间隔必须夹在 1–10ms（实际 {ms}）"
    );
}

#[test]
fn early_silence_still_tight() {
    let mut streak = 0;
    for i in 1..=9u32 {
        let ms = next_sleep_ms(&mut streak, 0, 100.0);
        assert_eq!(streak, i, "streak 应逐轮递增");
        assert!(
            (1.0..=10.0).contains(&ms),
            "第 {i} 轮静音仍须紧密（实际 {ms}ms），否则音源回来时接不上"
        );
    }
}

#[test]
fn sustained_silence_backs_off_to_50ms() {
    let mut streak = 0;
    for _ in 0..9 {
        let _ = next_sleep_ms(&mut streak, 0, 100.0);
    }
    assert_eq!(streak, 9);
    let ms = next_sleep_ms(&mut streak, 0, 100.0);
    assert_eq!(streak, 10);
    assert_eq!(ms, 50.0, "持续静音应放宽到 50ms");

    for _ in 0..100 {
        assert_eq!(next_sleep_ms(&mut streak, 0, 100.0), 50.0);
    }
}

#[test]
fn audio_return_immediately_restores_tight_cadence() {
    let mut streak = 500;
    let ms = next_sleep_ms(&mut streak, 1024, 100.0);
    assert_eq!(streak, 0, "音源回来 streak 必须归零");
    assert!(
        (1.0..=10.0).contains(&ms),
        "必须立刻回到紧密节奏（实际 {ms}ms），不能慢慢衰减"
    );
}

#[test]
fn streak_saturates_without_overflow() {
    let mut streak = u32::MAX - 1;
    let _ = next_sleep_ms(&mut streak, 0, 100.0);
    assert_eq!(streak, u32::MAX, "应饱和到 u32::MAX 而不是溢出回绕");
    let ms = next_sleep_ms(&mut streak, 0, 100.0);
    assert_eq!(streak, u32::MAX, "饱和后保持不动");
    assert_eq!(ms, 50.0, "饱和后仍应是退避间隔");
}

#[test]
fn sleep_is_never_below_1ms() {
    let mut streak = 0;
    for _ in 0..20 {
        let ms = next_sleep_ms(&mut streak, 1, 0.001);
        assert!(ms >= 1.0, "间隔不得小于 1ms（实际 {ms}）");
    }
}

#[test]
fn compute_request_frames_caps_burst_to_protect_preroll() {
    // 24ms 驱动缓冲 (1152 帧) 在全空时单次最多只请求一半 (576 帧 = 12ms)，不一口抽干 40ms Pre-roll
    assert_eq!(compute_request_frames(1152, 1152, 480), 576);
    assert_eq!(compute_request_frames(1152, 300, 480), 300);
    assert_eq!(compute_request_frames(1152, 0, 480), 0);
    // 10ms 极小驱动缓冲 (480 帧) 下至少保底允许 min_chunk_frames
    assert_eq!(compute_request_frames(480, 480, 480), 480);
}
