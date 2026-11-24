//! 持久化应用默认渲染端点的读写与重置接口。

use std::ffi::c_void;

use windows::core::HRESULT;

use super::ffi::{
    hstr, probe_ptr, read_default_endpoint_for_pid, release, DEVINTERFACE_AUDIO_RENDER,
    IAudioPolicyConfigFactoryVtbl, MMDEVAPI_TOKEN, E_CONSOLE, E_MULTIMEDIA, E_RENDER,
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

/// 将指定 pid 的 `eMultimedia` 与 `eConsole` 两个角色同步设置为同一原始 `HSTRING`（允许 null）。
fn apply_persisted_roles(pid: u32, raw_hstring: *mut c_void) -> Result<(HRESULT, HRESULT), String> {
    let ptr = probe_ptr()?;
    // SAFETY: 指针由 `probe_ptr` 返回，按 `IAudioPolicyConfigFactoryVtbl` 调用两个 role 并在返回前释放接口指针。
    let (hr_mul, hr_con) = unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let set_fn = (*vtbl).set_persisted_default_audio_endpoint;
        let hr_mul = set_fn(ptr, pid, E_RENDER, E_MULTIMEDIA, raw_hstring);
        let hr_con = set_fn(ptr, pid, E_RENDER, E_CONSOLE, raw_hstring);
        release(ptr);
        (hr_mul, hr_con)
    };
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
    let ptr = probe_ptr()?;
    let out = unsafe { read_default_endpoint_for_pid(ptr, pid) };
    unsafe { release(ptr) };
    out
}
