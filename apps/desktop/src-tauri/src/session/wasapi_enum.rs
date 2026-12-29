//! WASAPI 音频会话与物理端点电平表枚举。

use std::collections::{HashMap, HashSet};

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, AudioSessionStateInactive, EDataFlow,
    IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

use crate::platform::process::{is_current_app_process, running_processes_snapshot};
use crate::platform::win_str::to_wide;

use super::bluetooth::HostIdentity;
use super::lifecycle::{session_list, SessionSubscriptions};
use super::proc_lookup::{exe_name_from_pid, exe_path_from_pid};

/// WASAPI 返回的原始有效会话态（已过滤 `Expired` 与自身进程）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RawSessionState {
    /// 正在播放音频流。
    Active,
    /// 已注册音频会话但当前处于静音、暂停或等待播放状态。
    Inactive,
}

/// 一次全量 WASAPI 枚举产出的原始会话数据。
pub(super) struct RawSession {
    /// 只采集服务宿主中非系统提示音的会话名称。空名称仍可按活动时间判断。
    pub(super) host_display: Option<String>,
    pub(super) host_identity: Option<HostIdentity>,
    pub(super) session_id: String,
    pub(super) pid: u32,
    pub(super) exe_name: Option<String>,
    pub(super) exe_path: Option<String>,
    pub(super) endpoint_id: Option<String>,
    pub(super) volume: ISimpleAudioVolume,
    pub(super) meter: Option<IAudioMeterInformation>,
    pub(super) raw_state: RawSessionState,
}

