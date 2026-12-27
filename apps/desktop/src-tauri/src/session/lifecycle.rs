//! 会话线程独占订阅和退订。系统回调只唤醒线程，不枚举、不查询进程、不传递 COM 指针。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{implement, Ref, Result, BOOL, GUID, PCWSTR};
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, IAudioSessionControl, IAudioSessionEnumerator,
    IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDevice,
};
use windows::Win32::System::Com::CLSCTX_ALL;

use super::dto::{SessionCmd, SessionState, INACTIVE_GRACE};
use super::wasapi_enum::RawSessionState;

/// 隐藏后可能数小时没有刷新，宽限期从首次观察到暂停开始计算。
pub(super) fn transition(
    current: RawSessionState,
    previous: Option<(SessionState, Option<Instant>)>,
    now: Instant,
) -> (SessionState, Option<Instant>) {
    match (current, previous) {
        (RawSessionState::Active, _) => (SessionState::Active, None),
        (_, Some((SessionState::Active, _))) => {
            (SessionState::GracePeriod, Some(now + INACTIVE_GRACE))
        }
        (_, Some((SessionState::GracePeriod, Some(end)))) if end > now => {
            (SessionState::GracePeriod, Some(end))
        }
        _ => (SessionState::Inactive, None),
    }
}

#[implement(IAudioSessionNotification, IAudioSessionEvents)]
struct SessionSink {
    tx: Sender<SessionCmd>,
    pending: Arc<AtomicBool>,
}

impl SessionSink {
    fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(SessionCmd::DebouncedRefresh);
        }
    }
}

impl IAudioSessionNotification_Impl for SessionSink_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.wake();
        Ok(())
    }
}

impl IAudioSessionEvents_Impl for SessionSink_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.wake();
        Ok(())
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.wake();
        Ok(())
    }

    // 本应用写入的音量和静音也会触发这些回调，不能反过来触发全量枚举。
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        // 蓝牙媒体会话的名称可能晚于创建通知。
        self.wake();
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}

struct Endpoint(IAudioSessionManager2, IAudioSessionNotification);
struct Session(IAudioSessionControl, IAudioSessionEvents);

impl Drop for Endpoint {
    fn drop(&mut self) {
        // 订阅和退订均在会话线程的同一 COM 单元上执行，设备已拔除时允许退订失败。
        unsafe {
            let _ = self.0.UnregisterSessionNotification(&self.1);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.UnregisterAudioSessionNotification(&self.1);
        }
    }
}

/// 复用本轮仍存在的订阅，在枚举完成后统一释放消失的端点和会话。
struct Registry<T>(HashMap<String, (T, bool)>);

impl<T> Registry<T> {
    fn seen(&mut self, id: &str) -> Option<&T> {
        let (item, seen) = self.0.get_mut(id)?;
        *seen = true;
        Some(item)
    }

    fn insert(&mut self, id: &str, item: T) {
        self.0.insert(id.to_owned(), (item, true));
    }

    fn finish(&mut self) {
        self.0.retain(|_, (_, seen)| std::mem::take(seen));
    }
}

pub(super) struct SessionSubscriptions {
    sessions: Registry<Session>,
    endpoints: Registry<Endpoint>,
    created: IAudioSessionNotification,
    events: IAudioSessionEvents,
    pending: Arc<AtomicBool>,
    incomplete: bool,
}

impl SessionSubscriptions {
    pub(super) fn new(tx: Sender<SessionCmd>) -> Self {
        let pending = Arc::new(AtomicBool::new(false));
        let sink = || SessionSink {
            tx: tx.clone(),
            pending: pending.clone(),
        };
        Self {
            sessions: Registry(HashMap::new()),
            endpoints: Registry(HashMap::new()),
            created: sink().into(),
            events: sink().into(),
            pending,
            incomplete: false,
        }
    }

    pub(super) fn begin(&mut self) {
        // 必须在枚举前清零，枚举期间到达的新事件仍会安排下一次刷新。
        self.pending.store(false, Ordering::Release);
        self.incomplete = false;
    }

    pub(super) fn mark_incomplete(&mut self) {
        self.incomplete = true;
    }

    pub(super) fn finish(&mut self, success: bool) -> Option<Instant> {
        // 枚举失败时不能把未知状态当成设备全部消失。保留旧订阅，并为缺失的通知低频重试。
        if success {
            self.sessions.finish();
            self.endpoints.finish();
        }
        (!success || self.incomplete).then(|| Instant::now() + Duration::from_secs(30))
    }

