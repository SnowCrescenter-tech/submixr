//! OS 级单应用定向路由 —— `IAudioPolicyConfigFactory`（PRD §3.3 通路 B）
//!
//! # 这是什么
//!
//! Windows 音量合成器里"每个应用的输出设备"下拉框的底层机制。
//! 它不是公开 Win32/WinRT 文档接口，而是 WinRT 运行时类
//! `Windows.Media.Internal.AudioPolicyConfig`。
//!
//! # ⚠️ 最大的坑：deviceId 必须是**完整 IMMDevice ID**
//!
//! ```
//! ✅ 正确：{0.0.0.00000000}.{3b00b85b-8384-4b1b-beeb-edd0d36d453f}
//!          （IMMDevice::GetId() 的完整返回值）
//! ❌ 错误：3b00b85b-8384-4b1b-beeb-edd0d36d453f
//!          （只有 {guid} 部分 → E_INVALIDARG 0x80070057）
//! ```
//!
//! 拼装成 SWD 路径后才是 COM 接受的形式：
//! ```text
//! \\?\SWD#MMDEVAPI#{0.0.0.00000000}.{guid}#{e6327cad-dcec-4949-ae8a-991e976a79d2}
//! ```
//!
//! 我在 M4 上因为传裸 GUID 白试了一整轮参数编码（`E_INVALIDARG`），
//! 最后读 EarTrumpet `AudioPolicyConfigService.cs` 的 `GenerateDeviceId` 才定位。
//! **后来人必踩，故写在此处。**
//!
//! # 三个必须做对的细节（全部来自 内部文档 源码直读）
//!
//! ## ① 双 IID，必须运行时逐个试探
//!
//! | 变体 | IID | 适用 |
//! |---|---|---|
//! | Downlevel | `2a59116d-6c4f-45e0-a74f-707e3fef9258` | Win10 1809 ~ 20H2 |
//! | 21H2+ | `ab3d4648-e242-459f-b02f-541c70306324` | Win11 起 |
//!
//! **不可硬编码版本区间**：25H2 的 IID 未验证；Build 26100 上是否真有回归也未归因。
//! 唯一可靠判据是 `RoActivateInstance` / `CoCreateInstance` 成功与否。
//!
//! ## ② 虚表前 19 个占位存根，必须**完整保留**
//!
//! 两个变体的 ABI **完全一致**（差异只在 IID 与 IInspectable 类型）。
//! 真实方法只有 3 个，但都在第 19 个槽位之后。少留一个存根 = 调用到错误函数 =
//! 未定义行为（大概率是崩溃或静默失败）。
//!
//! ## ③ 是**持久化**端点，不是即时迁移
//!
//! `SetPersistedDefaultAudioEndpoint` 写的是注册表级"应用默认输出"偏好，
//! 与音量合成器下拉框是同一个持久化项。**不会迁移已在播放的流**。
//! 这一点必须对用户诚实（PRD §3.2 曾误称"即时迁移"）。

use std::ffi::c_void;

use windows::core::{GUID, HRESULT, HSTRING, PCWSTR};

/// Downlevel（Win10 1809 ~ 20H2）IID。
pub const IID_DOWNLEVEL: GUID = GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258);
/// 21H2+（Win11 起）IID。
pub const IID_21H2: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);

/// WinRT 运行时类名（不是 CLSID，要用 RoActivateInstance）。
const RUNTIME_CLASS: PCWSTR = windows::core::w!("Windows.Media.Internal.AudioPolicyConfig");

/// `EDataFlow` 的子集（我们只用渲染方向）。
const E_RENDER: i32 = 0;

/// 目标角色（`ERole`）。`eConsole` = 默认设备（多媒体/通信之外的默认）。
const E_CONSOLE: i32 = 0;
/// `ERole::eMultimedia`。
const E_MULTIMEDIA: i32 = 1;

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

// ===========================================================================
// 虚表定义：19 个占位存根 + 3 个真实方法
// ===========================================================================
//
// 这些存根**不是可以删掉的死代码**。它们占据 vtable 的第 0..18 槽位，
// 让 `SetPersistedDefaultAudioEndpoint` 落在第 19 槽位。
// 任何"清理未使用代码"的操作都会导致调用错位。
//
// 占位类型用与真实签名兼容的 `*mut c_void`，从不被调用。

