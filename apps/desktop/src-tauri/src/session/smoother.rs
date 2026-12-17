//! 音频峰值包络轻量级平滑器（仅消除 `GetPeakValue()` 帧间落零锯齿，完整视觉包络在前端）。

use std::collections::{HashMap, HashSet};

/// 峰值保持的帧间衰减系数。
pub const PEAK_DECAY: f32 = 0.85;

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
        let v = if raw >= held { raw } else { held.max(raw) };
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
