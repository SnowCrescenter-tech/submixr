//! 在调用方的后台线程读取本机配对记录和音频拓扑。所有 COM 对象都在该线程内释放。
//! 这里只控制音频驱动的连接，不修改蓝牙配对、无线电开关或音频端点启用状态。

use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;
use std::ptr;
use std::time::Instant;

use windows::core::{Interface, GUID, HSTRING, PWSTR};
use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Devices::Radios::RadioState;
use windows::Foundation::IPropertyValue;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_ContainerId;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    eCapture, eRender, Headphones, Headset, IDeviceTopology, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, PKEY_AudioEndpoint_FormFactor, DEVICE_STATE, DEVICE_STATEMASK_ALL,
    DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_NOTPRESENT, DEVICE_STATE_UNPLUGGED,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSPROPSETID_BtAudio, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0,
    KSPROPERTY_BTAUDIO, KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT,
    KSPROPERTY_TYPE_BASICSUPPORT, KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SETSUPPORT,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantToGUID, PropVariantToUInt32};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_collections::IIterable;

use crate::device_memory::is_usable_container_id;

#[derive(Clone, Debug)]
pub(super) struct NativeDevice {
    pub id: String,
    pub name: String,
    pub container_id: String,
    pub bluetooth_connected: bool,
    pub is_headset: bool,
    pub can_connect: bool,
    pub can_disconnect: bool,
    pub endpoints: Vec<NativeEndpoint>,
}

#[derive(Clone, Debug)]
pub(super) struct NativeEndpoint {
    pub id: String,
    pub flow: String,
    pub state: String,
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Self, String> {
        // WinRT 的初始化同时满足 MMDevice 的 COM 要求，包括线程池上重复进入的情形。
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|e| format!("初始化蓝牙音频线程失败：{e}"))?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // RoInitialize 返回 S_FALSE 时同样要配对释放。
        unsafe { RoUninitialize() };
    }
}

pub(super) fn radio_available() -> Option<bool> {
    let _apartment = Apartment::enter().ok()?;
    let adapter = match BluetoothAdapter::GetDefaultAsync().ok()?.get() {
        Ok(adapter) => adapter,
        // 无适配器时 WinRT 可能成功返回空对象，windows-rs 将它投影为 Error::empty()。
        Err(error) if error.code() == S_OK => return Some(false),
        Err(_) => return None,
    };
    match adapter.GetRadioAsync().ok()?.get().ok()?.State().ok()? {
        RadioState::On => Some(true),
        RadioState::Off | RadioState::Disabled => Some(false),
        _ => None,
    }
}

struct Candidate {
    device: NativeDevice,
    audio_class: bool,
    // 免提播放和麦克风可能指向同一筛选器，每次操作对每个筛选器只发一个请求。
    filters: BTreeMap<String, AudioFilter>,
}

struct AudioFilter {
    control: IKsControl,
    can_connect: bool,
    can_disconnect: bool,
}

fn container_key(guid: GUID) -> Option<String> {
    let id = format!("{{{guid:?}}}");
    is_usable_container_id(&id).then_some(id)
}

/// 只在没有音频端点可供判断时使用设备类别。手机也常声明音频服务，不能单凭该标志纳入。
fn audio_class(major: u16, minor: u16, audio_renderer: bool) -> (bool, bool) {
    if major != 4 {
        return (false, false);
    }
    let headset = matches!(minor, 1 | 2 | 6);
    let audio = headset || matches!(minor, 4 | 5 | 7 | 8 | 10 | 15 | 16) || audio_renderer;
    (audio, headset)
}

