//! USB 挂载与 WASAPI 注册是两个事件。每次挂载只安排一次超时复查。

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::runtime_util::{lock_unpoison, RouteWake};

const GRACE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct RegistrationWatch {
    // 保留已就绪或已告警的槽位，避免其他通道变化时重新启动计时。
    attached: Mutex<HashMap<usize, Option<Instant>>>,
    pub(crate) wake: RouteWake,
}

impl RegistrationWatch {
    pub(crate) fn reset(&self) {
        lock_unpoison(&self.attached).clear();
    }

    pub(crate) fn update(&self, attached: &BTreeSet<usize>, now: Instant) {
        let mut slots = lock_unpoison(&self.attached);
        slots.retain(|i, _| attached.contains(i));
        for &idx in attached.range(..crate::app_settings::MAX_CABLE_COUNT) {
            slots.entry(idx).or_insert(Some(now + GRACE));
        }
        drop(slots);
        self.wake.notify();
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        lock_unpoison(&self.attached)
            .values()
            .flatten()
            .copied()
            .min()
    }

    pub(crate) fn observe(&self, endpoints: &HashMap<usize, String>, now: Instant) {
        for (&idx, deadline) in lock_unpoison(&self.attached).iter_mut() {
            if endpoints.contains_key(&idx) {
                *deadline = None;
            } else if deadline.is_some_and(|at| now >= at) {
                *deadline = None;
                crate::debug_log::warn(
                    "route",
                    format!(
                        "虚拟通道 {:02} 挂载 5 秒后仍未在 WASAPI 注册，继续等待设备通知",
                        idx + 1
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_and_expired_slots_only_rearm_after_detach() {
        let now = Instant::now();
        let watch = RegistrationWatch::default();
        watch.update(&BTreeSet::from([0]), now);
        watch.observe(&HashMap::new(), now + Duration::from_secs(3));
        assert_eq!(watch.deadline(), Some(now + GRACE));
        watch.observe(
            &HashMap::from([(0, "已就绪".into())]),
            now + Duration::from_secs(4),
        );
        assert_eq!(watch.deadline(), None);
        watch.update(&BTreeSet::from([0, 1]), now + GRACE);
        assert_eq!(watch.deadline(), Some(now + GRACE * 2));
        watch.observe(&HashMap::new(), now + GRACE * 2);
        watch.update(&BTreeSet::from([0, 1]), now + GRACE * 3);
        assert_eq!(watch.deadline(), None);
        watch.update(&BTreeSet::from([0]), now + GRACE * 3);
        watch.update(&BTreeSet::from([0, 1]), now + GRACE * 4);
        assert_eq!(watch.deadline(), Some(now + GRACE * 5));
    }
}
