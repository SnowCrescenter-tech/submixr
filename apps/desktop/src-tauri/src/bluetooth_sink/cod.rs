//! 可选蓝牙耳机身份（Class of Device / CoD）注册表配置、安全备份与适配器重载。
//!
//! 用于兼容 Nintendo Switch 等严格筛选 `COD Major = Audio/Video` 设备类别的终端。
//! 写入 `HKLM\SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters` 需要管理员权限，
//! 普通权限下通过自举子命令 `--apply-bt-cod` 请求一次 UAC 授权执行。

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW,
    HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD, REG_OPTION_NON_VOLATILE,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::platform::process::{is_process_elevated, resolve_64bit_powershell, shell_execute_runas_wait, CREATE_NO_WINDOW};
use crate::platform::registry::query_reg_dword_ex;
use crate::platform::win_str::to_wide;
use crate::storage::{config_dir, read_json_opt, write_json_atomic};

use super::dto::{BluetoothCodStatusDto, CodProfilePreset};
use super::radio::{decode_cod_fields, describe_cod};

/// Windows 蓝牙端口驱动参数注册表路径（位于 `HKEY_LOCAL_MACHINE` 64 位视图）。
pub const BTHPORT_PARAMS_SUBKEY: &str = r"SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters";
/// 注册表键名：主要设备类别。
pub const VAL_COD_MAJOR: &str = "COD Major";
/// 注册表键名：次要设备类别。
pub const VAL_COD_TYPE: &str = "COD Type";

/// 首次修改前的原始注册表快照（用于安全还原）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodBackupRecord {
    pub had_major: bool,
    pub major: Option<u32>,
    pub had_type: bool,
    pub minor_type: Option<u32>,
}

/// 进程早期提权自举参数（`--apply-bt-cod`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyCodCli {
    pub preset: CodProfilePreset,
    pub reload_adapter: bool,
    pub backup_path: Option<PathBuf>,
}

/// CoD 原始配置备份文件路径（`%APPDATA%\Submixr\bt_cod_backup.json`）。
#[must_use]
pub fn cod_backup_path() -> PathBuf {
    config_dir().join("bt_cod_backup.json")
}

/// 读取当前注册表中的 `COD Major` 与 `COD Type`（64 位视图）。
#[must_use]
pub fn read_registry_cod_values() -> (Option<u32>, Option<u32>) {
    let major = query_reg_dword_ex(HKEY_LOCAL_MACHINE, BTHPORT_PARAMS_SUBKEY, VAL_COD_MAJOR, true);
    let minor_type =
        query_reg_dword_ex(HKEY_LOCAL_MACHINE, BTHPORT_PARAMS_SUBKEY, VAL_COD_TYPE, true);
    (major, minor_type)
}

/// 纯逻辑判断：根据注册表配置预设与硬件当前真实 24-bit CoD 判断是否待重启/重载生效。
#[must_use]
pub fn compute_pending_reload(preset: CodProfilePreset, live_raw: Option<u32>) -> bool {
    let Some(raw) = live_raw else {
        return false;
    };
    let (live_major, live_minor) = decode_cod_fields(raw);
    match preset.target_major_minor() {
        Some((target_major, target_minor)) => {
            u32::from(live_major) != target_major || u32::from(live_minor) != target_minor
        }
        None => live_major == 4,
    }
}

/// 组装完整的 CoD 配置与硬件实时比对状态 DTO。
#[must_use]
pub fn read_cod_status(live_raw: Option<u32>) -> BluetoothCodStatusDto {
    let (reg_cod_major, reg_cod_type) = read_registry_cod_values();
    let configured_preset = CodProfilePreset::from_registry_values(reg_cod_major, reg_cod_type);
    let (live_cod_major, live_cod_minor, live_cod_label) = match live_raw {
        Some(raw) => {
            let (maj, min) = decode_cod_fields(raw);
            (Some(maj), Some(min), describe_cod(maj, min))
        }
        None => (None, None, "未检测到蓝牙控制器".to_string()),
    };
    let pending_reload = compute_pending_reload(configured_preset, live_raw);
    let has_backup = cod_backup_path().is_file();

    BluetoothCodStatusDto {
        configured_preset,
        reg_cod_major,
        reg_cod_type,
        live_cod_raw: live_raw,
        live_cod_major,
        live_cod_minor,
        live_cod_label,
        pending_reload,
        has_backup,
    }
}

