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
use crate::platform::win_str::{decode_console_bytes, to_wide};
use crate::storage::{config_dir, read_json_opt, write_json_atomic};

use super::dto::{BluetoothCodStatusDto, CodProfilePreset};
use super::radio::{decode_cod_fields, decode_cod_service_flags, describe_cod, format_cod_hex};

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
    pub recover_adapter: bool,
    pub backup_path: Option<PathBuf>,
    pub error_file: Option<PathBuf>,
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
    let (live_cod_major, live_cod_minor, live_cod_label, live_cod_hex, live_service_flags) =
        match live_raw {
            Some(raw) => {
                let (maj, min) = decode_cod_fields(raw);
                (
                    Some(maj),
                    Some(min),
                    describe_cod(maj, min),
                    format_cod_hex(raw),
                    decode_cod_service_flags(raw),
                )
            }
            None => (
                None,
                None,
                "未检测到蓝牙控制器".to_string(),
                String::new(),
                Vec::new(),
            ),
        };
    let pending_reload = compute_pending_reload(configured_preset, live_raw);
    let has_backup = cod_backup_path().is_file();

    BluetoothCodStatusDto {
        configured_preset,
        reg_cod_major,
        reg_cod_type,
        live_cod_raw: live_raw,
        live_cod_hex,
        live_service_flags,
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

/// 重载本机主蓝牙控制器 PowerShell 脚本（纯函数，便于测试校验）。
///
/// 1. 强制 UTF-8 控制台输出编码，避免中文 Windows 报错乱码；
/// 2. 仅匹配真实在位的 `USB/PCI/ACPI` 主控制器（不要求初始 `Status -eq 'OK'`，从而可拉起异常/禁用态控制器）；
/// 3. 优先通过系统原生 `pnputil /restart-device` 与 `/disable-device` + `/enable-device` 重载，
///    绕过 WMI/CIM `Disable-PnpDevice` 在 Intel/Realtek 蓝牙控制器上常见的 `Generic failure / 常规失败`；
/// 4. 通过 `try ... finally` 保证任何中断或异常后均重新启用控制器并确保 `bthserv` 运行；
/// 5. 若 `pnputil` 返回 `3010`（需重启系统生效），标记 `SUBMIXR_REBOOT_REQUIRED` 并正常返回，避免误判回滚。
#[must_use]
pub(super) fn build_reload_adapter_ps_script() -> &'static str {
    concat!(
        "$ErrorActionPreference='Stop';",
        "$OutputEncoding = [System.Text.UTF8Encoding]::new($false);",
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false);",
        "$pnputil = Join-Path $env:SystemRoot 'System32\\pnputil.exe';",
        "if (-not (Test-Path $pnputil)) { $pnputil = 'pnputil.exe' }",
        "$devs = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue | ",
        "Where-Object { $_.InstanceId -match '^(USB|PCI|ACPI)\\\\' -and ($_.Present -eq $true -or $null -eq $_.Present) });",
        "if ($devs.Count -eq 0) { throw '未找到可用的本机蓝牙主控制器（USB/PCI/ACPI）' }",
        "$failedMsg = $null;",
        "$rebootRequired = $false;",
        "try {",
        "  foreach ($d in $devs) {",
        "    if ($d.Status -ne 'OK') { continue }",
        "    $id = $d.InstanceId;",
        "    $out = (& $pnputil /restart-device $id 2>&1 | Out-String).Trim();",
        "    $rc = $LASTEXITCODE;",
        "    if ($rc -eq 0) { continue }",
        "    if ($rc -eq 3010) { $rebootRequired = $true; continue }",
        "    $outDis = (& $pnputil /disable-device $id 2>&1 | Out-String).Trim();",
        "    $rcDis = $LASTEXITCODE;",
        "    if ($rcDis -eq 0 -or $rcDis -eq 3010) {",
        "      if ($rcDis -eq 3010) { $rebootRequired = $true }",
        "      for ($w = 0; $w -lt 12; $w++) {",
        "        Start-Sleep -Milliseconds 300;",
        "        $cur = Get-PnpDevice -InstanceId $id -ErrorAction SilentlyContinue;",
        "        if (-not $cur -or $cur.Status -ne 'OK') { break }",
        "      }",
        "      continue;",
        "    }",
        "    try {",
        "      Disable-PnpDevice -InstanceId $id -Confirm:$false -ErrorAction Stop | Out-Null;",
        "      for ($w = 0; $w -lt 12; $w++) {",
        "        Start-Sleep -Milliseconds 300;",
        "        $cur = Get-PnpDevice -InstanceId $id -ErrorAction SilentlyContinue;",
        "        if (-not $cur -or $cur.Status -ne 'OK') { break }",
        "      }",
        "    } catch {",
        "      $detail = if ($outDis) { $outDis } elseif ($out) { $out } else { $_.Exception.Message };",
        "      $failedMsg = \"pnputil(restart=$rc,disable=$rcDis) 与 Disable-PnpDevice 均失败: $detail\";",
        "      break;",
        "    }",
        "  }",
        "} catch {",
        "  $failedMsg = $_.Exception.Message;",
        "} finally {",
        "  foreach ($d in $devs) {",
        "    $cur = Get-PnpDevice -InstanceId $d.InstanceId -ErrorAction SilentlyContinue;",
        "    if (-not $cur -or $cur.Status -ne 'OK') {",
        "      & $pnputil /enable-device $d.InstanceId 2>&1 | Out-Null;",
        "      if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3010) {",
        "        Enable-PnpDevice -InstanceId $d.InstanceId -Confirm:$false -ErrorAction SilentlyContinue | Out-Null;",
        "      }",
        "    }",
        "  }",
        "  Start-Sleep -Milliseconds 300;",
        "  $svc = Get-Service -Name 'bthserv' -ErrorAction SilentlyContinue;",
        "  if ($svc -and $svc.Status -ne 'Running') {",
        "    Start-Service -Name 'bthserv' -ErrorAction SilentlyContinue | Out-Null;",
        "  }",
        "}",
        "if ($failedMsg) { throw $failedMsg }",
        "$allOk = $false;",
        "for ($i = 0; $i -lt 30; $i++) {",
        "  $allOk = $true;",
        "  foreach ($d in $devs) {",
        "    $cur = Get-PnpDevice -InstanceId $d.InstanceId -ErrorAction SilentlyContinue;",
        "    if (-not $cur -or $cur.Status -ne 'OK') { $allOk = $false; break }",
        "  }",
        "  if ($allOk) { break }",
        "  Start-Sleep -Milliseconds 400;",
        "}",
        "if (-not $allOk) {",
        "  $bad = @($devs | ForEach-Object { $c = Get-PnpDevice -InstanceId $_.InstanceId -ErrorAction SilentlyContinue; if ($c) { \"$($c.FriendlyName):$($c.Status)\" } else { \"$($_.FriendlyName):Missing\" } });",
        "  throw ('蓝牙控制器未能恢复就绪: ' + ($bad -join '; '));",
        "}",
        "if ($rebootRequired) { Write-Output 'SUBMIXR_REBOOT_REQUIRED' }"
    )
}

