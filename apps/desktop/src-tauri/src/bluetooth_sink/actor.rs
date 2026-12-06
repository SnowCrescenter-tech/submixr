//! 蓝牙音频接收专属后台 MTA 线程（`submixr-bt-sink`）。
//!
//! 严格遵循 WinRT/COM 线程隔离原则：所有 `DeviceWatcher` 与 `AudioPlaybackConnection`
//! 实例均在本 MTA 线程内部创建、监听与释放，不向主线程或其他非 MTA 线程暴露 COM 对象。

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{IInspectable, HSTRING};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationUpdate, DeviceWatcher};
use windows::Foundation::TypedEventHandler;
use windows::Media::Audio::{
    AudioPlaybackConnection, AudioPlaybackConnectionOpenResultStatus, AudioPlaybackConnectionState,
};
use windows::Win32::Foundation::S_FALSE;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

use crate::debug_log;
use crate::runtime_util::lock_unpoison;
use crate::window::windows_build_number;

use super::bridge::{BluetoothAudioSinkBridge, SystemDefaultBridge};
use super::cod::read_cod_status;
use super::dto::{BluetoothSinkStatusDto, BluetoothSourceDeviceDto};
use super::radio::{probe_radio_snapshot, set_radio_visibility, MIN_A2DP_SINK_BUILD};

/// 默认限时蓝牙可发现窗口时长（秒）。
pub const DEFAULT_DISCOVERABLE_SECS: u32 = 120;

/// 状态变更通知回调类型。
pub type BtChangeListener = Arc<dyn Fn(&BluetoothSinkStatusDto) + Send + Sync>;

/// Actor 事件循环控制指令。
pub enum BtCmd {
    Activate {
        auto_discover: bool,
        auto_reconnect: bool,
        last_device_id: String,
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    Deactivate {
        reply: mpsc::Sender<BluetoothSinkStatusDto>,
    },
    Refresh {
        reply: mpsc::Sender<BluetoothSinkStatusDto>,
    },
    SetDiscoverable {
        enable: bool,
        duration_secs: u32,
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    SetPreferences {
        auto_reconnect: bool,
        last_device_id: String,
    },
    ConnectDevice {
        device_id: String,
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    DisconnectDevice {
        device_id: String,
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    WatcherAdded {
        id: String,
        name: String,
        is_enabled: bool,
    },
    WatcherUpdated,
    WatcherRemoved {
        id: String,
    },
    ConnectionStateChanged {
        device_id: String,
        opened: bool,
    },
    ConnectFinished {
        device_id: String,
        result: Result<(), String>,
        reply: Option<mpsc::Sender<Result<BluetoothSinkStatusDto, String>>>,
    },
    Shutdown {
        reply: mpsc::Sender<()>,
    },
}

struct ManagedDevice {
    id: String,
    name: String,
    is_enabled: bool,
    state: String,
    last_error: Option<String>,
    conn: Option<AudioPlaybackConnection>,
    state_token: Option<i64>,
}

struct MtaGuard {
    should_uninit: bool,
}

impl MtaGuard {
    fn enter() -> Self {
        // SAFETY: 在新线程入口初始化 WinRT MTA；若线程已初始化（`S_FALSE`）则不匹配额外释放。
        let hr = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let should_uninit = match hr {
            Ok(()) => true,
            Err(e) if e.code() == S_FALSE => false,
            Err(_) => false,
        };
        Self { should_uninit }
    }
}

impl Drop for MtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: 与 `RoInitialize` 配对释放。
            unsafe { RoUninitialize() };
        }
    }
}

struct ActorRuntime {
    tx: mpsc::Sender<BtCmd>,
    snapshot: Arc<Mutex<BluetoothSinkStatusDto>>,
    listener: Arc<Mutex<Option<BtChangeListener>>>,
    bridge: Arc<dyn BluetoothAudioSinkBridge>,
    os_build: u32,
    active: bool,
    auto_reconnect: bool,
    last_device_id: String,
    last_error: Option<String>,
    discoverable_deadline: Option<Instant>,
    managed_discovery: bool,
    watcher: Option<DeviceWatcher>,
    watcher_tokens: Vec<i64>,
    devices: HashMap<String, ManagedDevice>,
}

impl ActorRuntime {
    fn new(
        tx: mpsc::Sender<BtCmd>,
        snapshot: Arc<Mutex<BluetoothSinkStatusDto>>,
        listener: Arc<Mutex<Option<BtChangeListener>>>,
    ) -> Self {
        Self {
            tx,
            snapshot,
            listener,
            bridge: Arc::new(SystemDefaultBridge),
            os_build: windows_build_number(),
            active: false,
            auto_reconnect: true,
            last_device_id: String::new(),
            last_error: None,
            discoverable_deadline: None,
            managed_discovery: false,
            watcher: None,
            watcher_tokens: Vec::new(),
            devices: HashMap::new(),
        }
    }

