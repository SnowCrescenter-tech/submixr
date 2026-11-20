//! `submixr-fanout-demo` — M2 真机验收工具：同源 fanout 到多台物理设备。
//!
//! # 它验证什么
//!
//! M2 的目标是「2 设备同播同一音源，错位 < 5ms」。这个 demo 覆盖其中
//! **可自动验证的部分**：
//!
//! | 验收项 | 本工具怎么测 |
//! |---|---|
//! | 一个音源 → N 台设备 | 起 fanout，各分支独立渲染线程 |
//! | 各分支缓冲独立 | 打印每分支水位/下溢，慢设备不拖累快设备 |
//! | PI 抗漂移生效 | 每 200ms 观测水位，打印补偿比例 |
//! | 长时间稳定 | 跑指定时长，统计下溢总数 |
//!
//! # 它**不能**验证什么
//!
//! **真实声学错位**需要外部采集（麦克风实测两设备的发声时间差）。
//! 本工具只能给出**软件侧**的证据：
//! * 各分支收到的字节数完全一致（同源保证）
//! * 各分支水位稳定在目标区间（PI 保证不漂移）
//!
//! 声学错位的实测方法见 内部验收记录。
//!
//! # 用法
//!
//! ```powershell
//! # 列出所有渲染端点
//! cargo run --release -p submixr-audio --bin submixr-fanout-demo -- --list
//!
//! # 跑 30 分钟（默认用前 2 个非虚拟设备），播放 1kHz 测试音
//! cargo run --release -p submixr-audio --bin submixr-fanout-demo -- --minutes 30
//!
//! # 指定设备（按名字子串匹配）
//! cargo run --release -p submixr-audio --bin submixr-fanout-demo -- `
//!     --device "耳机" --device "扬声器" --minutes 5
//!
//! # 排除虚拟设备（默认已排除 Virtual Cable）
//! cargo run --release -p submixr-audio --bin submixr-fanout-demo -- --include-virtual
//! ```

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use submixr_audio::drift::DriftCompensator;
use submixr_audio::endpoint::{enumerate_render_endpoints, run_render_thread};
use submixr_audio::fanout::{FanoutEngine, SourceBuffer, TargetSpec, BRANCH_BUFFER_MS};
use submixr_audio::fingerprint::{is_usable_container_id, DeviceFingerprint};
use submixr_audio::format::AudioFormat;
use submixr_audio::{AudioFormat as Fmt, DRIFT_OBSERVE_INTERVAL_MS};

