//! 单段均衡器的系数交叉淡化状态机（消除切换系数时的阶跃爆音）。

use super::biquad::{BiquadCoeffs, BiquadState};

/// 系数交叉淡化的状态。
///
/// 变更系数时，旧系数继续作用于"上一批状态"，新系数作用于新状态，
/// 两者按线性斜坡混合输出 —— 这样切换听不出来。
#[derive(Debug, Clone, Copy)]
struct FadeState {
    /// 已完成的淡化帧数。
    done: usize,
    /// 总淡化帧数（0 = 已完成）。
    total: usize,
}

impl FadeState {
    const IDLE: Self = Self { done: 0, total: 0 };

    fn is_active(&self) -> bool {
        self.total > 0 && self.done < self.total
    }

    /// 当前混合权重（0.0 = 全旧，1.0 = 全新）。
    fn progress(&self) -> f64 {
        if self.total == 0 {
            return 1.0;
        }
        (self.done as f64 / self.total as f64).clamp(0.0, 1.0)
    }
}

/// 一段的完整运行时状态（含交叉淡化）。
#[derive(Debug, Clone)]
pub(super) struct BandRuntime {
    /// 当前（新）系数。
    pub(super) coeffs: BiquadCoeffs,
    /// 淡化期间使用的旧系数。
    old_coeffs: BiquadCoeffs,
    /// 新系数的滤波器状态。
    state: BiquadState,
    /// 旧系数的滤波器状态。
    old_state: BiquadState,
    /// 淡化进度。
    fade: FadeState,
}

impl BandRuntime {
    pub(super) fn new(coeffs: BiquadCoeffs) -> Self {
        Self {
            coeffs,
            old_coeffs: coeffs,
            state: BiquadState::default(),
            old_state: BiquadState::default(),
            fade: FadeState::IDLE,
        }
    }

    /// 换系数，启动交叉淡化。
    pub(super) fn set_coeffs(&mut self, new: BiquadCoeffs, fade_frames: usize) {
        if new == self.coeffs {
            return; // 系数没变，不做无谓的淡化
        }
        if fade_frames == 0 {
            // 不退化的路径（测试用）
            self.coeffs = new;
            self.old_coeffs = new;
            self.state.reset();
            self.old_state.reset();
            self.fade = FadeState::IDLE;
            return;
        }
        // 旧系数接替当前状态（保持连续性）
        self.old_coeffs = self.coeffs;
        self.old_state = self.state;
        if self.can_bypass() {
            // 直通期间没有更新历史，重新启用时不能让过期样本参与反馈。
            self.state.reset();
        }
        self.coeffs = new;
        self.fade = FadeState {
            done: 0,
            total: fade_frames,
        };
    }

    pub(super) fn can_bypass(&self) -> bool {
        self.coeffs == BiquadCoeffs::PASSTHROUGH && !self.fade.is_active()
    }

    /// 处理一个样本。
    #[inline]
    pub(super) fn process(&mut self, x: f64) -> f64 {
        if !self.fade.is_active() {
            if self.fade.total > 0 && self.fade.done >= self.fade.total {
                self.fade = FadeState::IDLE;
            }
            return self.state.process(&self.coeffs, x);
        }

        let new_out = self.state.process(&self.coeffs, x);
        let old_out = self.old_state.process(&self.old_coeffs, x);
        let t = self.fade.progress();
        self.fade.done += 1;
        old_out * (1.0 - t) + new_out * t
    }

    /// 清空历史状态。
    pub(super) fn reset(&mut self) {
        self.state.reset();
        self.old_state.reset();
        self.fade = FadeState::IDLE;
    }
}