    fn discoverable_remaining_secs(&self) -> u32 {
        self.discoverable_deadline
            .and_then(|dl| dl.checked_duration_since(Instant::now()))
            .map(|d| d.as_secs().min(u32::MAX as u64) as u32)
            .unwrap_or(0)
    }

    fn build_snapshot(&self) -> BluetoothSinkStatusDto {
        let remaining = self.discoverable_remaining_secs();
        let (adapter, live_cod) = probe_radio_snapshot(self.os_build, remaining);
        let cod = read_cod_status(live_cod);

        let mut list: Vec<BluetoothSourceDeviceDto> = self
            .devices
            .values()
            .map(|d| BluetoothSourceDeviceDto {
                id: d.id.clone(),
                name: d.name.clone(),
                is_enabled: d.is_enabled,
                state: d.state.clone(),
                is_last_connected: !self.last_device_id.is_empty() && d.id == self.last_device_id,
                last_error: d.last_error.clone(),
            })
            .collect();

        list.sort_by(|a, b| {
            let rank = |s: &str| -> u8 {
                match s {
                    "connected" => 0,
                    "connecting" => 1,
                    "ready" => 2,
                    "idle" => 3,
                    _ => 4,
                }
            };
            rank(&a.state)
                .cmp(&rank(&b.state))
                .then_with(|| b.is_last_connected.cmp(&a.is_last_connected))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let connected = list.iter().find(|d| d.state == "connected");
        let connecting = list.iter().find(|d| d.state == "connecting");

        let overall_state = if !adapter.os_supported
            || !adapter.has_adapter
            || !adapter.classic_supported
            || adapter.radio_state == "off"
            || adapter.radio_state == "disabled"
        {
            if self.active || adapter.adapter_error.is_some() {
                "unavailable".to_string()
            } else {
                "inactive".to_string()
            }
        } else if !self.active {
            "inactive".to_string()
        } else if connected.is_some() {
            "streaming".to_string()
        } else if connecting.is_some() {
            "connecting".to_string()
        } else if self.last_error.is_some() && list.is_empty() {
            "error".to_string()
        } else {
            "listening".to_string()
        };

        BluetoothSinkStatusDto {
            active: self.active,
            overall_state,
            connected_device_id: connected.map(|d| d.id.clone()),
            connected_device_name: connected.map(|d| d.name.clone()),
            adapter,
            cod,
            devices: list,
            output_routing_mode: self.bridge.mode().as_str().to_string(),
            last_error: self.last_error.clone(),
        }
    }

    fn publish_snapshot(&self) -> BluetoothSinkStatusDto {
        let dto = self.build_snapshot();
        *lock_unpoison(&self.snapshot) = dto.clone();
        if let Some(cb) = lock_unpoison(&self.listener).clone() {
            cb(&dto);
        }
        dto
    }

    fn stop_discovery_if_managed(&mut self) {
        self.discoverable_deadline = None;
        if self.managed_discovery {
            self.managed_discovery = false;
            if let Err(e) = set_radio_visibility(None, Some(false)) {
                debug_log::warn("bt", format!("自动关闭蓝牙发现模式失败：{e}"));
            }
        }
    }

    fn close_device_conn(&mut self, id: &str) {
        if let Some(dev) = self.devices.get_mut(id) {
            if let Some(conn) = dev.conn.take() {
                if let Some(tok) = dev.state_token.take() {
                    let _ = conn.RemoveStateChanged(tok);
                }
                let _ = conn.Close();
            }
            if dev.state == "connected" {
                self.bridge.on_stream_closed(&dev.id);
            }
            dev.state = if self.active {
                "idle".to_string()
            } else {
                "idle".to_string()
            };
        }
    }

    fn clear_all_connections(&mut self) {
        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            self.close_device_conn(&id);
        }
    }

    fn stop_watcher(&mut self) {
        if let Some(w) = self.watcher.take() {
            for tok in self.watcher_tokens.drain(..) {
                let _ = w.RemoveAdded(tok);
                let _ = w.RemoveUpdated(tok);
                let _ = w.RemoveRemoved(tok);
            }
            let _ = w.Stop();
        } else {
            self.watcher_tokens.clear();
        }
    }

    fn enumerate_existing_a2dp_sources(&mut self) -> Result<(), String> {
        let aqs = AudioPlaybackConnection::GetDeviceSelector()
            .map_err(|e| format!("获取蓝牙音频选择器失败：{e}"))?;
        let col = DeviceInformation::FindAllAsyncAqsFilter(&aqs)
            .and_then(|op| op.get())
            .map_err(|e| format!("枚举已配对蓝牙音频源失败：{e}"))?;
        let count = col.Size().unwrap_or(0);
        let mut seen_ids = Vec::with_capacity(count as usize);

        for i in 0..count {
            let Ok(info) = col.GetAt(i) else {
                continue;
            };
            let id = info.Id().map(|s| s.to_string()).unwrap_or_default();
            if id.is_empty() {
                continue;
            }
            let name = info
                .Name()
                .ok()
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "未知蓝牙设备".to_string());
            let is_enabled = info.IsEnabled().unwrap_or(true);
            seen_ids.push(id.clone());
            self.upsert_device(id, name, is_enabled);
        }

        let stale: Vec<String> = self
            .devices
            .keys()
            .filter(|id| !seen_ids.contains(id))
            .cloned()
            .collect();
        for id in stale {
            self.close_device_conn(&id);
            self.devices.remove(&id);
        }
        Ok(())
    }