/// 测试音频率（Hz）。1kHz 是最容易被人耳和示波器识别的位置。
const TEST_TONE_HZ: f32 = 1_000.0;
/// 测试音振幅（0.0..=1.0）。0.25 足够听清又不会刺耳。
const TEST_TONE_AMPLITUDE: f32 = 0.25;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return std::process::ExitCode::SUCCESS;
    }

    // 解析参数
    let list_only = args.iter().any(|a| a == "--list");
    let include_virtual = args.iter().any(|a| a == "--include-virtual");
    let minutes = parse_f64_arg(&args, "--minutes").unwrap_or(30.0);
    let seconds = parse_f64_arg(&args, "--seconds").unwrap_or(minutes * 60.0);
    let device_filters = collect_multi_arg(&args, "--device");

    println!("=== Submixr M2 fanout demo ===");
    println!();

    // ---- 1. 枚举端点 ----
    let endpoints = match enumerate_render_endpoints() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("枚举音频端点失败：{e}");
            eprintln!("提示：需要 Windows 音频服务正在运行，且本进程能访问 WASAPI。");
            return std::process::ExitCode::FAILURE;
        }
    };

    if endpoints.is_empty() {
        eprintln!("未发现任何活跃的渲染端点。");
        return std::process::ExitCode::FAILURE;
    }

    println!("活跃渲染端点 {} 个：", endpoints.len());
    for (i, ep) in endpoints.iter().enumerate() {
        let fp = DeviceFingerprint::from_device(&ep.device);
        let marker = if is_virtual_name(&fp.friendly_alias) {
            " [虚拟]"
        } else {
            ""
        };
        println!(
            "  [{i}] {}  ({})  container={}{marker}",
            fp.friendly_alias,
            ep.mix_format,
            short(&fp.container_id)
        );
    }
    println!();

    if list_only {
        return std::process::ExitCode::SUCCESS;
    }

    // ---- 2. 选目标设备 ----
    let selected: Vec<&submixr_audio::endpoint::EndpointInfo> = endpoints
        .iter()
        .filter(|ep| {
            let name = &ep.device.friendly_name;
            // 显式 --device 过滤优先
            if !device_filters.is_empty() {
                return device_filters.iter().any(|f| name.contains(f.as_str()));
            }
            // 默认排除虚拟设备（避免递归：我们的虚拟线缆也是渲染端点）
            include_virtual || !is_virtual_name(name)
        })
        .collect();

    if selected.is_empty() {
        eprintln!("没有符合条件的设备。");
        eprintln!("提示：用 --device <名字子串> 指定，或加 --include-virtual 包含虚拟设备。");
        return std::process::ExitCode::FAILURE;
    }

    // 同一个容器 ID 的多个接口是同一台物理设备（例如耳麦 = 扬声器接口 + 麦克风接口），
    // 去重避免重复打开同一台设备。
    //
    // 注意：很多设备（尤其是虚拟声卡/老驱动）**不报告**容器 ID，
    // 查询结果是全零 GUID。把全零当成有效 ID 会导致
    // 「所有这类设备被判定为同一台」而误杀 —— 实测踩过这个坑：
    // 两台不同设备都返回 00000000-0000-0000-0000-000000000000，
    // 结果只有一台被选中，M2 的双设备验证退化成了单设备。
    //
    // 因此只对「非空且非全零」的容器 ID 做去重。
    let selected_count_before = selected.len();
    let mut deduped: Vec<&submixr_audio::endpoint::EndpointInfo> = Vec::new();
    for ep in selected {
        let dup = is_usable_container_id(&ep.device.container_id)
            && deduped
                .iter()
                .any(|d| d.device.container_id == ep.device.container_id);
        if !dup {
            deduped.push(ep);
        }
    }

    println!(
        "选中的目标设备 {} 台（去重前 {} 台）：",
        deduped.len(),
        selected_count_before
    );
    for ep in &deduped {
        println!("  · {}  ({})", ep.device.friendly_name, ep.mix_format);
    }
    println!();

    if deduped.len() < 2 {
        println!("警告：只选中 {} 台设备。", deduped.len());
        println!("M2 的核心指标是「2 设备同播错位 < 5ms」，需要至少 2 台才能验证。");
        println!();
    }

    // ---- 3. 构造音源与引擎 ----
    // 音源格式用 48kHz/2ch/16-bit（与虚拟线缆一致）。
    // demo 里用一个内部合成的 1kHz 正弦波代替真实虚拟线缆，
    // 这样不依赖 USB/IP 服务端是否在跑，只验证 fanout + 抗漂移。
    let source_format = AudioFormat::cd_quality();
    let source = ToneSource::new(source_format, TEST_TONE_HZ, TEST_TONE_AMPLITUDE);

    let targets: Vec<TargetSpec> = deduped
        .iter()
        .map(|ep| {
            let bytes = ep.mix_format.bytes_for_ms(BRANCH_BUFFER_MS);
            TargetSpec::new(ep.device.friendly_name.clone(), ep.mix_format).with_capacity(bytes)
        })
        .collect();

    let mut engine = match FanoutEngine::new(source, targets) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("创建 fanout 引擎失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    // ---- 4. 读取每台设备的 buffer size（必须在 Initialize 之后）----
    println!("--- 打开设备并读取实际缓冲大小 ---");
    println!("（WASAPI 共享模式下帧长由驱动决定，请求值不作数）");
    println!();

    let stop = Arc::new(AtomicBool::new(false));
    let mut render_handles = Vec::new();

    for (idx, ep) in deduped.iter().enumerate() {
        let bytes = ep.mix_format.bytes_for_ms(BRANCH_BUFFER_MS);
        println!(
            "分支 {idx}: {}  目标格式 {}  分支缓冲 {} 字节 ({:.1}ms)",
            ep.device.friendly_name,
            ep.mix_format,
            bytes,
            BRANCH_BUFFER_MS as f64
        );
    }
    println!();

    // ---- 5. 启动 fanout + 各分支渲染线程 ----
    if let Err(e) = engine.start() {
        eprintln!("启动 fanout 失败：{e}");
        return std::process::ExitCode::FAILURE;
    }

    // 每分支：独立停止标志 + 独立渲染线程 + 独立 rtrb 消费者
    let mut branch_stops: Vec<Arc<AtomicBool>> = Vec::new();
    for (idx, ep) in deduped.iter().enumerate() {
        let branch_stop = Arc::new(AtomicBool::new(false));
        branch_stops.push(branch_stop.clone());

        let endpoint_id = ep.device.endpoint_id.clone();
        let format = ep.mix_format;
        let name = ep.device.friendly_name.clone();

        // 取出该分支的 rtrb 消费者（无锁，绝不套 Mutex）
        let consumer = {
            let branches = engine.branches_mut();
            branches[idx].take_consumer()
        };
        let Some(mut consumer) = consumer else {
            eprintln!("分支 {idx} 取不到消费者，跳过");
            continue;
        };

        let engine_stop = stop.clone();
        let counters = {
            let branches = engine.branches();
            branches[idx].counters()
        };
        counters.set_running(true);

        // 关键：渲染线程内部自己 CoInitializeEx + Activate（COM 非 Send）
        let handle = std::thread::spawn(move || {
            let thread_stop = Arc::new(AtomicBool::new(false));
            let thread_stop_inner = thread_stop.clone();
            let engine_stop_clone = engine_stop.clone();
            let branch_stop_clone = branch_stop.clone();

            // 一个轻量看门狗：把外部停止信号转发到本线程的 stop
            let watchdog = std::thread::spawn(move || {
                while !engine_stop_clone.load(Ordering::Acquire)
                    && !branch_stop_clone.load(Ordering::Acquire)
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
                thread_stop_inner.store(true, Ordering::Release);
            });

            let disconnected = Arc::new(AtomicBool::new(false));
            let result = run_render_thread(
                &endpoint_id,
                format,
                thread_stop,
                disconnected,
                |out: &mut [u8]| {
                    // ---- 实时路径：只做 rtrb 消费 + 拷贝 ----
                    //
                    // 注意 `out` 是 WASAPI 本次可写的**全部空间**，
                    // 启动那一刻可能高达 20ms 的量。若一次全抽，
                    // 分支缓冲会被瞬间掏空、接下来必然下溢并补静音。
                    //
                    // 因此按「分支缓冲当前可用量」限流：
                    // 只消费分支缓冲里**确实有**的字节数，剩下的留作静音。
                    // 这样欠载时表现为极短的数字静音（不可闻），
                    // 而不是整段抽空后的长时间饥饿。
                    let frame_bytes = format.frame_bytes().max(1);
                    // 尽量取整帧
                    let max_bytes = (out.len() / frame_bytes) * frame_bytes;
                    let available = consumer.slots();
                    let want = max_bytes.min(available);
                    let want = (want / frame_bytes) * frame_bytes;

                    let mut got = 0usize;
                    for b in out.iter_mut().take(want) {
                        match consumer.pop() {
                            Ok(v) => {
                                *b = v;
                                got += 1;
                            }
                            Err(_) => break,
                        }
                    }
                    if got > 0 {
                        counters.report_consumed(got);
                    }
                    if got < out.len() {
                        counters.report_underflow();
                    }
                    got
                },
            );

            let _ = watchdog.join();
            counters.set_running(false);
            if let Err(e) = result {
                eprintln!("分支 '{name}' 渲染线程退出：{e}");
            }
        });

        render_handles.push(handle);
    }

    println!(
        "已启动 {} 个分支。播放 {TEST_TONE_HZ:.0}Hz 测试音，运行 {seconds:.0} 秒…",
        render_handles.len()
    );
    println!("（Ctrl+C 可提前结束）");
    println!();

    // ---- 6. 主监控循环：每 200ms 观测水位 + PI 补偿 ----
    let mut drift = DriftCompensator::new(deduped.len());
    let observe_interval = Duration::from_millis(DRIFT_OBSERVE_INTERVAL_MS);
    let t_start = Instant::now();
    let total = Duration::from_secs_f64(seconds);
    let mut last_report = Instant::now();
    let mut next_observe = Instant::now() + observe_interval;

    while t_start.elapsed() < total {
        if next_observe <= Instant::now() {
            // 观测各分支水位（这正是 PRD §3.4 规定的 200ms 节奏）
            let fills = engine.fill_ratios();
            for (i, f) in fills.iter().enumerate() {
                drift.observe(i, *f);
            }
            // 关键闭环：把 PI 算出的比例真正灌回引擎，
            // 让 puller 按它调整投递量。没有这一步 PI 就只是在"算而无用"。
            for i in 0..fills.len() {
                let _ = engine.set_branch_ratio(i, drift.target_ratio(i));
            }
            next_observe += observe_interval;
        }

        // 每秒打印一次状态
        if last_report.elapsed() >= Duration::from_secs(1) {
            last_report = Instant::now();
            let stats = engine.stats();
            print_status(&stats, &drift, t_start.elapsed(), deduped.len());
        }

        std::thread::sleep(Duration::from_millis(20));
    }

    // ---- 7. 停止并汇总 ----
    println!();
    println!("--- 停止 ---");
    stop.store(true, Ordering::Release);
    for s in &branch_stops {
        s.store(true, Ordering::Release);
    }
    engine.stop();
    for h in render_handles {
        let _ = h.join();
    }

    let stats = engine.stats();
    println!();
    println!("=== 最终统计 ===");
    println!("运行时长：{:.1} 秒", stats.uptime_secs);
    println!("puller 循环：{} 次", stats.pull_iterations);
    println!("音源读出：{} 字节", stats.source_bytes_read);
    println!(
        "音源欠载：{} 次（音源本身没数据；demo 用合成波，理论上应为 0）",
        stats.source_underruns
    );
    println!();
    println!(
        "{:<4} {:<28} {:>10} {:>10} {:>8} {:>8} {:>8}",
        "#", "设备", "写入(MB)", "消耗(MB)", "下溢", "上溢", "水位%"
    );
    for (i, b) in stats.branches.iter().enumerate() {
        let name = deduped
            .get(i)
            .map(|e| e.device.friendly_name.clone())
            .unwrap_or_else(|| format!("分支{i}"));
        println!(
            "{:<4} {:<28} {:>10.2} {:>10.2} {:>8} {:>8} {:>7.1}",
            i,
            truncate(&name, 28),
            b.written_bytes as f64 / 1e6,
            b.consumed_bytes as f64 / 1e6,
            b.underflows,
            b.overflows,
            b.fill_ratio * 100.0
        );
    }

    println!();
    println!("=== 判定 ===");
    let total_underflows = stats.total_underflows();
    if total_underflows == 0 {
        println!("✅ 下溢 0 次：数据面稳定，满足 M2「长时间不下溢」要求。");
    } else {
        println!(
            "⚠️ 下溢 {total_underflows} 次：详情见上表（可能是分支缓冲太浅或 puller 间隔太长）。"
        );
    }

    // 同源校验：各分支写入量应完全一致
    let written: Vec<u64> = stats.branches.iter().map(|b| b.written_bytes).collect();
    if written.len() >= 2 && written.windows(2).all(|w| w[0] == w[1]) {
        println!("✅ 各分支写入量完全一致：确认是同源 fanout（无各自取样）。");
    } else if written.len() >= 2 {
        println!("⚠️ 各分支写入量不一致：{written:?}（检查是否各分支采样点不同）");
    }

    // PI 补偿量
    println!();
    println!("PI 补偿量（越接近 1.000000 说明两设备晶振越接近）：");
    for i in 0..stats.branch_count() {
        println!(
            "  分支 {i}: ratio = {:.6}  积分 = {:+.6}  观测 {} 次  限幅 {} 次",
            drift.target_ratio(i),
            drift.integral(i),
            drift.observations(i),
            drift.clamped_count(i)
        );
    }

    println!();
    println!("注：本工具的错位指标是**软件侧**的（同源一致性 + 水位稳定性）。");
    println!("    真实声学错位（<5ms）需外部采集，方法见 内部验收记录。");

    std::process::ExitCode::SUCCESS
}

