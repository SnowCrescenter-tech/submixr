//! 系统级默认渲染/采集设备读写、枚举与读回校验。

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::platform::com::ComGuard;
use crate::platform::win_str::to_wide;

use super::policy_cfg::PolicyConfig;

/// 拿设备枚举器。
pub(super) fn enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("创建 IMMDeviceEnumerator 失败：{e}"))
    }
}

/// 按端点 ID 找到 `IMMDevice`。
pub(super) fn device_by_id(
    ep: &IMMDeviceEnumerator,
    endpoint_id: &str,
) -> Result<IMMDevice, String> {
    let wide = to_wide(endpoint_id);
    unsafe {
        ep.GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("找不到端点 {endpoint_id}：{e}"))
    }
}

struct PwstrGuard(windows::core::PWSTR);

impl Drop for PwstrGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 释放由 COM `IMMDevice::GetId()` 通过 `CoTaskMemAlloc` 分配的字符串内存。
            unsafe {
                windows::Win32::System::Com::CoTaskMemFree(Some(self.0.0.cast()));
            }
        }
    }
}

fn read_device_id_owned(dev: &IMMDevice) -> Option<String> {
    // SAFETY: GetId 返回的 PWSTR 交由 PwstrGuard 离开作用域立即 CoTaskMemFree。
    unsafe {
        let pw = dev.GetId().ok()?;
        let _guard = PwstrGuard(pw);
        pw.to_string().ok()
    }
}

fn get_default_for_flow(flow: EDataFlow) -> Option<String> {
    let _com = ComGuard::new_mta();
    let ep = enumerator().ok()?;
    unsafe {
        let dev = ep.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        read_device_id_owned(&dev)
    }
}

fn set_default_for_flow(
    flow: EDataFlow,
    label: &str,
    endpoint_id: &str,
) -> Result<String, String> {
    let _com = ComGuard::new_mta();
    let pc = PolicyConfig::new()?;

    // Windows 分别维护 eConsole / eMultimedia / eCommunications 三套默认角色，须全量同步设置。
    let mut errors = Vec::new();
    for role in [eConsole, eMultimedia, ERole(2)] {
        if let Err(e) = pc.set_default_endpoint(endpoint_id, role) {
            errors.push(format!("role={}: {e}", role.0));
        }
    }
    if errors.len() == 3 {
        let msg = format!("三个角色全部设置失败：{}", errors.join("; "));
        crate::debug_log::error("sysaudio", format!("切换默认{label} {endpoint_id} 失败：{msg}"));
        return Err(msg);
    }

    match get_default_for_flow(flow) {
        Some(now) if now == endpoint_id => {
            crate::debug_log::info("sysaudio", format!("已切换系统默认{label} -> {now}"));
            Ok(now)
        }
        Some(now) => {
            let msg = if flow == eRender {
                format!(
                    "设置后读回不一致：期望 {endpoint_id}，实际 {now}。某些应用可能仍走旧设备。"
                )
            } else {
                format!("设置后读回不一致：期望 {endpoint_id}，实际 {now}")
            };
            crate::debug_log::warn("sysaudio", &msg);
            Err(msg)
        }
        None => {
            let msg = if flow == eRender {
                "设置后读不到默认设备"
            } else {
                "设置后读不到默认输入设备"
            };
            crate::debug_log::error("sysaudio", format!("切换默认{label}后无法读回任何系统默认设备"));
            Err(msg.into())
        }
    }
}

/// 读取当前系统默认输出端点的 ID（`eConsole` 角色）。
#[must_use]
pub fn get_default_render() -> Option<String> {
    get_default_for_flow(eRender)
}

/// 读取当前系统默认输入（麦克风）端点的 ID。
#[must_use]
pub fn get_default_capture() -> Option<String> {
    get_default_for_flow(eCapture)
}

/// 把某个端点设为系统默认输出设备（同时写入三个角色并读回验证）。
pub fn set_default_render(endpoint_id: &str) -> Result<String, String> {
    set_default_for_flow(eRender, "输出", endpoint_id)
}

/// 把某个端点设为系统默认输入设备（同时写入三个角色并读回验证）。
pub fn set_default_capture(endpoint_id: &str) -> Result<String, String> {
    set_default_for_flow(eCapture, "输入", endpoint_id)
}

fn list_devices_for_flow(flow: EDataFlow, unnamed_label: &str) -> Vec<(String, String)> {
    let _com = ComGuard::new_mta();
    let Ok(ep) = enumerator() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(coll) = ep.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let Ok(count) = coll.GetCount() else {
            return Vec::new();
        };
        for i in 0..count {
            let Ok(dev) = coll.Item(i) else { continue };
            let Some(id) = read_device_id_owned(&dev) else { continue };
            let name = friendly_name(&dev).unwrap_or_else(|| unnamed_label.into());
            out.push((id, name));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// 枚举全部活动的录音端点（麦克风列表），按友好名排序。
#[must_use]
pub fn list_capture_devices() -> Vec<(String, String)> {
    list_devices_for_flow(eCapture, "（未命名输入设备）")
}

/// 枚举全部活动的渲染端点（输出设备列表），按友好名排序。
#[must_use]
pub fn list_render_devices() -> Vec<(String, String)> {
    list_devices_for_flow(eRender, "（未命名输出设备）")
}

/// 读设备友好名。
fn friendly_name(dev: &IMMDevice) -> Option<String> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let prop = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let s = PropVariantToStringAlloc(&prop).ok()?;
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const c_void));
        out
    }
}
