//! `IAudioEndpointVolume` COM 包装与端点主音量 / 静音状态控制。

use std::ffi::c_void;
use std::ptr;

use windows::core::{GUID, Interface};
use windows::Win32::Media::Audio::IMMDevice;
use windows::Win32::System::Com::CLSCTX_ALL;

use crate::platform::com::ComGuard;

use super::endpoints::{device_by_id, enumerator};

/// `IID_IAudioEndpointVolume`
const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5CDF2C82_841E_4546_9722_0CF74078229A);

#[repr(C)]
struct IAudioEndpointVolumeVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    register_control_change_notify: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    unregister_control_change_notify: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    get_channel_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    set_master_volume_level: unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32,
    set_master_volume_level_scalar: unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32,
    get_master_volume_level: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32,
    get_master_volume_level_scalar: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32,
    set_channel_volume_level: unsafe extern "system" fn(*mut c_void, u32, f32, *const GUID) -> i32,
    set_channel_volume_level_scalar:
        unsafe extern "system" fn(*mut c_void, u32, f32, *const GUID) -> i32,
    get_channel_volume_level: unsafe extern "system" fn(*mut c_void, u32, *mut f32) -> i32,
    get_channel_volume_level_scalar: unsafe extern "system" fn(*mut c_void, u32, *mut f32) -> i32,
    set_mute: unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> i32,
    get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    get_volume_step_info: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32,
    volume_step_up: unsafe extern "system" fn(*mut c_void) -> i32,
    volume_step_down: unsafe extern "system" fn(*mut c_void) -> i32,
    query_hardware_support: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_volume_range: unsafe extern "system" fn(*mut c_void, *mut f32, *mut f32, *mut f32) -> i32,
}

#[repr(C)]
struct IMMDeviceActivateVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    activate: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        u32,
        *const c_void,
        *mut *mut c_void,
    ) -> i32,
}

/// `IAudioEndpointVolume` 的 COM 包装。
pub(super) struct EndpointVolume {
    ptr: *mut c_void,
}

impl EndpointVolume {
    fn vtbl(&self) -> &IAudioEndpointVolumeVtbl {
        unsafe { &**(self.ptr as *const *const IAudioEndpointVolumeVtbl) }
    }

    pub(super) fn set_scalar(&self, v: f32) -> Result<(), String> {
        let hr = unsafe {
            (self.vtbl().set_master_volume_level_scalar)(self.ptr, v.clamp(0.0, 1.0), ptr::null())
        };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetMasterVolumeLevelScalar 失败：0x{hr:08X}"))
        }
    }

    pub(super) fn get_scalar(&self) -> Result<f32, String> {
        let mut v: f32 = 0.0;
        let hr = unsafe { (self.vtbl().get_master_volume_level_scalar)(self.ptr, &mut v) };
        if hr >= 0 {
            Ok(v)
        } else {
            Err(format!("GetMasterVolumeLevelScalar 失败：0x{hr:08X}"))
        }
    }

    pub(super) fn set_mute(&self, mute: bool) -> Result<(), String> {
        let hr = unsafe { (self.vtbl().set_mute)(self.ptr, i32::from(mute), ptr::null()) };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetMute 失败：0x{hr:08X}"))
        }
    }

    pub(super) fn get_mute(&self) -> Result<bool, String> {
        let mut m: i32 = 0;
        let hr = unsafe { (self.vtbl().get_mute)(self.ptr, &mut m) };
        if hr >= 0 {
            Ok(m != 0)
        } else {
            Err(format!("GetMute 失败：0x{hr:08X}"))
        }
    }
}

impl Drop for EndpointVolume {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.vtbl().release)(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

/// 打开某端点的音量控制对象。
pub(super) fn endpoint_volume(device: &IMMDevice) -> Result<EndpointVolume, String> {
    unsafe {
        let vtbl = &**(device.as_raw() as *const *const IMMDeviceActivateVtbl);
        let mut raw: *mut c_void = ptr::null_mut();
        let hr = (vtbl.activate)(
            device.as_raw(),
            &IID_IAUDIO_ENDPOINT_VOLUME,
            CLSCTX_ALL.0,
            ptr::null(),
            &mut raw,
        );
        if hr < 0 {
            return Err(format!("激活 IAudioEndpointVolume 失败：0x{hr:08X}"));
        }
        if raw.is_null() {
            return Err("端点音量控制返回空指针".into());
        }
        Ok(EndpointVolume { ptr: raw })
    }
}

/// 设置某端点的主音量（0.0–1.0），返回读回值。
pub fn set_endpoint_volume(endpoint_id: &str, volume: f32) -> Result<f32, String> {
    let _com = ComGuard::new_mta();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    let vol = endpoint_volume(&dev)?;
    let want = volume.clamp(0.0, 1.0);
    vol.set_scalar(want)?;
    let got = vol.get_scalar()?;
    if (got - want).abs() > 0.02 {
        let msg = format!("音量设置未生效：期望 {want:.2}，实际 {got:.2}");
        crate::debug_log::warn("sysaudio", format!("端点 {endpoint_id} {msg}"));
        return Err(msg);
    }
    crate::debug_log::trace("sysaudio", format!("端点 {endpoint_id} 主音量={got:.2}"));
    Ok(got)
}

/// 读取某端点的主音量（0.0–1.0）。
pub fn get_endpoint_volume(endpoint_id: &str) -> Result<f32, String> {
    let _com = ComGuard::new_mta();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    endpoint_volume(&dev)?.get_scalar()
}

/// 设置某端点静音，返回读回值。
pub fn set_endpoint_mute(endpoint_id: &str, mute: bool) -> Result<bool, String> {
    let _com = ComGuard::new_mta();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    let vol = endpoint_volume(&dev)?;
    vol.set_mute(mute)?;
    let got = vol.get_mute()?;
    if got != mute {
        let msg = format!("静音设置未生效：期望 {mute}，实际 {got}");
        crate::debug_log::warn("sysaudio", format!("端点 {endpoint_id} {msg}"));
        return Err(msg);
    }
    crate::debug_log::info("sysaudio", format!("端点 {endpoint_id} 静音状态 -> {got}"));
    Ok(got)
}

/// 批量读取多个端点的主音量（0.0–1.0）与静音状态（共享单一 COM 枚举器与单次接口激活）。
pub fn get_endpoints_volume_and_mute(
    endpoint_ids: &[&str],
) -> std::collections::HashMap<String, (f32, bool)> {
    let mut out = std::collections::HashMap::with_capacity(endpoint_ids.len());
    if endpoint_ids.is_empty() {
        return out;
    }
    let _com = ComGuard::new_mta();
    let Ok(ep) = enumerator() else {
        return out;
    };
    for &id in endpoint_ids {
        let Ok(dev) = device_by_id(&ep, id) else {
            continue;
        };
        let Ok(vol) = endpoint_volume(&dev) else {
            continue;
        };
        let scalar = vol.get_scalar().unwrap_or(0.8).clamp(0.0, 1.0);
        let muted = vol.get_mute().unwrap_or(false);
        out.insert(id.to_string(), (scalar, muted));
    }
    out
}

/// 读取某端点静音状态。
pub fn get_endpoint_mute(endpoint_id: &str) -> Result<bool, String> {
    let _com = ComGuard::new_mta();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    endpoint_volume(&dev)?.get_mute()
}
