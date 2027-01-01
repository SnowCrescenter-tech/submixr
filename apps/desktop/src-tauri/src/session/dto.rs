//! 会话子系统纯数据快照、线程命令与跨线程控制句柄（全部 `Send + Sync`，绝不含 COM 指针）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::runtime_util::lock_unpoison;

use super::proc_lookup::exe_name_from_pid;

/// 音量斜坡时长（消除爆音，15 ms）。
pub const RAMP_MS: u64 = 15;
/// 会话 Inactive 后的宽限期（15 秒，期间仍显示滑块）。
pub const INACTIVE_GRACE: Duration = Duration::from_secs(15);
/// 与前端可见电平条的取帧周期一致（50 ms / 20 Hz）。
pub const METER_TICK_MS: u64 = 50;

/// 电平消费方由宿主窗口确定，前端不能替其他窗口切换采样目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterWindow {
    Workspace,
    Popover,
}

impl MeterWindow {
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "workspace" => Some(Self::Workspace),
            "popover" => Some(Self::Popover),
            _ => None,
        }
    }
}

/// 会话活跃生命周期状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SessionState {
    /// 正在发声。
    Active,
    /// 静默但处于 15s 宽限期内。
    GracePeriod,
    /// 进程仍存活且音频会话仍存在（静音、暂停或已选输出设备待播放）。
    Inactive,
    /// 会话已过期或进程已退出，不再展示。
    Expired,
}

impl SessionState {
    /// 多媒体控制列表排序权重：正在发声靠前，宽限期次之，静音/待机随后。
    #[must_use]
    pub const fn sort_rank(self) -> u8 {
        match self {
            Self::Active => 0,
            Self::GracePeriod => 1,
            Self::Inactive => 2,
            Self::Expired => 3,
        }
    }
}

/// 同一 `.exe` 聚合后的一行应用会话状态。
#[derive(Debug, Clone, Serialize)]
pub struct AggregatedApp {
    /// 与此会话关联的蓝牙源（设备 ID、展示名）。保留真实宿主名用于进程识别。
    #[serde(skip)]
    pub bluetooth_source: Option<(String, String)>,
    /// 可执行文件名（如 `Spotify.exe`）。
    pub exe_name: String,
    /// 可执行文件完整路径（用于提取真实图标；无权限时 `None`）。
    pub exe_path: Option<String>,
    /// 进程名是否可读取。
    pub exe_readable: bool,
    /// 代表该应用的主会话 hash。
    pub primary_hash: u32,
    /// 主会话进程 ID（读不到时为 0）。
    pub pid: u32,
    /// 同 exe 下所有活跃会话去重后的进程 ID 列表。
    pub pids: Vec<u32>,
    /// 主会话当前音量 `0.0..=1.0`。
    pub volume: f32,
    /// 主会话当前静音状态。
    pub muted: bool,
    /// 子会话个数。
    pub session_count: usize,
    /// 聚合活跃态。
    pub state: SessionState,
    /// 所有子会话 hash。
    pub child_hashes: Vec<u32>,
    /// 各子会话音量（与 `child_hashes` 一一对应）。
    pub child_volumes: Vec<f32>,
    /// 该 exe 所有子会话瞬时峰值最大值（`0.0..=1.0`）。
    pub peak: f32,
    /// 当前主/活跃音频会话所在的 WASAPI 渲染端点 ID（供拷贝镜像模式定位原生发声设备）。
    pub render_endpoint_id: Option<String>,
}

/// 两个窗口独立选择端点，应用会话由两窗共享。按需采样的快照只能复用于其覆盖的来源。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeterDemand {
    pub output: bool,
    pub mic: bool,
    pub popover_output: bool,
    pub popover_mic: bool,
    pub sessions: bool,
}

impl MeterDemand {
    pub const ALL: Self = Self {
        output: true,
        mic: true,
        popover_output: true,
        popover_mic: true,
        sessions: true,
    };

    pub(super) fn endpoints(self) -> bool {
        self.output || self.mic || self.popover_output || self.popover_mic
    }

    pub(super) fn covers(self, need: Self) -> bool {
        (!need.output || self.output)
            && (!need.mic || self.mic)
            && (!need.popover_output || self.popover_output)
            && (!need.popover_mic || self.popover_mic)
            && (!need.sessions || self.sessions)
    }
}