/// 仅执行主蓝牙控制器恢复脚本（用于蓝牙栈异常或禁用后强行拉起）。
#[must_use]
pub(super) fn build_recover_adapter_ps_script() -> &'static str {
    concat!(
        "$ErrorActionPreference='Stop';",
        "$OutputEncoding = [System.Text.UTF8Encoding]::new($false);",
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false);",
        "$pnputil = Join-Path $env:SystemRoot 'System32\\pnputil.exe';",
        "if (-not (Test-Path $pnputil)) { $pnputil = 'pnputil.exe' }",
        "$devs = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue | ",
        "Where-Object { $_.InstanceId -match '^(USB|PCI|ACPI)\\\\' -and ($_.Present -eq $true -or $null -eq $_.Present) });",
        "if ($devs.Count -eq 0) { throw '未找到本机蓝牙主控制器' }",
        "foreach ($d in $devs) {",
        "  & $pnputil /enable-device $d.InstanceId 2>&1 | Out-Null;",
        "  Enable-PnpDevice -InstanceId $d.InstanceId -Confirm:$false -ErrorAction SilentlyContinue | Out-Null;",
        "}",
        "Start-Service -Name 'bthserv' -ErrorAction SilentlyContinue | Out-Null;",
        "$allOk = $false;",
        "for ($i = 0; $i -lt 24; $i++) {",
        "  $allOk = $true;",
        "  foreach ($d in $devs) {",
        "    $cur = Get-PnpDevice -InstanceId $d.InstanceId -ErrorAction SilentlyContinue;",
        "    if (-not $cur -or $cur.Status -ne 'OK') { $allOk = $false; break }",
        "  }",
        "  if ($allOk) { break }",
        "  Start-Sleep -Milliseconds 400;",
        "}",
        "if (-not $allOk) {",
        "  foreach ($d in $devs) {",
        "    & $pnputil /restart-device $d.InstanceId 2>&1 | Out-Null;",
        "    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3010) {",
        "      & $pnputil /disable-device $d.InstanceId 2>&1 | Out-Null;",
        "      Start-Sleep -Milliseconds 800;",
        "      & $pnputil /enable-device $d.InstanceId 2>&1 | Out-Null;",
        "    }",
        "  }",
        "  Start-Service -Name 'bthserv' -ErrorAction SilentlyContinue | Out-Null;",
        "  for ($i = 0; $i -lt 20; $i++) {",
        "    $allOk = $true;",
        "    foreach ($d in $devs) {",
        "      $cur = Get-PnpDevice -InstanceId $d.InstanceId -ErrorAction SilentlyContinue;",
        "      if (-not $cur -or $cur.Status -ne 'OK') { $allOk = $false; break }",
        "    }",
        "    if ($allOk) { break }",
        "    Start-Sleep -Milliseconds 400;",
        "  }",
        "}",
        "if (-not $allOk) {",
        "  $bad = @($devs | ForEach-Object { $c = Get-PnpDevice -InstanceId $_.InstanceId -ErrorAction SilentlyContinue; if ($c) { \"$($c.FriendlyName):$($c.Status)\" } else { \"$($_.FriendlyName):Missing\" } });",
        "  throw ('蓝牙适配器恢复失败: ' + ($bad -join '; '));",
        "}"
    )
}

