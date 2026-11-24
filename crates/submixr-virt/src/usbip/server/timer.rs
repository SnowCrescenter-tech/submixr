//! 系统高精度定时器守卫、等时在飞并发闸门与可中断定时等待工具。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::Instant;

use super::config::{lock, WAIT_CHUNK};

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

/// 进程存在活跃 USB/IP 连接期间申请 1ms 系统定时器精度，避免 Windows 默认 15.6ms 节拍拖慢等时恢复节奏。
pub(super) struct WinTimerGuard {
    #[cfg(windows)]
    active: bool,
}

impl WinTimerGuard {
    pub(super) fn acquire() -> Self {
        #[cfg(windows)]
        {
            // SAFETY: 与 `timeEndPeriod(1)` 成对调用 `winmm` 多媒体定时器接口。
            let rc = unsafe { timeBeginPeriod(1) };
            return Self { active: rc == 0 };
        }
        #[cfg(not(windows))]
        Self {}
    }
}

impl Drop for WinTimerGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.active {
            // SAFETY: 仅在 `timeBeginPeriod(1)` 成功返回 `0` 时配对释放。
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

/// 等时 URB 并发闸门：通过背压限制同时在飞的工作线程数。
#[derive(Debug)]
pub(super) struct InflightGate {
    limit: usize,
    in_flight: Mutex<usize>,
    available: Condvar,
}

impl InflightGate {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            in_flight: Mutex::new(0),
            available: Condvar::new(),
        }
    }

    pub(super) fn acquire(&self) {
        let mut in_flight = lock(&self.in_flight);
        while *in_flight >= self.limit {
            in_flight = match self.available.wait(in_flight) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        *in_flight += 1;
    }

    pub(super) fn release(&self) {
        let mut in_flight = lock(&self.in_flight);
        *in_flight = in_flight.saturating_sub(1);
        self.available.notify_one();
    }
}

/// 等到指定绝对时刻，期间可被 UNLINK（`cancel`）或服务关机（`shutdown`）提前打断。
pub(super) fn wait_until(deadline: Instant, cancel: &AtomicBool, shutdown: &AtomicBool) -> bool {
    loop {
        if cancel.load(Ordering::SeqCst) || shutdown.load(Ordering::SeqCst) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        thread::sleep((deadline - now).min(WAIT_CHUNK));
    }
}
