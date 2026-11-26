//! 持久化应用默认渲染端点的读写与重置接口。

use std::ffi::c_void;

use windows::core::HRESULT;

use crate::platform::com::ComGuard;

use super::ffi::{
    hstr, probe_ptr, read_default_endpoint_for_pid, release, DEVINTERFACE_AUDIO_RENDER,
    IAudioPolicyConfigFactoryVtbl, MMDEVAPI_TOKEN, E_COMMUNICATIONS, E_CONSOLE, E_MULTIMEDIA,
    E_RENDER,
};

/// 构造 SWD 设备路径。
///
/// `{0.0.0.00000000}.{guid}` → `\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{guid}#{e6327cad-...}`
///
/// 空输入返回空串（表示"恢复系统默认"，调用方传 null HSTRING）。
pub fn build_swd_path(imm_device_id: &str) -> String {
    let id = imm_device_id.trim();
    if id.is_empty() {
        return String::new();
    }
    if id.starts_with("\\\\?\\SWD#") {
        return id.to_string();
    }
    format!("{MMDEVAPI_TOKEN}{id}{DEVINTERFACE_AUDIO_RENDER}")
}

/// 将指定 pid 的 `eMultimedia`、`eConsole` 与 `eCommunications` 角色同步设置为同一原始 `HSTRING`（允许 null）。
fn apply_persisted_roles(pid: u32, raw_hstring: *mut c_void) -> Result<(HRESULT, HRESULT), String> {
    let _com = ComGuard::new_mta();
    let ptr = probe_ptr()?;
    // SAFETY: 指针由 `probe_ptr` 返回，按 `IAudioPolicyConfigFactoryVtbl` 调用三个 role 并在返回前释放接口指针。
    let (hr_mul, hr_con, hr_comm) = unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let set_fn = (*vtbl).set_persisted_default_audio_endpoint;
        let hr_mul = set_fn(ptr, pid, E_RENDER, E_MULTIMEDIA, raw_hstring);
        let hr_con = set_fn(ptr, pid, E_RENDER, E_CONSOLE, raw_hstring);
        let hr_comm = set_fn(ptr, pid, E_RENDER, E_COMMUNICATIONS, raw_hstring);
        release(ptr);
        (hr_mul, hr_con, hr_comm)
    };
    if !hr_comm.is_ok() {
        crate::debug_log::debug(
            "policy",
            format!(
                "pid={pid} eCommunications 定向非致命返回 0x{:08X}",
                hr_comm.0 as u32
            ),
        );
    }
    Ok((hr_mul, hr_con))
}

/// 把一个进程的默认渲染端点持久化到指定设备（同时写 `eMultimedia` 与 `eConsole`）。
pub fn set_persisted_endpoint(pid: u32, device_id: &str) -> Result<(), String> {
    let swd = build_swd_path(device_id);
    let h = if swd.is_empty() { None } else { Some(hstr(&swd)) };
    // SAFETY: `h` 生命周期覆盖整个 `apply_persisted_roles` 调用。
    let raw: *mut c_void = match &h {
        Some(hs) => unsafe { std::mem::transmute_copy(hs) },
        None => std::ptr::null_mut(),
    };

    let (hr_mul, hr_con) = apply_persisted_roles(pid, raw)?;
    drop(h);

    if hr_mul.is_ok() && hr_con.is_ok() {
        crate::debug_log::debug(
            "policy",
            format!("SetPersistedDefaultAudioEndpoint(pid={pid}, device={device_id}) 成功"),
        );
        Ok(())
    } else {
        let msg = format!(
            "SetPersisted: eMultimedia=0x{:08X} eConsole=0x{:08X}",
            hr_mul.0 as u32, hr_con.0 as u32
        );
        crate::debug_log::warn("policy", format!("pid={pid} 定向写入失败：{msg}"));
        Err(msg)
    }
}

/// 清理指定 pid 的持久化路由偏好（恢复为系统默认）。
pub fn restore_system_default(pid: u32) -> Result<(), String> {
    let (a, b) = apply_persisted_roles(pid, std::ptr::null_mut())?;
    if a.is_ok() && b.is_ok() {
        crate::debug_log::debug("policy", format!("RestoreSystemDefault(pid={pid}) 成功"));
        Ok(())
    } else {
        let msg = format!(
            "restore: eMultimedia=0x{:08X} eConsole=0x{:08X}",
            a.0 as u32, b.0 as u32
        );
        crate::debug_log::warn("policy", format!("pid={pid} 恢复默认失败：{msg}"));
        Err(msg)
    }
}

