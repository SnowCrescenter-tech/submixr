//! USB/IP 虚拟音频驱动状态检测（M7 降级 UI）。
//!
//! # 为什么需要这个
//!
//! 未装 `usbip-win2` 驱动时，「同音源多设备输出」和「虚拟麦克风降噪」两项功能
//! 完全不可用。但**不能只说「功能不可用」** —— 必须告诉用户为什么、怎么解决。
//!
//! 这正是 M4 从 `SetPersistedDefaultAudioEndpoint` 学到的同一条道理：
//! 功能静默失效是最差体验。
//!
//! # 数据源：优先读安装器写的注册表标记
//!
//! ```text
//! HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\Submixr
//!   USBIP_INSTALLED  REG_DWORD   0=未装  1=已装
//! ```
//!
//! **为什么不直接探测 `usbip2_ude` 服务**：
//! `usbip2_ude` 是 **Manual 启动**的服务。驱动装好了但当前没有活动连接时，
//! 服务是 Stopped 状态 —— 探测服务会**误判成「未装」**，
//! 于是给一个装了驱动的用户显示「请安装驱动」，比不提示更糟。
//!
//! 注册表标记由安装器**显式维护**，语义明确，不依赖服务当前状态。
//!
//! 回退策略：标记不存在时（老版本安装器、绿色版）再检查驱动文件是否存在。
//!
//! # 为什么不用 WMI
//!
//! `Win32_SystemDriver` 查询实测要几百毫秒，且在受限环境
//! （服务账户、精简系统）容易失败。注册表读取是微秒级且几乎不会失败。

use std::sync::OnceLock;

/// 安装器写入的注册表位置。
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Submixr\0";
/// 安装器维护的标记名。
const VALUE_NAME: &str = "USBIP_INSTALLED\0";

/// 驱动可能所在的位置。
///
/// # ⚠️ 第一版只查了 `System32\drivers\`，实测**误判成未安装**
///
/// 本机实测：`usbip2_ude` 服务正在 Running，但
/// `System32\drivers\usbip2_ude.sys` **不存在** —— 实际路径是
/// ```text
/// C:\Windows\system32\DriverStore\FileRepository\usbip2_ude.inf_amd64_<hash>\usbip2_ude.sys
/// ```
///
/// 这是 INF 安装的驱动（走 DriverStore），不是简单拷贝到 drivers 目录。
/// 只查 `drivers\` 会给**已经装了驱动**的用户显示「请安装驱动」，
/// 比不提示更糟 —— 正是本模块要避免的那类错误。
///
/// 所以回退判据改为：查服务注册表项 + 查两个可能路径。
const DRIVER_CANDIDATES: &[&str] = &[
    r"C:\Windows\System32\drivers\usbip2_ude.sys",
    r"C:\Windows\System32\DriverStore\FileRepository",
];

/// 缓存（启动时算一次）。
///
/// # 为什么缓存
///
/// UI 每次渲染都可能问一次；注册表读取虽然快（微秒级），
/// 但没必要每帧读。驱动安装状态在一次进程生命周期内不会变。
static CACHED: OnceLock<bool> = OnceLock::new();

/// USB/IP 虚拟音频驱动是否已安装。
///
/// 判定顺序：
/// 1. 安装器的注册表标记 `USBIP_INSTALLED == 1`（**最可靠**）
/// 2. 标记不存在 → 查服务注册表项 `HKLM\SYSTEM\CurrentControlSet\Services\usbip2_ude`
///    （INF 装的驱动一定有这一项；**不看服务是否正在运行** —— 它是 Manual 启动）
/// 3. 再失败 → 查驱动文件（`drivers\` 或 `DriverStore\FileRepository`）
/// 4. 都失败 → `false`（保守：宁可让用户看到"需安装"提示，也不要谎报可用）
pub fn usbip_driver_installed() -> bool {
    *CACHED.get_or_init(detect_driver_installed)
}

/// 实际检测（不走缓存）。
///
/// # 为什么标记为 `0` 时**不能**直接返回 false（实测缺陷，2026-11-21 修）
///
/// 早期实现是 `if let Some(flag) = read_installer_flag() { return flag; }`，
/// 即安装器标记一旦存在就**短路**后面的实测判据。
///
/// 真机踩到的后果：本机 `HKLM\...\Uninstall\Submixr\USBIP_INSTALLED = 0`
/// （M7-B 记录过的「静默安装标记异常」遗留 —— `/S` 静默安装时驱动 Section
/// 退出码 -1，标记写成了 0，但驱动**实际装好了**：服务 Running、`.sys` 在
/// DriverStore 里）。于是：
///
/// * `detect_driver_installed()` 返回 false
/// * UI 提示「请安装虚拟音频驱动」
/// * 虚拟音频子系统直接降级 `DriverMissing`，核心功能整体不可用
///
/// 即：**一个已经坏掉的标记，压过了三个都指向「已安装」的实物证据。**
///
/// 正确语义是**不对称**的：
/// * 标记 `1` → 可信的肯定，直接返回 true（安装器明确说装了）
/// * 标记 `0` → **只是安装器的看法**，实物证据优先。标记可能是静默安装
///   写错的、也可能是用户手动卸载驱动但没改标记 —— 都不能当作「没装」的
///   终局结论，必须继续查服务注册项与驱动文件
/// * 标记不存在 → 走实测判据
///
/// 这与铁律 14「`S_OK` 不等于成功」同源：不可信的信号不能短路可信的验证。
pub fn detect_driver_installed() -> bool {
    // 标记为 1 才短路；为 0 时继续实测（见函数文档）
    if read_installer_flag() == Some(true) {
        return true;
    }
    if driver_service_registered() {
        return true;
    }
    driver_file_exists()
}

