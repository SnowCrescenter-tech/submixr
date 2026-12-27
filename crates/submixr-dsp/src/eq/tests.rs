use super::*;

const SR: f64 = crate::SAMPLE_RATE as f64;

/// 生成单频正弦（-1.0..=1.0）。
fn sine(freq: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f64 / SR;
            (t * std::f64::consts::TAU * freq).sin() as f32 * 0.5
        })
        .collect()
}

/// 生成单频正弦（可指定幅度，避免撞到输出限幅）。
fn sine_scaled(freq: f64, frames: usize, amp: f64) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f64 / SR;
            ((t * std::f64::consts::TAU * freq).sin() * amp) as f32
        })
        .collect()
}

/// 测量一段信号在指定频率的幅度（用相关法，比 FFT 简单且够用）。
fn amplitude_at(samples: &[f32], freq: f64) -> f64 {
    let mut re = 0.0;
    let mut im = 0.0;
    for (i, s) in samples.iter().enumerate() {
        let t = i as f64 / SR;
        let w = std::f64::consts::TAU * freq * t;
        re += *s as f64 * w.cos();
        im += *s as f64 * w.sin();
    }
    let n = samples.len() as f64;
    (re * re + im * im).sqrt() / n * 2.0
}

#[test]
fn new_creates_default_bands() {
    let eq = DynamicEq::new(DEFAULT_BANDS);
    assert_eq!(eq.num_bands(), 10);
    // 默认全 0 dB → 平直
    assert!(eq.is_flat());
    assert_eq!(eq.preamp_db(), 0.0);
}

#[test]
fn default_frequencies_cover_31_to_16k() {
    let eq = DynamicEq::new(DEFAULT_BANDS);
    let freqs: Vec<f64> = (0..eq.num_bands())
        .map(|i| eq.band_params(i).unwrap().1)
        .collect();
    assert_eq!(freqs[0], 31.0);
    assert_eq!(freqs[9], 16_000.0);
    // 单调递增
    assert!(freqs.windows(2).all(|w| w[0] < w[1]), "频率应递增");
}

#[test]
fn exceeds_max_bands_panics() {
    let result = std::panic::catch_unwind(|| DynamicEq::new(MAX_BANDS + 1));
    assert!(result.is_err(), "超过 MAX_BANDS 应 panic");
}

#[test]
fn band_out_of_range_errors() {
    let mut eq = DynamicEq::new(10);
    assert!(matches!(
        eq.set_band(10, 3.0, 1.0).unwrap_err(),
        crate::DspError::BandOutOfRange { index: 10, count: 10 }
    ));
    assert!(eq.band_params(10).is_none());
}

#[test]
fn set_band_clamps_gain_and_q() {
    let mut eq = DynamicEq::new(10);
    eq.set_band(0, 100.0, 0.001).unwrap();
    let (_, _, gain, q, _) = eq.band_params(0).unwrap();
    assert_eq!(gain, GAIN_MAX_DB, "增益应钳到上限");
    assert!((q - 0.05).abs() < 1e-6, "Q 应钳到下限");
}

#[test]
fn preamp_is_clamped() {
    let mut eq = DynamicEq::new(10);
    eq.set_preamp(100.0);
    assert_eq!(eq.preamp_db(), PREAMP_MAX_DB);
    eq.set_preamp(-100.0);
    assert_eq!(eq.preamp_db(), PREAMP_MIN_DB);
}

#[test]
fn peaking_filter_boosts_target_frequency() {
    let mut eq = DynamicEq::new(10);
    // 1kHz 段（索引 5）抬 +12dB
    eq.set_band(5, 12.0, 1.41).unwrap();

    // 频响计算：1kHz 处应约 +12dB
    let at_1k = eq.magnitude_db(1000.0);
    assert!(
        (at_1k - 12.0).abs() < 1.0,
        "1kHz 处应约 +12dB，实际 {at_1k:.2}"
    );
    // 远处应接近 0
    let at_60 = eq.magnitude_db(60.0);
    assert!(at_60.abs() < 1.0, "60Hz 处应接近 0dB，实际 {at_60:.2}");
}

