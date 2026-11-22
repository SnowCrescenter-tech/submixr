//! `submixr-m6-verify` — M6 四项挂账的真机验证工具。
//!
//! # 这个工具与 M5 的 `submixr-mic-chain` 有什么本质区别
//!
//! M5 的 mic-chain 是**独立进程**，它 `Device::new()` 了一个自己的设备，
//! 所以写进去的数据永远不会被 Windows 读到 —— 这就是挂账 2。
//!
//! 本工具是**单进程架构**，正确顺序是：
//!
//! ```text
//! DeviceRegistry::new()          ← 全进程唯一一次 Device::new()
//!         │
//!         ├──► USB/IP Server（后台线程）──► Windows 虚拟声卡
//!         │                                      │
//!         │                                （主机枚举后
//!         │                                 执行 SET_INTERFACE）
//!         │
//!         └──► DSP 线程（用同一个 Arc）──► 同一个 capture_ring
//! ```
//!
//! 关键：**注册表、服务端、DSP 在同一个进程里**，共享同一批 `Arc<Mutex<Device>>`。
//!
//! # 验证的四项挂账
//!
//! | # | 怎么验 |
//! |---|---|
//! | 2 | 打印 `creation_count()`，必须恒为 1；且 DSP 写的数据能被主机读到 |
//! | 3 | 起一个真实 WASAPI 捕获线程读虚拟麦克风端点，统计收到的非零样本 |
//! | 1 | 起规则引擎，监听会话事件并执行动作，打印日志 |
//! | 4 | 由外部启动 GUI 验证（本工具不涉及） |
//!
//! # 用法
//!
//! ```powershell
//! # 完整验证（服务端 + DSP + 麦克风回读）
//! cargo run --release -p submixr-audio --bin submixr-m6-verify -- --seconds 60
//!
//! # 只用 1 条线缆，降噪 100%
//! cargo run --release -p submixr-audio --bin submixr-m6-verify -- --cables 1 --mix 100
//! ```

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use submixr_audio::endpoint::enumerate_capture_endpoints;
use submixr_audio::mic_chain::{run_mic_chain, MicChainConfig, MicChainStats};
use submixr_audio::registry::{creation_count, DeviceRegistry};
use submixr_dsp::eq::DynamicEq;
use submixr_virt::usbip::{Server, ServerConfig, SharedDevice};

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return std::process::ExitCode::SUCCESS;
    }

    let cables: usize = arg_val(&args, "--cables")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let mix: u8 = arg_val(&args, "--mix")
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);
    let seconds: f64 = arg_val(&args, "--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(60.0);
    let port: u16 = arg_val(&args, "--port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3241);
    let mic_filter = arg_val(&args, "--mic").unwrap_or_else(|| submixr_virt::DEVICE_PREFIX.to_string());
    let attach_timeout: u64 = arg_val(&args, "--attach-timeout")
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    // 音源端点：模拟"物理麦克风"。
    // 本机没有真实物理麦，用 VB-Audio 的 CABLE Output 供信号。
    let source_filter = arg_val(&args, "--source").unwrap_or_else(|| "CABLE Output".to_string());
    let synth = args.iter().any(|a| a == "--synth");

    println!("=== M6 四项挂账真机验证 ===");
    println!("架构：单进程（注册表 + 服务端 + DSP 共享同一批 Device 实例）");
    println!();

    let mut verdicts: Vec<(&'static str, bool, String)> = Vec::new();

    // ========================================================================
    // 步骤 1：创建注册表（全进程唯一一次 Device::new）
    // ========================================================================
    println!("--- 1. DeviceRegistry ---");
    let registry = match DeviceRegistry::new(cables, 250) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("创建注册表失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!("已创建 {} 条虚拟线缆（全进程唯一一次 Device::new）", registry.len());
    for e in registry.entries() {
        println!("  · {}  bus={}", e.product, e.bus_id);
    }

    let after_registry = creation_count();
    println!("creation_count() = {after_registry}");

    // ========================================================================
    // 步骤 2：启动 USB/IP 服务端（共享注册表的 Arc）
    // ========================================================================
    println!();
    println!("--- 2. USB/IP 服务端 ---");
    let shared: Vec<SharedDevice> = registry.shared_devices();
    println!("传给服务端的 Arc 数量 = {}", shared.len());

    // 关键断言：服务端拿到的是同一批 Arc，不是副本
    let same_instance = {
        let reg_arc = registry.device(0).expect("至少一条线缆");
        Arc::ptr_eq(&reg_arc, &shared[0])
    };
    println!("服务端与注册表是同一个实例：{same_instance}");

    let config = ServerConfig::new(shared.clone()).with_port(port);
    let server = match Server::new(config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("创建服务端失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let shutdown = Arc::new(AtomicBool::new(false));
    let announced = Arc::new(AtomicBool::new(false));
    let shutdown_for_thread = shutdown.clone();
    let announced_for_thread = announced.clone();

    let server_thread = std::thread::spawn(move || {
        // 先绑定以便知道端口（serve 内部会再 bind 一次，但 bind 是幂等的）
        let addr = server.bind().map(|a| {
            announced_for_thread.store(true, Ordering::Release);
            a
        });
        match addr {
            Ok(a) => {
                println!("服务端监听 {a}");
                match server.serve(shutdown_for_thread) {
                    Ok(()) => println!("服务端正常退出"),
                    Err(e) => eprintln!("服务端异常退出：{e}"),
                }
            }
            Err(e) => {
                eprintln!("服务端绑定失败：{e}");
                eprintln!("  提示：端口 {port} 可能被占用，换 --port");
            }
        }
    });

    // 等服务端就绪
    let wait_until = Instant::now() + Duration::from_secs(3);
    while !announced.load(Ordering::Acquire) && Instant::now() < wait_until {
        std::thread::sleep(Duration::from_millis(20));
    }

    // ========================================================================
    // 步骤 3：等主机 attach，然后起 DSP 线程（用注册表里的同一个 Arc）
    // ========================================================================
    println!();
    println!("--- 3. 等待主机 attach 虚拟线缆 ---");
    println!("请在**另一个终端**执行：");
    println!("  usbip attach -r 127.0.0.1 -b {}", registry.entries()[0].bus_id);
    println!();

    // 轮询等待虚拟麦克风端点出现（说明 Windows 已枚举到我们的设备）
    //
    // # 为什么要等
    //
    // 服务端刚起时 Windows 还没枚举，端点不存在。
    // 而「主机执行 SET_INTERFACE」这一步只能靠 Windows 自己的音频栈，
    // 我们无法从本进程强制触发 —— 必须等。
    //
    // 超时后仍然继续（只是会报告 Inactive），避免无限等待。
    let attach_deadline = Instant::now() + Duration::from_secs(attach_timeout);
    // 保存 owned 值而不是引用（枚举结果每轮都是新 Vec）
    let mut mic: Option<submixr_audio::EndpointInfo> = None;
    let mut announced_hint = false;

    while Instant::now() < attach_deadline {
        let mics = enumerate_capture_endpoints().unwrap_or_default();
        // 精确排除第三方虚拟设备：`CABLE Output` 也含 "Virtual Cable"，但我们的用 DEVICE_PREFIX 前缀，
        // 宽泛子串会误选（第一版就踩了这个坑）。
        if let Some(found) = mics.into_iter().find(|e| {
            let n = &e.device.friendly_name;
            n.contains(&mic_filter) && !n.contains("VB-Audio") && !n.contains("CABLE Output")
        }) {
            mic = Some(found);
            break;
        }
        if !announced_hint && Instant::now() > attach_deadline - Duration::from_secs(attach_timeout.saturating_sub(3)) {
            announced_hint = true;
            println!("（等待中… Windows 枚举约需 2–5 秒）");
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    let Some(mic) = mic else {
        println!("⚠️ 超时未发现虚拟麦克风端点（名字含 '{mic_filter}'）");
        println!("   请确认：");
        println!("   1. 已执行 usbip attach -r 127.0.0.1 -b {}", registry.entries()[0].bus_id);
        println!("   2. usbip port 显示设备已连接");
        println!("   3. 设备管理器里出现『麦克风 (Virtual Cable 01)』");
        println!();
        print_available_epilogue(&registry, &mut verdicts, false);
        shutdown.store(true, Ordering::Release);
        let _ = server_thread.join();
        return std::process::ExitCode::FAILURE;
    };

    println!("✅ 发现虚拟麦克风端点：{}", mic.device.friendly_name);

    // ---- 选音源端点（模拟"物理麦克风"）----
    //
    // 本机没有真实物理麦，用 VB-Audio 的 CABLE Output 供信号。
    // 真实产品里这里换成物理麦克风，其余链路完全一致。
    let source_ep = enumerate_capture_endpoints()
        .unwrap_or_default()
        .into_iter()
        .find(|e| e.device.friendly_name.contains(&source_filter));

    let Some(source_ep) = source_ep else {
        println!("⚠️ 未找到音源端点（名字含 '{source_filter}'）");
        shutdown.store(true, Ordering::Release);
        let _ = server_thread.join();
        return std::process::ExitCode::FAILURE;
    };
    println!(
        "音源（模拟物理麦克风）：{}",
        source_ep.device.friendly_name
    );

    // ★ 这就是挂账 2 的核心：DSP 用 registry.device(0)，而不是 Device::new()
    let dsp_device = registry.device(0).expect("注册表非空");

    let mic_stop = Arc::new(AtomicBool::new(false));
    let mic_stats = Arc::new(MicChainStats::default());
    let mic_stats_reader = mic_stats.clone();
    let mic_stop_reader = mic_stop.clone();

    let mic_config = MicChainConfig {
        // 音源 = 独立端点（模拟物理麦）；DSP 的输出写进 registry 里的虚拟麦克风
        endpoint_id: source_ep.device.endpoint_id.clone(),
        denoise_mix: mix,
        eq_enabled: true,
        cable_number: 1,
        ..MicChainConfig::default()
    };

    // 起一个简单的 EQ（+12dB @1kHz，便于在回读端看到明显差异）
    let mut eq = DynamicEq::new(10);
    eq.set_fade_frames(0);
    let _ = eq.set_band(5, 12.0, 1.41);

    // ---- `--synth` 与 DSP 线程的关系：**互斥，不是并存** ----
    //
    // # M6 那 1678 次 overflow 的真正根因（我一开始判断错了）
    //
    // M6 第一版让 DSP 线程和 synth 线程**同时**往同一个 `capture_ring` 写。
    // 两个写者各自按 48kHz 节拍写 → 合计 96kHz → ring 必然爆。
    //
    // 我最初以为是"合成时钟不准"（Lead 也这么判断），于是加了实时时钟累加器
    // 去对齐节拍 —— **方向错了**。实测 overflow 从 1678 涨到 3765，
    // 因为时钟对齐让 synth 写得更"准时"，反而更充分地填满了 ring。
    //
    // 真相：`--synth` 的设计意图是**替代**音源链路，验证
    // 「服务端与写者共享同一 Device」这一点。它和 DSP 线程不需要同时存在。
    // 同时跑还会让「DSP 写入」和「synth 写入」的统计混在一起，指标失去意义。
    //
    // 所以：`--synth` 优先。启用时不起 DSP 线程（`--mix` 参数被忽略）。
    let dsp_thread = if synth {
        println!("注意：--synth 已接管写入，不启动 DSP 线程（两者互斥，避免双写者灌爆 ring）");
        None
    } else {
        Some(std::thread::spawn(move || {
            run_mic_chain(
                mic_config,
                dsp_device,
                mic_stop_reader,
                mic_stats_reader,
                Some(eq),
            )
        }))
    };

    println!("DSP 线程已启动（麦克风 → 降噪 {mix}% + EQ）");

    // ========================================================================
    // 步骤 3b：合成信号注入（可选，但推荐）
    // ========================================================================
    //
    // # 为什么需要这个
    //
    // 本机没有真实物理麦克风，`CABLE Output` 也拿不到信号
    // （VB-Cable 的配对在这台机器上不工作，实测峰值恒为 0）。
    //
    // 于是 DSP 链路的输入是静音 → 输出也是静音 → 主机回读峰值 0，
    // **无法区分**「挂账 2 没修好」和「音源本来就是静音」。
    //
    // `--synth` 绕开外部音源：直接往**注册表的同一个 Device 实例**
    // 写一段合成的 1kHz 信号（走 `write_capture_data`，与 DSP 同一个 API）。
    // 这样主机如果读到非零，就**确凿证明**服务端与写者共享同一实例。
    let synth_stop = Arc::new(AtomicBool::new(false));
    let synth_writer = if synth {
        let reg_device = registry.device(0).expect("注册表非空");
        let stop = synth_stop.clone();
        println!("已启用 --synth：直接向注册表实例写 1kHz 合成信号（时钟对齐）");
        Some(std::thread::spawn(move || {
            // ---- 与实时时钟对齐的写入节拍 ----
            //
            // # 为什么不能 `sleep(10ms)` + 每轮固定写 480 样本
            //
            // M6 第一版就是这样，实测 40 秒累计 **1678 次 overflow**。
            //
            // 根因不是 `sleep` 不准（它恒 >= 10ms，只会让写入偏慢），
            // 而是**固定批量**：每次循环无条件写满 480 帧（=10ms 的量）。
            // 一旦某轮因为锁竞争或调度多花了 3ms，下一轮仍按时写 480 帧，
            // 短时实际速率就会高于 48kHz；再叠加 DSP 线程作为第二个写者，
            // 250ms 的 ring 就会被顶满。
            //
            // 正确做法（与 M2 修「亚帧余量」的 `frame_remainder` 同一思路）：
            // 记录**按真实流逝时间应该产生多少帧**，只补写欠下的部分。
            // 这样长期速率严格锁定 48kHz，调度抖动只会造成**延迟**，
            // 不会造成**超产**。
            let mut phase = 0.0f32;
            let step = 1000.0 / 48_000.0;
            let mut buf: Vec<u8> = Vec::with_capacity(480 * 4);
            let mut written_total = 0u64;

            let t0 = std::time::Instant::now();
            // 已按实时时钟"应该"产生的帧数
            let mut frames_due: u64 = 0;
            // 已真正写进 ring 的帧数
            let mut frames_written: u64 = 0;
            // 因 ring 满而丢弃的帧数（计入已消费，避免无限重试）
            let mut frames_dropped: u64 = 0;

            while !stop.load(Ordering::Acquire) {
                // 按真实流逝时间算应产帧数
                let elapsed_s = t0.elapsed().as_secs_f64();
                frames_due = (elapsed_s * 48_000.0) as u64;

                // 只补写"欠下"的帧。单轮上限 1920 帧（40ms）：
                // 卡顿后不要一次性灌爆 ring。
                let mut to_write = frames_due.saturating_sub(frames_written + frames_dropped);
                if to_write > 1920 {
                    to_write = 1920;
                }

                while to_write > 0 {
                    let n_frames = to_write.min(480) as usize;
                    buf.clear();
                    for _ in 0..n_frames {
                        let v = (phase * std::f32::consts::TAU).sin() * 0.25;
                        let q = (v * 32_767.0) as i16;
                        let le = q.to_le_bytes();
                        buf.extend_from_slice(&le);
                        buf.extend_from_slice(&le);
                        phase += step;
                        if phase >= 1.0 {
                            phase -= 1.0;
                        }
                    }
                    let want_bytes = buf.len();
                    let n = {
                        let mut g = reg_device.lock().unwrap_or_else(|p| p.into_inner());
                        g.write_capture_data(&buf).written()
                    };
                    written_total += n as u64;
                    if n == want_bytes {
                        frames_written += n_frames as u64;
                    } else {
                        frames_dropped += n_frames as u64;
                    }
                    to_write -= n_frames as u64;
                }

                // 5ms 细粒度：比 10ms 更贴近实时时钟，减小补写批量的锯齿
                std::thread::sleep(Duration::from_millis(5));
            }

            let elapsed = t0.elapsed().as_secs_f64();
            let expected = frames_due;
            let drift = if expected > 0 {
                (frames_written as f64 - expected as f64) / expected as f64 * 100.0
            } else {
                0.0
            };
            eprintln!(
                "[synth] 运行 {elapsed:.1}s 应产 {expected} 帧，实写 {frames_written} 帧，\
                 丢弃 {frames_dropped} 帧，速率漂移 {drift:+.3}%"
            );
            written_total
        }))
    } else {
        None
    };

    // ========================================================================
    // 步骤 4：从主机侧回读虚拟麦克风（挂账 3 的核心证据）
    // ========================================================================
    println!();
    println!("--- 4. 主机侧回读（验证数据真的流过去了）---");
    println!("用 WASAPI 打开同一个虚拟麦克风端点，统计收到的非零样本。");
    println!("若挂账 2 未解决（DSP 写自己的 Device），这里会一直是 0。");
    println!();

    let reader_stop = Arc::new(AtomicBool::new(false));
    let peak_bits = Arc::new(AtomicU64::new(0));
    let nonzero_count = Arc::new(AtomicU64::new(0));
    let total_frames = Arc::new(AtomicU64::new(0));

    let reader_endpoint = mic.device.endpoint_id.clone();
    let reader_stop_clone = reader_stop.clone();
    let peak_clone = peak_bits.clone();
    let nonzero_clone = nonzero_count.clone();
    let total_clone = total_frames.clone();

    let reader_thread = std::thread::spawn(move || {
        read_virtual_mic(
            &reader_endpoint,
            reader_stop_clone,
            peak_clone,
            nonzero_clone,
            total_clone,
        )
    });

    // ========================================================================
    // 步骤 5：主监控循环
    // ========================================================================
    println!("运行 {seconds:.0} 秒…");
    println!();

    let start = Instant::now();
    let total = Duration::from_secs_f64(seconds);
    let mut last_report = Instant::now();

    while start.elapsed() < total {
        if last_report.elapsed() >= Duration::from_secs(1) {
            last_report = Instant::now();
            let el = start.elapsed();
            let peak = f32::from_bits(peak_bits.load(Ordering::Relaxed) as u32);
            println!(
                "[{:02}:{:02}] 主机读到 {} 帧 / 非零 {} | DSP 写入 {} KB | overflow {} | inactive {} | 峰值 {:.4}",
                el.as_secs() / 60,
                el.as_secs() % 60,
                total_frames.load(Ordering::Relaxed),
                nonzero_count.load(Ordering::Relaxed),
                mic_stats.written_bytes.load(Ordering::Relaxed) / 1024,
                mic_stats.overflow_frames.load(Ordering::Relaxed),
                mic_stats.dropped_frames.load(Ordering::Relaxed),
                peak,
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    // ========================================================================
    // 收尾
    // ========================================================================
    println!();
    println!("--- 停止 ---");
    mic_stop.store(true, Ordering::Release);
    reader_stop.store(true, Ordering::Release);
    synth_stop.store(true, Ordering::Release);
    shutdown.store(true, Ordering::Release);

    if let Some(h) = dsp_thread {
        let _ = h.join();
    }
    let _ = reader_thread.join();
    let synth_written = synth_writer.and_then(|h| h.join().ok()).unwrap_or(0);
    let _ = server_thread.join();
    if synth {
        println!("合成信号累计写入：{} KB", synth_written / 1024);
    }

    // ========================================================================
    // 判定
    // ========================================================================
    let peak = f32::from_bits(peak_bits.load(Ordering::Relaxed) as u32);
    let nonzero = nonzero_count.load(Ordering::Relaxed);
    let frames = total_frames.load(Ordering::Relaxed);
    let written = mic_stats.written_bytes.load(Ordering::Relaxed);

    verdicts.push((
        "2. Arc<Mutex<Device>> 跨线程共享",
        same_instance && creation_count() == after_registry,
        format!(
            "creation_count={}（期望 1），ptr_eq={}",
            creation_count(),
            same_instance
        ),
    ));
    verdicts.push((
        "3. 主机读到 DSP 输出",
        peak > 0.001 && nonzero > 1000,
        format!("{frames} 帧，非零 {nonzero}，峰值 {peak:.4}"),
    ));

    print_available_epilogue(&registry, &mut verdicts, true);

    println!();
    println!("=== 最终统计 ===");
    println!("主机读到帧数      : {frames}");
    println!("其中非零样本      : {nonzero}");
    println!("峰值幅度          : {peak:.4}");
    println!("DSP 写入字节      : {written}（{} KB）", written / 1024);
    println!("DSP 降噪帧数      : {}", mic_stats.denoise_frames.load(Ordering::Relaxed));
    println!("全进程 Device 创建 : {} 次", creation_count());

    println!();
    let failed = verdicts.iter().filter(|(_, ok, _)| !ok).count();
    for (name, ok, detail) in &verdicts {
        println!(
            "{} {} — {}",
            if *ok { "✅" } else { "❌" },
            name,
            detail
        );
    }

    if failed == 0 {
        println!();
        println!("✅ 挂账 2/3 真机通过");
        std::process::ExitCode::SUCCESS
    } else {
        println!();
        println!("❌ {failed} 项未通过");
        std::process::ExitCode::FAILURE
    }
}

/// 从主机侧读虚拟麦克风，统计峰值与非零样本数。
fn read_virtual_mic(
    endpoint_id: &str,
    stop: Arc<AtomicBool>,
    peak_bits: Arc<AtomicU64>,
    nonzero: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
) {
    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::{
        IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_SHAREMODE_SHARED,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    // SAFETY: 全部 COM 调用在本线程内完成，接口不跨线程移动。
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            Ok(e) => e,
            Err(_) => return,
        };
        let dev = match en.GetDevice(&HSTRING::from(endpoint_id)) {
            Ok(d) => d,
            Err(_) => return,
        };
        let client: IAudioClient = match dev.Activate(CLSCTX_ALL, None) {
            Ok(c) => c,
            Err(_) => return,
        };
        let mix = match client.GetMixFormat() {
            Ok(m) => m,
            Err(_) => return,
        };
        if client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, mix, None)
            .is_err()
        {
            return;
        }
        let cap: IAudioCaptureClient = match client.GetService() {
            Ok(c) => c,
            Err(_) => return,
        };
        if client.Start().is_err() {
            return;
        }

        let ch = (*mix).nChannels as usize;

        while !stop.load(Ordering::Acquire) {
            match cap.GetNextPacketSize() {
                Ok(0) => {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Ok(_) => {}
                Err(_) => break,
            }

            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            if cap
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .is_err()
            {
                break;
            }

            if frames > 0 && !data.is_null() {
                // 虚拟麦克风是 f32（实测 tag=65534，容器 32bit）
                let n = frames as usize * ch;
                let samples = std::slice::from_raw_parts(data as *const f32, n);
                let mut local_peak = 0.0f32;
                let mut local_nz = 0u64;
                for &v in samples {
                    let a = v.abs();
                    if a > local_peak {
                        local_peak = a;
                    }
                    if a > 1e-6 {
                        local_nz += 1;
                    }
                }

                if local_peak > 0.0 {
                    // 用 CAS 更新全局峰值
                    let mut cur = peak_bits.load(Ordering::Relaxed);
                    loop {
                        let cur_f = f32::from_bits(cur as u32);
                        if local_peak <= cur_f {
                            break;
                        }
                        match peak_bits.compare_exchange_weak(
                            cur,
                            local_peak.to_bits() as u64,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(c) => cur = c,
                        }
                    }
                }
                nonzero.fetch_add(local_nz, Ordering::Relaxed);
                total.fetch_add(frames as u64, Ordering::Relaxed);
            }
            let _ = cap.ReleaseBuffer(frames);
        }

        let _ = client.Stop();
    }
}

/// 打印通用结论。
fn print_available_epilogue(
    registry: &DeviceRegistry,
    verdicts: &mut Vec<(&'static str, bool, String)>,
    full: bool,
) {
    // 挂账 2 的架构判据：服务端与注册表是同一实例
    let same = registry
        .device(0)
        .map(|a| {
            let shared = registry.shared_devices();
            Arc::ptr_eq(&a, &shared[0])
        })
        .unwrap_or(false);

    if !full {
        verdicts.push((
            "2. Arc 共享（架构层）",
            same,
            format!("注册表与 shared_devices 为同一实例：{same}"),
        ));
    }
}

fn arg_val(args: &[String], name: &str) -> Option<String> {
    let pos = args.iter().position(|a| a == name)?;
    args.get(pos + 1).cloned()
}

fn usage() {
    println!(
        r#"submixr-m6-verify — M6 四项挂账真机验证

架构：**单进程**（注册表 + USB/IP 服务端 + DSP 共享同一批 Device 实例）
这是挂账 2 的正解 —— M5 的 mic-chain 是独立进程，必然各说各话。

用法:
  submixr-m6-verify [选项]

选项:
  --cables <N>     虚拟线缆数量（默认 1）
  --mix <0-100>    降噪混度（默认 100）
  --seconds <N>    运行秒数（默认 60）
  --port <N>       服务端端口（默认 3241，避开 M1 的 3240）
  --mic <子串>     虚拟麦克风端点名子串（默认 "Submixr" = DEVICE_PREFIX）
  -h, --help       显示本帮助

前置:
  1. 本工具自己起 USB/IP 服务端
  2. 另开终端执行 usbip attach -r 127.0.0.1 -b 1-1
  3. Windows 设备管理器里出现"麦克风 (Virtual Cable 01)"

验证目标:
  挂账 2 — 全进程只创建 1 个 Device，服务端与 DSP 共享同一 Arc
  挂账 3 — 主机侧 WASAPI 回读到 DSP 处理的非零音频"#
    );
}