/// 仅未指定目标时使用默认端点，避免离线设备显示其他设备的电平。
pub(super) fn activate_endpoint_meter(
    flow: EDataFlow,
    target_id: Option<&str>,
    errors: &mut Vec<String>,
) -> Option<IAudioMeterInformation> {
    let kind = if flow == eRender {
        "输出"
    } else {
        "麦克风"
    };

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
            errors.push(format!("{kind}：指定端点暂不可用"));
            return None;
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

/// 遍历全部活跃渲染端点并枚举去重后的音频会话（含虚拟线缆），对已缓存 PID 跳过重复进程路径/内核查询。
pub(super) fn enumerate_sessions(
    pid_cache: &mut HashMap<u32, (String, Option<String>)>,
    mut subscriptions: Option<&mut SessionSubscriptions>,
) -> Result<Vec<RawSession>, String> {
    // SAFETY: 在专属 COM 线程内只读调用 WASAPI 枚举接口。
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator)：{e}"))?;

        let devices: Vec<IMMDevice> =
            match enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                Ok(col) => {
                    let n = col
                        .GetCount()
                        .map_err(|e| format!("读取渲染端点数失败：{e}"))?;
                    if n == 0 {
                        // 最后一个设备被拔除时也应发布空列表，释放上一轮的会话和端点。
                        pid_cache.clear();
                        return Ok(Vec::new());
                    }
                    let mut v = Vec::with_capacity(n as usize);
                    for i in 0..n {
                        if let Ok(d) = col.Item(i) {
                            v.push(d);
                        } else if let Some(subs) = subscriptions.as_deref_mut() {
                            subs.mark_incomplete();
                        }
                    }
                    v
                }
                Err(_) => Vec::new(),
            };

        let devices = if devices.is_empty() {
            if let Some(subs) = subscriptions.as_deref_mut() {
                subs.mark_incomplete();
            }
            match enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                Ok(d) => vec![d],
                Err(e) => return Err(format!("GetDefaultAudioEndpoint：{e}")),
            }
        } else {
            devices
        };

        let alive_procs = running_processes_snapshot();
        pid_cache.retain(|pid, _| alive_procs.contains_key(pid));

        let mut out: Vec<RawSession> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for device in devices {
            let device_ep_id = take_com_pwstr(device.GetId());
            if device_ep_id.is_none() {
                if let Some(subs) = subscriptions.as_deref_mut() {
                    subs.mark_incomplete();
                }
            }
            let result = match (subscriptions.as_deref_mut(), device_ep_id.as_deref()) {
                (Some(subs), Some(id)) => subs.list(id, &device),
                _ => device
                    .Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)
                    .and_then(|mgr| session_list(&mgr)),
            };
            let Ok((list, count)) = result else {
                if let Some(subs) = subscriptions.as_deref_mut() {
                    subs.mark_incomplete();
                }
                continue;
            };

            for i in 0..count {
                if let Some(s) = read_one_session(
                    &list,
                    i,
                    device_ep_id.as_deref(),
                    &alive_procs,
                    pid_cache,
                    subscriptions.as_deref_mut(),
                ) {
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
unsafe fn read_one_session(
    list: &IAudioSessionEnumerator,
    index: i32,
    device_ep_id: Option<&str>,
    alive_procs: &HashMap<u32, String>,
    pid_cache: &mut HashMap<u32, (String, Option<String>)>,
    mut subscriptions: Option<&mut SessionSubscriptions>,
) -> Option<RawSession> {
    let Ok(ctrl) = list.GetSession(index) else {
        if let Some(subs) = subscriptions {
            subs.mark_incomplete();
        }
        return None;
    };
    let ctrl2 = ctrl.cast::<IAudioSessionControl2>().ok()?;

    let pid = ctrl2.GetProcessId().unwrap_or(0);
    // 最早阶段排除 Submixr 自身 PID，避免占用冗余 COM 音量/电平句柄
    if pid != 0 && pid == std::process::id() {
        return None;
    }

    // 在读取状态前完成订阅，避免错过首次枚举期间的激活或暂停。
    let sid = take_com_pwstr(ctrl2.GetSessionInstanceIdentifier()).unwrap_or_else(|| {
        let app_sid = take_com_pwstr(ctrl2.GetSessionIdentifier()).unwrap_or_default();
        format!("{app_sid}#{pid}#{index}")
    });
    if let Some(subs) = subscriptions.as_deref_mut() {
        subs.watch(&sid, &ctrl);
    }
    let raw_state = match ctrl2.GetState() {
        Ok(s) if s == AudioSessionStateActive => RawSessionState::Active,
        Ok(s) if s == AudioSessionStateInactive => RawSessionState::Inactive,
        _ => {
            if let Some(subs) = subscriptions {
                subs.forget(&sid);
            }
            return None;
        }
    };

    // 过滤每个物理端点常驻的休眠态系统提示音会话（PID 0）
    let is_sys_sounds = ctrl2.IsSystemSoundsSession() == S_OK;
    if is_sys_sounds && raw_state == RawSessionState::Inactive {
        return None;
    }

    // 若非活跃会话的宿主进程已退出，则属于 WASAPI 残留僵尸会话，直接过滤
    if raw_state == RawSessionState::Inactive && pid > 0 && !alive_procs.contains_key(&pid) {
        if let Some(subs) = subscriptions {
            subs.forget(&sid);
        }
        return None;
    }

    let (exe_name, exe_path) = if pid > 0 {
        if let Some((cached_name, cached_path)) = pid_cache.get(&pid) {
            (Some(cached_name.clone()), cached_path.clone())
        } else {
            let name = alive_procs
                .get(&pid)
                .cloned()
                .or_else(|| exe_name_from_pid(pid));
            let path = exe_path_from_pid(pid);
            if let Some(ref n) = name {
                pid_cache.insert(pid, (n.clone(), path.clone()));
            }
            (name, path)
        }
    } else {
        (None, None)
    };

    if is_current_app_process(pid, exe_name.as_deref()) {
        return None;
    }

    let volume: ISimpleAudioVolume = ctrl.cast().ok()?;
    let meter: Option<IAudioMeterInformation> = ctrl.cast::<IAudioMeterInformation>().ok();

    let host_display = (!is_sys_sounds
        && exe_name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case("svchost.exe")))
    .then(|| take_com_pwstr(ctrl.GetDisplayName()).unwrap_or_default());
    // 仅服务宿主需要跨实例核验。标识缺失时仍按原有的实例与设备名证据匹配。
    let host_identity = host_display.as_ref().and_then(|_| {
        Some(HostIdentity {
            pid,
            endpoint: device_ep_id?.to_owned(),
            identifier: take_com_pwstr(ctrl2.GetSessionIdentifier())?,
        })
    });
    Some(RawSession {
        host_display,
        host_identity,
        session_id: sid,
        pid,
        exe_name,
        exe_path,
        endpoint_id: device_ep_id.map(str::to_string),
        volume,
        meter,
        raw_state,
    })
}
