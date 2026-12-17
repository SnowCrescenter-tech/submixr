//! 安装/卸载向导核心后台流程：文件部署、驱动安装/卸载、注册表与配置清理。

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use tauri::{Emitter, Manager};

use crate::driver_status;
use crate::platform::process::{terminate_processes_by_name, CREATE_NO_WINDOW};

use super::dto::{
    InstallRequestDto, InstallerProgressEvent, InstallerProgressSnapshot, UninstallRequestDto,
};
use super::ps_runner::run_powershell_streaming;
use super::win32_ops::{
    append_installer_log_line, copy_dir_flat, create_shortcuts, delete_uninstall_registry,
    estimate_dir_size_kb, query_other_uninstall_string, remove_shortcuts,
    write_uninstall_registry,
};

/// 向导运行时共享状态。
pub(super) struct WizardState {
    pub(super) mode: String,
    pub(super) version: String,
    pub(super) stage_dir: Option<PathBuf>,
    pub(super) install_dir: PathBuf,
    pub(super) busy: AtomicBool,
    pub(super) final_install_dir: Mutex<PathBuf>,
    pub(super) progress: Mutex<InstallerProgressSnapshot>,
}

/// 记录向导日志、更新内存快照并向前端推送 `installer-progress` 事件。
pub(super) fn emit_progress(
    app: &tauri::AppHandle,
    kind: &str,
    percent: u8,
    step_title: &str,
    message: &str,
    driver_installed: Option<bool>,
    warning: Option<String>,
) {
    append_installer_log_line(kind, percent, step_title, message);
    if let Some(st) = app.try_state::<std::sync::Arc<WizardState>>() {
        if let Ok(mut guard) = st.progress.lock() {
            guard.record(
                kind,
                percent,
                step_title,
                message,
                driver_installed,
                warning.clone(),
            );
        }
    }
    let _ = app.emit(
        "installer-progress",
        InstallerProgressEvent {
            kind: kind.to_string(),
            percent,
            step_title: step_title.to_string(),
            message: message.to_string(),
            driver_installed,
            warning,
        },
    );
}

/// 根据安装驱动脚本的结果计算最终驱动状态及提示文案。
fn deploy_driver_during_install(
    app: &tauri::AppHandle,
    stage_dir: &Path,
    target_dir: &Path,
    dst_driver: &Path,
    version: &str,
    size_kb: u32,
) -> (bool, Option<String>) {
    emit_progress(
        app,
        "running",
        68,
        "正在部署虚拟音频驱动",
        "即将校验微软数字签名并配置虚拟音频驱动（USB 设备将短暂重连）…",
        None,
        None,
    );
    let script_path = dst_driver.join("Install-Driver.ps1");
    let chosen_script = if script_path.exists() {
        script_path
    } else {
        stage_dir.join("Install-Driver.ps1")
    };

    if !chosen_script.exists() {
        let _ = write_uninstall_registry(target_dir, version, size_kb, false);
        return (
            false,
            Some("安装源缺少驱动部署脚本，虚拟音频驱动未安装（单设备控音仍可用）。".into()),
        );
    }

    match run_powershell_streaming(
        app,
        72,
        "正在部署虚拟音频驱动",
        &chosen_script,
        &["-DriverDir", &dst_driver.to_string_lossy()],
    ) {
        Ok((0, _)) => {
            let health = driver_status::probe_driver_health();
            let ok = health.service_registered && health.vhci_interface_present;
            let _ = write_uninstall_registry(target_dir, version, size_kb, ok);
            if ok {
                emit_progress(
                    app,
                    "log",
                    96,
                    "正在部署虚拟音频驱动",
                    "虚拟音频驱动与系统自检全部通过，USB 设备已恢复就绪。",
                    Some(true),
                    None,
                );
                (true, None)
            } else {
                let msg = format!(
                    "驱动部署脚本已执行，但在线设备接口尚未就绪（{}）。可尝试重启电脑或在设置中点击「一键修复」。",
                    health.summary
                );
                emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
                (false, Some(msg))
            }
        }
        Ok((code, summary)) => {
            let _ = write_uninstall_registry(target_dir, version, size_kb, false);
            let msg = match code {
                3 => "虚拟音频驱动包已写入系统，但缺少最新版 Microsoft Visual C++ Redistributable (x64) 运行库。请安装微软官方 VC++ x64 运行库后在 Submixr 设置中重试。".to_string(),
                4 => {
                    let reason = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("原因：{s}"))
                        .unwrap_or_else(|| "请展开下方安装日志查看明细。".to_string());
                    format!("虚拟音频驱动节点自检未通过（{reason}）。您仍可使用单设备音控，或重启后在设置中点击「一键修复」。")
                }
                5 => "虚拟音频驱动已完成部署，需要重启电脑以激活虚拟音频通道（单设备音量与切换当前可直接使用）。".to_string(),
                6 => "USB 启动盘安全预检未通过，已自动阻止虚拟音频驱动安装（主程序基础版仍可正常使用）。".to_string(),
                _ => {
                    let reason = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("：{s}"))
                        .unwrap_or_else(|| "（请点击下方「查看安装日志」或「打开日志文件夹」排查）".to_string());
                    format!("虚拟音频驱动未能完成安装（错误码 {code}）{reason}。单应用控音与默认设备切换不受影响。")
                }
            };
            let pct = if code == 5 { 95 } else { 94 };
            emit_progress(app, "log", pct, "正在部署虚拟音频驱动", &msg, Some(false), None);
            (false, Some(msg))
        }
        Err(e) => {
            let _ = write_uninstall_registry(target_dir, version, size_kb, false);
            let msg = format!("启动驱动部署任务失败：{e}");
            emit_progress(app, "log", 94, "正在部署虚拟音频驱动", &msg, Some(false), None);
            (false, Some(msg))
        }
    }
}

