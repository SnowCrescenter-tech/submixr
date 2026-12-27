//! 系统级默认渲染/采集设备读写、枚举与读回校验。

use std::ffi::c_void;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IAudioClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATE_ACTIVE,
    DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

use crate::platform::com::ComGuard;
use crate::platform::win_str::to_wide;

use super::policy_cfg::PolicyConfig;
use super::volume::endpoint_volume;

/// 标准 Windows `DEVPKEY_Device_ContainerId`（用于跨 WASAPI 端点与 PnP/蓝牙外设精确对齐）。
const PKEY_DEVICE_CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
    pid: 2,
};

/// 系统音频管理页使用的底层端点快照（尚未绑定无线外设电量）。
#[derive(Debug, Clone)]
pub struct RawManagedEndpoint {
    pub endpoint_id: String,
    /// `"render"` | `"capture"`
    pub flow: String,
    pub friendly_name: String,
    pub device_desc: String,
    pub container_id: String,
    /// `"active"` | `"disabled"` | `"unplugged"`
    pub state: String,
    pub format: String,
    pub volume: f32,
    pub muted: bool,
    pub is_default: bool,
    pub is_default_comm: bool,
}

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

fn get_default_for_flow_role(flow: EDataFlow, role: ERole) -> Option<String> {
    let _com = ComGuard::new_mta();
    let ep = enumerator().ok()?;
    unsafe {
        let dev = ep.GetDefaultAudioEndpoint(flow, role).ok()?;
        read_device_id_owned(&dev)
    }
}

fn get_default_for_flow(flow: EDataFlow) -> Option<String> {
    get_default_for_flow_role(flow, eConsole)
}

fn set_default_for_flow_role(
    flow: EDataFlow,
    label: &str,
    role_kind: &str,
    endpoint_id: &str,
) -> Result<String, String> {
    let _com = ComGuard::new_mta();
    let pc = PolicyConfig::new()?;

    let (roles, verify_role): (Vec<ERole>, ERole) = match role_kind {
        "default" => (vec![eConsole, eMultimedia], eConsole),
        "communications" => (vec![eCommunications], eCommunications),
        _ => (vec![eConsole, eMultimedia, eCommunications], eConsole),
    };

    let mut errors = Vec::new();
    for role in &roles {
        if let Err(e) = pc.set_default_endpoint(endpoint_id, *role) {
            errors.push(format!("role={}: {e}", role.0));
        }
    }
    if errors.len() == roles.len() {
        let msg = format!("设置角色({role_kind})全部失败：{}", errors.join("; "));
        crate::debug_log::error(
            "sysaudio",
            format!("切换{label}({role_kind}) {endpoint_id} 失败：{msg}"),
        );
        return Err(msg);
    }

    match get_default_for_flow_role(flow, verify_role) {
        Some(now) if now == endpoint_id => {
            crate::debug_log::info(
                "sysaudio",
                format!("已切换系统{label}({role_kind}) -> {now}"),
            );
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
            crate::debug_log::error(
                "sysaudio",
                format!("切换{label}({role_kind})后无法读回系统默认设备"),
            );
            Err(msg.into())
        }
    }
}

fn set_default_for_flow(
    flow: EDataFlow,
    label: &str,
    endpoint_id: &str,
) -> Result<String, String> {
    set_default_for_flow_role(flow, label, "all", endpoint_id)
}

/// 读取当前系统默认输出端点的 ID（`eConsole` 角色）。
#[must_use]
pub fn get_default_render() -> Option<String> {
    get_default_for_flow(eRender)
}

/// 媒体角色可以与 Windows 常规播放角色分开设置。
pub fn get_multimedia_render() -> Option<String> {
    get_default_for_flow_role(eRender, eMultimedia)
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

/// 按角色把某个端点设为系统默认输出设备（`role`: `"default"` | `"communications"` | `"all"`）。
pub fn set_default_render_for_role(endpoint_id: &str, role: &str) -> Result<String, String> {
    set_default_for_flow_role(eRender, "输出", role, endpoint_id)
}

/// 把某个端点设为系统默认输入设备（同时写入三个角色并读回验证）。
pub fn set_default_capture(endpoint_id: &str) -> Result<String, String> {
    set_default_for_flow(eCapture, "输入", endpoint_id)
}

/// 按角色把某个端点设为系统默认输入设备（`role`: `"default"` | `"communications"` | `"all"`）。
pub fn set_default_capture_for_role(endpoint_id: &str, role: &str) -> Result<String, String> {
    set_default_for_flow_role(eCapture, "输入", role, endpoint_id)
}

fn state_to_str(state: DEVICE_STATE) -> &'static str {
    if state == DEVICE_STATE_ACTIVE {
        "active"
    } else if state == DEVICE_STATE_DISABLED {
        "disabled"
    } else if state == DEVICE_STATE_UNPLUGGED {
        "unplugged"
    } else {
        "unplugged"
    }
}

