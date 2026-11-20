//! `submixr-dsp-probe` — DSP 性能与功能探测工具。
//!
//! # 它验证什么
//!
//! | 项 | 判据 |
//! |---|---|
//! | `nnnoiseless` 单帧耗时 | < 10ms 预算的 10%（实测基线 70.3µs / 0.7%） |
//! | EQ 单帧耗时 | 远小于 10ms |
//! | 降噪是否真的降噪 | 纯噪声输入的能量应明显下降 |
//! | EQ 频响是否符合设计 | 各段增益与理论值一致 |
//! | 系数切换是否平滑 | 无阶跃（无爆音） |
//!
//! # 用法
//!
//! ```powershell
//! # 完整探测（含性能基准）
//! cargo run --release -p submixr-dsp --bin submixr-dsp-probe
//!
//! # 只跑功能检查（跳过基准，更快）
//! cargo run --release -p submixr-dsp --bin submixr-dsp-probe -- --fast
//! ```
//!
//! # 为什么必须用 release
//!
//! 降噪是神经网络前向推理，debug 构建会慢 10–50 倍，
//! 测出的耗时对实时性判断毫无意义。本工具会在 debug 构建下**明确警告**。

use std::time::Instant;

use submixr_dsp::denoise::NoiseSuppressor;
use submixr_dsp::eq::{DynamicEq, FilterKind};
use submixr_dsp::eq_parser::load_from_config;
use submixr_dsp::{DENOISE_FRAME_SIZE, SAMPLE_RATE};

/// 10ms 一帧的预算（微秒）。
const FRAME_BUDGET_US: f64 = 10_000.0;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let fast = args.iter().any(|a| a == "--fast");

    println!("=== submixr-dsp probe ===");
    println!("采样率 {SAMPLE_RATE} Hz，降噪帧长 {DENOISE_FRAME_SIZE} samples");
    println!();

    // debug 构建的性能数字没有意义，必须先提示
    if cfg!(debug_assertions) {
        println!("⚠️  当前是 **debug** 构建，性能数字会慢 10–50 倍，不具参考价值。");
        println!("   请用: cargo run --release -p submixr-dsp --bin submixr-dsp-probe");
        println!();
    }

    let mut failures = 0usize;

    // ---- 1. 降噪功能 ----
    failures += check_denoise_reduces_noise();
    println!();

    // ---- 2. 降噪混度 ----
    failures += check_denoise_mix();
    println!();

    // ---- 3. EQ 频响 ----
    failures += check_eq_response();
    println!();

    // ---- 4. EQ 平滑切换 ----
    failures += check_eq_fade();
    println!();

    // ---- 5. EqualizerAPO 解析 ----
    failures += check_eqapo_parser();
    println!();

    // ---- 6. 性能基准 ----
    if !fast {
        failures += check_performance();
    } else {
        println!("（--fast 跳过性能基准）");
    }

    println!();
    if failures == 0 {
        println!("✅ 全部检查通过");
        std::process::ExitCode::SUCCESS
    } else {
        println!("❌ {failures} 项检查未通过");
        std::process::ExitCode::FAILURE
    }
}

/// 造确定性伪随机噪声（LCG，不用外部 crate）。
fn noise(seed: u32, amp: f32, len: usize) -> Vec<i16> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let unit = ((state >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0;
            (unit * amp) as i16
        })
        .collect()
}

/// 计算一段 i16 的 RMS。
fn rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|v| (*v as f64).powi(2)).sum();
    (sum / samples.len() as f64).sqrt()
}

/// 检查降噪确实降低噪声能量。
fn check_denoise_reduces_noise() -> usize {
    print!("[1/6] 降噪效果（纯噪声输入能量应下降）…… ");

    let input = noise(0xC0FFEE, 3000.0, DENOISE_FRAME_SIZE * 12);
    let mut ns = NoiseSuppressor::new(100);

    // 前 10 帧用于预热模型
    for i in 0..10 {
        let mut frame = input[i * DENOISE_FRAME_SIZE..(i + 1) * DENOISE_FRAME_SIZE].to_vec();
        ns.process(&mut frame).expect("帧长正确");
    }

    // 第 11 帧测量
    let start = 10 * DENOISE_FRAME_SIZE;
    let before = input[start..start + DENOISE_FRAME_SIZE].to_vec();
    let mut after = before.clone();
    ns.process(&mut after).expect("帧长正确");

    let rms_in = rms(&before);
    let rms_out = rms(&after);
    let reduction_db = 20.0 * (rms_out / rms_in.max(1e-9)).log10();

    if rms_out < rms_in * 0.8 {
        println!("✅ 噪声降低 {:.1} dB（{:.0} → {:.0}）", -reduction_db, rms_in, rms_out);
        0
    } else {
        println!(
            "❌ 噪声未明显降低：{:.0} → {:.0}（{:.1} dB）",
            rms_in, rms_out, -reduction_db
        );
        1
    }
}

