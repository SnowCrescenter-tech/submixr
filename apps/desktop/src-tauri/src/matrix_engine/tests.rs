//! 矩阵混音引擎单元测试：多馈送防溢出混音、延迟线以及连续重采样验证。

use std::collections::HashMap;

use super::dsp::{mix_cable_feeds_f32, BranchResampler};
use super::dto::MatrixFeed;

#[test]
fn mixes_multiple_cables_with_independent_gains_without_overflow() {
    let mut cable_pcm = HashMap::new();
    cable_pcm.insert(0, vec![0.4f32, -0.4, 0.9, -0.9]);
    cable_pcm.insert(1, vec![0.3f32, 0.2, 0.6, -0.6]);

    let feeds = vec![
        MatrixFeed {
            cable_idx: 0,
            gain: 0.5,
            delay_ms: 0,
        },
        MatrixFeed {
            cable_idx: 1,
            gain: 1.0,
            delay_ms: 0,
        },
    ];
    let mut delays = HashMap::new();
    let mut out = Vec::new();
    let samples = mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
    assert_eq!(samples, 4);
    assert_eq!(out.len(), 4);

    assert!((out[0] - 0.5).abs() < 1e-5);
    assert!(out[1].abs() < 1e-5);
    assert!((out[2] - 1.0).abs() < 1e-6);
    assert!((out[3] + 1.0).abs() < 1e-6);
}

#[test]
fn delay_line_pads_initial_zeros_then_outputs_original_signal() {
    let mut cable_pcm = HashMap::new();
    let input: Vec<f32> = (1..=480).map(|i| i as f32 / 1000.0).collect();
    cable_pcm.insert(0, input.clone());

    let feeds = vec![MatrixFeed {
        cable_idx: 0,
        gain: 1.0,
        delay_ms: 5,
    }];
    let mut delays = HashMap::new();
    let mut out = Vec::new();

    mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
    assert!(out.iter().all(|&v| v == 0.0));

    cable_pcm.insert(0, vec![0.0f32; 480]);
    mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, "{b}", &mut out);
    assert_eq!(out, input);
}

#[test]
fn resampler_identity_passthrough_is_bit_exact() {
    let mut res = BranchResampler::new();
    let input: Vec<f32> = (0..960).map(|i| (i as f32 * 0.01).sin()).collect();
    let mut out = Vec::new();
    res.process(&input, 1.0, &mut out);
    assert_eq!(out, input);
}

#[test]
fn resampler_produces_more_or_fewer_frames_continuously_across_chunks() {
    let mut up = BranchResampler::new();
    let mut down = BranchResampler::new();
    let mut up_total_frames = 0usize;
    let mut down_total_frames = 0usize;
    let mut out = Vec::new();
    let mut prev_ramp = -1.0f32;

    for chunk_idx in 0..10usize {
        let mut input = Vec::with_capacity(480 * 2);
        for f in 0..480usize {
            let val = (chunk_idx * 480 + f) as f32 * 0.0001;
            input.push(val);
            input.push(-val);
        }

        up.process(&input, 1.005, &mut out);
        up_total_frames += out.len() / 2;
        for frame in out.chunks_exact(2) {
            assert!(
                frame[0] >= prev_ramp - 1e-6,
                "跨块重采样发现非单调跳变：{prev_ramp} -> {}",
                frame[0]
            );
            prev_ramp = frame[0];
        }

        down.process(&input, 0.995, &mut out);
        down_total_frames += out.len() / 2;
    }

    assert!(
        (4820..=4828).contains(&up_total_frames),
        "1.005 增帧总数异常：{up_total_frames}"
    );
    assert!(
        (4772..=4780).contains(&down_total_frames),
        "0.995 减帧总数异常：{down_total_frames}"
    );
}