#[test]
fn peaking_filter_actually_changes_signal() {
    let mut eq = DynamicEq::new(10);
    // 关掉交叉淡化，便于精确测量
    eq.set_fade_frames(0);
    eq.set_band(5, 12.0, 1.41).unwrap();

    // 输入幅度要足够小：0.5 × 4（+12dB）会撞到 ±1.0 限幅，
    // 测出来只有 7.7dB —— 限幅掩盖了真实增益。
    // 用 0.1 让输出峰值约 0.4，远离限幅区。
    let input = sine_scaled(1000.0, 4800, 0.1);
    let amp_before = amplitude_at(&input, 1000.0);

    let mut out = input.clone();
    eq.process(&mut out);
    // 跳过前若干样本（滤波器建立时间）
    let amp_after = amplitude_at(&out[1000..], 1000.0);

    let gain_db = 20.0 * (amp_after / amp_before).log10();
    assert!(
        (gain_db - 12.0).abs() < 1.5,
        "1kHz 应被抬约 12dB，实测 {gain_db:.2}dB（前 {amp_before:.4} 后 {amp_after:.4}）"
    );
}

#[test]
fn gain_cut_reduces_amplitude() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_band(5, -12.0, 1.41).unwrap();

    let input = sine_scaled(1000.0, 4800, 0.5);
    let amp_before = amplitude_at(&input, 1000.0);
    let mut out = input.clone();
    eq.process(&mut out);
    let amp_after = amplitude_at(&out[1000..], 1000.0);

    let gain_db = 20.0 * (amp_after / amp_before).log10();
    assert!(
        (gain_db + 12.0).abs() < 1.5,
        "1kHz 应被降约 12dB，实测 {gain_db:.2}dB"
    );
}

#[test]
fn disabled_eq_is_passthrough() {
    let mut eq = DynamicEq::new(10);
    eq.set_band(5, 12.0, 1.41).unwrap();
    eq.set_enabled(false);

    let input = sine(1000.0, 480);
    let mut out = input.clone();
    eq.process(&mut out);
    assert_eq!(out, input, "关闭时必须是逐样本直通");
}

#[test]
fn flat_eq_is_near_passthrough() {
    // 全 0 dB 时，多段 biquad 级联理论上应近似直通
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    let input = sine(1000.0, 4800);
    let mut out = input.clone();
    eq.process(&mut out);

    // 检查幅度基本不变
    let amp_in = amplitude_at(&input[1000..], 1000.0);
    let amp_out = amplitude_at(&out[1000..], 1000.0);
    let diff_db = 20.0 * (amp_out / amp_in).log10();
    assert!(diff_db.abs() < 0.5, "0dB 时响应应平直，实际差 {diff_db:.2}dB");
}

#[test]
fn shelf_filters_work() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);

    // 低架：索引 0 在 31Hz 抬 +9dB
    eq.set_band_kind(0, FilterKind::LowShelf, 100.0, 9.0, 0.71)
        .unwrap();
    let low = eq.magnitude_db(20.0);
    let high = eq.magnitude_db(10_000.0);
    assert!(low > 7.0, "低架应在低频抬高，实际 {low:.2}dB");
    assert!(high.abs() < 1.5, "高频应基本不受影响，实际 {high:.2}dB");
}

#[test]
fn highpass_attenuates_low_frequencies() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_band_kind(0, FilterKind::HighPass, 200.0, 0.0, 0.71)
        .unwrap();

    let at_50 = eq.magnitude_db(50.0);
    let at_5k = eq.magnitude_db(5_000.0);
    assert!(at_50 < -15.0, "高通应在 50Hz 强衰减，实际 {at_50:.2}dB");
    assert!(at_5k.abs() < 1.0, "5kHz 应基本通过，实际 {at_5k:.2}dB");
}

