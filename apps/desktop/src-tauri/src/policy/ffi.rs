//! `IAudioPolicyConfigFactory` WinRT ABI 虚表声明、IID 变体、激活探测与 `HSTRING` 编解码辅助。

use std::ffi::c_void;

use windows::core::{GUID, HRESULT, HSTRING, PCWSTR};
use windows::Win32::System::WinRT::RoGetActivationFactory;

/// Downlevel（Win10 1809 ~ 20H2）IID。
pub const IID_DOWNLEVEL: GUID = GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258);
/// 21H2+（Win11 起）IID。
pub const IID_21H2: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);

/// WinRT 运行时类名（不是 CLSID，要用 `RoGetActivationFactory` + `QueryInterface`）。
const RUNTIME_CLASS: PCWSTR = windows::core::w!("Windows.Media.Internal.AudioPolicyConfig");

/// `EDataFlow` 的渲染方向。
pub(super) const E_RENDER: i32 = 0;
/// `ERole::eConsole`。
pub(super) const E_CONSOLE: i32 = 0;
/// `ERole::eMultimedia`。
pub(super) const E_MULTIMEDIA: i32 = 1;
/// `ERole::eCommunications`。
pub(super) const E_COMMUNICATIONS: i32 = 2;

/// `IMMDevice` 设备接口类 GUID（render 方向）。
pub const DEVINTERFACE_AUDIO_RENDER: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
/// SWD 路径前缀。
pub const MMDEVAPI_TOKEN: &str = "\\\\?\\SWD#MMDEVAPI#";

/// `IAudioPolicyConfigFactory` 的 vtable。
///
/// 构成：`IInspectable` 6 槽（槽 0..5）+ 19 个 `__incomplete__` 占位存根（槽 6..24）+ 3 个真实方法（槽 25..27）。
/// 所有 19 个占位存根不可删除，否则真实方法槽位偏移将导致崩溃或错调。
#[repr(C)]
pub struct IAudioPolicyConfigFactoryVtbl {
    // ---- IInspectable（6 槽，槽 0..5）----
    pub query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    pub get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT,
    pub get_runtime_class_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    pub get_trust_level: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,

    // ---- 19 个 __incomplete__ 占位（槽 6..24）----
    pub stub_06: unsafe extern "system" fn() -> HRESULT,
    pub stub_07: unsafe extern "system" fn() -> HRESULT,
    pub stub_08: unsafe extern "system" fn() -> HRESULT,
    pub stub_09: unsafe extern "system" fn() -> HRESULT,
    pub stub_10: unsafe extern "system" fn() -> HRESULT,
    pub stub_11: unsafe extern "system" fn() -> HRESULT,
    pub stub_12: unsafe extern "system" fn() -> HRESULT,
    pub stub_13: unsafe extern "system" fn() -> HRESULT,
    pub stub_14: unsafe extern "system" fn() -> HRESULT,
    pub stub_15: unsafe extern "system" fn() -> HRESULT,
    pub stub_16: unsafe extern "system" fn() -> HRESULT,
    pub stub_17: unsafe extern "system" fn() -> HRESULT,
    pub stub_18: unsafe extern "system" fn() -> HRESULT,
    pub stub_19: unsafe extern "system" fn() -> HRESULT,
    pub stub_20: unsafe extern "system" fn() -> HRESULT,
    pub stub_21: unsafe extern "system" fn() -> HRESULT,
    pub stub_22: unsafe extern "system" fn() -> HRESULT,
    pub stub_23: unsafe extern "system" fn() -> HRESULT,
    pub stub_24: unsafe extern "system" fn() -> HRESULT,

