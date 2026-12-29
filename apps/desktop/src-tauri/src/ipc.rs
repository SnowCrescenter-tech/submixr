//! 电平遥测：PRD §5.6 紧凑二进制帧
//!
//! # 协议（小端）
//!
//! | 偏移 | 类型 | 含义 |
//! |---|---|---|
//! | 0..4 | u32 LE | 帧序号 |
//! | 4..8 | f32 LE | 当前窗口监测的输出峰值 |
//! | 8..12 | f32 LE | 当前窗口监测的麦克风峰值 |
//! | 12..16 | u32 LE | 活跃条目数 N |
//! | 16..16+8N | [u32, f32] × N | 会话 Hash ID + 峰值 |
//!
//! # 为什么用二进制而不是 JSON
//!
//! 两窗共用 20 Hz 采样周期。二进制帧前端只需一次 `DataView` 读取。
//!
//! # 按需取帧
//!
//! 仅可见且挂载电平条的窗口取帧。会话线程合并两窗的相邻请求，
//! 在取走时直接编码该窗口的端点与会话峰值，无需定时投递线程和待取帧缓存。

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;

use crate::runtime_util::lock_unpoison;
use crate::session::{MeterSample, MeterWindow, SessionHandle, METER_TICK_MS};
use crate::window::{PopoverState, WindowManager};

fn encode_frame(seq: u32, output: f32, mic: f32, sessions: &[(u32, f32)]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(16 + 8 * sessions.len());
    buf.extend_from_slice(&seq.to_le_bytes());
    buf.extend_from_slice(&output.to_le_bytes());
    buf.extend_from_slice(&mic.to_le_bytes());
    buf.extend_from_slice(&(sessions.len() as u32).to_le_bytes());
    for (hash, peak) in sessions {
        buf.extend_from_slice(&hash.to_le_bytes());
        buf.extend_from_slice(&peak.to_le_bytes());
    }
    buf
}

#[derive(Default)]
struct Readers {
    workspace: Option<u32>,
    popover: Option<u32>,
    delivered: u64,
}

/// 遥测只保留两个消费游标，避免窗口彼此抢帧或重复编码同一样本。
pub struct Telemetry {
    enabled: bool,
    readers: Mutex<Readers>,
}