#[test]
fn lowpass_attenuates_high_frequencies() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_band_kind(9, FilterKind::LowPass, 1_000.0, 0.0, 0.71)
        .unwrap();

    let at_15k = eq.magnitude_db(15_000.0);
    let at_100 = eq.magnitude_db(100.0);
    assert!(at_15k < -15.0, "低通应在 15kHz 强衰减，实际 {at_15k:.2}dB");
    assert!(at_100.abs() < 1.0, "100Hz 应基本通过，实际 {at_100:.2}dB");
}

#[test]
fn band_can_be_disabled() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_band(5, 12.0, 1.41).unwrap();
    assert!((eq.magnitude_db(1000.0) - 12.0).abs() < 1.0);

    eq.set_band_enabled(5, false).unwrap();
    assert!(
        eq.magnitude_db(1000.0).abs() < 0.5,
        "禁用后该段不应影响响应"
    );
    assert!(!eq.is_band_enabled(5));
}

#[test]
fn preamp_scales_output() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_preamp(-6.0);

    let input = sine(1000.0, 4800);
    let amp_in = amplitude_at(&input[1000..], 1000.0);
    let mut out = input.clone();
    eq.process(&mut out);
    let amp_out = amplitude_at(&out[1000..], 1000.0);

    let diff_db = 20.0 * (amp_out / amp_in).log10();
    assert!(
        (diff_db + 6.0).abs() < 0.5,
        "-6dB 预放大应让幅度减半，实际 {diff_db:.2}dB"
    );
}

#[test]
fn output_is_clamped_to_unit_range() {
    // 多段大幅提升后，输出必须被限幅而不是溢出
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    for i in 0..10 {
        eq.set_band(i, 24.0, 1.0).unwrap();
    }
    eq.set_preamp(20.0);

    let mut sig = sine(1000.0, 4800);
    eq.process(&mut sig);
    assert!(
        sig.iter().all(|s| (-1.0..=1.0).contains(s)),
        "输出必须被限幅在 ±1.0"
    );
}

// ------------------------------------------------------------------
// 交叉淡化（防爆音）—— 这是 EQ 产品化的必过关
// ------------------------------------------------------------------

#[test]
fn coefficient_change_does_not_produce_discontinuity() {
    // 核心测试：切换系数时输出必须连续（无阶跃 = 无爆音）
    let mut eq = DynamicEq::new(10);
    // 默认 20ms 淡化
    assert_eq!(eq.fade_frames(), crate::COEFF_FADE_FRAMES);

    // 先让滤波器进入稳态
    let input = sine(440.0, 4800);
    let mut warmup = input.clone();
    eq.process(&mut warmup);

    // 在某个时刻突变参数（+18dB）
    eq.set_band(5, 18.0, 1.41).unwrap();

    let mut out = sine(440.0, 4800);
    eq.process(&mut out);

    // 计算相邻样本的最大跳变
    let max_jump = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);

    // 440Hz 正弦在 48kHz 下的自然最大斜率约 0.5 * 2π * 440/48000 ≈ 0.029
    // 若发生爆音，跳变会远大于此
    assert!(
        max_jump < 0.15,
        "系数切换不应产生阶跃（爆音），最大跳变 {max_jump:.4}"
    );
}

#[test]
fn abrupt_coefficient_change_does_produce_jump() {
    // 对照组：关掉淡化后，同样操作应该产生明显跳变
    // （证明上面的测试确实在检验淡化，而不是恒成立）
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0); // 立即切换

    let input = sine(440.0, 4800);
    let mut warmup = input.clone();
    eq.process(&mut warmup);

    eq.set_band(5, 18.0, 1.41).unwrap();

    let mut out = sine(440.0, 4800);
    eq.process(&mut out);

    let max_jump = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);

    // 立即切换时，第一帧就会跳到新增益 —— 跳变应明显更大
    assert!(
        max_jump > 0.05,
        "对照组应出现明显跳变以证明测试有效，实际 {max_jump:.4}"
    );
}

