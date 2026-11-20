//! `submixr-profile` — 配方系统的真机 CLI（导出/导入/预设/记账）。
//!
//! # 这个工具验证什么
//!
//! M6 要求「配方导出/导入真机验证」。单元测试已经覆盖了序列化逻辑，
//! 但**真机验证**要求走真实文件系统、真实路径、真实用户操作流程。
//!
//! # 用法
//!
//! ```powershell
//! # 列出内置预设
//! cargo run --release -p submixr-audio --bin submixr-profile -- list
//!
//! # 导出某个预置到文件（这就是"分享给朋友"的动作）
//! cargo run --release -p submixr-audio --bin submixr-profile -- export 游戏开黑 out\game.submixr.json
//!
//! # 导入（验证 schema 检查 + 未知字段保留 + 校验警告）
//! cargo run --release -p submixr-audio --bin submixr-profile -- import out\game.submixr.json
//!
//! # 往返测试：导出 → 导入 → 再导出，两次内容必须逐字节相同
//! cargo run --release -p submixr-audio --bin submixr-profile -- roundtrip 游戏开黑
//!
//! # 路由持久化（M4 挂账 8）
//! cargo run --release -p submixr-audio --bin submixr-profile -- routes-demo
//! ```

use std::path::PathBuf;

use submixr_audio::fingerprint::DeviceFingerprint;
use submixr_audio::profile::{builtin_presets, Profile, SchemaCompat, SCHEMA_VERSION};
use submixr_audio::route_store::RouteStore;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");

    match cmd {
        "list" => cmd_list(),
        "export" => cmd_export(&args),
        "import" => cmd_import(&args),
        "roundtrip" => cmd_roundtrip(&args),
        "routes-demo" => cmd_routes_demo(),
        "schema" => {
            println!("当前支持的 schema_version = {SCHEMA_VERSION}");
            println!();
            println!("兼容性规则：");
            println!("  主版本不同 → 拒绝加载（有破坏性变更）");
            println!("  次版本低于本程序 → 接受（字段有默认值）");
            println!("  次版本高于本程序 → 接受 + 提示（可能忽略新特性）");
            std::process::ExitCode::SUCCESS
        }
        _ => {
            usage();
            std::process::ExitCode::SUCCESS
        }
    }
}

/// 列出内置预设。
fn cmd_list() -> std::process::ExitCode {
    let presets = builtin_presets();
    println!("=== 内置预设 {} 个 ===", presets.len());
    println!();

    for (i, p) in presets.iter().enumerate() {
        println!("[{}] {}", i + 1, p.profile_name);
        println!("    设备优先级 : {}", join_or(&p.device_priority, "无"));
        println!("    多路输出   : {}", if p.multi_out.enabled { "启用" } else { "关闭" });
        if p.multi_out.enabled {
            for b in &p.multi_out.branches {
                println!(
                    "      · {} 增益 {:.2} 延迟 {}ms",
                    b.device_alias, b.gain, b.delay_ms
                );
            }
        }
        println!(
            "    麦克风降噪 : {}",
            if p.dsp.mic_noise_suppression.enabled {
                format!("启用 {}%", p.dsp.mic_noise_suppression.mix_percent)
            } else {
                "关闭".into()
            }
        );
        println!("    设备 EQ    : {} 台", p.dsp.device_eq.len());
        println!("    自动化规则 : {} 条", p.automation_rules.len());
        let warnings = p.validate();
        if warnings.is_empty() {
            println!("    校验       : ✅ 无警告");
        } else {
            println!("    校验       : ⚠️ {} 条警告", warnings.len());
            for w in warnings {
                println!("      · {w}");
            }
        }
        println!();
    }

    std::process::ExitCode::SUCCESS
}