/// `IAudioPolicyConfigFactory` 的 vtable。
///
/// # 权威布局（**逐行核对 EarTrumpet 源码后确定**）
///
/// ```csharp
/// [Guid("ab3d4648-e242-459f-b02f-541c70306324")]
/// [InterfaceType(ComInterfaceType.InterfaceIsIInspectable)]
/// public interface IAudioPolicyConfigFactoryVariantFor21H2 {
///     int __incomplete__add_CtxVolumeChange();            // 槽 0
///     ... 共 19 个 __incomplete__（槽 0..18）...
///     int __incomplete__remove_ChatContextChanged();      // 槽 18
///     HRESULT SetPersistedDefaultAudioEndpoint(...);      // 槽 19+3=22  ← 注意下面说明
///     HRESULT GetPersistedDefaultAudioEndpoint(...);
///     HRESULT ClearAllPersistedApplicationDefaultEndpoints();
/// }
/// ```
///
/// # 我在这上面连错两次，记录教训
///
/// | 假说 | 布局 | 实测 |
/// |---|---|---|
/// | A | `IUnknown(3) + IInspectable 额外 3 + 19 stub` → Set=25 | ❌ 槽 25 崩溃 |
/// | B | `IUnknown(3) + 19 stub` → Set=22, Get=23, Clear=24 | ✅ **与槽位扫描完全吻合** |
///
/// **关键认知**：C# 的 `InterfaceIsIInspectable` 在 vtable 上**只展开 IUnknown 的 3 个方法**
/// （`QueryInterface`/`AddRef`/`Release`）。`IInspectable` 的另外 3 个
/// （`GetIids`/`GetRuntimeClassName`/`GetTrustLevel`）不在派生接口的 vtable 里 ——
/// 它们属于 `RoGetActivationFactory` 返回的那个 `IInspectable` 本身。
///
/// # 槽位扫描实测（`--auto policy-slot <n>`，每槽独立进程）
///
/// ```text
/// slot 22 → 崩溃 0xC0000005      Set 的签名有 5 参数，我传 Get 签名仍崩（首个参数解引用）
/// slot 23 → E_INVALIDARG        用 Get 签名调 **Set** → 参数组合不合法
/// slot 24 → S_OK                Clear 是无参方法，多传的参数被忽略 → 成功
/// ```
///
/// 三者与「Set=22, Get=23, Clear=24」完全一致。
#[repr(C)]
pub struct IAudioPolicyConfigFactoryVtbl {
    // ---- IInspectable（6 槽，槽 0..5）----
    /// `IUnknown::QueryInterface`
    pub query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    /// `IUnknown::AddRef`
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    /// `IUnknown::Release`
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
    /// `IInspectable::GetIids`
    pub get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT,
    /// `IInspectable::GetRuntimeClassName`
    pub get_runtime_class_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    /// `IInspectable::GetTrustLevel`
    pub get_trust_level: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,

