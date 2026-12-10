//! 蓝牙音频接收子系统线程安全门面 [`BluetoothSinkManager`]。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::runtime_util::lock_unpoison;

use super::actor::{spawn_actor, BtChangeListener, BtCmd, DEFAULT_DISCOVERABLE_SECS};
use super::cod::{apply_cod_preset, recover_bluetooth_adapter};
use super::dto::{BluetoothSinkStatusDto, CodProfilePreset};
use super::radio::{open_windows_about_settings, open_windows_bluetooth_settings};

/// 跨线程安全的蓝牙音频接收管理句柄（挂载于 `AppState`）。
pub struct BluetoothSinkManager {
    tx: mpsc::Sender<BtCmd>,
    snapshot: Arc<Mutex<BluetoothSinkStatusDto>>,
    listener: Arc<Mutex<Option<BtChangeListener>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    shutting_down: AtomicBool,
}

impl Default for BluetoothSinkManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BluetoothSinkManager {
    /// 启动蓝牙接收后台线程并构造管理器句柄。
    #[must_use]
    pub fn new() -> Self {
        let snapshot = Arc::new(Mutex::new(BluetoothSinkStatusDto::default()));
        let listener = Arc::new(Mutex::new(None));
        let (tx, handle) = spawn_actor(Arc::clone(&snapshot), Arc::clone(&listener));
        Self {
            tx,
            snapshot,
            listener,
            worker: Mutex::new(Some(handle)),
            shutting_down: AtomicBool::new(false),
        }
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
        let (reply_tx, reply_rx) = mpsc::channel();
        if self.tx.send(BtCmd::Refresh { reply: reply_tx }).is_ok() {
            if let Ok(dto) = reply_rx.recv_timeout(Duration::from_secs(5)) {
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
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(BtCmd::Activate {
                auto_discover,
                auto_reconnect,
                last_device_id,
                reply: reply_tx,
            })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| "激活蓝牙接收器超时".to_string())?
    }

    /// 停用蓝牙音频接收并释放全部活跃连接与限时发现状态。
    pub fn deactivate(&self) -> BluetoothSinkStatusDto {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self.tx.send(BtCmd::Deactivate { reply: reply_tx }).is_ok() {
            if let Ok(dto) = reply_rx.recv_timeout(Duration::from_secs(5)) {
                return dto;
            }
        }
        self.snapshot()
    }

    /// 开关限时蓝牙可发现模式。
    pub fn set_discoverable(
        &self,
        enable: bool,
        duration_secs: Option<u32>,
    ) -> Result<BluetoothSinkStatusDto, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(BtCmd::SetDiscoverable {
                enable,
                duration_secs: duration_secs.unwrap_or(DEFAULT_DISCOVERABLE_SECS),
                reply: reply_tx,
            })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "设置蓝牙可发现状态超时".to_string())?
    }

    /// 同步运行期偏好策略。
    pub fn set_preferences(&self, auto_reconnect: bool, last_device_id: String) {
        let _ = self.tx.send(BtCmd::SetPreferences {
            auto_reconnect,
            last_device_id,
        });
    }

    /// 主动发起连接到指定已配对设备。
    pub fn connect_device(&self, device_id: &str) -> Result<BluetoothSinkStatusDto, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(BtCmd::ConnectDevice {
                device_id: device_id.to_string(),
                reply: reply_tx,
            })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(20))
            .map_err(|_| "连接远程蓝牙设备等待超时".to_string())?
    }

    /// 断开指定远程设备的音频连接（保留监听状态）。
    pub fn disconnect_device(&self, device_id: &str) -> Result<BluetoothSinkStatusDto, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(BtCmd::DisconnectDevice {
                device_id: device_id.to_string(),
                reply: reply_tx,
            })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "断开蓝牙设备超时".to_string())?
    }

    /// 手动刷新/热重连当前已连接的蓝牙音频流（用于治愈偶发无声或切换默认输出后的重新绑定）。
    pub fn reconnect_active_stream(&self) -> Result<BluetoothSinkStatusDto, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(BtCmd::ReconnectActiveStream { reply: reply_tx })
            .map_err(|_| "蓝牙接收后台服务未运行".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(20))
            .map_err(|_| "刷新蓝牙音频通路等待超时".to_string())?
    }

    /// 通知蓝牙接收子系统：Windows 默认播放设备发生切换，若当前有活跃音频流则平滑防抖重绑。
    pub fn on_default_output_changed(&self) {
        let _ = self.tx.send(BtCmd::DefaultOutputChanged);
    }

    /// 写入（并可选立即重载适配器应用）蓝牙耳机 CoD 伪装预设，随后刷新快照。
    ///
    /// 当需要立即重载主控制器时，先平滑停用蓝牙接收释放 WinRT `DeviceWatcher`/连接句柄，
    /// 再执行注册表写入与 PnP 重载（若不兼容会自动回滚），最后视情况平滑恢复监听。
    pub fn apply_cod_preset_with_prefs(
        &self,
        preset: CodProfilePreset,
        reload_adapter: bool,
        auto_reconnect: bool,
        last_device_id: String,
    ) -> Result<BluetoothSinkStatusDto, String> {
        let was_active = self.snapshot().active;
        if reload_adapter && was_active {
            let _ = self.deactivate();
            std::thread::sleep(Duration::from_millis(450));
        }

        let res = apply_cod_preset(preset, reload_adapter);
        if reload_adapter {
            std::thread::sleep(Duration::from_millis(600));
        }

        let refreshed = self.refresh();
        if was_active && reload_adapter && refreshed.adapter.radio_state == "on" {
            let _ = self.activate(false, auto_reconnect, last_device_id);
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
        let was_active = self.snapshot().active;
        if was_active {
            let _ = self.deactivate();
            std::thread::sleep(Duration::from_millis(450));
        }
        let res = recover_bluetooth_adapter();
        std::thread::sleep(Duration::from_millis(600));
        let refreshed = self.refresh();
        if was_active && refreshed.adapter.radio_state == "on" {
            let _ = self.activate(false, auto_reconnect, last_device_id);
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

    /// 进程退出时幂等关闭全部连接并回收后台线程。
    pub fn shutdown(&self) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        if self.tx.send(BtCmd::Shutdown { reply: reply_tx }).is_ok() {
            let _ = reply_rx.recv_timeout(Duration::from_secs(3));
        }
        if let Some(handle) = lock_unpoison(&self.worker).take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BluetoothSinkManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
