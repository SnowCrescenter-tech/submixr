//! # 音频设备事件监听（`IMMNotificationClient`）
//!
//! 这个模块替代「每 200ms 轮询检查有没有失败分支」的做法。
//!
//! # 为什么必须用事件而不是轮询
//!
//! 曾经的实现（2026-11-21 上午，已被本模块取代）是这样的：
//!
//! ```text
//! monitor_tick 每 200ms 跑一次
//!   └─ 有 Failed 分支？→ 距上次重连超过 30s 冷却？→ 重连
//! ```
//!
//! 两个问题都很实在：
//!
//! 1. **延迟不可控** —— 用户插上耳机后，最坏要等 30 秒才恢复。
//!    而"插上就该响"是用户的默认预期，30 秒会被当成"这软件坏了"。
//! 2. **代价是白烧** —— 200ms × 5 = 每秒 5 次检查，99.99% 的时间什么都没发生。
//!    冷却期只是把"每次重连"降频，没有消除"每次检查"。
//!
//! Windows 从 Vista 起就提供 `IMMNotificationClient`：
//! 系统在设备**真的**被插拔 / 默认设备**真的**变更时回调我们。
//! 事件驱动之后：
//!
//! * 延迟 = 系统回调延迟（实测几十毫秒），不再有"最多 30 秒"
//! * 稳态零开销（没有定时器、没有轮询）
//! * 语义更准 —— 我们响应的是"设备状态变了"，而不是"我猜可能变了"
//!
//! # 线程模型
//!
//! COM 要求回调对象在同一套 COM 单元里注册与接收。
//! 这里专门起一条 `submixr-device-events` 线程：
//!
//! ```text
//! 线程启动
//!   ├─ CoInitializeEx(COINIT_MULTITHREADED)
//!   ├─ 建监听对象（实现 IMMNotificationClient）
//!   ├─ CoCreateInstance(MMDeviceEnumerator).RegisterEndpointNotificationCallback(self)
//!   └─ 阻塞等待 stop 信号（回调由系统在本线程的 COM 单元上派发）
//! 线程退出
//!   ├─ UnregisterEndpointNotificationCallback
//!   └─ CoUninitialize
//! ```
//!
//! # 硬约束（PRD §9.2）
//!
//! * **回调里绝不做重活**：只往一个无锁标志位/通道里投事件，
//!   真正的重建由引擎线程做。回调是系统线程，堵住它会拖垮整个音频栈。
//! * **不用 Mutex 包裹 COM 接口**（COM 接口非 `Send`），
//!   接口只活在本线程内。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use windows::core::{implement, PCWSTR};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator,
    IMMNotificationClient, MMDeviceEnumerator,
};
// `#[implement]` 生成的 `Xxx_Impl` trait 需要显式带入作用域才能写 impl 块
use windows::Win32::Media::Audio::IMMNotificationClient_Impl;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// 设备事件的种类（业务语义，不是 COM 枚举的照搬）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEvent {
    /// 有新端点加入（插上耳机 / 装上新驱动）。
    Added,
    /// 端点状态变化（启用 / 禁用 / 拔出 / 插回）。
    StateChanged,
    /// 端点被移除。
    Removed,
    /// 默认设备变了（用户切换输出 / 我们自己的 `set_default_output`）。
    DefaultChanged,
}

impl DeviceEvent {
    /// 这个事件是否值得触发一次「尝试重连失败分支」。
    ///
    /// # 判据
    ///
    /// 只有"设备可能变得可用"的事件才值得重连：
    ///
    /// | 事件 | 该重连？ | 理由 |
    /// |---|---|---|
    /// | `Added` | ✅ | 新设备可能就是之前失败那台 |
    /// | `StateChanged` | ✅ | 拔出→插回、禁用→启用都会走这里 |
    /// | `DefaultChanged` | ✅ | 系统默认变了，退化策略要重算 |
    /// | `Removed` | ❌ | 设备更少了，重连只会再失败一次 |
    ///
    /// `Removed` 不做重连是有意的：否则用户拔掉耳机那一刻，
    /// 我们会立刻为"耳机分支失败"跑一轮重建 —— 而那台设备根本不在线，
    /// 纯属白费。等它插回来时 `Added`/`StateChanged` 会来。
    #[must_use]
    pub const fn warrants_reconnect(self) -> bool {
        !matches!(self, Self::Removed)
    }
}

