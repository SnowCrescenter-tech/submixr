//! WinRT 工厂激活探测、vtable 槽位诊断与真机峰值/写入自检探针。

use std::ffi::c_void;

use windows::core::HRESULT;

use crate::platform::com::ComGuard;

use super::ffi::{
    format_guid, free_hstring_ptr, hstring_ptr_to_string, probe_ptr, query_factory,
    read_default_endpoint, release, IAudioPolicyConfigFactoryVtbl, E_CONSOLE, E_RENDER, IID_21H2,
    IID_DOWNLEVEL, SLOT_CLEAR, SLOT_GET, SLOT_SET,
};
use super::store::{clear_all_persisted, set_persisted_endpoint};

/// 一次成功激活的结果。
#[derive(Debug, Clone)]
pub struct FactoryInfo {
    /// 命中的 IID 字符串
    pub iid: String,
    /// 变体描述
    pub variant: &'static str,
    /// 读回的默认渲染端点 ID（验证接口真的可用，而不只是激活成功）
    pub default_render: Option<String>,
}

/// 试探结果 —— 两个 IID 的落败原因都要保留，便于排障。
#[derive(Debug, Clone)]
pub struct ProbeFailure {
    /// downlevel IID 的失败 HRESULT
    pub downlevel_hr: String,
    /// 21H2 IID 的失败 HRESULT
    pub h2_hr: String,
}

impl std::fmt::Display for ProbeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "downlevel(2a59116d…): {}；21H2(ab3d4648…): {}",
            self.downlevel_hr, self.h2_hr
        )
    }
}

/// 试探并激活工厂（先 21H2+，失败回退 downlevel）。
pub fn probe_factory() -> Result<FactoryInfo, ProbeFailure> {
    let _com = ComGuard::new_mta();

    let h2_err = match unsafe { query_factory(&IID_21H2) } {
        Ok(ptr) => {
            let default_render = unsafe { read_default_endpoint(ptr) };
            unsafe { release(ptr) };
            crate::debug_log::debug(
                "policy",
                format!("AudioPolicy 21H2+ 激活成功（{:?}）", default_render),
            );
            return Ok(FactoryInfo {
                iid: format_guid(&IID_21H2),
                variant: "21H2+（Win11）",
                default_render,
            });
        }
        Err(e) => e,
    };

    let dl_err = match unsafe { query_factory(&IID_DOWNLEVEL) } {
        Ok(ptr) => {
            let default_render = unsafe { read_default_endpoint(ptr) };
            unsafe { release(ptr) };
            crate::debug_log::debug(
                "policy",
                format!("AudioPolicy Downlevel 激活成功（{:?}）", default_render),
            );
            return Ok(FactoryInfo {
                iid: format_guid(&IID_DOWNLEVEL),
                variant: "Downlevel（Win10 1809~20H2）",
                default_render,
            });
        }
        Err(e) => e,
    };

    crate::debug_log::error(
        "policy",
        format!("AudioPolicy 双 IID 探测均失败：21H2={h2_err}, downlevel={dl_err}"),
    );
    Err(ProbeFailure {
        downlevel_hr: dl_err,
        h2_hr: h2_err,
    })
}

