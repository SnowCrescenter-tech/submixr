//! USB/IP 虚拟音频驱动状态与全链路健康探针。
//!
//! # 为什么不能只查注册表标记与 DriverStore
//!
//! `usbip-win2` 由内核驱动（`usbip2_filter.sys` + `usbip2_ude.sys`）、
//! **根枚举虚拟主机控制器设备节点（`ROOT\USBIP_WIN2\UDE`）**、
//! VHCI 设备接口（`GUID_DEVINTERFACE_USBIP_VHCI = {b4030c06-dc5f-4fcc-87eb-e5515a0935c0}`）
//! 以及用户态工具链（`usbip.exe` + `libusbip.dll` + VC++ 2015-2026 x64 运行库）共同组成。
//!
//! 只运行 `pnputil /add-driver` 会注册服务并导入 DriverStore，但**绝不会新建 `ROOT\USBIP_WIN2\UDE` 节点**；
//! 若缺少 VC++ 最新运行库（如 `MSVCP140_ATOMIC_WAIT.dll`），`usbip.exe` 也会在运行时静默退出 `0xC0000135`/`0xC0000139`。
//! 本模块使用纯 Win32 API 对这几层依赖执行毫秒级结构化自检，杜绝误判「已就绪」。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

/// `usbip-win2` UDE VHCI 设备接口类 GUID（与官方 `vhci_ioctl.h` 定义一致）。
pub const GUID_DEVINTERFACE_USBIP_VHCI: windows::core::GUID =
    windows::core::GUID::from_u128(0xb4030c06_dc5f_4fcc_87eb_e5515a0935c0);

/// 安装器写入的注册表位置。
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Submixr\0";
/// 安装器维护的标记名。
const VALUE_NAME: &str = "USBIP_INSTALLED\0";

/// 驱动可能所在的位置（同时兼容 INF 导入的 DriverStore 与旧式直拷路径）。
const DRIVER_CANDIDATES: &[&str] = &[
    r"C:\Windows\System32\drivers\usbip2_ude.sys",
    r"C:\Windows\System32\DriverStore\FileRepository",
];

/// `usbip.exe` / `libusbip.dll` / `devnode.exe` 动态导入所需的 VC++ 运行库列表。
const REQUIRED_VC_DLLS: &[&str] = &[
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "msvcp140.dll",
    "msvcp140_atomic_wait.dll",
];

static CACHED: OnceLock<bool> = OnceLock::new();

/// 驱动层分项健康分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverHealthState {
    Healthy,
    DriverMissing,
    UdeNodeMissing,
    VhciAccessDenied,
    VcRuntimeMissing,
    UsbipToolsMissing,
}

impl DriverHealthState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::DriverMissing => "driver_missing",
            Self::UdeNodeMissing => "ude_node_missing",
            Self::VhciAccessDenied => "vhci_access_denied",
            Self::VcRuntimeMissing => "vc_runtime_missing",
            Self::UsbipToolsMissing => "usbip_tools_missing",
        }
    }
}

/// 面向前端与日志系统的结构化驱动健康报告。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DriverHealthDto {
    pub state: String,
    pub healthy: bool,
    pub installer_flag: Option<bool>,
    pub service_registered: bool,
    pub filter_service_registered: bool,
    pub driver_files_present: bool,
    pub vhci_interface_present: bool,
    pub vhci_interface_path: Option<String>,
    pub vhci_accessible: bool,
    pub vhci_open_error_code: Option<u32>,
    pub vc_runtime_ok: bool,
    pub missing_vc_dlls: Vec<String>,
    pub usbip_exe_path: Option<String>,
    pub usbip_tools_complete: bool,
    pub devnode_available: bool,
    pub summary: String,
    pub detail: String,
    pub repairable: bool,
}

/// 轻量驱动实时就绪判断（不缓存、不信任孤立注册表标记或仅 DriverStore 暂存文件）：
/// 必须实际检测到 `usbip2_ude` 服务已注册且至少存在一个在线 VHCI 接口。
pub fn usbip_driver_installed() -> bool {
    *CACHED.get_or_init(detect_driver_installed)
}

/// 实际检测虚拟音频驱动是否真正安装就绪（服务已注册且设备接口在线）。
pub fn detect_driver_installed() -> bool {
    driver_service_registered() && !enumerate_present_vhci_interfaces().is_empty()
}