fn paired_devices(target: Option<&str>) -> Result<BTreeMap<String, Candidate>, String> {
    const CONTAINER: &str = "System.Devices.Aep.ContainerId";
    const PAIRED: &str = "System.Devices.Aep.IsPaired";
    const CONNECTED: &str = "System.Devices.Aep.IsConnected";
    const MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
    const MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
    const AUDIO: &str = "System.Devices.Aep.Bluetooth.Cod.Services.Audio";
    const RENDERING: &str = "System.Devices.Aep.Bluetooth.Cod.Services.Rendering";
    let mut keys = vec![CONTAINER, PAIRED, CONNECTED];
    if target.is_none() {
        keys.extend([MAJOR, MINOR, AUDIO, RENDERING]);
    }
    let requested =
        IIterable::<HSTRING>::from(keys.into_iter().map(HSTRING::from).collect::<Vec<_>>());
    let mut paired = BTreeMap::new();
    // 已配对筛选器只查询系统记录，避免启动附近设备发现或打开会使耳机回连的 GATT 会话。
    // 双模设备优先保留经典蓝牙记录，音频断开后 BLE 电量链路可能仍处于连接状态。
    for (classic, selector) in [
        (
            true,
            BluetoothDevice::GetDeviceSelectorFromPairingState(true),
        ),
        (
            false,
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
        ),
    ] {
        let devices = selector
            .and_then(|query| {
                DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                    &query,
                    &requested,
                    DeviceInformationKind::AssociationEndpoint,
                )
            })
            .and_then(|op| op.get());
        let devices = match devices {
            Ok(devices) => devices,
            Err(e) if !classic => {
                crate::debug_log::warn("bt", format!("读取已配对低功耗蓝牙设备失败：{e}"));
                continue;
            }
            Err(e) => return Err(format!("读取已配对蓝牙设备失败：{e}")),
        };
        let count = devices
            .Size()
            .map_err(|e| format!("读取已配对设备数量失败：{e}"))?;
        for index in 0..count {
            let Ok(info) = devices.GetAt(index) else {
                continue;
            };
            let Ok(properties) = info.Properties() else {
                continue;
            };
            let property = |key: &str| {
                properties
                    .Lookup(&HSTRING::from(key))
                    .ok()?
                    .cast::<IPropertyValue>()
                    .ok()
            };
            let container_id = property(CONTAINER)
                .and_then(|value| value.GetGuid().ok())
                .and_then(container_key)
                .unwrap_or_default();
            if target.is_some_and(|id| id != container_id) {
                continue;
            }
            let flag = |key| {
                property(key)
                    .and_then(|v| v.GetBoolean().ok())
                    .unwrap_or(false)
            };
            // 排除虽被本机缓存，但此刻已取消配对的记录。
            if !flag(PAIRED) {
                continue;
            }
            // Windows SDK propkey.h 将蓝牙主类、次类都定义为 VT_UI2。
            let number = |key| {
                property(key)
                    .and_then(|v| v.GetUInt16().ok())
                    .unwrap_or_default()
            };
            let (audio_class, is_headset) = if target.is_some() {
                (false, false)
            } else {
                audio_class(number(MAJOR), number(MINOR), flag(AUDIO) && flag(RENDERING))
            };
            // 缺失有效容器时只允许显示，禁止按同名、名称前缀或电量记录猜测控制目标。
            let id = if container_id.is_empty() {
                let Ok(id) = info.Id() else { continue };
                format!("aep:{id}")
            } else {
                container_id.clone()
            };
            paired.entry(id.clone()).or_insert_with(|| Candidate {
                device: NativeDevice {
                    id,
                    name: info
                        .Name()
                        .map(|s| s.to_string())
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "蓝牙音频设备".into()),
                    container_id,
                    bluetooth_connected: flag(CONNECTED),
                    is_headset,
                    can_connect: false,
                    can_disconnect: false,
                    endpoints: Vec::new(),
                },
                audio_class,
                filters: BTreeMap::new(),
            });
            if target.is_some() {
                return Ok(paired);
            }
        }
    }
    Ok(paired)
}

/// 转换失败时也必须释放字符串。
///
/// # 安全要求
/// 参数须为空或由 COM 任务分配器分配并移交所有权的、零结尾的 UTF-16 字符串。
unsafe fn take_id(value: PWSTR) -> Option<String> {
    if value.is_null() {
        return None;
    }
    unsafe {
        let id = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        id.filter(|s| !s.is_empty())
    }
}

fn property_request(property: KSPROPERTY_BTAUDIO, flags: u32) -> KSIDENTIFIER {
    KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: property.0 as u32,
                Flags: flags,
            },
        },
    }
}

fn supports(control: &IKsControl, property: KSPROPERTY_BTAUDIO) -> bool {
    // 这两个属性的 GET 本身就会改变连接，枚举期间只查询支持标志。
    let request = property_request(property, KSPROPERTY_TYPE_BASICSUPPORT);
    let mut flags = 0u32;
    let mut returned = 0;
    let len = size_of::<KSIDENTIFIER>() as u32;
    let result = unsafe {
        control.KsProperty(
            &request,
            len,
            ptr::addr_of_mut!(flags).cast(),
            size_of::<u32>() as u32,
            &mut returned,
        )
    };
    if result.is_ok() && returned >= size_of::<u32>() as u32 {
        return flags & KSPROPERTY_TYPE_GET != 0;
    }
    // 部分驱动只报告属性集是否存在，具体操作仍需驱动受理并由上层复核音频状态。
    let request = property_request(property, KSPROPERTY_TYPE_SETSUPPORT);
    unsafe {
        control
            .KsProperty(&request, len, ptr::null_mut(), 0, &mut returned)
            .is_ok()
    }
}