/// 事件计数器（给引擎读，无锁）。
///
/// # 为什么用计数而不是队列
///
/// 引擎只关心"**有没有新事件**"，不关心事件细节 —— 它的反应永远是
/// "检查失败分支并试着重连"，与具体是哪个设备无关。
///
/// 用 `AtomicU64` 计数单调递增，引擎记录自己上次处理到哪个号：
/// 号变了 = 有新事件。这样：
///
/// * 回调侧零分配、零加锁（只做 `fetch_add`）
/// * 多个事件在引擎没来得及处理时**合并**成一次（正是想要的：
///   插一排设备不该触发八轮重建）
/// * 不会丢"还有事件没处理"这个事实
#[derive(Debug, Default)]
pub struct DeviceEventSignal {
    /// 累计事件数（单调递增）。
    seq: AtomicU64,
    /// 各类事件的细分计数（仅用于诊断/报告，不参与控制流）。
    added: AtomicU64,
    state_changed: AtomicU64,
    removed: AtomicU64,
    default_changed: AtomicU64,
    /// 渲染（播放）方向默认设备变更序号（供蓝牙 A2DP Sink 触发平滑重绑）。
    default_render_changed: AtomicU64,
    /// 最近一次记录的默认播放端点 ID（用于去重冗余回调，避免未真正切换设备时误拆蓝牙流）。
    last_default_render_id: Mutex<String>,
    /// 供路由监视器等消费者零轮询阻塞等待设备事件变更。
    wake: (Mutex<()>, Condvar),
    /// 可选的外部汇总唤醒器（用于把设备事件与会话变更合并到同一路由监视器）。
    extra_wake: Mutex<Option<Arc<(Mutex<()>, Condvar)>>>,
}

impl DeviceEventSignal {
    /// 绑定外部共享唤醒器（例如 `submixr-route-watcher` 的多源等待器）。
    pub fn bind_extra_wake(&self, w: Arc<(Mutex<()>, Condvar)>) {
        *self.extra_wake.lock().unwrap_or_else(|p| p.into_inner()) = Some(w);
    }

    /// 投递一个事件（**在 COM 回调里调用，必须极轻**）。
    fn post(&self, ev: DeviceEvent) {
        self.seq.fetch_add(1, Ordering::Release);
        let ctr = match ev {
            DeviceEvent::Added => &self.added,
            DeviceEvent::StateChanged => &self.state_changed,
            DeviceEvent::Removed => &self.removed,
            DeviceEvent::DefaultChanged => &self.default_changed,
        };
        ctr.fetch_add(1, Ordering::Relaxed);
        self.wake.1.notify_all();
        if let Ok(g) = self.extra_wake.try_lock() {
            if let Some(w) = g.as_ref() {
                w.1.notify_all();
            }
        }
    }

    /// 当前事件序号（引擎用来判断"上次之后有没有新事件"）。
    #[must_use]
    pub fn seq(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    /// 仅当默认播放端点 ID 真正发生变化时推进 `default_render_changed`，过滤重复与无效回调。
    pub(crate) fn note_default_render_endpoint(&self, endpoint_id: &str) -> bool {
        let trimmed = endpoint_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut last = self
            .last_default_render_id
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if last.eq_ignore_ascii_case(trimmed) {
            return false;
        }
        *last = trimmed.to_string();
        self.default_render_changed.fetch_add(1, Ordering::Release);
        true
    }

    /// 播放方向默认设备变更序号（供蓝牙接收器检测系统默认播放输出切换）。
    #[must_use]
    pub fn default_render_seq(&self) -> u64 {
        self.default_render_changed.load(Ordering::Acquire)
    }

    /// 细分快照（诊断用）。
    #[must_use]
    pub fn counters(&self) -> (u64, u64, u64, u64) {
        (
            self.added.load(Ordering::Relaxed),
            self.state_changed.load(Ordering::Relaxed),
            self.removed.load(Ordering::Relaxed),
            self.default_changed.load(Ordering::Relaxed),
        )
    }
}

/// COM 回调对象。`#[implement]` 生成 vtable 与 `IMMNotificationClient` 实现。
///
/// # 为什么每个回调都返回 `Ok(())` 而不是传播错误
///
/// 这些回调是**系统调用我们的**，没有我们这边可以"处理"的错误路径。
/// 返回 `Err` 只会让系统记一笔失败，对恢复没有任何帮助。
/// 真正的异常在监听线程启动阶段就暴露了（见 `spawn` 的返回值）。
#[implement(IMMNotificationClient)]
struct DeviceEventSink {
    signal: Arc<DeviceEventSignal>,
}

impl IMMNotificationClient_Impl for DeviceEventSink_Impl {
    fn OnDeviceStateChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _dwnewstate: windows::Win32::Media::Audio::DEVICE_STATE,
    ) -> windows::core::Result<()> {
        self.signal.post(DeviceEvent::StateChanged);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        self.signal.post(DeviceEvent::Added);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        self.signal.post(DeviceEvent::Removed);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        // 仅在渲染方向的主媒体/控制台角色（eConsole / eMultimedia）且端点 ID 实际变化时
        // 通知蓝牙接收器重绑；通信角色（eCommunications）变更或重复回调绝不误拆活跃蓝牙流。
        let _ = flow == eRender || flow == eCapture;
        if flow == eRender && (role == eConsole || role == eMultimedia) && !pwstrdefaultdeviceid.is_null() {
            if let Ok(id) = unsafe { pwstrdefaultdeviceid.to_string() } {
                self.signal.note_default_render_endpoint(&id);
            }
        }
        self.signal.post(DeviceEvent::DefaultChanged);
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _key: &windows::Win32::Foundation::PROPERTYKEY,
    ) -> windows::core::Result<()> {
        // 属性变化（改名、换图标）不需要重连。
        // 故意不投递事件 —— 否则系统改个设备名就会触发一轮重建。
        Ok(())
    }
}