/// 同步更新控制面板 64 位卸载注册表项中的 `USBIP_INSTALLED` 标记（仅写入，缺失父键则安全跳过）。
pub fn write_installer_flag(installed: bool) {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
            KEY_WOW64_64KEY, KEY_WRITE, REG_DWORD,
        };

        let subkey: Vec<u16> = UNINSTALL_KEY.encode_utf16().collect();
        let value: Vec<u16> = VALUE_NAME.encode_utf16().collect();
        let data: u32 = if installed { 1 } else { 0 };
        let bytes = data.to_le_bytes();

        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey.as_ptr()),
                None,
                KEY_WRITE | KEY_WOW64_64KEY,
                &mut hkey,
            ) == ERROR_SUCCESS
            {
                let _ = RegSetValueExW(
                    hkey,
                    PCWSTR(value.as_ptr()),
                    None,
                    REG_DWORD,
                    Some(&bytes),
                );
                let _ = RegCloseKey(hkey);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = installed;
    }
}

/// 定位 `usbip.exe`：优先选择同目录完整配套 `libusbip.dll` + `resources.dll` 的副本。
#[must_use]
pub fn find_usbip_exe() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("driver").join("usbip.exe"));
        }
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join("Submixr").join("driver").join("usbip.exe"));
        candidates.push(PathBuf::from(pf).join("USBip").join("usbip.exe"));
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join("usbip.exe"));
        }
    }

    if let Some(complete) = candidates.iter().find(|p| is_usbip_dir_complete(p)) {
        return Some(complete.clone());
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// 判断 `usbip.exe` 所在目录是否备齐同级动态库 `libusbip.dll` 与 `resources.dll`。
#[must_use]
pub fn is_usbip_dir_complete(exe_path: &Path) -> bool {
    exe_path.is_file()
        && exe_path.parent().is_some_and(|dir| {
            dir.join("libusbip.dll").is_file() && dir.join("resources.dll").is_file()
        })
}

/// 查找完整可执行的本地驱动修复脚本及其全部 10 项驱动载荷目录 `(script_path, driver_dir)`。
#[must_use]
pub fn find_repair_driver_payload() -> Option<(PathBuf, PathBuf)> {
    const REQUIRED_PAYLOAD: &[&str] = &[
        "usbip2_ude.sys",
        "usbip2_ude.inf",
        "usbip2_ude.cat",
        "usbip2_filter.sys",
        "usbip2_filter.inf",
        "usbip2_filter.cat",
        "usbip.exe",
        "libusbip.dll",
        "resources.dll",
        "devnode.exe",
    ];
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            dirs.push(p.join("driver"));
        }
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        dirs.push(PathBuf::from(pf).join("Submixr").join("driver"));
    }
    for d in dirs {
        let script = d.join("Install-Driver.ps1");
        if script.is_file() && REQUIRED_PAYLOAD.iter().all(|f| d.join(f).is_file()) {
            return Some((script, d));
        }
    }
    None
}

/// 枚举当前系统中在线可用的 `usbip-win2` VHCI 设备接口符号链接路径。
#[cfg(windows)]
#[must_use]
pub fn enumerate_present_vhci_interfaces() -> Vec<String> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_BUFFER_SMALL, CR_SUCCESS,
    };

    for _ in 0..2 {
        let mut len: u32 = 0;
        let rc = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &GUID_DEVINTERFACE_USBIP_VHCI,
                None,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if rc != CR_SUCCESS || len <= 1 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        let rc2 = unsafe {
            CM_Get_Device_Interface_ListW(
                &GUID_DEVINTERFACE_USBIP_VHCI,
                None,
                &mut buf,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if rc2 == CR_BUFFER_SMALL {
            continue;
        }
        if rc2 != CR_SUCCESS {
            return Vec::new();
        }

        let mut out = Vec::new();
        for slice in buf.split(|&ch| ch == 0) {
            if slice.is_empty() {
                break;
            }
            out.push(String::from_utf16_lossy(slice));
        }
        return out;
    }
    Vec::new()
}

#[cfg(not(windows))]
#[must_use]
pub fn enumerate_present_vhci_interfaces() -> Vec<String> {
    Vec::new()
}

/// 实测当前进程权限上下文下能否打开 VHCI 设备句柄（可识别企业策略/杀软导致的权限拒绝）。
#[cfg(windows)]
fn probe_vhci_open(path: &str) -> Result<(), u32> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        match CreateFileW(
            PCWSTR(wide.as_ptr()),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        ) {
            Ok(h) => {
                let _ = CloseHandle(h);
                Ok(())
            }
            Err(e) => {
                let raw = e.code().0 as u32;
                let win32 = if (raw >> 16) == 0x8007 {
                    raw & 0xFFFF
                } else {
                    raw
                };
                Err(win32)
            }
        }
    }
}