/// 打印一行状态。
fn print_status(
    stats: &submixr_audio::FanoutStats,
    drift: &DriftCompensator,
    elapsed: Duration,
    _branches: usize,
) {
    let secs = elapsed.as_secs();
    let mm = secs / 60;
    let ss = secs % 60;
    let underflows = stats.total_underflows();
    let fills: Vec<String> = stats
        .branches
        .iter()
        .map(|b| format!("{:.0}%", b.fill_ratio * 100.0))
        .collect();
    let ratios: Vec<String> = (0..stats.branch_count())
        .map(|i| format!("{:.4}", drift.target_ratio(i)))
        .collect();

    println!(
        "[{mm:02}:{ss:02}] 水位 {:?}  PI {:?}  下溢 {}  读源 {:.1}MB",
        fills,
        ratios,
        underflows,
        stats.source_bytes_read as f64 / 1e6
    );
}

/// 内部合成音源：产生 1kHz 正弦波（48kHz/2ch/16-bit）。
///
/// 用合成波而不是真实虚拟线缆，是为了让本 demo **独立于 USB/IP 服务端**：
/// 即使 M1 的服务端没在跑，也能验证 fanout 与抗漂移逻辑。
/// 真实链路的接入方式在 `lib.rs` 的文档示例里。
struct ToneSource {
    format: AudioFormat,
    /// 当前相位（0.0..1.0，一个完整周期的比例）。
    phase: f32,
    /// 每帧的相位增量。
    phase_step: f32,
    amplitude: f32,
    /// 已产生的帧数（用于生成确定性的测试数据）。
    frames_emitted: u64,
    /// 16-bit 复数缓冲（预分配，避免每轮分配）。
    scratch: Vec<u8>,
}

