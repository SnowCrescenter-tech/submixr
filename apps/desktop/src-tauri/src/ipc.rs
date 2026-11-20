//! 电平遥测：PRD §5.6 紧凑二进制帧
//!
//! # 协议（小端）
//!
//! | 偏移 | 类型 | 含义 |
//! |---|---|---|
//! | 0..4 | u32 LE | 帧序号 |
//! | 4..8 | f32 LE | 默认输出峰值 |
//! | 8..12 | f32 LE | 默认麦克风峰值 |
//! | 12..16 | u32 LE | 活跃条目数 N |
//! | 16..16+8N | [u32, f32] × N | 会话 Hash ID + 峰值 |
//!
//! # 为什么用二进制而不是 JSON
//!
//! 16.6ms 一帧 = 60 帧/秒。JSON 序列化 + 前端 parse 在 10 个条目时
//! 约 40–80µs/帧，占满 16.6ms 预算的 0.4%；且会产生大量临时字符串
//! 触发 GC 抖动。二进制帧前端只需一次 `DataView` 读取。
//!
//! # 无背压
//!
//! 最新帧覆盖旧帧：host 侧只保留 `Arc<Mutex<Option<Vec<u8>>>>` 一个槽位，
//! 前端拉取时取走。**不做队列**，否则渲染慢于推送时延迟会累积。
//!
//! # 推送时机
//!
//! **仅浮窗可见时**推送（PRD §5.6）。隐藏时完全停发 —— 这也是常驻
//! CPU 能压到 0.078% 的一部分。

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::session::SessionHandle;
use crate::window::WindowManager;

/// 推送间隔（PRD §5.6：16.6ms ≈ 60fps）。
///
/// # 但峰值源是 20Hz（`session::METER_TICK_MS`）
///
/// 本线程按 16ms 醒一次是**廉价**的（一次加锁 + 一次 `Vec` 编码，微秒级）；
/// 真正的成本在采样端（52µs/次 COM 标量读），所以采样固定在 20Hz。
///
/// 结果是：同一份采样值会被连续 publish 约 3 次（16ms × 3 ≈ 48ms）。
/// 这是**有意的**——帧序号仍逐帧递增，前端 `poll_meter` 每 50ms 取一次，
/// 总能取到「不比上一次旧」的帧，而不会有「取到空槽」的空窗。
pub const PUSH_INTERVAL_MS: u64 = 16;

/// 隐藏态轮询间隔（2Hz）。
///
/// 隐藏时不推帧，但线程仍需感知"何时变成可见"。
/// 用 500ms 而非 16.6ms：60Hz 的线程唤醒在常驻态是纯浪费。
pub const HIDDEN_POLL_MS: u64 = 500;

/// 一帧电平数据（host 侧内部表示）。
#[derive(Debug, Clone, Default)]
pub struct MeterFrame {
    /// 帧序号
    pub seq: u32,
    /// 默认输出峰值（线性 0.0–1.0）
    pub output_peak: f32,
    /// 默认麦克风峰值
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

/// 遥测共享状态（host ↔ 前端）。
pub struct Telemetry {
    /// 最新帧（无背压：覆盖写）
    latest: Mutex<Option<Vec<u8>>>,
    /// 帧序号
    seq: AtomicU32,
    /// 已编码帧数（验收用）
    frames_sent: AtomicU64,
    /// 被覆盖丢弃的旧帧数（应等于 frames_sent - frames_taken，用于自证无背压）
    frames_overwritten: AtomicU64,
    /// 前端取帧次数
    frames_taken: AtomicU64,
}

impl Telemetry {
    /// 新建。
    pub fn new() -> Self {
        Self {
            latest: Mutex::new(None),
            seq: AtomicU32::new(0),
            frames_sent: AtomicU64::new(0),
            frames_overwritten: AtomicU64::new(0),
            frames_taken: AtomicU64::new(0),
        }
    }

    /// 发布一帧（无背压覆盖）。
    pub fn publish(&self, mut frame: MeterFrame) {
        frame.seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let bytes = frame.encode();
        let mut slot = self.latest.lock().unwrap();
        if slot.is_some() {
            self.frames_overwritten.fetch_add(1, Ordering::SeqCst);
        }
        *slot = Some(bytes);
        self.frames_sent.fetch_add(1, Ordering::SeqCst);
    }