/// 查驱动服务是否已在系统注册。
///
/// # 为什么不看服务运行状态
///
/// `usbip2_ude` 是 **Manual 启动**服务：驱动装好但没有活动连接时它是 Stopped。
/// 用服务状态判断会把「装了但没在用」误判为「没装」。
/// 注册表项存在就说明驱动已安装。
fn driver_service_registered() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    const SERVICE_KEY: &str = "SYSTEM\\CurrentControlSet\\Services\\usbip2_ude\0";
    let subkey: Vec<u16> = SERVICE_KEY.encode_utf16().collect();

    // SAFETY: 句柄在函数末尾关闭。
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

/// 查驱动文件是否存在（含 DriverStore 路径）。
fn driver_file_exists() -> bool {
    // drivers\ 直接检查
    if std::path::Path::new(DRIVER_CANDIDATES[0]).exists() {
        return true;
    }

    // DriverStore\FileRepository 下找 `usbip2_ude.inf_*` 目录
    let repo = std::path::Path::new(DRIVER_CANDIDATES[1]);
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
            // 目录存在即认为驱动已铺开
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

    // SAFETY: 句柄在函数末尾关闭；缓冲区都在栈上。
    unsafe {
        let mut hkey = HKEY::default();
        // 注意 `KEY_WOW64_64KEY`：安装器是 64 位写的，
        // 若本进程是 32 位会被重定向到 Wow6432Node 而读不到。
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
        // 关键：任何环境下都不能 panic（读不到注册表/文件都只是返回 false）
        let _ = detect_driver_installed();
    }

    #[test]
    fn installed_is_idempotent() {
        // 缓存语义：多次调用结果一致
        let a = usbip_driver_installed();
        let b = usbip_driver_installed();
        assert_eq!(a, b);
    }

    #[test]
    fn driver_path_points_to_usbip2() {
        // 回退判据必须指向真正的驱动，不能写错名字
        assert!(
            DRIVER_CANDIDATES[0].ends_with("usbip2_ude.sys"),
            "直接路径应检查 usbip2_ude.sys，实际 {}",
            DRIVER_CANDIDATES[0]
        );
        assert!(
            DRIVER_CANDIDATES[1].contains("DriverStore"),
            "第二个候选应覆盖 INF 安装的 DriverStore 路径，实际 {}",
            DRIVER_CANDIDATES[1]
        );
    }

    #[test]
    fn service_registry_check_does_not_panic() {
        // 无论注册表是否可读，都不能 panic
        let _ = driver_service_registered();
    }

    #[test]
    fn driver_file_check_does_not_panic() {
        let _ = driver_file_exists();
    }

    #[test]
    fn detection_finds_driver_on_this_machine_if_present() {
        // 本机装了 usbip2_ude（服务在跑），检测必须是 true。
        // 这个测试是**真机回归保护**：如果哪天回退判据写错路径，
        // 这里会立刻失败，而不是等用户报「明明装了却提示没装」。
        let service_exists = {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::ERROR_SUCCESS;
            use windows::Win32::System::Registry::{
                RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
            };
            const K: &str = "SYSTEM\\CurrentControlSet\\Services\\usbip2_ude\0";
            let k: Vec<u16> = K.encode_utf16().collect();
            unsafe {
                let mut h = HKEY::default();
                let rc = RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(k.as_ptr()), None, KEY_READ, &mut h);
                if rc == ERROR_SUCCESS {
                    let _ = RegCloseKey(h);
                    true
                } else {
                    false
                }
            }
        };

        if service_exists {
            assert!(
                detect_driver_installed(),
                "本机存在 usbip2_ude 服务注册项，检测函数却返回 false —— 回退判据有 bug"
            );
        }
    }

    /// 回归测试：安装器标记为 `0` 时**不得**短路实测判据。
    ///
    /// # 这条测试防的是什么
    ///
    /// 2026-11-21 真机发现：`HKLM\...\Uninstall\Submixr\USBIP_INSTALLED = 0`
    /// （静默安装 `/S` 写错的陈旧标记），而驱动实际装好（服务 Running、
    /// `.sys` 在 DriverStore）。旧实现 `if let Some(flag) { return flag; }`
    /// 让这个坏标记压过三个「已安装」证据，导致 UI 谎报「请安装驱动」、
    /// 虚拟音频整体降级。
    ///
    /// 正确语义是**不对称**的：`1` 可信可短路，`0` 必须继续查实物证据。
    ///
    /// 本测试不依赖本机是否有坏标记，只断言「标记与实物证据冲突时，
    /// 实物证据赢」。若本机无坏标记，本条退化为恒真（不会假红）。
    #[test]
    fn installer_flag_zero_must_not_override_hardware_evidence() {
        let flag = read_installer_flag();

        // 标记为 1：直接 true，无争议
        if flag == Some(true) {
            assert!(detect_driver_installed(), "标记为 1 时必须判定为已安装");
            return;
        }

        // 标记为 0 或不存在：结论必须与实物证据一致
        let has_evidence = driver_service_registered() || driver_file_exists();
        assert_eq!(
            detect_driver_installed(),
            has_evidence,
            "安装器标记 = {:?}，实物证据 = {}。\
             标记为 0 时不得短路实测判据（这正是 2026-11-21 修复的缺陷：\
             USBIP_INSTALLED=0 但驱动确实装着，旧代码却报「未安装」）",
            flag,
            has_evidence
        );
    }
}
