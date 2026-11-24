//! COM 单元生命周期守卫与未文档化接口通用创建辅助。

use std::ffi::c_void;

use windows::core::GUID;
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    COINIT_MULTITHREADED,
};

#[link(name = "ole32")]
extern "system" {
    #[link_name = "CoCreateInstance"]
    fn co_create_instance_sys(
        rclsid: *const GUID,
        punkouter: *mut c_void,
        dwclscontext: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> i32;
}

/// 线程作用域内的 COM 初始化 RAII 守卫，退出作用域时按配对原则释放。
pub struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    /// 以多线程单元模式（MTA）初始化 COM；若当前线程已初始化则遵循既有线程模型。
    #[must_use]
    pub fn new_mta() -> Self {
        // SAFETY: 标准线程局部 COM 初始化，返回值 `is_ok()` 时（含 `S_FALSE`）配对 `CoUninitialize`。
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }

    /// 以单线程套间模式（STA + 禁用 OLE1DDE）初始化 COM，适用于文件/Shell 对话框。
    #[must_use]
    pub fn new_sta() -> Self {
        // SAFETY: 同上，STA 初始化供当前线程内的对话框与 Shell COM 组件使用。
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: 与当前线程成功的 `CoInitializeEx` 严格配对。
            unsafe { CoUninitialize() };
        }
    }
}

/// 直接调用 `ole32!CoCreateInstance`，供尚未被 `windows` crate 导出的未文档化接口（如 `IPolicyConfig`）使用。
///
/// # Safety
///
/// 调用方必须保证 `rclsid`、`riid` 与 `ppv` 均指向合法内存，并在返回 `hr >= 0` 时接管并释放 `*ppv`。
pub unsafe fn co_create_instance_raw(
    rclsid: *const GUID,
    dwclscontext: u32,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> i32 {
    co_create_instance_sys(rclsid, std::ptr::null_mut(), dwclscontext, riid, ppv)
}