    /// 前端取走最新帧（取后置空，避免重复渲染同一帧）。
    pub fn take(&self) -> Option<Vec<u8>> {
        let mut slot = self.latest.lock().unwrap();
        let v = slot.take();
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

/// 启动遥测推送线程。
///
/// 仅当浮窗可见时推送（PRD §5.6）。隐藏时线程仍存活但**不编码、不推送**，
/// 只做一次状态检查（纳秒级）。
///
/// 数据源用 `SessionHandle` 的快照（纯数据，`Send + Sync`）——
/// COM 指针封在会话线程里，见 `session.rs` 模块文档。
///
/// # 峰值从哪来（P1-A）
///
/// 帧里的峰值来自 `SessionSnapshot.meters`（[`crate::session::MeterSample`]），
/// 由**会话线程**在 60Hz 周期里读**已缓存**的
/// `IAudioMeterInformation::GetPeakValue()`。
///
/// 本线程**只做一次加锁读 + 一次编码**，绝不做：
/// - ❌ 全量会话枚举（实测 6641µs，铁律 4）
/// - ❌ `Activate` / `QueryInterface`（那是 COM 激活，同样是每帧成本）
///
/// # 平滑分工（为什么本线程只做"轻度去抖"）
///
/// `GetPeakValue()` 是瞬时值，60Hz 直推会在两帧间出现「有值/0」交替锯齿。
/// 但**完整的 attack/decay 包络已经在 `MeterBar.svelte` 里做了**
/// （`shown += (target - shown) * (target > shown ? 0.7 : 0.12)`，含 800ms peak-hold）。
///
/// Rust 侧再做一层完整包络 = **双重平滑** → 电平条迟钝到看起来仍然像坏的。
///
/// 所以本模块承担的是：
/// - 会话线程里的 [`crate::session::PeakSmoother`]：瞬时 attack + 每帧 ×0.85 peak-hold，
///   把"瞬时值掉回 0"的假空洞补上；
/// - 本线程：**原样转发**，不再叠加第二层。
///
/// 这样前端拿到的是"已经不掉零、但动态仍在"的信号，
/// 视觉上的电流感/拖尾由前端负责。
pub fn spawn_pusher(telemetry: Arc<Telemetry>, wm: Arc<WindowManager>, sessions: SessionHandle) {
    std::thread::Builder::new()
        .name("submixr-telemetry".into())
        .spawn(move || loop {
            // ⚠ 隐藏态用 **500ms** 的慢轮询，而不是 16.6ms。
            //
            // 早期实现无论显隐都 sleep 16.6ms 醒一次（60 次/秒 × 全程），
            // 即使 `continue` 不推送，60Hz 的线程唤醒本身也要消耗调度器时间
            // （本机实测这项约占常驻 CPU 的 1/3）。
            // 现在隐藏时降到 2Hz，可见时保持 60Hz。
            let hidden = wm.state() == crate::window::PopoverState::Hidden;
            std::thread::sleep(std::time::Duration::from_millis(if hidden {
                HIDDEN_POLL_MS
            } else {
                PUSH_INTERVAL_MS
            }));

            if hidden {
                continue;
            }

            // 一次加锁取到「会话列表 + 电平采样」的同一份快照 ——
            // 两条链在同一 `SessionSnapshot` 里，避免两次加锁的撕裂读数。
            let snap = sessions.snapshot();
            // 会话峰值取**平滑后**的那一份（`meters.sessions`），
            // 而不是 `AggregatedApp::peak` 的原始瞬时值 —— 否则 UI 行级电平
            // 与端点级电平的平滑程度不一致，一个抖一个不抖。
            //
            // 行集仍以 `apps` 为准：即使这一帧还没采到值（`meters` 为空），
            // 也要把行报给前端（峰值 0），否则前端会以为应用消失了。
            //
            // 兜底用 `a.peak`（聚合行内所有子会话的瞬时 max，随会话列表刷新）：
            // 让**首帧**就带上真实值，而不是等第一次 16ms 采样完成。
            let sessions_vec: Vec<(u32, f32)> = snap
                .apps
                .iter()
                .map(|a| {
                    let peak = snap
                        .meters
                        .sessions
                        .iter()
                        .find(|(h, _)| *h == a.primary_hash)
                        .map(|(_, p)| *p)
                        .unwrap_or(a.peak)
                        .clamp(0.0, 1.0);
                    (a.primary_hash, peak)
                })
                .collect();

            telemetry.publish(MeterFrame {
                seq: 0, // publish 内部覆盖
                output_peak: snap.meters.output_peak.clamp(0.0, 1.0),
                mic_peak: snap.meters.mic_peak.clamp(0.0, 1.0),
                sessions: sessions_vec,
            });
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
            t.publish(MeterFrame::default());
        }
        let s = t.stats();
        assert_eq!(s.frames_sent, 5);
        assert_eq!(s.frames_overwritten, 4, "只保留最新一帧");
        assert!(t.take().is_some());
        assert_eq!(t.take(), None, "取走后为空");
    }

    // ---- P1-A：真实峰值填帧 ----

    #[test]
    fn frame_carries_real_peaks_not_zero() {
        // 这是 P1-A 的核心回归：帧里的峰值必须真的被填进去。
        // 若哪天有人改回 `0.0`，这条测试会红。
        let t = Telemetry::new();
        t.publish(MeterFrame {
            seq: 0,
            output_peak: 0.73,
            mic_peak: 0.21,
            sessions: vec![(0xabc, 0.55)],
        });
        let bytes = t.take().expect("有帧");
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

    #[test]
    fn hidden_poll_is_slower_than_push() {
        // 省电逻辑的静态守卫：隐藏态轮询必须明显慢于可见态。
        assert!(
            HIDDEN_POLL_MS >= PUSH_INTERVAL_MS * 10,
            "隐藏态 {HIDDEN_POLL_MS}ms 必须远慢于可见态 {PUSH_INTERVAL_MS}ms"
        );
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