/// 单次电平采样结果（纯数据快照）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MeterSample {
    /// 序号跟随采样推进，两窗消费同一个样本时序号相同。
    #[serde(skip)]
    pub(crate) seq: u32,
    #[serde(skip)]
    pub(crate) sampled_at: Option<Instant>,
    #[serde(skip)]
    pub(crate) demand: MeterDemand,
    /// 输出端点峰值。
    pub output_peak: f32,
    /// 麦克风端点峰值。
    pub mic_peak: f32,
    /// 浮窗单独选择端点，会话峰值仍由两窗共用。
    #[serde(skip)]
    pub popover_output_peak: f32,
    #[serde(skip)]
    pub popover_mic_peak: f32,
    /// 各会话峰值：`(primary_hash, peak)`。
    pub sessions: Vec<(u32, f32)>,
}

/// 会话管理器发布的线程安全全量快照。
#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionSnapshot {
    /// 聚合后的应用行列表。
    pub apps: Vec<AggregatedApp>,
    /// 上次全量刷新时刻（进程启动以来的毫秒数）。
    pub last_refresh_ms: u64,
    /// 最近一次枚举是否成功。
    pub ok: bool,
    /// 上一次全量 WASAPI 枚举耗时（微秒）。
    pub last_refresh_us: u64,
    /// 初始化/枚举错误信息。
    pub error: Option<String>,
    /// 端点电平接口不可用时的诊断信息。
    #[serde(skip)]
    pub(super) meter_error: Option<String>,
    /// 最近一帧电平采样。
    pub meters: MeterSample,
}

impl SessionSnapshot {
    /// 只有应用行变动才重新对齐峰值，首帧沿用新会话的瞬时值。
    pub(super) fn replace_apps(&mut self, apps: Vec<AggregatedApp>) {
        let meters = &mut self.meters.sessions;
        if !apps
            .iter()
            .map(|a| a.primary_hash)
            .eq(meters.iter().map(|m| m.0))
        {
            let old: std::collections::HashMap<_, _> = meters.drain(..).collect();
            meters.extend(apps.iter().map(|app| {
                let peak = old.get(&app.primary_hash).copied().unwrap_or(app.peak);
                (app.primary_hash, peak.clamp(0.0, 1.0))
            }));
        }
        self.apps = apps;
    }

    /// 当前正在发声的应用个数。
    pub fn active_count(&self) -> usize {
        self.apps
            .iter()
            .filter(|a| a.state == SessionState::Active)
            .count()
    }
}

/// 发往专属 COM 会话线程的消息命令。
#[derive(Debug)]
pub enum SessionCmd {
    /// 仅传递纯数据，音频会话识别与控音仍在会话线程执行。
    SetBluetoothSource(Option<(String, String)>),
    /// 最后一个外部控制句柄释放时，唤醒会话线程并退订。
    Shutdown,
    /// 全量重新枚举音频会话。
    Refresh,
    /// 同步全量刷新音频会话并通知调用方完成。
    RefreshSync(Sender<()>),
    /// 请求事件驱动全量刷新，由会话线程在 250ms 窗口内合并。
    DebouncedRefresh,
    /// 多个连续调音请求共享一个队列位置，取走后不再接受追加。
    SetVolumes(Arc<Mutex<VolumeBatch>>),
    /// 设置某会话静音状态（带斜坡）。
    SetMute {
        /// 会话 hash。
        hash: u32,
        /// 是否静音。
        mute: bool,
        reply: Option<Sender<bool>>,
    },
    /// 可见性只决定会话列表复核周期，电平由实际取帧请求驱动。
    SetUiVisible(bool),
    /// 两窗交错取帧时共享同一周期的采样，恢复后的首帧必须是新样本。
    ReadMeters {
        requested: Instant,
        fresh: bool,
        demand: MeterDemand,
        reply: tauri::async_runtime::Sender<Instant>,
    },
    /// 采一帧缓存电平（热路径，不做重枚举）。
    MeterTick,
    /// 切换系统输出/输入电平采集的焦点物理端点。
    SetMeterFocus {
        window: MeterWindow,
        /// 焦点输出端点 ID。
        output_id: Option<String>,
        /// 焦点输入端点 ID。
        input_id: Option<String>,
    },
    /// 同步应用黑名单集合（小写可执行文件名），聚合列表与电平采样均忽略这些应用。
    SetBlacklist(std::collections::HashSet<String>),
}

#[derive(Debug, Default)]
pub(super) struct VolumeBatch {
    pub targets: Vec<(u32, f32)>,
    pub replies: std::collections::HashMap<u32, Sender<bool>>,
}