/// 精简 PowerShell 报错文本，提取首段可读原因并过滤冗长脚本定位堆栈。
pub(super) fn summarize_ps_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let first_line = trimmed
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("+ ") && !line.starts_with("At ") && !line.starts_with("所在位置"))
        .unwrap_or(trimmed);
    first_line.chars().take(240).collect()
}

fn run_bt_powershell(script: &str, action_label: &str) -> Result<String, String> {
    let ps = resolve_64bit_powershell();
    let out = Command::new(&ps)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("启动 PowerShell {action_label}失败：{e}"))?;

    let stdout = decode_console_bytes(&out.stdout).trim().to_string();
    let stderr = decode_console_bytes(&out.stderr).trim().to_string();

    if !out.status.success() {
        let raw_msg = if stderr.is_empty() { &stdout } else { &stderr };
        let msg = summarize_ps_error(raw_msg);
        return Err(if msg.is_empty() {
            format!("{action_label}失败（退出码 {:?}）", out.status.code())
        } else {
            format!("{action_label}失败：{msg}")
        });
    }
    Ok(stdout)
}

/// 重载本机主蓝牙控制器（仅针对 `USB/PCI/ACPI` 总线节点，不触碰子设备和配对关系）。
pub fn reload_primary_bluetooth_adapter() -> Result<(), String> {
    let out = run_bt_powershell(build_reload_adapter_ps_script(), "重载蓝牙适配器")?;
    if out.contains("SUBMIXR_REBOOT_REQUIRED") {
        crate::debug_log::info(
            "bt",
            "蓝牙适配器重载返回 3010（需重启系统完成驱动重载），保留已写入的 CoD 注册表配置",
        );
    }
    Ok(())
}