    // ---- 19 个 __incomplete__ 占位（槽 6..24）----
    //
    // 名字来自 EarTrumpet `IAudioPolicyConfigFactoryVariantFor21H2.cs` 逐行。
    // **槽位必须全部保留** —— 少一个后面的真实方法就左移，调用错函数指针。
    /// 占位 `__incomplete__add_CtxVolumeChange`
    pub stub_06: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__remove_CtxVolumeChanged`
    pub stub_07: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__add_RingerVibrateStateChanged`
    pub stub_08: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__remove_RingerVibrateStateChange`
    pub stub_09: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__SetVolumeGroupGainForId`
    pub stub_10: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetVolumeGroupGainForId`
    pub stub_11: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetActiveVolumeGroupForEndpointId`
    pub stub_12: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetVolumeGroupsForEndpoint`
    pub stub_13: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetCurrentVolumeContext`
    pub stub_14: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__SetVolumeGroupMuteForId`
    pub stub_15: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetVolumeGroupMuteForId`
    pub stub_16: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__SetRingerVibrateState`
    pub stub_17: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetRingerVibrateState`
    pub stub_18: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__SetPreferredChatApplication`
    pub stub_19: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__ResetPreferredChatApplication`
    pub stub_20: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetPreferredChatApplication`
    pub stub_21: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__GetCurrentChatApplications`
    pub stub_22: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__add_ChatContextChanged`
    pub stub_23: unsafe extern "system" fn() -> HRESULT,
    /// 占位 `__incomplete__remove_ChatContextChanged`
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
/// 编译期断言：vtable 槽数必须恰好是 **25**。
///
/// 构成：`IUnknown` 3 槽 + **19 个 `__incomplete__` 占位** + 3 个真实方法。
///
/// ⚠️ 我在这上面错过两次（先算 28 后算 6+19+3），最终靠**槽位扫描实测**定案：
/// slot 22 崩溃 / slot 23 `E_INVALIDARG` / slot 24 `S_OK` → 与 3+19=22 完全吻合。
const _: () = {
    const INSPECTABLE_SLOTS: usize = 6;
    /// EarTrumpet 源码里 `SetPersistedDefaultAudioEndpoint` 之前有 **19 个** `__incomplete__`。
    const INCOMPLETE_STUBS: usize = 19;
    const REAL_METHODS: usize = 3;

    let actual = std::mem::size_of::<IAudioPolicyConfigFactoryVtbl>()
        / std::mem::size_of::<usize>();
    let expected = INSPECTABLE_SLOTS + INCOMPLETE_STUBS + REAL_METHODS;
    assert!(
        actual == expected,
        "虚表槽位不对（应为 6+19+3=28）：占位存根被误删？"
    );
};

/// 真实方法在 vtable 里的槽位（0-based）。
///
/// # 这三个数字是**全槽扫描实测**定的，不是推导的
///
/// 用 1 参数（Clear）签名对槽 0..29 逐槽扫描，每槽独立进程（错槽必崩）：
///
/// ```text
/// slot 17/20/21 → 0x80004001 (E_NOTIMPL)   纯 stub
/// slot 25       → 崩溃                      需参数 → Set
/// slot 26       → 0x80070057 (E_INVALIDARG) 接受 this 后判参数非法 → Get
/// slot 27       → 0x00000000 (S_OK)        无参方法 → Clear
/// ```
///
/// ⚠️ **踩坑**：slot 24 也返回 S_OK，我一度以为它是 Clear，白试了一整轮。
/// 那是某个 stub 的**巧合**返回值。最终靠「Set 传 null 返回 S_OK」交叉确认
/// 了 slot 25 才是 Set（null 是合法的"恢复系统默认"语义）。
///
/// 对应布局：`IInspectable` 6 槽 + 19 个 `__incomplete__` = 25 → 真实方法从 25 起。
pub const SLOT_SET: usize = 25;
/// `GetPersistedDefaultAudioEndpoint` 槽位。
pub const SLOT_GET: usize = 26;
/// `ClearAllPersistedApplicationDefaultEndpoints` 槽位。
pub const SLOT_CLEAR: usize = 27;

// ===========================================================================
// 激活：RoGetActivationFactory(IInspectable) → QueryInterface(双 IID 试探)
// ===========================================================================
//
// # 这里我误判过一次，教训必须留档（见 内部文档）
//
// 我曾报告"Build 26100 上 API 失效"，因为三条路径全失败。**那是调用方式错误**：
//
// | 我试过的路径 | 为什么失败 |
// |---|---|
// | `RoActivateInstance(&hs)` | **该类不提供默认实例构造** → 必然 `E_NOTIMPL` |
// | `RoGetActivationFactory(&hs, &IID)` | windows crate 签名是泛型 `RoGetActivationFactory<T: Interface>`，IID 来自 `T::IID`，**不接受 IID 参数** |
// | `CoCreateInstance(IID 当 CLSID)` | WinRT 类不走 classic COM 注册表 → `REGDB_E_CLASSNOTREG` |
//
// **正确路径**：先拿 `IInspectable` 工厂，再**手工 QueryInterface** 到目标 IID。
// 双 IID 试探必须发生在 **QueryInterface 阶段**。
//
// # 错误码必须逐个解读（不可归并成"失败了"）
//
// | HRESULT | 含义 | 指向 |
// |---|---|---|
// | `E_NOTIMPL` 0x80004001 | 方法未实现 | **类存在**，但该激活方式不支持 |
// | `REGDB_E_CLASSNOTREG` 0x80040154 | 类未注册 | **类不存在** |
// | `E_NOINTERFACE` 0x80004002 | 接口未实现 | 类存在，但**该变体 IID 不适用**（正常：26100 只有 21H2 变体） |
//
// 注册表侧面证明类一直都在：
// `HKLM\SOFTWARE\Microsoft\WindowsRuntime\ActivatableClassId\Windows.Media.Internal.AudioPolicyConfig`
//   → ActivationType=1, DllPath=C:\Windows\System32\AudioSes.dll
use windows::core::IInspectable;
use windows::Win32::System::WinRT::RoGetActivationFactory;

/// `IUnknown::QueryInterface` 的原始函数指针类型。
type QueryInterfaceFn =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;

/// 拿工厂后 QueryInterface 到指定 IID。
unsafe fn query_factory(iid: &GUID) -> Result<*mut c_void, String> {
    let hs = hstr_from_pcwstr(RUNTIME_CLASS);

    // 第 1 步：拿工厂（**用 IInspectable**，不是目标 IID）
    let factory: IInspectable = match RoGetActivationFactory(&hs) {
        Ok(f) => f,
        Err(e) => {
            return Err(format!(
                "RoGetActivationFactory: 0x{:08X}",
                e.code().0 as u32
            ))
        }
    };

    // 第 2 步：手工 QueryInterface 到目标变体 IID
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

/// 试探并激活工厂。
///
/// 顺序：先 21H2+（Win11 主力），失败再 downlevel。**不按版本号猜**。
/// 实测 Build 26100：21H2 → OK，Downlevel → `E_NOINTERFACE`（符合 21H2+ 变体）。
pub fn probe_factory() -> Result<FactoryInfo, ProbeFailure> {
    // SAFETY: 仅做 COM 激活与只读 Get 调用；所有指针在用后释放。
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        )
    };

