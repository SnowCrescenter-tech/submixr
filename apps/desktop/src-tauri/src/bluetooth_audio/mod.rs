//! 蓝牙耳机和音箱的控制与状态确认。无需激活本机 A2DP 接收服务。

mod native;

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::runtime_util::lock_unpoison;
use native::NativeDevice;

pub(crate) const OPERATION_TIMEOUT: Duration = Duration::from_secs(12);
pub(crate) const TIMEOUT_MESSAGE: &str =
    "未能及时确认蓝牙音频状态，请检查设备是否开机、被其他设备占用，或打开系统蓝牙设置。";

#[derive(Serialize)]
pub(crate) struct BluetoothAudioSnapshot {
    devices: Vec<BluetoothAudioDevice>,
    radio_available: Option<bool>,
}

#[derive(Serialize)]
struct BluetoothAudioDevice {
    id: String,
    name: String,
    container_id: String,
    endpoint_ids: Vec<String>,
    connected: bool,
    can_connect: bool,
    can_disconnect: bool,
    is_headset: bool,
}

fn is_connected(device: &NativeDevice) -> bool {
    device.bluetooth_connected || device.endpoints.iter().any(|ep| ep.state == "active")
}

fn confirmed(device: &NativeDevice, connect: bool) -> bool {
    if !connect {
        // 免提麦克风有时在立体声端点之后才断开，不能只检查第一个输出。
        return !is_connected(device);
    }
    // 已连接控制通道并不表示可以播放。存在可用播放端点时等它真正上线。
    let needs_output = device
        .endpoints
        .iter()
        .any(|ep| ep.flow == "render" && matches!(ep.state.as_str(), "active" | "unplugged"));
    device
        .endpoints
        .iter()
        .any(|ep| ep.state == "active" && (!needs_output || ep.flow == "render"))
}

fn snapshot(devices: Vec<NativeDevice>, radio_available: Option<bool>) -> BluetoothAudioSnapshot {
    let enabled = radio_available != Some(false);
    let mut devices: Vec<_> = devices
        .into_iter()
        .map(|device| BluetoothAudioDevice {
            connected: enabled && is_connected(&device),
            id: device.id,
            name: device.name,
            container_id: device.container_id,
            endpoint_ids: device.endpoints.into_iter().map(|ep| ep.id).collect(),
            can_connect: enabled && device.can_connect,
            can_disconnect: enabled && device.can_disconnect,
            is_headset: device.is_headset,
        })
        .collect();
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    BluetoothAudioSnapshot {
        devices,
        radio_available,
    }
}

pub(crate) fn list() -> Result<BluetoothAudioSnapshot, String> {
    let radio = native::radio_available();
    match native::enumerate() {
        Ok(devices) => Ok(snapshot(devices, radio)),
        Err(_) if radio == Some(false) => Ok(snapshot(Vec::new(), radio)),
        Err(e) => Err(e),
    }
}

// 按实体设备互斥，避免同时从录音页和播放页对同一耳机发出相反的操作。
static PENDING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

struct Pending(String);

impl Pending {
    fn acquire(id: &str) -> Result<Self, String> {
        if id.trim().is_empty() {
            return Err("未指定蓝牙音频设备".into());
        }
        let key = id.to_ascii_lowercase();
        if !lock_unpoison(&PENDING).insert(key.clone()) {
            return Err("正在处理此蓝牙设备的连接请求，请稍候".into());
        }
        Ok(Self(key))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        lock_unpoison(&PENDING).remove(&self.0);
    }
}

