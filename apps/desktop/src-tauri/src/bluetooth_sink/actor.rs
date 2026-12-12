//! 蓝牙音频接收专属后台 MTA 线程（`submixr-bt-sink`）。
//!
//! 严格遵循 WinRT/COM 线程隔离原则：所有 `DeviceWatcher`、`Radio` 与 `AudioPlaybackConnection`
//! 实例均在本 MTA 线程内部创建、监听与释放，不向主线程或其他非 MTA 线程暴露 COM 对象。
//!
//! 关键可靠性与轻量化设计：
//! 1. **统一单线程定时器调度**：所有冷却重装、延迟重连、连接超时、默认输出防抖重绑与故障自愈均由
//!    Actor 事件循环的 `rx.recv_timeout(next_deadline)` 统一调度，彻底零短命 `thread::spawn + sleep`；
//! 2. **非阻塞异步 `OpenAsync` + 原生取消**：通过 `SetCompleted` 回调接管结果，配合 12s 超时守卫与
//!    `IAsyncOperation::Cancel()`，超时/手动断开/停用立即释放句柄，永不卡死按钮或进程退出；
//! 3. **严密防击穿状态机**：冷却期内（`rearm_not_before`）拦截 `DeviceWatcher.Updated` 与重复枚举抢建句柄；
//!    对任何持有有效 `conn_gen` 的 `Closed` 终态均彻底清理并冷却重建，杜绝僵尸对象与假连接死锁；
//! 4. **无线电与监听器自愈**：订阅 `Radio::StateChanged` 与 `DeviceWatcher::Stopped`，蓝牙开关切换、
//!    适配器重启或系统休眠唤醒后自动清理失效句柄并恢复监听；
//! 5. **轻量快照缓存**：120s 可发现倒计时每秒仅用微秒级 Win32 校验真实可见性，不再每秒重跑 WinRT 探测。

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{IInspectable, HSTRING};
use windows::Devices::Bluetooth::BluetoothAdapter;
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationUpdate, DeviceWatcher, DeviceWatcherStatus,
};
use windows::Devices::Radios::Radio;
use windows::Foundation::TypedEventHandler;
use windows::Media::Audio::{
    AudioPlaybackConnection, AudioPlaybackConnectionOpenResult,
    AudioPlaybackConnectionOpenResultStatus, AudioPlaybackConnectionState,
};
use windows::Win32::Foundation::S_FALSE;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

use crate::debug_log;
use crate::runtime_util::lock_unpoison;
use crate::window::windows_build_number;

use super::bridge::{BluetoothAudioSinkBridge, SystemDefaultBridge};
use super::cod::read_cod_status;
use super::dto::{
    BluetoothAdapterInfoDto, BluetoothCodStatusDto, BluetoothSinkStatusDto,
    BluetoothSourceDeviceDto,
};
use super::radio::{
    probe_radio_snapshot, query_radio_visibility_flags, set_radio_visibility, MIN_A2DP_SINK_BUILD,
};

/// 默认限时蓝牙可发现窗口时长（秒）。
pub const DEFAULT_DISCOVERABLE_SECS: u32 = 120;
/// `Closed` 终态后重建健康监听句柄前的冷却时长（毫秒），避免 AVDTP 信道尚未释放。
const REARM_COOLDOWN_MS: u64 = 350;
/// 强重建连接（热重连/切设备）前释放旧链路的冷却时长（毫秒）。
const RECREATE_CONNECT_COOLDOWN_MS: u64 = 350;
/// `OpenAsync` 快速瞬态失败后自动退避重试间隔（毫秒）。
const RETRY_CONNECT_BACKOFF_MS: u64 = 500;
/// 单次 `OpenAsync` 超时上限（毫秒），超时后主动取消异步操作并复位状态。
const OPEN_CONNECT_TIMEOUT_MS: u64 = 12_000;
/// 允许自动退避重试的快速失败耗时阈值（超过此值视为慢失败/超时，不重复卡住用户）。
const FAST_FAILURE_RETRY_THRESHOLD_MS: u64 = 3_500;
/// 系统默认输出设备切换触发热重连的防抖时长（毫秒）。
const DEFAULT_OUTPUT_REBIND_DEBOUNCE_MS: u64 = 750;
/// 适配器恢复为 On 后等待蓝牙协议栈稳定的缓冲时长（毫秒）。
const RADIO_RECOVER_DELAY_MS: u64 = 700;
/// `DeviceWatcher` 意外停止后自动拉起的延迟时长（毫秒）。
const WATCHER_RESTART_DELAY_MS: u64 = 900;
/// 适配器/CoD 探测快照缓存有效期（秒）。
const ADAPTER_CACHE_TTL_SECS: u64 = 15;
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
    CancelConnect {
        device_id: String,
    },
    DisconnectDevice {
        device_id: String,
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    /// 手动刷新/热重连当前已连接的蓝牙音频流（治愈偶发首连无声或切输出失声）。
    ReconnectActiveStream {
        reply: mpsc::Sender<Result<BluetoothSinkStatusDto, String>>,
    },
    /// 系统默认播放设备发生真实切换，防抖后对活跃蓝牙流执行平滑重绑。
    DefaultOutputChanged,
    RadioStateChanged,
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
    WatcherStopped,
    ConnectionStateChanged {
        device_id: String,
        conn_gen: u64,
        opened: bool,
    },
    ConnectFinished {
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        retryable: bool,
        elapsed_ms: u64,
        result: Result<(), String>,
    },
    Shutdown {
        reply: mpsc::Sender<()>,
    },
}

/// Actor 内部集中定时器任务（完全取代短命 `thread::spawn + sleep`）。
enum BtTimerTask {
    ReArmDevice {
        device_id: String,
        expected_conn_gen: u64,
    },
    DelayedConnect {
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
    },
    ConnectTimeout {
        device_id: String,
        connect_gen: u64,
    },
    DefaultOutputRebind {
        rebind_gen: u64,
    },
    RadioRecover,
    WatcherRestart,
}

