//! 音频峰值包络轻量级平滑器（仅消除 `GetPeakValue()` 帧间落零锯齿，完整视觉包络在前端）。

use std::collections::{HashMap, HashSet};

/// 峰值保持的帧间衰减系数。
pub const PEAK_DECAY: f32 = 0.85;

// 与前端 controllers\meter.ts 的 METER_SILENCE_THRESHOLD 对齐。
// 0.0005 的 f32 表示略大于前端的双精度值，因此仅清理严格小于它的残值。
const METER_SILENCE_THRESHOLD: f32 = 0.0005;

/// 单通道峰值平滑器：瞬时 attack + 每帧乘法衰减 peak-hold。
#[derive(Debug, Clone, Copy)]
pub struct PeakSmoother {
    prev: f32,
    decay: f32,
}

impl PeakSmoother {
    /// 新建单通道平滑器（`decay` 会钳位到 `0.0..=1.0`）。
    pub fn new(decay: f32) -> Self {
        Self {
            prev: 0.0,
            decay: decay.clamp(0.0, 1.0),
        }
    }

    /// 喂入一帧瞬时峰值，返回平滑后的值（钳在 `0.0..=1.0`，NaN/负值一律归 0）。
    pub fn update(&mut self, raw: f32) -> f32 {
        let raw = if raw.is_finite() && raw > 0.0 {
            raw.min(1.0)
        } else {
            0.0
        };

        let held = self.prev * self.decay;
        // 纯静音时乘法衰减可能停在非零尾数，使窗口永远无法合并静音帧。
        // 仅显示和诊断的衰减尾部提前归零，实际非零读数仍按原包络处理。
        let v = if raw == 0.0 && held < METER_SILENCE_THRESHOLD {
            0.0
        } else {
            held.max(raw)
        };
        self.prev = v;
        v
    }

    /// 当前平滑值。
    pub fn value(&self) -> f32 {
        self.prev
    }
}

/// 多通道峰值平滑器集合（按会话 hash 与默认端点分槽）。
#[derive(Debug)]
pub struct PeakSmoothers {
    pub(super) by_hash: HashMap<u32, PeakSmoother>,
    output: PeakSmoother,
    mic: PeakSmoother,
}

impl PeakSmoothers {
    /// 新建平滑器集合。
    pub fn new(decay: f32) -> Self {
        Self {
            by_hash: HashMap::new(),
            output: PeakSmoother::new(decay),
            mic: PeakSmoother::new(decay),
        }
    }

    /// 喂一帧会话峰值。
    pub fn session(&mut self, hash: u32, raw: f32) -> f32 {
        self.by_hash
            .entry(hash)
            .or_insert_with(|| PeakSmoother::new(self.output.decay))
            .update(raw)
    }

    /// 未订阅的端点清除旧包络，防止再次切入时显示上一次的峰值。
    pub(super) fn endpoints(&mut self, output: Option<f32>, mic: Option<f32>) -> (f32, f32) {
        if output.is_none() {
            self.output.prev = 0.0;
        }
        if mic.is_none() {
            self.mic.prev = 0.0;
        }
        (
            self.output(output.unwrap_or_default()),
            self.mic(mic.unwrap_or_default()),
        )
    }

    /// 喂一帧默认输出端点峰值。
    pub fn output(&mut self, raw: f32) -> f32 {
        self.output.update(raw)
    }

    /// 喂一帧默认麦克风端点峰值。
    pub fn mic(&mut self, raw: f32) -> f32 {
        self.mic.update(raw)
    }

    /// 仅聚合仍处于活跃集合中的子会话，休眠的子会话不应保留旧峰值。
    pub fn group_peak(&self, hashes: &[u32]) -> f32 {
        hashes
            .iter()
            .filter_map(|h| self.by_hash.get(h).map(PeakSmoother::value))
            .fold(0.0, f32::max)
    }

    /// 活跃集合等长替换时也可能出现过期槽位。
    pub fn prune(&mut self, alive: impl IntoIterator<Item = u32>) {
        if self.by_hash.is_empty() {
            return;
        }
        let keep: HashSet<u32> = alive.into_iter().collect();
        self.by_hash.retain(|h, _| keep.contains(h));
    }
}