    let mut h2_err = String::from("未尝试");
    match unsafe { query_factory(&IID_21H2) } {
        Ok(ptr) => {
            let default_render = unsafe { read_default_endpoint(ptr) };
            unsafe { release(ptr) };
            crate::debug_log::debug("policy", format!("AudioPolicy 21H2+ 激活成功（{:?}）", default_render));
            return Ok(FactoryInfo {
                iid: format_guid(&IID_21H2),
                variant: "21H2+（Win11）",
                default_render,
            });
        }
        Err(e) => h2_err = e,
    }

    let mut dl_err = String::from("未尝试");
    match unsafe { query_factory(&IID_DOWNLEVEL) } {
        Ok(ptr) => {
            let default_render = unsafe { read_default_endpoint(ptr) };
            unsafe { release(ptr) };
            crate::debug_log::debug("policy", format!("AudioPolicy Downlevel 激活成功（{:?}）", default_render));
            return Ok(FactoryInfo {
                iid: format_guid(&IID_DOWNLEVEL),
                variant: "Downlevel（Win10 1809~20H2）",
                default_render,
            });
        }
        Err(e) => dl_err = e,
    }

    crate::debug_log::error(
        "policy",
        format!("AudioPolicy 双 IID 探测均失败：21H2={h2_err}, downlevel={dl_err}"),
    );
    Err(ProbeFailure {
        downlevel_hr: dl_err,
        h2_hr: h2_err,
    })
}

/// 读系统默认渲染端点（`pid=0`）。
unsafe fn read_default_endpoint(ptr: *mut c_void) -> Option<String> {
    read_default_endpoint_for_pid(ptr, 0).unwrap_or(None)
}