/// 把某 pid 的路由切到指定设备（语义明确的别名）。
pub fn route_to_device(pid: u32, imm_device_id: &str) -> Result<(), String> {
    set_persisted_endpoint(pid, imm_device_id)
}

/// 清除所有应用的持久化默认端点（恢复系统默认）。
pub fn clear_all_persisted() -> Result<(), String> {
    let _com = ComGuard::new_mta();
    let ptr = probe_ptr()?;
    let result = unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let clear_fn = (*vtbl).clear_all_persisted_application_default_endpoints;
        clear_fn(ptr)
    };
    unsafe { release(ptr) };
    if result.is_ok() {
        crate::debug_log::info("policy", "已清除全部进程持久化音频端点绑定");
        Ok(())
    } else {
        let msg = format!("ClearAll: 0x{:08X}", result.0 as u32);
        crate::debug_log::warn("policy", format!("清除全部持久化端点绑定失败：{msg}"));
        Err(msg)
    }
}

/// 读某进程的持久化默认渲染端点。
pub fn get_persisted_endpoint(pid: u32) -> Result<Option<String>, String> {
    let _com = ComGuard::new_mta();
    let ptr = probe_ptr()?;
    let out = unsafe { read_default_endpoint_for_pid(ptr, pid) };
    unsafe { release(ptr) };
    out
}

/// Windows 系统「应用音量和设备首选项」持久化记录中的已选输出设备条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedAppEndpoint {
    /// 注册表中保存的 NT 设备路径（例如 `\Device\HarddiskVolume3\...\cloudmusic.exe`）。
    pub nt_exe_path: String,
    /// 提取的可执行文件名（如 `cloudmusic.exe`）。
    pub exe_name: String,
    /// 纯 WASAPI 渲染端点 ID（如 `{0.0.0.00000000}.{guid}`）。
    pub endpoint_id: String,
}

/// 从注册表 SWD 设备路径中提取纯 WASAPI 渲染端点 ID（过滤空串与采集端点 `{0.0.1.`）。
#[must_use]
pub fn extract_render_endpoint_id(swd_value: &str) -> Option<String> {
    let trimmed = swd_value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let start = lower.find("{0.0.0.")?;
    let rest = &trimmed[start..];
    let end = rest.find('#').unwrap_or(rest.len());
    let candidate = rest[..end].trim();
    if candidate.contains('.') && candidate.ends_with('}') {
        Some(candidate.to_string())
    } else {
        None
    }
}

/// 比对注册表 NT 设备路径（`\Device\HarddiskVolume...`）与 DOS 盘符路径（`C:\...`）是否指向同一可执行文件。
#[must_use]
pub fn same_nt_and_dos_exe_path(nt_or_reg_path: &str, dos_path: &str) -> bool {
    let reg = nt_or_reg_path.trim().to_ascii_lowercase();
    let dos = dos_path.trim().to_ascii_lowercase();
    if reg.is_empty() || dos.is_empty() {
        return false;
    }
    if reg == dos {
        return true;
    }
    let Some(rest) = dos.find('\\').map(|i| &dos[i..]) else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    reg.ends_with(rest)
}

#[cfg(windows)]
unsafe fn read_reg_sz_value(
    hkey: windows::Win32::System::Registry::HKEY,
    value_name: windows::core::PCWSTR,
) -> Option<String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegQueryValueExW, REG_SZ, REG_VALUE_TYPE};

    let mut buf = [0u8; 2048];
    let mut len = buf.len() as u32;
    let mut ty = REG_VALUE_TYPE::default();
    let rc = RegQueryValueExW(
        hkey,
        value_name,
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr()),
        Some(&mut len),
    );
    if rc != ERROR_SUCCESS || ty != REG_SZ || len < 2 {
        return None;
    }
    let wide: Vec<u16> = buf[..len as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let s = String::from_utf16_lossy(&wide);
    (!s.trim().is_empty()).then_some(s)
}