    pub(super) fn list(
        &mut self,
        id: &str,
        device: &IMMDevice,
    ) -> Result<(IAudioSessionEnumerator, i32)> {
        if let Some(endpoint) = self.endpoints.seen(id) {
            if let Ok(list) = session_list(&endpoint.0) {
                return Ok(list);
            }
            // 音频服务重启或端点重新连接后，同一设备 ID 下的旧接口可能已经失效。
            self.endpoints.0.remove(id);
        }
        let manager = unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)? };
        // 注册后必须对同一个管理器调用 GetCount，系统才会投递新建通知。
        let registered = unsafe { manager.RegisterSessionNotification(&self.created) };
        let list = session_list(&manager);
        match registered {
            Ok(()) => {
                let entry = Endpoint(manager, self.created.clone());
                if list.is_ok() {
                    self.endpoints.insert(id, entry);
                }
            }
            Err(err) => {
                self.mark_incomplete();
                crate::debug_log::warn("session", format!("注册会话创建通知失败：{err}"));
            }
        }
        list
    }

    pub(super) fn watch(&mut self, id: &str, control: &IAudioSessionControl) {
        if self.sessions.seen(id).is_some() {
            return;
        }
        match unsafe { control.RegisterAudioSessionNotification(&self.events) } {
            Ok(()) => self
                .sessions
                .insert(id, Session(control.clone(), self.events.clone())),
            Err(err) => {
                self.mark_incomplete();
                crate::debug_log::warn("session", format!("注册会话状态通知失败：{err}"));
            }
        }
    }

    pub(super) fn forget(&mut self, id: &str) {
        self.sessions.0.remove(id);
    }
}

pub(super) fn session_list(
    manager: &IAudioSessionManager2,
) -> Result<(IAudioSessionEnumerator, i32)> {
    unsafe {
        let list = manager.GetSessionEnumerator()?;
        let count = list.GetCount()?;
        Ok((list, count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use windows::Win32::Media::Audio::{
        AudioSessionStateActive, AudioSessionStateExpired, AudioSessionStateInactive,
        DisconnectReasonDeviceRemoval,
    };

    #[test]
    fn lifecycle_callbacks_merge_until_scan_and_ignore_volume() {
        let (tx, rx) = channel();
        let mut subs = SessionSubscriptions::new(tx);
        // 直接调用本进程生成的 COM 回调，不连接音频设备。
        unsafe {
            subs.events
                .OnSimpleVolumeChanged(0.2, true, std::ptr::null())
                .unwrap();
            assert!(rx.try_recv().is_err());
            subs.created.OnSessionCreated(None).unwrap();
            assert!(matches!(rx.try_recv(), Ok(SessionCmd::DebouncedRefresh)));
            for state in [
                AudioSessionStateActive,
                AudioSessionStateInactive,
                AudioSessionStateExpired,
            ] {
                subs.events.OnStateChanged(state).unwrap();
                assert!(rx.try_recv().is_err());
                subs.begin();
                subs.events.OnStateChanged(state).unwrap();
                assert!(matches!(rx.try_recv(), Ok(SessionCmd::DebouncedRefresh)));
            }
            subs.begin();
            subs.events
                .OnSessionDisconnected(DisconnectReasonDeviceRemoval)
                .unwrap();
            assert!(matches!(rx.try_recv(), Ok(SessionCmd::DebouncedRefresh)));
        }
    }

    #[test]
    fn only_missing_notifications_trigger_slow_retries() {
        let (tx, _rx) = channel();
        let mut subs = SessionSubscriptions::new(tx);
        let start = Instant::now();
        subs.begin();
        assert!(subs.finish(false).unwrap() >= start + Duration::from_secs(30));
        subs.begin();
        subs.mark_incomplete();
        assert!(subs.finish(true).unwrap() >= start + Duration::from_secs(30));
        subs.begin();
        assert_eq!(subs.finish(true), None);
    }

    #[test]
    fn registry_reuses_live_subscriptions_and_releases_removed_items() {
        let handle = Arc::new(());
        let mut table = Registry(HashMap::new());
        for _ in 0..1000 {
            for id in ["a", "b", "b"] {
                if table.seen(id).is_none() {
                    table.insert(id, handle.clone());
                }
            }
            table.finish();
            assert_eq!(Arc::strong_count(&handle), 3);
            assert!(table.seen("b").is_some());
            table.finish();
            assert_eq!(Arc::strong_count(&handle), 2);
        }
        table.finish();
        assert_eq!(Arc::strong_count(&handle), 1);
    }

    #[test]
    fn hidden_pause_expires_once_and_resume_cancels_deadline() {
        use RawSessionState::{Active, Inactive};

        let start = Instant::now();
        let pause = start + Duration::from_secs(3600);
        let end = pause + INACTIVE_GRACE;
        let playing = transition(Active, None, start);
        assert_eq!(
            transition(Inactive, None, start),
            (SessionState::Inactive, None)
        );
        let grace = transition(Inactive, Some(playing), pause);
        assert_eq!(grace, (SessionState::GracePeriod, Some(end)));
        assert_eq!(
            transition(Inactive, Some(grace), pause + Duration::from_secs(8)),
            grace
        );
        assert_eq!(transition(Active, Some(grace), pause), playing);
        assert_eq!(
            transition(Inactive, Some(grace), end),
            (SessionState::Inactive, None)
        );
    }
}