/// 导出预设或某个文件到目标路径。
fn cmd_export(args: &[String]) -> std::process::ExitCode {
    let name = args.get(1).map(|s| s.as_str()).unwrap_or("游戏开黑");
    let out = args
        .get(2)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("out/{name}.submixr.json")));

    let Some(p) = builtin_presets()
        .into_iter()
        .find(|p| p.profile_name == name || p.profile_name.contains(name))
    else {
        eprintln!("找不到预设「{name}」，用 list 查看可用的");
        return std::process::ExitCode::FAILURE;
    };

    match p.save_to(&out) {
        Ok(path) => {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            println!("✅ 已导出「{}」→ {}", p.profile_name, path.display());
            println!("   大小 {size} 字节");
            println!();
            println!("这个文件可以直接发给别人 —— 单文件、自包含、可人工阅读。");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("❌ 导出失败：{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// 导入文件。
fn cmd_import(args: &[String]) -> std::process::ExitCode {
    let Some(path) = args.get(1).map(PathBuf::from) else {
        eprintln!("用法: submixr-profile import <文件路径>");
        return std::process::ExitCode::FAILURE;
    };

    let raw_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

    match Profile::load_from(&path) {
        Ok((p, compat)) => {
            println!("✅ 已导入 {}", path.display());
            println!("   文件大小   : {raw_len} 字节");
            println!("   schema     : {}", p.schema_version);
            match &compat {
                SchemaCompat::Exact => println!("   版本兼容性 : ✅ 完全一致"),
                SchemaCompat::OlderReader { file, ours } => println!(
                    "   版本兼容性 : ⚠️ 文件为 {file}，本程序 {ours}（可能忽略新特性）"
                ),
            }
            println!("   配方名     : {}", p.profile_name);
            println!("   设备优先级 : {}", join_or(&p.device_priority, "无"));
            println!("   应用路由   : {} 条", p.app_routes.len());
            println!("   多路输出   : {}", if p.multi_out.enabled { "启用" } else { "关闭" });
            println!(
                "   麦克风降噪 : {}",
                if p.dsp.mic_noise_suppression.enabled {
                    format!("启用 {}%", p.dsp.mic_noise_suppression.mix_percent)
                } else {
                    "关闭".into()
                }
            );
            println!("   设备 EQ    : {} 台", p.dsp.device_eq.len());
            println!("   自动化规则 : {} 条", p.automation_rules.len());
            println!(
                "   未知字段   : {} 个（来自更新版本，已原样保留）",
                p.extra.len()
            );

            let warnings = p.validate();
            if warnings.is_empty() {
                println!("   内容校验   : ✅ 无警告");
            } else {
                println!("   内容校验   : ⚠️ {} 条警告", warnings.len());
                for w in warnings {
                    println!("      · {w}");
                }
            }
            println!();
            println!("注意：以上是**解析结果**，未应用到运行中的音频引擎。");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("❌ 导入失败：{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// 往返测试：导出 → 读回 → 再导出，逐字节比对。
///
/// 这是「配方可分享」的核心保证：如果往返不逐字节一致，
/// 说明有信息在序列化/反序列化中丢失，分享出去的配方会变形。
fn cmd_roundtrip(args: &[String]) -> std::process::ExitCode {
    let name = args.get(1).map(|s| s.as_str()).unwrap_or("");

    let targets: Vec<Profile> = builtin_presets()
        .into_iter()
        .filter(|p| name.is_empty() || p.profile_name.contains(name))
        .collect();

    if targets.is_empty() {
        eprintln!("没有匹配的预设");
        return std::process::ExitCode::FAILURE;
    }

    println!("=== 往返测试（导出 → 导入 → 再导出）===");
    println!();

    let dir = std::env::temp_dir().join(format!("submixr-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let mut failures = 0;
    for p in &targets {
        let f1 = dir.join(format!("{}-1.submixr.json", p.profile_name));
        let f2 = dir.join(format!("{}-2.submixr.json", p.profile_name));

        // 第一次导出（内存 → 文件）
        if let Err(e) = p.save_to(&f1) {
            eprintln!("❌「{}」第一次导出失败：{e}", p.profile_name);
            failures += 1;
            continue;
        }

        // 导入（文件 → 内存）
        let (back, compat) = match Profile::load_from(&f1) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("❌「{}」导入失败：{e}", p.profile_name);
                failures += 1;
                continue;
            }
        };

        // 第二次导出
        if let Err(e) = back.save_to(&f2) {
            eprintln!("❌「{}」第二次导出失败：{e}", p.profile_name);
            failures += 1;
            continue;
        }

        // 逐字节比对
        let a = std::fs::read(&f1).unwrap_or_default();
        let b = std::fs::read(&f2).unwrap_or_default();

        let struct_eq = *p == back;
        let byte_eq = a == b;
        let compat_ok = compat == SchemaCompat::Exact;

        if struct_eq && byte_eq && compat_ok {
            println!(
                "✅「{}」结构一致 + 逐字节一致（{} 字节）",
                p.profile_name,
                a.len()
            );
        } else {
            failures += 1;
            println!(
                "❌「{}」结构={struct_eq} 字节={byte_eq} 版本={compat_ok}",
                p.profile_name
            );
            if !byte_eq {
                println!("   第一次 {} 字节，第二次 {} 字节", a.len(), b.len());
            }
        }
    }

    let _ = std::fs::remove_dir_all(&dir);

    println!();
    if failures == 0 {
        println!("✅ 全部 {} 个预设往返逐字节一致", targets.len());
        std::process::ExitCode::SUCCESS
    } else {
        println!("❌ {failures} 个失败");
        std::process::ExitCode::FAILURE
    }
}

/// 路由持久化真机演示（M4 挂账 8）。
fn cmd_routes_demo() -> std::process::ExitCode {
    let path = RouteStore::default_path();
    println!("=== 路由持久化演示（M4 挂账 8）===");
    println!("落盘位置：{}", path.display());
    println!();

    // ---- 阶段 1：模拟"第一次运行，用户配了路由" ----
    println!("--- 阶段 1：模拟用户配置路由 ---");
    {
        let mut store = RouteStore::open(&path);
        println!("当前已有记忆 {} 条", store.len());

        store.remember(
            "chrome.exe",
            &DeviceFingerprint {
                endpoint_id: "{0.0.0.00000000}.{demo-1}".into(),
                container_id: "{demo-container-1}".into(),
                friendly_alias: "桌面有源音箱".into(),
            },
        );
        store.remember(
            "spotify.exe",
            &DeviceFingerprint {
                endpoint_id: "{0.0.0.00000000}.{demo-2}".into(),
                container_id: "{demo-container-2}".into(),
                friendly_alias: "头戴式游戏耳机".into(),
            },
        );
        store.remember(
            "discord.exe",
            &DeviceFingerprint {
                endpoint_id: "{0.0.0.00000000}.{demo-3}".into(),
                container_id: "{demo-container-3}".into(),
                friendly_alias: "头戴式游戏耳机".into(),
            },
        );

        for e in store.entries() {
            println!("  {} → {}", e.exe_name, e.fingerprint.friendly_alias);
        }

        match store.save() {
            Ok(()) => println!("✅ 已原子写盘（写临时文件 → rename）"),
            Err(e) => {
                eprintln!("❌ 写盘失败：{e}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }

    // ---- 阶段 2：模拟"进程重启" ----
    println!();
    println!("--- 阶段 2：模拟进程重启 ---");
    let store = RouteStore::open(&path);
    println!("重新打开后记忆 {} 条（这就是 M4 挂账 8 修复的效果）", store.len());

    let mut ok = true;
    for exe in ["chrome.exe", "spotify.exe", "discord.exe"] {
        match store.recall(exe) {
            Some(fp) => println!("  ✅ {exe} → {}", fp.friendly_alias),
            None => {
                println!("  ❌ {exe} 记忆丢失");
                ok = false;
            }
        }
    }

    // ---- 阶段 3：验证大小写不敏感 ----
    println!();
    println!("--- 阶段 3：大小写不敏感（Windows exe 名特性）---");
    match store.recall("CHROME.EXE") {
        Some(fp) => println!("  ✅ CHROME.EXE → {}（正确匹配）", fp.friendly_alias),
        None => {
            println!("  ❌ 大写形式无法匹配");
            ok = false;
        }
    }

    println!();
    if ok {
        println!("✅ 路由持久化真机通过：跨进程重启后记忆完整");
        println!();
        println!("提示：文件在 {}", path.display());
        println!("      可直接用记事本打开检查内容。");
        std::process::ExitCode::SUCCESS
    } else {
        println!("❌ 路由持久化未通过");
        std::process::ExitCode::FAILURE
    }
}

fn join_or(v: &[String], fallback: &str) -> String {
    if v.is_empty() {
        fallback.to_string()
    } else {
        v.join(" → ")
    }
}

fn usage() {
    println!(
        r#"submixr-profile — 配方系统 CLI（PRD §7.1）

用法:
  submixr-profile <命令> [参数]

命令:
  list                          列出内置预设及校验结果
  export <预设名> [输出路径]    导出配方（分享给别人的动作）
  import <文件路径>             导入配方（验证 schema + 未知字段保留）
  roundtrip [预设名]            往返测试：导出→导入→再导出，逐字节比对
  routes-demo                   路由持久化演示（M4 挂账 8）
  schema                        显示 schema 版本与兼容规则

示例:
  submixr-profile list
  submixr-profile export 游戏开黑 out\game.submixr.json
  submixr-profile import out\game.submixr.json
  submixr-profile roundtrip
  submixr-profile routes-demo"#
    );
}