/// 只读枚举 `HKCU\Software\Microsoft\Multimedia\Audio\DefaultEndpoint` 中已配置非默认输出设备的应用列表。
#[must_use]
pub fn list_windows_persisted_render_endpoints() -> Vec<PersistedAppEndpoint> {
    #[cfg(not(windows))]
    {
        Vec::new()
    }
    #[cfg(windows)]
    {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        };

        const SUBKEY: &str = "Software\\Microsoft\\Multimedia\\Audio\\DefaultEndpoint\0";
        let subkey_w: Vec<u16> = SUBKEY.encode_utf16().collect();
        let val_console: Vec<u16> = "000_000\0".encode_utf16().collect();
        let val_multimedia: Vec<u16> = "001_000\0".encode_utf16().collect();
        let mut results = Vec::new();

        // SAFETY: 所有注册表句柄均在函数内部及时关闭，缓冲区均为定长栈数组。
        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_w.as_ptr()),
                None,
                KEY_READ,
                &mut hkey,
            ) != ERROR_SUCCESS
            {
                return results;
            }

            let mut index = 0u32;
            loop {
                let mut name_buf = [0u16; 256];
                let mut name_len = name_buf.len() as u32;
                if RegEnumKeyExW(
                    hkey,
                    index,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    None,
                    None,
                    None,
                ) != ERROR_SUCCESS
                {
                    break;
                }
                index += 1;

                let sub_w: Vec<u16> = name_buf[..name_len as usize]
                    .iter()
                    .copied()
                    .chain(std::iter::once(0))
                    .collect();
                let mut sub_hkey = HKEY::default();
                if RegOpenKeyExW(
                    hkey,
                    PCWSTR(sub_w.as_ptr()),
                    None,
                    KEY_READ,
                    &mut sub_hkey,
                ) != ERROR_SUCCESS
                {
                    continue;
                }

                if let Some(nt_path) = read_reg_sz_value(sub_hkey, PCWSTR::null()) {
                    let endpoint = read_reg_sz_value(sub_hkey, PCWSTR(val_multimedia.as_ptr()))
                        .or_else(|| read_reg_sz_value(sub_hkey, PCWSTR(val_console.as_ptr())))
                        .and_then(|swd| extract_render_endpoint_id(&swd));
                    if let Some(endpoint_id) = endpoint {
                        let exe_name = nt_path
                            .rsplit(['\\', '/'])
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if !exe_name.is_empty() {
                            results.push(PersistedAppEndpoint {
                                nt_exe_path: nt_path,
                                exe_name,
                                endpoint_id,
                            });
                        }
                    }
                }
                let _ = RegCloseKey(sub_hkey);
            }
            let _ = RegCloseKey(hkey);
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_render_endpoint_from_swd_and_raw_ids() {
        let swd = r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{2ccc2bf5-1111-2222-3333-444455556666}#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
        assert_eq!(
            extract_render_endpoint_id(swd).as_deref(),
            Some("{0.0.0.00000000}.{2ccc2bf5-1111-2222-3333-444455556666}")
        );
        assert_eq!(
            extract_render_endpoint_id("{0.0.0.00000000}.{abcd-ef01}").as_deref(),
            Some("{0.0.0.00000000}.{abcd-ef01}")
        );
        assert_eq!(extract_render_endpoint_id(""), None);
        assert_eq!(
            extract_render_endpoint_id(
                r"\\?\SWD#MMDEVAPI#{0.0.1.00000000}.{mic-guid}#{2eef81be-33fa-4800-9670-1cd474972c3f}"
            ),
            None,
            "采集输入端点不得被当作输出渲染端点"
        );
    }

    #[test]
    fn matches_nt_and_dos_exe_paths_safely() {
        assert!(same_nt_and_dos_exe_path(
            r"\Device\HarddiskVolume4\Program Files (x86)\Netease\CloudMusic\cloudmusic.exe",
            r"D:\Program Files (x86)\Netease\CloudMusic\cloudmusic.exe"
        ));
        assert!(!same_nt_and_dos_exe_path(
            r"\Device\HarddiskVolume4\Tools\app.exe",
            r"D:\Other\app.exe"
        ));
    }
}