/// 真机听感验证：监控各渲染端点 `IAudioMeterInformation::GetPeakValue()` 峰值。
pub fn monitor_endpoint_peaks(seconds: u64) -> Result<String, String> {
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE, eRender,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let _com = ComGuard::new_mta();
    let mut s = String::new();
    // SAFETY: 本函数内完成 COM 端点枚举与峰值采样，退出作用域后统一释放接口与 COM。
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("CoCreateInstance: 0x{:08X}", e.code().0 as u32))?;

        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints: 0x{:08X}", e.code().0 as u32))?;
        let count = collection.GetCount().unwrap_or(0);
        s.push_str(&format!("活跃渲染端点数 = {count}\n"));

        let mut items: Vec<(String, IAudioMeterInformation)> = Vec::new();
        for i in 0..count {
            let Ok(dev) = collection.Item(i) else { continue };
            let name = dev
                .GetId()
                .map(|p| p.to_string().unwrap_or_default())
                .unwrap_or_default();
            match dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                Ok(meter) => items.push((name, meter)),
                Err(e) => {
                    s.push_str(&format!(
                        "  [跳过] Activate 失败 0x{:08X}: {name}\n",
                        e.code().0 as u32
                    ));
                }
            }
        }

        let mut maxes: Vec<f32> = vec![0.0; items.len()];
        let iters = seconds * 50;
        for _ in 0..iters {
            for (idx, (_, meter)) in items.iter().enumerate() {
                if let Ok(p) = meter.GetPeakValue() {
                    if p > maxes[idx] {
                        maxes[idx] = p;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        s.push_str(&format!("\n采样 {seconds}s，各端点最大峰值：\n"));
        for (idx, (name, _)) in items.iter().enumerate() {
            let short = if name.len() > 60 {
                &name[name.len() - 60..]
            } else {
                name
            };
            let bar = "█".repeat((maxes[idx] * 30.0) as usize);
            s.push_str(&format!("  {:.4} {bar:<30} ...{short}\n", maxes[idx]));
        }
        let loud: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(i, _)| maxes[*i] > 0.001)
            .collect();
        s.push_str(&format!("\n有声音的端点数 = {}\n", loud.len()));
        for (i, (name, _)) in loud {
            let short = if name.len() > 55 {
                &name[name.len() - 55..]
            } else {
                name
            };
            s.push_str(&format!("  ★ {:.4}  ...{short}\n", maxes[i]));
        }
    }
    Ok(s)
}

/// 安全探针：只 QueryInterface 并打印 vtable 各槽地址，不调用任何方法。
pub fn dump_vtable() -> Result<String, String> {
    let ptr = probe_ptr()?;
    let mut s = String::new();
    s.push_str(&format!("接口指针 = {ptr:p}\n"));
    unsafe {
        let vtbl = *(ptr as *mut *const *const c_void);
        s.push_str(&format!("vtable 基址 = {vtbl:p}\n"));
        if vtbl.is_null() {
            return Err("vtable 为空".into());
        }
        for i in 0..25 {
            let fn_ptr = *vtbl.add(i);
            let tag = match i {
                0 => "QueryInterface",
                1 => "AddRef",
                2 => "Release",
                x if x == SLOT_SET => "★ SetPersisted",
                x if x == SLOT_GET => "★ GetPersisted",
                x if x == SLOT_CLEAR => "★ ClearAll",
                _ => "stub",
            };
            s.push_str(&format!("  [{i:>2}] {fn_ptr:p}  {tag}\n"));
        }
    }
    unsafe { release(ptr) };
    Ok(s)
}

/// 槽位扫描：在指定槽位上按 Get 签名调用，报告 HRESULT。
pub fn probe_slot(slot: usize) -> Result<String, String> {
    let ptr = probe_ptr()?;
    let mut s = String::new();
    unsafe {
        let vtbl = *(ptr as *mut *const *const c_void);
        type GetFn =
            unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT;
        let f: GetFn = std::mem::transmute(*vtbl.add(slot));
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = f(ptr, 0, E_RENDER, E_CONSOLE, &mut out);
        s.push_str(&format!(
            "slot {slot}: HRESULT=0x{:08X} out={out:p}",
            hr.0 as u32
        ));
        if hr.is_ok() && !out.is_null() {
            if let Some(v) = hstring_ptr_to_string(out) {
                s.push_str(&format!(" 读回={v}"));
            }
            free_hstring_ptr(out);
        }
        release(ptr);
    }
    Ok(s)
}

/// 交叉验证：换 IID 变体再扫指定槽位（1 参数 Clear 签名）。
pub fn probe_slot_variant(slot: usize, use_21h2: bool) -> Result<String, String> {
    let iid = if use_21h2 { IID_21H2 } else { IID_DOWNLEVEL };
    let ptr = unsafe { query_factory(&iid)? };
    let mut s = String::new();
    unsafe {
        let vtbl = *(ptr as *mut *const *const c_void);
        type ClearFn = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        let f: ClearFn = std::mem::transmute(*vtbl.add(slot));
        let hr = f(ptr);
        s.push_str(&format!(
            "{} slot {slot}: HRESULT=0x{:08X}",
            if use_21h2 { "21H2" } else { "Downlevel" },
            hr.0 as u32
        ));
        release(ptr);
    }
    Ok(s)
}

/// 安全槽位扫描：用 1 参数（Clear）签名扫槽位。
pub fn probe_slot_clear_sig(slot: usize) -> Result<String, String> {
    let ptr = probe_ptr()?;
    let mut s = String::new();
    unsafe {
        let vtbl = *(ptr as *mut *const *const c_void);
        type ClearFn = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        let f: ClearFn = std::mem::transmute(*vtbl.add(slot));
        let hr = f(ptr);
        s.push_str(&format!("slot {slot}: HRESULT=0x{:08X}", hr.0 as u32));
        release(ptr);
    }
    Ok(s)
}

/// 只调 Clear（无参数，无 HSTRING）。
pub fn probe_clear_only() -> Result<String, String> {
    let ptr = probe_ptr()?;
    let mut s = String::new();
    unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let clear_fn = (*vtbl).clear_all_persisted_application_default_endpoints;
        let hr = clear_fn(ptr);
        s.push_str(&format!(
            "Clear(槽 {SLOT_CLEAR}) → HRESULT 0x{:08X}",
            hr.0 as u32
        ));
        release(ptr);
    }
    Ok(s)
}