impl ToneSource {
    fn new(format: AudioFormat, freq_hz: f32, amplitude: f32) -> Self {
        let phase_step = freq_hz / format.sample_rate as f32;
        Self {
            format,
            phase: 0.0,
            phase_step,
            amplitude,
            frames_emitted: 0,
            // 一次产生 10ms 的数据（480 帧 × 4 字节）
            scratch: Vec::new(),
        }
    }

    /// 生成 `frames` 帧的 PCM。
    fn generate(&mut self, frames: usize) -> &[u8] {
        let frame_bytes = self.format.frame_bytes();
        let need = frames * frame_bytes;
        self.scratch.clear();
        self.scratch.resize(need, 0);

        for f in 0..frames {
            let s = (self.phase * std::f32::consts::TAU).sin() * self.amplitude;
            let q = (s * 32_767.0).clamp(-32_768.0, 32_767.0) as i16;
            let le = q.to_le_bytes();
            let base = f * frame_bytes;
            // 两个声道都写同样的样本（单声道内容 → 立体声）
            self.scratch[base..base + 2].copy_from_slice(&le);
            if frame_bytes >= 4 {
                self.scratch[base + 2..base + 4].copy_from_slice(&le);
            }

            self.phase += self.phase_step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
        }
        self.frames_emitted += frames as u64;
        &self.scratch
    }
}

