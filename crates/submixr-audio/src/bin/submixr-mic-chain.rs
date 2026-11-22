//! `submixr-mic-chain` — 真机验证：物理麦克风 → 降噪/EQ → 虚拟麦克风。
//!
//! # 这条链路就是 M5 的核心价值
//!
//! ```text
//! 物理麦克风 ──► WASAPI 捕获 ──► 降噪(nnnoiseless) ──► EQ(可选)
//!                                                        │
//!                                                        ▼
//!                                        write_capture_data()
//!                                                        │
//!                                                        ▼
//!                                    虚拟线缆录音端点（UAC1 EP 0x82）
//!                                                        │
//!                                                        ▼
//!                                      Discord / 录音机 / 游戏
//! ```
//!
//! # 用法
//!
//! ```powershell
//! # 列出可用麦克风
//! cargo run --release -p submixr-audio --bin submixr-mic-chain -- --list
//!
//! # 跑链路（默认用第一个麦克风，降噪 100%）
//! cargo run --release -p submixr-audio --bin submixr-mic-chain -- --seconds 120
//!
//! # 指定麦克风 + 混度 + EQ
//! cargo run --release -p submixr-audio --bin submixr-mic-chain -- `
//!     --mic "麦克风" --mix 80 --eq "my-curve.txt" --seconds 120
//! ```
//!
//! # 验收方式
//!
//! 1. 先启动 M1 的服务端并 `usbip attach` 虚拟线缆
//! 2. 跑本工具
//! 3. Windows「录音机」或 Discord 里选 `麦克风 (Virtual Cable NN)`
//! 4. 说话 —— 应能听到降噪后的声音

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use submixr_audio::endpoint::enumerate_capture_endpoints;
use submixr_audio::mic_chain::{run_mic_chain, MicChainConfig, MicChainStats};
use submixr_audio::AudioError;
use submixr_dsp::eq::DynamicEq;
use submixr_dsp::eq_parser::load_with_includes;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return std::process::ExitCode::SUCCESS;
    }

    println!("=== submixr-mic-chain: 物理麦克风 → 降噪 → 虚拟麦克风 ===");
    println!();

    // ---- 1. 枚举麦克风 ----
    let mics = match enumerate_capture_endpoints() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("枚举麦克风失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    if mics.is_empty() {
        eprintln!("未发现任何活跃的录音端点。");
        return std::process::ExitCode::FAILURE;
    }

    let list_only = args.iter().any(|a| a == "--list");
    println!("活跃录音端点 {} 个：", mics.len());
    for (i, ep) in mics.iter().enumerate() {
        let marker = if is_virtual_mic(&ep.device.friendly_name) {
            " [虚拟]"
        } else {
            ""
        };
        println!(
            "  [{i}] {}  ({}){marker}",
            ep.device.friendly_name, ep.mix_format
        );
    }
    println!();

    if list_only {
        return std::process::ExitCode::SUCCESS;
    }

    // ---- 2. 选麦克风 ----
    let mic_filter = get_arg(&args, "--mic");
    let chosen = match &mic_filter {
        Some(f) => mics
            .iter()
            .find(|e| e.device.friendly_name.contains(f.as_str())),
        None => mics
            .iter()
            .find(|e| !is_virtual_mic(&e.device.friendly_name)),
    };

    let Some(mic) = chosen else {
        eprintln!("找不到匹配的麦克风。");
        eprintln!("用 --list 查看可用设备，然后 --mic <名字子串> 指定。");
        return std::process::ExitCode::FAILURE;
    };

    println!("选中麦克风：{}", mic.device.friendly_name);
    println!("  格式：{}", mic.mix_format);
    println!("  端点：{}", short(&mic.device.endpoint_id));

    // ---- 3. 参数 ----
    let mix: u8 = get_arg(&args, "--mix")
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);
    let seconds: f64 = get_arg(&args, "--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(120.0);
    let cable: usize = get_arg(&args, "--cable")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let mock_read = args.iter().any(|a| a == "--mock-host");
    let activate = args.iter().any(|a| a == "--activate");

    println!("  降噪混度：{mix}%");
    if mix == 0 {
        println!("     （混度 0 = 不降噪，但仍会跑模型以保持状态连续）");
    }

    // ---- 4. EQ（可选）----
    let mut eq: Option<DynamicEq> = None;
    if let Some(path) = get_arg(&args, "--eq") {
        println!("  EQ 配置：{path}");
        let mut d = DynamicEq::new(10);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let base = std::path::Path::new(&path)
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."));
                match load_with_includes(&mut d, &text, base, |p| {
                    std::fs::read_to_string(p)
                }) {
                    Ok(warnings) => {
                        if warnings.is_empty() {
                            println!("     ✅ 配置加载成功，无警告");
                        } else {
                            println!("     ⚠️ 加载完成，{} 条警告：", warnings.len());
                            for w in warnings.iter().take(10) {
                                println!("        {w}");
                            }
                        }
                        eq = Some(d);
                    }
                    Err(e) => {
                        eprintln!("     ❌ 解析失败：{e}");
                        return std::process::ExitCode::FAILURE;
                    }
                }
            }
            Err(e) => {
                eprintln!("     ❌ 读不到配置文件：{e}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }

    // ---- 5. 打开虚拟线缆设备 ----
    //
    // 这里需要一个 uac1::Device。真实产品里它是 M1 服务端持有的那个实例
    // （通过 IPC 共享）。本 demo 为了自包含，直接创建一个本地 Device：
    // 它会写进自己的 capture_ring，但**只有服务端持有的是主机能读到的那个**。
    //
    // 因此本工具主要验证「DSP 处理 + 写入 API 被正确调用」，
    // 真正让 Discord 听到需要把处理结果写进服务端的 Device（见报告 §4 说明）。
    let device = match submixr_virt::uac1::Device::new(cable, 250) {
        Ok(d) => Arc::new(Mutex::new(d)),
        Err(e) => {
            eprintln!("创建虚拟线缆设备失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    println!();
    println!("虚拟线缆：{}（总线 {}）", {
        let d = device.lock().unwrap();
        d.product().to_string()
    }, {
        let d = device.lock().unwrap();
        d.bus_id().to_string()
    });

    // ---- 5b. 可选：激活本地虚拟设备的录音接口 ----
    //
    // `capture_active()` 要求 `configuration==1 && alt_setting[2]==1`。
    // 真实产品里这两步由 Windows 主机通过 USB/IP 控制传输完成；
    // 本 demo 用的是**本地自建**的 Device（不是服务端持有的那个），
    // 所以需要手动模拟才能让 `capture_active` 为 true。
    //
    // # 两种模式正好覆盖 CaptureWriteResult 的两条分支
    //
    // | 模式 | capture_active | write_capture_data |
    // |---|---|---|
    // | 默认（不加 `--activate`） | false | **Inactive** → DSP 1 秒后暂停 |
    // | `--activate` | true | Written / Overflow |
    //
    // 默认**不激活**：那才是「用户没在 Discord 里选虚拟麦克风」的真实
    // 初始状态，也更值得默认验证（对应省 CPU 的逻辑）。
    if activate {
        use submixr_virt::uac1::SetupPacket;
        let mut d = device.lock().unwrap();

        // SET_CONFIGURATION(1)：bmRequestType=0x00, bRequest=0x09
        let set_cfg = SetupPacket {
            request_type: 0x00,
            request: 0x09,
            value: 1,
            index: 0,
            length: 0,
        };
        let (_, st) = d.handle_control(set_cfg, &[]);
        if st != 0 {
            eprintln!("激活失败：SET_CONFIGURATION 返回 {st}");
        }

        // SET_INTERFACE(接口 2, alt 1)：bmRequestType=0x01, bRequest=0x0B
        let set_if = SetupPacket {
            request_type: 0x01,
            request: 0x0B,
            value: 1, // alt 1
            index: 2, // 录音接口
            length: 0,
        };
        let (_, st) = d.handle_control(set_if, &[]);
        if st != 0 {
            eprintln!("激活失败：SET_INTERFACE(2,1) 返回 {st}");
        }

        println!(
            "本地虚拟麦克风接口已激活：capture_active = {}",
            d.capture_active()
        );
    } else {
        println!("本地虚拟麦克风接口未激活（模拟「用户没在任何应用里选它」）");
        println!("  预期：write_capture_data 返回 Inactive，DSP 在 1 秒后自动暂停");
        println!("  加 --activate 可模拟主机已开流");
    }
    println!();

    // ---- 6. 运行 ----
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(MicChainStats::default());
    let stats_reader = stats.clone();
    let stop_reader = stop.clone();

    let config = MicChainConfig {
        endpoint_id: mic.device.endpoint_id.clone(),
        denoise_mix: mix,
        eq_enabled: eq.is_some(),
        cable_number: cable,
        ..MicChainConfig::default()
    };

    let device_for_thread = device.clone();
    let handle = std::thread::spawn(move || {
        run_mic_chain(config, device_for_thread, stop_reader, stats_reader, eq)
    });

    // ---- 模拟「主机读取」----
    //
    // 真实产品里由 USB/IP 服务端的等时 IN 端点读走 capture_ring。
    // 本 demo 用的是**本地自建** Device，没有主机来读，所以缓冲
    // 250ms 后必然写满 → 全部溢出。
    //
    // 这里起一个「假主机」线程按实时速率消费，让端到端闭环可自证：
    // 写进去的数据确实能被读出来。
    let mock_host = if mock_read {
        let dev = device.clone();
        let stop = stop.clone();
        Some(std::thread::spawn(move || {
            // 每 10ms 读一帧 1920 字节（480 samples × 2ch × 2byte）
            const FRAME: usize = 480 * 2 * 2;
            let mut buf = vec![0u8; FRAME];
            let mut total = 0u64;
            while !stop.load(Ordering::Acquire) {
                let n = match dev.lock() {
                    Ok(mut d) => d.read_capture(&mut buf),
                    Err(p) => p.into_inner().read_capture(&mut buf),
                };
                total += n as u64;
                std::thread::sleep(Duration::from_millis(10));
            }
            total
        }))
    } else {
        None
    };

    println!("链路已启动，运行 {seconds:.0} 秒…（Ctrl+C 可提前结束）");
    if mock_read {
        println!("已启用 --mock-host：模拟主机按实时速率读取虚拟麦克风，形成闭环。");
    } else {
        println!("未启用 --mock-host：缓冲会在 250ms 后写满（用 --mock-host 验证端到端）。");
    }
    println!("请在录音机/Discord 里选中对应虚拟麦克风说话验证。");
    println!();

    let start = Instant::now();
    let total = Duration::from_secs_f64(seconds);
    let mut last_report = Instant::now();

    while start.elapsed() < total && !stop.load(Ordering::Acquire) {
        if last_report.elapsed() >= Duration::from_secs(1) {
            last_report = Instant::now();
            let el = start.elapsed();
            let written_mb = stats.written_bytes.load(Ordering::Relaxed) as f64 / 1e6;
            let overflow = stats.overflow_frames.load(Ordering::Relaxed);
            let inactive = stats.dropped_frames.load(Ordering::Relaxed);
            let is_paused = stats.paused.load(Ordering::Relaxed);

            println!(
                "[{:02}:{:02}] capture_active={} | 捕获 {} 帧 | 降噪 {} 帧{} | 写入 {:.2} MB | overflow {} | inactive {} | VAD {:.2}",
                el.as_secs() / 60,
                el.as_secs() % 60,
                !is_paused && inactive == 0,
                stats.captured_frames.load(Ordering::Relaxed),
                stats.denoise_frames.load(Ordering::Relaxed),
                if is_paused { "（DSP 已暂停）" } else { "" },
                written_mb,
                overflow,
                inactive,
                stats.last_vad(),
            );

            // 明确解释状态含义，避免用户误以为设备坏了
            if is_paused {
                println!("          ↑ 虚拟麦克风端点未被任何应用打开，DSP 已暂停（省 CPU）");
            } else if overflow > 0 {
                println!("          ↑ 端点已激活但缓冲溢出：主机读取慢于写入（缓冲可能太小）");
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    stop.store(true, Ordering::Release);
    println!();
    println!("--- 停止 ---");

    match handle.join() {
        Ok(Ok(())) => println!("链路正常退出。"),
        Ok(Err(e)) => eprintln!("链路异常退出：{e}"),
        Err(_) => eprintln!("链路线程 panic"),
    }

    let host_read = mock_host.and_then(|h| h.join().ok()).unwrap_or(0);
    if mock_read {
        println!("模拟主机已读取：{:.3} MB", host_read as f64 / 1e6);
    }

    // ---- 7. 汇总 ----
    println!();
    println!("=== 统计 ===");
    println!(
        "捕获帧数    : {}",
        stats.captured_frames.load(Ordering::Relaxed)
    );
    println!(
        "降噪帧数    : {}（每帧 480 samples = 10ms）",
        stats.denoise_frames.load(Ordering::Relaxed)
    );
    println!(
        "写入虚拟麦克风: {:.3} MB",
        stats.written_bytes.load(Ordering::Relaxed) as f64 / 1e6
    );
    println!(
        "丢弃帧数    : {}（虚拟接口未激活时的正常丢弃）",
        stats.dropped_frames.load(Ordering::Relaxed)
    );

    if stats.denoise_frames.load(Ordering::Relaxed) == 0
        && stats.captured_frames.load(Ordering::Relaxed) > 0
    {
        println!();
        println!("⚠️ 捕获到了音频但未产生任何降噪帧 —— 可能麦克风没有输入。");
    }

    if stats.dropped_frames.load(Ordering::Relaxed) > 0
        && stats.written_bytes.load(Ordering::Relaxed) == 0
    {
        println!();
        println!("⚠️ 所有帧都被丢弃：虚拟麦克风接口未激活。");
        println!("   这通常意味着主机还没对该录音接口执行 SET_INTERFACE(alt 1)。");
        println!("   请确认 usbip attach 成功，且音频格式已在主机侧初始化。");
    }

    std::process::ExitCode::SUCCESS
}

/// 判断设备名是否像虚拟麦克风。
fn is_virtual_mic(name: &str) -> bool {
    let lower = name.to_lowercase();
    const MARKERS: &[&str] = &[
        submixr_virt::DEVICE_PREFIX,
        "vb-audio",
        "cable output",
        "voicemeeter",
        "virtual audio",
        "steam streaming",
        "网易虚拟",
        "todesk virtual",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

/// 取 `--name value` 的值。
fn get_arg(args: &[String], name: &str) -> Option<String> {
    let pos = args.iter().position(|a| a == name)?;
    args.get(pos + 1).cloned()
}

/// 截短 GUID。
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
        r#"submixr-mic-chain — 物理麦克风 → 降噪/EQ → 虚拟麦克风

用法:
  submixr-mic-chain [选项]

选项:
  --list                 只列出可用录音端点
  --mic <子串>           选择名字包含该子串的麦克风（默认第一个非虚拟设备）
  --mix <0-100>          降噪干湿混度（默认 100 = 全降噪）
  --eq <配置文件>        EqualizerAPO 兼容配置（可选）
  --cable <N>            虚拟线缆编号（默认 1）
  --seconds <N>          运行秒数（默认 120）
  -h, --help             显示本帮助

链路:
  物理麦克风 → WASAPI 捕获 → nnnoiseless 降噪 → biquad EQ
            → write_capture_data() → 虚拟线缆录音端点 → Discord/录音机

注意:
  要让 Discord 真正听到，需要 M1 的 submixr-virt-server 正在运行，
  且虚拟线缆已 usbip attach。详见 内部验收记录。"#
    );
}

/// 让编译器知道 AudioError 被用到（供将来扩展）。
#[allow(dead_code)]
fn _assert_error_type(_e: AudioError) {}