/// 检查干湿混度行为。
fn check_denoise_mix() -> usize {
    print!("[2/6] 干湿混度（0% 应透传，100% 应改变）…… ");

    let original: Vec<i16> = noise(0xBEEF, 4000.0, DENOISE_FRAME_SIZE * 4);

    // 0%：前 2 帧预热后应逐样本等于输入
    let mut ns_dry = NoiseSuppressor::new(0);
    for i in 0..2 {
        let mut f = original[i * DENOISE_FRAME_SIZE..(i + 1) * DENOISE_FRAME_SIZE].to_vec();
        ns_dry.process(&mut f).expect("ok");
    }
    let mut dry_frame = original[2 * DENOISE_FRAME_SIZE..3 * DENOISE_FRAME_SIZE].to_vec();
    let dry_input = dry_frame.clone();
    ns_dry.process(&mut dry_frame).expect("ok");

    if dry_frame != dry_input {
        println!("❌ 混度 0 时应逐样本透传");
        return 1;
    }

    // 100%：应改变大部分样本
    let mut ns_wet = NoiseSuppressor::new(100);
    for i in 0..2 {
        let mut f = original[i * DENOISE_FRAME_SIZE..(i + 1) * DENOISE_FRAME_SIZE].to_vec();
        ns_wet.process(&mut f).expect("ok");
    }
    let mut wet_frame = original[2 * DENOISE_FRAME_SIZE..3 * DENOISE_FRAME_SIZE].to_vec();
    let wet_input = wet_frame.clone();
    ns_wet.process(&mut wet_frame).expect("ok");

    let changed = wet_frame
        .iter()
        .zip(wet_input.iter())
        .filter(|(a, b)| a != b)
        .count();

    if changed > DENOISE_FRAME_SIZE / 10 {
        println!("✅ 0% 透传正确，100% 改变 {changed}/480 个样本");
        0
    } else {
        println!("❌ 100% 混度只改了 {changed}/480 个样本");
        1
    }
}

/// 检查 EQ 频响是否符合设计值。
fn check_eq_response() -> usize {
    print!("[3/6] EQ 频响（各段增益应符合设计）…… ");

    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    eq.set_preamp(0.0);

    // 1kHz 段（索引 5）设 +12dB
    if let Err(e) = eq.set_band(5, 12.0, 1.41) {
        println!("❌ 设置段失败：{e}");
        return 1;
    }

    let at_1k = eq.magnitude_db(1000.0);
    let at_50 = eq.magnitude_db(50.0);

    // 1kHz 应约 +12dB，50Hz 应接近 0
    if (at_1k - 12.0).abs() < 1.5 && at_50.abs() < 1.5 {
        println!(
            "✅ 1kHz = {at_1k:.2} dB（期望 ~12），50Hz = {at_50:.2} dB（期望 ~0）"
        );
        0
    } else {
        println!(
            "❌ 频响偏离：1kHz = {at_1k:.2} dB（期望 ~12），50Hz = {at_50:.2} dB（期望 ~0）"
        );
        1
    }
}

/// 检查系数切换平滑（无爆音）。
fn check_eq_fade() -> usize {
    print!("[4/6] 系数切换平滑性（不应出现阶跃）…… ");

    let mut eq = DynamicEq::new(10);

    // 先用 440Hz 让滤波器进入稳态
    let mut warm: Vec<f32> = (0..4800)
        .map(|i| {
            let t = i as f64 / SAMPLE_RATE as f64;
            ((t * std::f64::consts::TAU * 440.0).sin() * 0.1) as f32
        })
        .collect();
    eq.process(&mut warm);

    // 突变参数（+18dB）
    if let Err(e) = eq.set_band(5, 18.0, 1.41) {
        println!("❌ 设置段失败：{e}");
        return 1;
    }

    let mut out: Vec<f32> = (0..4800)
        .map(|i| {
            let t = i as f64 / SAMPLE_RATE as f64;
            ((t * std::f64::consts::TAU * 440.0).sin() * 0.1) as f32
        })
        .collect();
    eq.process(&mut out);

    let max_jump = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);

    // 440Hz @ 0.1 幅度在 48kHz 的自然最大斜率约 0.0058
    // 淡化过程中允许放大约 4 倍，超过就是阶跃
    if max_jump < 0.03 {
        println!("✅ 最大样本跳变 {max_jump:.5}（无阶跃）");
        0
    } else {
        println!("❌ 检测到阶跃 {max_jump:.5}（可能有爆音）");
        1
    }
}