/// 一键启用或禁用指定 Windows 音频端点，并读回最新状态（`"active"` | `"disabled"` | `"unplugged"`）。
pub fn set_endpoint_enabled(endpoint_id: &str, enabled: bool) -> Result<String, String> {
    let _com = ComGuard::new_mta();
    let pc = PolicyConfig::new()?;
    pc.set_endpoint_visibility(endpoint_id, enabled)?;

    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    let state = unsafe {
        dev.GetState()
            .map_err(|e| format!("读取端点最新状态失败：{e}"))?
    };
    let state_str = state_to_str(state).to_string();
    crate::debug_log::info(
        "sysaudio",
        format!(
            "端点 {endpoint_id} 已{}（当前状态：{state_str}）",
            if enabled { "启用" } else { "禁用" }
        ),
    );
    Ok(state_str)
}

/// 全状态枚举输出或输入音频端点（含友好名、设备描述、容器 ID、真实采样率/位深/声道与主音量/静音）。
pub fn list_managed_endpoints(
    flow_str: &str,
    include_inactive: bool,
) -> Result<Vec<RawManagedEndpoint>, String> {
    let _com = ComGuard::new_mta();
    let is_capture = flow_str.eq_ignore_ascii_case("capture");
    let flow = if is_capture { eCapture } else { eRender };
    let normalized_flow = if is_capture { "capture" } else { "render" };
    let unnamed = if is_capture {
        "（未命名输入设备）"
    } else {
        "（未命名输出设备）"
    };

    let ep = enumerator()?;
    let def_console = unsafe {
        ep.GetDefaultAudioEndpoint(flow, eConsole)
            .ok()
            .and_then(|d| read_device_id_owned(&d))
    };
    let def_comm = unsafe {
        ep.GetDefaultAudioEndpoint(flow, eCommunications)
            .ok()
            .and_then(|d| read_device_id_owned(&d))
    };

    let state_mask = if include_inactive {
        DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_DISABLED.0 | DEVICE_STATE_UNPLUGGED.0)
    } else {
        DEVICE_STATE_ACTIVE
    };

    let coll = unsafe {
        ep.EnumAudioEndpoints(flow, state_mask)
            .map_err(|e| format!("枚举音频端点失败：{e}"))?
    };
    let count = unsafe { coll.GetCount().map_err(|e| format!("读取端点数量失败：{e}"))? };

    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let Ok(dev) = (unsafe { coll.Item(i) }) else {
            continue;
        };
        let Some(id) = read_device_id_owned(&dev) else {
            continue;
        };
        let state = unsafe { dev.GetState().unwrap_or(DEVICE_STATE_UNPLUGGED) };
        let state_label = state_to_str(state);
        let friendly = read_property_string(&dev, &PKEY_Device_FriendlyName_ref())
            .unwrap_or_else(|| unnamed.into());
        let desc = read_property_string(&dev, &PKEY_Device_DeviceDesc_ref()).unwrap_or_default();
        let container_id =
            read_property_string(&dev, &PKEY_DEVICE_CONTAINER_ID).unwrap_or_default();

        let (format, volume, muted) = if state == DEVICE_STATE_ACTIVE {
            let fmt = read_mix_format_label(&dev).unwrap_or_default();
            let (v, m) = match endpoint_volume(&dev) {
                Ok(vol) => (
                    vol.get_scalar().unwrap_or(1.0).clamp(0.0, 1.0),
                    vol.get_mute().unwrap_or(false),
                ),
                Err(_) => (1.0, false),
            };
            (fmt, v, m)
        } else {
            (String::new(), 1.0, false)
        };

        out.push(RawManagedEndpoint {
            is_default: def_console.as_deref() == Some(id.as_str()),
            is_default_comm: def_comm.as_deref() == Some(id.as_str()),
            endpoint_id: id,
            flow: normalized_flow.to_string(),
            friendly_name: friendly,
            device_desc: desc,
            container_id,
            state: state_label.to_string(),
            format,
            volume,
            muted,
        });
    }

    out.sort_by(|a, b| {
        let rank = |item: &RawManagedEndpoint| -> u8 {
            if item.is_default {
                0
            } else if item.is_default_comm {
                1
            } else if item.state == "active" {
                2
            } else if item.state == "unplugged" {
                3
            } else {
                4
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.friendly_name.to_lowercase().cmp(&b.friendly_name.to_lowercase()))
    });

    Ok(out)
}