/// 后台安装工作流（停止旧进程 -> 拷贝文件 -> 建快捷方式/卸载表 -> 可选安装驱动）。
pub(super) fn execute_install(
    app: &tauri::AppHandle,
    stage_dir: &Path,
    target_dir: &Path,
    version: &str,
    req: &InstallRequestDto,
) -> Result<(), String> {
    emit_progress(
        app,
        "running",
        10,
        "正在停止旧版进程",
        "检查并结束运行中的 Submixr 主程序…",
        None,
        None,
    );
    let killed = terminate_processes_by_name("submixr-desktop.exe", true);
    if killed > 0 {
        emit_progress(
            app,
            "log",
            14,
            "正在停止旧版进程",
            &format!("已安全退出 {killed} 个正在运行的 Submixr 实例。"),
            None,
            None,
        );
    }

    emit_progress(
        app,
        "running",
        28,
        "正在复制应用程序文件",
        &format!("目标路径：{}", target_dir.display()),
        None,
        None,
    );
    std::fs::create_dir_all(target_dir)
        .map_err(|e| format!("无法创建安装目录 {}：{e}", target_dir.display()))?;

    let main_src = stage_dir.join("submixr-desktop.exe");
    let main_dst = target_dir.join("submixr-desktop.exe");
    if !main_src.exists() {
        return Err(format!("安装包缺少核心主程序：{}", main_src.display()));
    }
    std::fs::copy(&main_src, &main_dst)
        .map_err(|e| format!("复制主程序失败（请确认无杀毒拦截）：{e}"))?;

    for (src_name, dst_name) in [
        ("README.txt", "Submixr-README.txt"),
        ("THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"),
        ("LICENSE.txt", "LICENSE.txt"),
        ("UsbBootGuard.ps1", "UsbBootGuard.ps1"),
    ] {
        let s = stage_dir.join(src_name);
        if s.exists() {
            let _ = std::fs::copy(&s, target_dir.join(dst_name));
        }
    }

    let stage_driver = stage_dir.join("driver");
    let dst_driver = target_dir.join("driver");
    // 仅在勾选安装虚拟驱动时才部署 driver\ 驱动载荷；基础版安装严格跳过拷贝，杜绝后续从主程序误触发驱动安装
    if req.install_driver && stage_driver.is_dir() {
        copy_dir_flat(&stage_driver, &dst_driver)?;
        let install_ps1 = stage_dir.join("Install-Driver.ps1");
        if install_ps1.exists() {
            let _ = std::fs::copy(&install_ps1, dst_driver.join("Install-Driver.ps1"));
        }
        let guard_ps1 = stage_dir.join("UsbBootGuard.ps1");
        if guard_ps1.exists() {
            let _ = std::fs::copy(&guard_ps1, dst_driver.join("UsbBootGuard.ps1"));
        }
        emit_progress(
            app,
            "log",
            42,
            "正在复制应用程序文件",
            "已同步驱动验证集与安全校验脚本至 driver\\ 子目录。",
            None,
            None,
        );
    } else if !req.install_driver {
        emit_progress(
            app,
            "log",
            42,
            "正在复制应用程序文件",
            "当前为基础版安装，已跳过拷贝虚拟音频驱动载荷目录。",
            None,
            None,
        );
    }

    emit_progress(
        app,
        "running",
        52,
        "正在创建快捷方式与卸载入口",
        "写入开始菜单与控制面板 64 位注册表…",
        None,
        None,
    );
    let _ = std::fs::remove_file(target_dir.join("Uninstall.exe"));
    create_shortcuts(target_dir, req.create_desktop_shortcut)?;

    let size_kb = estimate_dir_size_kb(target_dir);
    let preexisting_driver = driver_status::detect_driver_installed();
    write_uninstall_registry(target_dir, version, size_kb, preexisting_driver)?;

    let (final_driver_ok, warning_msg) = if req.install_driver {
        deploy_driver_during_install(app, stage_dir, target_dir, &dst_driver, version, size_kb)
    } else {
        emit_progress(
            app,
            "log",
            90,
            "跳过虚拟音频驱动",
            "未勾选虚拟音频驱动；可稍后重新运行安装程序补充安装。",
            Some(preexisting_driver),
            None,
        );
        (preexisting_driver, None)
    };

    emit_progress(
        app,
        "done",
        100,
        "安装已完成",
        "Submixr 已成功安装并就绪。",
        Some(final_driver_ok),
        warning_msg,
    );
    Ok(())
}