    fn upsert_device(&mut self, id: String, name: String, is_enabled: bool) {
        if let Some(dev) = self.devices.get_mut(&id) {
            dev.name = name;
            dev.is_enabled = is_enabled;
        } else {
            self.devices.insert(
                id.clone(),
                ManagedDevice {
                    id: id.clone(),
                    name,
                    is_enabled,
                    state: "idle".to_string(),
                    last_error: None,
                    conn: None,
                    state_token: None,
                },
            );
        }
        if self.active {
            self.prepare_device_connection(&id);
        }
    }

    fn prepare_device_connection(&mut self, id: &str) {
        let Some(existing) = self.devices.get(id) else {
            return;
        };
        if !existing.is_enabled {
            return;
        }
        if existing.conn.is_some() {
            return;
        }

        let h_id = HSTRING::from(id);
        let conn = match AudioPlaybackConnection::TryCreateFromId(&h_id) {
            Ok(c) => c,
            Err(e) => {
                if let Some(dev) = self.devices.get_mut(id) {
                    dev.state = "error".to_string();
                    dev.last_error = Some(format!("创建音频连接对象失败：{e}"));
                }
                return;
            }
        };

        if let Err(e) = conn.Start() {
            let _ = conn.Close();
            if let Some(dev) = self.devices.get_mut(id) {
                dev.state = "error".to_string();
                dev.last_error = Some(format!("初始化监听失败：{e}"));
            }
            return;
        }

        let tx_ev = self.tx.clone();
        let dev_id = id.to_string();
        let token = conn
            .StateChanged(&TypedEventHandler::<AudioPlaybackConnection, IInspectable>::new(
                move |sender, _| {
                    if let Some(c) = sender.as_ref() {
                        let opened = c
                            .State()
                            .map(|st| st == AudioPlaybackConnectionState::Opened)
                            .unwrap_or(false);
                        let _ = tx_ev.send(BtCmd::ConnectionStateChanged {
                            device_id: dev_id.clone(),
                            opened,
                        });
                    }
                    Ok(())
                },
            ))
            .ok();

        let opened_now = conn
            .State()
            .map(|st| st == AudioPlaybackConnectionState::Opened)
            .unwrap_or(false);

        if let Some(dev) = self.devices.get_mut(id) {
            dev.conn = Some(conn);
            dev.state_token = token;
            dev.last_error = None;
            dev.state = if opened_now {
                self.bridge.on_stream_opened(&dev.id, &dev.name);
                "connected".to_string()
            } else {
                "ready".to_string()
            };
        }
    }