/// 只调 Get 并打印 HRESULT。
pub fn probe_get_only() -> Result<String, String> {
    let ptr = probe_ptr()?;
    let mut s = String::new();
    unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let get_fn = (*vtbl).get_persisted_default_audio_endpoint;
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr0 = get_fn(ptr, 0, E_RENDER, E_CONSOLE, &mut out);
        s.push_str(&format!("Get(pid=0)     → 0x{:08X}  out={out:p}", hr0.0 as u32));
        let mut out2: *mut c_void = std::ptr::null_mut();
        let my = std::process::id();
        let hr1 = get_fn(ptr, my, E_RENDER, E_CONSOLE, &mut out2);
        s.push_str(&format!(
            "\nGet(pid={my}) → 0x{:08X}  out={out2:p}",
            hr1.0 as u32
        ));
        let hr = if hr1.is_ok() { hr1 } else { hr0 };
        out = if !out2.is_null() { out2 } else { out };
        if hr.is_ok() && !out.is_null() {
            if let Some(v) = hstring_ptr_to_string(out) {
                s.push_str(&format!("\n  读回 = {v}"));
            }
            free_hstring_ptr(out);
        }
        release(ptr);
    }
    Ok(s)
}

/// 真机写测试：跳过已知不可靠的 Get，直接验证 `SetPersistedDefaultAudioEndpoint` 与恢复。
pub fn self_test_write() -> Result<String, String> {
    let mut s = String::new();
    let pid: u32 = std::env::args()
        .position(|a| a == "--pid")
        .and_then(|i| std::env::args().nth(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(std::process::id);

    eprintln!("[write:1] 开始，probe_ptr()…");

    let eps = submixr_audio::PhysicalEndpoint::enumerate()
        .map_err(|e| format!("枚举端点失败：{e}"))?;
    if eps.len() < 2 {
        return Err(format!("只有 {} 个端点（需 >=2）", eps.len()));
    }
    let id_a = eps[0].device.endpoint_id.clone();
    let id_b = eps[1].device.endpoint_id.clone();
    s.push_str(&format!("端点 A = {}\n", eps[0].device.friendly_name));
    s.push_str(&format!("端点 B = {}\n", eps[1].device.friendly_name));
    s.push_str(&format!("目标 pid = {pid}\n"));

    eprintln!("[write:2] 跳过 Get（该方法已知不可靠），直接 Set…");
    let before: Option<String> = None;
    s.push_str("[1] 跳过 Get（维护者确认该方法不填值；实测会崩）\n");

    eprintln!("[write:4] 调用 set_persisted_endpoint(pid={pid}, B)…（崩溃就在这一步）");
    set_persisted_endpoint(pid, &id_b)
        .map_err(|e| format!("SetPersistedDefaultAudioEndpoint 失败：{e}"))?;
    eprintln!("[write:5] set 返回 OK");
    s.push_str("[2] SetPersistedDefaultAudioEndpoint → S_OK\n");
    s.push_str("[3] 跳过 Get（同上）\n");
    s.push_str(
        "[4] Set 已返回 S_OK —— 请人工在 Windows 设置 > 声音 > 音量合成器 中核对本应用输出设备\n",
    );

    let keep = std::env::args().any(|a| a == "--keep");
    if keep {
        s.push_str("[5] --keep 指定：保留写入值，供注册表/系统 UI 验证\n");
    } else {
        match &before {
            Some(orig) => {
                set_persisted_endpoint(pid, orig)?;
                s.push_str("[5] 已恢复原值\n");
            }
            None => {
                let _ = clear_all_persisted();
                s.push_str("[5] 原值为空，已 ClearAllPersisted\n");
            }
        }
    }
    let _ = id_a;
    Ok(s)
}