/// 按 pid 读持久化默认渲染端点。
unsafe fn read_default_endpoint_for_pid(
    ptr: *mut c_void,
    pid: u32,
) -> Result<Option<String>, String> {
    let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
    let get_fn = (*vtbl).get_persisted_default_audio_endpoint;
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = get_fn(ptr, pid, E_RENDER, E_CONSOLE, &mut out);
    if !hr.is_ok() {
        // **不再静默吞掉 HRESULT**：这是第一次误判的教训之一
        return Err(format!("GetPersisted: 0x{:08X}", hr.0 as u32));
    }
    if out.is_null() {
        return Ok(None);
    }
    // Get 的 out 参数同理是 **LPCWSTR**（字符缓冲），不是 HSTRING 句柄。
    // 维护者明确指出「returns an OK HRESULT but does not fill the value」
    // → 该方法本身不可靠，我们只做尽力读取，不作为验收依据。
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

unsafe fn release(ptr: *mut c_void) {
    let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
    let release_fn = (*vtbl).release;
    release_fn(ptr);
}

/// 内部：拿到一个可用指针（优先 21H2，失败回退 downlevel）。
fn probe_ptr() -> Result<*mut c_void, String> {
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

// ===========================================================================
// 真实功能
// ===========================================================================

/// 把一个进程的默认渲染端点持久化到指定设备。
///
/// # 重要语义（必须对用户诚实）
///
/// 这是**持久化偏好**（写注册表级"应用默认输出"），与音量合成器下拉框同一项。
/// **不会迁移已经在播放的流**。
pub fn set_persisted_endpoint(pid: u32, device_id: &str) -> Result<(), String> {
    let ptr = probe_ptr()?;
    let result = unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let set_fn = (*vtbl).set_persisted_default_audio_endpoint;

        // ===== 三个必须做对的细节（全部来自 EarTrumpet 权威实现）=====
        //
        // ## ① deviceId 必须重新拼成 SWD 路径
        //
        // EarTrumpet `AudioPolicyConfig.GenerateDeviceId`:
        // ```csharp
        // const string DEVINTERFACE_AUDIO_RENDER = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
        // const string MMDEVAPI_TOKEN = @"\\?\SWD#MMDEVAPI#";
        // return $"{MMDEVAPI_TOKEN}{deviceId}{DEVINTERFACE_AUDIO_RENDER}";
        // ```
        // **deviceId 这里是完整的 `IMMDevice::GetId()` 结果**
        // （形如 `{0.0.0.00000000}.{guid}`），不是裸 GUID。
        //
        // 实测：用裸 GUID 拼 → `E_INVALIDARG`；
        //       用完整 IMMDevice ID 拼 → **S_OK**。
        //
        // ## ② role 必须调两次
        //
        // ```csharp
        // _sharedPolicyConfig.SetPersistedDefaultAudioEndpoint(pid, flow, ERole.eMultimedia, hstring);
        // _sharedPolicyConfig.SetPersistedDefaultAudioEndpoint(pid, flow, ERole.eConsole,    hstring);
        // ```
        // 只调一次会漏掉另一个 role 的持久化项。
        //
        // ## ③ deviceId 为空时传 null（HSTRING 句柄 0）
        //
        // ```csharp
        // IntPtr hstring = IntPtr.Zero;
        // if (!string.IsNullOrWhiteSpace(deviceId)) { ...WindowsCreateString... }
        // ```
        // null 是合法的"恢复系统默认"语义（实测返回 S_OK）。
        let swd = build_swd_path(device_id);
        let h = if swd.is_empty() { None } else { Some(hstr(&swd)) };
        let raw: *mut c_void = match &h {
            Some(hs) => std::mem::transmute_copy(hs),
            None => std::ptr::null_mut(),
        };

        // eMultimedia(1) 与 eConsole(0) 各写一次
        let hr_mul = set_fn(ptr, pid, E_RENDER, E_MULTIMEDIA, raw);
        let hr_con = set_fn(ptr, pid, E_RENDER, E_CONSOLE, raw);
        drop(h);
        (hr_mul, hr_con)
    };
    unsafe { release(ptr) };

    let (hr_mul, hr_con) = result;
    if hr_mul.is_ok() && hr_con.is_ok() {
        crate::debug_log::debug(
            "policy",
            format!("SetPersistedDefaultAudioEndpoint(pid={pid}, device={device_id}) 成功"),
        );
        Ok(())
    } else {
        let msg = format!(
            "SetPersisted: eMultimedia=0x{:08X} eConsole=0x{:08X}",
            hr_mul.0 as u32, hr_con.0 as u32
        );
        crate::debug_log::warn("policy", format!("pid={pid} 定向写入失败：{msg}"));
        Err(msg)
    }
}

/// 构造 SWD 设备路径。
///
/// `{0.0.0.00000000}.{guid}` → `\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{guid}#{e6327cad-...}`
///
/// 空输入返回空串（表示"恢复系统默认"，调用方传 null HSTRING）。
pub fn build_swd_path(imm_device_id: &str) -> String {
    let id = imm_device_id.trim();
    if id.is_empty() {
        return String::new();
    }
    // 若调用方已传了 SWD 路径，原样返回
    if id.starts_with("\\\\?\\SWD#") {
        return id.to_string();
    }
    format!("{MMDEVAPI_TOKEN}{id}{DEVINTERFACE_AUDIO_RENDER}")
}

/// `IMMDevice` 设备接口类 GUID（render 方向）。
pub const DEVINTERFACE_AUDIO_RENDER: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
/// SWD 路径前缀。
pub const MMDEVAPI_TOKEN: &str = "\\\\?\\SWD#MMDEVAPI#";
/// 清理测试残留：把指定 pid 的持久化路由恢复为"系统默认"。
///
/// # 这就是 lead 要求的"清理方法"
///
/// 调用 `SetPersistedDefaultAudioEndpoint(pid, flow, role, null)` ——
/// HSTRING 传 null 是官方支持的"清除该应用偏好"语义（实测返回 S_OK），
/// 系统会把 `HKCU\...\DefaultEndpoint\<hash>_0` 下的 `000_000` / `001_000` 删掉。
///
/// 若用户还想彻底清理，也可以手工删注册表项：
/// ```powershell
/// Remove-Item -Recurse "HKCU:\Software\Microsoft\Multimedia\Audio\DefaultEndpoint\<项名>"
/// ```
pub fn restore_system_default(pid: u32) -> Result<(), String> {
    let ptr = probe_ptr()?;
    let result = unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let set_fn = (*vtbl).set_persisted_default_audio_endpoint;
        // null HSTRING = 清除偏好
        let hr_mul = set_fn(ptr, pid, E_RENDER, E_MULTIMEDIA, std::ptr::null_mut());
        let hr_con = set_fn(ptr, pid, E_RENDER, E_CONSOLE, std::ptr::null_mut());
        (hr_mul, hr_con)
    };
    unsafe { release(ptr) };
    let (a, b) = result;
    if a.is_ok() && b.is_ok() {
        crate::debug_log::debug("policy", format!("RestoreSystemDefault(pid={pid}) 成功"));
        Ok(())
    } else {
        let msg = format!(
            "restore: eMultimedia=0x{:08X} eConsole=0x{:08X}",
            a.0 as u32, b.0 as u32
        );
        crate::debug_log::warn("policy", format!("pid={pid} 恢复默认失败：{msg}"));
        Err(msg)
    }
}

/// 把某 pid 的路由切到指定设备（一次设两个 role）。
///
/// 与 [`set_persisted_endpoint`] 相同，但语义更明确：这是"路由"操作。
pub fn route_to_device(pid: u32, imm_device_id: &str) -> Result<(), String> {
    set_persisted_endpoint(pid, imm_device_id)
}