pub(crate) fn set_connected(id: &str, connect: bool, deadline: Instant) -> Result<(), String> {
    let _pending = Pending::acquire(id)?;
    if Instant::now() >= deadline {
        return Err(TIMEOUT_MESSAGE.into());
    }
    native::set_connected(id, connect, deadline)?;
    // 只在驱动已接受请求后短时复查。枚举期间设备可能重建，暂时消失不代表成功。
    let mut delay = Duration::from_millis(250);
    while Instant::now() < deadline {
        std::thread::sleep(delay.min(deadline.saturating_duration_since(Instant::now())));
        if Instant::now() >= deadline {
            break;
        }
        if let Ok(Some(device)) = native::connection_state(id) {
            if confirmed(&device, connect) {
                return Ok(());
            }
        }
        delay = (delay * 2).min(Duration::from_secs(1));
    }
    Err(TIMEOUT_MESSAGE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use native::NativeEndpoint;

    #[test]
    #[ignore = "需要本机蓝牙环境，仅枚举并输出汇总，不改动连接"]
    fn read_paired_audio_hardware() {
        let result = list().expect("读取本机蓝牙音频设备");
        let paired = &result.devices;
        let associated = paired.iter().filter(|d| !d.endpoint_ids.is_empty()).count();
        let supported = paired
            .iter()
            .filter(|d| d.can_connect || d.can_disconnect)
            .count();
        let connected = paired.iter().filter(|d| d.connected).count();
        println!(
            "蓝牙状态 {:?}，配对音频设备 {} 台，已关联端点 {associated} 台，支持操作 {supported} 台，已连接 {connected} 台",
            result.radio_available, paired.len()
        );
        let ids: BTreeSet<_> = paired.iter().map(|device| &device.id).collect();
        assert_eq!(ids.len(), paired.len());
        assert!(supported <= associated);
        for device in paired.iter().filter(|d| d.can_connect || d.can_disconnect) {
            let status = native::connection_state(&device.id)
                .expect("读取设备连接状态")
                .expect("应能通过配对记录找到设备");
            assert!(status.id == device.id);
            assert!(!status.can_connect && !status.can_disconnect);
        }
    }

    fn headset(id: &str, playing: bool, mic: bool) -> NativeDevice {
        let endpoint = |flow: &str, active| NativeEndpoint {
            id: format!("{id}-{flow}"),
            flow: flow.into(),
            state: if active { "active" } else { "unplugged" }.into(),
        };
        NativeDevice {
            id: id.into(),
            name: "同型号耳机".into(),
            container_id: id.into(),
            endpoints: vec![endpoint("render", playing), endpoint("capture", mic)],
            bluetooth_connected: false,
            can_connect: true,
            can_disconnect: true,
            is_headset: true,
        }
    }

    #[test]
    fn paired_devices_survive_disconnect_and_names_do_not_merge() {
        let data = snapshot(
            vec![headset("a", false, false), headset("b", true, true)],
            None,
        );
        assert_eq!(data.devices.len(), 2);
        assert_eq!(data.devices[0].id, "b");
        assert_eq!(data.devices[0].endpoint_ids, ["b-render", "b-capture"]);
        assert!(!data.devices[1].connected && data.devices[1].can_connect);
    }

    #[test]
    fn connection_requires_audio_and_disconnect_waits_for_hands_free() {
        let mut device = headset("a", false, false);
        device.bluetooth_connected = true;
        assert!(!confirmed(&device, true));
        assert!(!confirmed(&device, false));
        let partial = headset("a", false, true);
        assert!(!confirmed(&partial, true));
        assert!(!confirmed(&partial, false));
        assert!(confirmed(&headset("a", true, false), true));
        assert!(confirmed(&headset("a", false, false), false));
    }

    #[test]
    fn powered_off_radio_keeps_pairs_without_exposing_actions() {
        let data = snapshot(vec![headset("a", true, true)], Some(false));
        let device = &data.devices[0];
        assert!(!device.connected && !device.can_connect && !device.can_disconnect);
    }

    #[test]
    fn expired_requests_never_reach_the_driver_or_block_retry() {
        let result = set_connected("expired", false, Instant::now());
        assert_eq!(result.unwrap_err(), TIMEOUT_MESSAGE);
        assert!(Pending::acquire("expired").is_ok());
    }

    #[test]
    fn pending_guard_is_per_device_and_releases_on_exit() {
        assert!(Pending::acquire(" ").is_err());
        let first = Pending::acquire("A").unwrap();
        assert!(Pending::acquire("a").is_err());
        assert!(Pending::acquire("B").is_ok());
        drop(first);
        assert!(Pending::acquire("a").is_ok());
    }
}
