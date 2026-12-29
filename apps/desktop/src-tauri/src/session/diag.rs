//! 命令行调试诊断与基准测试输出（`--dump-sessions`、`--dump-meters`、`--bench-meter`）。

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::actor::spawn;
use super::dto::METER_TICK_MS;
use super::manager::SessionManager;

/// `--dump-sessions` 输出当前枚举的活跃/宽限期音频会话快照。
pub fn dump_sessions() -> String {
    let h = spawn();
    std::thread::sleep(Duration::from_millis(600));
    let s = h.snapshot();
    let mut out = String::new();
    out.push_str(&format!("[枚举耗时 {} us]\n", s.last_refresh_us));
    if !s.ok {
        out.push_str(&format!(
            "<枚举失败：{}>\n",
            s.error.unwrap_or_default()
        ));
        return out;
    }
    if s.apps.is_empty() {
        out.push_str("<无会话>\n");
    }
    for a in &s.apps {
        out.push_str(&format!(
            "{:<28} vol={:>3.0}% muted={:<5} sessions={} state={:?}\n",
            a.exe_name,
            a.volume * 100.0,
            a.muted,
            a.session_count,
            a.state
        ));
    }
    out
}

/// 采样物理端点与各会话电平并生成验证报告（默认 5s = 约 100 帧）。
pub fn dump_meters(secs: u64) -> String {
    let h = spawn();
    std::thread::sleep(Duration::from_millis(800));

    let frames = secs.clamp(1, 60) * 1000 / METER_TICK_MS;
    let mut out_max: f32 = 0.0;
    let mut mic_max: f32 = 0.0;
    let mut out_sum = 0.0f64;
    let mut mic_sum = 0.0f64;
    let mut out_nonzero = 0u32;
    let mut mic_nonzero = 0u32;

    let mut per: HashMap<u32, (f32, f64, u32, u32)> = HashMap::new();
    let mut tick_cost_us: u64 = 0;
    let mut applied = 0u32;
    let mut trace: Vec<f32> = Vec::with_capacity(40);

    for _ in 0..frames {
        let t0 = Instant::now();
        h.meter_tick();
        std::thread::sleep(Duration::from_millis(METER_TICK_MS));
        let m = h.meters();
        tick_cost_us += t0.elapsed().as_micros() as u64;
        applied += 1;
        if trace.len() < 40 {
            trace.push(m.output_peak);
        }

        out_max = out_max.max(m.output_peak);
        mic_max = mic_max.max(m.mic_peak);
        out_sum += m.output_peak as f64;
        mic_sum += m.mic_peak as f64;
        if m.output_peak > 0.001 {
            out_nonzero += 1;
        }
        if m.mic_peak > 0.001 {
            mic_nonzero += 1;
        }
        for (hash, peak) in m.sessions {
            let e = per.entry(hash).or_insert((0.0, 0.0, 0, 0));
            e.0 = e.0.max(peak);
            e.1 += peak as f64;
            if peak > 0.001 {
                e.2 += 1;
            }
            e.3 += 1;
        }
    }

    let mut s = String::new();
    s.push_str(&format!(
        "[电平采样] {} 帧（约 {}s）\n",
        applied,
        u64::from(applied) * METER_TICK_MS / 1000
    ));
    s.push_str(&format!(
        "  单帧轮询周期均值（含等待） = {:.0} us\n",
        tick_cost_us as f64 / applied.max(1) as f64
    ));

    let snap = h.snapshot();
    if let Some(e) = &snap.meter_error {
        s.push_str(&format!("  [WARN] meter 接口建立失败：{e}\n"));
    }

    let fmt_ch = |name: &str, mx: f32, sum: f64, nz: u32| {
        let avg = sum / applied.max(1) as f64;
        let pct = nz as f64 * 100.0 / applied.max(1) as f64;
        format!(
            "  {name:<11} max={mx:.4} avg={avg:.4} 非零帧={nz}/{applied}（{pct:.1}%）{}\n",
            if mx > 0.001 { " [有声音]" } else { "（静音）" }
        )
    };
    s.push_str(&fmt_ch("输出端点", out_max, out_sum, out_nonzero));
    s.push_str(&fmt_ch("麦克风端点", mic_max, mic_sum, mic_nonzero));

    if !trace.is_empty() {
        let uniq = trace
            .iter()
            .map(|v| (*v * 1000.0).round() as i64)
            .collect::<HashSet<_>>()
            .len();
        s.push_str(&format!(
            "\n输出端点前 {} 帧轨迹（不同取值 {} 个{}）：\n  ",
            trace.len(),
            uniq,
            if uniq > 3 { "，[OK] 在动" } else { "，[WARN] 疑似不动" }
        ));
        for v in trace.iter().take(40) {
            s.push_str(&format!("{:.2} ", v));
        }
        s.push('\n');
    }

    let max_of_per = per.values().any(|v| v.0 > 0.001);

    if per.is_empty() {
        s.push_str("  <无活跃会话>\n");
    } else {
        s.push_str("\n各会话（按 exe 聚合）峰值：\n");
        let mut rows: Vec<_> = per.into_iter().collect();
        rows.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        for (hash, (mx, sum, nz, n)) in rows {
            let name = snap
                .apps
                .iter()
                .find(|a| a.primary_hash == hash)
                .map(|a| a.exe_name.clone())
                .unwrap_or_else(|| format!("0x{hash:08X}"));
            let avg = sum / n.max(1) as f64;
            s.push_str(&format!(
                "  {name:<26} max={mx:.4} avg={avg:.4} 非零帧={nz}/{n} {}\n",
                if mx > 0.001 { " [有声音]" } else { "" }
            ));
        }
    }

    let any = out_max > 0.001 || mic_max > 0.001 || max_of_per;
    s.push_str(&format!(
        "\n[结论] {}\n",
        if any {
            "[OK] 采到了非零峰值（电平采集通路已打通）"
        } else {
            "[FAIL] 全程零峰值 —— 要么系统真的在静音，要么 meter 接口不可用"
        }
    ));
    s
}

