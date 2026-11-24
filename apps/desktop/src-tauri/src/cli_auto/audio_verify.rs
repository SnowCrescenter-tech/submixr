//! 音频会话、电平采样、正弦测试音、设备事件与麦克风/数据面真机验收 CLI 模式。

use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::Manager;

use crate::routing_coordinator::apply_dsp_to_engine;
use crate::runtime_util::lock_unpoison;
use crate::state::AppState;
use crate::{audio_engine, policy, session};

use super::{arg_value, parse_arg_u32, parse_arg_u64};

pub(super) fn handle(h: &tauri::AppHandle, mode: &str) -> bool {
    let st = h.state::<Arc<AppState>>();
    match mode {
        "peaks" => {
            let secs = parse_arg_u64("--secs", 5);
            match policy::monitor_endpoint_peaks(secs) {
                Ok(s) => eprintln!("{s}"),
                Err(e) => eprintln!("[peaks] ❌ {e}"),
            }
            true
        }
        "dump-meters" => {
            let secs = parse_arg_u64("--secs", 3);
            eprintln!("{}", session::dump_meters(secs));
            true
        }
        "bench-meter" => {
            let iters = parse_arg_u32("--iters", 2000);
            eprintln!("{}", session::bench_meter(iters));
            true
        }
        "volume-test" => {
            run_volume_test();
            true
        }
        "list-endpoint-ids" => {
            match submixr_audio::PhysicalEndpoint::enumerate() {
                Ok(eps) => {
                    eprintln!("[ids] 共 {} 个渲染端点", eps.len());
                    for (i, e) in eps.iter().take(4).enumerate() {
                        eprintln!("[ids] {i}: {}", e.device.endpoint_id);
                        eprintln!(
                            "[ids]     name={} render={}",
                            e.device.friendly_name, e.device.is_render
                        );
                    }
                }
                Err(e) => eprintln!("[ids] ❌ {e}"),
            }
            true
        }
        "tone" => {
            run_tone(&st);
            true
        }
        "device-events" => {
            run_device_events(&st);
            true
        }
        "mic-chain" => {
            run_mic_chain(&st);
            true
        }
        "audio-targets" => {
            run_audio_targets(&st);
            true
        }
        "audio-engine" => {
            run_audio_engine(h, &st);
            true
        }
        _ => false,
    }
}

