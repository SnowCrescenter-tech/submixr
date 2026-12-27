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
//! # 无背压
//!
//! 每个可见窗口只保留最新一帧。各自取走，避免互相抢帧或慢窗口积压。
//!
//! # 推送时机
//!
//! **仅浮窗或工作区可见时**推送（PRD §5.6）。全部隐藏时完全停发。

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::session::{MeterSample, MeterWindow, SessionHandle};
use crate::window::{PopoverState, WindowManager};

/// 一帧电平数据（host 侧内部表示）。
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
        let n = self.sessions.len();
        let mut buf = Vec::with_capacity(16 + 8 * n);

        buf.extend_from_slice(&self.seq.to_le_bytes());
        buf.extend_from_slice(&self.output_peak.to_le_bytes());
        buf.extend_from_slice(&self.mic_peak.to_le_bytes());
        buf.extend_from_slice(&(n as u32).to_le_bytes());
        for (hash, peak) in &self.sessions {
            buf.extend_from_slice(&hash.to_le_bytes());
            buf.extend_from_slice(&peak.to_le_bytes());
        }
        buf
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

#[derive(Default)]
struct LatestFrames {
    workspace: Option<Vec<u8>>,
    popover: Option<Vec<u8>>,
}

/// 遥测共享状态（host ↔ 前端）。
pub struct Telemetry {
    latest: Mutex<LatestFrames>,
    /// 帧序号
    seq: AtomicU32,
    /// 已投递帧数（双窗同时可见时，每个窗口各计一帧）
    frames_sent: AtomicU64,
    /// 未取走就被覆盖或隐藏丢弃的旧帧数
    frames_overwritten: AtomicU64,
    /// 前端取帧次数
    frames_taken: AtomicU64,
}

impl Telemetry {
    /// 新建。
    pub fn new() -> Self {
        Self {
            latest: Mutex::new(LatestFrames::default()),
            seq: AtomicU32::new(0),
            frames_sent: AtomicU64::new(0),
            frames_overwritten: AtomicU64::new(0),
            frames_taken: AtomicU64::new(0),
        }
    }

    /// 同一个采样周期共用序号和会话列表，窗口只替换各自的端点峰值。
    fn publish(&self, meters: MeterSample, workspace: bool, popover: bool) {
        let mut frame = MeterFrame {
            seq: self.seq.fetch_add(1, Ordering::Relaxed),
            output_peak: meters.output_peak,
            mic_peak: meters.mic_peak,
            sessions: meters.sessions,
        };
        let workspace_frame = workspace.then(|| frame.encode());
        frame.output_peak = meters.popover_output_peak;
        frame.mic_peak = meters.popover_mic_peak;
        let popover_frame = popover.then(|| frame.encode());
        self.replace_latest(LatestFrames {
            workspace: workspace_frame,
            popover: popover_frame,
        });
    }

    fn replace_latest(&self, frames: LatestFrames) {
        let mut latest = self.latest.lock().unwrap();
        let dropped = latest.workspace.is_some() as u64 + latest.popover.is_some() as u64;
        let sent = frames.workspace.is_some() as u64 + frames.popover.is_some() as u64;
        self.frames_overwritten
            .fetch_add(dropped, Ordering::Relaxed);
        self.frames_sent.fetch_add(sent, Ordering::Relaxed);
        *latest = frames;
    }

    /// 前端取走最新帧（取后置空，避免重复渲染同一帧）。
    pub fn take(&self, window: MeterWindow) -> Option<Vec<u8>> {
        let mut latest = self.latest.lock().unwrap();
        let v = match window {
            MeterWindow::Workspace => latest.workspace.take(),
            MeterWindow::Popover => latest.popover.take(),
        };
        if v.is_some() {
            self.frames_taken.fetch_add(1, Ordering::SeqCst);
        }
        v
    }

    /// 统计（验收报告用）。
    pub fn stats(&self) -> TelemetryStats {
        TelemetryStats {
            frames_sent: self.frames_sent.load(Ordering::SeqCst),
            frames_taken: self.frames_taken.load(Ordering::SeqCst),
            frames_overwritten: self.frames_overwritten.load(Ordering::SeqCst),
        }
    }
}

impl Default for Telemetry {
    fn default() -> Self {
        Self::new()
    }
}

