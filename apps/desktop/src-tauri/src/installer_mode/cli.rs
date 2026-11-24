//! 安装/卸载向导 CLI 解析、卸载自举拷贝与临时清理。

use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::PCWSTR;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::platform::process::{is_process_elevated, CREATE_NO_WINDOW};
use crate::platform::win_str::to_wide;

use super::win32_ops::query_reg_install_location;

use std::os::windows::process::CommandExt;

/// 安装/卸载 CLI 运行形态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallerCli {
    /// `--setup-stage <stage_dir> [--version <ver>]`
    Install {
        /// 自解压释放目录。
        stage_dir: PathBuf,
        /// 目标版本号。
        version: String,
    },
    /// `--uninstall-mode`：从安装目录自举拷贝至临时路径后退出。
    UninstallBootstrap,
    /// `--uninstall-runner <install_dir>`：临时副本实际执行卸载 UI。
    UninstallRun {
        /// 原安装目录。
        install_dir: PathBuf,
    },
}

/// 从命令行参数识别向导模式（未匹配返回 `None`，进入正常托盘产品模式）。
#[must_use]
pub fn parse_installer_cli(args: &[String]) -> Option<InstallerCli> {
    if let Some(pos) = args.iter().position(|a| a == "--setup-stage") {
        if let Some(dir) = args.get(pos + 1).filter(|s| !s.trim().is_empty()) {
            let version = args
                .iter()
                .position(|a| a == "--version")
                .and_then(|i| args.get(i + 1))
                .cloned()
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            return Some(InstallerCli::Install {
                stage_dir: PathBuf::from(dir),
                version,
            });
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--uninstall-runner") {
        if let Some(dir) = args.get(pos + 1).filter(|s| !s.trim().is_empty()) {
            return Some(InstallerCli::UninstallRun {
                install_dir: PathBuf::from(dir),
            });
        }
    }
    if args.iter().any(|a| a == "--uninstall-mode") {
        return Some(InstallerCli::UninstallBootstrap);
    }
    None
}

/// 复制自身到 `%TEMP%` 并（必要时 UAC 提权）拉起 `--uninstall-runner`，随后立刻退出释放目录文件锁。
pub(super) fn run_uninstall_bootstrap() {
    let cur_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[uninstall] 读取当前可执行路径失败：{e}");
            return;
        }
    };
    let install_dir = cur_exe
        .parent()
        .map(Path::to_path_buf)
        .or_else(query_reg_install_location)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Submixr"));

    let temp_exe = std::env::temp_dir().join(format!("Submixr-Uninstall-{}.exe", std::process::id()));
    if let Err(e) = std::fs::copy(&cur_exe, &temp_exe) {
        eprintln!("[uninstall] 拷贝卸载辅助程序至临时目录失败：{e}");
        return;
    }

    let params = format!("--uninstall-runner \"{}\"", install_dir.display());
    if is_process_elevated() {
        let _ = Command::new(&temp_exe)
            .arg("--uninstall-runner")
            .arg(&install_dir)
            .spawn();
    } else {
        let verb = to_wide("runas");
        let file = to_wide(&temp_exe.to_string_lossy());
        let args = to_wide(&params);
        // SAFETY: 宽串生命周期覆盖本次 ShellExecuteW 调用。
        let rc = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR(args.as_ptr()),
                None,
                SW_SHOWNORMAL,
            )
        };
        if (rc.0 as isize) <= 32 {
            let _ = std::fs::remove_file(&temp_exe);
        }
    }
}

/// 计划延迟删除位于 `%TEMP%` 的 `Submixr-Uninstall-*.exe` 自身临时副本。
pub(super) fn schedule_self_temp_cleanup() {
    let Ok(cur) = std::env::current_exe() else {
        return;
    };
    let name = cur
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.starts_with("submixr-uninstall-") {
        let cmd = format!("ping -n 2 127.0.0.1 >nul & del /f /q \"{}\"", cur.display());
        let _ = Command::new("cmd.exe")
            .args(["/C", &cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}