/// 强制重新启用并恢复卡死/禁用态的主蓝牙控制器。
pub fn recover_primary_bluetooth_adapter() -> Result<(), String> {
    let _ = run_bt_powershell(build_recover_adapter_ps_script(), "恢复蓝牙适配器")?;
    Ok(())
}

/// 进程内提权执行注册表写入与可选重载；若非 `Default` 预设在线重载失败，则自动回滚默认并拉起蓝牙。
fn apply_cod_elevated_with_rollback(
    preset: CodProfilePreset,
    reload_adapter: bool,
    backup_path: &Path,
) -> Result<(), String> {
    apply_cod_registry_direct(preset, backup_path)?;
    if !reload_adapter {
        return Ok(());
    }
    if let Err(reload_err) = reload_primary_bluetooth_adapter() {
        if preset != CodProfilePreset::Default {
            crate::debug_log::warn(
                "bt",
                format!("CoD 重载失败（{reload_err}），自动回滚默认蓝牙设备类别并恢复适配器"),
            );
            let _ = apply_cod_registry_direct(CodProfilePreset::Default, backup_path);
            let _ = recover_primary_bluetooth_adapter();
            return Err(format!(
                "当前蓝牙驱动或固件不兼容该 CoD 伪装预设（{reload_err}），已自动恢复默认类别并重新拉起蓝牙适配器"
            ));
        }
        let _ = recover_primary_bluetooth_adapter();
        return Err(reload_err);
    }
    Ok(())
}

/// 生成提权子进程错误透传临时文件路径（Release 无控制台子系统下 `eprintln!` 会被丢弃）。
fn make_helper_error_file() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "submixr-bt-cod-err-{}-{stamp}.txt",
        std::process::id()
    ))
}

fn write_helper_error(path: Option<&Path>, msg: &str) {
    if let Some(p) = path {
        let _ = std::fs::write(p, msg.as_bytes());
    }
}

fn read_and_remove_helper_error(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let _ = std::fs::remove_file(path);
    text
}