/// 各个句柄共用同一发送顺序，静音、刷新等命令都必须封住前一批音量。
pub(super) struct SessionSender {
    tx: Sender<SessionCmd>,
    pending: Mutex<Option<Arc<Mutex<VolumeBatch>>>>,
}

impl SessionSender {
    pub(super) fn new(tx: Sender<SessionCmd>) -> Self {
        Self {
            tx,
            pending: Mutex::new(None),
        }
    }

    pub(super) fn send(&self, cmd: SessionCmd) -> bool {
        // 只读电平请求不封住正在合并的音量批次。
        if matches!(cmd, SessionCmd::ReadMeters { .. }) {
            return self.tx.send(cmd).is_ok();
        }
        let mut pending = lock_unpoison(&self.pending);
        *pending = None;
        self.tx.send(cmd).is_ok()
    }

    pub(super) fn set_volume(&self, hash: u32, volume: f32) {
        self.enqueue_volume(hash, volume, None);
    }

    fn enqueue_volume(&self, hash: u32, volume: f32, reply: Option<Sender<bool>>) {
        if !volume.is_finite() {
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        let mut pending = lock_unpoison(&self.pending);
        if let Some(batch) = pending.as_ref() {
            let mut batch = lock_unpoison(batch);
            let targets = &mut batch.targets;
            // 空批次表示已被会话线程取走。限制单批查找开销，避免无效哈希无限拉长临界区。
            if !targets.is_empty() {
                if let Some(i) = targets.iter().position(|&(h, _)| h == hash) {
                    // 不同子会话可能指向同一应用，必须保留最后一次操作的相对顺序。
                    targets.remove(i);
                }
                if targets.len() < 64 {
                    targets.push((hash, volume));
                    // 被覆盖的旧请求没有真正下发，不能据此广播成功。
                    batch.replies.remove(&hash);
                    if let Some(tx) = reply {
                        batch.replies.insert(hash, tx);
                    }
                    return;
                }
            }
        }
        let mut batch = VolumeBatch::default();
        batch.targets.push((hash, volume));
        if let Some(tx) = reply {
            batch.replies.insert(hash, tx);
        }
        let batch = Arc::new(Mutex::new(batch));
        if self.tx.send(SessionCmd::SetVolumes(batch.clone())).is_ok() {
            *pending = Some(batch);
        }
    }
}

impl Drop for SessionSender {
    fn drop(&mut self) {
        // COM 回调也持有原始发送端，不能靠通道断开来结束线程。
        let _ = self.tx.send(SessionCmd::Shutdown);
    }
}

#[derive(Default)]
pub(super) struct SessionChanges {
    seq: AtomicU64,
    wake: crate::runtime_util::RouteWake,
}

impl SessionChanges {
    pub(super) fn notify(&self) {
        self.seq.fetch_add(1, Ordering::Release);
        self.wake.notify();
    }
}

/// 提供给 UI/规则等跨线程调用方的安全句柄。
#[derive(Clone)]
pub struct SessionHandle {
    pub(super) tx: Arc<SessionSender>,
    pub(super) snap: Arc<Mutex<SessionSnapshot>>,
    pub(super) changes: Arc<SessionChanges>,
}

impl SessionHandle {
    pub fn set_bluetooth_source(&self, source: Option<(String, String)>) {
        let _ = self.tx.send(SessionCmd::SetBluetoothSource(source));
    }

    /// 仅接受当前音源的端点，切换设备时不能显示上一台手机的输出。
    pub fn bluetooth_render_endpoint(&self, id: &str) -> Option<String> {
        lock_unpoison(&self.snap).apps.iter().find(|app| {
            app.state == SessionState::Active &&
                app.bluetooth_source.as_ref().is_some_and(|(source, _)| source == id)
        }).and_then(|app| app.render_endpoint_id.clone())
    }

    /// 绑定应用列表/PID 集合变更时的唤醒通知器。
    pub fn bind_watcher_wake(&self, tx: std::sync::mpsc::SyncSender<()>) {
        self.changes.wake.bind(tx);
    }

    /// 聚合应用或进程 PID 集合变更版本号（单调递增）。
    #[must_use]
    pub fn change_seq(&self) -> u64 {
        self.changes.seq.load(Ordering::Acquire)
    }

    /// 获取当前快照克隆。
    pub fn snapshot(&self) -> SessionSnapshot {
        lock_unpoison(&self.snap).clone()
    }

    /// 由 PID 查询可执行文件名（OpenProcess + NtQuerySystemInformation 两级兜底）。
    pub fn exe_name_for_pid(&self, pid: u32) -> Option<String> {
        exe_name_from_pid(pid)
    }