    fn start_watcher(&mut self) -> Result<(), String> {
        self.stop_watcher();
        let aqs = AudioPlaybackConnection::GetDeviceSelector()
            .map_err(|e| format!("获取设备监听选择器失败：{e}"))?;
        let watcher = DeviceInformation::CreateWatcherAqsFilter(&aqs)
            .map_err(|e| format!("创建蓝牙设备监听器失败：{e}"))?;

        let tx_add = self.tx.clone();
        if let Ok(tok) = watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
            move |_, info| {
                if let Some(dev) = info.as_ref() {
                    if let Ok(id) = dev.Id() {
                        let id_str = id.to_string();
                        if !id_str.is_empty() {
                            let name = dev
                                .Name()
                                .ok()
                                .map(|s| s.to_string())
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| "未知蓝牙设备".to_string());
                            let enabled = dev.IsEnabled().unwrap_or(true);
                            let _ = tx_add.send(BtCmd::WatcherAdded {
                                id: id_str,
                                name,
                                is_enabled: enabled,
                            });
                        }
                    }
                }
                Ok(())
            },
        )) {
            self.watcher_tokens.push(tok);
        }

        let tx_upd = self.tx.clone();
        if let Ok(tok) =
            watcher.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(
                move |_, upd| {
                    if upd.as_ref().is_some() {
                        let _ = tx_upd.send(BtCmd::WatcherUpdated);
                    }
                    Ok(())
                },
            ))
        {
            self.watcher_tokens.push(tok);
        }

        let tx_rem = self.tx.clone();
        if let Ok(tok) =
            watcher.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(
                move |_, upd| {
                    if let Some(u) = upd.as_ref() {
                        if let Ok(id) = u.Id() {
                            let _ = tx_rem.send(BtCmd::WatcherRemoved { id: id.to_string() });
                        }
                    }
                    Ok(())
                },
            ))
        {
            self.watcher_tokens.push(tok);
        }

        watcher
            .Start()
            .map_err(|e| format!("启动蓝牙设备监听器失败：{e}"))?;
        self.watcher = Some(watcher);
        Ok(())
    }

    fn handle_activate(
        &mut self,
        auto_discover: bool,
        auto_reconnect: bool,
        last_device_id: String,
    ) -> Result<BluetoothSinkStatusDto, String> {
        self.auto_reconnect = auto_reconnect;
        self.last_device_id = last_device_id;
        self.last_error = None;

        let (adapter, _) = probe_radio_snapshot(self.os_build, 0);
        if !adapter.os_supported {
            let msg = adapter.adapter_error.unwrap_or_else(|| {
                format!("当前系统不支持原生蓝牙音频接收（需 Build >= {MIN_A2DP_SINK_BUILD}）")
            });
            self.last_error = Some(msg.clone());
            self.publish_snapshot();
            return Err(msg);
        }
        if !adapter.has_adapter || !adapter.classic_supported {
            let msg = adapter
                .adapter_error
                .unwrap_or_else(|| "未检测到支持经典蓝牙音频的硬件适配器".to_string());
            self.last_error = Some(msg.clone());
            self.publish_snapshot();
            return Err(msg);
        }
        if adapter.radio_state == "off" || adapter.radio_state == "disabled" {
            let msg = "本机蓝牙处于关闭状态，请先在 Windows 设置中打开蓝牙开关".to_string();
            self.last_error = Some(msg.clone());
            self.publish_snapshot();
            return Err(msg);
        }

        if let Err(e) = set_radio_visibility(Some(true), if auto_discover { Some(true) } else { None }) {
            debug_log::warn("bt", format!("配置蓝牙可见性告警：{e}"));
        } else if auto_discover {
            self.managed_discovery = true;
            self.discoverable_deadline =
                Some(Instant::now() + Duration::from_secs(DEFAULT_DISCOVERABLE_SECS as u64));
        }

        self.active = true;
        if let Err(e) = self.enumerate_existing_a2dp_sources() {
            self.last_error = Some(e.clone());
            self.active = false;
            self.stop_discovery_if_managed();
            self.publish_snapshot();
            return Err(e);
        }

        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            self.prepare_device_connection(&id);
        }
        if let Err(e) = self.start_watcher() {
            debug_log::warn("bt", format!("启动设备监听失败（不影响已有设备）：{e}"));
        }

        debug_log::info(
            "bt",
            format!(
                "已激活蓝牙虚拟耳机接收（已配对音频源={} 台，auto_discover={}）",
                self.devices.len(),
                auto_discover
            ),
        );

        let dto = self.publish_snapshot();

        if self.auto_reconnect
            && !self.last_device_id.is_empty()
            && self.devices.contains_key(&self.last_device_id)
        {
            let target_id = self.last_device_id.clone();
            let already_connected = self
                .devices
                .get(&target_id)
                .is_some_and(|d| d.state == "connected");
            if !already_connected {
                debug_log::info("bt", format!("尝试自动重连上次设备：{target_id}"));
                self.start_async_connect(target_id, None);
            }
        }

        Ok(dto)
    }

    fn handle_deactivate(&mut self) -> BluetoothSinkStatusDto {
        self.active = false;
        self.last_error = None;
        self.stop_watcher();
        self.clear_all_connections();
        self.stop_discovery_if_managed();
        debug_log::info("bt", "已停用蓝牙虚拟耳机接收");
        self.publish_snapshot()
    }

    fn start_async_connect(
        &mut self,
        device_id: String,
        reply: Option<mpsc::Sender<Result<BluetoothSinkStatusDto, String>>>,
    ) {
        if !self.active {
            if let Some(r) = reply {
                let _ = r.send(Err("请先激活蓝牙接收器再连接设备".to_string()));
            }
            return;
        }
        if !self.devices.contains_key(&device_id) {
            if let Some(r) = reply {
                let _ = r.send(Err("未在已配对列表中找到该蓝牙设备".to_string()));
            }
            return;
        }

        // 先断开其他已经打开的连接，避免双音源互相抢占或失败
        let other_opened: Vec<String> = self
            .devices
            .iter()
            .filter(|(id, d)| *id != &device_id && d.state == "connected")
            .map(|(id, _)| id.clone())
            .collect();
        for oid in other_opened {
            self.close_device_conn(&oid);
        }

        // 重建连接对象以防止旧连接实例状态卡在 Closed
        self.close_device_conn(&device_id);
        self.prepare_device_connection(&device_id);

        let conn = {
            let Some(dev) = self.devices.get_mut(&device_id) else {
                if let Some(r) = reply {
                    let _ = r.send(Err("目标设备已离线".to_string()));
                }
                return;
            };
            let Some(conn) = dev.conn.clone() else {
                let msg = dev
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "蓝牙音频连接句柄不可用".to_string());
                if let Some(r) = reply {
                    let _ = r.send(Err(msg));
                }
                return;
            };
            dev.state = "connecting".to_string();
            dev.last_error = None;
            conn
        };

        self.publish_snapshot();

        let tx_done = self.tx.clone();
        std::thread::Builder::new()
            .name("submixr-bt-connect".into())
            .spawn(move || {
                let _mta = MtaGuard::enter();
                let res = match conn.OpenAsync().and_then(|op| op.get()) {
                    Ok(open_res) => {
                        let status = open_res
                            .Status()
                            .unwrap_or(AudioPlaybackConnectionOpenResultStatus::UnknownFailure);
                        if status == AudioPlaybackConnectionOpenResultStatus::Success {
                            Ok(())
                        } else {
                            let ext = open_res
                                .ExtendedError()
                                .map(|h| format!("0x{:08X}", h.0))
                                .unwrap_or_else(|_| "N/A".to_string());
                            let reason = match status {
                                AudioPlaybackConnectionOpenResultStatus::RequestTimedOut => {
                                    "连接超时：请确认目标设备蓝牙已开启且位于电脑附近".to_string()
                                }
                                AudioPlaybackConnectionOpenResultStatus::DeniedBySystem => {
                                    "系统拒绝连接：请检查目标设备是否已完成蓝牙配对或被其他连接占用".to_string()
                                }
                                _ => format!("建立蓝牙音频连接失败（扩展错误 {ext}）"),
                            };
                            Err(reason)
                        }
                    }
                    Err(e) => Err(format!("发起蓝牙音频连接失败：{e}")),
                };
                let _ = tx_done.send(BtCmd::ConnectFinished {
                    device_id,
                    result: res,
                    reply,
                });
            })
            .ok();
    }
}

