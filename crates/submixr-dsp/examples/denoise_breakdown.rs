//! 降噪封装的性能分解：纯模型推理 vs 封装开销。
//!
//! 用于回答一个具体问题：**为什么我封装的 `process()` 比参考原型的
//! `process_frame()` 慢约 2 倍？**
//!
//! 跑法：
//! ```powershell
//! cargo run --release -p submixr-dsp --example denoise_breakdown
//! ```

use std::time::Instant;

use submixr_dsp::denoise::NoiseSuppressor;
use submixr_dsp::DENOISE_FRAME_SIZE;

const ITERS: usize = 5000;

fn main() {
    let frame = DENOISE_FRAME_SIZE;

    // 造一段典型的麦克风信号（正弦 + 噪声，i16 量级）
    let input_i16: Vec<i16> = (0..frame)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let tone = (t * std::f32::consts::TAU * 220.0).sin() * 6000.0;
            let noise = (((i as u32).wrapping_mul(1_103_515_245).wrapping_add(12_345) >> 8)
                as f32
                / 16_777_216.0
                * 2.0
                - 1.0)
                * 800.0;
            (tone + noise) as i16
        })
        .collect();
    let input_f32: Vec<f32> = input_i16.iter().map(|v| *v as f32).collect();

    println!("=== 降噪封装性能分解 ===");
    println!("帧长 {frame} samples，迭代 {ITERS} 次");
    println!();

    // ---- A: 纯 nnnoiseless::process_frame（参考原型的做法）----
    let mut state = nnnoiseless::DenoiseState::new();
    let mut out = vec![0f32; frame];
    for _ in 0..50 {
        std::hint::black_box(state.process_frame(&mut out, &input_f32));
    }
    let t = Instant::now();
    for _ in 0..ITERS {
        std::hint::black_box(state.process_frame(&mut out, &input_f32));
    }
    let pure_us = t.elapsed().as_secs_f64() * 1e6 / ITERS as f64;
    println!("A) 纯 process_frame            : {pure_us:>7.1} µs/帧");

    // ---- B: 加上 i16→f32 转换 ----
    let t = Instant::now();
    let mut conv_buf = vec![0f32; frame];
    for _ in 0..ITERS {
        for (d, s) in conv_buf.iter_mut().zip(input_i16.iter()) {
            *d = *s as f32;
        }
        std::hint::black_box(&conv_buf);
    }
    let conv_us = t.elapsed().as_secs_f64() * 1e6 / ITERS as f64;
    println!("B) i16→f32 转换（480 次）      : {conv_us:>7.1} µs/帧");

    // ---- C: 加上干湿混合 + 饱和钳位 ----
    let dry = input_i16.clone();
    let t = Instant::now();
    let mut mixed = vec![0i16; frame];
    for _ in 0..ITERS {
        let wet = 1.0f32;
        let dry_gain = 0.0f32;
        for (o, (d, w)) in mixed.iter_mut().zip(dry.iter().zip(out.iter())) {
            let m = *d as f32 * dry_gain + *w * wet;
            *o = m.clamp(-32_768.0, 32_767.0) as i16;
        }
        std::hint::black_box(&mixed);
    }
    let mix_us = t.elapsed().as_secs_f64() * 1e6 / ITERS as f64;
    println!("C) 干湿混合 + 钳位（480 次）   : {mix_us:>7.1} µs/帧");

    // ---- D: 我的完整封装 ----
    let mut ns = NoiseSuppressor::new(100);
    let mut work = input_i16.clone();
    for _ in 0..50 {
        ns.process(&mut work).expect("ok");
    }
    let t = Instant::now();
    for _ in 0..ITERS {
        ns.process(&mut work).expect("ok");
        // 保持输入恒定（否则素材会漂移）
        work.copy_from_slice(&input_i16);
    }
    let full_us = t.elapsed().as_secs_f64() * 1e6 / ITERS as f64;
    println!("D) NoiseSuppressor::process      : {full_us:>7.1} µs/帧");
    println!();

    println!("--- 分解 ---");
    println!("纯模型推理占比     : {:.1}%", pure_us / full_us * 100.0);
    println!("封装净开销         : {:.1} µs（{:.1}%）", full_us - pure_us, (full_us - pure_us) / full_us * 100.0);
    println!("理论开销（B+C）    : {:.1} µs", conv_us + mix_us);
    println!();

    // ---- E: 关闭 LTO 相关因素 —— 对比 process_frame 是否被内联影响 ----
    println!("--- 关键观察 ---");
    println!("参考原型实测 69.8 µs，本封装 {full_us:.1} µs");
    println!("若 A 接近 70 µs 而 D 明显更高，差异来自封装（拷贝/转换/混合）。");
    println!("若 A 本身就接近 140 µs，差异来自编译选项或运行环境差异。");
}