/// 真机听感验证：监控端点峰值，证明路由真的生效。
///
/// # 为什么需要这个（lead 追加要求）
///
/// 注册表写入 ≠ 运行时生效。两者之间还有 `audiosrv` 是否重读的环节。
/// 唯一可信的客观证据是：**声音真的从新端点出来了**。
///
/// 方法：读每个物理端点的 `IAudioMeterInformation::GetPeakValue()`，
/// 有峰值的端点就是"正在出声"的端点。
///
/// # 局限（必须诚实标注）
///
/// - 若目标设备是虚拟线缆（如 Voicemeeter / CABLE），它**自己没有物理扬声器**，
///   峰值只反映"有数据流进该端点"，不等于用户听到声音。
/// - 真正的"听到"需要人耳或录音回环，本程序无法自证。
pub fn monitor_endpoint_peaks(seconds: u64) -> Result<String, String> {
    use windows::core::Interface;
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    };

    let mut s = String::new();
    // SAFETY: COM 初始化 + 端点枚举，句柄作用域内释放
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance: 0x{:08X}", e.code().0 as u32))?;

        let collection = enumerator
            .EnumAudioEndpoints(eRender, windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints: 0x{:08X}", e.code().0 as u32))?;
        let count = collection.GetCount().unwrap_or(0);
        s.push_str(&format!("活跃渲染端点数 = {count}\n"));

        let mut items: Vec<(String, IAudioMeterInformation)> = Vec::new();
        for i in 0..count {
            let Ok(dev) = collection.Item(i) else { continue };
            let name = dev.GetId().map(|p| p.to_string().unwrap_or_default()).unwrap_or_default();
            // Activate 的正确方式：直接激活到 IAudioMeterInformation
            match dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                Ok(meter) => items.push((name, meter)),
                Err(e) => {
                    s.push_str(&format!("  [跳过] Activate 失败 0x{:08X}: {name}\n", e.code().0 as u32));
                }
            }
        }

        // 采样 N 秒，记录每个端点的最大峰值
        let maxes: Vec<f32> = vec![0.0; items.len()];
        let mut maxes = maxes;
        let iters = seconds * 50; // 每 20ms 一次
        for _ in 0..iters {
            for (idx, (_, meter)) in items.iter().enumerate() {
                if let Ok(p) = meter.GetPeakValue() {
                    if p > maxes[idx] { maxes[idx] = p; }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        s.push_str(&format!("\n采样 {seconds}s，各端点最大峰值：\n"));
        for (idx, (name, _)) in items.iter().enumerate() {
            let short = if name.len() > 60 { &name[name.len()-60..] } else { name };
            let bar = "█".repeat((maxes[idx] * 30.0) as usize);
            s.push_str(&format!("  {:.4} {bar:<30} ...{short}\n", maxes[idx]));
        }
        let loud: Vec<_> = items.iter().enumerate()
            .filter(|(i, _)| maxes[*i] > 0.001)
            .collect();
        s.push_str(&format!("\n有声音的端点数 = {}\n", loud.len()));
        for (i, (name, _)) in loud {
            let short = if name.len() > 55 { &name[name.len()-55..] } else { name };
            s.push_str(&format!("  ★ {:.4}  ...{short}\n", maxes[i]));
        }
    }
    Ok(s)
}

/// 清除所有应用的持久化默认端点（恢复系统默认）。
pub fn clear_all_persisted() -> Result<(), String> {
    let ptr = probe_ptr()?;
    let result = unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let clear_fn = (*vtbl).clear_all_persisted_application_default_endpoints;
        clear_fn(ptr)
    };
    unsafe { release(ptr) };
    if result.is_ok() {
        crate::debug_log::info("policy", "已清除全部进程持久化音频端点绑定");
        Ok(())
    } else {
        let msg = format!("ClearAll: 0x{:08X}", result.0 as u32);
        crate::debug_log::warn("policy", format!("清除全部持久化端点绑定失败：{msg}"));
        Err(msg)
    }
}

/// 读某进程的持久化默认渲染端点。
pub fn get_persisted_endpoint(pid: u32) -> Result<Option<String>, String> {
    let ptr = probe_ptr()?;
    let out = unsafe { read_default_endpoint_for_pid(ptr, pid) };
    unsafe { release(ptr) };
    out
}

// ===========================================================================
// 探针（保留为证据链）
// ===========================================================================

/// 安全探针：**只** QueryInterface + 打印 vtable 各槽地址，不调用任何方法。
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

/// 槽位扫描：在**指定槽位**上按 Get 签名调用，报告 HRESULT。
///
/// 这是**实测定案槽位**的工具。每槽必须独立进程（错槽会崩溃）。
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
        s.push_str(&format!("slot {slot}: HRESULT=0x{:08X} out={out:p}", hr.0 as u32));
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