    // ---- 3 个真实方法（槽 25..27）----
    /// `SetPersistedDefaultAudioEndpoint(u32 pid, i32 flow, i32 role, HSTRING deviceId)`
    pub set_persisted_default_audio_endpoint:
        unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT,
    /// `GetPersistedDefaultAudioEndpoint(u32 pid, i32 flow, i32 role, HSTRING* deviceId)`
    pub get_persisted_default_audio_endpoint:
        unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT,
    /// `ClearAllPersistedApplicationDefaultEndpoints()`
    pub clear_all_persisted_application_default_endpoints:
        unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

const _: () = {
    const INSPECTABLE_SLOTS: usize = 6;
    const INCOMPLETE_STUBS: usize = 19;
    const REAL_METHODS: usize = 3;

    let actual =
        std::mem::size_of::<IAudioPolicyConfigFactoryVtbl>() / std::mem::size_of::<usize>();
    let expected = INSPECTABLE_SLOTS + INCOMPLETE_STUBS + REAL_METHODS;
    assert!(
        actual == expected,
        "虚表槽位不对（应为 6+19+3=28）：占位存根被误删？"
    );
};

/// `SetPersistedDefaultAudioEndpoint` 槽位。
pub const SLOT_SET: usize = 25;
/// `GetPersistedDefaultAudioEndpoint` 槽位。
pub const SLOT_GET: usize = 26;
/// `ClearAllPersistedApplicationDefaultEndpoints` 槽位。
pub const SLOT_CLEAR: usize = 27;

type QueryInterfaceFn =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;

/// 拿 `IInspectable` 工厂后手工 `QueryInterface` 到目标变体 IID。
pub(super) unsafe fn query_factory(iid: &GUID) -> Result<*mut c_void, String> {
    let hs = hstr_from_pcwstr(RUNTIME_CLASS);

    let factory: windows::core::IInspectable = match RoGetActivationFactory(&hs) {
        Ok(f) => f,
        Err(e) => {
            return Err(format!(
                "RoGetActivationFactory: 0x{:08X}",
                e.code().0 as u32
            ));
        }
    };

    let raw: *mut c_void = std::mem::transmute_copy(&factory);
    if raw.is_null() {
        return Err("工厂指针为空".into());
    }
    let vtbl = *(raw as *const *const usize);
    let qi: QueryInterfaceFn = std::mem::transmute(*vtbl);

    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = qi(raw, iid, &mut out);
    if hr.is_ok() && !out.is_null() {
        return Ok(out);
    }
    Err(format!("QueryInterface: 0x{:08X}", hr.0 as u32))
}

pub(super) unsafe fn release(ptr: *mut c_void) {
    let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
    let release_fn = (*vtbl).release;
    release_fn(ptr);
}

/// 内部：拿到一个可用指针（优先 21H2，失败回退 downlevel）。
pub(super) fn probe_ptr() -> Result<*mut c_void, String> {
    unsafe {
        if let Ok(p) = query_factory(&IID_21H2) {
            return Ok(p);
        }
        if let Ok(p) = query_factory(&IID_DOWNLEVEL) {
            return Ok(p);
        }
    }
    Err("IAudioPolicyConfigFactory 双 IID 均不可用".into())
}

/// 按 pid 读持久化默认渲染端点。
pub(super) unsafe fn read_default_endpoint_for_pid(
    ptr: *mut c_void,
    pid: u32,
) -> Result<Option<String>, String> {
    let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
    let get_fn = (*vtbl).get_persisted_default_audio_endpoint;
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = get_fn(ptr, pid, E_RENDER, E_CONSOLE, &mut out);
    if !hr.is_ok() {
        return Err(format!("GetPersisted: 0x{:08X}", hr.0 as u32));
    }
    if out.is_null() {
        return Ok(None);
    }
    let p = out as *const u16;
    let mut len = 0usize;
    while len < 512 && *p.add(len) != 0 {
        len += 1;
    }
    if len == 0 {
        return Ok(None);
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
    Ok(Some(s))
}

/// 读系统默认渲染端点（`pid=0`）。
pub(super) unsafe fn read_default_endpoint(ptr: *mut c_void) -> Option<String> {
    read_default_endpoint_for_pid(ptr, 0).unwrap_or(None)
}

pub(super) fn hstr(s: &str) -> HSTRING {
    HSTRING::from(s)
}

fn hstr_from_pcwstr(s: PCWSTR) -> HSTRING {
    let mut len = 0usize;
    unsafe {
        let mut p = s.0;
        while *p != 0 {
            len += 1;
            p = p.add(1);
        }
        HSTRING::from_wide(std::slice::from_raw_parts(s.0, len))
    }
}

pub(super) fn hstring_ptr_to_string(p: *mut c_void) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let h: &HSTRING = unsafe { &*(p as *const HSTRING) };
    let s = h.to_string_lossy();
    if s.is_empty() { None } else { Some(s) }
}

pub(super) fn free_hstring_ptr(p: *mut c_void) {
    if p.is_null() {
        return;
    }
    let h: HSTRING = unsafe { std::ptr::read(p as *const HSTRING) };
    drop(h);
}

#[cfg(test)]
pub(super) fn format_hr(hr: HRESULT) -> String {
    format!("0x{:08X}", hr.0 as u32)
}

pub(super) fn format_guid(g: &GUID) -> String {
    format!(
        "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}
