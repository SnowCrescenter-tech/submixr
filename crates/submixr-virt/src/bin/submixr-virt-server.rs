//! `submixr-virt-server` — 独立运行 USB/IP 服务端（M1 验收用）
//!
//! 这个 bin 的用途是**验证自研 USB/IP 服务端能否被 Windows 识别成虚拟声卡**。
//! 它不是最终产品形态 —— 最终服务端会嵌进 `Submixr.exe`。
//!
//! # 用法
//!
//! ```powershell
//! # 启动 2 条虚拟线缆，监听 127.0.0.1:3240
//! cargo run --release -p submixr-virt --bin submixr-virt-server
//!
//! # 自定义
//! cargo run --release -p submixr-virt --bin submixr-virt-server -- --cables 4 --port 3241
//! ```
//!
//! # 验证步骤
//!
//! ```powershell
//! usbip list -r 127.0.0.1          # 应该看到 N 条 ffff:ca0X 设备
//! usbip attach -r 127.0.0.1 -b 1-1 # 挂载第一条
//! # 然后打开 Windows 声音设置，应该出现 `Submixr Virtual Audio 01`
//! ```
//!
//! 或者直接跑 `scripts\verify-m1.ps1` 全自动验收。

use std::net::{IpAddr, SocketAddr};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use submixr_virt::uac1::Device;
use submixr_virt::usbip::{Server, ServerConfig};
use submixr_virt::{DEFAULT_CABLE_COUNT, MAX_CABLE_COUNT, SAMPLE_RATE};

const DEFAULT_PORT: u16 = 3240;
const DEFAULT_LATENCY_MS: u32 = 250;

fn usage() {
    eprintln!(
        r#"submixr-virt-server — Submixr 虚拟音频端点（USB/IP 服务端）

用法:
    submixr-virt-server [选项]

选项:
    --cables <N>     虚拟线缆数量 (1-{max}，默认 {def})
    --port <PORT>    TCP 监听端口 (默认 {port})
    --host <ADDR>    监听地址 (默认 127.0.0.1)
    --latency <MS>   环形缓冲毫秒数 (默认 {lat})
    --verbose        打印连接/URB 诊断
    -h, --help       显示本帮助

示例:
    submixr-virt-server --cables 2
    submixr-virt-server --cables 4 --port 3241
"#,
        max = MAX_CABLE_COUNT,
        def = DEFAULT_CABLE_COUNT,
        port = DEFAULT_PORT,
        lat = DEFAULT_LATENCY_MS
    );
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "-h" || a == "--help") {
        usage();
        return ExitCode::SUCCESS;
    }

    let mut cables = DEFAULT_CABLE_COUNT;
    let mut port = DEFAULT_PORT;
    let mut host = String::from("127.0.0.1");
    let mut latency_ms = DEFAULT_LATENCY_MS;
    let mut verbose = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cables" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("错误：--cables 需要一个值");
                    return ExitCode::FAILURE;
                };
                match v.parse::<usize>() {
                    Ok(n) if (1..=MAX_CABLE_COUNT).contains(&n) => cables = n,
                    _ => {
                        eprintln!("错误：--cables 必须是 1..={MAX_CABLE_COUNT} 之间的整数");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--port" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("错误：--port 需要一个值");
                    return ExitCode::FAILURE;
                };
                match v.parse::<u16>() {
                    Ok(p) => port = p,
                    Err(_) => {
                        eprintln!("错误：--port 不是合法端口");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--host" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("错误：--host 需要一个值");
                    return ExitCode::FAILURE;
                };
                host = v.clone();
            }
            "--latency" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("错误：--latency 需要一个值");
                    return ExitCode::FAILURE;
                };
                match v.parse::<u32>() {
                    Ok(ms) if (10..=2000).contains(&ms) => latency_ms = ms,
                    _ => {
                        eprintln!("错误：--latency 必须是 10..=2000 的毫秒数");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--verbose" => verbose = true,
            other => {
                eprintln!("错误：未知参数 {other}");
                usage();
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }

    let ip: IpAddr = match host.parse() {
        Ok(v) => v,
        Err(_) => {
            eprintln!("错误：--host 不是合法 IP 地址");
            return ExitCode::FAILURE;
        }
    };
    let address = SocketAddr::new(ip, port);

    println!("=== Submixr 虚拟音频端点（USB/IP 服务端）===");
    println!("  监听地址  : {address}");
    println!("  虚拟线缆  : {cables} 条");
    println!("  环形缓冲  : {latency_ms} ms");
    println!("  音频格式  : {SAMPLE_RATE} Hz / 2ch / 16-bit PCM");
    println!();

    // 设备由调用方持有（服务端只借用共享句柄），这样 App 侧可以随时读写音频数据面。
    let devices = match (1..=cables)
        .map(|n| Device::new(n, latency_ms))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(v) => v,
        Err(e) => {
            eprintln!("创建设备失败：{e}");
            return ExitCode::FAILURE;
        }
    };

    let mut cfg = ServerConfig::from_owned_devices(devices);
    cfg.address = address;
    cfg.verbose = verbose;

    let server = match Server::new(cfg) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("创建服务端失败：{e}");
            return ExitCode::FAILURE;
        }
    };

    let bound = match server.bind() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("绑定 {address} 失败：{e}");
            eprintln!("提示：端口被占用？试试 --port 3241");
            return ExitCode::FAILURE;
        }
    };
    println!("✓ 已绑定 {bound}");
    println!();
    println!("下一步（另开一个终端）：");
    println!("  usbip list -r 127.0.0.1");
    println!("  usbip attach -r 127.0.0.1 -b 1-1");
    println!("  然后打开 Windows 声音设置，应出现 `{}`", submixr_virt::product_name(1));
    println!();
    println!("按 Ctrl+C 退出");
    println!();

    let shutdown = Arc::new(AtomicBool::new(false));
    let _ = install_ctrlc(Arc::clone(&server), Arc::clone(&shutdown));

    match server.serve(shutdown) {
        Ok(()) => {
            println!("服务端已停止");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("服务端异常退出：{e}");
            ExitCode::FAILURE
        }
    }
}

/// 极简 Ctrl+C 处理（不引入外部 crate）。
fn install_ctrlc(server: Arc<Server>, shutdown: Arc<AtomicBool>) -> Result<(), ()> {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        static CTRL_CTX: OnceLock<(Arc<Server>, Arc<AtomicBool>)> = OnceLock::new();
        let _ = CTRL_CTX.set((server, shutdown));

        extern "system" fn handler(_ctrl_type: u32) -> i32 {
            if let Some((srv, flag)) = CTRL_CTX.get() {
                srv.wake_shutdown(flag);
            }
            1 // TRUE — 已处理
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn SetConsoleCtrlHandler(
                handler: Option<extern "system" fn(u32) -> i32>,
                add: i32,
            ) -> i32;
        }

        unsafe {
            SetConsoleCtrlHandler(Some(handler), 1);
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = shutdown;
        Ok(())
    }
}
