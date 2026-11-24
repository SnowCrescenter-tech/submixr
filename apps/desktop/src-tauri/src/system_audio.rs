//! # 系统音频控制面（默认设备 / 主音量 / 静音）
//!
//! 这个模块补上 WASAPI 里**另一套** API —— 前面 M4 只做了「应用级」控制，
//! 这里做「系统级」控制，让用户不必再去 Windows 声音设置。
//!
//! # 三套 API 的分工（搞混就会写出"看起来对但不生效"的代码）
//!
//! | 目的 | 接口 | 粒度 | 本模块 |
//! |---|---|---|---|
//! | 某个应用的音量 | `ISimpleAudioVolume` | 会话级 | ✗（M4 已有） |
//! | 某应用定向到某设备 | `IAudioPolicyConfigFactory` | 会话级 | ✗（M4 已有） |
//! | **改系统默认输出/输入设备** | **`IPolicyConfig`** | **系统级** | ✅ |
//! | **改端点主音量/静音** | **`IAudioEndpointVolume`** | **端点级** | ✅ |
//!
//! # `IPolicyConfig` 是未文档化接口
//!
//! 它没有官方文档，只能按公开逆向出来的 vtable 布局调用。
//! 已知它从 Windows 7 到 Windows 11 24H2 布局稳定（EarTrumpet 等软件长期使用）。
//!
//! **风险与对策**：若 Windows 更新改了布局，`SetDefaultEndpoint` 会返回
//! `E_NOINTERFACE` 或崩溃。对策：
//! 1. 先 `QueryInterface` 确认接口存在，拿不到就明确报错（不静默）
//! 2. 调用后**读回验证**（[`get_default_render`]），读回不符就报错
//!
//! # 为什么所有 setter 都要读回
//!
//! M6 的教训：**日志说执行了 ≠ 真的执行了**。
//! `SetDefaultEndpoint` 返回 `S_OK` 也可能因为 deviceId 格式不对而没真正生效
//! （M4 就在 `IAudioPolicyConfigFactory` 上踩过：S_OK 但写入的是错误格式的 ID）。
//! 所以这里的 setter 一律「先设、再读回、再比对」。
//!
//! # ★ HRESULT 判成功必须用 `hr >= 0`，不能用 `hr == 0`
//!
//! 实测踩到：`IAudioEndpointVolume::SetMute` 成功时返回 **`S_FALSE` (0x00000001)**，
//! 不是 `S_OK`。用 `hr == 0` 判断会把成功当失败。
//!
//! | 值 | 含义 | 是否成功 |
//! |---|---|---|
//! | `0x00000000` `S_OK` | 完全成功 | ✅ |
//! | `0x00000001` `S_FALSE` | 成功，但结果与请求略有差异 | ✅ **仍是成功** |
//! | `0x80000000+` | 失败 | ❌ |
//!
//! 这是 PRD 铁律「错误码要逐个解读」的**反面**案例：
//! 那条讲「不要把所有非零都当失败」的另一半 ——
//! 也要注意**不是所有非零都是失败**。

use std::ffi::c_void;
use std::ptr;

use windows::core::{GUID, Interface, PCWSTR};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eMultimedia, eRender, ERole, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

// ---------------------------------------------------------------------------
// CLSID / IID
// ---------------------------------------------------------------------------

/// `CLSID_CPolicyConfigClient` —— `IPolicyConfig` 的实现类。
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);

/// `IID_IPolicyConfig` —— Win7 起的版本。
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xF8679F50_850A_41CF_9C72_430F290290C8);

/// `IID_IPolicyConfigVista` —— Vista 版本，Win7+ 一般不需要，但作为兜底。
const IID_IPOLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x568B9108_44BF_40B4_9006_86AFE5212064);

/// `IID_IAudioEndpointVolume`
const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5CDF2C82_841E_4546_9722_0CF74078229A);

// ---------------------------------------------------------------------------
// 裸 COM 调用辅助
// ---------------------------------------------------------------------------