/// 基准测试：直接测量热路径 `sample_meters`（不含 sleep）与全量枚举的耗时差异。
pub fn bench_meter(iterations: u32) -> String {
    let mut mgr = SessionManager::new();
    if let Some(e) = &mgr.refresh_error {
        return format!("[bench] [FAIL] 会话枚举失败：{e}\n");
    }
    let iterations = iterations.max(1);

    let mut sample = super::dto::MeterSample::default();
    mgr.refresh_endpoint_meters();
    mgr.sample_meters(&mut sample);

    let t0 = Instant::now();
    for _ in 0..iterations {
        mgr.sample_meters(std::hint::black_box(&mut sample));
    }
    let sample_us = t0.elapsed().as_micros() as f64 / iterations as f64;
    let refresh_us = mgr.last_refresh_us as f64;

    let mut s = String::new();
    s.push_str(&format!("[bench] 迭代 {iterations} 次\n"));
    s.push_str(&format!("  会话数（Live）= {}\n", mgr.live.len()));
    s.push_str(&format!("  sample_meters = {sample_us:.3} us/帧（热路径，无枚举）\n"));
    s.push_str(&format!(
        "  全量枚举 refresh = {refresh_us:.1} us（禁止每帧执行的操作）\n"
    ));
    if sample_us > 0.0 && refresh_us > 0.0 {
        s.push_str(&format!(
            "  倍数 = {:.1}x\n",
            refresh_us / sample_us
        ));
    }
    let hz = 1000.0 / METER_TICK_MS as f64;
    let per_sec = sample_us * hz;
    let cpu_pct = per_sec / 10_000.0;
    s.push_str(&format!(
        "  {hz:.0}Hz 折算 = {:.0} us/s = 单核 {cpu_pct:.4}%\n",
        per_sec
    ));
    s.push_str(&format!(
        "  对照 60Hz 折算 = 单核 {:.4}%\n",
        sample_us * 60.0 / 10_000.0
    ));
    s
}