impl SourceBuffer for ToneSource {
    fn read(&mut self, out: &mut [u8]) -> usize {
        let frame_bytes = self.format.frame_bytes().max(1);
        // 只填整帧
        let frames = out.len() / frame_bytes;
        if frames == 0 {
            return 0;
        }
        let n = frames * frame_bytes;
        let pcm = self.generate(frames);
        out[..n].copy_from_slice(&pcm[..n]);
        n
    }

    fn buffered(&self) -> usize {
        // 合成音源"永远有数据"，积压返回 0
        0
    }

    fn format(&self) -> Fmt {
        self.format
    }

    fn is_active(&self) -> bool {
        true
    }
}

/// 判断一个设备名是否像虚拟音频设备。
fn is_virtual_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    const MARKERS: &[&str] = &[
        submixr_virt::DEVICE_PREFIX,
        "vb-audio",
        "cable input",
        "cable output",
        "voicemeeter",
        "virtual audio",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

/// 取参数 `--name value` 的数值。
fn parse_f64_arg(args: &[String], name: &str) -> Option<f64> {
    let pos = args.iter().position(|a| a == name)?;
    args.get(pos + 1)?.parse().ok()
}

/// 收集所有 `--name value` 形式的值。
fn collect_multi_arg(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            if let Some(v) = args.get(i + 1) {
                out.push(v.clone());
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// 截断字符串到指定显示宽度。
fn truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        let mut t: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        t.push('…');
        t
    }
}

/// GUID 截短（日志友好）。
fn short(s: &str) -> String {
    if s.is_empty() {
        return "<无>".into();
    }
    let core = s.rsplit('.').next().unwrap_or(s);
    let core = core.trim_matches(|c| c == '{' || c == '}');
    if core.len() > 8 {
        format!("{}…", &core[..8])
    } else {
        core.to_string()
    }
}

fn usage() {
    println!(
        r#"submixr-fanout-demo — M2 同源 fanout 真机验收工具

用法:
  submixr-fanout-demo [选项]

选项:
  --list                    只列出活跃渲染端点，不播放
  --device <子串>           选择名字包含该子串的设备（可重复）
  --include-virtual         允许选中虚拟音频设备（默认排除）
  --minutes <N>             运行 N 分钟（默认 30）
  --seconds <N>             运行 N 秒（覆盖 --minutes）
  -h, --help                显示本帮助

示例:
  submixr-fanout-demo --list
  submixr-fanout-demo --minutes 30
  submixr-fanout-demo --device 耳机 --device 扬声器 --minutes 5

说明:
  默认播放 1kHz 测试音（振幅 25%），同源分发到所有选中设备。
  本工具验证"同源一致性 + 水位稳定 + 不下溢"；
  真实声学错位需外部采集（详见 内部验收记录）。"#
    );
}
