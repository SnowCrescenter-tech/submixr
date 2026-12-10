//! 蓝牙音频接收专属后台 MTA 线程（`submixr-bt-sink`）。
//!
//! 严格遵循 WinRT/COM 线程隔离原则：所有 `DeviceWatcher` 与 `AudioPlaybackConnection`
//! 实例均在本 MTA 线程内部创建、监听与释放，不向主线程或其他非 MTA 线程暴露 COM 对象。
//!
//! 关键可靠性保障：
//! 1. 严格遵循 `TryCreateFromId` -> 先注册 `StateChanged` -> `StartAsync().get()` -> 检查 `State` 顺序；
//! 2. `AudioPlaybackConnection` 进入 `Closed` 终态后立即销毁僵尸句柄，350ms 后重建全新监听句柄；
//! 3. 已处于健康 `ready` 态的句柄直接发起 `OpenAsync()`，避免 0ms 拆链与建链撞车（AVDTP 竞态）；
//! 4. 首次 `OpenAsync()` 超时或未知错误时自动退避 500ms 重试一次；
//! 5. `DeviceWatcher.Updated` 仅做单设备增量属性同步，绝不触发全量枚举误杀活跃音频流；
//! 6. 监听系统默认播放设备切换并防抖 600ms 热重连，避免 Win11 切输出后蓝牙变无声。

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
/// `Closed` 终态后重建健康监听句柄前的冷却时长（毫秒），避免 AVDTP 信道尚未释放。
const REARM_COOLDOWN_MS: u64 = 350;
/// 强重建连接（热重连/切设备）前释放旧链路的冷却时长（毫秒）。
const RECREATE_CONNECT_COOLDOWN_MS: u64 = 350;
/// `OpenAsync` 偶发超时或未知失败后自动退避重试间隔（毫秒）。
const RETRY_CONNECT_BACKOFF_MS: u64 = 500;
/// 系统默认输出设备切换触发热重连的防抖时长（毫秒）。
const DEFAULT_OUTPUT_REBIND_DEBOUNCE_MS: u64 = 600;
/// Windows 原生 A2DP Sink 音频编码标识（系统驱动栈硬编码仅支持 SBC）。
const NATIVE_SINK_CODEC_LABEL: &str = "SBC（Windows 原生 A2DP Sink）";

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
    /// 手动刷新/热重连当前已连接的蓝牙音频流（治愈偶发首连无声或切输出失声）。
    ReconnectActiveStream {
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    /// 系统默认播放设备发生切换，防抖后对活跃蓝牙流执行平滑重绑。
    DefaultOutputChanged,
    ExecuteDefaultOutputRebind {
        rebind_gen: u64,
    },
    WatcherAdded {
        id: String,
        name: String,
        is_enabled: bool,
    },
    WatcherUpdated {
        id: String,
    },
    WatcherRemoved {
        id: String,
    },
    ConnectionStateChanged {
        device_id: String,
        conn_gen: u64,
        opened: bool,
    },
    ReArmDevice {
        device_id: String,
        expected_conn_gen: u64,
    },
    ExecuteDelayedConnect {
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        reply: Option<mpsc::Sender<Result<BluetoothSinkStatusDto, String>>>,
    },
    ConnectFinished {
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        retryable: bool,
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
    /// 每次创建或销毁底层 `AudioPlaybackConnection` 时递增，用于过滤旧句柄延迟到达的 `StateChanged`。
    conn_gen: u64,
    /// 每次发起新连接/断开/停用时递增，用于过滤已过期的异步 `OpenAsync` 结果。
    connect_gen: u64,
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
    watcher_added_token: Option<i64>,
    watcher_updated_token: Option<i64>,
    watcher_removed_token: Option<i64>,
    rebind_gen: u64,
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
            watcher_added_token: None,
            watcher_updated_token: None,
            watcher_removed_token: None,
            rebind_gen: 0,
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
            codec_label: NATIVE_SINK_CODEC_LABEL.to_string(),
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

    /// 彻底注销事件并关闭销毁单个设备的 `AudioPlaybackConnection`，递增 `conn_gen` 防止陈旧回调干扰。
    fn close_device_conn(&mut self, id: &str) -> Option<u64> {
        let dev = self.devices.get_mut(id)?;
        dev.conn_gen = dev.conn_gen.wrapping_add(1);
        let gen_after = dev.conn_gen;
        if let Some(conn) = dev.conn.take() {
            if let Some(tok) = dev.state_token.take() {
                let _ = conn.RemoveStateChanged(tok);
            }
            let _ = conn.Close();
        }
        if dev.state == "connected" {
            self.bridge.on_stream_closed(&dev.id);
        }
        dev.state = "idle".to_string();
        Some(gen_after)
    }

    fn clear_all_connections(&mut self) {
        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            if let Some(dev) = self.devices.get_mut(&id) {
                dev.connect_gen = dev.connect_gen.wrapping_add(1);
            }
            self.close_device_conn(&id);
        }
    }

    fn stop_watcher(&mut self) {
        if let Some(w) = self.watcher.take() {
            if let Some(tok) = self.watcher_added_token.take() {
                let _ = w.RemoveAdded(tok);
            }
            if let Some(tok) = self.watcher_updated_token.take() {
                let _ = w.RemoveUpdated(tok);
            }
            if let Some(tok) = self.watcher_removed_token.take() {
                let _ = w.RemoveRemoved(tok);
            }
            let _ = w.Stop();
        } else {
            self.watcher_added_token = None;
            self.watcher_updated_token = None;
            self.watcher_removed_token = None;
        }
    }

    fn schedule_rearm(&self, device_id: String, expected_conn_gen: u64) {
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("submixr-bt-rearm".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(REARM_COOLDOWN_MS));
                let _ = tx.send(BtCmd::ReArmDevice {
                    device_id,
                    expected_conn_gen,
                });
            })
            .ok();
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
                    conn_gen: 0,
                    connect_gen: 0,
                },
            );
        }
        if self.active {
            if is_enabled {
                self.prepare_device_connection(&id);
            } else {
                self.close_device_conn(&id);
            }
        }
    }

    /// 严格按微软 WinRT 规范创建并启动监听句柄：
    /// `TryCreateFromId` -> 先注册 `StateChanged` -> `StartAsync().get()` -> 读取 `State`。
    fn prepare_device_connection(&mut self, id: &str) {
        let next_gen = {
            let Some(existing) = self.devices.get(id) else {
                return;
            };
            if !existing.is_enabled || existing.conn.is_some() {
                return;
            }
            existing.conn_gen.wrapping_add(1)
        };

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

        // 必须在 StartAsync 之前注册 StateChanged，否则可能漏接设备瞬间建立的 Opened 状态事件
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
                            conn_gen: next_gen,
                            opened,
                        });
                    }
                    Ok(())
                },
            ))
            .ok();

        if let Err(e) = conn.StartAsync().and_then(|op| op.get()) {
            if let Some(tok) = token {
                let _ = conn.RemoveStateChanged(tok);
            }
            let _ = conn.Close();
            if let Some(dev) = self.devices.get_mut(id) {
                dev.state = "error".to_string();
                dev.last_error = Some(format!("初始化监听失败：{e}"));
            }
            return;
        }

        let opened_now = conn
            .State()
            .map(|st| st == AudioPlaybackConnectionState::Opened)
            .unwrap_or(false);

        if let Some(dev) = self.devices.get_mut(id) {
            dev.conn_gen = next_gen;
            dev.conn = Some(conn);
            dev.state_token = token;
            dev.last_error = None;
            dev.state = if opened_now {
                self.last_device_id = dev.id.clone();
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
            self.watcher_added_token = Some(tok);
        }

        let tx_upd = self.tx.clone();
        if let Ok(tok) =
            watcher.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(
                move |_, upd| {
                    if let Some(u) = upd.as_ref() {
                        if let Ok(id) = u.Id() {
                            let id_str = id.to_string();
                            if !id_str.is_empty() {
                                let _ = tx_upd.send(BtCmd::WatcherUpdated { id: id_str });
                            }
                        }
                    }
                    Ok(())
                },
            ))
        {
            self.watcher_updated_token = Some(tok);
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
            self.watcher_removed_token = Some(tok);
        }

        watcher
            .Start()
            .map_err(|e| format!("启动蓝牙设备监听器失败：{e}"))?;
        self.watcher = Some(watcher);
        Ok(())
    }

    /// 针对单个设备处理 `WatcherUpdated`：只做增量属性刷新与状态校验，绝不误杀任何活跃流。
    fn handle_watcher_updated(&mut self, id: String) {
        let h_id = HSTRING::from(&id);
        let Ok(info) = DeviceInformation::CreateFromIdAsync(&h_id).and_then(|op| op.get()) else {
            return;
        };
        let name = info
            .Name()
            .ok()
            .map(|s| s.to_string())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "未知蓝牙设备".to_string());
        let is_enabled = info.IsEnabled().unwrap_or(true);

        let mut changed = false;
        let mut need_close = false;
        let mut need_prepare = false;
        let mut missing = false;
        if let Some(dev) = self.devices.get_mut(&id) {
            if dev.name != name {
                dev.name = name.clone();
                changed = true;
            }
            if dev.is_enabled != is_enabled {
                dev.is_enabled = is_enabled;
                changed = true;
            }
            if !is_enabled && dev.conn.is_some() {
                need_close = true;
            } else if self.active && is_enabled {
                if let Some(conn) = dev.conn.as_ref() {
                    let is_opened = conn
                        .State()
                        .map(|st| st == AudioPlaybackConnectionState::Opened)
                        .unwrap_or(false);
                    if is_opened && dev.state != "connected" {
                        dev.state = "connected".to_string();
                        dev.last_error = None;
                        self.last_device_id = id.clone();
                        self.bridge.on_stream_opened(&dev.id, &dev.name);
                        changed = true;
                    }
                } else if dev.state != "connecting" {
                    need_prepare = true;
                }
            }
        } else {
            missing = true;
        }

        if need_close {
            self.close_device_conn(&id);
            changed = true;
        } else if need_prepare {
            self.prepare_device_connection(&id);
            changed = true;
        } else if missing {
            self.upsert_device(id, name, is_enabled);
            changed = true;
        }

        if changed {
            self.publish_snapshot();
        }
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

        if let Err(e) =
            set_radio_visibility(Some(true), if auto_discover { Some(true) } else { None })
        {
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
                self.start_async_connect(target_id, false, 1, None);
            }
        }

        Ok(dto)
    }

    fn handle_deactivate(&mut self) -> BluetoothSinkStatusDto {
        self.active = false;
        self.last_error = None;
        self.rebind_gen = self.rebind_gen.wrapping_add(1);
        self.stop_watcher();
        self.clear_all_connections();
        self.stop_discovery_if_managed();
        debug_log::info("bt", "已停用蓝牙虚拟耳机接收");
        self.publish_snapshot()
    }

    /// 发起异步连接：
    /// - 目标设备已有健康 `ready` 句柄且无需强重建时直接复用调用 `OpenAsync()`，避免 AVDTP 拆建撞车；
    /// - 需要重建或先释放其他连接时，关闭旧句柄并异步冷却 350ms 后再重建并打开。
    fn start_async_connect(
        &mut self,
        device_id: String,
        force_recreate: bool,
        retry_budget: u8,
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

        // 先断开其他已经打开的连接，避免双音源互相抢占
        let other_opened: Vec<String> = self
            .devices
            .iter()
            .filter(|(id, d)| *id != &device_id && (d.state == "connected" || d.state == "connecting"))
            .map(|(id, _)| id.clone())
            .collect();
        let closed_others = !other_opened.is_empty();
        for oid in other_opened {
            if let Some(d) = self.devices.get_mut(&oid) {
                d.connect_gen = d.connect_gen.wrapping_add(1);
            }
            if let Some(gen_after) = self.close_device_conn(&oid) {
                self.schedule_rearm(oid, gen_after);
            }
        }

        let (connect_gen, reusable_conn) = {
            let Some(dev) = self.devices.get_mut(&device_id) else {
                if let Some(r) = reply {
                    let _ = r.send(Err("目标设备已离线".to_string()));
                }
                return;
            };
            dev.connect_gen = dev.connect_gen.wrapping_add(1);
            let gen = dev.connect_gen;
            let can_reuse = !force_recreate
                && !closed_others
                && dev.state == "ready"
                && dev.conn.is_some();
            let conn_opt = if can_reuse { dev.conn.clone() } else { None };
            (gen, conn_opt)
        };

        if let Some(conn) = reusable_conn {
            if let Some(dev) = self.devices.get_mut(&device_id) {
                dev.state = "connecting".to_string();
                dev.last_error = None;
            }
            self.publish_snapshot();
            self.spawn_open_worker(device_id, connect_gen, retry_budget, conn, reply);
            return;
        }

        // 需要重建或刚断开其他流：彻底关闭旧句柄并冷却 350ms 后再执行重建与 OpenAsync
        self.close_device_conn(&device_id);
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.state = "connecting".to_string();
            dev.last_error = None;
        }
        self.publish_snapshot();

        let tx_delayed = self.tx.clone();
        std::thread::Builder::new()
            .name("submixr-bt-cooldown".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(RECREATE_CONNECT_COOLDOWN_MS));
                let _ = tx_delayed.send(BtCmd::ExecuteDelayedConnect {
                    device_id,
                    connect_gen,
                    retry_budget,
                    reply,
                });
            })
            .ok();
    }

    fn execute_delayed_connect(
        &mut self,
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        reply: Option<mpsc::Sender<Result<BluetoothSinkStatusDto, String>>>,
    ) {
        if !self.active {
            if let Some(r) = reply {
                let _ = r.send(Err("蓝牙接收器已停用，连接已取消".to_string()));
            }
            return;
        }
        let valid = self
            .devices
            .get(&device_id)
            .is_some_and(|d| d.connect_gen == connect_gen);
        if !valid {
            return;
        }

        self.prepare_device_connection(&device_id);

        let conn_or_done = {
            let Some(dev) = self.devices.get_mut(&device_id) else {
                if let Some(r) = reply {
                    let _ = r.send(Err("目标设备已离线".to_string()));
                }
                return;
            };
            if dev.state == "connected" {
                Ok(None)
            } else if let Some(conn) = dev.conn.clone() {
                dev.state = "connecting".to_string();
                dev.last_error = None;
                Ok(Some(conn))
            } else {
                Err(dev
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "蓝牙音频连接句柄不可用".to_string()))
            }
        };

        match conn_or_done {
            Ok(None) => {
                self.last_error = None;
                let dto = self.publish_snapshot();
                if let Some(r) = reply {
                    let _ = r.send(Ok(dto));
                }
            }
            Ok(Some(conn)) => {
                self.publish_snapshot();
                self.spawn_open_worker(device_id, connect_gen, retry_budget, conn, reply);
            }
            Err(msg) => {
                self.last_error = Some(msg.clone());
                self.publish_snapshot();
                if let Some(r) = reply {
                    let _ = r.send(Err(msg));
                }
            }
        }
    }

    fn spawn_open_worker(
        &self,
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        conn: AudioPlaybackConnection,
        reply: Option<mpsc::Sender<Result<BluetoothSinkStatusDto, String>>>,
    ) {
        let tx_done = self.tx.clone();
        std::thread::Builder::new()
            .name("submixr-bt-connect".into())
            .spawn(move || {
                let _mta = MtaGuard::enter();
                let (res, retryable) = match conn.OpenAsync().and_then(|op| op.get()) {
                    Ok(open_res) => {
                        let status = open_res
                            .Status()
                            .unwrap_or(AudioPlaybackConnectionOpenResultStatus::UnknownFailure);
                        if status == AudioPlaybackConnectionOpenResultStatus::Success {
                            (Ok(()), false)
                        } else {
                            let ext = open_res
                                .ExtendedError()
                                .map(|h| format!("0x{:08X}", h.0))
                                .unwrap_or_else(|_| "N/A".to_string());
                            let (reason, can_retry) = match status {
                                AudioPlaybackConnectionOpenResultStatus::RequestTimedOut => (
                                    "连接超时：请确认目标设备蓝牙已开启且位于电脑附近".to_string(),
                                    true,
                                ),
                                AudioPlaybackConnectionOpenResultStatus::DeniedBySystem => (
                                    "系统拒绝连接：请检查目标设备是否已完成蓝牙配对或被其他连接占用"
                                        .to_string(),
                                    false,
                                ),
                                _ => (
                                    format!("建立蓝牙音频连接失败（扩展错误 {ext}）"),
                                    true,
                                ),
                            };
                            (Err(reason), can_retry)
                        }
                    }
                    Err(e) => (Err(format!("发起蓝牙音频连接失败：{e}")), true),
                };
                let _ = tx_done.send(BtCmd::ConnectFinished {
                    device_id,
                    connect_gen,
                    retry_budget,
                    retryable,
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
                    let wait = deadline
                        .saturating_duration_since(now)
                        .min(Duration::from_secs(1));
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
                        let res =
                            rt.handle_activate(auto_discover, auto_reconnect, last_device_id);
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
                                    debug_log::info(
                                        "bt",
                                        format!("已开启限时蓝牙可发现模式（{secs}s）"),
                                    );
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
                        rt.start_async_connect(device_id, false, 1, Some(reply));
                    }
                    BtCmd::DisconnectDevice { device_id, reply } => {
                        if !rt.devices.contains_key(&device_id) {
                            let _ = reply.send(Err("未找到目标蓝牙设备".to_string()));
                        } else {
                            if let Some(dev) = rt.devices.get_mut(&device_id) {
                                dev.connect_gen = dev.connect_gen.wrapping_add(1);
                                dev.last_error = None;
                            }
                            if let Some(gen_after) = rt.close_device_conn(&device_id) {
                                if rt.active {
                                    rt.schedule_rearm(device_id.clone(), gen_after);
                                }
                            }
                            debug_log::info("bt", format!("已手动断开蓝牙设备连接：{device_id}"));
                            let _ = reply.send(Ok(rt.publish_snapshot()));
                        }
                    }
                    BtCmd::ReconnectActiveStream { reply } => {
                        let connected_id = rt
                            .devices
                            .values()
                            .find(|d| d.state == "connected")
                            .map(|d| d.id.clone());
                        match connected_id {
                            Some(id) => {
                                debug_log::info(
                                    "bt",
                                    format!("手动触发蓝牙音频通路热重连：{id}"),
                                );
                                rt.start_async_connect(id, true, 1, Some(reply));
                            }
                            None => {
                                let _ = reply.send(Err("当前没有已连接的蓝牙音源设备".to_string()));
                            }
                        }
                    }
                    BtCmd::DefaultOutputChanged => {
                        let has_connected = rt.devices.values().any(|d| d.state == "connected");
                        if rt.active && has_connected {
                            rt.rebind_gen = rt.rebind_gen.wrapping_add(1);
                            let gen = rt.rebind_gen;
                            let tx_rb = rt.tx.clone();
                            std::thread::Builder::new()
                                .name("submixr-bt-rebind".into())
                                .spawn(move || {
                                    std::thread::sleep(Duration::from_millis(
                                        DEFAULT_OUTPUT_REBIND_DEBOUNCE_MS,
                                    ));
                                    let _ = tx_rb.send(BtCmd::ExecuteDefaultOutputRebind {
                                        rebind_gen: gen,
                                    });
                                })
                                .ok();
                        }
                    }
                    BtCmd::ExecuteDefaultOutputRebind { rebind_gen } => {
                        if rt.active && rt.rebind_gen == rebind_gen {
                            if let Some(id) = rt
                                .devices
                                .values()
                                .find(|d| d.state == "connected")
                                .map(|d| d.id.clone())
                            {
                                debug_log::info(
                                    "bt",
                                    format!(
                                        "检测到系统默认播放设备切换，平滑热重连蓝牙音频流：{id}"
                                    ),
                                );
                                rt.start_async_connect(id, true, 1, None);
                            }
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
                    BtCmd::WatcherUpdated { id } => {
                        rt.handle_watcher_updated(id);
                    }
                    BtCmd::WatcherRemoved { id } => {
                        rt.close_device_conn(&id);
                        rt.devices.remove(&id);
                        rt.publish_snapshot();
                    }
                    BtCmd::ConnectionStateChanged {
                        device_id,
                        conn_gen,
                        opened,
                    } => {
                        let matches_gen = rt
                            .devices
                            .get(&device_id)
                            .is_some_and(|d| d.conn_gen == conn_gen);
                        if !matches_gen {
                            continue;
                        }
                        if opened {
                            let mut changed = false;
                            if let Some(dev) = rt.devices.get_mut(&device_id) {
                                if dev.state != "connected" {
                                    dev.state = "connected".to_string();
                                    dev.last_error = None;
                                    rt.last_device_id = device_id.clone();
                                    rt.bridge.on_stream_opened(&dev.id, &dev.name);
                                    changed = true;
                                }
                            }
                            if changed {
                                rt.publish_snapshot();
                            }
                        } else {
                            // `AudioPlaybackConnection` 一旦从 Opened 变为 Closed 即进入不可复用终态，
                            // 必须立即 Close 销毁句柄并在短暂冷却后重建全新监听实例。
                            let was_connected = rt
                                .devices
                                .get(&device_id)
                                .is_some_and(|d| d.state == "connected");
                            if was_connected {
                                debug_log::info(
                                    "bt",
                                    format!(
                                        "蓝牙音频连接已进入 Closed 终态，销毁旧句柄并准备重建监听：{device_id}"
                                    ),
                                );
                                if let Some(gen_after) = rt.close_device_conn(&device_id) {
                                    if rt.active {
                                        rt.schedule_rearm(device_id.clone(), gen_after);
                                    }
                                }
                                rt.publish_snapshot();
                            }
                        }
                    }
                    BtCmd::ReArmDevice {
                        device_id,
                        expected_conn_gen,
                    } => {
                        if !rt.active {
                            continue;
                        }
                        let should_arm = rt.devices.get(&device_id).is_some_and(|d| {
                            d.conn_gen == expected_conn_gen
                                && d.conn.is_none()
                                && d.is_enabled
                                && d.state != "connecting"
                        });
                        if should_arm {
                            rt.prepare_device_connection(&device_id);
                            rt.publish_snapshot();
                        }
                    }
                    BtCmd::ExecuteDelayedConnect {
                        device_id,
                        connect_gen,
                        retry_budget,
                        reply,
                    } => {
                        rt.execute_delayed_connect(device_id, connect_gen, retry_budget, reply);
                    }
                    BtCmd::ConnectFinished {
                        device_id,
                        connect_gen,
                        retry_budget,
                        retryable,
                        result,
                        reply,
                    } => {
                        let valid = rt
                            .devices
                            .get(&device_id)
                            .is_some_and(|d| d.connect_gen == connect_gen);
                        if !valid {
                            continue;
                        }
                        match result {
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
                                if retryable && retry_budget > 0 && rt.active {
                                    debug_log::warn(
                                        "bt",
                                        format!(
                                            "首次建立蓝牙音频流失败（{e}），{}ms 后重建句柄自动重试",
                                            RETRY_CONNECT_BACKOFF_MS
                                        ),
                                    );
                                    rt.close_device_conn(&device_id);
                                    if let Some(dev) = rt.devices.get_mut(&device_id) {
                                        dev.state = "connecting".to_string();
                                    }
                                    let tx_retry = rt.tx.clone();
                                    std::thread::Builder::new()
                                        .name("submixr-bt-retry".into())
                                        .spawn(move || {
                                            std::thread::sleep(Duration::from_millis(
                                                RETRY_CONNECT_BACKOFF_MS,
                                            ));
                                            let _ = tx_retry.send(BtCmd::ExecuteDelayedConnect {
                                                device_id,
                                                connect_gen,
                                                retry_budget: retry_budget - 1,
                                                reply,
                                            });
                                        })
                                        .ok();
                                    continue;
                                }

                                // 彻底失败时销毁可能已失效的连接句柄并冷却重建，防止僵尸态
                                let gen_after = rt.close_device_conn(&device_id);
                                if let Some(dev) = rt.devices.get_mut(&device_id) {
                                    dev.last_error = Some(e.clone());
                                }
                                if let Some(g) = gen_after {
                                    if rt.active {
                                        rt.schedule_rearm(device_id.clone(), g);
                                    }
                                }
                                rt.last_error = Some(e.clone());
                                rt.publish_snapshot();
                                if let Some(r) = reply {
                                    let _ = r.send(Err(e));
                                }
                            }
                        }
                    }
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