fn collect_filter(
    enumerator: &IMMDeviceEnumerator,
    endpoint: &IMMDevice,
    target: &mut Candidate,
) -> windows::core::Result<()> {
    // 蓝牙连接属性位于端点另一侧的音频适配器筛选器，而非端点自身。
    // 音频端点拓扑仅有一个连接器，无需激活音频流或访问麦克风。
    let topology: IDeviceTopology = unsafe { endpoint.Activate(CLSCTX_ALL, None)? };
    let Some(id) = (unsafe { take_id(topology.GetConnector(0)?.GetDeviceIdConnectedTo()?) }) else {
        return Ok(());
    };
    let filter_id = id.to_ascii_lowercase();
    if target.filters.contains_key(&filter_id) {
        return Ok(());
    }
    let adapter = unsafe { enumerator.GetDevice(&HSTRING::from(&id))? };
    let control: IKsControl = unsafe { adapter.Activate(CLSCTX_ALL, None)? };
    let can_connect = supports(&control, KSPROPERTY_ONESHOT_RECONNECT);
    let can_disconnect = supports(&control, KSPROPERTY_ONESHOT_DISCONNECT);
    target.device.can_connect |= can_connect;
    target.device.can_disconnect |= can_disconnect;
    target.filters.insert(
        filter_id,
        AudioFilter {
            control,
            can_connect,
            can_disconnect,
        },
    );
    Ok(())
}

fn join_endpoint(
    enumerator: &IMMDeviceEnumerator,
    endpoint: &IMMDevice,
    flow: &str,
    paired: &mut BTreeMap<String, Candidate>,
    state_only: bool,
) -> windows::core::Result<()> {
    // 使用只读属性存储，通过容器 GUID 精确关联，在连接操作和普通枚举中使用同一套判据。
    let store = unsafe { endpoint.OpenPropertyStore(STGM_READ)? };
    let cid = unsafe { PropVariantToGUID(&store.GetValue(&PKEY_Device_ContainerId)?)? };
    let Some(target) = container_key(cid).and_then(|id| paired.get_mut(&id)) else {
        return Ok(());
    };
    let Some(id) = (unsafe { take_id(endpoint.GetId()?) }) else {
        return Ok(());
    };
    let state = match unsafe { endpoint.GetState()? } {
        DEVICE_STATE_ACTIVE => "active",
        DEVICE_STATE_DISABLED => "disabled",
        DEVICE_STATE_UNPLUGGED => "unplugged",
        DEVICE_STATE_NOTPRESENT => "not_present",
        _ => return Ok(()),
    };
    target.device.endpoints.push(NativeEndpoint {
        id,
        flow: flow.into(),
        state: state.into(),
    });
    if state_only {
        return Ok(());
    }
    if let Ok(form) = unsafe {
        store
            .GetValue(&PKEY_AudioEndpoint_FormFactor)
            .and_then(|v| PropVariantToUInt32(&v))
    } {
        target.device.is_headset |= form == Headphones.0 as u32 || form == Headset.0 as u32;
    }
    // 控制能力是可选的，驱动不支持时仍展示端点并允许用户进入系统设置。
    if matches!(state, "active" | "unplugged") {
        let _ = collect_filter(enumerator, endpoint, target);
    }
    Ok(())
}

/// 设备内已按筛选器去重，重复的标识意味着两个实体设备共享同一控制对象。
fn shared_filter_ids<'a>(ids: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    ids.filter(|id| !seen.insert(*id)).cloned().collect()
}

fn scan(target: Option<&str>) -> Result<BTreeMap<String, Candidate>, String> {
    let mut paired = paired_devices(target)?;
    if paired.is_empty() {
        return Ok(paired);
    }
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("初始化音频端点枚举失败：{e}"))?;
    for (kind, flow) in [(eRender, "render"), (eCapture, "capture")] {
        let endpoints =
            unsafe { enumerator.EnumAudioEndpoints(kind, DEVICE_STATE(DEVICE_STATEMASK_ALL)) }
                .map_err(|e| format!("枚举蓝牙音频端点失败：{e}"))?;
        let count =
            unsafe { endpoints.GetCount() }.map_err(|e| format!("读取音频端点数量失败：{e}"))?;
        for index in 0..count {
            let Ok(endpoint) = (unsafe { endpoints.Item(index) }) else {
                continue;
            };
            // 插拔期间单个端点可能随时失效，不能让它遮蔽其他已配对设备。
            let _ = join_endpoint(&enumerator, &endpoint, flow, &mut paired, target.is_some());
        }
    }
    if target.is_none() {
        paired.retain(|_, item| item.audio_class || !item.device.endpoints.is_empty());
        let shared = shared_filter_ids(paired.values().flat_map(|item| item.filters.keys()));
        for item in paired.values_mut() {
            // 在展示能力和实际发出命令前使用相同的规则。无法独立控制时交给系统处理。
            if item.filters.keys().any(|id| shared.contains(id)) {
                item.filters.clear();
                item.device.can_connect = false;
                item.device.can_disconnect = false;
            }
        }
    }
    Ok(paired)
}