    /// 请求全量刷新音频会话。
    pub fn refresh(&self) {
        let _ = self.tx.send(SessionCmd::Refresh);
    }

    /// 阻塞等待会话线程完成一次全量枚举刷新（最多等待 1.5s），避免刚切流后的旧 PID 快照竞态。
    pub fn refresh_sync(&self) {
        let _ = self.try_refresh_sync();
    }

    pub fn try_refresh_sync(&self) -> bool {
        let (tx, rx) = channel();
        self.tx.send(SessionCmd::RefreshSync(tx))
            && rx.recv_timeout(Duration::from_millis(1500)).is_ok()
    }

    /// 设置指定会话音量。
    pub fn set_volume(&self, hash: u32, volume: f32) {
        self.tx.set_volume(hash, volume);
    }

    /// 设置指定会话静音状态。
    pub fn set_mute(&self, hash: u32, mute: bool) {
        let _ = self.tx.send(SessionCmd::SetMute { hash, mute, reply: None });
    }

    /// 先在调用方按顺序入队，仅在后台线程等待实际写入结果。
    pub fn request_volume(&self, hash: u32, volume: f32) -> Receiver<bool> {
        let (tx, rx) = channel();
        self.tx.enqueue_volume(hash, volume, Some(tx));
        rx
    }

    pub fn request_mute(&self, hash: u32, mute: bool) -> Receiver<bool> {
        let (tx, rx) = channel();
        let _ = self.tx.send(SessionCmd::SetMute { hash, mute, reply: Some(tx) });
        rx
    }

    /// 显示后立即复核会话，全部收起后仅响应必要的系统事件。
    pub fn set_ui_visible(&self, visible: bool) {
        let _ = self.tx.send(SessionCmd::SetUiVisible(visible));
    }

    /// 只在有取帧请求时唤醒 COM 线程。等待时不持有锁，不阻塞窗口线程。
    pub(crate) async fn read_meters<T>(
        &self,
        fresh: bool,
        demand: MeterDemand,
        read: impl FnOnce(&MeterSample) -> Option<T>,
    ) -> Option<T> {
        let requested = Instant::now();
        if !fresh {
            // 另一窗刚完成采样时直接借用，避免再分配应答通道和唤醒 COM 线程。
            let snap = lock_unpoison(&self.snap);
            if snap.meters.demand.covers(demand)
                && !super::actor::needs_sample(snap.meters.sampled_at, requested, false)
            {
                return read(&snap.meters);
            }
        }
        let (reply, mut ready) = tauri::async_runtime::channel(1);
        if !self.tx.send(SessionCmd::ReadMeters {
            requested,
            fresh,
            demand,
            reply,
        }) {
            return None;
        }
        let sampled_at = ready.recv().await?;
        let snap = lock_unpoison(&self.snap);
        // 迟到的旧请求不能取走恢复后生成的首帧。
        if snap.meters.sampled_at != Some(sampled_at) || !snap.meters.demand.covers(demand) {
            return None;
        }
        read(&snap.meters)
    }

    /// 请求采一帧电平。
    pub fn meter_tick(&self) {
        let _ = self.tx.send(SessionCmd::MeterTick);
    }

    /// 更新输出/麦克风电平监控目标物理设备。
    pub fn set_meter_focus(
        &self,
        window: MeterWindow,
        output_id: Option<String>,
        input_id: Option<String>,
    ) {
        let _ = self.tx.send(SessionCmd::SetMeterFocus {
            window,
            output_id,
            input_id,
        });
    }

    /// 同步应用黑名单集合，会话聚合列表与电平采样将忽略黑名单中的应用。
    pub fn set_blacklist(&self, items: &[String]) {
        let set = items
            .iter()
            .map(|s| crate::app_settings::normalize_blacklist_entry(s))
            .filter(|s| !s.is_empty())
            .collect();
        let _ = self.tx.send(SessionCmd::SetBlacklist(set));
    }

    /// 枚举失败时禁止使用上次成功的活跃应用数。
    pub fn active_count(&self) -> Result<usize, String> {
        let snapshot = lock_unpoison(&self.snap);
        if !snapshot.ok {
            return Err(snapshot.error.clone().unwrap_or_else(|| "未能读取音频会话".into()));
        }
        Ok(snapshot.active_count())
    }