impl Telemetry {
    pub fn with_enabled(enabled: bool) -> Self {
        Self {
            enabled,
            readers: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_enabled(true)
    }

    pub async fn poll(
        &self,
        sessions: &SessionHandle,
        wm: &WindowManager,
        window: MeterWindow,
        fresh: bool,
    ) -> Option<Vec<u8>> {
        let visible = || match window {
            MeterWindow::Workspace => wm.is_workspace_visible(),
            MeterWindow::Popover => wm.state() != PopoverState::Hidden,
        };
        if !self.enabled || !visible() {
            return None;
        }
        sessions
            .read_meters(fresh, |sample| {
                // 等待 COM 线程期间窗口可能已收起。
                if !visible() {
                    return None;
                }
                self.take(window, sample)
            })
            .await
    }

    fn take(&self, window: MeterWindow, sample: &MeterSample) -> Option<Vec<u8>> {
        if sample.sampled_at?.elapsed() > Duration::from_millis(METER_TICK_MS * 2) {
            return None;
        }
        let mut readers = lock_unpoison(&self.readers);
        let (last, output, mic) = match window {
            MeterWindow::Workspace => (&mut readers.workspace, sample.output_peak, sample.mic_peak),
            MeterWindow::Popover => (
                &mut readers.popover,
                sample.popover_output_peak,
                sample.popover_mic_peak,
            ),
        };
        if *last == Some(sample.seq) {
            return None;
        }
        *last = Some(sample.seq);
        readers.delivered += 1;
        drop(readers);
        Some(encode_frame(sample.seq, output, mic, &sample.sessions))
    }

    pub fn stats(&self) -> TelemetryStats {
        // 保留原诊断协议。现在只为成功取帧的窗口编码，不存在待消费队列。
        let delivered = lock_unpoison(&self.readers).delivered;
        TelemetryStats {
            frames_sent: delivered,
            frames_taken: delivered,
            frames_overwritten: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct TelemetryStats {
    pub frames_sent: u64,
    pub frames_taken: u64,
    pub frames_overwritten: u64,
}

/// 给前端轮询的宿主信息（首帧 / 热窗耗时，验收用）。
#[derive(Debug, Clone, Serialize)]
pub struct HostPerf {
    /// 冷启动首帧（ms），0 表示未测到
    pub cold_start_ms: u64,
    /// 热窗 show() 耗时（微秒）
    pub warm_show_us: u64,
    /// 抽屉是否展开
    pub drawer_expanded: bool,
    /// 浮窗是否可见
    pub visible: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 协议往返测试持有完整帧，正式取帧直接借用会话快照。
    #[derive(Debug, Clone, Default)]
    pub struct MeterFrame {
        /// 帧序号
        pub seq: u32,
        /// 当前输出峰值（线性 0.0–1.0）
        pub output_peak: f32,
        /// 当前麦克风峰值
        pub mic_peak: f32,
        /// 各会话峰值
        pub sessions: Vec<(u32, f32)>,
    }

    impl MeterFrame {
        /// 编码成 PRD §5.6 约定的紧凑二进制。
        pub fn encode(&self) -> Vec<u8> {
            encode_frame(self.seq, self.output_peak, self.mic_peak, &self.sessions)
        }

        /// 解码（单测 / 调试用，对应前端 `telemetry.ts`）。
        pub fn decode(buf: &[u8]) -> Option<Self> {
            if buf.len() < 16 {
                return None;
            }
            let seq = u32::from_le_bytes(buf[0..4].try_into().ok()?);
            let output_peak = f32::from_le_bytes(buf[4..8].try_into().ok()?);
            let mic_peak = f32::from_le_bytes(buf[8..12].try_into().ok()?);
            let n = u32::from_le_bytes(buf[12..16].try_into().ok()?) as usize;
            if buf.len() < 16 + 8 * n {
                return None;
            }
            let mut sessions = Vec::with_capacity(n);
            for i in 0..n {
                let off = 16 + 8 * i;
                let hash = u32::from_le_bytes(buf[off..off + 4].try_into().ok()?);
                let peak = f32::from_le_bytes(buf[off + 4..off + 8].try_into().ok()?);
                sessions.push((hash, peak));
            }
            Some(Self {
                seq,
                output_peak,
                mic_peak,
                sessions,
            })
        }
    }

    #[test]
    fn two_windows_read_the_same_sequence_independently() {
        let telemetry = Telemetry::new();
        let mut workspace = Vec::new();
        let mut popover = Vec::new();
        for seq in 0..8 {
            let meters = MeterSample {
                seq,
                sampled_at: Some(std::time::Instant::now()),
                output_peak: 0.75,
                popover_output_peak: 0.25,
                sessions: vec![(42, 0.5)],
                ..Default::default()
            };
            let ws = MeterFrame::decode(&telemetry.take(MeterWindow::Workspace, &meters).unwrap())
                .unwrap();
            let pop = MeterFrame::decode(&telemetry.take(MeterWindow::Popover, &meters).unwrap())
                .unwrap();
            assert_eq!((ws.output_peak, pop.output_peak), (0.75, 0.25));
            assert_eq!(ws.sessions, pop.sessions);
            workspace.push(ws.seq);
            popover.push(pop.seq);
        }
        assert_eq!(workspace, (0..8).collect::<Vec<_>>());
        assert_eq!(workspace, popover);
        assert_eq!(telemetry.stats().frames_overwritten, 0);
    }

    #[test]
    fn slow_window_never_blocks_other_reader_or_replays_hidden_frames() {
        let telemetry = Telemetry::new();
        let ws = MeterWindow::from_label("workspace").unwrap();
        let pop = MeterWindow::from_label("popover").unwrap();
        assert!(MeterWindow::from_label("tray-menu").is_none());
        let mut sample = MeterSample::default();
        assert!(telemetry.take(ws, &sample).is_none());
        for seq in [u32::MAX - 1, u32::MAX, 0, 1] {
            sample.seq = seq;
            sample.sampled_at = Some(std::time::Instant::now());
            let bytes = telemetry.take(pop, &sample).unwrap();
            assert_eq!(MeterFrame::decode(&bytes).unwrap().seq, seq);
            assert!(telemetry.take(pop, &sample).is_none());
        }
        let bytes = telemetry.take(ws, &sample).unwrap();
        assert_eq!(MeterFrame::decode(&bytes).unwrap().seq, 1);
        sample.seq += 1;
        sample.sampled_at = Some(std::time::Instant::now() - Duration::from_secs(1));
        assert!(telemetry.take(ws, &sample).is_none());
        assert!(telemetry.take(pop, &sample).is_none());
        assert_eq!(telemetry.stats().frames_sent, 5);
    }

    #[test]
    fn frame_roundtrip() {
        let f = MeterFrame {
            seq: 42,
            output_peak: 0.5,
            mic_peak: 0.25,
            sessions: vec![(0xdead_beef, 0.75), (1, 0.125)],
        };
        let bytes = f.encode();
        assert_eq!(bytes.len(), 16 + 8 * 2);

        let back = MeterFrame::decode(&bytes).expect("可解码");
        assert_eq!(back.seq, 42);
        assert!((back.output_peak - 0.5).abs() < 1e-6);
        assert_eq!(back.sessions.len(), 2);
        assert_eq!(back.sessions[0].0, 0xdead_beef);
    }

    #[test]
    fn frame_matches_prd_layout() {
        // 逐字节核对 PRD §5.6 偏移表
        let f = MeterFrame {
            seq: 1,
            output_peak: 2.0,
            mic_peak: 3.0,
            sessions: vec![(4, 5.0)],
        };
        let b = f.encode();
        assert_eq!(&b[0..4], &1u32.to_le_bytes());
        assert_eq!(&b[4..8], &2.0f32.to_le_bytes());
        assert_eq!(&b[8..12], &3.0f32.to_le_bytes());
        assert_eq!(&b[12..16], &1u32.to_le_bytes());
        assert_eq!(&b[16..20], &4u32.to_le_bytes());
        assert_eq!(&b[20..24], &5.0f32.to_le_bytes());
    }

    #[test]
    fn decode_rejects_truncated() {
        assert!(MeterFrame::decode(&[0u8; 8]).is_none());
        // 声明 N=2 但只有 1 条
        let mut b = vec![0u8; 16];
        b[12..16].copy_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&[0u8; 8]);
        assert!(MeterFrame::decode(&b).is_none());
    }

    #[test]
    fn only_requested_frames_are_encoded() {
        let telemetry = Telemetry::new();
        let mut meters = MeterSample {
            output_peak: 0.73,
            mic_peak: 0.21,
            sessions: vec![(0xabc, 0.55)],
            ..Default::default()
        };
        for seq in 0..5 {
            meters.seq = seq;
            meters.sampled_at = Some(std::time::Instant::now());
        }
        assert_eq!(telemetry.stats().frames_sent, 0);
        let bytes = telemetry
            .take(MeterWindow::Workspace, &meters)
            .expect("有帧");
        assert!(telemetry.take(MeterWindow::Workspace, &meters).is_none());
        let stats = telemetry.stats();
        assert_eq!(
            (
                stats.frames_sent,
                stats.frames_taken,
                stats.frames_overwritten
            ),
            (1, 1, 0)
        );
        let f = MeterFrame::decode(&bytes).expect("可解码");
        assert!(f.output_peak > 0.0, "输出峰值不能是 0");
        assert!(f.mic_peak > 0.0, "麦克风峰值不能是 0");
        assert!((f.output_peak - 0.73).abs() < 1e-6);
        assert!((f.sessions[0].1 - 0.55).abs() < 1e-6);
    }

    #[test]
    fn frame_peaks_stay_in_unit_range_after_clamp() {
        // push 路径会对每个值 clamp(0.0, 1.0)。验证 clamp 后的编码仍合法。
        let raw = [(-0.3f32, -1.0f32, -0.5f32), (1.7f32, 2.0f32, 3.0f32)];
        for (o, m, s) in raw {
            let f = MeterFrame {
                seq: 0,
                output_peak: o.clamp(0.0, 1.0),
                mic_peak: m.clamp(0.0, 1.0),
                sessions: vec![(1, s.clamp(0.0, 1.0))],
            };
            let back = MeterFrame::decode(&f.encode()).expect("可解码");
            for v in [back.output_peak, back.mic_peak, back.sessions[0].1] {
                assert!((0.0..=1.0).contains(&v), "峰值越界：{v}");
            }
        }
    }

    #[test]
    fn frame_session_hashes_match_app_rows() {
        // 帧里的 hash 必须与 `AppRow.hash`（= `AggregatedApp::primary_hash`）一致，
        // 否则前端把峰值对不到行上。
        let f = MeterFrame {
            seq: 0,
            output_peak: 0.1,
            mic_peak: 0.1,
            sessions: vec![(0xd7a97698, 0.42), (0x84eb0b2d, 0.0)],
        };
        let back = MeterFrame::decode(&f.encode()).expect("可解码");
        assert_eq!(back.sessions[0].0, 0xd7a97698, "必须原样往返");
        assert_eq!(back.sessions.len(), 2);
    }
}

// ===========================================================================
// M4：单应用定向路由 IPC
// ===========================================================================

/// 定向路由结果（镜像前端 `RouteResult`）。
#[derive(Debug, Clone, Serialize)]
pub struct RouteResult {
    /// 是否写入成功
    pub ok: bool,
    /// 是否发生降级（用户选的设备不在线）
    pub degraded: bool,
    /// 实际使用的端点
    pub endpoint_id: String,
    /// 降级时原本想要的设备名
    pub wanted_label: Option<String>,
    /// **必须展示给用户的提示**
    ///
    /// # 为什么要这个字段
    ///
    /// M4 实测确认：`SetPersistedDefaultAudioEndpoint` 只写**持久化偏好**，
    /// 不迁移已在播放的流。若不提示，用户点了"切到耳机"但音乐还在扬声器里，
    /// 会认为功能坏了。
    ///
    /// 采用「后端生成提示文本 + 前端原样展示」的方式，避免前后端对语义理解不一致。
    pub notice: String,
}

/// 通路 B 支持情况（镜像前端 `RouteSupport`）。
#[derive(Debug, Clone, Serialize)]
pub struct RouteSupport {
    /// 是否可用
    pub available: bool,
    /// 命中的 IID
    pub iid: Option<String>,
    /// 变体描述
    pub variant: Option<String>,
    /// 不可用时的原因（**不静默降级**）
    pub reason: Option<String>,
    /// USB/IP 虚拟音频驱动是否已安装。
    ///
    /// `false` 时下列功能不可用，UI 必须**说明原因**而不是只说"不可用"：
    /// * 同音源多设备输出
    /// * 虚拟麦克风降噪
    ///
    /// 注意：单应用音量/静音、换设备、EQ 三项 **不依赖它**，全部可用。
    #[serde(default)]
    pub usbip_driver_installed: bool,
}

/// 某应用记住的路由（镜像前端 `AppRouteInfo`）。
#[derive(Debug, Clone, Serialize)]
pub struct AppRouteInfo {
    /// exe 名
    pub exe_name: String,
    /// 端点 ID
    pub endpoint_id: String,
    /// 端点友好名
    pub endpoint_label: String,
    /// 该设备当前是否在线
    pub online: bool,
    /// 当前是否处于降级状态
    pub degraded: bool,
}
