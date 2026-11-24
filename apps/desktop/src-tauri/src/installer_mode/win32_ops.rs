//! 安装/卸载过程中的 Win32 注册表、COM 快捷方式、文件夹选择器与文件操作。

use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, KEY_WOW64_64KEY,
    REG_OPTION_NON_VOLATILE,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, IShellLinkW, SHCreateItemFromParsingName,
    ShellLink, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

use crate::platform::com::ComGuard;
use crate::platform::registry::{delete_reg_key, query_reg_sz, set_reg_dword, set_reg_sz};
use crate::platform::time::local_date_and_timestamp;
use crate::platform::win_str::to_wide;

use super::dto::format_uninstall_string;

const UNINSTALL_REG_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Submixr";

/// 将安装向导/脚本日志逐条追加写入 `%ProgramData%\Submixr\logs` 与 `%APPDATA%\Submixr\logs`。
pub(super) fn append_installer_log_line(
    kind: &str,
    percent: u8,
    step_title: &str,
    message: &str,
) {
    if message.trim().is_empty() {
        return;
    }
    let (date, ts, _) = local_date_and_timestamp();
    let clean = format!(
        "[{ts}][{percent}%][{kind}] {step_title}: {}",
        message.replace(['\r', '\n'], " ")
    );
    let mut dirs = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        dirs.push(PathBuf::from(pd).join("Submixr").join("logs"));
    }
    let app_logs = crate::debug_log::log_dir();
    if !dirs.contains(&app_logs) {
        dirs.push(app_logs);
    }
    for dir in dirs {
        if std::fs::create_dir_all(&dir).is_ok() {
            let file_path = dir.join(format!("installer-{date}.log"));
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file_path)
            {
                use std::io::Write as _;
                let _ = writeln!(f, "{clean}");
            }
        }
    }
}

/// 为当前安装流程准备可写的 WebView2 临时数据目录（规避管理员令牌写 `%LOCALAPPDATA%` 权限受限）。
pub(super) fn prepare_elevated_webview2_folder() -> Option<PathBuf> {
    let base = std::env::var("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base
        .join("Submixr")
        .join(format!("SetupWebView2-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dir);
        return Some(dir);
    }
    let fallback = std::env::temp_dir().join(format!("Submixr-SetupWV2-{}", std::process::id()));
    if std::fs::create_dir_all(&fallback).is_ok() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &fallback);
        return Some(fallback);
    }
    None
}

/// 将驱动目录中的常规文件平铺复制到目标目录。
pub(super) fn copy_dir_flat(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("创建目录 {} 失败：{e}", dst.display()))?;
    for entry in std::fs::read_dir(src)
        .map_err(|e| format!("读取驱动目录 {} 失败：{e}", src.display()))?
    {
        let entry = entry.map_err(|e| format!("遍历驱动文件失败：{e}"))?;
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name() {
                std::fs::copy(&p, dst.join(name))
                    .map_err(|e| format!("复制驱动文件 {} 失败：{e}", p.display()))?;
            }
        }
    }
    Ok(())
}

/// 递归估算安装目录字节数（换算为 KB，供控制面板 `EstimatedSize` 显示）。
pub(super) fn estimate_dir_size_kb(dir: &Path) -> u32 {
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file() {
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            } else if p.is_dir() {
                bytes += (estimate_dir_size_kb(&p) as u64) * 1024;
            }
        }
    }
    (bytes / 1024).min(u32::MAX as u64) as u32
}

/// 打开 Win32 原生文件夹选择对话框 (`IFileOpenDialog`)。
pub(super) fn pick_folder_dialog(initial_dir: &str) -> Option<String> {
    let _com = ComGuard::new_sta();
    // SAFETY: 本线程已初始化 STA COM；对话框指针、IShellItem 与 PWSTR 严格在本作用域释放。
    unsafe {
        let res = (|| -> windows::core::Result<Option<String>> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            let title = to_wide("选择 Submixr 安装目录");
            let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
            if !initial_dir.trim().is_empty() && Path::new(initial_dir).exists() {
                let wpath = to_wide(initial_dir);
                if let Ok(folder_item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wpath.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&folder_item);
                }
            }
            if dialog.Show(Some(HWND::default())).is_ok() {
                let item = dialog.GetResult()?;
                let pw: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH)?;
                let picked = pw.to_string().ok();
                CoTaskMemFree(Some(pw.0.cast()));
                return Ok(picked);
            }
            Ok(None)
        })();
        res.ok().flatten()
    }
}

fn all_users_start_menu_dir() -> PathBuf {
    let prog_data = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
    PathBuf::from(prog_data).join(r"Microsoft\Windows\Start Menu\Programs\Submixr")
}

fn public_desktop_lnk() -> PathBuf {
    let public = std::env::var("PUBLIC").unwrap_or_else(|_| r"C:\Users\Public".into());
    PathBuf::from(public).join(r"Desktop\Submixr.lnk")
}

