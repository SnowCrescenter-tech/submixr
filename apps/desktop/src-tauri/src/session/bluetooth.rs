//! 将已连接的蓝牙音源与独立的 WASAPI 会话实例关联。PID 和进程名都不足以区分共享宿主。

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// WASAPI 可能先于 WinRT 报告播放，也可能直到手机开始播放才创建会话。
const BEFORE_OPEN: Duration = Duration::from_secs(2);
const AFTER_OPEN: Duration = Duration::from_secs(15);

pub(super) struct Candidate<'a> {
    pub(super) id: &'a str,
    pub(super) display: &'a str,
    pub(super) active: bool,
}

#[derive(Default)]
struct Observation {
    appeared: Option<Instant>,
    activated: Option<Instant>,
    inactive_since: Option<Instant>,
    previous_source: bool,
}

#[derive(Default)]
pub(super) struct BluetoothMatcher {
    initialized: bool,
    observations: HashMap<String, Observation>,
    source: Option<(String, Instant)>,
    selected: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Evidence {
    Paused,
    Timing,
    A2dp,
    Device,
}

impl BluetoothMatcher {
    pub(super) fn select(
        &mut self,
        source: Option<(&str, &str)>,
        candidates: &[Candidate<'_>],
        now: Instant,
    ) -> Option<String> {
        let source = source.filter(|(id, _)| !id.is_empty());
        if self.source.as_ref().map(|(id, _)| id.as_str()) != source.map(|(id, _)| id) {
            // 断开或切换时清除上一台设备的时间证据，避免旧实例仍活动时被新设备认领。
            if self.source.is_some() {
                if let Some(old) = self
                    .selected
                    .as_ref()
                    .and_then(|id| self.observations.get_mut(id))
                {
                    old.previous_source = true;
                }
                for seen in self.observations.values_mut() {
                    seen.appeared = None;
                    seen.activated = None;
                }
            }
            self.source = source.map(|(id, _)| (id.to_owned(), now));
            self.selected = None;
        }

        let mut previous = std::mem::take(&mut self.observations);
        let mut best = None;
        let mut winner = None;
        for c in candidates.iter().filter(|c| !c.id.is_empty()) {
            // 首次枚举仅建立基线。连接前已在播放的服务不能因为恰好只有一个就被认作手机。
            let (id, mut seen) = previous.remove_entry(c.id).unwrap_or_else(|| {
                let observation = Observation {
                    appeared: self.initialized.then_some(now),
                    ..Default::default()
                };
                (c.id.to_owned(), observation)
            });
            if c.active {
                if seen.inactive_since.take().is_some() {
                    seen.activated = Some(now);
                    seen.previous_source = false;
                }
            } else {
                seen.inactive_since.get_or_insert(now);
            }
            let seen = self.observations.entry(id).or_insert(seen);
            let (Some((_, name)), Some((_, opened))) = (source, &self.source) else {
                continue;
            };
            let selected = self.selected.as_deref() == Some(c.id);
            let Some(evidence) = classify(c, seen, name, selected, *opened) else {
                continue;
            };
            // 相同置信度时不依赖枚举顺序，更不能将多个宿主的音量绑定在一起。
            if best.is_none_or(|old| evidence > old) {
                best = Some(evidence);
                winner = Some(c.id);
            } else if best == Some(evidence) {
                winner = None;
            }
        }
        self.initialized = true;
        if self.selected.as_deref() != winner {
            let reason = match (winner, best) {
                (Some(_), Some(Evidence::Device)) => "设备名匹配",
                (Some(_), Some(Evidence::A2dp)) => "蓝牙媒体标识匹配",
                (Some(_), Some(Evidence::Timing)) => "连接附近唯一新增或激活的匿名服务会话",
                (None, Some(_)) => "多个会话符合条件，取消关联",
                _ => "会话已失效",
            };
            crate::debug_log::info("bt", format!("蓝牙会话识别结果为{reason}"));
            self.selected = winner.map(str::to_owned);
        }
        self.selected.clone()
    }
}

fn classify(
    candidate: &Candidate<'_>,
    seen: &Observation,
    name: &str,
    selected: bool,
    opened: Instant,
) -> Option<Evidence> {
    if seen.inactive_since.is_some() {
        // 手机暂停后同一会话仍可调音，只有再次激活才把它的端点显示为实际输出。
        return selected.then_some(Evidence::Paused);
    }

    let display = candidate.display.trim().to_ascii_lowercase();
    let name = name.trim().to_ascii_lowercase();
    // 部分系统在名称外加括号或蓝牙前缀。仅接受完整字段，避免把「手机」匹配到「工作手机」。
    if !name.is_empty()
        && display
            .split(['(', ')', '（', '）', '[', ']', '【', '】', ':', '：', '|'])
            .any(|field| field.trim() == name)
    {
        return Some(Evidence::Device);
    }
    if display.contains("a2dp")
        || display.contains("bluetooth audio receiver")
        || display.contains("蓝牙音频接收")
    {
        return (!seen.previous_source).then_some(Evidence::A2dp);
    }
    // 有明确的其他用途时，单凭出现时间绝不覆盖其名称。
    if !matches!(
        display.as_str(),
        "" | "svchost" | "svchost.exe" | "host process for windows services" | "windows 服务主进程"
    ) {
        return None;
    }
    // 新会话可能在建链时处于待机，过一段时间才播放，故同时保留首次出现与激活时间。
    let near_open = |at: Instant| {
        opened.saturating_duration_since(at) <= BEFORE_OPEN
            && at.saturating_duration_since(opened) <= AFTER_OPEN
    };
    (selected || seen.appeared.is_some_and(near_open) || seen.activated.is_some_and(near_open))
        .then_some(Evidence::Timing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: Option<(&str, &str)> = Some(("phone-1", "测试手机"));

    fn session(id: &str) -> Candidate<'_> {
        Candidate {
            id,
            display: "",
            active: true,
        }
    }

    #[test]
    fn explicit_device_beats_profile_and_profile_beats_timing() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        m.select(None, &[], now);
        let mut rows = [
            session("新服务"),
            Candidate {
                display: "A2DP Sink",
                ..session("蓝牙")
            },
            Candidate {
                display: "测试手机",
                ..session("设备")
            },
        ];
        assert_eq!(m.select(PHONE, &rows[..2], now).as_deref(), Some("蓝牙"));
        assert_eq!(m.select(PHONE, &rows, now).as_deref(), Some("设备"));
        rows[1].display = "A2DP（测试手机）";
        assert_eq!(m.select(PHONE, &rows, now), None);
        rows.reverse();
        assert_eq!(m.select(PHONE, &rows, now), None);
    }