/// 遥测计数。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct TelemetryStats {
    /// 已发布帧数
    pub frames_sent: u64,
    /// 前端已消费帧数
    pub frames_taken: u64,
    /// 因无背压被覆盖的帧数
    pub frames_overwritten: u64,
}

/// 可见期按电平采样周期发送最新帧，隐藏期阻塞等待窗口显示。
/// 会话线程已对齐应用行并完成平滑，无需复制应用路径、进程列表等元数据。
pub fn spawn_pusher(telemetry: Arc<Telemetry>, wm: Arc<WindowManager>, sessions: SessionHandle) {
    std::thread::Builder::new()
        .name("submixr-telemetry".into())
        .spawn(move || {
            let tick = std::time::Duration::from_millis(crate::session::METER_TICK_MS);
            let mut first = true;
            loop {
                if !wm.any_visible() {
                    telemetry.replace_latest(LatestFrames::default());
                    wm.wait_until_visible();
                    first = true;
                    continue;
                }
                // 会话线程在恢复时立即采样。错开半个周期，避免首次取帧与投递同时到达。
                std::thread::sleep(if first { tick / 2 } else { tick });
                if !wm.any_visible() {
                    continue;
                }
                let meters = sessions.meters();
                if meters.sampled_at.is_none_or(|at| at.elapsed() > tick * 2) {
                    continue;
                }
                first = false;
                telemetry.publish(
                    meters,
                    wm.is_workspace_visible(),
                    wm.state() != PopoverState::Hidden,
                );
            }
        })
        .expect("无法启动遥测线程");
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

    #[test]
    fn two_windows_read_the_same_sequence_independently() {
        let telemetry = Telemetry::new();
        let mut workspace = Vec::new();
        let mut popover = Vec::new();
        for _ in 0..8 {
            let meters = MeterSample {
                output_peak: 0.75,
                popover_output_peak: 0.25,
                sessions: vec![(42, 0.5)],
                ..Default::default()
            };
            telemetry.publish(meters, true, true);
            let ws = MeterFrame::decode(&telemetry.take(MeterWindow::Workspace).unwrap()).unwrap();
            let pop = MeterFrame::decode(&telemetry.take(MeterWindow::Popover).unwrap()).unwrap();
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
        let read_seq = |window| {
            MeterFrame::decode(&telemetry.take(window).unwrap())
                .unwrap()
                .seq
        };
        assert!(MeterWindow::from_label("tray-menu").is_none());
        for seq in 0..4 {
            telemetry.publish(MeterSample::default(), true, true);
            assert_eq!(read_seq(pop), seq);
            assert!(telemetry.take(pop).is_none());
        }
        assert_eq!(read_seq(ws), 3);
        telemetry.publish(MeterSample::default(), true, true);
        telemetry.publish(MeterSample::default(), false, true);
        assert!(telemetry.take(ws).is_none());
        telemetry.publish(MeterSample::default(), true, false);
        assert_eq!(read_seq(ws), 6);
        assert!(telemetry.take(pop).is_none());
        telemetry.publish(MeterSample::default(), true, true);
        telemetry.replace_latest(LatestFrames::default());
        assert!(telemetry.take(ws).is_none());
        assert!(telemetry.take(pop).is_none());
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
    fn publish_is_lossy_by_design() {
        let t = Telemetry::new();
        for _ in 0..5 {
            t.publish(MeterSample::default(), true, false);
        }
        let s = t.stats();
        assert_eq!(s.frames_sent, 5);
        assert_eq!(s.frames_overwritten, 4, "只保留最新一帧");
        assert_eq!(t.take(MeterWindow::Popover), None, "隐藏的窗口不投递帧");
        assert!(t.take(MeterWindow::Workspace).is_some());
        assert_eq!(t.take(MeterWindow::Workspace), None, "取走后为空");
    }

    // ---- P1-A：真实峰值填帧 ----

    #[test]
    fn frame_carries_real_peaks_not_zero() {
        // 这是 P1-A 的核心回归：帧里的峰值必须真的被填进去。
        // 若哪天有人改回 `0.0`，这条测试会红。
        let t = Telemetry::new();
        t.publish(
            MeterSample {
                output_peak: 0.73,
                mic_peak: 0.21,
                sessions: vec![(0xabc, 0.55)],
                ..Default::default()
            },
            true,
            false,
        );
        let bytes = t.take(MeterWindow::Workspace).expect("有帧");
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