/// 首次修改前在当前用户配置目录原子保存一份原始注册表备份。
pub fn ensure_backup_written_at(path: &Path, major: Option<u32>, minor_type: Option<u32>) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    let rec = CodBackupRecord {
        had_major: major.is_some(),
        major,
        had_type: minor_type.is_some(),
        minor_type,
    };
    write_json_atomic(path, &rec, "蓝牙设备类别备份")
}

/// 按管理员权限向 `HKLM\...\BTHPORT\Parameters` 写入或删除单个 `REG_DWORD`。
fn write_or_delete_bth_dword(hkey: HKEY, name: &str, value: Option<u32>) -> Result<(), String> {
    let wname = to_wide(name);
    // SAFETY: `hkey` 为有效打开的注册表句柄，`wname` 与 4 字节数组覆盖调用生命周期。
    unsafe {
        match value {
            Some(v) => {
                let bytes = v.to_le_bytes();
                let rc = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_DWORD, Some(&bytes));
                if rc != ERROR_SUCCESS {
                    return Err(format!("写入注册表键值 {name} 失败（Win32={}）", rc.0));
                }
            }
            None => {
                let rc = RegDeleteValueW(hkey, PCWSTR(wname.as_ptr()));
                if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
                    return Err(format!("删除注册表键值 {name} 失败（Win32={}）", rc.0));
                }
            }
        }
    }
    Ok(())
}

/// 直接在当前（已提权）进程上下文应用注册表 CoD 目标值。
pub fn apply_cod_registry_direct(
    preset: CodProfilePreset,
    backup_path: &Path,
) -> Result<(), String> {
    let subkey_w = to_wide(BTHPORT_PARAMS_SUBKEY);
    // SAFETY: 在作用域末尾确保关闭 `hkey`，显式指定 `KEY_WOW64_64KEY` 防止 WOW64 重定向。
    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey_w.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            None,
            &mut hkey,
            None,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!(
                "打开蓝牙驱动注册表项失败（Win32={}，请确认已授予管理员权限）",
                rc.0
            ));
        }

        let res = match preset.target_major_minor() {
            Some((maj, min)) => {
                write_or_delete_bth_dword(hkey, VAL_COD_MAJOR, Some(maj))?;
                write_or_delete_bth_dword(hkey, VAL_COD_TYPE, Some(min))
            }
            None => {
                if let Some(backup) = read_json_opt::<CodBackupRecord>(backup_path) {
                    let maj = if backup.had_major { backup.major } else { None };
                    let min = if backup.had_type { backup.minor_type } else { None };
                    write_or_delete_bth_dword(hkey, VAL_COD_MAJOR, maj)?;
                    write_or_delete_bth_dword(hkey, VAL_COD_TYPE, min)
                } else {
                    write_or_delete_bth_dword(hkey, VAL_COD_MAJOR, None)?;
                    write_or_delete_bth_dword(hkey, VAL_COD_TYPE, None)
                }
            }
        };
        let _ = RegCloseKey(hkey);
        res
    }
}