/// 后台卸载工作流（停止主程序 -> 可选卸载驱动 -> 移除快捷方式/注册表/自启/用户配置 -> 删除安装目录）。
pub(super) fn execute_uninstall(
    app: &tauri::AppHandle,
    install_dir: &Path,
    req: &UninstallRequestDto,
) -> Result<(), String> {
    emit_progress(
        app,
        "running",
        12,
        "正在停止运行中的 Submixr",
        "准备清理安装目录与快捷方式…",
        None,
        None,
    );
    let _ = terminate_processes_by_name("submixr-desktop.exe", true);

    let mut warning_msg: Option<String> = None;
    if req.uninstall_driver {
        emit_progress(
            app,
            "running",
            32,
            "正在卸载虚拟音频驱动",
            "正在断开虚拟音频通道并从系统卸载驱动组件（USB 设备将短暂重连）…",
            None,
            None,
        );
        let ps = install_dir.join("driver").join("Install-Driver.ps1");
        let drv_dir = install_dir.join("driver");
        if ps.exists() && drv_dir.is_dir() {
            match run_powershell_streaming(
                app,
                48,
                "正在卸载虚拟音频驱动",
                &ps,
                &["-Uninstall", "-DriverDir", &drv_dir.to_string_lossy()],
            ) {
                Ok((0, _)) => {
                    emit_progress(
                        app,
                        "log",
                        60,
                        "正在卸载虚拟音频驱动",
                        "已卸载 Submixr 关联虚拟音频驱动。",
                        None,
                        None,
                    );
                }
                Ok((code, summary)) => {
                    let tail = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("（{s}）"))
                        .unwrap_or_default();
                    warning_msg = Some(format!(
                        "驱动卸载返回状态码 {code}{tail}，可在设备管理器或日志中确认。"
                    ));
                }
                Err(e) => {
                    warning_msg = Some(format!("驱动卸载执行异常：{e}"));
                }
            }
        } else if let Some(uninst) =
            query_other_uninstall_string("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\usbip-win2")
        {
            emit_progress(
                app,
                "log",
                48,
                "正在卸载虚拟音频驱动",
                &format!("执行：{uninst}"),
                None,
                None,
            );
            let _ = Command::new("cmd.exe")
                .args(["/C", &uninst])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        } else {
            emit_progress(
                app,
                "log",
                55,
                "正在卸载虚拟音频驱动",
                "未检测到可卸载的驱动脚本与记录，已跳过。",
                None,
                None,
            );
        }
    }

    emit_progress(
        app,
        "running",
        72,
        "正在移除快捷方式与注册表",
        "清理开始菜单、公共桌面快捷方式与程序列表项…",
        None,
        None,
    );
    remove_shortcuts();
    delete_uninstall_registry();
    crate::system_startup::cleanup_autostart_on_uninstall();

    if req.purge_config {
        emit_progress(
            app,
            "running",
            84,
            "正在清理用户配置",
            "清除路由记忆、均衡器设定与日志目录…",
            None,
            None,
        );
        if let Ok(appdata) = std::env::var("APPDATA") {
            let _ = std::fs::remove_dir_all(PathBuf::from(appdata).join("Submixr"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let _ = std::fs::remove_dir_all(PathBuf::from(local).join("Submixr"));
        }
    }

    emit_progress(
        app,
        "running",
        92,
        "正在删除安装目录",
        &format!("清理 {}", install_dir.display()),
        None,
        None,
    );
    if install_dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(install_dir) {
            warning_msg = Some(match warning_msg {
                Some(prev) => format!("{prev}；目录仍有残余文件被系统占用：{e}"),
                None => format!(
                    "部分文件正在被系统短暂占用，重启后可手动清理 {}：{e}",
                    install_dir.display()
                ),
            });
        }
    }

    emit_progress(
        app,
        "done",
        100,
        "卸载已完成",
        "Submixr 已从当前计算机移除。",
        Some(false),
        warning_msg,
    );
    Ok(())
}
