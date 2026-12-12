//! 本机蓝牙无线电探测、真实 Class of Device (CoD) 读回、可见性控制与系统设置跳转。

use windows::core::PCWSTR;
use windows::Devices::Bluetooth::BluetoothAdapter;
use windows::Devices::Radios::RadioState;
use windows::Win32::Devices::Bluetooth::{
    BluetoothEnableDiscovery, BluetoothEnableIncomingConnections, BluetoothFindFirstRadio,
    BluetoothFindNextRadio, BluetoothFindRadioClose, BluetoothGetRadioInfo, BluetoothIsConnectable,
    BluetoothIsDiscoverable, BLUETOOTH_FIND_RADIO_PARAMS, BLUETOOTH_RADIO_INFO,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::platform::win_str::{to_wide, utf16_nul_terminated_to_string};

use super::dto::BluetoothAdapterInfoDto;

/// Windows 10 2004（Build 19041）起原生提供 `AudioPlaybackConnection` A2DP Sink API。
pub const MIN_A2DP_SINK_BUILD: u32 = 19_041;

/// 从 24-bit Bluetooth Class of Device 解析 `(Major Device Class, Minor Device Class)`。
#[must_use]
pub const fn decode_cod_fields(raw: u32) -> (u8, u8) {
    let major = ((raw >> 8) & 0x1F) as u8;
    let minor = ((raw >> 2) & 0x3F) as u8;
    (major, minor)
}

/// 将 24-bit 原始 CoD 格式化为 `0xXXXXXX` 十六进制诊断字符串。
#[must_use]
pub fn format_cod_hex(raw: u32) -> String {
    format!("0x{:06X}", raw & 0x00FF_FFFF)
}

/// 解析 24-bit CoD 高位服务类别位（Bits 23..13），用于向用户透明展示 Windows 附加的复合服务标识。
#[must_use]
pub fn decode_cod_service_flags(raw: u32) -> Vec<String> {
    const FLAGS: &[(u32, &str)] = &[
        (21, "Audio"),
        (18, "Rendering"),
        (19, "Capturing"),
        (17, "Networking"),
        (22, "Telephony"),
        (20, "Object Transfer"),
        (14, "LE Audio"),
        (23, "Information"),
        (16, "Positioning"),
        (13, "Limited Discoverable"),
    ];
    FLAGS
        .iter()
        .filter(|(bit, _)| ((raw >> bit) & 1) != 0)
        .map(|(_, name)| (*name).to_string())
        .collect()
}

/// 将解析出的蓝牙 `(Major, Minor)` 设备类别转为可读中文标签。
#[must_use]
pub fn describe_cod(major: u8, minor: u8) -> String {
    match major {
        1 => match minor {
            1 => "计算机（台式机）".to_string(),
            2 => "计算机（服务器）".to_string(),
            3 => "计算机（笔记本）".to_string(),
            4 => "计算机（手持设备）".to_string(),
            _ => format!("计算机设备（minor={minor}）"),
        },
        2 => format!("手机设备（minor={minor}）"),
        4 => match minor {
            1 => "穿戴式蓝牙耳机（Audio/Video · Wearable Headset）".to_string(),
            2 => "车载免提设备（Audio/Video · Hands-free）".to_string(),
            4 => "蓝牙麦克风（Audio/Video · Microphone）".to_string(),
            5 => "蓝牙音箱（Audio/Video · Loudspeaker）".to_string(),
            6 => "头戴式耳机（Audio/Video · Headphones）".to_string(),
            7 => "便携式音频设备（Audio/Video · Portable Audio）".to_string(),
            8 => "车载音响（Audio/Video · Car Audio）".to_string(),
            10 => "高保真音频设备（Audio/Video · HiFi Audio）".to_string(),
            _ => format!("音视频外设（Audio/Video · minor={minor}）"),
        },
        5 => format!("外设输入设备（Peripheral · minor={minor}）"),
        _ => format!("其他设备类别（major={major}, minor={minor}）"),
    }
}

/// 将 Windows `BLUETOOTH_ADDRESS.Anonymous.ullLong` 格式化为标准蓝牙 MAC 地址。
#[must_use]
pub fn format_bt_address(raw: u64) -> String {
    if raw == 0 {
        return String::new();
    }
    let bytes = raw.to_be_bytes();
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]
    )
}