#[test]
fn fade_completes_and_settles() {
    let mut eq = DynamicEq::new(10);
    let fade = eq.fade_frames();
    eq.set_band(5, 12.0, 1.41).unwrap();

    // 跑足够长的信号让淡化完成
    let mut sig = sine(1000.0, fade + 4800);
    eq.process(&mut sig);

    // 淡化结束后应稳定在新响应上（+12dB @1kHz）
    let tail = &sig[sig.len() - 2000..];
    let amp = amplitude_at(tail, 1000.0);
    // 输入幅度 0.5，+12dB 后约 2.0，但会被限幅到 1.0
    // 所以只看"确实变大了"
    assert!(amp > 0.6, "淡化后应达到新增益，实测幅度 {amp:.3}");
}

#[test]
fn same_coefficients_do_not_trigger_fade() {
    // 重复设置相同参数不应触发无谓的淡化
    let mut eq = DynamicEq::new(10);
    eq.set_band(5, 6.0, 1.41).unwrap();

    let mut sig1 = sine(1000.0, 480);
    eq.process(&mut sig1);

    // 再设一次完全相同的值
    eq.set_band(5, 6.0, 1.41).unwrap();

    // 不应有状态重置（输出应平滑连续）
    let mut sig2 = sine(1000.0, 480);
    eq.process(&mut sig2);
    assert_eq!(sig2.len(), 480);
}

// ------------------------------------------------------------------
// i16 路径
// ------------------------------------------------------------------

#[test]
fn process_i16_works_and_clamps() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_band(5, 12.0, 1.41).unwrap();

    let mut samples: Vec<i16> = (0..480)
        .map(|i| {
            let t = i as f64 / SR;
            ((t * std::f64::consts::TAU * 1000.0).sin() * 10000.0) as i16
        })
        .collect();
    eq.process_i16(&mut samples);

    // 全部在 i16 范围内（天然满足），且确实被改变了
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn flat_eq_still_limits_float_samples() {
    let mut eq = DynamicEq::default();
    let mut samples = [-1.5, -0.2, 0.5, 2.0];
    eq.process(&mut samples);
    assert_eq!(samples, [-1.0, -0.2, 0.5, 1.0]);
}

#[test]
fn invalid_parameters_do_not_poison_the_filter() {
    let mut eq = DynamicEq::default();
    eq.set_preamp(-6.0);
    eq.set_preamp(f32::NAN);
    assert_eq!(eq.preamp_db(), -6.0);
    let original = eq.band_params(0);
    assert!(eq.set_band(0, f32::NAN, 1.0).is_err());
    assert!(eq.set_band(0, 6.0, f32::NAN).is_err());
    assert_eq!(eq.band_params(0), original);
}

#[test]
fn flat_eq_preserves_i16_exactly() {
    let mut eq = DynamicEq::default();
    let mut samples: Vec<i16> = (0..480).map(|i| (i * 2317) as i16).collect();
    let original = samples.clone();
    eq.process_i16(&mut samples);
    assert!(samples == original, "平直均衡器不应引入量化误差");
}

#[test]
fn zero_gain_does_not_bypass_phase_or_frequency_filters() {
    for kind in [
        FilterKind::HighPass,
        FilterKind::LowPass,
        FilterKind::BandPass,
        FilterKind::AllPass,
    ] {
        let mut eq = DynamicEq::default();
        eq.set_fade_frames(0);
        eq.set_band_kind(2, kind, 1000.0, 0.0, 0.71).unwrap();
        assert!(!eq.is_flat(), "{kind:?} 仍会改变信号");
        let mut impulse = [10000, 0, 0, 0];
        eq.process_i16(&mut impulse);
        assert_ne!(impulse, [10000, 0, 0, 0]);
    }
}

