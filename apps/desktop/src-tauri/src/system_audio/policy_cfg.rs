//! 未文档化 COM 接口 `IPolicyConfig` 封装与默认音频端点切换能力探测。

use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Media::Audio::ERole;

use crate::platform::com::{co_create_instance_raw, ComGuard};
use crate::platform::win_str::to_wide;

/// `CLSID_CPolicyConfigClient` —— `IPolicyConfig` 的实现类。
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);
/// `IID_IPolicyConfig` —— Win7 起的版本。
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xF8679F50_850A_41CF_9C72_430F290290C8);
/// `IID_IPolicyConfigVista` —— Vista 兜底版本。
const IID_IPOLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x568B9108_44BF_40B4_9006_86AFE5212064);

const CLSCTX_ALL_LOCAL: u32 = 0x17;

/// `IPolicyConfig` 的原始 vtable（方法顺序按二进制 ABI 严格对齐，不可调整）。
#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_mix_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> i32,
    get_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut c_void) -> i32,
    reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> i32,
    set_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const c_void) -> i32,
    get_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64) -> i32,
    set_processing_period:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, i64, i64) -> i32,
    get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i32) -> i32,
    set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, i32) -> i32,
    get_property_value:
        unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void, *mut c_void) -> i32,
    set_property_value:
        unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void, *const c_void) -> i32,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> i32,
    set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> i32,
}

/// `IPolicyConfig` 的 COM 包装。
pub(super) struct PolicyConfig {
    ptr: *mut c_void,
}

// SAFETY: 每次在独立函数内创建并释放，不跨线程共享同一实例。
unsafe impl Send for PolicyConfig {}

impl PolicyConfig {
    /// 创建 `IPolicyConfig` 实例（优先 Win7+ IID，失败回退 Vista IID）。
    pub(super) fn new() -> Result<Self, String> {
        // SAFETY: 传入静态合法 CLSID/IID 与局部输出指针，仅在 `hr >= 0` 且非空时接管所有权。
        unsafe {
            for iid in [&IID_IPOLICY_CONFIG, &IID_IPOLICY_CONFIG_VISTA] {
                let mut raw: *mut c_void = ptr::null_mut();
                let hr = co_create_instance_raw(
                    &CLSID_POLICY_CONFIG_CLIENT,
                    CLSCTX_ALL_LOCAL,
                    iid,
                    &mut raw,
                );
                if hr >= 0 && !raw.is_null() {
                    return Ok(Self { ptr: raw });
                }
            }
            Err(
                "无法创建 IPolicyConfig（系统不支持该未文档化接口）。\
                 默认设备切换不可用，其余功能不受影响。"
                    .into(),
            )
        }
    }

    fn vtbl(&self) -> &IPolicyConfigVtbl {
        unsafe { &**(self.ptr as *const *const IPolicyConfigVtbl) }
    }

    /// `SetDefaultEndpoint(deviceId, role)`
    pub(super) fn set_default_endpoint(&self, device_id: &str, role: ERole) -> Result<(), String> {
        let wide = to_wide(device_id);
        let hr =
            unsafe { (self.vtbl().set_default_endpoint)(self.ptr, PCWSTR(wide.as_ptr()), role) };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetDefaultEndpoint 失败：HRESULT 0x{hr:08X}"))
        }
    }

    /// `SetEndpointVisibility(deviceId, visible)`：`true` 启用，`false` 禁用。
    pub(super) fn set_endpoint_visibility(
        &self,
        device_id: &str,
        visible: bool,
    ) -> Result<(), String> {
        let wide = to_wide(device_id);
        let hr = unsafe {
            (self.vtbl().set_endpoint_visibility)(
                self.ptr,
                PCWSTR(wide.as_ptr()),
                i32::from(visible),
            )
        };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetEndpointVisibility 失败：HRESULT 0x{hr:08X}"))
        }
    }
}

impl Drop for PolicyConfig {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.vtbl().release)(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

/// 探测本模块的 API 是否可用（供 UI 决定是否灰显；结果按进程级缓存避免重复 COM 实例化）。
///
/// 返回 `(policy_config_ok, reason)`。
#[must_use]
pub fn probe_capabilities() -> (bool, Option<String>) {
    static CACHE: OnceLock<(bool, Option<String>)> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let _com = ComGuard::new_mta();
            match PolicyConfig::new() {
                Ok(_) => (true, None),
                Err(e) => (false, Some(e)),
            }
        })
        .clone()
}