/// 通过 Win32 蓝牙栈读取指定地址（优先匹配 WinRT 默认适配器 MAC，否则回退首块）的蓝牙无线电信息。
fn query_matching_win32_radio(
    preferred_addr: Option<u64>,
) -> Result<Option<(String, String, u32)>, String> {
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut hradio = HANDLE::default();
    // SAFETY: `params` 与 `hradio` 均已初始化且大小正确；每次枚举获取的无线电句柄均及时关闭。
    unsafe {
        let hfind = match BluetoothFindFirstRadio(&params, &mut hradio) {
            Ok(h) => h,
            Err(_) => return Ok(None),
        };
        let mut fallback: Option<(String, String, u32)> = None;
        let mut matched: Option<(String, String, u32)> = None;
        let mut last_err: Option<u32> = None;

        loop {
            let mut info = BLUETOOTH_RADIO_INFO {
                dwSize: std::mem::size_of::<BLUETOOTH_RADIO_INFO>() as u32,
                ..Default::default()
            };
            let rc = BluetoothGetRadioInfo(hradio, &mut info);
            let _ = CloseHandle(hradio);
            if rc == ERROR_SUCCESS.0 {
                let raw_addr = info.address.Anonymous.ullLong;
                let name = utf16_nul_terminated_to_string(&info.szName);
                let addr = format_bt_address(raw_addr);
                let cod = info.ulClassofDevice;
                if preferred_addr.is_some_and(|p| p != 0 && p == raw_addr) {
                    matched = Some((name, addr, cod));
                    break;
                }
                if fallback.is_none() {
                    fallback = Some((name, addr, cod));
                }
            } else {
                last_err = Some(rc);
            }

            hradio = HANDLE::default();
            if BluetoothFindNextRadio(hfind, &mut hradio).is_err() {
                break;
            }
        }
        let _ = BluetoothFindRadioClose(hfind);

        if let Some(hit) = matched.or(fallback) {
            Ok(Some(hit))
        } else if let Some(rc) = last_err {
            Err(format!("读取本机蓝牙控制器信息失败（Win32={rc}）"))
        } else {
            Ok(None)
        }
    }
}

/// 在已初始化 WinRT MTA 上下文中探测 `BluetoothAdapter` 经典蓝牙支持、物理开关状态与默认 MAC 地址。
fn query_winrt_radio_state() -> (bool, bool, String, Option<u64>, Option<String>) {
    let adapter = match BluetoothAdapter::GetDefaultAsync().and_then(|op| op.get()) {
        Ok(a) => a,
        Err(e) => {
            return (
                false,
                false,
                "unavailable".to_string(),
                None,
                Some(format!("获取默认蓝牙适配器失败：{e}")),
            );
        }
    };

    let classic_supported = adapter.IsClassicSupported().unwrap_or(false);
    let bt_addr = adapter.BluetoothAddress().ok().filter(|&a| a != 0);
    let radio_state = match adapter.GetRadioAsync().and_then(|op| op.get()) {
        Ok(radio) => match radio.State() {
            Ok(RadioState::On) => "on",
            Ok(RadioState::Off) => "off",
            Ok(RadioState::Disabled) => "disabled",
            _ => "unknown",
        },
        Err(e) => {
            return (
                true,
                classic_supported,
                "unknown".to_string(),
                bt_addr,
                Some(format!("读取蓝牙无线电开关状态失败：{e}")),
            );
        }
    };

    (true, classic_supported, radio_state.to_string(), bt_addr, None)
}

/// 微秒级无阻塞读取当前系统蓝牙连接与发现开关状态（用于倒计时 tick 轻量校验，避免每秒重跑 WinRT 枚举）。
#[must_use]
pub fn query_radio_visibility_flags() -> (bool, bool) {
    // SAFETY: Win32 只读查询默认蓝牙无线电可见性标志。
    unsafe {
        (
            BluetoothIsConnectable(None).as_bool(),
            BluetoothIsDiscoverable(None).as_bool(),
        )
    }
}