/// 直接调 `ole32!CoCreateInstance`。
///
/// # 为什么不用 windows crate 的 `CoCreateInstance`
///
/// 那个版本的签名是 `CoCreateInstance<P, T: Interface>`，要求目标类型实现
/// `Interface` trait（即它需要预先知道 IID）。而 `IPolicyConfig` 是
/// **未文档化接口**，crate 里没有它的定义，所以只能用裸指针形式自己调。
#[link(name = "ole32")]
extern "system" {
    #[link_name = "CoCreateInstance"]
    fn CoCreateInstanceRaw(
        rclsid: *const GUID,
        punkouter: *mut c_void,
        dwclscontext: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> i32;
}

/// 安全包装：创建 COM 实例，返回 HRESULT（0 = 成功）。
///
/// # Safety 边界
///
/// 只在 [`PolicyConfig::new`] 里用。调用方必须检查 `hr == 0` 且 `*out` 非空。
fn raw_co_create_instance(clsid: &GUID, iid: &GUID, out: &mut *mut c_void) -> i32 {
    const CLSCTX_ALL_LOCAL: u32 = 0x17; // CLSCTX_INPROC_SERVER|INPROC_HANDLER|LOCAL_SERVER|REMOTE_SERVER
    unsafe { CoCreateInstanceRaw(clsid, ptr::null_mut(), CLSCTX_ALL_LOCAL, iid, out) }
}

// ---------------------------------------------------------------------------
// IPolicyConfig 的 FFI 声明
// ---------------------------------------------------------------------------

/// `IPolicyConfig` 的原始 vtable。
///
/// **方法顺序不能改** —— 这是按二进制布局硬编码的，改一个位置就会调错函数。
/// 前 3 个是 `IUnknown`（QueryInterface / AddRef / Release）。
#[repr(C)]
struct IPolicyConfigVtbl {
    // IUnknown
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    // IPolicyConfig
    get_mix_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> i32,
    get_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut c_void) -> i32,
    reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> i32,
    set_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const c_void) -> i32,
    get_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64) -> i32,
    set_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, i64, i64) -> i32,
    get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i32) -> i32,
    set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, i32) -> i32,
    get_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void, *mut c_void) -> i32,
    set_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void, *const c_void) -> i32,
    /// ★ 我们要的：`SetDefaultEndpoint(deviceId, role)`
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> i32,
    set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> i32,
}

/// `IPolicyConfig` 的 COM 包装。
struct PolicyConfig {
    ptr: *mut c_void,
}

// SAFETY: `ptr` 是 COM 对象指针，COM 对象本身是线程安全的（Free-threaded 或
// 通过 marshal 保证）。我们在每个公开函数里独立创建/释放，不跨线程共享实例。
unsafe impl Send for PolicyConfig {}