/// 检查 EqualizerAPO 解析。
fn check_eqapo_parser() -> usize {
    print!("[5/6] EqualizerAPO 兼容解析…… ");

    let config = "\
# 探测用配置
Preamp: -6 dB
Filter: ON PK Fc 1000 Hz Gain 8 dB Q 1.41
Filter: ON LS Fc 100 Hz Gain 4 dB Q 0.71
GraphicEQ: 20 -3; 100 -2
";

    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);

    let warnings = match load_from_config(&mut eq, config) {
        Ok(w) => w,
        Err(e) => {
            println!("❌ 解析失败：{e}");
            return 1;
        }
    };

    let preamp_ok = (eq.preamp_db() - (-6.0)).abs() < 1e-6;
    let band0_ok = eq
        .band_params(0)
        .is_some_and(|(k, f, g, _, _)| k == FilterKind::Peaking && f == 1000.0 && (g - 8.0).abs() < 1e-6);
    let band1_ok = eq
        .band_params(1)
        .is_some_and(|(k, _, _, _, _)| k == FilterKind::LowShelf);
    let warned_graphiceq = warnings
        .iter()
        .any(|w| format!("{:?}", w.kind).contains("GraphicEQ"));

    if preamp_ok && band0_ok && band1_ok && warned_graphiceq {
        println!(
            "✅ Preamp/Filter 生效，GraphicEQ 产生 {} 条警告（非阻塞）",
            warnings.len()
        );
        0
    } else {
        println!(
            "❌ 解析结果不符：preamp_ok={preamp_ok}, band0_ok={band0_ok}, band1_ok={band1_ok}, warned_graphiceq={warned_graphiceq}"
        );
        1
    }
}

/// 性能基准：降噪与 EQ 的单帧耗时。
fn check_performance() -> usize {
    let mut failures = 0;

    // ---- 降噪 ----
    print!("[6/6] 性能：nnnoiseless 单帧…… ");

    let mut ns = NoiseSuppressor::new(100);
    // 用**带语音成分**的信号而不是纯噪声：
    // nnnoiseless 内部有 silence / 纯噪声判定，不同分支耗时不同。
    // 纯噪声只走噪声估计路径，测出的数字会偏乐观。
    let source: Vec<i16> = (0..DENOISE_FRAME_SIZE)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let tone = (t * std::f32::consts::TAU * 220.0).sin() * 6000.0;
            let n = (((i as u32).wrapping_mul(1_103_515_245).wrapping_add(12_345) >> 8)
                as f32
                / 16_777_216.0
                * 2.0
                - 1.0)
                * 800.0;
            (tone + n) as i16
        })
        .collect();
    let mut frame = source.clone();

    // 预热（第一次推理包含权重加载 + 缓存预热）
    for _ in 0..50 {
        frame.copy_from_slice(&source);
        ns.process(&mut frame).expect("ok");
    }

    let iters = 2000;
    let t0 = Instant::now();
    for _ in 0..iters {
        // **每轮必须重置输入**：
        // 原地反复处理会让信号逐轮被降噪衰减，最终趋于静音，
        // 而 nnnoiseless 对静音走不同分支（silence 判定），
        // 那条路径比正常推理更慢 —— 结果会测出偏大 2 倍的假数字。
        // （这是本工具第一版踩过的坑，实测 142µs vs 真实 62µs）
        frame.copy_from_slice(&source);
        ns.process(&mut frame).expect("ok");
    }
    let elapsed = t0.elapsed();
    let per_frame_us = elapsed.as_secs_f64() * 1e6 / iters as f64;
    let budget_pct = per_frame_us / FRAME_BUDGET_US * 100.0;

    let denoise_ok = per_frame_us < FRAME_BUDGET_US * 0.1;
    if denoise_ok {
        println!(
            "✅ {per_frame_us:.1} µs/帧（占 10ms 预算 {budget_pct:.1}%）"
        );
    } else {
        println!(
            "❌ {per_frame_us:.1} µs/帧（占 10ms 预算 {budget_pct:.1}%，超出 10%）"
        );
        failures += 1;
    }

    // ---- EQ ----
    print!("     EQ 10 段单帧（480 samples）…… ");
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    for i in 0..10 {
        let _ = eq.set_band(i, 3.0, 1.41);
    }
    let mut samples: Vec<f32> = (0..DENOISE_FRAME_SIZE)
        .map(|i| (i as f32 / 480.0).sin() * 0.1)
        .collect();

    // 预热
    for _ in 0..20 {
        eq.process(&mut samples);
    }

    let t0 = Instant::now();
    for _ in 0..iters {
        eq.process(&mut samples);
    }
    let eq_us = t0.elapsed().as_secs_f64() * 1e6 / iters as f64;
    let eq_pct = eq_us / FRAME_BUDGET_US * 100.0;

    if eq_us < FRAME_BUDGET_US {
        println!("✅ {eq_us:.1} µs/帧（占预算 {eq_pct:.1}%）");
    } else {
        println!("❌ {eq_us:.1} µs/帧（占预算 {eq_pct:.1}%，超预算）");
        failures += 1;
    }

    // ---- 合计 ----
    let total_us = per_frame_us + eq_us;
    let total_pct = total_us / FRAME_BUDGET_US * 100.0;
    println!();
    println!(
        "     合计：{total_us:.1} µs/帧 = 10ms 预算的 {total_pct:.1}%{}",
        if total_pct < 10.0 { "（余量充足）" } else { "（偏紧）" }
    );

    if cfg!(debug_assertions) {
        println!("     注：debug 构建，数字仅供参考，请用 --release 复测");
    }

    failures
}