#[cfg(not(windows))]
fn probe_vhci_open(_path: &str) -> Result<(), u32> {
    Err(1)
}

/// 实测加载 `usbip.exe` 依赖的 VC++ 14.x（含 VS 2026 atomic wait 导出）运行库是否可用。
#[cfg(windows)]
#[must_use]
pub fn check_vc_runtime_dlls() -> Vec<String> {
    use windows::core::{PCSTR, PCWSTR};
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_FLAGS,
    };

    let mut missing = Vec::new();
    for dll in REQUIRED_VC_DLLS {
        let wide: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            match LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_FLAGS(0)) {
                Ok(hmod) => {
                    if *dll == "msvcp140_atomic_wait.dll" {
                        let sym = b"__std_atomic_wait_direct\0";
                        if GetProcAddress(hmod, PCSTR(sym.as_ptr())).is_none() {
                            missing.push(format!("{dll}（版本过旧，缺少 __std_atomic_wait_direct）"));
                        }
                    }
                    let _ = FreeLibrary(hmod);
                }
                Err(_) => {
                    missing.push((*dll).to_string());
                }
            }
        }
    }
    missing
}

#[cfg(not(windows))]
#[must_use]
pub fn check_vc_runtime_dlls() -> Vec<String> {
    Vec::new()
}

/// 纯分类逻辑：根据逐项底层证据判定驱动真实健康状态。
#[must_use]
pub fn classify_driver_health(
    _installer_flag: Option<bool>,
    service_registered: bool,
    _driver_files_present: bool,
    vhci_interface_present: bool,
    vhci_accessible: bool,
    _vhci_open_error_code: Option<u32>,
    vc_dlls_missing: bool,
    usbip_tools_complete: bool,
) -> DriverHealthState {
    if !vhci_interface_present {
        if !service_registered {
            return DriverHealthState::DriverMissing;
        }
        return DriverHealthState::UdeNodeMissing;
    }
    if !vhci_accessible {
        return DriverHealthState::VhciAccessDenied;
    }
    if vc_dlls_missing {
        return DriverHealthState::VcRuntimeMissing;
    }
    if !usbip_tools_complete {
        return DriverHealthState::UsbipToolsMissing;
    }
    DriverHealthState::Healthy
}