fn run_volume_test() {
    let snap = session::spawn();
    std::thread::sleep(Duration::from_millis(1500));
    let s0 = snap.snapshot();
    eprintln!("[vol] 初始活跃应用数 = {}", s0.apps.len());
    for a in &s0.apps {
        eprintln!(
            "[vol]   {} hash=0x{:08X} vol={:.0}% muted={} sessions={}",
            a.exe_name,
            a.primary_hash,
            a.volume * 100.0,
            a.muted,
            a.session_count
        );
    }
    if s0.apps.is_empty() {
        eprintln!("[vol] ❌ 无活跃会话，无法测试（请先让应用发声）");
        return;
    }
    let hashes: Vec<(u32, String)> = s0
        .apps
        .iter()
        .map(|a| (a.primary_hash, a.exe_name.clone()))
        .collect();
    eprintln!("[vol] 将对 {} 个应用依次控音", hashes.len());

    for target in [0.3f32, 0.7, 0.15] {
        eprintln!("[vol] ---- 目标音量 {:.0}% ----", target * 100.0);
        let t0 = Instant::now();
        for (h, _) in &hashes {
            snap.set_volume(*h, target);
        }
        std::thread::sleep(Duration::from_millis(250));
        let s1 = snap.snapshot();
        let mut all_ok = true;
        for a in &s1.apps {
            let d = (a.volume - target).abs();
            let ok = d < 0.05;
            if !ok {
                all_ok = false;
            }
            eprintln!(
                "[vol]   {} → {:.1}% 期望 {:.0}%  {}",
                a.exe_name,
                a.volume * 100.0,
                target * 100.0,
                if ok { "✅" } else { "❌" }
            );
        }
        eprintln!(
            "[vol] 全部符合 = {} 耗时={}ms",
            all_ok,
            t0.elapsed().as_millis()
        );
    }

    eprintln!("[vol] ---- 多会话独立控音测试 ----");
    let s_child = snap.snapshot();
    let mut total_children = 0usize;
    for app in &s_child.apps {
        eprintln!(
            "[vol] {} 有 {} 个子会话: {:?}",
            app.exe_name,
            app.child_hashes.len(),
            app.child_hashes
                .iter()
                .map(|h| format!("0x{h:08X}"))
                .collect::<Vec<_>>()
        );
        total_children += app.child_hashes.len();
    }
    if total_children >= 2 {
        let mut idx = 0;
        for app in &s_child.apps {
            for ch in &app.child_hashes {
                let v = match idx {
                    0 => 0.15f32,
                    1 => 0.45,
                    2 => 0.85,
                    _ => 0.55,
                };
                snap.set_volume(*ch, v);
                eprintln!("[vol]   child 0x{:08X} → {:.0}%", ch, v * 100.0);
                idx += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(400));
        let s_after = snap.snapshot();
        let mut readback_ok = 0;
        let mut readback_bad = 0;
        for app in &s_after.apps {
            for (n, v) in app.child_volumes.iter().enumerate() {
                eprintln!("[vol]   读回 child[{n}] = {:.0}%", v * 100.0);
                let expect = match n {
                    0 => 0.15f32,
                    1 => 0.45,
                    2 => 0.85,
                    _ => 0.55,
                };
                if (v - expect).abs() < 0.05 {
                    readback_ok += 1;
                } else {
                    readback_bad += 1;
                }
            }
            eprintln!(
                "[vol] 聚合行 {} vol={:.0}%（主会话）",
                app.exe_name,
                app.volume * 100.0
            );
        }
        eprintln!("[vol] 独立控音验证: 符合 {readback_ok} 个，不符 {readback_bad} 个");
        eprintln!(
            "[vol] 结论: {}",
            if readback_bad == 0 && readback_ok >= 2 {
                "✅ 子会话可独立控音"
            } else {
                "❌ 未达标"
            }
        );
    } else {
        eprintln!("[vol] 只有 {total_children} 个子会话，跳过独立控音测试");
    }

    eprintln!("[vol] ---- 静音测试 ----");
    for (h, _) in &hashes {
        snap.set_mute(*h, true);
    }
    std::thread::sleep(Duration::from_millis(250));
    let s2 = snap.snapshot();
    for a in &s2.apps {
        eprintln!(
            "[vol]   {} muted={} {}",
            a.exe_name,
            a.muted,
            if a.muted { "✅" } else { "❌" }
        );
    }
    for (h, _) in &hashes {
        snap.set_mute(*h, false);
    }
    std::thread::sleep(Duration::from_millis(200));
    let s3 = snap.snapshot();
    eprintln!("[vol] 取消静音后:");
    for a in &s3.apps {
        eprintln!(
            "[vol]   {} muted={} {}",
            a.exe_name,
            a.muted,
            if !a.muted { "✅" } else { "❌" }
        );
    }
}

fn run_tone(st: &Arc<AppState>) {
    let secs = parse_arg_u64("--secs", 5);
    let freq: f64 = arg_value("--freq").and_then(|v| v.parse().ok()).unwrap_or(440.0);
    let amp = parse_arg_u32("--amp", 25).min(100) as f64 / 100.0;
    let tremolo = std::env::args().any(|a| a == "--tremolo");

    eprintln!("[tone] === 内置测试音源 ===");
    eprintln!(
        "[tone] {freq}Hz {:.0}% 幅度 / {secs}s{}",
        amp * 100.0,
        if tremolo { " / 0.8Hz 颤音" } else { "" }
    );

    let Some(device) = st.audio_engine.source_device() else {
        eprintln!("[tone] ❌ 数据面未启动（音源未绑定），无法注入");
        std::thread::sleep(Duration::from_millis(300));
        return;
    };

    let format = submixr_audio::format::AudioFormat::cd_quality();
    let frame_bytes = format.frame_bytes().max(1);
    let chunk_frames = (format.sample_rate as usize / 100).max(1);
    let chunk_bytes = chunk_frames * frame_bytes;

    let before = st.audio_engine.status();
    eprintln!(
        "[tone] 注入前：read={} consumed={} buffered={}",
        before.source_bytes_read,
        before
            .branches
            .iter()
            .map(|b| b.consumed_bytes)
            .sum::<u64>(),
        before.source_buffered
    );

    let start = Instant::now();
    let deadline = start + Duration::from_secs(secs);
    let mut phase = 0f64;
    let phase_inc = 2.0 * std::f64::consts::PI * freq / format.sample_rate as f64;
    let mut written_total = 0u64;
    let mut dropped_total = 0u64;
    let mut buf = vec![0u8; chunk_bytes];

    while Instant::now() < deadline {
        let mut w = 0usize;
        for _ in 0..chunk_frames {
            let g = if tremolo {
                let t = start.elapsed().as_secs_f64();
                0.7 + 0.3 * (2.0 * std::f64::consts::PI * 0.8 * t).sin()
            } else {
                1.0
            };
            let v = (phase.sin() * amp * g * 32767.0 * 0.9) as i16;
            let bytes = v.to_le_bytes();
            buf[w..w + 2].copy_from_slice(&bytes);
            buf[w + 2..w + 4].copy_from_slice(&bytes);
            w += 4;
            phase += phase_inc;
            if phase > 2.0 * std::f64::consts::PI {
                phase -= 2.0 * std::f64::consts::PI;
            }
        }

        let n = match device.lock() {
            Ok(mut d) => d.write_playback(&buf),
            Err(p) => p.into_inner().write_playback(&buf),
        };
        if n == buf.len() {
            written_total += n as u64;
        } else {
            dropped_total += (buf.len() - n) as u64;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(300));

    let after = st.audio_engine.status();
    let consumed: u64 = after.branches.iter().map(|b| b.consumed_bytes).sum();
    eprintln!("\n[tone] === 注入结果 ===");
    eprintln!("[tone] 我方写入虚拟线缆：{written_total} 字节（丢弃 {dropped_total}）");
    eprintln!(
        "[tone] 引擎读到            ：{} 字节（注入前 {}，增量 {}）",
        after.source_bytes_read,
        before.source_bytes_read,
        after.source_bytes_read - before.source_bytes_read
    );
    eprintln!(
        "[tone] 渲染线程交出        ：{consumed} 字节（注入前 {}，增量 {}）",
        before.branches.iter().map(|b| b.consumed_bytes).sum::<u64>(),
        consumed - before.branches.iter().map(|b| b.consumed_bytes).sum::<u64>()
    );
    eprintln!("\n[tone] === 判定 ===");
    let read_delta = after.source_bytes_read - before.source_bytes_read;
    let consumed_delta = consumed - before.branches.iter().map(|b| b.consumed_bytes).sum::<u64>();
    if read_delta > 0 && consumed_delta > 0 {
        eprintln!(
            "[tone] ✅ 全链路通：我写 {written_total} → 引擎读 {read_delta} → 设备交出 {consumed_delta}"
        );
        eprintln!("[tone]    （字节级验证；声音是否正确需人耳/声学测量）");
    } else if read_delta > 0 {
        eprintln!("[tone] ⚠️ 引擎读到了但没交出去：检查物理设备是否被独占/掉线");
        eprintln!("[tone]    read Δ={read_delta} consumed Δ={consumed_delta}");
    } else {
        eprintln!("[tone] ❌ 引擎没读到数据：虚拟线缆播放口未激活（主机没在拉）");
    }
    std::thread::sleep(Duration::from_millis(300));
}

fn run_device_events(st: &Arc<AppState>) {
    let secs = parse_arg_u64("--secs", 30);

    eprintln!("[events] === 设备事件监听验证 ===");
    let started = st.audio_engine.start_device_events();
    eprintln!(
        "[events] 本次启动监听：{}",
        if started {
            "是（新注册）"
        } else {
            "否（已在跑或起不来）"
        }
    );

    let Some(seq0) = st.audio_engine.device_event_seq() else {
        eprintln!("[events] ❌ 监听未运行 —— 热插拔不会自动重连");
        eprintln!("[events]    多设备输出本身不受影响，可用 UI「重试」恢复");
        std::thread::sleep(Duration::from_millis(300));
        return;
    };
    eprintln!("[events] ✅ 监听已注册，起始序号 {seq0}");
    eprintln!("[events] 观测 {secs}s —— 现在请拔插任意音频设备（耳机/U 盘声卡）");
    eprintln!("[events] 预期：插拔后序号在**几十毫秒内**增长（不是等 30 秒轮询）");

    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut last = seq0;
    let mut changes = 0usize;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        let Some(now) = st.audio_engine.device_event_seq() else {
            break;
        };
        if now != last {
            changes += 1;
            let c = st.audio_engine.device_event_counters();
            eprintln!(
                "[events]   🔔 序号 {last} → {now}（第 {changes} 次变化）\n\
                 [events]      新增 {} / 状态 {} / 移除 {} / 默认 {}",
                c.map(|x| x.0).unwrap_or(0),
                c.map(|x| x.1).unwrap_or(0),
                c.map(|x| x.2).unwrap_or(0),
                c.map(|x| x.3).unwrap_or(0)
            );
            eprintln!("[events]      ↑ 这就是事件驱动：延迟 = 系统回调，无轮询");
            last = now;
        }
    }

    let Some(final_seq) = st.audio_engine.device_event_seq() else {
        return;
    };
    eprintln!("[events] === 判定 ===");
    if final_seq > seq0 {
        eprintln!(
            "[events] ✅ 监听到 {changes} 次设备变化（序号 {seq0} → {final_seq}）"
        );
    } else {
        eprintln!(
            "[events] 监听已注册但本次未观察到设备变化（序号仍为 {seq0}）。\n\
             [events]    这不代表监听失效 —— 只是 {secs}s 内没插拔设备。\n\
             [events]    要验证请重跑并在观测期内真的拔插一次。"
        );
    }
    std::thread::sleep(Duration::from_millis(300));
}

fn run_mic_chain(st: &Arc<AppState>) {
    let secs = parse_arg_u64("--secs", 5);
    let enable = std::env::args().any(|a| a == "--enable");

    if enable {
        {
            let mut s = lock_unpoison(&st.dsp);
            s.denoise_enabled = true;
            s.denoise_mix = 80;
        }
        apply_dsp_to_engine(st);
        eprintln!("[mic] 已开启降噪（mix=80），观测 {secs}s…");
    }

    for i in 0..40 {
        let m = st.audio_engine.mic_status();
        if m.running {
            eprintln!(
                "[mic] ✅ 链路已运行（等了 {:.1}s）：麦克风 {}",
                i as f64 * 0.25,
                if m.endpoint_id.is_empty() {
                    "<未知>"
                } else {
                    &m.endpoint_id
                }
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        let m = st.audio_engine.mic_status();
        eprintln!(
            "[mic]   running={} 捕获 {} 帧 / 降噪 {} 帧 / 写入 {} B / 丢弃 {}",
            m.running, m.captured_frames, m.denoise_frames, m.written_bytes, m.dropped_frames
        );
        if let Some(r) = &m.reason {
            eprintln!("[mic]   ⚠️ 原因：{r}");
        }
    }

    let m = st.audio_engine.mic_status();
    eprintln!("[mic] === 判定 ===");
    if m.running {
        let ok = m.captured_frames > 0;
        eprintln!(
            "[mic] 链路运行 ✅ / 捕获到音频 {}（{} 帧）",
            if ok { "✅" } else { "❌（无物理麦输入）" },
            m.captured_frames
        );
    } else {
        eprintln!(
            "[mic] 链路未运行 —— 这是**预期降级**（没有物理麦克风时）：{}",
            m.reason.as_deref().unwrap_or("原因未知")
        );
    }
    std::thread::sleep(Duration::from_millis(300));
}

fn run_audio_targets(st: &Arc<AppState>) {
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();

    let mut usable: Vec<usize> = Vec::new();
    eprintln!("[targets] === 可用输出设备（--set 用下面的序号）===");
    for (i, ep) in eps.iter().enumerate() {
        let name = ep.device.friendly_name.clone();
        let own = audio_engine::is_our_endpoint_name(&name);
        let convertible = audio_engine::format_is_directly_convertible(ep.mix_format);
        let tag = if own {
            "自有虚拟设备（不可选）"
        } else if !convertible {
            "格式不受支持（不可选）"
        } else {
            usable.push(i);
            "可选"
        };
        eprintln!("[targets]   [{i:>2}] {name}  —— {tag}  ({})", ep.mix_format);
    }
    eprintln!("[targets] 可选序号：{usable:?}");

    let Some(set_arg) = arg_value("--set") else {
        eprintln!("[targets] 未指定 --set，仅列出。用 --set 1,3 勾选。");
        std::thread::sleep(Duration::from_millis(300));
        return;
    };

    let want: Vec<usize> = set_arg
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect();
    let mut targets = Vec::new();
    let mut rejected: Vec<String> = Vec::new();
    for &i in &want {
        let Some(ep) = eps.get(i) else {
            rejected.push(format!("{i}（不存在）"));
            continue;
        };
        let name = ep.device.friendly_name.clone();
        if audio_engine::is_our_endpoint_name(&name) {
            rejected.push(format!("{i}({name})（自有虚拟设备，会自激振荡）"));
            continue;
        }
        if !audio_engine::format_is_directly_convertible(ep.mix_format) {
            rejected.push(format!("{i}({name})（格式不支持）"));
            continue;
        }
        targets.push(audio_engine::BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: name,
            format: ep.mix_format,
        });
    }

    for r in &rejected {
        eprintln!("[targets] ❌ 拒绝 {r}");
    }
    if targets.is_empty() {
        eprintln!("[targets] ❌ 没有可接的目标（全被拒绝）");
        std::thread::sleep(Duration::from_millis(300));
        return;
    }

    match audio_engine::save_targets(&targets) {
        Ok(()) => eprintln!(
            "[targets] ✅ 已落盘 {} 条 → {:?}",
            targets.len(),
            audio_engine::persist_path()
        ),
        Err(e) => eprintln!("[targets] ⚠️ 落盘失败：{e}"),
    }
    match st.audio_engine.set_targets(targets.clone()) {
        Ok(()) => {
            eprintln!("[targets] ✅ 已生效 {} 条分支", targets.len());
            for t in &targets {
                eprintln!("[targets]    · {}", t.label);
            }
        }
        Err(e) => eprintln!("[targets] ❌ 生效失败：{e}"),
    }
    std::thread::sleep(Duration::from_millis(600));
    let s = st.audio_engine.status();
    eprintln!(
        "[targets] 状态：{}/{} 就绪，失败 {}",
        s.ready_branches,
        s.branches.len(),
        s.failed_branches
    );
}

fn run_audio_engine(h: &tauri::AppHandle, st: &Arc<AppState>) {
    let secs = parse_arg_u64("--secs", 10);

    eprintln!("[audio] === P0-A 数据面真机验收 ===");

    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    let own = eps
        .iter()
        .filter(|e| audio_engine::is_our_endpoint_name(e.name()))
        .count();
    eprintln!(
        "[audio] 阶段1 渲染端点 {} 个（其中自有虚拟设备 {own} 个）",
        eps.len()
    );

    let mut started = false;
    for i in 0..120 {
        let stt = st.audio_engine.status();
        if stt.running && !stt.branches.is_empty() {
            eprintln!(
                "[audio] 阶段2 ✅ 引擎已启动（等了 {:.1}s）：{}/{} 条分支就绪，音源「{}」",
                i as f64 * 0.25,
                stt.ready_branches,
                stt.branches.len(),
                stt.source_label
            );
            eprintln!(
                "[audio]    默认目标依据：{}，排除自有虚拟设备 {} 个",
                stt.default_source, stt.excluded_own
            );
            for b in &stt.branches {
                eprintln!(
                    "[audio]    [{}] {}  state={} 默认推导={} 尝试{}次{}",
                    b.index,
                    b.label,
                    b.state,
                    b.is_default_derived,
                    b.attempts,
                    b.error
                        .as_ref()
                        .map(|e| format!(" 错误={e}"))
                        .unwrap_or_default()
                );
            }
            if let Some(n) = &stt.notice {
                eprintln!("[audio]    ⚠️ {n}");
            }
            started = true;
            break;
        }
        if let Some(r) = &stt.reason {
            if i == 0 {
                eprintln!("[audio] 阶段2 当前状态：{r}");
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if !started {
        let stt = st.audio_engine.status();
        eprintln!(
            "[audio] ❌ 阶段2 数据面未启动：{}",
            stt.reason.unwrap_or_else(|| "原因未知".into())
        );
        eprintln!("[audio] === 验收结束（未通过）===");
        std::thread::sleep(Duration::from_millis(300));
        return;
    }

    eprintln!(
        "[audio] 阶段3 观测 {secs}s：需要有用应用往「Submixr Virtual Audio 01」推数据"
    );
    eprintln!("[audio]        （在 Windows 声音里把播放器输出选成它，或运行 --tone）");
    let base = st.audio_engine.status();
    let base_read = base.source_bytes_read;
    let base_consumed: u64 = base.branches.iter().map(|b| b.consumed_bytes).sum();

    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut last_print = Instant::now();
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        if last_print.elapsed() >= Duration::from_secs(2) {
            last_print = Instant::now();
            let s = st.audio_engine.status();
            let consumed: u64 = s.branches.iter().map(|b| b.consumed_bytes).sum();
            let under: u64 = s.branches.iter().map(|b| b.underflows).sum();
            eprintln!(
                "[audio]   读源 {:>8} B  消耗 {:>8} B  音源积压 {:>6} B  活跃{}  下溢 {}  自有排除 {}",
                s.source_bytes_read,
                consumed,
                s.source_buffered,
                if s.source_active { "是" } else { "否" },
                under,
                s.excluded_own
            );
        }
    }

    let s = st.audio_engine.status();
    let read = s.source_bytes_read - base_read;
    let consumed: u64 = s.branches.iter().map(|b| b.consumed_bytes).sum();
    let consumed_delta = consumed - base_consumed;

    eprintln!();
    eprintln!("[audio] === 判定 ===");
    eprintln!(
        "[audio] 1. 引擎运行          : {}",
        if s.running { "✅" } else { "❌" }
    );
    eprintln!(
        "[audio] 2. 分支数 {}        : {}",
        s.branches.len(),
        if s.branches.is_empty() { "❌" } else { "✅" }
    );
    eprintln!(
        "[audio] 3. 播放环读到字节 {read} : {}",
        if read > 0 {
            "✅ 虚拟线缆→fanout 已通"
        } else {
            "⚠️ 0 —— 无应用向虚拟线缆推数据（环境限制，非链路故障）"
        }
    );
    eprintln!(
        "[audio] 4. 渲染线程交出 {consumed_delta} : {}",
        if consumed_delta > 0 {
            "✅ fanout→物理设备 已通"
        } else {
            "⚠️ 0 —— 同上，无音源时不会有数据"
        }
    );
    for b in &s.branches {
        eprintln!(
            "[audio]    [{}] {} 水{:.0}% 写{} 耗{} 下溢{} 上溢{} 线程{}",
            b.index,
            b.label,
            b.fill_ratio * 100.0,
            b.written_bytes,
            b.consumed_bytes,
            b.underflows,
            b.overflows,
            if b.running { "活" } else { "停" }
        );
    }
    eprintln!("[audio] === 验收结束 ===");
    std::thread::sleep(Duration::from_millis(300));
    h.exit(0);
}