/// 监听线程句柄。
pub struct DeviceEventListener {
    stop: Arc<AtomicBool>,
    stop_wake: Arc<(Mutex<bool>, Condvar)>,
    signal: Arc<DeviceEventSignal>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl DeviceEventListener {
    /// 启动监听线程。
    ///
    /// 返回 `Err(原因)` 表示监听起不来（COM 初始化失败 / 注册被拒）。
    /// **这不是致命错误** —— 调用方应降级（例如保留低频兜底检查），
    /// 而不是让整个音频引擎起不来。
    pub fn spawn() -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_wake = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = Arc::new(DeviceEventSignal::default());
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();

        let stop_thread = Arc::clone(&stop);
        let stop_wake_thread = Arc::clone(&stop_wake);
        let signal_thread = Arc::clone(&signal);
        let handle = std::thread::Builder::new()
            .name("submixr-device-events".into())
            .spawn(move || {
                run_listener(stop_thread, stop_wake_thread, signal_thread, tx);
            })
            .map_err(|e| format!("启动设备事件线程失败：{e}"))?;

        // 等线程报告"注册成功"或"失败原因"，避免 spawn 返回 Ok 但实际没接上。
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                stop,
                stop_wake,
                signal,
                handle: Some(handle),
            }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::Release);
                *stop_wake.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
                stop_wake.1.notify_all();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Release);
                *stop_wake.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
                stop_wake.1.notify_all();
                Err("设备事件监听注册超时（5s）".into())
            }
        }
    }

    /// 事件信号（引擎读它判断有没有新事件）。
    #[must_use]
    pub fn signal(&self) -> &Arc<DeviceEventSignal> {
        &self.signal
    }

    /// 停止监听并 join。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        *self.stop_wake.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.stop_wake.1.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for DeviceEventListener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 监听线程主体（COM 单元生命周期都在这里）。
fn run_listener(
    stop: Arc<AtomicBool>,
    stop_wake: Arc<(Mutex<bool>, Condvar)>,
    signal: Arc<DeviceEventSignal>,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    // SAFETY: 本线程独占自己的 COM 单元；所有 COM 接口都只在此线程内使用，
    // 不跨线程传递（`DeviceEventSink` 不是 Send，也不离开这个函数）。
    unsafe {
        // 注意：windows 0.62 的 `CoInitializeEx` 返回 `HRESULT`（不是 `Result`），
        // 要用 `.ok()` 才能拿到 Result。``S_FALSE``（已初始化过）也是成功。
        match CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
            Ok(()) => {}
            Err(e) => {
                // RPC_E_CHANGED_MODE（0x8001_0106）= 本线程已是别的单元模型。
                // 这不是失败：说明宿主已经初始化过 COM，我们照常注册即可。
                const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
                if e.code().0 != RPC_E_CHANGED_MODE {
                    let msg = format!("CoInitializeEx 失败：{e}");
                    crate::debug_log::error("events", &msg);
                    let _ = ready.send(Err(msg));
                    return;
                }
                eprintln!(
                    "[events] 本线程已是其他 COM 单元模型（RPC_E_CHANGED_MODE），继续注册"
                );
                crate::debug_log::debug("events", "设备事件监听线程已处于其他 COM 单元模型，继续注册");
            }
        }

        let enumerator: IMMDeviceEnumerator =
            match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                Ok(e) => e,
                Err(e) => {
                    let _ = ready.send(Err(format!("创建 MMDeviceEnumerator 失败：{e}")));
                    CoUninitialize();
                    return;
                }
            };

        // 建回调对象。`#[implement]` 让结构体可直接转成 COM 接口指针。
        let sink: IMMNotificationClient =
            DeviceEventSink { signal: Arc::clone(&signal) }.into();

        if let Err(e) = enumerator.RegisterEndpointNotificationCallback(&sink) {
            let _ = ready.send(Err(format!("注册设备通知回调失败：{e}")));
            CoUninitialize();
            return;
        }

        // 注册成功 → 告诉调用方可以继续
        let _ = ready.send(Ok(()));

        // 真正零轮询阻塞等待停止信号（稳态 0 Hz 唤醒）。
        let guard = stop_wake.0.lock().unwrap_or_else(|p| p.into_inner());
        drop(
            stop_wake
                .1
                .wait_while(guard, |stopped| !*stopped && !stop.load(Ordering::Acquire))
                .unwrap_or_else(|p| p.into_inner()),
        );

        let _ = enumerator.UnregisterEndpointNotificationCallback(&sink);
        CoUninitialize();
    }
}