/// 启动蓝牙音频接收专属 MTA 线程并返回指令发送通道。
pub fn spawn_actor(
    snapshot: Arc<Mutex<BluetoothSinkStatusDto>>,
    listener: Arc<Mutex<Option<BtChangeListener>>>,
) -> (mpsc::Sender<BtCmd>, std::thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<BtCmd>();
    let tx_actor = tx.clone();

    let handle = std::thread::Builder::new()
        .name("submixr-bt-sink".into())
        .spawn(move || {
            let _mta = MtaGuard::enter();
            let mut rt = ActorRuntime::new(tx_actor, snapshot, listener);
            let _ = rt.enumerate_existing_a2dp_sources();
            let _ = rt.publish_snapshot();

            loop {
                let cmd = if let Some(deadline) = rt.discoverable_deadline {
                    let now = Instant::now();
                    if now >= deadline {
                        rt.stop_discovery_if_managed();
                        rt.publish_snapshot();
                        continue;
                    }
                    let wait = deadline.saturating_duration_since(now).min(Duration::from_secs(1));
                    match rx.recv_timeout(wait) {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if Instant::now() >= deadline {
                                rt.stop_discovery_if_managed();
                            }
                            rt.publish_snapshot();
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    match rx.recv() {
                        Ok(c) => c,
                        Err(_) => break,
                    }
                };

                match cmd {
                    BtCmd::Activate {
                        auto_discover,
                        auto_reconnect,
                        last_device_id,
                        reply,
                    } => {
                        let res = rt.handle_activate(auto_discover, auto_reconnect, last_device_id);
                        let _ = reply.send(res);
                    }
                    BtCmd::Deactivate { reply } => {
                        let dto = rt.handle_deactivate();
                        let _ = reply.send(dto);
                    }
                    BtCmd::Refresh { reply } => {
                        if let Err(e) = rt.enumerate_existing_a2dp_sources() {
                            rt.last_error = Some(e);
                        } else {
                            rt.last_error = None;
                        }
                        let dto = rt.publish_snapshot();
                        let _ = reply.send(dto);
                    }
                    BtCmd::SetDiscoverable {
                        enable,
                        duration_secs,
                        reply,
                    } => {
                        if enable {
                            match set_radio_visibility(Some(true), Some(true)) {
                                Ok(()) => {
                                    rt.managed_discovery = true;
                                    let secs = duration_secs.clamp(15, 300);
                                    rt.discoverable_deadline =
                                        Some(Instant::now() + Duration::from_secs(secs as u64));
                                    rt.last_error = None;
                                    debug_log::info("bt", format!("已开启限时蓝牙可发现模式（{secs}s）"));
                                    let _ = reply.send(Ok(rt.publish_snapshot()));
                                }
                                Err(e) => {
                                    rt.last_error = Some(e.clone());
                                    rt.publish_snapshot();
                                    let _ = reply.send(Err(e));
                                }
                            }
                        } else {
                            rt.stop_discovery_if_managed();
                            let _ = set_radio_visibility(None, Some(false));
                            let _ = reply.send(Ok(rt.publish_snapshot()));
                        }
                    }
                    BtCmd::SetPreferences {
                        auto_reconnect,
                        last_device_id,
                    } => {
                        rt.auto_reconnect = auto_reconnect;
                        if !last_device_id.is_empty() {
                            rt.last_device_id = last_device_id;
                        }
                        rt.publish_snapshot();
                    }
                    BtCmd::ConnectDevice { device_id, reply } => {
                        rt.start_async_connect(device_id, Some(reply));
                    }
                    BtCmd::DisconnectDevice { device_id, reply } => {
                        if !rt.devices.contains_key(&device_id) {
                            let _ = reply.send(Err("未找到目标蓝牙设备".to_string()));
                        } else {
                            rt.close_device_conn(&device_id);
                            if rt.active {
                                rt.prepare_device_connection(&device_id);
                            }
                            debug_log::info("bt", format!("已手动断开蓝牙设备连接：{device_id}"));
                            let _ = reply.send(Ok(rt.publish_snapshot()));
                        }
                    }
                    BtCmd::WatcherAdded {
                        id,
                        name,
                        is_enabled,
                    } => {
                        rt.upsert_device(id, name, is_enabled);
                        rt.publish_snapshot();
                    }
                    BtCmd::WatcherUpdated => {
                        let _ = rt.enumerate_existing_a2dp_sources();
                        rt.publish_snapshot();
                    }
                    BtCmd::WatcherRemoved { id } => {
                        rt.close_device_conn(&id);
                        rt.devices.remove(&id);
                        rt.publish_snapshot();
                    }
                    BtCmd::ConnectionStateChanged { device_id, opened } => {
                        let mut changed = false;
                        if let Some(dev) = rt.devices.get_mut(&device_id) {
                            let next = if opened {
                                "connected"
                            } else if rt.active {
                                "ready"
                            } else {
                                "idle"
                            };
                            if dev.state != next {
                                dev.state = next.to_string();
                                changed = true;
                                if opened {
                                    dev.last_error = None;
                                    rt.last_device_id = device_id.clone();
                                    rt.bridge.on_stream_opened(&dev.id, &dev.name);
                                } else {
                                    rt.bridge.on_stream_closed(&dev.id);
                                }
                            }
                        }
                        if changed {
                            rt.publish_snapshot();
                        }
                    }
                    BtCmd::ConnectFinished {
                        device_id,
                        result,
                        reply,
                    } => match result {
                        Ok(()) => {
                            if let Some(dev) = rt.devices.get_mut(&device_id) {
                                dev.state = "connected".to_string();
                                dev.last_error = None;
                                rt.last_device_id = device_id.clone();
                                rt.bridge.on_stream_opened(&dev.id, &dev.name);
                            }
                            rt.last_error = None;
                            let dto = rt.publish_snapshot();
                            if let Some(r) = reply {
                                let _ = r.send(Ok(dto));
                            }
                        }
                        Err(e) => {
                            if let Some(dev) = rt.devices.get_mut(&device_id) {
                                dev.state = if rt.active {
                                    "ready".to_string()
                                } else {
                                    "idle".to_string()
                                };
                                dev.last_error = Some(e.clone());
                            }
                            rt.last_error = Some(e.clone());
                            rt.publish_snapshot();
                            if let Some(r) = reply {
                                let _ = r.send(Err(e));
                            }
                        }
                    },
                    BtCmd::Shutdown { reply } => {
                        rt.handle_deactivate();
                        let _ = reply.send(());
                        break;
                    }
                }
            }
        })
        .expect("启动 submixr-bt-sink 线程失败");

    (tx, handle)
}
