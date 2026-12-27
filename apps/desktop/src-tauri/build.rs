use std::path::PathBuf;

fn main() {
    tauri_build::build();
    compile_wireless_battery_bridge();
}

/// 编译来自 krisgfx9/Wireless-Device-Battery-Monitor（GPL-3.0）的全设备驱动核心为静态库。
fn compile_wireless_battery_bridge() {
    let base = PathBuf::from("third_party/wireless-battery");
    let src_dir = base.join("src");
    let drivers_dir = src_dir.join("drivers");
    let stubs_dir = base.join("submixr_stubs");
    let bridge_cpp = base.join("submixr_battery_bridge.cpp");

    println!("cargo:rerun-if-changed={}", base.display());

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .include(&base)
        .include(&src_dir)
        .include(&drivers_dir)
        .include(&stubs_dir)
        .file(src_dir.join("devices.cpp"))
        .file(src_dir.join("hid.cpp"))
        .file(&bridge_cpp);

    let mut driver_files: Vec<PathBuf> = std::fs::read_dir(&drivers_dir)
        .expect("读取 third_party/wireless-battery/src/drivers 目录失败")
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("cpp"))
        .collect();
    driver_files.sort();
    for file in driver_files {
        build.file(file);
    }

    build
        .flag_if_supported("/std:c++17")
        .flag_if_supported("/EHsc")
        .flag_if_supported("/utf-8")
        .flag_if_supported("/MP")
        .flag_if_supported("/permissive-")
        .flag_if_supported("/w")
        .define("NOMINMAX", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("_UNICODE", None)
        .define("UNICODE", None)
        .define("_WIN32_WINNT", "0x0A00")
        .define("WINVER", "0x0A00")
        .warnings(false);

    build.compile("submixr_wireless_battery");

    // 仅链接 Windows SDK 自带系统库，零外部第三方 DLL 依赖
    for lib in [
        "hid",
        "setupapi",
        "cfgmgr32",
        "ole32",
        "oleaut32",
        "advapi32",
        "user32",
        "runtimeobject",
        "ws2_32",
        "bluetoothapis",
        "bcrypt",
        "version",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