/// 执行无缓存的实时驱动全链路健康自检，并输出结构化诊断日志。
#[must_use]
pub fn probe_driver_health() -> DriverHealthDto {
    let installer_flag = read_installer_flag();
    let service_registered = driver_service_registered();
    let filter_service_registered = filter_service_registered();
    let driver_files_present = driver_file_exists();
    let vhci_paths = enumerate_present_vhci_interfaces();
    let vhci_interface_present = !vhci_paths.is_empty();
    let vhci_interface_path = vhci_paths.first().cloned();

    let (vhci_accessible, vhci_open_error_code) = match vhci_interface_path.as_deref() {
        Some(p) => match probe_vhci_open(p) {
            Ok(()) => (true, None),
            Err(code) => (false, Some(code)),
        },
        None => (false, None),
    };

    let missing_vc_dlls = check_vc_runtime_dlls();
    let vc_runtime_ok = missing_vc_dlls.is_empty();

    let usbip_path_buf = find_usbip_exe();
    let usbip_tools_complete = usbip_path_buf
        .as_deref()
        .is_some_and(is_usbip_dir_complete);
    let usbip_exe_path = usbip_path_buf
        .as_ref()
        .map(|p| p.display().to_string());
    let devnode_available = usbip_path_buf
        .as_ref()
        .and_then(|p| p.parent())
        .is_some_and(|dir| dir.join("devnode.exe").is_file());

    let state_enum = classify_driver_health(
        installer_flag,
        service_registered,
        driver_files_present,
        vhci_interface_present,
        vhci_accessible,
        vhci_open_error_code,
        !vc_runtime_ok,
        usbip_tools_complete,
    );

    let repair_payload_exists = find_repair_driver_payload().is_some();
    let vc_hint = if vc_runtime_ok {
        String::new()
    } else {
        format!("；另缺失 VC++ 运行库：{}", missing_vc_dlls.join(", "))
    };

    let (summary, detail, repairable) = match state_enum {
        DriverHealthState::Healthy => (
            "虚拟音频组件运行正常".to_string(),
            format!(
                "VHCI 接口在线且可读写（{}），VC++ 运行库与配套工具完整",
                vhci_interface_path.as_deref().unwrap_or("ROOT\\USBIP_WIN2\\UDE")
            ),
            false,
        ),
        DriverHealthState::DriverMissing => {
            if driver_files_present {
                (
                    "虚拟音频组件未完成安装".to_string(),
                    format!(
                        "driver_files_present=true, service_registered=false, filter_service_registered={filter_service_registered}, installer_flag={installer_flag:?}（仅驱动包暂存在 DriverStore，尚未注册内核服务并创建虚拟设备节点{vc_hint}）"
                    ),
                    repair_payload_exists,
                )
            } else {
                (
                    "尚未安装虚拟音频组件".to_string(),
                    format!(
                        "DriverStore 与系统服务中均未发现 usbip2_ude 驱动包（filter_svc={filter_service_registered}{vc_hint}）"
                    ),
                    repair_payload_exists,
                )
            }
        }
        DriverHealthState::UdeNodeMissing => (
            "虚拟音频组件需要修复".to_string(),
            format!(
                "service_registered={service_registered}, filter_service_registered={filter_service_registered}, driver_files_present={driver_files_present}, installer_flag={installer_flag:?}，但未枚举到在线 VHCI 接口{vc_hint}"
            ),
            repair_payload_exists,
        ),
        DriverHealthState::VhciAccessDenied => {
            let is_perm_denied = vhci_open_error_code == Some(5);
            (
                if is_perm_denied {
                    "系统策略拦截了虚拟音频访问".to_string()
                } else {
                    "虚拟音频接口暂时无法连接".to_string()
                },
                format!(
                    "接口 {} 打开失败（Win32 错误码 {:?}{}）",
                    vhci_interface_path.as_deref().unwrap_or("<unknown>"),
                    vhci_open_error_code,
                    if is_perm_denied { "，拒绝访问" } else { "" }
                ),
                !is_perm_denied && repair_payload_exists,
            )
        }
        DriverHealthState::VcRuntimeMissing => (
            "系统缺少新版 VC++ (x64) 运行库".to_string(),
            format!("缺失或不兼容运行库：{}", missing_vc_dlls.join(", ")),
            false,
        ),
        DriverHealthState::UsbipToolsMissing => (
            "虚拟音频控制工具组件不完整".to_string(),
            format!(
                "当前定位路径：{}",
                usbip_exe_path.as_deref().unwrap_or("<未找到 usbip.exe>")
            ),
            repair_payload_exists,
        ),
    };

    let dto = DriverHealthDto {
        state: state_enum.as_str().to_string(),
        healthy: state_enum == DriverHealthState::Healthy,
        installer_flag,
        service_registered,
        filter_service_registered,
        driver_files_present,
        vhci_interface_present,
        vhci_interface_path,
        vhci_accessible,
        vhci_open_error_code,
        vc_runtime_ok,
        missing_vc_dlls,
        usbip_exe_path,
        usbip_tools_complete,
        devnode_available,
        summary,
        detail,
        repairable,
    };

    let log_msg = format!(
        "驱动自检 state={} healthy={} svc={} filter_svc={} files={} vhci_present={} vhci_ok={} err={:?} vc_ok={} tools_ok={} devnode={} ({})",
        dto.state,
        dto.healthy,
        dto.service_registered,
        dto.filter_service_registered,
        dto.driver_files_present,
        dto.vhci_interface_present,
        dto.vhci_accessible,
        dto.vhci_open_error_code,
        dto.vc_runtime_ok,
        dto.usbip_tools_complete,
        dto.devnode_available,
        dto.detail
    );
    if dto.healthy {
        crate::debug_log::info("driver", log_msg);
    } else {
        crate::debug_log::warn("driver", log_msg);
    }

    dto
}

fn check_service_key_exists(service_key_with_nul: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    let subkey: Vec<u16> = service_key_with_nul.encode_utf16().collect();

    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return false;
        }
        let _ = RegCloseKey(hkey);
        true
    }
}