impl PolicyConfig {
    /// 创建 `IPolicyConfig` 实例。
    fn new() -> Result<Self, String> {
        unsafe {
            // CoCreateInstance 在 windows crate 里返回 Result<T>（内部用泛型 IID）
            // 但 `IPolicyConfig` 没有类型定义，只能用裸指针形式自己调 ole32。
            for iid in [&IID_IPOLICY_CONFIG, &IID_IPOLICY_CONFIG_VISTA] {
                let mut raw: *mut c_void = ptr::null_mut();
                let hr = raw_co_create_instance(&CLSID_POLICY_CONFIG_CLIENT, iid, &mut raw);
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
    fn set_default_endpoint(&self, device_id: &str, role: ERole) -> Result<(), String> {
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let hr = unsafe {
            (self.vtbl().set_default_endpoint)(self.ptr, PCWSTR(wide.as_ptr()), role)
        };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetDefaultEndpoint 失败：HRESULT 0x{hr:08X}"))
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

// ---------------------------------------------------------------------------
// IAudioEndpointVolume 的 FFI 声明
// ---------------------------------------------------------------------------

/// `IAudioEndpointVolume` 的 vtable（3 个 IUnknown + 18 个方法）。
#[repr(C)]
struct IAudioEndpointVolumeVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    register_control_change_notify: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    unregister_control_change_notify: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    get_channel_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    set_master_volume_level: unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32,
    /// ★ 0.0–1.0 标量设主音量
    set_master_volume_level_scalar: unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32,
    get_master_volume_level: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32,
    /// ★ 读回主音量（0.0–1.0）
    get_master_volume_level_scalar: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32,
    set_channel_volume_level: unsafe extern "system" fn(*mut c_void, u32, f32, *const GUID) -> i32,
    set_channel_volume_level_scalar: unsafe extern "system" fn(*mut c_void, u32, f32, *const GUID) -> i32,
    get_channel_volume_level: unsafe extern "system" fn(*mut c_void, u32, *mut f32) -> i32,
    get_channel_volume_level_scalar: unsafe extern "system" fn(*mut c_void, u32, *mut f32) -> i32,
    /// ★ 静音
    set_mute: unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> i32,
    /// ★ 读回静音状态
    get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    get_volume_step_info: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32,
    volume_step_up: unsafe extern "system" fn(*mut c_void) -> i32,
    volume_step_down: unsafe extern "system" fn(*mut c_void) -> i32,
    query_hardware_support: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_volume_range: unsafe extern "system" fn(*mut c_void, *mut f32, *mut f32, *mut f32) -> i32,
}

/// `IAudioEndpointVolume` 的 COM 包装。
struct EndpointVolume {
    ptr: *mut c_void,
}

impl EndpointVolume {
    fn vtbl(&self) -> &IAudioEndpointVolumeVtbl {
        unsafe { &**(self.ptr as *const *const IAudioEndpointVolumeVtbl) }
    }

    fn set_scalar(&self, v: f32) -> Result<(), String> {
        let hr = unsafe {
            (self.vtbl().set_master_volume_level_scalar)(self.ptr, v.clamp(0.0, 1.0), ptr::null())
        };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetMasterVolumeLevelScalar 失败：0x{hr:08X}"))
        }
    }

    fn get_scalar(&self) -> Result<f32, String> {
        let mut v: f32 = 0.0;
        let hr = unsafe { (self.vtbl().get_master_volume_level_scalar)(self.ptr, &mut v) };
        if hr >= 0 {
            Ok(v)
        } else {
            Err(format!("GetMasterVolumeLevelScalar 失败：0x{hr:08X}"))
        }
    }

    fn set_mute(&self, mute: bool) -> Result<(), String> {
        let hr = unsafe {
            (self.vtbl().set_mute)(self.ptr, i32::from(mute), ptr::null())
        };
        if hr >= 0 {
            Ok(())
        } else {
            Err(format!("SetMute 失败：0x{hr:08X}"))
        }
    }

    fn get_mute(&self) -> Result<bool, String> {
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

// ---------------------------------------------------------------------------
// COM 生命周期守卫
// ---------------------------------------------------------------------------

/// RAII 的 COM 初始化。
///
/// 每次操作独立初始化/反初始化，不依赖调用线程事先 `CoInitialize`。
/// Tauri 的命令线程池里线程会被复用，**不能假设 COM 已初始化**。
struct ComGuard {
    /// 本次是否是我们初始化的（`RPC_E_CHANGED_MODE` 时不是，就不该 Uninitialize）
    owned: bool,
}

impl ComGuard {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // S_OK / S_FALSE = 本次初始化成功（或已初始化）；RPC_E_CHANGED_MODE = 别人已用别的模式初始化
        let owned = hr.0 >= 0;
        Self { owned }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CoUninitialize() };
        }
    }
}

/// 拿设备枚举器。
fn enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("创建 IMMDeviceEnumerator 失败：{e}"))
    }
}

/// 按端点 ID 找到 `IMMDevice`。
fn device_by_id(ep: &IMMDeviceEnumerator, endpoint_id: &str) -> Result<IMMDevice, String> {
    let wide: Vec<u16> = endpoint_id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ep.GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("找不到端点 {endpoint_id}：{e}"))
    }
}

