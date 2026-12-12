//! 蓝牙音频接收子系统线程安全门面 [`BluetoothSinkManager`]。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::debug_log;
use crate::runtime_util::lock_unpoison;

use super::actor::{spawn_actor, BtChangeListener, BtCmd, DEFAULT_DISCOVERABLE_SECS};
use super::cod::{apply_cod_preset, recover_bluetooth_adapter};
use super::dto::{BluetoothSinkStatusDto, CodProfilePreset};
use super::radio::{open_windows_about_settings, open_windows_bluetooth_settings};

/// 适配器重载/恢复后轮询等待蓝牙无线电就绪的最长时长（毫秒）。
const RADIO_READY_WAIT_MAX_MS: u64 = 6_000;
/// 适配器恢复轮询间隔（毫秒）。
const RADIO_READY_POLL_MS: u64 = 300;

/// 维护期 RAII 守卫：防止 CoD 重载 / 恢复适配器期间并发执行启停或连接命令。
struct MaintenanceGuard<'a>(&'a AtomicBool);

impl Drop for MaintenanceGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct BtActorHandle {
    tx: mpsc::Sender<BtCmd>,
    worker: JoinHandle<()>,
}

/// 跨线程安全的蓝牙音频接收管理句柄（挂载于 `AppState`，按需懒启动后台 WinRT 线程）。
pub struct BluetoothSinkManager {
    actor: Mutex<Option<BtActorHandle>>,
    snapshot: Arc<Mutex<BluetoothSinkStatusDto>>,
    listener: Arc<Mutex<Option<BtChangeListener>>>,
    maintenance_busy: AtomicBool,
    shutting_down: AtomicBool,
}

impl Default for BluetoothSinkManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BluetoothSinkManager {
    /// 构造蓝牙接收管理器句柄（延迟到首次实际访问时才启动后台线程与 WinRT 蓝牙栈，未开启实验功能零常驻开销）。
    #[must_use]
    pub fn new() -> Self {
        Self {
            actor: Mutex::new(None),
            snapshot: Arc::new(Mutex::new(BluetoothSinkStatusDto::default())),
            listener: Arc::new(Mutex::new(None)),
            maintenance_busy: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
        }
    }