/// 应用蓝牙 CoD 预设；若当前非管理员权限则通过 UAC 拉起自举子命令执行。
pub fn apply_cod_preset(preset: CodProfilePreset, reload_adapter: bool) -> Result<(), String> {
    let backup = cod_backup_path();
    if preset != CodProfilePreset::Default {
        let (cur_maj, cur_min) = read_registry_cod_values();
        ensure_backup_written_at(&backup, cur_maj, cur_min)?;
    }

    if is_process_elevated() {
        apply_cod_elevated_with_rollback(preset, reload_adapter, &backup)?;
    } else {
        let exe = std::env::current_exe().map_err(|e| format!("读取主程序路径失败：{e}"))?;
        let err_file = make_helper_error_file();
        let mut params = format!(
            "--apply-bt-cod --preset {} --backup \"{}\" --error-file \"{}\"",
            preset.as_str(),
            backup.display(),
            err_file.display()
        );
        if reload_adapter {
            params.push_str(" --reload-adapter");
        }
        let code_res = shell_execute_runas_wait(
            &exe,
            &params,
            SW_HIDE.0,
            60_000,
            "bt",
            "已取消管理员权限授权，未更改蓝牙设备类别",
            "应用蓝牙设备类别配置超时",
        );
        let helper_err = read_and_remove_helper_error(&err_file);
        let code = code_res?;
        if code != 0 {
            if code == 3 {
                return Err(match helper_err {
                    Some(detail) => format!(
                        "当前蓝牙驱动或固件不兼容该 CoD 伪装预设（{detail}），已自动回滚默认配置并恢复蓝牙适配器"
                    ),
                    None => "当前蓝牙驱动或固件不兼容该 CoD 伪装预设，已自动回滚默认配置并恢复蓝牙适配器"
                        .to_string(),
                });
            }
            return Err(match helper_err {
                Some(detail) => format!("应用蓝牙设备类别失败：{detail}"),
                None => format!("应用蓝牙设备类别失败（助手退出码 {code}）"),
            });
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

/// 恢复默认蓝牙类别并强行恢复异常/禁用态蓝牙适配器（带 UAC 自举）。
pub fn recover_bluetooth_adapter() -> Result<(), String> {
    let backup = cod_backup_path();
    if is_process_elevated() {
        let _ = apply_cod_registry_direct(CodProfilePreset::Default, &backup);
        recover_primary_bluetooth_adapter()?;
    } else {
        let exe = std::env::current_exe().map_err(|e| format!("读取主程序路径失败：{e}"))?;
        let err_file = make_helper_error_file();
        let params = format!(
            "--apply-bt-cod --preset default --reload-adapter --recover-adapter --backup \"{}\" --error-file \"{}\"",
            backup.display(),
            err_file.display()
        );
        let code_res = shell_execute_runas_wait(
            &exe,
            &params,
            SW_HIDE.0,
            60_000,
            "bt",
            "已取消管理员权限授权，未恢复蓝牙适配器",
            "恢复蓝牙适配器超时",
        );
        let helper_err = read_and_remove_helper_error(&err_file);
        let code = code_res?;
        if code != 0 {
            return Err(match helper_err {
                Some(detail) => format!("恢复蓝牙适配器失败：{detail}"),
                None => format!("恢复蓝牙适配器失败（助手退出码 {code}）"),
            });
        }
    }
    if backup.is_file() {
        let _ = std::fs::remove_file(&backup);
    }
    crate::debug_log::info("bt", "已完成蓝牙适配器默认类别恢复与控制器重拉起");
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
    let recover_adapter = args.iter().any(|a| a == "--recover-adapter");
    let backup_path = arg_val("--backup")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let error_file = arg_val("--error-file")
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    Some(ApplyCodCli {
        preset,
        reload_adapter,
        recover_adapter,
        backup_path,
        error_file,
    })
}

/// 执行提权子命令并退出，返回 OS 退出码（0 = 成功，3 = 重载不兼容已回滚）。
#[must_use]
pub fn run_apply_cod_cli(cli: &ApplyCodCli) -> i32 {
    let backup = cli.backup_path.clone().unwrap_or_else(cod_backup_path);
    let err_path = cli.error_file.as_deref();
    if cli.recover_adapter {
        let _ = apply_cod_registry_direct(CodProfilePreset::Default, &backup);
        return match recover_primary_bluetooth_adapter() {
            Ok(()) => 0,
            Err(e) => {
                write_helper_error(err_path, &e);
                eprintln!("[bt-cod-helper] {e}");
                2
            }
        };
    }
    if let Err(e) = apply_cod_registry_direct(cli.preset, &backup) {
        write_helper_error(err_path, &e);
        eprintln!("[bt-cod-helper] {e}");
        return 1;
    }
    if cli.reload_adapter {
        if let Err(reload_err) = reload_primary_bluetooth_adapter() {
            write_helper_error(err_path, &reload_err);
            eprintln!("[bt-cod-helper] {reload_err}");
            if cli.preset != CodProfilePreset::Default {
                let _ = apply_cod_registry_direct(CodProfilePreset::Default, &backup);
                let _ = recover_primary_bluetooth_adapter();
                return 3;
            }
            let _ = recover_primary_bluetooth_adapter();
            return 2;
        }
    }
    0
}
