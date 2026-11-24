//! 并发锁、可中断定时睡眠等通用运行时辅助。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// 获取互斥锁并在前序持有线程 panic 时自动解除中毒继续使用，避免单点异常拖垮控制面。
pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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