    /// 懒启动蓝牙接收后台 Actor 并返回命令发送通道。
    fn ensure_started(&self) -> Result<mpsc::Sender<BtCmd>, String> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("蓝牙接收后台服务正在关闭".to_string());
        }
        let mut guard = lock_unpoison(&self.actor);
        if let Some(ref handle) = *guard {
            return Ok(handle.tx.clone());
        }
        let (tx, worker) = spawn_actor(Arc::clone(&self.snapshot), Arc::clone(&self.listener));
        let tx_clone = tx.clone();
        *guard = Some(BtActorHandle { tx, worker });
        Ok(tx_clone)
    }

    /// 仅在后台线程已启动时返回通道，避免未启用蓝牙实验功能时被被动事件意外唤醒。
    fn tx_if_started(&self) -> Option<mpsc::Sender<BtCmd>> {
        if self.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        lock_unpoison(&self.actor).as_ref().map(|h| h.tx.clone())
    }

    fn ensure_not_in_maintenance(&self) -> Result<(), String> {
        if self.maintenance_busy.load(Ordering::Acquire) {
            return Err("蓝牙适配器正在重载或恢复中，请稍候完成后再试".to_string());
        }
        Ok(())
    }

    fn try_begin_maintenance(&self) -> Result<MaintenanceGuard<'_>, String> {
        if self
            .maintenance_busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("已有蓝牙适配器重载或恢复任务正在进行，请稍候".to_string());
        }
        Ok(MaintenanceGuard(&self.maintenance_busy))
    }

    /// 轮询等待重载/恢复后的蓝牙无线电恢复到 `on` 状态（Windows 重建 bthserv + WinRT Radio 常需 1~4 秒）。
    fn wait_for_radio_ready(&self) -> BluetoothSinkStatusDto {
        let deadline = Instant::now() + Duration::from_millis(RADIO_READY_WAIT_MAX_MS);
        let mut latest = self.refresh();
        while latest.adapter.radio_state != "on" && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(RADIO_READY_POLL_MS));
            latest = self.refresh();
        }
        if latest.adapter.radio_state == "on" {
            // 刚恢复 on 后给 bthserv 极短稳定缓冲，避免 BluetoothEnableIncomingConnections 瞬态失败
            std::thread::sleep(Duration::from_millis(250));
        }
        latest
    }

    /// 绑定状态变更通知回调（用于推送 Tauri 事件与刷新托盘提示）。
    pub fn set_change_listener(&self, cb: BtChangeListener) {
        *lock_unpoison(&self.listener) = Some(cb);
    }

    /// 读取最近一次已发布的纯数据状态快照（无阻塞）。
    #[must_use]
    pub fn snapshot(&self) -> BluetoothSinkStatusDto {
        lock_unpoison(&self.snapshot).clone()
    }

    /// 显式刷新适配器、CoD 与已配对 A2DP 源设备快照。
    pub fn refresh(&self) -> BluetoothSinkStatusDto {
        let Ok(tx) = self.ensure_started() else {
            return self.snapshot();
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx.send(BtCmd::Refresh { reply: reply_tx }).is_ok() {
            if let Ok(dto) = reply_rx.recv_timeout(Duration::from_secs(6)) {
                return dto;
            }
        }
        self.snapshot()
    }

    /// 激活蓝牙音频接收服务。
    pub fn activate(
        &self,
        auto_discover: bool,
        auto_reconnect: bool,
        last_device_id: String,
    ) -> Result<BluetoothSinkStatusDto, String> {
        self.ensure_not_in_maintenance()?;
        let tx = self.ensure_started()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(BtCmd::Activate {
            auto_discover,
            auto_reconnect,
            last_device_id,
            reply: reply_tx,
        })
        .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "激活蓝牙接收器超时，请稍后重试".to_string())?
    }

    /// 停用蓝牙音频接收并释放全部活跃连接与限时发现状态。
    pub fn deactivate(&self) -> Result<BluetoothSinkStatusDto, String> {
        let Some(tx) = self.tx_if_started() else {
            return Ok(self.snapshot());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(BtCmd::Deactivate { reply: reply_tx })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(6))
            .map_err(|_| "停用蓝牙接收器超时".to_string())
    }

    /// 开关限时蓝牙可发现模式。
    pub fn set_discoverable(
        &self,
        enable: bool,
        duration_secs: Option<u32>,
    ) -> Result<BluetoothSinkStatusDto, String> {
        self.ensure_not_in_maintenance()?;
        let tx = self.ensure_started()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(BtCmd::SetDiscoverable {
            enable,
            duration_secs: duration_secs.unwrap_or(DEFAULT_DISCOVERABLE_SECS),
            reply: reply_tx,
        })
        .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(6))
            .map_err(|_| "设置蓝牙可发现状态超时".to_string())?
    }

    /// 同步运行期偏好策略。
    pub fn set_preferences(&self, auto_reconnect: bool, last_device_id: String) {
        if let Some(tx) = self.tx_if_started() {
            let _ = tx.send(BtCmd::SetPreferences {
                auto_reconnect,
                last_device_id,
            });
        }
    }

    /// 主动发起连接到指定已配对设备。
    pub fn connect_device(&self, device_id: &str) -> Result<BluetoothSinkStatusDto, String> {
        self.ensure_not_in_maintenance()?;
        let tx = self.ensure_started()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(BtCmd::ConnectDevice {
            device_id: device_id.to_string(),
            reply: reply_tx,
        })
        .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        match reply_rx.recv_timeout(Duration::from_secs(18)) {
            Ok(res) => res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // 超时后立即通知 Actor 取消在途连接并复位按钮状态，防止卡死
                let _ = tx.send(BtCmd::CancelConnect {
                    device_id: device_id.to_string(),
                });
                Err("连接远程蓝牙设备超时，已自动取消本次连接".to_string())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("连接请求已被新操作取消".to_string())
            }
        }
    }

    /// 断开指定远程设备的音频连接或取消正在进行的连接（保留监听状态）。
    pub fn disconnect_device(&self, device_id: &str) -> Result<BluetoothSinkStatusDto, String> {
        self.ensure_not_in_maintenance()?;
        let Some(tx) = self.tx_if_started() else {
            return Ok(self.snapshot());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(BtCmd::DisconnectDevice {
            device_id: device_id.to_string(),
            reply: reply_tx,
        })
        .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(6))
            .map_err(|_| "断开蓝牙设备超时".to_string())?
    }

    /// 手动刷新/热重连当前已连接的蓝牙音频流（用于治愈偶发无声或切换默认输出后的重新绑定）。
    pub fn reconnect_active_stream(&self) -> Result<BluetoothSinkStatusDto, String> {
        self.ensure_not_in_maintenance()?;
        let tx = self.ensure_started()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(BtCmd::ReconnectActiveStream { reply: reply_tx })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        match reply_rx.recv_timeout(Duration::from_secs(18)) {
            Ok(res) => res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err("刷新蓝牙音频通路等待超时，请确认设备在线后重试".to_string())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("蓝牙通路刷新已被新操作取代".to_string())
            }
        }
    }

    /// 通知蓝牙接收子系统：Windows 默认播放设备发生切换，若当前有活跃音频流则平滑防抖重绑。
    pub fn on_default_output_changed(&self) {
        if !self.maintenance_busy.load(Ordering::Acquire) {
            if let Some(tx) = self.tx_if_started() {
                let _ = tx.send(BtCmd::DefaultOutputChanged);
            }
        }
    }

    /// 写入（并可选立即重载适配器应用）蓝牙耳机 CoD 伪装预设，随后刷新快照。
    ///
    /// 当需要立即重载主控制器时，先平滑停用蓝牙接收释放 WinRT `DeviceWatcher`/连接句柄，
    /// 再执行注册表写入与 PnP 重载，最后轮询等待蓝牙无线电恢复就绪后自动重新激活监听。
    pub fn apply_cod_preset_with_prefs(
        &self,
        preset: CodProfilePreset,
        reload_adapter: bool,
        auto_reconnect: bool,
        last_device_id: String,
    ) -> Result<BluetoothSinkStatusDto, String> {
        let _guard = self.try_begin_maintenance()?;
        let was_active = self.snapshot().active;
        if reload_adapter && was_active {
            let _ = self.deactivate();
            std::thread::sleep(Duration::from_millis(350));
        }

        let res = apply_cod_preset(preset, reload_adapter);
        let refreshed = if reload_adapter {
            self.wait_for_radio_ready()
        } else {
            self.refresh()
        };

        if was_active && reload_adapter && refreshed.adapter.radio_state == "on" {
            if let Ok(tx) = self.ensure_started() {
                let (reply_tx, reply_rx) = mpsc::channel();
                if tx
                    .send(BtCmd::Activate {
                        auto_discover: false,
                        auto_reconnect,
                        last_device_id,
                        reply: reply_tx,
                    })
                    .is_ok()
                {
                    if let Err(e) = reply_rx.recv_timeout(Duration::from_secs(10)) {
                        debug_log::warn("bt", format!("重载后重新激活蓝牙接收等待异常：{e}"));
                    }
                }
            }
        }

        match res {
            Ok(()) => Ok(self.refresh()),
            Err(e) => Err(e),
        }
    }

    /// 强行恢复被禁用或异常态的主蓝牙控制器并重置为默认 CoD 类别。
    pub fn recover_adapter(
        &self,
        auto_reconnect: bool,
        last_device_id: String,
    ) -> Result<BluetoothSinkStatusDto, String> {
        let _guard = self.try_begin_maintenance()?;
        let was_active = self.snapshot().active;
        if was_active {
            let _ = self.deactivate();
            std::thread::sleep(Duration::from_millis(350));
        }
        let res = recover_bluetooth_adapter();
        let refreshed = self.wait_for_radio_ready();
        if was_active && refreshed.adapter.radio_state == "on" {
            if let Ok(tx) = self.ensure_started() {
                let (reply_tx, reply_rx) = mpsc::channel();
                if tx
                    .send(BtCmd::Activate {
                        auto_discover: false,
                        auto_reconnect,
                        last_device_id,
                        reply: reply_tx,
                    })
                    .is_ok()
                {
                    let _ = reply_rx.recv_timeout(Duration::from_secs(10));
                }
            }
        }
        match res {
            Ok(()) => Ok(self.refresh()),
            Err(e) => Err(e),
        }
    }

    /// 拉起 Windows 原生蓝牙配对设置页。
    pub fn open_system_settings(&self) -> Result<(), String> {
        open_windows_bluetooth_settings()
    }

    /// 拉起 Windows 原生“系统 -> 关于”设置页以便重命名计算机（蓝牙广播名）。
    pub fn open_about_settings(&self) -> Result<(), String> {
        open_windows_about_settings()
    }

    /// 进程退出时幂等关闭全部连接并回收后台线程（未启动则零开销直接返回，超时自动 detach 绝不卡死退出）。
    pub fn shutdown(&self) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(handle) = lock_unpoison(&self.actor).take() else {
            return;
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        let acked = handle.tx.send(BtCmd::Shutdown { reply: reply_tx }).is_ok()
            && reply_rx.recv_timeout(Duration::from_millis(2500)).is_ok();
        if acked {
            let _ = handle.worker.join();
        } else {
            debug_log::warn(
                "bt",
                "蓝牙后台线程在 2.5s 内未响应关机，已分离以避免阻塞程序退出",
            );
        }
    }
}

impl Drop for BluetoothSinkManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