/// 打开 Windows 经典声音控制面板（`"capture"` 跳转到录制页，其余默认跳转到播放页）。
pub fn open_windows_sound_panel(tab: &str) -> Result<(), String> {
    use windows::core::w;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let arg = if tab.eq_ignore_ascii_case("capture") {
        "mmsys.cpl,,1"
    } else {
        "mmsys.cpl,,0"
    };
    let arg_w = to_wide(arg);
    let ret = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("control.exe"),
            PCWSTR(arg_w.as_ptr()),
            None,
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) > 32 {
        Ok(())
    } else {
        Err(format!(
            "打开 Windows 声音控制面板失败（返回值 {}）",
            ret.0 as isize
        ))
    }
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

/// 轻量读取单个音频端点的友好名称与静音状态（直接按 ID 定位，避免全量枚举并激活全部麦克风的 IAudioClient）。
#[must_use]
pub fn get_endpoint_friendly_name_and_mute(endpoint_id: &str) -> (Option<String>, bool) {
    let _com = ComGuard::new_mta();
    let Ok(ep) = enumerator() else {
        return (None, false);
    };
    let Ok(dev) = device_by_id(&ep, endpoint_id) else {
        return (None, false);
    };
    let name = friendly_name(&dev);
    let muted = endpoint_volume(&dev)
        .and_then(|v| v.get_mute())
        .unwrap_or(false);
    (name, muted)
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

#[allow(non_snake_case)]
fn PKEY_Device_FriendlyName_ref() -> PROPERTYKEY {
    windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName
}

#[allow(non_snake_case)]
fn PKEY_Device_DeviceDesc_ref() -> PROPERTYKEY {
    windows::Win32::Devices::FunctionDiscovery::PKEY_Device_DeviceDesc
}

/// 读取端点属性存储中的字符串属性（自动释放 COM 内存）。
fn read_property_string(dev: &IMMDevice, key: &PROPERTYKEY) -> Option<String> {
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::STGM_READ;
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let prop = store.GetValue(key).ok()?;
        let s = PropVariantToStringAlloc(&prop).ok()?;
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const c_void));
        out
    }
}

/// 读设备友好名。
fn friendly_name(dev: &IMMDevice) -> Option<String> {
    read_property_string(dev, &PKEY_Device_FriendlyName_ref())
}

/// 读取活跃音频端点的真实混音格式标签（采样率 / 位深 / 声道数）。
fn read_mix_format_label(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
        let fmt_ptr = client.GetMixFormat().ok()?;
        if fmt_ptr.is_null() {
            return None;
        }
        // SAFETY: WAVEFORMATEX 为 packed 结构，使用 read_unaligned 读取后再立即 CoTaskMemFree。
        let fmt = std::ptr::read_unaligned(fmt_ptr);
        CoTaskMemFree(Some(fmt_ptr.cast()));

        let sr = fmt.nSamplesPerSec;
        let bits = fmt.wBitsPerSample;
        let ch = fmt.nChannels;
        if sr == 0 || bits == 0 {
            return None;
        }
        let sr_text = if sr % 1000 == 0 {
            format!("{}kHz", sr / 1000)
        } else {
            format!("{:.1}kHz", sr as f64 / 1000.0)
        };
        let ch_suffix = match ch {
            1 => " · 单声道".to_string(),
            2 => String::new(),
            n if n > 2 => format!(" · {n}ch"),
            _ => String::new(),
        };
        Some(format!("{sr_text} / {bits}bit{ch_suffix}"))
    }
}