pub(super) fn enumerate() -> Result<Vec<NativeDevice>, String> {
    let _apartment = Apartment::enter()?;
    Ok(scan(None)?.into_values().map(|item| item.device).collect())
}

/// 只复核上次已验证过的目标容器。返回值不含设备类别与控制能力，不用于渲染设备列表。
pub(super) fn connection_state(id: &str) -> Result<Option<NativeDevice>, String> {
    let _apartment = Apartment::enter()?;
    Ok(scan(Some(id))?.remove(id).map(|item| item.device))
}

/// 成功只表示至少一个驱动接受了尝试请求。实际音频连接由调用方根据后续快照确认。
pub(super) fn set_connected(
    device_id: &str,
    connected: bool,
    deadline: Instant,
) -> Result<(), String> {
    let _apartment = Apartment::enter()?;
    // 不接受前端传来的任意设备路径。动作前重新核对配对关系，防止旧列表操作已移除的硬件。
    let mut paired = scan(None)?;
    if Instant::now() >= deadline {
        return Err(super::TIMEOUT_MESSAGE.into());
    }
    let target = paired
        .remove(device_id)
        .ok_or("已配对蓝牙设备已变更，请刷新设备列表")?;
    let property = if connected {
        KSPROPERTY_ONESHOT_RECONNECT
    } else {
        KSPROPERTY_ONESHOT_DISCONNECT
    };
    let request = property_request(property, KSPROPERTY_TYPE_GET);
    let mut accepted = false;
    let mut last_error = None;
    for filter in target.filters.values() {
        let supported = if connected {
            filter.can_connect
        } else {
            filter.can_disconnect
        };
        if !supported {
            continue;
        }
        // 驱动探测或前一个筛选器的调用可能已经耗尽预算，不能在界面报超时后才开始操作。
        if Instant::now() >= deadline {
            return Err(super::TIMEOUT_MESSAGE.into());
        }
        let mut returned = 0;
        // 这两种一次性请求按驱动协议要求不携带任何属性值。
        let result = unsafe {
            filter.control.KsProperty(
                &request,
                size_of::<KSIDENTIFIER>() as u32,
                ptr::null_mut(),
                0,
                &mut returned,
            )
        };
        match result {
            Ok(()) => accepted = true,
            Err(e) => {
                crate::debug_log::warn("bt", format!("蓝牙音频驱动未接受连接状态变更：{e}"));
                last_error = Some(e);
            }
        }
    }
    if accepted {
        Ok(())
    } else if let Some(error) = last_error {
        Err(format!("蓝牙音频驱动操作失败：{error}"))
    } else {
        Err("该设备未提供可用的蓝牙音频控制接口，请使用 Windows 蓝牙设置".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_classification_excludes_phones_cameras_and_input_devices() {
        assert_eq!(audio_class(4, 1, false), (true, true));
        assert_eq!(audio_class(4, 6, false), (true, true));
        assert_eq!(audio_class(4, 5, false), (true, false));
        assert_eq!(audio_class(4, 0, true), (true, false));
        assert_eq!(audio_class(2, 1, true), (false, false));
        assert_eq!(audio_class(4, 12, false), (false, false));
        assert_eq!(audio_class(5, 2, false), (false, false));
    }

    #[test]
    fn container_matching_rejects_windows_sentinels() {
        assert!(container_key(GUID::zeroed()).is_none());
        assert!(container_key(GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff)).is_none());
        let real = GUID::from_u128(0x72d9a94c_c851_496e_b631_8ee4ecf6121f);
        assert_eq!(
            container_key(real).as_deref(),
            Some("{72D9A94C-C851-496E-B631-8EE4ECF6121F}")
        );
    }

    #[test]
    fn controls_shared_between_devices_are_ambiguous() {
        let ids = ["输出甲", "共享", "共享", "输出乙"].map(str::to_owned);
        assert_eq!(
            shared_filter_ids(ids.iter()),
            BTreeSet::from(["共享".to_owned()])
        );
    }
}