struct ManagedDevice {
    id: String,
    name: String,
    is_enabled: bool,
    state: String,
    last_error: Option<String>,
    conn: Option<AudioPlaybackConnection>,
    state_token: Option<i64>,
    /// 正在进行的异步 `OpenAsync` 句柄（用于超时或取消时立即 `Cancel()`）。
    pending_open: Option<IAsyncOperation<AudioPlaybackConnectionOpenResult>>,
    /// 当前正在等待本次连接结果的 Tauri 命令回复通道（过期或取代时显式关闭/报错）。
    pending_reply: Option<mpsc::Sender<Result<BluetoothSinkStatusDto, String>>>,
    /// 冷却截止时刻：在此之前禁止 `WatcherUpdated` / 刷新抢先调用 `prepare_device_connection`。
    rearm_not_before: Option<Instant>,
    /// 每次创建或销毁底层 `AudioPlaybackConnection` 时递增，用于过滤旧句柄延迟到达的 `StateChanged`。
    conn_gen: u64,
    /// 每次发起新连接/断开/取消/停用时递增，用于过滤已过期的异步 `OpenAsync` 结果。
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
    watcher_stopped_token: Option<i64>,
    radio_obj: Option<Radio>,
    radio_state_token: Option<i64>,
    rebind_gen: u64,
    rebind_pending: bool,
    cached_adapter: Option<BluetoothAdapterInfoDto>,
    cached_cod: Option<BluetoothCodStatusDto>,
    last_adapter_probe: Option<Instant>,
    timers: Vec<(Instant, BtTimerTask)>,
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
            watcher_stopped_token: None,
            radio_obj: None,
            radio_state_token: None,
            rebind_gen: 0,
            rebind_pending: false,
            cached_adapter: None,
            cached_cod: None,
            last_adapter_probe: None,
            timers: Vec::new(),
            devices: HashMap::new(),
        }
    }

    fn schedule_timer(&mut self, delay: Duration, task: BtTimerTask) {
        self.timers.push((Instant::now() + delay, task));
    }

    fn next_timer_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut earliest: Option<Instant> = self.timers.iter().map(|(at, _)| *at).min();
        if let Some(dl) = self.discoverable_deadline {
            let next_tick = if dl <= now {
                now
            } else {
                now + Duration::from_secs(1).min(dl.saturating_duration_since(now))
            };
            earliest = Some(match earliest {
                Some(e) => e.min(next_tick),
                None => next_tick,
            });
        }
        earliest.map(|at| at.saturating_duration_since(now))
    }

    fn drain_due_timers(&mut self) {
        let now = Instant::now();
        let mut due = Vec::new();
        let mut pending = Vec::with_capacity(self.timers.len());
        for item in self.timers.drain(..) {
            if item.0 <= now {
                due.push(item.1);
            } else {
                pending.push(item);
            }
        }
        self.timers = pending;

        for task in due {
            match task {
                BtTimerTask::ReArmDevice {
                    device_id,
                    expected_conn_gen,
                } => self.on_rearm_device(device_id, expected_conn_gen),
                BtTimerTask::DelayedConnect {
                    device_id,
                    connect_gen,
                    retry_budget,
                } => self.execute_delayed_connect(device_id, connect_gen, retry_budget),
                BtTimerTask::ConnectTimeout {
                    device_id,
                    connect_gen,
                } => self.on_connect_timeout(device_id, connect_gen),
                BtTimerTask::DefaultOutputRebind { rebind_gen } => {
                    self.on_execute_default_output_rebind(rebind_gen)
                }
                BtTimerTask::RadioRecover => self.on_radio_recover(),
                BtTimerTask::WatcherRestart => self.on_watcher_restart(),
            }
        }
    }

    fn discoverable_remaining_secs(&self) -> u32 {
        self.discoverable_deadline
            .and_then(|dl| dl.checked_duration_since(Instant::now()))
            .map(|d| d.as_secs().min(u32::MAX as u64) as u32)
            .unwrap_or(0)
    }

    /// 刷新适配器与 CoD 缓存；若 `force == false` 且缓存仍在 TTL 内，仅用微秒级 Win32 更新可见性标志。
    fn refresh_adapter_and_cod(&mut self, force: bool) -> (BluetoothAdapterInfoDto, BluetoothCodStatusDto) {
        let remaining = self.discoverable_remaining_secs();
        let cache_fresh = !force
            && self
                .last_adapter_probe
                .is_some_and(|t| t.elapsed() < Duration::from_secs(ADAPTER_CACHE_TTL_SECS));

        if cache_fresh {
            if let (Some(mut adapter), Some(cod)) =
                (self.cached_adapter.clone(), self.cached_cod.clone())
            {
                let (connectable, discoverable) = query_radio_visibility_flags();
                adapter.connectable = connectable;
                adapter.discoverable = discoverable;
                if !discoverable && self.discoverable_deadline.is_some() {
                    // 外部（如关闭 Windows 蓝牙设置页）已提前结束系统可发现模式，立即同步清零倒计时
                    self.discoverable_deadline = None;
                    self.managed_discovery = false;
                    adapter.discoverable_remaining_secs = 0;
                } else {
                    adapter.discoverable_remaining_secs = if discoverable { remaining } else { 0 };
                }
                self.cached_adapter = Some(adapter.clone());
                return (adapter, cod);
            }
        }

        let (adapter, live_cod) = probe_radio_snapshot(self.os_build, remaining);
        if !adapter.discoverable && self.discoverable_deadline.is_some() {
            self.discoverable_deadline = None;
            self.managed_discovery = false;
        }
        let cod = read_cod_status(live_cod);
        self.cached_adapter = Some(adapter.clone());
        self.cached_cod = Some(cod.clone());
        self.last_adapter_probe = Some(Instant::now());
        (adapter, cod)
    }

    fn build_snapshot(&mut self, force_probe_adapter: bool) -> BluetoothSinkStatusDto {
        let (adapter, cod) = self.refresh_adapter_and_cod(force_probe_adapter);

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
            || matches!(
                adapter.radio_state.as_str(),
                "off" | "disabled" | "unavailable"
            ) {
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

    fn publish_snapshot(&mut self, force_probe_adapter: bool) -> BluetoothSinkStatusDto {
        let dto = self.build_snapshot(force_probe_adapter);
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

    /// 订阅默认蓝牙无线电的 `StateChanged` 事件，实现外部开关蓝牙/适配器重启后的自动自愈。
    fn ensure_radio_watcher(&mut self) {
        if self.radio_obj.is_some() {
            return;
        }
        let Ok(adapter) = BluetoothAdapter::GetDefaultAsync().and_then(|op| op.get()) else {
            return;
        };
        let Ok(radio) = adapter.GetRadioAsync().and_then(|op| op.get()) else {
            return;
        };
        let tx_ev = self.tx.clone();
        if let Ok(tok) = radio.StateChanged(&TypedEventHandler::<Radio, IInspectable>::new(
            move |_, _| {
                let _ = tx_ev.send(BtCmd::RadioStateChanged);
                Ok(())
            },
        )) {
            self.radio_obj = Some(radio);
            self.radio_state_token = Some(tok);
        }
    }

    fn stop_radio_watcher(&mut self) {
        if let Some(radio) = self.radio_obj.take() {
            if let Some(tok) = self.radio_state_token.take() {
                let _ = radio.RemoveStateChanged(tok);
            }
        } else {
            self.radio_state_token = None;
        }
    }

    fn fail_pending_reply(
        dev: &mut ManagedDevice,
        reason: &str,
    ) {
        if let Some(r) = dev.pending_reply.take() {
            let _ = r.send(Err(reason.to_string()));
        }
    }

    /// 取消设备当前在途 `OpenAsync` 句柄（如有）。
    fn cancel_pending_open(dev: &mut ManagedDevice) {
        if let Some(op) = dev.pending_open.take() {
            let _ = op.Cancel();
        }
    }

    /// 彻底注销事件并关闭销毁单个设备的 `AudioPlaybackConnection`，递增 `conn_gen` 防止陈旧回调干扰。
    /// 若 `invalidate_connect` 为 true，同时推进 `connect_gen`、取消在途 `OpenAsync` 并安全回绝旧回复通道。
    fn close_device_conn(
        &mut self,
        id: &str,
        invalidate_connect: bool,
        cancel_reason: Option<&str>,
    ) -> Option<u64> {
        let dev = self.devices.get_mut(id)?;
        dev.conn_gen = dev.conn_gen.wrapping_add(1);
        let gen_after = dev.conn_gen;
        if invalidate_connect {
            dev.connect_gen = dev.connect_gen.wrapping_add(1);
            Self::cancel_pending_open(dev);
            if let Some(reason) = cancel_reason {
                Self::fail_pending_reply(dev, reason);
            }
        }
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

    fn clear_all_connections(&mut self, cancel_reason: &str) {
        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            if let Some(dev) = self.devices.get_mut(&id) {
                dev.rearm_not_before = None;
            }
            self.close_device_conn(&id, true, Some(cancel_reason));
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
            if let Some(tok) = self.watcher_stopped_token.take() {
                let _ = w.RemoveStopped(tok);
            }
            let _ = w.Stop();
        } else {
            self.watcher_added_token = None;
            self.watcher_updated_token = None;
            self.watcher_removed_token = None;
            self.watcher_stopped_token = None;
        }
    }

    fn schedule_rearm(&mut self, device_id: String, expected_conn_gen: u64) {
        let cooldown = Duration::from_millis(REARM_COOLDOWN_MS);
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.rearm_not_before = Some(Instant::now() + cooldown);
        }
        self.schedule_timer(
            cooldown,
            BtTimerTask::ReArmDevice {
                device_id,
                expected_conn_gen,
            },
        );
    }

    fn is_in_cooldown(dev: &ManagedDevice) -> bool {
        dev.rearm_not_before
            .is_some_and(|until| Instant::now() < until)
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
            self.close_device_conn(&id, true, Some("蓝牙设备已从系统中移除"));
            self.devices.remove(&id);
        }
        Ok(())
    }

    /// 返回设备元数据或连接状态是否发生变化，便于去重冗余快照广播。
    fn upsert_device(&mut self, id: String, name: String, is_enabled: bool) -> bool {
        let mut changed = false;
        let (skip_prepare, need_close) = if let Some(dev) = self.devices.get_mut(&id) {
            if dev.name != name {
                dev.name = name;
                changed = true;
            }
            if dev.is_enabled != is_enabled {
                dev.is_enabled = is_enabled;
                changed = true;
            }
            let in_progress = dev.state == "connecting" || Self::is_in_cooldown(dev);
            (in_progress || dev.conn.is_some(), !is_enabled && dev.conn.is_some())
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
                    pending_open: None,
                    pending_reply: None,
                    rearm_not_before: None,
                    conn_gen: 0,
                    connect_gen: 0,
                },
            );
            changed = true;
            (false, false)
        };

        if self.active {
            if need_close {
                self.close_device_conn(&id, true, Some("设备已禁用"));
                changed = true;
            } else if is_enabled && !skip_prepare {
                self.prepare_device_connection(&id);
                changed = true;
            }
        }
        changed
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
            dev.rearm_not_before = None;
            dev.last_error = None;
            dev.state = if opened_now {
                self.last_device_id = dev.id.clone();
                self.bridge.on_stream_opened(&dev.id, &dev.name);
                "connected".to_string()
            } else {
                "ready".to_string()
            };
        }

        if opened_now {
            self.enforce_single_connected_device(id);
        }
    }

    /// 单音源互斥保障：当某设备进入 `connected` 后，关闭其他误处于 `connected`/`connecting` 的设备并冷却重装。
    fn enforce_single_connected_device(&mut self, active_id: &str) {
        let others: Vec<String> = self
            .devices
            .iter()
            .filter(|(id, d)| {
                id.as_str() != active_id && (d.state == "connected" || d.state == "connecting")
            })
            .map(|(id, _)| id.clone())
            .collect();
        for oid in others {
            if let Some(gen_after) =
                self.close_device_conn(&oid, true, Some("另一台蓝牙设备已连入，当前连接已切换"))
            {
                if self.active {
                    self.schedule_rearm(oid, gen_after);
                }
            }
        }
    }

    fn is_watcher_running(&self) -> bool {
        self.watcher.as_ref().is_some_and(|w| {
            matches!(
                w.Status(),
                Ok(DeviceWatcherStatus::Started | DeviceWatcherStatus::EnumerationCompleted)
            )
        })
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

        let tx_stop = self.tx.clone();
        if let Ok(tok) = watcher.Stopped(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(
            move |_, _| {
                let _ = tx_stop.send(BtCmd::WatcherStopped);
                Ok(())
            },
        )) {
            self.watcher_stopped_token = Some(tok);
        }

        watcher
            .Start()
            .map_err(|e| format!("启动蓝牙设备监听器失败：{e}"))?;
        self.watcher = Some(watcher);
        Ok(())
    }

    /// 针对单个设备处理 `WatcherUpdated`：增量属性刷新 + 严格遵守冷却窗口，绝不抢建撞车。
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
        let mut need_rearm_after_close = false;
        let mut need_prepare = false;
        let mut became_connected = false;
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
                    match conn.State() {
                        Ok(AudioPlaybackConnectionState::Opened) => {
                            if dev.state != "connected" {
                                dev.state = "connected".to_string();
                                dev.last_error = None;
                                self.last_device_id = id.clone();
                                self.bridge.on_stream_opened(&dev.id, &dev.name);
                                became_connected = true;
                                changed = true;
                            }
                        }
                        Ok(AudioPlaybackConnectionState::Closed) => {
                            // 反向校验：若状态仍显示 connected 但底层句柄已 Closed，主动回收并冷却重装
                            if dev.state == "connected" {
                                need_close = true;
                                need_rearm_after_close = true;
                            }
                        }
                        _ => {}
                    }
                } else if dev.state != "connecting" && !Self::is_in_cooldown(dev) {
                    need_prepare = true;
                }
            }
        } else {
            missing = true;
        }

        if became_connected {
            self.enforce_single_connected_device(&id);
        }

        if need_close {
            if let Some(gen_after) = self.close_device_conn(&id, true, Some("蓝牙设备已断开或禁用")) {
                if need_rearm_after_close && self.active {
                    self.schedule_rearm(id.clone(), gen_after);
                }
            }
            changed = true;
        } else if need_prepare {
            self.prepare_device_connection(&id);
            changed = true;
        } else if missing {
            changed |= self.upsert_device(id, name, is_enabled);
        }

        if changed {
            self.publish_snapshot(false);
        }
    }

    fn handle_radio_state_changed(&mut self) {
        let (adapter, _) = self.refresh_adapter_and_cod(true);
        let state = adapter.radio_state.as_str();
        if matches!(state, "off" | "disabled" | "unavailable") {
            if self.watcher.is_some() || self.devices.values().any(|d| d.conn.is_some()) {
                debug_log::warn(
                    "bt",
                    format!("检测到本机蓝牙无线电离线（state={state}），清理失效连接句柄并暂停监听"),
                );
                self.stop_watcher();
                self.clear_all_connections("本机蓝牙已关闭或不可用");
                self.stop_discovery_if_managed();
            }
            self.publish_snapshot(false);
        } else if state == "on" && self.active {
            debug_log::info("bt", "检测到本机蓝牙无线电恢复开启，准备重建设备监听");
            self.schedule_timer(
                Duration::from_millis(RADIO_RECOVER_DELAY_MS),
                BtTimerTask::RadioRecover,
            );
        } else {
            self.publish_snapshot(false);
        }
    }

    fn on_radio_recover(&mut self) {
        if !self.active {
            return;
        }
        let (adapter, _) = self.refresh_adapter_and_cod(true);
        if adapter.radio_state != "on" {
            self.publish_snapshot(false);
            return;
        }
        self.clear_all_connections("蓝牙适配器已重启，正在重建监听");
        if let Err(e) = self.enumerate_existing_a2dp_sources() {
            debug_log::warn("bt", format!("蓝牙恢复后枚举音频源失败：{e}"));
        }
        if let Err(e) = self.start_watcher() {
            debug_log::warn("bt", format!("蓝牙恢复后重启设备监听失败：{e}"));
        }
        self.publish_snapshot(false);
    }

    fn on_watcher_restart(&mut self) {
        if !self.active || self.is_watcher_running() {
            return;
        }
        let (adapter, _) = self.refresh_adapter_and_cod(true);
        if adapter.radio_state != "on" {
            return;
        }
        debug_log::info("bt", "蓝牙 DeviceWatcher 已停止，正在自动重建监听");
        let _ = self.enumerate_existing_a2dp_sources();
        if let Err(e) = self.start_watcher() {
            debug_log::warn("bt", format!("自动重启蓝牙 DeviceWatcher 失败：{e}"));
        }
        self.publish_snapshot(false);
    }

    fn handle_refresh(&mut self) -> BluetoothSinkStatusDto {
        self.stop_radio_watcher();
        self.ensure_radio_watcher();

        if self.active {
            // 校验已有句柄健康度，清理掉任何因休眠/外部变更导致的僵尸句柄
            let stale_ids: Vec<String> = self
                .devices
                .iter()
                .filter_map(|(id, dev)| {
                    if let Some(conn) = dev.conn.as_ref() {
                        match conn.State() {
                            Ok(AudioPlaybackConnectionState::Opened) => None,
                            Ok(AudioPlaybackConnectionState::Closed) => {
                                if dev.state == "connected" || dev.state == "error" {
                                    Some(id.clone())
                                } else {
                                    None
                                }
                            }
                            Err(_) => Some(id.clone()),
                            _ => None,
                        }
                    } else {
                        None
                    }
                })
                .collect();
            for id in stale_ids {
                self.close_device_conn(&id, true, Some("检测到蓝牙连接句柄失效，正在刷新重建"));
            }
        }

        if let Err(e) = self.enumerate_existing_a2dp_sources() {
            self.last_error = Some(e);
        } else {
            self.last_error = None;
        }

        if self.active && !self.is_watcher_running() {
            let _ = self.start_watcher();
        }
        self.publish_snapshot(true)
    }

    fn handle_activate(
        &mut self,
        auto_discover: bool,
        auto_reconnect: bool,
        last_device_id: String,
    ) -> Result<BluetoothSinkStatusDto, String> {
        self.auto_reconnect = auto_reconnect;
        if !last_device_id.is_empty() {
            self.last_device_id = last_device_id;
        }
        self.last_error = None;
        self.rebind_pending = false;

        self.stop_radio_watcher();
        self.ensure_radio_watcher();

        let (adapter, _) = self.refresh_adapter_and_cod(true);
        if !adapter.os_supported {
            let msg = adapter.adapter_error.unwrap_or_else(|| {
                format!("当前系统不支持原生蓝牙音频接收（需 Build >= {MIN_A2DP_SINK_BUILD}）")
            });
            self.last_error = Some(msg.clone());
            self.publish_snapshot(false);
            return Err(msg);
        }
        if !adapter.has_adapter || !adapter.classic_supported {
            let msg = adapter
                .adapter_error
                .unwrap_or_else(|| "未检测到支持经典蓝牙音频的硬件适配器".to_string());
            self.last_error = Some(msg.clone());
            self.publish_snapshot(false);
            return Err(msg);
        }
        if matches!(
            adapter.radio_state.as_str(),
            "off" | "disabled" | "unavailable"
        ) {
            let msg = "本机蓝牙处于关闭或不可用状态，请先在 Windows 设置中打开蓝牙开关".to_string();
            self.last_error = Some(msg.clone());
            self.publish_snapshot(false);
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
            self.publish_snapshot(true);
            return Err(e);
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

        // 先发起自动重连再返回最新快照，避免返回旧快照把刚进入 connecting 的状态覆盖回 listening
        if self.auto_reconnect && !self.last_device_id.is_empty() {
            let target_id = self.last_device_id.clone();
            let can_auto_connect = self
                .devices
                .get(&target_id)
                .is_some_and(|d| d.is_enabled && d.state != "connected");
            if can_auto_connect {
                debug_log::info("bt", format!("尝试自动重连上次设备：{target_id}"));
                self.start_async_connect(target_id, false, 1, None);
                return Ok(self.snapshot());
            }
        }

        Ok(self.publish_snapshot(true))
    }

    fn snapshot(&self) -> BluetoothSinkStatusDto {
        lock_unpoison(&self.snapshot).clone()
    }

    fn handle_deactivate(&mut self) -> BluetoothSinkStatusDto {
        self.active = false;
        self.last_error = None;
        self.rebind_gen = self.rebind_gen.wrapping_add(1);
        self.rebind_pending = false;
        self.timers.clear();
        self.stop_watcher();
        self.clear_all_connections("蓝牙接收器已停用");
        self.stop_discovery_if_managed();
        debug_log::info("bt", "已停用蓝牙虚拟耳机接收");
        self.publish_snapshot(true)
    }

    /// 发起非阻塞异步连接（使用 `IAsyncOperation::SetCompleted` + 集中超时守卫）。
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
        match self.devices.get(&device_id) {
            None => {
                if let Some(r) = reply {
                    let _ = r.send(Err("未在已配对列表中找到该蓝牙设备".to_string()));
                }
                return;
            }
            Some(d) if !d.is_enabled => {
                if let Some(r) = reply {
                    let _ = r.send(Err("该蓝牙设备当前在系统中处于禁用状态".to_string()));
                }
                return;
            }
            _ => {}
        }

        // 先断开其他已经打开或正在连接的设备，避免双音源互相抢占
        let other_opened: Vec<String> = self
            .devices
            .iter()
            .filter(|(id, d)| {
                *id != &device_id && (d.state == "connected" || d.state == "connecting")
            })
            .map(|(id, _)| id.clone())
            .collect();
        let closed_others = !other_opened.is_empty();
        for oid in other_opened {
            if let Some(gen_after) =
                self.close_device_conn(&oid, true, Some("已切换连接至其他蓝牙设备"))
            {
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
            Self::cancel_pending_open(dev);
            Self::fail_pending_reply(dev, "连接请求已被新的连接操作取代");
            dev.connect_gen = dev.connect_gen.wrapping_add(1);
            dev.pending_reply = reply;
            let gen = dev.connect_gen;
            let can_reuse = !force_recreate
                && !closed_others
                && dev.state == "ready"
                && !Self::is_in_cooldown(dev)
                && dev.conn.as_ref().is_some_and(|c| c.State().is_ok());
            let conn_opt = if can_reuse { dev.conn.clone() } else { None };
            (gen, conn_opt)
        };

        if let Some(conn) = reusable_conn {
            if let Some(dev) = self.devices.get_mut(&device_id) {
                dev.state = "connecting".to_string();
                dev.last_error = None;
            }
            self.publish_snapshot(false);
            self.begin_open_async(device_id, connect_gen, retry_budget, conn);
            return;
        }

        // 需要重建或刚断开其他流：彻底关闭旧句柄并冷却 350ms 后由集中定时器重建并打开
        self.close_device_conn(&device_id, false, None);
        let cooldown = Duration::from_millis(RECREATE_CONNECT_COOLDOWN_MS);
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.state = "connecting".to_string();
            dev.last_error = None;
            dev.rearm_not_before = Some(Instant::now() + cooldown);
        }
        self.publish_snapshot(false);
        self.schedule_timer(
            cooldown,
            BtTimerTask::DelayedConnect {
                device_id,
                connect_gen,
                retry_budget,
            },
        );
    }

    fn execute_delayed_connect(&mut self, device_id: String, connect_gen: u64, retry_budget: u8) {
        if !self.active {
            if let Some(dev) = self.devices.get_mut(&device_id) {
                Self::fail_pending_reply(dev, "蓝牙接收器已停用，连接已取消");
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
                return;
            };
            if dev.state == "connected" && dev.conn.is_some() {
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
                let dto = self.publish_snapshot(false);
                if let Some(dev) = self.devices.get_mut(&device_id) {
                    if let Some(r) = dev.pending_reply.take() {
                        let _ = r.send(Ok(dto));
                    }
                }
                self.maybe_flush_pending_rebind();
            }
            Ok(Some(conn)) => {
                self.publish_snapshot(false);
                self.begin_open_async(device_id, connect_gen, retry_budget, conn);
            }
            Err(msg) => {
                self.last_error = Some(msg.clone());
                let dto_reply = self
                    .devices
                    .get_mut(&device_id)
                    .and_then(|d| d.pending_reply.take());
                self.publish_snapshot(false);
                if let Some(r) = dto_reply {
                    let _ = r.send(Err(msg));
                }
            }
        }
    }

    /// 非阻塞发起 WinRT `OpenAsync()`，通过 `SetCompleted` 回调回传结果，并挂接 12s 集中超时守卫。
    fn begin_open_async(
        &mut self,
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        conn: AudioPlaybackConnection,
    ) {
        let started_at = Instant::now();
        let op = match conn.OpenAsync() {
            Ok(o) => o,
            Err(e) => {
                let _ = self.tx.send(BtCmd::ConnectFinished {
                    device_id,
                    connect_gen,
                    retry_budget,
                    retryable: true,
                    elapsed_ms: 0,
                    result: Err(format!("发起蓝牙音频连接失败：{e}")),
                });
                return;
            }
        };

        let tx_done = self.tx.clone();
        let dev_id_cb = device_id.clone();
        let set_res = op.SetCompleted(&AsyncOperationCompletedHandler::<
            AudioPlaybackConnectionOpenResult,
        >::new(
            move |async_op, status| {
                let elapsed_ms = started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
                let (result, retryable) = match status {
                    AsyncStatus::Canceled => (Err("蓝牙音频连接已取消".to_string()), false),
                    AsyncStatus::Completed => match async_op.as_ref().and_then(|o| o.GetResults().ok()) {
                        Some(open_res) => {
                            let st = open_res
                                .Status()
                                .unwrap_or(AudioPlaybackConnectionOpenResultStatus::UnknownFailure);
                            if st == AudioPlaybackConnectionOpenResultStatus::Success {
                                (Ok(()), false)
                            } else {
                                let ext = open_res
                                    .ExtendedError()
                                    .map(|h| format!("0x{:08X}", h.0))
                                    .unwrap_or_else(|_| "N/A".to_string());
                                match st {
                                    AudioPlaybackConnectionOpenResultStatus::RequestTimedOut => (
                                        Err("连接超时：请确认目标设备蓝牙已开启且位于电脑附近"
                                            .to_string()),
                                        false,
                                    ),
                                    AudioPlaybackConnectionOpenResultStatus::DeniedBySystem => (
                                        Err("系统拒绝连接：请检查目标设备是否已完成蓝牙配对或被其他连接占用"
                                            .to_string()),
                                        false,
                                    ),
                                    _ => (
                                        Err(format!("建立蓝牙音频连接失败（扩展错误 {ext}）")),
                                        true,
                                    ),
                                }
                            }
                        }
                        None => (Err("读取蓝牙连接结果失败".to_string()), true),
                    },
                    _ => (Err("蓝牙连接异步调用异常中断".to_string()), true),
                };
                let _ = tx_done.send(BtCmd::ConnectFinished {
                    device_id: dev_id_cb.clone(),
                    connect_gen,
                    retry_budget,
                    retryable,
                    elapsed_ms,
                    result,
                });
                Ok(())
            },
        ));

        if let Err(e) = set_res {
            let _ = op.Cancel();
            let _ = self.tx.send(BtCmd::ConnectFinished {
                device_id,
                connect_gen,
                retry_budget,
                retryable: false,
                elapsed_ms: 0,
                result: Err(format!("注册蓝牙连接完成回调失败：{e}")),
            });
            return;
        }

        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.pending_open = Some(op);
        }
        self.schedule_timer(
            Duration::from_millis(OPEN_CONNECT_TIMEOUT_MS),
            BtTimerTask::ConnectTimeout {
                device_id,
                connect_gen,
            },
        );
    }

    fn on_connect_timeout(&mut self, device_id: String, connect_gen: u64) {
        let is_current = self
            .devices
            .get(&device_id)
            .is_some_and(|d| d.connect_gen == connect_gen && d.state == "connecting");
        if !is_current {
            return;
        }
        debug_log::warn(
            "bt",
            format!("蓝牙连接超过 {}ms 未完成，主动取消并回收句柄：{device_id}", OPEN_CONNECT_TIMEOUT_MS),
        );
        let msg = "连接超时：请确认目标设备蓝牙已开启、已解锁屏幕并靠近电脑".to_string();
        if let Some(gen_after) = self.close_device_conn(&device_id, true, Some(&msg)) {
            if let Some(dev) = self.devices.get_mut(&device_id) {
                dev.last_error = Some(msg.clone());
            }
            if self.active {
                self.schedule_rearm(device_id, gen_after);
            }
        }
        self.last_error = Some(msg);
        self.publish_snapshot(false);
    }

    fn handle_cancel_connect(&mut self, device_id: &str) {
        let is_connecting = self
            .devices
            .get(device_id)
            .is_some_and(|d| d.state == "connecting");
        if !is_connecting {
            return;
        }
        if let Some(gen_after) =
            self.close_device_conn(device_id, true, Some("已取消正在进行的蓝牙连接"))
        {
            if let Some(dev) = self.devices.get_mut(device_id) {
                dev.last_error = None;
            }
            if self.active {
                self.schedule_rearm(device_id.to_string(), gen_after);
            }
        }
        self.publish_snapshot(false);
    }

    fn on_rearm_device(&mut self, device_id: String, expected_conn_gen: u64) {
        if !self.active {
            return;
        }
        let should_arm = self.devices.get(&device_id).is_some_and(|d| {
            d.conn_gen == expected_conn_gen
                && d.conn.is_none()
                && d.is_enabled
                && d.state != "connecting"
        });
        if should_arm {
            if let Some(dev) = self.devices.get_mut(&device_id) {
                dev.rearm_not_before = None;
            }
            self.prepare_device_connection(&device_id);
            self.publish_snapshot(false);
        }
    }

    fn schedule_default_output_rebind(&mut self) {
        self.rebind_gen = self.rebind_gen.wrapping_add(1);
        let gen = self.rebind_gen;
        self.schedule_timer(
            Duration::from_millis(DEFAULT_OUTPUT_REBIND_DEBOUNCE_MS),
            BtTimerTask::DefaultOutputRebind { rebind_gen: gen },
        );
    }

    fn maybe_flush_pending_rebind(&mut self) {
        if self.rebind_pending && self.active {
            self.rebind_pending = false;
            if self.devices.values().any(|d| d.state == "connected") {
                self.schedule_default_output_rebind();
            }
        }
    }

    fn on_execute_default_output_rebind(&mut self, rebind_gen: u64) {
        if !self.active || self.rebind_gen != rebind_gen {
            return;
        }
        if let Some(id) = self
            .devices
            .values()
            .find(|d| d.state == "connected")
            .map(|d| d.id.clone())
        {
            debug_log::info(
                "bt",
                format!("检测到系统默认播放设备切换，平滑热重连蓝牙音频流：{id}"),
            );
            self.start_async_connect(id, true, 1, None);
        }
    }

    fn handle_connection_state_changed(&mut self, device_id: String, conn_gen: u64, opened: bool) {
        let matches_gen = self
            .devices
            .get(&device_id)
            .is_some_and(|d| d.conn_gen == conn_gen);
        if !matches_gen {
            return;
        }
        if opened {
            let mut changed = false;
            let mut reply_to_complete = None;
            if let Some(dev) = self.devices.get_mut(&device_id) {
                if dev.state != "connected" {
                    Self::cancel_pending_open(dev);
                    dev.state = "connected".to_string();
                    dev.last_error = None;
                    reply_to_complete = dev.pending_reply.take();
                    self.last_device_id = device_id.clone();
                    self.bridge.on_stream_opened(&dev.id, &dev.name);
                    changed = true;
                }
            }
            self.enforce_single_connected_device(&device_id);
            if changed {
                self.last_error = None;
                let dto = self.publish_snapshot(false);
                if let Some(r) = reply_to_complete {
                    let _ = r.send(Ok(dto));
                }
                self.maybe_flush_pending_rebind();
            }
        } else {
            // 任意持有该有效 conn_gen 的状态（包括 ready 与 connected）进入 Closed 终态后均不可复用，
            // 必须立即销毁句柄并冷却重建，防止僵尸句柄残留。
            let cur_state = self
                .devices
                .get(&device_id)
                .map(|d| d.state.clone())
                .unwrap_or_default();
            if cur_state == "connecting" {
                // 正在主动连接中由 ConnectFinished / 超时收尾，避免竞态重复清理
                return;
            }
            if cur_state == "connected" || cur_state == "ready" {
                debug_log::info(
                    "bt",
                    format!(
                        "蓝牙音频连接从 {cur_state} 进入 Closed 终态，销毁旧句柄并冷却重建监听：{device_id}"
                    ),
                );
                if let Some(gen_after) = self.close_device_conn(&device_id, true, Some("蓝牙音频连接已断开"))
                {
                    if self.active {
                        self.schedule_rearm(device_id, gen_after);
                    }
                }
                self.publish_snapshot(false);
            }
        }
    }

    fn handle_connect_finished(
        &mut self,
        device_id: String,
        connect_gen: u64,
        retry_budget: u8,
        retryable: bool,
        elapsed_ms: u64,
        result: Result<(), String>,
    ) {
        let valid = self
            .devices
            .get(&device_id)
            .is_some_and(|d| d.connect_gen == connect_gen);
        if !valid {
            return;
        }
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.pending_open = None;
        }

        // 双重核验底层真实句柄状态：防止 Closed 先到达摧毁了 conn 后伪造假 connected，
        // 也防止手机端已抢先连上时被迟到的 Err 误杀。
        let live_opened = self
            .devices
            .get(&device_id)
            .and_then(|d| d.conn.as_ref())
            .and_then(|c| c.State().ok())
            .is_some_and(|st| st == AudioPlaybackConnectionState::Opened);

        match result {
            Ok(()) if live_opened => {
                let mut reply = None;
                if let Some(dev) = self.devices.get_mut(&device_id) {
                    if dev.state != "connected" {
                        dev.state = "connected".to_string();
                        self.bridge.on_stream_opened(&dev.id, &dev.name);
                    }
                    dev.last_error = None;
                    reply = dev.pending_reply.take();
                    self.last_device_id = device_id.clone();
                }
                self.enforce_single_connected_device(&device_id);
                self.last_error = None;
                let dto = self.publish_snapshot(false);
                if let Some(r) = reply {
                    let _ = r.send(Ok(dto));
                }
                self.maybe_flush_pending_rebind();
            }
            Ok(()) => {
                // OpenAsync 报成功但句柄已销毁或未处于 Opened（瞬断竞态），绝不伪造 connected
                let msg = "蓝牙音频连接建立后立即中断，请重新尝试连接".to_string();
                let gen_after = self.close_device_conn(&device_id, true, Some(&msg));
                if let Some(dev) = self.devices.get_mut(&device_id) {
                    dev.last_error = Some(msg.clone());
                }
                if let Some(g) = gen_after {
                    if self.active {
                        self.schedule_rearm(device_id, g);
                    }
                }
                self.last_error = Some(msg);
                self.publish_snapshot(false);
            }
            Err(_) if live_opened => {
                // 手机端已主动建链成功，保留健康连接而非误杀
                let mut reply = None;
                if let Some(dev) = self.devices.get_mut(&device_id) {
                    dev.state = "connected".to_string();
                    dev.last_error = None;
                    reply = dev.pending_reply.take();
                    self.last_device_id = device_id.clone();
                }
                self.last_error = None;
                let dto = self.publish_snapshot(false);
                if let Some(r) = reply {
                    let _ = r.send(Ok(dto));
                }
                self.maybe_flush_pending_rebind();
            }
            Err(e) => {
                let allow_fast_retry = retryable
                    && retry_budget > 0
                    && self.active
                    && elapsed_ms <= FAST_FAILURE_RETRY_THRESHOLD_MS;
                if allow_fast_retry {
                    debug_log::warn(
                        "bt",
                        format!(
                            "首次建立蓝牙音频流快速失败（{e}，耗时 {elapsed_ms}ms），{}ms 后重建句柄自动重试",
                            RETRY_CONNECT_BACKOFF_MS
                        ),
                    );
                    self.close_device_conn(&device_id, false, None);
                    let backoff = Duration::from_millis(RETRY_CONNECT_BACKOFF_MS);
                    if let Some(dev) = self.devices.get_mut(&device_id) {
                        dev.state = "connecting".to_string();
                        dev.rearm_not_before = Some(Instant::now() + backoff);
                    }
                    self.schedule_timer(
                        backoff,
                        BtTimerTask::DelayedConnect {
                            device_id,
                            connect_gen,
                            retry_budget: retry_budget - 1,
                        },
                    );
                    return;
                }

                // 彻底失败时销毁失效连接句柄并冷却重建，防止僵尸态
                let gen_after = self.close_device_conn(&device_id, true, Some(&e));
                if let Some(dev) = self.devices.get_mut(&device_id) {
                    dev.last_error = Some(e.clone());
                }
                if let Some(g) = gen_after {
                    if self.active {
                        self.schedule_rearm(device_id, g);
                    }
                }
                self.last_error = Some(e);
                self.publish_snapshot(false);
            }
        }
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
            rt.ensure_radio_watcher();
            let _ = rt.enumerate_existing_a2dp_sources();
            let _ = rt.publish_snapshot(true);

            loop {
                rt.drain_due_timers();
                if let Some(dl) = rt.discoverable_deadline {
                    if Instant::now() >= dl {
                        rt.stop_discovery_if_managed();
                        rt.publish_snapshot(false);
                    }
                }

                let cmd = match rt.next_timer_wait() {
                    Some(wait) => match rx.recv_timeout(wait) {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let had_discovery = rt.discoverable_deadline.is_some();
                            rt.drain_due_timers();
                            if let Some(dl) = rt.discoverable_deadline {
                                if Instant::now() >= dl {
                                    rt.stop_discovery_if_managed();
                                }
                            }
                            if had_discovery {
                                // 倒计时轻量刷新：不重跑 WinRT 枚举，仅核查 Win32 可见性与更新剩余秒数
                                rt.publish_snapshot(false);
                            }
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    },
                    None => match rx.recv() {
                        Ok(c) => c,
                        Err(_) => break,
                    },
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
                        let dto = rt.handle_refresh();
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
                                    let _ = reply.send(Ok(rt.publish_snapshot(false)));
                                }
                                Err(e) => {
                                    rt.last_error = Some(e.clone());
                                    rt.publish_snapshot(false);
                                    let _ = reply.send(Err(e));
                                }
                            }
                        } else {
                            rt.stop_discovery_if_managed();
                            if let Err(e) = set_radio_visibility(None, Some(false)) {
                                debug_log::warn("bt", format!("关闭蓝牙可发现模式告警：{e}"));
                            }
                            let _ = reply.send(Ok(rt.publish_snapshot(false)));
                        }
                    }
                    BtCmd::SetPreferences {
                        auto_reconnect,
                        last_device_id,
                    } => {
                        rt.auto_reconnect = auto_reconnect;
                        if !last_device_id.is_empty() && rt.last_device_id.is_empty() {
                            rt.last_device_id = last_device_id;
                        }
                        rt.publish_snapshot(false);
                    }
                    BtCmd::ConnectDevice { device_id, reply } => {
                        rt.start_async_connect(device_id, false, 1, Some(reply));
                    }
                    BtCmd::CancelConnect { device_id } => {
                        rt.handle_cancel_connect(&device_id);
                    }
                    BtCmd::DisconnectDevice { device_id, reply } => {
                        if !rt.devices.contains_key(&device_id) {
                            let _ = reply.send(Err("未找到目标蓝牙设备".to_string()));
                        } else {
                            if let Some(dev) = rt.devices.get_mut(&device_id) {
                                dev.last_error = None;
                            }
                            if let Some(gen_after) =
                                rt.close_device_conn(&device_id, true, Some("已手动取消/断开连接"))
                            {
                                if rt.active {
                                    rt.schedule_rearm(device_id.clone(), gen_after);
                                }
                            }
                            debug_log::info("bt", format!("已手动断开/取消蓝牙设备连接：{device_id}"));
                            let _ = reply.send(Ok(rt.publish_snapshot(false)));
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
                        if !rt.active {
                            continue;
                        }
                        let has_connected = rt.devices.values().any(|d| d.state == "connected");
                        let has_connecting = rt.devices.values().any(|d| d.state == "connecting");
                        if has_connected {
                            rt.schedule_default_output_rebind();
                        } else if has_connecting {
                            // 正在建链过程中默认输出再次变化，记录待重绑标志避免丢事件
                            rt.rebind_pending = true;
                        }
                    }
                    BtCmd::RadioStateChanged => {
                        rt.handle_radio_state_changed();
                    }
                    BtCmd::WatcherAdded {
                        id,
                        name,
                        is_enabled,
                    } => {
                        if rt.upsert_device(id, name, is_enabled) {
                            rt.publish_snapshot(false);
                        }
                    }
                    BtCmd::WatcherUpdated { id } => {
                        rt.handle_watcher_updated(id);
                    }
                    BtCmd::WatcherRemoved { id } => {
                        rt.close_device_conn(&id, true, Some("蓝牙设备已移除"));
                        rt.devices.remove(&id);
                        rt.publish_snapshot(false);
                    }
                    BtCmd::WatcherStopped => {
                        if rt.active {
                            rt.schedule_timer(
                                Duration::from_millis(WATCHER_RESTART_DELAY_MS),
                                BtTimerTask::WatcherRestart,
                            );
                        }
                    }
                    BtCmd::ConnectionStateChanged {
                        device_id,
                        conn_gen,
                        opened,
                    } => {
                        rt.handle_connection_state_changed(device_id, conn_gen, opened);
                    }
                    BtCmd::ConnectFinished {
                        device_id,
                        connect_gen,
                        retry_budget,
                        retryable,
                        elapsed_ms,
                        result,
                    } => {
                        rt.handle_connect_finished(
                            device_id,
                            connect_gen,
                            retry_budget,
                            retryable,
                            elapsed_ms,
                            result,
                        );
                    }
                    BtCmd::Shutdown { reply } => {
                        rt.handle_deactivate();
                        rt.stop_radio_watcher();
                        let _ = reply.send(());
                        break;
                    }
                }
            }
        })
        .expect("启动 submixr-bt-sink 线程失败");

    (tx, handle)
}