    /// 最近一帧电平采样。
    pub fn meters(&self) -> MeterSample {
        lock_unpoison(&self.snap).meters.clone()
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;

    fn session_channel() -> (SessionHandle, Receiver<SessionCmd>) {
        let (tx, rx) = channel();
        let handle = SessionHandle {
            tx: Arc::new(SessionSender::new(tx)),
            snap: Default::default(),
            changes: Default::default(),
        };
        (handle, rx)
    }

    #[test]
    fn a_recent_sample_is_shared_but_never_used_for_resume() {
        let (handle, rx) = session_channel();
        // 没有采样线程时，只有同周期的普通读取可以直接返回。
        drop(rx);
        tauri::async_runtime::block_on(async {
            {
                let mut snap = lock_unpoison(&handle.snap);
                snap.meters.sampled_at = Some(Instant::now());
                snap.meters.seq = 17;
                snap.meters.demand.sessions = true;
            }
            let apps = MeterDemand {
                sessions: true,
                ..Default::default()
            };
            assert_eq!(
                handle.read_meters(false, apps, |m| Some(m.seq)).await,
                Some(17)
            );
            assert_eq!(
                handle
                    .read_meters(false, MeterDemand::ALL, |m| Some(m.seq))
                    .await,
                None
            );
            assert_eq!(handle.read_meters(true, apps, |m| Some(m.seq)).await, None);
            lock_unpoison(&handle.snap).meters.sampled_at = None;
            assert_eq!(handle.read_meters(false, apps, |m| Some(m.seq)).await, None);
        });
    }

    #[test]
    fn delayed_reply_cannot_consume_a_newer_sample() {
        let (handle, rx) = session_channel();
        let snap = handle.snap.clone();
        let worker = std::thread::spawn(move || {
            let SessionCmd::ReadMeters {
                requested, reply, ..
            } = rx.recv().unwrap()
            else {
                panic!("预期收到电平读取请求");
            };
            lock_unpoison(&snap).meters.sampled_at = Some(requested + Duration::from_millis(1));
            reply.try_send(requested).unwrap();
        });
        assert_eq!(
            tauri::async_runtime::block_on(handle.read_meters(
                true,
                MeterDemand::default(),
                |_| Some(())
            )),
            None
        );
        worker.join().unwrap();
    }

    #[test]
    fn polling_does_not_split_a_volume_batch() {
        let (handle, rx) = session_channel();
        handle.set_volume(4, 0.25);
        let (reply, _ready) = tauri::async_runtime::channel(1);
        assert!(handle.tx.send(SessionCmd::ReadMeters {
            requested: Instant::now(),
            fresh: false,
            demand: MeterDemand::ALL,
            reply,
        }));
        handle.set_volume(4, 0.75);
        let SessionCmd::SetVolumes(batch) = rx.try_recv().unwrap() else {
            panic!("预期收到同一批音量请求");
        };
        assert_eq!(lock_unpoison(&batch).targets, [(4, 0.75)]);
        assert!(matches!(rx.try_recv(), Ok(SessionCmd::ReadMeters { .. })));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn only_latest_request_for_each_hash_receives_write_result() {
        let (handle, rx) = session_channel();
        let previous = handle.request_volume(1, 0.2);
        let other = handle.request_volume(2, 0.5);
        let latest = handle.request_volume(1, 0.3);
        assert_eq!(previous.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
        let SessionCmd::SetVolumes(batch) = rx.try_recv().unwrap() else {
            panic!("预期收到音量批次");
        };
        let batch = std::mem::take(&mut *lock_unpoison(&batch));
        assert_eq!(batch.targets, [(2, 0.5), (1, 0.3)]);
        batch.replies[&1].send(true).unwrap();
        batch.replies[&2].send(false).unwrap();
        assert_eq!(latest.try_recv(), Ok(true));
        assert_eq!(other.try_recv(), Ok(false));
    }

    #[test]
    fn refresh_waits_for_snapshot_and_detects_stopped_worker() {
        let (handle, rx) = session_channel();
        let snap = handle.snap.clone();
        let worker = std::thread::spawn(move || {
            let SessionCmd::RefreshSync(reply) = rx.recv().unwrap() else {
                panic!("预期收到同步刷新请求");
            };
            lock_unpoison(&snap).ok = true;
            reply.send(()).unwrap();
        });
        assert!(handle.active_count().is_err());
        assert!(handle.try_refresh_sync());
        assert_eq!(handle.active_count(), Ok(0));
        worker.join().unwrap();
        assert!(!handle.try_refresh_sync());
        assert!(handle.request_mute(1, true).try_recv().is_err());
    }
}