/// 采集本机蓝牙控制器实时状态快照与原始 CoD 值（须在 MTA 线程调用 WinRT 部分）。
pub fn probe_radio_snapshot(
    os_build: u32,
    discoverable_remaining_secs: u32,
) -> (BluetoothAdapterInfoDto, Option<u32>) {
    let os_supported = os_build == 0 || os_build >= MIN_A2DP_SINK_BUILD;
    let (winrt_has_adapter, classic_supported, radio_state, preferred_addr, winrt_err) =
        query_winrt_radio_state();

    let (local_name, local_address, live_cod, win32_has_radio, win32_err) =
        match query_matching_win32_radio(preferred_addr) {
            Ok(Some((name, addr, cod))) => (name, addr, Some(cod), true, None),
            Ok(None) => (String::new(), String::new(), None, false, None),
            Err(e) => (String::new(), String::new(), None, false, Some(e)),
        };

    let (connectable, discoverable) = query_radio_visibility_flags();

    let has_adapter = winrt_has_adapter || win32_has_radio;
    let resolved_state = if !has_adapter {
        "unavailable".to_string()
    } else if radio_state == "unknown" && win32_has_radio {
        "on".to_string()
    } else {
        radio_state
    };

    let effective_classic = if winrt_has_adapter {
        classic_supported
    } else {
        win32_has_radio
    };

    let adapter_error = if !os_supported {
        Some(format!(
            "当前 Windows 版本（Build {os_build}）过低，需 Windows 10 2004（Build {MIN_A2DP_SINK_BUILD}）或 Windows 11 才能启用原生蓝牙音频接收"
        ))
    } else if !has_adapter {
        Some("未检测到可用的本机蓝牙适配器，请确认蓝牙硬件已插入并启用".to_string())
    } else if resolved_state == "off" || resolved_state == "disabled" {
        Some("本机蓝牙开关当前处于关闭状态，请先在 Windows 设置中开启蓝牙".to_string())
    } else if !effective_classic {
        Some("当前蓝牙适配器不支持经典蓝牙（BR/EDR A2DP）音频接收".to_string())
    } else {
        win32_err.or(winrt_err)
    };

    let dto = BluetoothAdapterInfoDto {
        os_supported,
        os_build,
        has_adapter,
        classic_supported: effective_classic,
        radio_state: resolved_state,
        local_name,
        local_address,
        connectable,
        discoverable,
        discoverable_remaining_secs: if discoverable {
            discoverable_remaining_secs
        } else {
            0
        },
        adapter_error,
    };
    (dto, live_cod)
}

/// 控制本机蓝牙是否允许传入连接及是否可被外部设备发现。
///
/// 根据微软 Win32 文档要求：开启发现前必须先开启允许传入连接；
/// 且部分驱动在目标状态已经满足时返回 `FALSE`，因此操作前后均复查真实状态避免误报。
pub fn set_radio_visibility(
    allow_incoming: Option<bool>,
    allow_discovery: Option<bool>,
) -> Result<(), String> {
    // SAFETY: 调用标准 Win32 蓝牙可见性控制接口，传 `None` 作用于默认本机无线电。
    unsafe {
        if let Some(incoming) = allow_incoming {
            if BluetoothIsConnectable(None).as_bool() != incoming
                && !BluetoothEnableIncomingConnections(None, incoming).as_bool()
                && BluetoothIsConnectable(None).as_bool() != incoming
            {
                return Err(format!(
                    "设置本机蓝牙传入连接开关（{incoming}）失败，请确认蓝牙已开启"
                ));
            }
        }
        if let Some(discovery) = allow_discovery {
            if discovery && !BluetoothIsConnectable(None).as_bool() {
                let _ = BluetoothEnableIncomingConnections(None, true);
            }
            if BluetoothIsDiscoverable(None).as_bool() != discovery
                && !BluetoothEnableDiscovery(None, discovery).as_bool()
                && BluetoothIsDiscoverable(None).as_bool() != discovery
            {
                return Err(format!(
                    "设置本机蓝牙可发现模式（{discovery}）失败，请确认蓝牙已开启"
                ));
            }
        }
    }
    Ok(())
}

/// 打开 Windows 原生“蓝牙和其他设备”系统设置页以便完成首次配对。
pub fn open_windows_bluetooth_settings() -> Result<(), String> {
    let uri = to_wide("ms-settings:bluetooth");
    let verb = to_wide("open");
    // SAFETY: 宽字符串以 `\0` 结尾，调用 Shell 打开系统设置页 URI。
    let rc = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(uri.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (rc.0 as isize) <= 32 {
        return Err("无法拉起 Windows 蓝牙设置页，请手动打开系统设置 -> 蓝牙和其他设备".into());
    }
    Ok(())
}

/// 打开 Windows 原生“系统 -> 关于”设置页以便重命名计算机（即本机蓝牙广播名）。
pub fn open_windows_about_settings() -> Result<(), String> {
    let uri = to_wide("ms-settings:about");
    let verb = to_wide("open");
    // SAFETY: 宽字符串以 `\0` 结尾，调用 Shell 打开系统关于设置页 URI。
    let rc = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(uri.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (rc.0 as isize) <= 32 {
        return Err("无法拉起 Windows 系统关于设置页，请手动打开系统设置 -> 系统 -> 关于 -> 重命名此电脑".into());
    }
    Ok(())
}
