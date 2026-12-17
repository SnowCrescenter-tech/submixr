//! 并发锁、可中断定时睡眠等通用运行时辅助。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// 获取互斥锁并在前序持有线程 panic 时自动解除中毒继续使用，避免单点异常拖垮控制面。
pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 可被停止标志随时打断的分片睡眠，确保 `stop()` 能在单个切片粒度内即时返回。
pub fn sleep_interruptible(stop: &AtomicBool, total: Duration, slice: Duration) {
    if total.is_zero() {
        return;
    }
    let slice = slice.max(Duration::from_millis(1));
    let mut elapsed = Duration::ZERO;
    while elapsed < total && !stop.load(Ordering::Relaxed) {
        let step = (total - elapsed).min(slice);
        std::thread::sleep(step);
        elapsed += step;
    }
}

/// 设备、会话和渲染线程共用一个容量为 1 的通知通道。
/// 事件详情由各自的序号或状态保存，等待前到达的通知也不会丢失。
#[derive(Debug, Default)]
pub(crate) struct RouteWake(std::sync::OnceLock<std::sync::mpsc::SyncSender<()>>);

impl RouteWake {
    pub(crate) fn bind(&self, tx: std::sync::mpsc::SyncSender<()>) {
        // 路由监视器与应用同生命周期，每个事件源只绑定一次。
        let _ = self.0.set(tx);
    }

    pub(crate) fn notify(&self) {
        if let Some(tx) = self.0.get() {
            // 通道满时已有待处理通知，回调线程无需等待。
            let _ = tx.try_send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RouteWake;
    use std::sync::mpsc::{sync_channel, TryRecvError};

    #[test]
    fn route_wake_keeps_early_events_and_coalesces_bursts() {
        let wake = RouteWake::default();
        let (tx, rx) = sync_channel(1);
        wake.bind(tx);
        for _ in 0..100 {
            wake.notify();
        }
        assert_eq!(rx.try_recv(), Ok(()));
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
        wake.notify();
        assert_eq!(rx.try_recv(), Ok(()));
    }
}
