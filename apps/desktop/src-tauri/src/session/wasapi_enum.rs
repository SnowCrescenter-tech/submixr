//! WASAPI 音频会话与物理端点电平表枚举。

use std::collections::HashSet;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, EDataFlow, IAudioSessionControl2,
    IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

use crate::platform::win_str::to_wide;

use super::proc_lookup::{exe_name_from_pid, exe_path_from_pid};

/// 一次全量 WASAPI 枚举产出的原始会话数据。
pub(super) struct RawSession {
    pub(super) session_id: String,
    pub(super) pid: u32,
    pub(super) exe_name: Option<String>,
    pub(super) exe_path: Option<String>,
    pub(super) volume: ISimpleAudioVolume,
    pub(super) meter: Option<IAudioMeterInformation>,
    pub(super) is_active: bool,
}

/// 激活指定物理端点（或回退系统默认端点）的电平测量接口。
pub(super) fn activate_endpoint_meter(
    flow: EDataFlow,
    target_id: Option<&str>,
    errors: &mut Vec<String>,
) -> Option<IAudioMeterInformation> {
    let kind = if flow == eRender { "输出" } else { "麦克风" };

    // SAFETY: 仅在专属会话 COM 线程内执行只读 COM 枚举与 Activate。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                Ok(e) => e,
                Err(e) => {
                    errors.push(format!("{kind}：MMDeviceEnumerator 创建失败 {e}"));
                    return None;
                }
            };
        if let Some(id) = target_id.filter(|s| !s.trim().is_empty()) {
            let wide = to_wide(id);
            if let Ok(dev) = enumerator.GetDevice(PCWSTR::from_raw(wide.as_ptr())) {
                if let Ok(m) = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                    return Some(m);
                }
            }
        }
        let device: IMMDevice = match enumerator.GetDefaultAudioEndpoint(flow, eConsole) {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{kind}：无默认端点 {e}"));
                return None;
            }
        };
        match device.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
            Ok(m) => Some(m),
            Err(e) => {
                errors.push(format!("{kind}：端点不支持 meter {e}"));
                None
            }
        }
    }
}

/// 遍历全部活跃渲染端点并枚举去重后的音频会话（含虚拟线缆）。
pub(super) fn enumerate_sessions() -> Result<Vec<RawSession>, String> {
    // SAFETY: 在专属 COM 线程内只读调用 WASAPI 枚举接口。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator)：{e}"))?;

        let devices: Vec<IMMDevice> = match enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
        {
            Ok(col) => {
                let n = col.GetCount().unwrap_or(0);
                let mut v = Vec::with_capacity(n as usize);
                for i in 0..n {
                    if let Ok(d) = col.Item(i) {
                        v.push(d);
                    }
                }
                v
            }
            Err(_) => Vec::new(),
        };

        let devices = if devices.is_empty() {
            match enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                Ok(d) => vec![d],
                Err(e) => return Err(format!("GetDefaultAudioEndpoint：{e}")),
            }
        } else {
            devices
        };

        let mut out: Vec<RawSession> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for device in devices {
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(list) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let Ok(count) = list.GetCount() else {
                continue;
            };

            for i in 0..count {
                if let Some(s) = read_one_session(&list, i) {
                    if seen.insert(s.session_id.clone()) {
                        out.push(s);
                    }
                }
            }
        }

        Ok(out)
    }
}

/// 读取 `CoTaskMem` 分配的 PWSTR 并释放原生内存。
unsafe fn take_com_pwstr(res: windows::core::Result<windows::core::PWSTR>) -> Option<String> {
    let pw = res.ok()?;
    if pw.is_null() {
        return None;
    }
    let s = pw.to_string().ok().filter(|v| !v.is_empty());
    CoTaskMemFree(Some(pw.0.cast()));
    s
}

/// 从枚举器提取单个会话信息与缓存接口；调用方须确保线程已初始化 COM。
unsafe fn read_one_session(list: &IAudioSessionEnumerator, index: i32) -> Option<RawSession> {
    let ctrl = list.GetSession(index).ok()?;
    let ctrl2 = ctrl.cast::<IAudioSessionControl2>().ok()?;

    let pid = ctrl2.GetProcessId().unwrap_or(0);
    let is_active = ctrl2
        .GetState()
        .map(|s| s == AudioSessionStateActive)
        .unwrap_or(false);

    // 必须优先采用实例级别 ID 区分同 exe 的多个独立音频流
    let sid = take_com_pwstr(ctrl2.GetSessionInstanceIdentifier()).unwrap_or_else(|| {
        let app_sid = take_com_pwstr(ctrl2.GetSessionIdentifier()).unwrap_or_default();
        format!("{app_sid}#{pid}#{index}")
    });

    let volume: ISimpleAudioVolume = ctrl.cast().ok()?;
    let meter: Option<IAudioMeterInformation> = ctrl.cast::<IAudioMeterInformation>().ok();

    Some(RawSession {
        session_id: sid,
        pid,
        exe_name: exe_name_from_pid(pid),
        exe_path: exe_path_from_pid(pid),
        volume,
        meter,
        is_active,
    })
}