    #[test]
    fn decorated_device_name_takes_priority_over_similar_names() {
        let mut m = BluetoothMatcher::default();
        let rows = [
            Candidate {
                display: "A2DP（工作测试手机）",
                ..session("无关")
            },
            Candidate {
                display: "Bluetooth (测试手机)",
                ..session("设备")
            },
        ];
        assert_eq!(
            m.select(PHONE, &rows, Instant::now()).as_deref(),
            Some("设备")
        );
    }

    #[test]
    fn ignores_preexisting_and_unrelated_services() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        assert_eq!(m.select(PHONE, &[session("原有")], now), None);
        let rows = [
            session("原有"),
            Candidate {
                display: "语音提示",
                ..session("系统")
            },
        ];
        assert_eq!(m.select(PHONE, &rows, now), None);
        assert_eq!(
            m.select(
                PHONE,
                &[session("超时")],
                now + AFTER_OPEN + Duration::from_secs(1)
            ),
            None
        );
    }

    #[test]
    fn accepts_late_connection_event_and_rejects_ambiguous_changes() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        m.select(None, &[], now);
        m.select(None, &[session("提前")], now);
        let opened = now + Duration::from_millis(600);
        assert_eq!(
            m.select(PHONE, &[session("提前")], opened).as_deref(),
            Some("提前")
        );
        assert_eq!(
            m.select(PHONE, &[session("提前"), session("同时")], opened),
            None
        );
    }

    #[test]
    fn inactive_session_can_start_after_pairing_and_survive_a_pause() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        let paused = [Candidate {
            active: false,
            ..session("手机")
        }];
        m.select(None, &paused, now);
        assert_eq!(m.select(PHONE, &paused, now), None);
        let start = now + Duration::from_secs(8);
        assert_eq!(
            m.select(PHONE, &[session("手机")], start).as_deref(),
            Some("手机")
        );
        assert_eq!(m.select(PHONE, &paused, start).as_deref(), Some("手机"));
        assert_eq!(
            m.select(PHONE, &paused, start + AFTER_OPEN).as_deref(),
            Some("手机")
        );
        assert_eq!(
            m.select(PHONE, &[session("手机")], start + AFTER_OPEN * 2)
                .as_deref(),
            Some("手机")
        );
    }

    #[test]
    fn old_profile_marker_does_not_override_the_new_device() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        let rows = [
            Candidate {
                display: "A2DP Sink",
                ..session("旧")
            },
            session("新"),
        ];
        assert_eq!(m.select(PHONE, &rows[..1], now).as_deref(), Some("旧"));
        assert_eq!(
            m.select(Some(("phone-2", "平板")), &rows, now).as_deref(),
            Some("新")
        );
    }

    #[test]
    fn new_idle_session_can_start_later_and_disconnect_clears_binding() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        m.select(None, &[], now);
        m.select(
            PHONE,
            &[Candidate {
                active: false,
                ..session("手机")
            }],
            now,
        );
        let start = now + Duration::from_secs(45);
        let rows = [session("手机")];
        assert_eq!(m.select(PHONE, &rows, start).as_deref(), Some("手机"));
        assert_eq!(m.select(None, &rows, start), None);
        assert_eq!(m.select(PHONE, &rows, start), None);
    }

    #[test]
    fn switching_sources_does_not_transfer_the_old_session() {
        let mut m = BluetoothMatcher::default();
        let now = Instant::now();
        m.select(None, &[], now);
        let rows = [session("旧"), session("新")];
        assert_eq!(m.select(PHONE, &rows[..1], now).as_deref(), Some("旧"));
        assert_eq!(
            m.select(Some(("phone-2", "平板")), &rows, now).as_deref(),
            Some("新")
        );
    }
}
