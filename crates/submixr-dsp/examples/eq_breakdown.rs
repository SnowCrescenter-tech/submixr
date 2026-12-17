//! 十段麦克风均衡器在不同有效段数下的单帧耗时。
//! 运行命令为 `cargo run --release -p submixr-dsp --example eq_breakdown`。

use std::hint::black_box;
use std::time::Instant;

use submixr_dsp::eq::{DynamicEq, DEFAULT_BANDS};
use submixr_dsp::{DspError, DENOISE_FRAME_SIZE};

fn main() -> Result<(), DspError> {
    let input: [i16; DENOISE_FRAME_SIZE] =
        std::array::from_fn(|i| (i as f32 * 0.2).sin().mul_add(3000.0, 500.0) as i16);
    for count in [0, 1, 3, DEFAULT_BANDS] {
        let mut eq = DynamicEq::default();
        for i in 0..DEFAULT_BANDS {
            eq.set_band(i, if i < count { 3.0 } else { 0.0 }, 1.0)?;
        }

        let mut times = [0; 5];
        for time in &mut times {
            let start = Instant::now();
            for _ in 0..5000 {
                // 每帧恢复同一输入，避免处理后的信号反复放大直至削波。
                let mut frame = input;
                black_box(&mut eq).process_i16(black_box(&mut frame));
                black_box(frame);
            }
            *time = start.elapsed().as_nanos() / 5000;
        }
        times.sort_unstable();
        println!("{count} 段有效，单帧平均耗时的中位数为 {} 纳秒", times[2]);
    }
    Ok(())
}
