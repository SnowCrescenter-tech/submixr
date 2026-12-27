//! 系统高精度定时器守卫与等时在飞并发闸门工具。

use std::sync::{Condvar, Mutex};

use super::config::lock;

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

/// 仅在等时音频流活跃期按需申请 1ms 系统定时器精度，空闲后立即归还系统默认节拍。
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

/// 等时 URB 并发闸门：通过背压限制同时在飞的 URB 数量。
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