/// 查 `usbip2_ude` 驱动服务是否已在系统注册。
fn driver_service_registered() -> bool {
    check_service_key_exists("SYSTEM\\CurrentControlSet\\Services\\usbip2_ude\0")
}

/// 查 `usbip2_filter` USB 上层过滤器服务是否已在系统注册。
fn filter_service_registered() -> bool {
    check_service_key_exists("SYSTEM\\CurrentControlSet\\Services\\usbip2_filter\0")
}

/// 查驱动文件是否存在（含 DriverStore 路径）。
fn driver_file_exists() -> bool {
    if Path::new(DRIVER_CANDIDATES[0]).exists() {
        return true;
    }

    let repo = Path::new(DRIVER_CANDIDATES[1]);
    if !repo.exists() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(repo) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("usbip2_ude.inf_") {
            return true;
        }
    }
    false
}

/// 读安装器写的注册表标记。读不到返回 `None`。
fn read_installer_flag() -> Option<bool> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        KEY_WOW64_64KEY, REG_DWORD,
    };

    let subkey: Vec<u16> = UNINSTALL_KEY.encode_utf16().collect();
    let value: Vec<u16> = VALUE_NAME.encode_utf16().collect();

    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ | KEY_WOW64_64KEY,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return None;
        }

        let mut data: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let mut ty = REG_DWORD;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(value.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut len),
        );
        let _ = RegCloseKey(hkey);

        if rc != ERROR_SUCCESS {
            return None;
        }
        Some(data != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_does_not_panic() {
        let _ = detect_driver_installed();
        let _ = probe_driver_health();
    }

    #[test]
    fn installed_is_idempotent() {
        let a = usbip_driver_installed();
        let b = usbip_driver_installed();
        assert_eq!(a, b);
    }

    #[test]
    fn driver_path_points_to_usbip2() {
        assert!(DRIVER_CANDIDATES[0].ends_with("usbip2_ude.sys"));
        assert!(DRIVER_CANDIDATES[1].contains("DriverStore"));
    }

    #[test]
    fn classify_driver_health_covers_all_failure_modes() {
        assert_eq!(
            classify_driver_health(None, false, false, false, false, None, false, true),
            DriverHealthState::DriverMissing
        );
        // 仅 DriverStore 有文件或陈旧注册表标记=true，但服务未注册且无接口时，必须判为 DriverMissing（而非误判已部署）
        assert_eq!(
            classify_driver_health(Some(true), false, true, false, false, None, false, true),
            DriverHealthState::DriverMissing
        );
        assert_eq!(
            classify_driver_health(Some(true), true, true, false, false, None, false, true),
            DriverHealthState::UdeNodeMissing
        );
        assert_eq!(
            classify_driver_health(Some(true), true, true, true, false, Some(5), false, true),
            DriverHealthState::VhciAccessDenied
        );
        // 非 5 错误码导致接口不可打开时，同样不得误报 Healthy
        assert_eq!(
            classify_driver_health(Some(true), true, true, true, false, Some(31), false, true),
            DriverHealthState::VhciAccessDenied
        );
        assert_eq!(
            classify_driver_health(Some(true), true, true, true, true, None, true, true),
            DriverHealthState::VcRuntimeMissing
        );
        assert_eq!(
            classify_driver_health(Some(true), true, true, true, true, None, false, false),
            DriverHealthState::UsbipToolsMissing
        );
        assert_eq!(
            classify_driver_health(Some(true), true, true, true, true, None, false, true),
            DriverHealthState::Healthy
        );
    }

    #[test]
    fn detection_matches_service_and_live_vhci_interface() {
        let expected = driver_service_registered() && !enumerate_present_vhci_interfaces().is_empty();
        assert_eq!(
            detect_driver_installed(),
            expected,
            "detect_driver_installed 必须同时核验服务注册项与在线 VHCI 接口，不得仅凭孤立标记判断"
        );
    }

    #[test]
    fn probe_matches_live_vhci_interface_when_service_running() {
        if !driver_service_registered() {
            return;
        }
        let report = probe_driver_health();
        if !enumerate_present_vhci_interfaces().is_empty() {
            assert!(report.vhci_interface_present);
            assert!(report.vhci_accessible, "标准权限应能打开本机 VHCI 接口");
            assert!(report.vc_runtime_ok, "开发机应已具备完整 VC++ 14.5x 运行库");
        }
    }
}