/// 重载本机主蓝牙控制器（仅针对 `USB/PCI/ACPI` 总线节点，不触碰子设备和配对关系）。
pub fn reload_primary_bluetooth_adapter() -> Result<(), String> {
    let ps = resolve_64bit_powershell();
    let script = concat!(
        "$ErrorActionPreference='Stop';",
        "$devs = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue | ",
        "Where-Object { $_.InstanceId -match '^(USB|PCI|ACPI)\\\\' -and $_.Status -eq 'OK' });",
        "if ($devs.Count -eq 0) { throw '未找到可重载的本机蓝牙主控制器' }",
        "foreach ($d in $devs) { Disable-PnpDevice -InstanceId $d.InstanceId -Confirm:$false | Out-Null }",
        "Start-Sleep -Milliseconds 1500;",
        "foreach ($d in $devs) { Enable-PnpDevice -InstanceId $d.InstanceId -Confirm:$false | Out-Null }",
        "Start-Sleep -Milliseconds 1200;",
        "foreach ($d in $devs) { ",
        "  $cur = Get-PnpDevice -InstanceId $d.InstanceId -ErrorAction SilentlyContinue;",
        "  if (-not $cur -or $cur.Status -ne 'OK') { throw ('蓝牙控制器恢复失败: ' + $d.FriendlyName) }",
        "}"
    );
    let out = Command::new(&ps)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("启动 PowerShell 重载蓝牙适配器失败：{e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let msg = if stderr.is_empty() { stdout } else { stderr };
        return Err(if msg.is_empty() {
            format!("重载蓝牙适配器失败（退出码 {:?}）", out.status.code())
        } else {
            format!("重载蓝牙适配器失败：{msg}")
        });
    }
    Ok(())
}

/// 应用蓝牙 CoD 预设；若当前非管理员权限则通过 UAC 拉起自举子命令执行。
pub fn apply_cod_preset(preset: CodProfilePreset, reload_adapter: bool) -> Result<(), String> {
    let backup = cod_backup_path();
    if preset != CodProfilePreset::Default {
        let (cur_maj, cur_min) = read_registry_cod_values();
        ensure_backup_written_at(&backup, cur_maj, cur_min)?;
    }

    if is_process_elevated() {
        apply_cod_registry_direct(preset, &backup)?;
        if reload_adapter {
            reload_primary_bluetooth_adapter()?;
        }
    } else {
        let exe = std::env::current_exe().map_err(|e| format!("读取主程序路径失败：{e}"))?;
        let mut params = format!(
            "--apply-bt-cod --preset {} --backup \"{}\"",
            preset.as_str(),
            backup.display()
        );
        if reload_adapter {
            params.push_str(" --reload-adapter");
        }
        let code = shell_execute_runas_wait(
            &exe,
            &params,
            SW_HIDE.0,
            30_000,
            "bt",
            "已取消管理员权限授权，未更改蓝牙设备类别",
            "应用蓝牙设备类别配置超时",
        )?;
        if code != 0 {
            return Err(format!("应用蓝牙设备类别失败（助手退出码 {code}）"));
        }
    }

    if preset == CodProfilePreset::Default && backup.is_file() {
        let _ = std::fs::remove_file(&backup);
    }

    crate::debug_log::info(
        "bt",
        format!(
            "已应用蓝牙设备类别预设：preset={} reload_adapter={}",
            preset.as_str(),
            reload_adapter
        ),
    );
    Ok(())
}

/// 从命令行解析 `--apply-bt-cod` 提权自举参数。
#[must_use]
pub fn parse_apply_cod_cli(args: &[String]) -> Option<ApplyCodCli> {
    if !args.iter().any(|a| a == "--apply-bt-cod") {
        return None;
    }
    let arg_val = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let preset = arg_val("--preset")
        .and_then(|raw| CodProfilePreset::from_str_opt(&raw))?;
    let reload_adapter = args.iter().any(|a| a == "--reload-adapter");
    let backup_path = arg_val("--backup")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    Some(ApplyCodCli {
        preset,
        reload_adapter,
        backup_path,
    })
}

/// 执行提权子命令并退出，返回 OS 退出码（0 = 成功）。
#[must_use]
pub fn run_apply_cod_cli(cli: &ApplyCodCli) -> i32 {
    let backup = cli.backup_path.clone().unwrap_or_else(cod_backup_path);
    if let Err(e) = apply_cod_registry_direct(cli.preset, &backup) {
        eprintln!("[bt-cod-helper] {e}");
        return 1;
    }
    if cli.reload_adapter {
        if let Err(e) = reload_primary_bluetooth_adapter() {
            eprintln!("[bt-cod-helper] {e}");
            return 2;
        }
    }
    0
}