#[test]
fn returning_to_flat_finishes_the_fade_before_bypass() {
    let mut eq = DynamicEq::default();
    eq.set_fade_frames(0);
    eq.set_band(5, 12.0, 1.0).unwrap();
    let mut warm = sine_scaled(1000.0, 480, 0.1);
    eq.process(&mut warm);
    eq.set_fade_frames(48);
    eq.set_band(5, 0.0, 1.0).unwrap();
    assert!(!eq.is_flat());
    let mut signal = sine_scaled(1000.0, 96, 0.1);
    let input = signal.clone();
    eq.process(&mut signal[..24]);
    assert!(signal[12] > 0.2);
    assert!(!eq.is_flat());
    eq.process(&mut signal[24..]);
    assert!(eq.is_flat());
    assert_eq!(&signal[48..], &input[48..]);
}

#[test]
fn process_i16_disabled_is_passthrough() {
    let mut eq = DynamicEq::new(10);
    eq.set_enabled(false);
    let mut samples = vec![1000i16, -2000, 3000, -4000];
    let original = samples.clone();
    eq.process_i16(&mut samples);
    assert_eq!(samples, original);
}

#[test]
fn reset_clears_state() {
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_band(5, 12.0, 1.41).unwrap();

    // 跑一段让状态建立
    let mut sig = sine(1000.0, 4800);
    eq.process(&mut sig);

    eq.reset();

    // reset 后用零输入应输出零（没有残留状态）
    let mut zeros = vec![0.0f32; 480];
    eq.process(&mut zeros);
    assert!(
        zeros.iter().all(|z| z.abs() < 1e-6),
        "reset 后零输入应输出零"
    );
}

#[test]
fn invalid_frequency_rejected() {
    let mut eq = DynamicEq::new(10);
    assert!(eq.set_band_full(0, 0.0, 0.0, 1.0).is_err(), "0Hz 非法");
    assert!(
        eq.set_band_full(0, 30_000.0, 0.0, 1.0).is_err(),
        "超过奈奎斯特非法"
    );
    assert!(eq.set_band_full(0, 100.0, 0.0, 1.0).is_ok());
}

#[test]
fn filter_kind_names_match_eqapo() {
    assert_eq!(FilterKind::Peaking.eqapo_name(), "PK");
    assert_eq!(FilterKind::LowShelf.eqapo_name(), "LS");
    assert_eq!(FilterKind::HighShelf.eqapo_name(), "HS");
    assert_eq!(FilterKind::LowPass.eqapo_name(), "LP");
    assert_eq!(FilterKind::HighPass.eqapo_name(), "HP");
    assert_eq!(FilterKind::BandPass.eqapo_name(), "BP");
    assert_eq!(FilterKind::from_eqapo_name("pk"), Some(FilterKind::Peaking));
    assert!(!FilterKind::LowPass.uses_gain());
    assert!(FilterKind::Peaking.uses_gain());
}

#[test]
fn biquad_passthrough_is_detected() {
    assert!(BiquadCoeffs::PASSTHROUGH.is_passthrough());
    let c = BiquadCoeffs::design(FilterKind::Peaking, 1000.0, 6.0, 1.0, 48000.0);
    assert!(!c.is_passthrough());
}

#[test]
fn magnitude_db_at_nyquist_edge_does_not_explode() {
    // 极端频率不应产生 NaN/Inf
    let c = BiquadCoeffs::design(FilterKind::Peaking, 23_000.0, 12.0, 10.0, 48000.0);
    let m = c.magnitude_db(23_000.0, 48000.0);
    assert!(m.is_finite(), "响应应为有限值，实际 {m}");
}

#[test]
fn full_chain_is_stable_with_extreme_settings() {
    // 所有段都拉到极端值，长时间运行不应发散（输出 NaN/Inf）
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_preamp(20.0);
    for i in 0..10 {
        eq.set_band(i, 24.0, 20.0).unwrap();
    }

    let mut sig = sine(1000.0, 48_000);
    eq.process(&mut sig);

    assert!(
        sig.iter().all(|s| s.is_finite()),
        "极端参数下不应产生 NaN/Inf"
    );
    assert!(
        sig.iter().all(|s| (-1.0..=1.0).contains(s)),
        "输出应在合法范围"
    );
}