/// 在全用户开始菜单（及可选公共桌面）创建 `.lnk` 快捷方式。
pub(super) fn create_shortcuts(install_dir: &Path, desktop_shortcut: bool) -> Result<(), String> {
    let start_dir = all_users_start_menu_dir();
    std::fs::create_dir_all(&start_dir)
        .map_err(|e| format!("创建开始菜单文件夹失败：{e}"))?;

    let exe = install_dir.join("submixr-desktop.exe");
    create_shell_shortcut(
        &start_dir.join("Submixr.lnk"),
        &exe,
        "",
        install_dir,
        "Submixr 音频控制与多路分发",
    )?;
    create_shell_shortcut(
        &start_dir.join("卸载 Submixr.lnk"),
        &exe,
        "--uninstall-mode",
        install_dir,
        "卸载 Submixr",
    )?;
    if desktop_shortcut {
        let _ = create_shell_shortcut(
            &public_desktop_lnk(),
            &exe,
            "",
            install_dir,
            "Submixr 音频控制与多路分发",
        );
    }
    Ok(())
}

/// 删除开始菜单目录与桌面快捷方式。
pub(super) fn remove_shortcuts() {
    let _ = std::fs::remove_dir_all(all_users_start_menu_dir());
    let _ = std::fs::remove_file(public_desktop_lnk());
}

fn create_shell_shortcut(
    lnk_path: &Path,
    target: &Path,
    arguments: &str,
    work_dir: &Path,
    description: &str,
) -> Result<(), String> {
    let _com = ComGuard::new_sta();
    // SAFETY: 本线程已初始化 STA COM；IShellLinkW / IPersistFile 参数均为有效 `\0` 结尾宽字符串。
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(ShellLink) 失败：{e}"))?;
        let w_target = to_wide(&target.to_string_lossy());
        let w_dir = to_wide(&work_dir.to_string_lossy());
        let w_args = to_wide(arguments);
        let w_desc = to_wide(description);

        link.SetPath(PCWSTR(w_target.as_ptr()))
            .map_err(|e| format!("SetPath 失败：{e}"))?;
        link.SetWorkingDirectory(PCWSTR(w_dir.as_ptr()))
            .map_err(|e| format!("SetWorkingDirectory 失败：{e}"))?;
        link.SetIconLocation(PCWSTR(w_target.as_ptr()), 0)
            .map_err(|e| format!("SetIconLocation 失败：{e}"))?;
        if !arguments.is_empty() {
            link.SetArguments(PCWSTR(w_args.as_ptr()))
                .map_err(|e| format!("SetArguments 失败：{e}"))?;
        }
        link.SetDescription(PCWSTR(w_desc.as_ptr()))
            .map_err(|e| format!("SetDescription 失败：{e}"))?;

        let pf: IPersistFile = link
            .cast()
            .map_err(|e| format!("QueryInterface(IPersistFile) 失败：{e}"))?;
        let w_lnk = to_wide(&lnk_path.to_string_lossy());
        pf.Save(PCWSTR(w_lnk.as_ptr()), true)
            .map_err(|e| format!("保存快捷方式 {} 失败：{e}", lnk_path.display()))?;
        Ok(())
    }
}

/// 在 64 位注册表视图下写入控制面板卸载信息项。
pub(super) fn write_uninstall_registry(
    install_dir: &Path,
    version: &str,
    estimated_size_kb: u32,
    driver_installed: bool,
) -> Result<(), String> {
    let subkey = to_wide(UNINSTALL_REG_SUBKEY);
    let mut hkey = HKEY::default();
    // SAFETY: 句柄在本函数结束前关闭。
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE | KEY_WOW64_64KEY,
            None,
            &mut hkey,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("写入 64 位卸载注册表项失败（错误码 {:?}）", status));
    }

    let install_loc = install_dir.display().to_string();
    let uninstall_str = format_uninstall_string(install_dir);
    let icon_str = install_dir.join("submixr-desktop.exe").display().to_string();

    set_reg_sz(hkey, "DisplayName", "Submixr");
    set_reg_sz(hkey, "DisplayVersion", version);
    set_reg_sz(hkey, "Publisher", "Submixr");
    set_reg_sz(hkey, "InstallLocation", &install_loc);
    set_reg_sz(hkey, "UninstallString", &uninstall_str);
    set_reg_sz(hkey, "DisplayIcon", &icon_str);
    set_reg_dword(hkey, "NoModify", 1);
    set_reg_dword(hkey, "NoRepair", 1);
    set_reg_dword(hkey, "EstimatedSize", estimated_size_kb);
    set_reg_dword(hkey, "USBIP_INSTALLED", u32::from(driver_installed));

    // SAFETY: 与 `RegCreateKeyExW` 成功返回配对关闭句柄。
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    Ok(())
}

/// 删除控制面板卸载注册表项。
pub(super) fn delete_uninstall_registry() {
    delete_reg_key(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY);
}

/// 查询注册表记录的既有安装目录。
pub(super) fn query_reg_install_location() -> Option<PathBuf> {
    query_reg_sz(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "InstallLocation", true)
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

/// 查询注册表记录的既有安装版本号。
pub(super) fn query_reg_display_version() -> Option<String> {
    query_reg_sz(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "DisplayVersion", true)
        .filter(|s| !s.trim().is_empty())
}

/// 查询第三方 64 位卸载注册表键值（用于兼容旧版驱动独立卸载器）。
pub(super) fn query_other_uninstall_string(subkey: &str) -> Option<String> {
    query_reg_sz(HKEY_LOCAL_MACHINE, subkey, "UninstallString", true)
        .filter(|s| !s.trim().is_empty())
}