// ---------------------------------------------------------------------------
// 纯逻辑测试（不需要真实设备，也不需要 COM）
// ---------------------------------------------------------------------------

/// 事件的业务判定（纯函数，可脱机测试）。
#[cfg(test)]
mod tests {
    use super::*;

    /// 移除事件**不该**触发重连：设备更少了，重连只会再失败一次。
    #[test]
    fn removed_event_does_not_warrant_reconnect() {
        assert!(
            !DeviceEvent::Removed.warrants_reconnect(),
            "拔掉设备时重连是白费力气 —— 等插回来的 Added/StateChanged"
        );
    }

    /// 加入/状态变化/默认变化都该触发重连。
    #[test]
    fn device_becoming_available_warrants_reconnect() {
        assert!(DeviceEvent::Added.warrants_reconnect());
        assert!(DeviceEvent::StateChanged.warrants_reconnect());
        assert!(DeviceEvent::DefaultChanged.warrants_reconnect());
    }

    /// 序号单调递增：引擎靠"号变了"判断有没有新事件。
    #[test]
    fn signal_seq_is_monotonic() {
        let s = DeviceEventSignal::default();
        assert_eq!(s.seq(), 0, "初始应为 0");
        s.post(DeviceEvent::Added);
        assert_eq!(s.seq(), 1);
        s.post(DeviceEvent::StateChanged);
        assert_eq!(s.seq(), 2);
        s.post(DeviceEvent::Removed);
        assert_eq!(s.seq(), 3, "任何事件都要让序号前进");
    }

    /// 细分计数各归各位（诊断用，不能串）。
    #[test]
    fn signal_counters_are_per_kind() {
        let s = DeviceEventSignal::default();
        s.post(DeviceEvent::Added);
        s.post(DeviceEvent::Added);
        s.post(DeviceEvent::StateChanged);
        s.post(DeviceEvent::Removed);
        s.post(DeviceEvent::DefaultChanged);
        let (added, state_changed, removed, default_changed) = s.counters();
        assert_eq!(added, 2);
        assert_eq!(state_changed, 1);
        assert_eq!(removed, 1);
        assert_eq!(default_changed, 1);
        // 总数 = 细项之和（防止漏记）
        assert_eq!(s.seq(), added + state_changed + removed + default_changed);
    }

    /// 多事件在引擎处理前**合并**成一次：序号差说明有几个，
    /// 但引擎只需要知道"不是零"。
    #[test]
    fn multiple_events_collapse_into_one_observation() {
        let s = DeviceEventSignal::default();
        let seen = s.seq();
        for _ in 0..8 {
            s.post(DeviceEvent::Added);
        }
        assert_eq!(
            s.seq() - seen,
            8,
            "序号如实反映事件数（诊断要准）"
        );
        // 而引擎的判断是"有没有变化"，这里非零 → 只重连一次
        assert!(s.seq() != seen);
    }

    /// 相同默认播放端点 ID 的重复回调应被去重，仅在真正切换端点时推进序号。
    #[test]
    fn default_render_endpoint_deduplicates_identical_callbacks() {
        let s = DeviceEventSignal::default();
        assert_eq!(s.default_render_seq(), 0);
        assert!(!s.note_default_render_endpoint("   "));
        assert!(s.note_default_render_endpoint("{0.0.0.00000000}.{AAA}"));
        assert_eq!(s.default_render_seq(), 1);
        assert!(!s.note_default_render_endpoint("{0.0.0.00000000}.{aaa}"));
        assert_eq!(s.default_render_seq(), 1);
        assert!(s.note_default_render_endpoint("{0.0.0.00000000}.{BBB}"));
        assert_eq!(s.default_render_seq(), 2);
    }
}
