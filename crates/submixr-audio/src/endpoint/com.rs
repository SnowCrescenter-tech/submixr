//! COM 初始化、多媒体定时器、MMCSS、事件句柄与属性查询 RAII 守卫。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::{IMMDevice, WAVEFORMATEX};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

use crate::AudioError;

/// 在调用线程上初始化 COM（幂等）。
///
/// `RPC_E_CHANGED_MODE` 表示本线程已用别的模式初始化过 COM ——
/// 这不是错误，沿用它即可。
#[cfg(test)]
pub(crate) fn com_init() -> Result<(), AudioError> {
    let _ = com_init_tracked()?;
    Ok(())
}

/// 初始化 COM 并返回是否由本次调用实际进入（`S_OK` / `S_FALSE` 时为 `true`，`RPC_E_CHANGED_MODE` 为 `false`）。
pub(crate) fn com_init_tracked() -> Result<bool, AudioError> {
    // SAFETY: CoInitializeEx 是线程级初始化，重复调用返回 S_FALSE 或
    // RPC_E_CHANGED_MODE，两者都可安全忽略。
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_ok() {
        Ok(true)
    } else if hr.0 == 0x8001_0106u32 as i32 {
        Ok(false)
    } else {
        Err(AudioError::wasapi("CoInitializeEx", hr.0))
    }
}

/// 反初始化 COM。
pub(crate) fn com_uninit() {
    // SAFETY: 与同线程的 com_init 配对，由调用方保证顺序。
    unsafe { CoUninitialize() };
}

/// COM MTA 作用域守卫：仅当本次初始化成功进入 COM 单元时在离开作用域反初始化。
pub(crate) struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    /// 初始化当前线程的 COM MTA 单元。
    pub(crate) fn enter() -> Result<Self, AudioError> {
        Ok(Self {
            should_uninit: com_init_tracked()?,
        })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            com_uninit();
        }
    }
}

/// 从 `IMMDevice` 读取一个字符串属性。
pub(super) fn read_property_string(device: &IMMDevice, key: &PROPERTYKEY) -> String {
    // SAFETY: 全部为只读属性查询；OpenPropertyStore 返回的接口在本函数内释放。
    unsafe {
        match device.OpenPropertyStore(STGM_READ) {
            Ok(store) => match store.GetValue(key) {
                Ok(v) => v.to_string(),
                Err(_) => String::new(),
            },
            Err(_) => String::new(),
        }
    }
}

/// 读取设备 ID 字符串。
pub(super) fn read_device_id(device: &IMMDevice) -> String {
    // SAFETY: GetId 返回的子串由 CoTaskMemAlloc 分配，必须 CoTaskMemFree。
    unsafe {
        match device.GetId() {
            Ok(pwstr) => {
                let s = pwstr.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pwstr.0 as *const _));
                s
            }
            Err(_) => String::new(),
        }
    }
}

/// Windows 1ms 多媒体定时器精度守卫（离开作用域自动归还）。
///
/// 避免 Windows 10 默认 15.625ms 时钟节拍把 1~2ms 的音频轮询拖慢到 15.6ms。
pub struct TimerResolutionGuard {
    active: bool,
}

impl TimerResolutionGuard {
    /// 请求系统提高定时器精度至 1ms。
    pub fn acquire() -> Self {
        // SAFETY: 成对调用 winmm 多媒体定时器 API，1ms 为系统最小周期。
        let rc = unsafe { timeBeginPeriod(1) };
        Self { active: rc == 0 }
    }
}

impl Drop for TimerResolutionGuard {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: 与 `timeBeginPeriod(1)` 严格配对释放。
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

/// `IAudioClient::GetMixFormat` 返回内存块的 RAII 释放守卫。
pub(crate) struct MixFormatGuard(pub(crate) *mut WAVEFORMATEX);

impl Drop for MixFormatGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 释放由 `IAudioClient::GetMixFormat` 通过 COM 分配的格式块。
            unsafe { CoTaskMemFree(Some(self.0.cast())) };
        }
    }
}

/// 在当前音频线程存活期间持有 MMCSS 调度注册，退出时自动归还。
#[must_use = "须在音频线程上持有此守卫直到处理结束"]
pub struct MmcssGuard(Option<HANDLE>);

impl MmcssGuard {
    /// 尝试以 Pro Audio 任务运行，系统拒绝注册时沿用普通线程调度。
    pub fn enter_pro_audio() -> Self {
        let mut task_idx: u32 = 0;
        // SAFETY: 线程内注册 MMCSS Pro Audio 实时调度特性，退出通过 `AvRevertMmThreadCharacteristics` 释放。
        let handle =
            unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_idx) };
        Self(handle.ok())
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            // SAFETY: 释放同线程注册的 MMCSS 句柄。
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
        }
    }
}

pub(crate) struct EventGuard(pub(crate) HANDLE);

impl Drop for EventGuard {
    fn drop(&mut self) {
        // SAFETY: 关闭 `CreateEventW` 返回的内核事件句柄。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// 检查无害引用的辅助占位：允许 `PCWSTR` 导入保持与 `windows` 版本一致。
#[allow(dead_code)]
pub(crate) fn null_pcwstr() -> PCWSTR {
    PCWSTR::null()
}