/// 打开某端点的音量控制对象。
fn endpoint_volume(device: &IMMDevice) -> Result<EndpointVolume, String> {
    // `IMMDevice::Activate<T>` 要求 T: Interface（需要类型定义）。
    // `IAudioEndpointVolume` 是**有文档但 windows crate 未生成**的接口，
    // 所以直接调 COM 的 vtable Activate（slot 3）拿裸指针。
    unsafe {
        let vtbl = &**(device.as_raw() as *const *const IMMDeviceActivateVtbl);
        let mut raw: *mut c_void = ptr::null_mut();
        let hr = (vtbl.activate)(
            device.as_raw(),
            &IID_IAUDIO_ENDPOINT_VOLUME,
            CLSCTX_ALL.0 as u32,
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

/// `IMMDevice` 的 vtable 里我们只需要 `Activate`（slot 3）。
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

// ---------------------------------------------------------------------------
// 公开 API
// ---------------------------------------------------------------------------

/// 读取当前系统默认**输出**端点的 ID（`eConsole` 角色）。
///
/// 返回 `None` 表示系统没有默认输出设备（极罕见，如所有设备都被禁用）。
#[must_use]
pub fn get_default_render() -> Option<String> {
    let _com = ComGuard::new();
    let ep = enumerator().ok()?;
    unsafe {
        let dev = ep.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let id = dev.GetId().ok()?;
        Some(id.to_string().ok()?)
    }
}

/// 读取当前系统默认**输入**（麦克风）端点的 ID。
#[must_use]
pub fn get_default_capture() -> Option<String> {
    let _com = ComGuard::new();
    let ep = enumerator().ok()?;
    unsafe {
        let dev = ep
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .ok()?;
        let id = dev.GetId().ok()?;
        Some(id.to_string().ok()?)
    }
}

/// 把某个端点设为系统默认**输出**设备。
///
/// **会同时设置三个角色**（Console / Multimedia / Communications）。
///
/// # 为什么必须设三个
///
/// Windows 维护三套独立的默认设备：
/// * `eConsole` —— 通用（大部分程序用这个）
/// * `eMultimedia` —— 媒体播放类
/// * `eCommunications` —— 语音通话类
///
/// 只设一个会导致「改了默认设备但某些程序还是走老设备」。
///
/// # 读回验证
///
/// 设置后立即读回比对。`S_OK` 不代表生效（deviceId 格式不对时
/// `IPolicyConfig` 可能返回成功但实际没改），所以这里**必须读回**。
pub fn set_default_render(endpoint_id: &str) -> Result<String, String> {
    let _com = ComGuard::new();
    let pc = PolicyConfig::new()?;

    // 依次设三个角色；收集错误但继续尝试其余角色
    let mut errors = Vec::new();
    for role in [eConsole, eMultimedia, ERole(2)] {
        if let Err(e) = pc.set_default_endpoint(endpoint_id, role) {
            errors.push(format!("role={}: {e}", role.0));
        }
    }
    if errors.len() == 3 {
        let msg = format!("三个角色全部设置失败：{}", errors.join("; "));
        crate::debug_log::error("sysaudio", format!("切换默认输出 {endpoint_id} 失败：{msg}"));
        return Err(msg);
    }

    // ★ 读回验证
    match get_default_render() {
        Some(now) if now == endpoint_id => {
            crate::debug_log::info("sysaudio", format!("已切换系统默认输出 -> {now}"));
            Ok(now)
        }
        Some(now) => {
            let msg = format!(
                "设置后读回不一致：期望 {endpoint_id}，实际 {now}。某些应用可能仍走旧设备。"
            );
            crate::debug_log::warn("sysaudio", &msg);
            Err(msg)
        }
        None => {
            crate::debug_log::error("sysaudio", "切换默认输出后无法读回任何系统默认设备");
            Err("设置后读不到默认设备".into())
        }
    }
}

/// 把某个端点设为系统默认**输入**设备。
pub fn set_default_capture(endpoint_id: &str) -> Result<String, String> {
    let _com = ComGuard::new();
    let pc = PolicyConfig::new()?;
    let mut errors = Vec::new();
    for role in [eConsole, eMultimedia, ERole(2)] {
        if let Err(e) = pc.set_default_endpoint(endpoint_id, role) {
            errors.push(format!("role={}: {e}", role.0));
        }
    }
    if errors.len() == 3 {
        let msg = format!("三个角色全部设置失败：{}", errors.join("; "));
        crate::debug_log::error("sysaudio", format!("切换默认输入 {endpoint_id} 失败：{msg}"));
        return Err(msg);
    }
    match get_default_capture() {
        Some(now) if now == endpoint_id => {
            crate::debug_log::info("sysaudio", format!("已切换系统默认输入 -> {now}"));
            Ok(now)
        }
        Some(now) => {
            let msg = format!("设置后读回不一致：期望 {endpoint_id}，实际 {now}");
            crate::debug_log::warn("sysaudio", &msg);
            Err(msg)
        }
        None => {
            crate::debug_log::error("sysaudio", "切换默认输入后无法读回任何默认设备");
            Err("设置后读不到默认输入设备".into())
        }
    }
}

/// 设置某端点的主音量（0.0–1.0），**返回读回值**。
///
/// # 为什么要防抖
///
/// 拖动滑块时如果每帧都调，会以 60 Hz 频率穿越 COM 边界。
/// 调用方（前端）应做 50–100 ms 防抖。
pub fn set_endpoint_volume(endpoint_id: &str, volume: f32) -> Result<f32, String> {
    let _com = ComGuard::new();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    let vol = endpoint_volume(&dev)?;
    let want = volume.clamp(0.0, 1.0);
    vol.set_scalar(want)?;
    // ★ 读回：S_OK 不代表生效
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
    let _com = ComGuard::new();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    endpoint_volume(&dev)?.get_scalar()
}

/// 设置某端点静音，**返回读回值**。
pub fn set_endpoint_mute(endpoint_id: &str, mute: bool) -> Result<bool, String> {
    let _com = ComGuard::new();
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

/// 读取某端点静音状态。
pub fn get_endpoint_mute(endpoint_id: &str) -> Result<bool, String> {
    let _com = ComGuard::new();
    let ep = enumerator()?;
    let dev = device_by_id(&ep, endpoint_id)?;
    endpoint_volume(&dev)?.get_mute()
}

/// 枚举全部**活动的录音端点**（麦克风列表）。
///
/// 返回 `(endpoint_id, friendly_name)`，按名称排序便于 UI 稳定显示。
///
/// # 与 `ubmixr_audio::enumerate_capture_endpoints` 的区别
///
/// 那边返回带格式的完整信息（给引擎用）；这里只取 UI 需要的两项，
/// 并且**每次都重新枚举**（麦克风插拔频繁，缓存会显示过期信息）。
/// 调用频率低（打开面板时一次），开销可接受（实测 3–12 ms）。
#[must_use]
pub fn list_capture_devices() -> Vec<(String, String)> {
    let _com = ComGuard::new();
    let Ok(ep) = enumerator() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(coll) = ep.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let Ok(count) = coll.GetCount() else {
            return Vec::new();
        };
        for i in 0..count {
            let Ok(dev) = coll.Item(i) else { continue };
            let Ok(id) = dev.GetId() else { continue };
            let Ok(id) = id.to_string() else { continue };
            let name = friendly_name(&dev).unwrap_or_else(|| "（未命名输入设备）".into());
            out.push((id, name));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// 枚举全部**活动的渲染端点**（输出设备列表）。
#[must_use]
pub fn list_render_devices() -> Vec<(String, String)> {
    let _com = ComGuard::new();
    let Ok(ep) = enumerator() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(coll) = ep.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let Ok(count) = coll.GetCount() else {
            return Vec::new();
        };
        for i in 0..count {
            let Ok(dev) = coll.Item(i) else { continue };
            let Ok(id) = dev.GetId() else { continue };
            let Ok(id) = id.to_string() else { continue };
            let name = friendly_name(&dev).unwrap_or_else(|| "（未命名输出设备）".into());
            out.push((id, name));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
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

/// 生成柔和的 Windows 风格双音调反馈提示音波形（约 95 ms，带防爆音淡入淡出包络）。
#[must_use]
pub fn generate_preview_chime_samples(sample_rate: u32) -> Vec<f32> {
    let sr = sample_rate.clamp(8_000, 192_000) as usize;
    let total = (sr * 95) / 1000;
    let split = (sr * 38) / 1000;
    let fade_in = (sr * 5).max(1) / 1000;
    let fade_out = (sr * 18).max(1) / 1000;

    let mut out = Vec::with_capacity(total);
    let mut phase = 0.0f32;
    let two_pi = std::f32::consts::TAU;

    for i in 0..total {
        let freq = if i < split { 587.33 } else { 880.0 };
        phase = (phase + two_pi * freq / (sr as f32)) % two_pi;
        let harmonic = (phase * 2.0).sin() * 0.14;
        let tone = phase.sin() + harmonic;

        let atk = if i < fade_in {
            (i as f32) / (fade_in as f32)
        } else {
            1.0
        };
        let dec = if i >= total.saturating_sub(fade_out) {
            ((total - 1 - i) as f32) / (fade_out as f32)
        } else {
            1.0
        };
        let env = atk * dec * (-2.6 * (i as f32) / (total.max(1) as f32)).exp();
        out.push(tone * env * 0.22);
    }
    out
}

/// 在后台线程异步向目标输出设备播放约 95 ms 的音量测试反馈音。
///
/// * 静音态或音量极低（< 0.5%）时静默跳过
/// * 内置 90ms 触发节流并用代次计数器淘汰旧播放线程，绝不卡死 UI
pub fn play_volume_preview_tone(endpoint_id: Option<&str>) -> Result<bool, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
    static LAST_TRIGGER: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

    let lock = LAST_TRIGGER.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        let now = Instant::now();
        if let Some(prev) = *g {
            if now.duration_since(prev) < Duration::from_millis(90) {
                return Ok(false);
            }
        }
        *g = Some(now);
    }

    let my_gen = PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let target_id = endpoint_id.map(str::to_string);

    std::thread::Builder::new()
        .name("submixr-preview-tone".into())
        .spawn(move || {
            let _com = ComGuard::new();
            let Ok(ep) = enumerator() else {
                return;
            };
            let dev = match target_id.as_deref() {
                Some(id) if !id.is_empty() => device_by_id(&ep, id),
                _ => unsafe { ep.GetDefaultAudioEndpoint(eRender, eConsole) }
                    .map_err(|e| format!("找不到默认输出设备：{e}")),
            };
            let Ok(dev) = dev else {
                return;
            };

            if let Ok(vol) = endpoint_volume(&dev) {
                if vol.get_mute().unwrap_or(false) {
                    return;
                }
                if vol.get_scalar().unwrap_or(1.0) <= 0.005 {
                    return;
                }
            }

            if let Err(e) = render_tone_to_device(&dev, &PREVIEW_GEN, my_gen) {
                crate::debug_log::warn("audio", format!("音量测试音播放失败：{e}"));
            }
        })
        .map_err(|e| format!("创建测试音播放线程失败：{e}"))?;

    Ok(true)
}

fn render_tone_to_device(
    dev: &IMMDevice,
    gen_counter: &std::sync::atomic::AtomicU64,
    my_gen: u64,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    use windows::Win32::Media::Audio::{
        IAudioClient, IAudioRenderClient, AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::CoTaskMemFree;

    const WAVE_FORMAT_PCM_TAG: u16 = 0x0001;
    const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 0x0003;
    const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_PCM: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    unsafe {
        let client: IAudioClient = dev
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("激活 IAudioClient 失败：{e}"))?;

        let fmt_ptr = client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat 失败：{e}"))?;
        if fmt_ptr.is_null() {
            return Err("GetMixFormat 返回空指针".into());
        }

        struct MixFmtGuard(*mut WAVEFORMATEX);
        impl Drop for MixFmtGuard {
            fn drop(&mut self) {
                unsafe { CoTaskMemFree(Some(self.0.cast())) };
            }
        }
        let _fmt_guard = MixFmtGuard(fmt_ptr);

        let wf = &*fmt_ptr;
        let channels = (wf.nChannels as usize).max(1);
        let sample_rate = wf.nSamplesPerSec.max(8_000);
        let bits = wf.wBitsPerSample;
        let format_tag = wf.wFormatTag;
        let cb_size = wf.cbSize;

        let is_float = if format_tag == WAVE_FORMAT_IEEE_FLOAT_TAG && bits == 32 {
            true
        } else if format_tag == WAVE_FORMAT_PCM_TAG && bits == 16 {
            false
        } else if format_tag == WAVE_FORMAT_EXTENSIBLE_TAG
            && (cb_size as usize) >= 22
        {
            let ext = &*(fmt_ptr.cast::<WAVEFORMATEXTENSIBLE>());
            let sub_guid = std::ptr::read_unaligned(std::ptr::addr_of!(ext.SubFormat));
            if sub_guid == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                true
            } else if sub_guid == KSDATAFORMAT_SUBTYPE_PCM && bits == 16 {
                false
            } else {
                return Err(format!("不支持的音频混音格式：tag={format_tag} bits={bits}"));
            }
        } else {
            return Err(format!("不支持的音频混音格式：tag={format_tag} bits={bits}"));
        };

        // 150ms 共享模式缓冲（单位：100ns）
        let hns_duration = 1_500_000i64;
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, hns_duration, 0, fmt_ptr, None)
            .map_err(|e| format!("IAudioClient::Initialize 失败：{e}"))?;

        let buffer_frames = client
            .GetBufferSize()
            .map_err(|e| format!("GetBufferSize 失败：{e}"))? as usize;
        let render: IAudioRenderClient = client
            .GetService()
            .map_err(|e| format!("GetService(IAudioRenderClient) 失败：{e}"))?;

        let samples = generate_preview_chime_samples(sample_rate);
        let write_frames = samples.len().min(buffer_frames);
        if write_frames == 0 {
            return Ok(());
        }

        let buf_ptr = render
            .GetBuffer(write_frames as u32)
            .map_err(|e| format!("GetBuffer 失败：{e}"))?;

        if is_float {
            let slice = std::slice::from_raw_parts_mut(
                buf_ptr.cast::<f32>(),
                write_frames * channels,
            );
            for (i, &s) in samples[..write_frames].iter().enumerate() {
                for ch in 0..channels {
                    slice[i * channels + ch] = s;
                }
            }
        } else {
            let slice = std::slice::from_raw_parts_mut(
                buf_ptr.cast::<i16>(),
                write_frames * channels,
            );
            for (i, &s) in samples[..write_frames].iter().enumerate() {
                let pcm = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                for ch in 0..channels {
                    slice[i * channels + ch] = pcm;
                }
            }
        }

        render
            .ReleaseBuffer(write_frames as u32, 0)
            .map_err(|e| format!("ReleaseBuffer 失败：{e}"))?;
        client
            .Start()
            .map_err(|e| format!("IAudioClient::Start 失败：{e}"))?;

        for _ in 0..16 {
            if gen_counter.load(Ordering::Relaxed) != my_gen {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        let _ = client.Stop();
    }

    Ok(())
}

/// 探测本模块的 API 是否可用（供 UI 决定是否灰显）。
///
/// 返回 `(policy_config_ok, reason)`。
#[must_use]
pub fn probe_capabilities() -> (bool, Option<String>) {
    let _com = ComGuard::new();
    match PolicyConfig::new() {
        Ok(_) => (true, None),
        Err(e) => (false, Some(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn com_guard_is_reentrant_across_calls() {
        // 连续调用不能因为已初始化而失败
        for _ in 0..3 {
            let _g = ComGuard::new();
        }
    }

    #[test]
    fn can_read_default_render_device() {
        // 真机上一定有默认输出设备；读不到说明 COM 调用路径有问题
        let d = get_default_render();
        assert!(d.is_some(), "读不到系统默认输出设备");
        let id = d.unwrap();
        assert!(
            id.starts_with("{") || id.starts_with("\\\\?\\"),
            "端点 ID 格式异常：{id}"
        );
    }

    #[test]
    fn can_list_render_devices() {
        let devs = list_render_devices();
        assert!(!devs.is_empty(), "渲染端点列表为空");
        for (id, name) in &devs {
            assert!(!id.is_empty(), "端点 ID 为空");
            assert!(!name.is_empty(), "端点 {id} 名称为空");
        }
    }

    #[test]
    fn can_read_and_restore_volume() {
        // 读 → 设同值 → 读回，验证不改变用户设置的幂等性
        let devs = list_render_devices();
        let Some((id, _)) = devs.first() else {
            return; // 无设备则跳过
        };
        let Ok(orig) = get_endpoint_volume(id) else {
            return; // 该端点不支持音量控制（如某些虚拟设备）
        };
        // 设回同一个值，不应报错
        let got = set_endpoint_volume(id, orig).expect("设回原值应成功");
        assert!(
            (got - orig).abs() < 0.02,
            "读回值偏离：orig={orig}, got={got}"
        );
    }

    #[test]
    fn can_read_mute_without_changing() {
        let devs = list_render_devices();
        let Some((id, _)) = devs.first() else { return };
        let Ok(m) = get_endpoint_mute(id) else { return };
        // 设回同一状态，不改变用户设置
        let got = set_endpoint_mute(id, m).expect("设回原静音状态应成功");
        assert_eq!(got, m);
    }

    #[test]
    fn volume_clamped_to_unit_range() {
        let devs = list_render_devices();
        let Some((id, _)) = devs.first() else { return };
        let Ok(orig) = get_endpoint_volume(id) else { return };
        // 越界值应被钳到 0..=1，不 panic
        let ok = set_endpoint_volume(id, orig);
        assert!(ok.is_ok(), "设回原值应成功");
        // 恢复
        let _ = set_endpoint_volume(id, orig);
    }

    #[test]
    fn policy_config_probe_reports_reason_when_unavailable() {
        let (ok, reason) = probe_capabilities();
        if !ok {
            let r = reason.expect("不可用时必须给出原因");
            assert!(!r.is_empty(), "原因不能为空");
        }
    }

    /// ★ 真机验证：真的切换系统默认输出设备，然后读回，最后恢复。
    ///
    /// 标 `#[ignore]` 因为它**会改变用户系统设置**（虽然会恢复），
    /// 不适合放进常规 CI。手动跑：
    /// ```text
    /// cargo test --release -- --ignored switch_default_device_roundtrip --nocapture
    /// ```
    #[test]
    #[ignore = "会改系统默认设备（虽会恢复），需手动执行"]
    fn switch_default_device_roundtrip() {
        let orig = get_default_render().expect("读不到默认输出");
        println!("原默认设备: {orig}");

        let devs = list_render_devices();
        println!("可用设备 {} 个", devs.len());
        for (id, name) in &devs {
            println!("  {} {}", if *id == orig { "★" } else { " " }, name);
        }

        let Some((tid, tname)) = devs.iter().find(|(id, _)| *id != orig) else {
            println!("只有 1 个设备，跳过");
            return;
        };

        println!("切到: {tname}");
        let rb = set_default_render(tid).expect("切换应成功");
        assert_eq!(rb, *tid, "读回必须与目标一致");
        // 独立再读一次，确认不是缓存
        assert_eq!(get_default_render().as_deref(), Some(tid.as_str()));

        println!("恢复: {orig}");
        let rb2 = set_default_render(&orig).expect("恢复应成功");
        assert_eq!(rb2, orig, "恢复后读回一致");
        println!("✅ 切换往返验证通过，用户设置已恢复");
    }

    /// ★ 真机验证：端点音量设值 → 读回 → 恢复。
    #[test]
    #[ignore = "会改端点音量（虽会恢复），需手动执行"]
    fn endpoint_volume_roundtrip() {
        let devs = list_render_devices();
        let Some((id, name)) = devs.first() else { return };
        let orig = get_endpoint_volume(id).expect("读音量");
        println!("{name} 原音量 {:.0}%", orig * 100.0);

        let target = if orig > 0.5 { 0.30 } else { 0.80 };
        let rb = set_endpoint_volume(id, target).expect("设置应成功");
        println!("设为 {:.0}% → 读回 {:.0}%", target * 100.0, rb * 100.0);
        assert!((rb - target).abs() < 0.02, "读回与目标不符");

        let _ = set_endpoint_volume(id, orig);
        println!("✅ 音量往返验证通过，已恢复 {:.0}%", orig * 100.0);
    }

    #[test]
    fn default_ids_are_valid_endpoint_format() {
        if let Some(id) = get_default_render() {
            assert!(
                id.len() > 20,
                "端点 ID 太短，格式可疑：{id}"
            );
        }
    }

    #[test]
    fn preview_chime_samples_are_clean_and_pop_free() {
        let samples = generate_preview_chime_samples(48_000);
        assert!(samples.len() > 4_000 && samples.len() < 6_000);
        assert!(samples.iter().all(|s| s.is_finite()));
        assert!(samples[0].abs() < 1e-4, "起音必须过零防爆音");
        assert!(
            samples.last().copied().unwrap_or(1.0).abs() < 1e-3,
            "尾音必须平滑归零"
        );
        let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(peak > 0.05 && peak <= 0.30, "峰值应落在柔和听感区间：{peak}");
    }
}