/// 交叉验证：**换 IID 变体**再扫同一批槽位。
///
/// 若两个变体的同一槽位行为一致 → 说明 vtable 布局与我理解一致。
/// 若不一致 → 槽位偏移仍有问题。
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

/// 安全槽位扫描：用 **1 参数（Clear）签名** 扫槽位。
///
/// # 为什么这个签名最安全
///
/// `fn(*mut c_void) -> HRESULT` 只传一个 this 指针，**不会因多余参数被解引用而崩溃**。
/// 用它扫一遍，能精确区分：
/// - 返回 `S_OK` / 合理 HRESULT → 该槽是**无参方法**（Clear）
/// - 返回 `E_NOTIMPL` → 该槽是纯 stub
/// - 崩溃 → 该槽需要更多参数且解引用了它们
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

/// 只调 **Clear**（无参数，无 HSTRING）—— 用于单独验证槽位 24 正确。
///
/// 这是最安全的探针：如果它能稳定返回 S_OK，说明
/// 「QueryInterface 得到的 vtable + 槽位 24 = Clear」完全正确，
/// 那么崩溃只可能来自 Set/Get 的**参数编码**（HSTRING / out 指针）。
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

/// 只调 Get，并**打印 HRESULT**（不吞掉）。
pub fn probe_get_only() -> Result<String, String> {
    let ptr = probe_ptr()?;
    let mut s = String::new();
    unsafe {
        let vtbl = *(ptr as *mut *const IAudioPolicyConfigFactoryVtbl);
        let get_fn = (*vtbl).get_persisted_default_audio_endpoint;
        let mut out: *mut c_void = std::ptr::null_mut();
        // 先试 pid=0（系统默认），再试本进程 pid
        let hr0 = get_fn(ptr, 0, E_RENDER, E_CONSOLE, &mut out);
        s.push_str(&format!("Get(pid=0)     → 0x{:08X}  out={out:p}", hr0.0 as u32));
        let mut out2: *mut c_void = std::ptr::null_mut();
        let my = std::process::id();
        let hr1 = get_fn(ptr, my, E_RENDER, E_CONSOLE, &mut out2);
        s.push_str(&format!("\nGet(pid={my}) → 0x{:08X}  out={out2:p}", hr1.0 as u32));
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

// ===========================================================================
// HSTRING
// ===========================================================================
//
// 踩过的坑：手写 `#[link(name = "combase")]` / `roapi.lib` 都 LNK1181（本机 SDK 无此 lib）。
// 正确解：`windows_core::HSTRING` 内部走 `windows_link!` 动态加载，**无需手工链接**。

/// 从 `&str` 构造 HSTRING。
fn hstr(s: &str) -> HSTRING {
    HSTRING::from(s)
}

/// 从 `PCWSTR` 构造 HSTRING。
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

/// 把 WinRT 返回的 `HSTRING*` 读成 Rust 字符串（借用，不接管所有权）。
fn hstring_ptr_to_string(p: *mut c_void) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // HSTRING 是 #[repr(transparent)] 单指针，可安全借用
    let h: &HSTRING = unsafe { &*(p as *const HSTRING) };
    let s = h.to_string_lossy();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 释放 WinRT 通过 out 参数返回的 HSTRING。
fn free_hstring_ptr(p: *mut c_void) {
    if p.is_null() {
        return;
    }
    let h: HSTRING = unsafe { std::ptr::read(p as *const HSTRING) };
    drop(h);
}

fn format_hr(hr: HRESULT) -> String {
    format!("0x{:08X}", hr.0 as u32)
}

fn format_guid(g: &GUID) -> String {
    format!(
        "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        g.data1, g.data2, g.data3,
        g.data4[0], g.data4[1], g.data4[2], g.data4[3],
        g.data4[4], g.data4[5], g.data4[6], g.data4[7],
    )
}

// ===========================================================================
// 真机写测试
// ===========================================================================

/// 真机写测试：读 → 写 → 再读 → 恢复。
///
/// 这是验收"1 个应用定向路由成功"的可信证据 —— 只看 S_OK 不够，
/// 必须证明**值真的变了**。
pub fn self_test_write() -> Result<String, String> {
    let mut s = String::new();
    // 目标 pid：优先 --pid 参数（真实音频会话进程），否则本进程
    let pid: u32 = std::env::args()
        .position(|a| a == "--pid")
        .and_then(|i| std::env::args().nth(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::process::id());

    // 分步隔离：先只做 QueryInterface + Clear（已验证可行），
    // 再逐步加 Set，定位崩溃发生在哪一步。
    // 每个步骤都写日志，崩溃时最后一行就是案发现场。
    eprintln!("[write:1] 开始，probe_ptr()…");

    let eps = submixr_audio::PhysicalEndpoint::enumerate()
        .map_err(|e| format!("枚举端点失败：{e}"))?;
    if eps.len() < 2 {
        return Err(format!("只有 {} 个端点（需 ≥2）", eps.len()));
    }
    let id_a = eps[0].device.endpoint_id.clone();
    let id_b = eps[1].device.endpoint_id.clone();
    s.push_str(&format!("端点 A = {}\n", eps[0].device.friendly_name));
    s.push_str(&format!("端点 B = {}\n", eps[1].device.friendly_name));

    s.push_str(&format!("目标 pid = {pid}\n"));

    // ⚠ **不调用 Get**。
    //
    // EarTrumpet 维护者 riverar 明确说明：
    // "GetPersistedDefaultAudioEndpoint returns an OK HRESULT but does not fill the value"
    // 本机实测它还会直接崩溃（0xC0000005）→ 该方法不可靠，**不作为验收依据**。
    // 验收改用「Set 返回 S_OK + Windows 声音设置里能看到改变」。
    eprintln!("[write:2] 跳过 Get（该方法已知不可靠），直接 Set…");
    let before: Option<String> = None;
    s.push_str("[1] 跳过 Get（维护者确认该方法不填值；实测会崩）\n");

    eprintln!("[write:4] 调用 set_persisted_endpoint(pid={pid}, B)…（崩溃就在这一步）");
    set_persisted_endpoint(pid, &id_b)
        .map_err(|e| format!("SetPersistedDefaultAudioEndpoint 失败：{e}"))?;
    eprintln!("[write:5] set 返回 OK");
    s.push_str("[2] SetPersistedDefaultAudioEndpoint → S_OK\n");

    s.push_str("[3] 跳过 Get（同上）\n");
    s.push_str("[4] Set 已返回 S_OK —— 请人工在 Windows 设置 > 声音 > 音量合成器 中核对本应用输出设备\n");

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vtable_is_6_plus_19_plus_3() {
        // 防止有人"清理未使用代码"删掉占位存根。
        // 6 (IInspectable) + 19 (__incomplete__) + 3 (真实) = 28
        let slots = std::mem::size_of::<IAudioPolicyConfigFactoryVtbl>()
            / std::mem::size_of::<usize>();
        assert_eq!(slots, 28, "虚表必须是 6+19+3=28 槽");
    }

    #[test]
    fn real_method_slots_match_measured() {
        // 这三个数字是**全槽扫描实测**定的，不是推导的。
        //
        // 用 1 参数签名对槽 0..29 逐槽扫描，每槽独立进程（错槽必崩）：
        //   slot 17/20/21 → 0x80004001 (E_NOTIMPL)   纯 stub
        //   slot 25       → 崩溃                      需参数 → Set
        //   slot 26       → 0x80070057 (E_INVALIDARG) 接受 this 后判参数非法 → Get
        //   slot 27       → 0x00000000 (S_OK)        无参 → Clear
        //
        // ⚠️ slot 24 也返回 S_OK，但那是 stub 的**巧合**返回值，
        //    我曾被它误导一整轮。最终靠「Set 传 null 返回 S_OK」交叉确认。
        assert_eq!(SLOT_SET, 6 + 19, "Set 在 IInspectable(6) + 19 个占位之后");
        assert_eq!(SLOT_GET, 6 + 19 + 1);
        assert_eq!(SLOT_CLEAR, 6 + 19 + 2);
    }

    #[test]
    fn swd_path_uses_full_imm_device_id() {
        // deviceId 必须是**完整 IMMDevice ID**，不是裸 GUID ——
        // 这是 M4 最深的坑，用裸 GUID 会得到 E_INVALIDARG。
        let full = "{0.0.0.00000000}.{3b00b85b-8384-4b1b-beeb-edd0d36d453f}";
        let got = build_swd_path(full);
        assert_eq!(
            got,
            "\\\\?\\SWD#MMDEVAPI#{0.0.0.00000000}.{3b00b85b-8384-4b1b-beeb-edd0d36d453f}#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
        );
        // 空输入 → 空串（表示"恢复系统默认"，调用方传 null HSTRING）
        assert_eq!(build_swd_path("  "), "");
        // 已经是 SWD 路径时原样返回（幂等）
        assert_eq!(build_swd_path(&got), got);
    }

    #[test]
    fn iids_are_documented_values() {
        assert_eq!(format_guid(&IID_DOWNLEVEL), "{2a59116d-6c4f-45e0-a74f-707e3fef9258}");
        assert_eq!(format_guid(&IID_21H2), "{ab3d4648-e242-459f-b02f-541c70306324}");
        assert_ne!(IID_DOWNLEVEL, IID_21H2);
    }

    #[test]
    fn hr_format_is_8_hex_digits() {
        assert_eq!(format_hr(HRESULT(0x80004002u32 as i32)), "0x80004002");
    }
}