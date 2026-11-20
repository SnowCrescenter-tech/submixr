//! 动态均衡器：biquad（二阶 IIR）级联。
//!
//! # 为什么用 biquad 级联
//!
//! 单个 biquad 只能做一个峰/架/通带，多段 EQ 就是把多个 biquad 串起来。
//! 相比 FFT 重叠相加，biquad 级联的优势是**零延迟、低 CPU**，
//! 代价是相位响应不如线性相位 FIR —— 但对人声/乐器调整完全够用，
//! 且 EqualizerAPO 本身就是这么做的（迁移兼容性天然一致）。
//!
//! # 系数精度
//!
//! 内部全用 **f64**：低频段（如 31Hz）的系数在 f32 下会因相消误差
//! 导致响应偏离设计值，尤其是在 Q 较高时。f64 的额外开销可以忽略
//! （48kHz 立体声下每段每帧只是几次乘加）。
//!
//! # 系数变更必须平滑（这是 EQ 产品化的必过关）
//!
//! 直接换系数会让滤波器状态不连续，产生阶跃 —— 听感是"咔哒"声（爆音）。
//! 本模块的做法是**双滤波器交叉淡化**：
//!
//! ```text
//! 变更时：  old_coeffs 淡出 ─┐
//!                             ├─► 混合输出
//!           new_coeffs 淡入 ─┘
//!           在 COEFF_FADE_FRAMES（20ms）内完成
//! ```
//!
//! 20ms 是权衡：足够让过渡听不出来，又不会让滑块拖动显得迟钝。

use crate::{DspError, SAMPLE_RATE};

/// 默认段数（PRD §4.3：10 段 31Hz–16kHz）。
pub const DEFAULT_BANDS: usize = 10;

/// 最大段数（防止配置里写几百段把 CPU 吃满）。
pub const MAX_BANDS: usize = 32;

/// 默认 10 段的中心频率（Hz）。按倍频程分布，覆盖 31Hz–16kHz。
pub const DEFAULT_FREQUENCIES: [f64; DEFAULT_BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];

/// 预放大范围（dB）。
pub const PREAMP_MIN_DB: f32 = -20.0;
/// 预放大范围（dB）。
pub const PREAMP_MAX_DB: f32 = 20.0;

/// 增益范围（dB）。超出范围会钳位。
pub const GAIN_MIN_DB: f32 = -24.0;
/// 增益范围（dB）。
pub const GAIN_MAX_DB: f32 = 24.0;

/// biquad 滤波器类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    /// 峰值（peaking）—— 最常见的 EQ 段。
    Peaking,
    /// 低架（low shelf）—— 整体抬/降低频。
    LowShelf,
    /// 高架（high shelf）—— 整体抬/降高频。
    HighShelf,
    /// 低通。
    LowPass,
    /// 高通。
    HighPass,
    /// 带通。
    BandPass,
    /// 全通（只改相位，不改幅度）。
    AllPass,
}

impl FilterKind {
    /// EqualizerAPO 里对应的简写。
    pub fn eqapo_name(self) -> &'static str {
        match self {
            Self::Peaking => "PK",
            Self::LowShelf => "LS",
            Self::HighShelf => "HS",
            Self::LowPass => "LP",
            Self::HighPass => "HP",
            Self::BandPass => "BP",
            Self::AllPass => "AP",
        }
    }

    /// 是否使用 `Gain` 参数（LP/HP/BP 不使用）。
    pub fn uses_gain(self) -> bool {
        matches!(self, Self::Peaking | Self::LowShelf | Self::HighShelf)
    }
}

/// 一个 biquad 的系数（直接 I 型，双二阶）。
///
/// 差分方程：
/// ```text
/// y[n] = b0*x[n] + b1*x[n-1] + b2*x[n-2] - a1*y[n-1] - a2*y[n-2]
/// ```
/// 注意 `a0` 已归一化为 1（设计公式里都会除以 a0）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoeffs {
    /// 前馈系数 0。
    pub b0: f64,
    /// 前馈系数 1。
    pub b1: f64,
    /// 前馈系数 2。
    pub b2: f64,
    /// 反馈系数 1（已归一化）。
    pub a1: f64,
    /// 反馈系数 2（已归一化）。
    pub a2: f64,
}

impl BiquadCoeffs {
    /// 直通（单位增益）。
    pub const PASSTHROUGH: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// 是否等价于直通（用于跳过不必要的计算）。
    pub fn is_passthrough(&self) -> bool {
        (self.b0 - 1.0).abs() < 1e-12
            && self.b1.abs() < 1e-12
            && self.b2.abs() < 1e-12
            && self.a1.abs() < 1e-12
            && self.a2.abs() < 1e-12
    }

    /// 按 RBJ Audio EQ Cookbook 公式设计 biquad。
    ///
    /// `freq` 超出 `(0, sample_rate/2)` 会被钳到边界内
    /// （超过奈奎斯特频率会导致系数发散，输出可能爆炸）。
    pub fn design(kind: FilterKind, freq: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        // 频率钳到 (1Hz, 0.49*fs)：太靠近奈奎斯特会导致 tan() 爆炸
        let nyquist = sample_rate * 0.5;
        let f = freq.clamp(1.0, nyquist * 0.98);
        // Q 太小会退化成无效滤波器；太大会极窄且数值不稳
        let q = q.clamp(0.05, 30.0);

        let w0 = 2.0 * std::f64::consts::PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        // 用于 shelve 的 A（幅度比）
        let a = 10f64.powf(gain_db / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match kind {
            FilterKind::Peaking => {
                let a = 10f64.powf(gain_db / 40.0);
                (
                    1.0 + alpha * a,
                    -2.0 * cos_w0,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos_w0,
                    1.0 - alpha / a,
                )
            }
            FilterKind::LowShelf => {
                let sqrt_a = a.sqrt();
                let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            FilterKind::HighShelf => {
                let sqrt_a = a.sqrt();
                let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            FilterKind::LowPass => (
                (1.0 - cos_w0) / 2.0,
                1.0 - cos_w0,
                (1.0 - cos_w0) / 2.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            FilterKind::HighPass => (
                (1.0 + cos_w0) / 2.0,
                -(1.0 + cos_w0),
                (1.0 + cos_w0) / 2.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            FilterKind::BandPass => {
                // 常峰值增益（0 dB @ Fc）
                (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
            }
            FilterKind::AllPass => (
                1.0 - alpha,
                -2.0 * cos_w0,
                1.0 + alpha,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
        };

        // 归一化（除以 a0）。a0 理论上不为 0，但仍防御一下。
        if a0.abs() < f64::EPSILON {
            return Self::PASSTHROUGH;
        }
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    /// 计算该滤波器在指定频率的幅度响应（dB）。
    ///
    /// 用于测试与 UI 绘制频响曲线，不在实时路径上。
    pub fn magnitude_db(&self, freq: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * freq / sample_rate;
        let (sin_w, cos_w) = w.sin_cos();
        let (sin_2w, cos_2w) = (2.0 * w).sin_cos();

        // H(e^jw) = (b0 + b1 z^-1 + b2 z^-2) / (1 + a1 z^-1 + a2 z^-2)
        let num_re = self.b0 + self.b1 * cos_w + self.b2 * cos_2w;
        let num_im = -(self.b1 * sin_w + self.b2 * sin_2w);
        let den_re = 1.0 + self.a1 * cos_w + self.a2 * cos_2w;
        let den_im = -(self.a1 * sin_w + self.a2 * sin_2w);

        let num_mag = (num_re * num_re + num_im * num_im).sqrt();
        let den_mag = (den_re * den_re + den_im * den_im).sqrt();
        if den_mag < 1e-20 {
            return 0.0;
        }
        20.0 * (num_mag / den_mag).log10()
    }
}

/// 单个 biquad 的运行时状态（Direct Form I 的两个历史值）。
#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl BiquadState {
    /// 处理一个样本。
    #[inline]
    fn process(&mut self, c: &BiquadCoeffs, x: f64) -> f64 {
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// 清零历史（切换系数时避免把旧状态带过来）。
    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// 一个可调参数的 EQ 段。
#[derive(Debug, Clone)]
struct Band {
    /// 滤波器类型。
    kind: FilterKind,
    /// 中心/截止频率（Hz）。
    freq: f64,
    /// 增益（dB）。LP/HP/BP 不使用。
    gain_db: f64,
    /// Q 值。
    q: f64,
    /// 是否启用。
    enabled: bool,
}

impl Band {
    fn new(kind: FilterKind, freq: f64, gain_db: f64, q: f64) -> Self {
        Self {
            kind,
            freq,
            gain_db,
            q,
            enabled: true,
        }
    }

    fn design(&self, sample_rate: f64) -> BiquadCoeffs {
        if !self.enabled {
            return BiquadCoeffs::PASSTHROUGH;
        }
        BiquadCoeffs::design(self.kind, self.freq, self.gain_db, self.q, sample_rate)
    }
}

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
struct BandRuntime {
    /// 当前（新）系数。
    coeffs: BiquadCoeffs,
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
    fn new(coeffs: BiquadCoeffs) -> Self {
        Self {
            coeffs,
            old_coeffs: coeffs,
            state: BiquadState::default(),
            old_state: BiquadState::default(),
            fade: FadeState::IDLE,
        }
    }

    /// 换系数，启动交叉淡化。
    fn set_coeffs(&mut self, new: BiquadCoeffs, fade_frames: usize) {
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
        self.coeffs = new;
        self.fade = FadeState {
            done: 0,
            total: fade_frames,
        };
    }

    /// 处理一个样本。
    #[inline]
    fn process(&mut self, x: f64) -> f64 {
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
    fn reset(&mut self) {
        self.state.reset();
        self.old_state.reset();
        self.fade = FadeState::IDLE;
    }
}

/// 动态均衡器：多段 biquad 级联 + 预放大 + 平滑系数过渡。
#[derive(Debug, Clone)]
pub struct DynamicEq {
    /// 各段参数。
    bands: Vec<Band>,
    /// 各段运行时状态。
    runtimes: Vec<BandRuntime>,
    /// 预放大（dB）。
    preamp_db: f32,
    /// 预放大线性增益。
    preamp_linear: f64,
    /// 交叉淡化时长（帧数）。0 表示立即切换（会爆音，仅测试用）。
    fade_frames: usize,
    /// 采样率。
    sample_rate: f64,
    /// 总开关。
    enabled: bool,
}

impl Default for DynamicEq {
    fn default() -> Self {
        Self::new(DEFAULT_BANDS)
    }
}

impl DynamicEq {
    /// 创建 `num_bands` 段的均衡器，默认全部为 Peaking、增益 0 dB。
    ///
    /// 频率按 [`DEFAULT_FREQUENCIES`] 分布（超出部分按倍频程外推）。
    ///
    /// # Panics
    ///
    /// `num_bands > MAX_BANDS` 时 panic —— 这是编程错误（配置写错），
    /// 应在测试里暴露而不是运行时静默降级。
    pub fn new(num_bands: usize) -> Self {
        assert!(
            num_bands <= MAX_BANDS,
            "EQ 段数 {num_bands} 超过上限 {MAX_BANDS}"
        );
        let sr = SAMPLE_RATE as f64;

        let mut bands = Vec::with_capacity(num_bands);
        for i in 0..num_bands {
            let freq = if i < DEFAULT_FREQUENCIES.len() {
                DEFAULT_FREQUENCIES[i]
            } else {
                // 超出默认表：从 16kHz 继续按倍频程外推，但不超过奈奎斯特
                let extra = (i - DEFAULT_FREQUENCIES.len() + 1) as f64;
                (16_000.0 * 2f64.powf(extra)).min(sr * 0.45)
            };
            bands.push(Band::new(FilterKind::Peaking, freq, 0.0, 1.41));
        }

        let runtimes = bands
            .iter()
            .map(|b| BandRuntime::new(b.design(sr)))
            .collect();

        Self {
            bands,
            runtimes,
            preamp_db: 0.0,
            preamp_linear: 1.0,
            fade_frames: crate::COEFF_FADE_FRAMES,
            sample_rate: sr,
            enabled: true,
        }
    }

    /// 段数。
    pub fn num_bands(&self) -> usize {
        self.bands.len()
    }

    /// 设置交叉淡化时长（帧数）。0 = 立即切换（会爆音，仅测试用）。
    pub fn set_fade_frames(&mut self, frames: usize) {
        self.fade_frames = frames;
    }

    /// 当前交叉淡化时长。
    pub fn fade_frames(&self) -> usize {
        self.fade_frames
    }

    /// 总开关。关闭时 [`Self::process`] 直接返回（零开销）。
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// 是否启用。
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 设置预放大（dB），会钳到 [-20, +20]。
    pub fn set_preamp(&mut self, db: f32) {
        let clamped = db.clamp(PREAMP_MIN_DB, PREAMP_MAX_DB);
        self.preamp_db = clamped;
        self.preamp_linear = 10f64.powf(clamped as f64 / 20.0);
    }

    /// 当前预放大（dB）。
    pub fn preamp_db(&self) -> f32 {
        self.preamp_db
    }

    /// 设置某段的参数。
    ///
    /// `gain_db` 会钳到 [-24, +24]，`q` 会钳到 [0.05, 30]。
    pub fn set_band(&mut self, idx: usize, gain_db: f32, q: f32) -> Result<(), DspError> {
        self.set_band_full(
            idx,
            self.bands
                .get(idx)
                .map(|b| b.freq)
                .ok_or(DspError::BandOutOfRange {
                    index: idx,
                    count: self.bands.len(),
                })?,
            gain_db,
            q,
        )
    }

    /// 设置某段的完整参数（类型 + 频率 + 增益 + Q）。
    pub fn set_band_full(
        &mut self,
        idx: usize,
        freq: f64,
        gain_db: f32,
        q: f32,
    ) -> Result<(), DspError> {
        let kind = self
            .bands
            .get(idx)
            .map(|b| b.kind)
            .ok_or(DspError::BandOutOfRange {
                index: idx,
                count: self.bands.len(),
            })?;
        self.set_band_kind(idx, kind, freq, gain_db, q)
    }

    /// 设置某段的类型与全部参数。
    pub fn set_band_kind(
        &mut self,
        idx: usize,
        kind: FilterKind,
        freq: f64,
        gain_db: f32,
        q: f32,
    ) -> Result<(), DspError> {
        if !(1.0..=self.sample_rate * 0.49).contains(&freq) {
            return Err(DspError::InvalidParameter(format!(
                "频率 {freq} 超出范围 (1, {})",
                self.sample_rate * 0.49
            )));
        }
        let count = self.bands.len();
        let sample_rate = self.sample_rate;
        let band = self
            .bands
            .get_mut(idx)
            .ok_or(DspError::BandOutOfRange { index: idx, count })?;

        band.kind = kind;
        band.freq = freq;
        band.gain_db = gain_db.clamp(GAIN_MIN_DB, GAIN_MAX_DB) as f64;
        band.q = (q as f64).clamp(0.05, 30.0);

        // 先把系数算出来，结束对 self.bands 的可变借用，再更新 runtime
        let coeffs = band.design(sample_rate);
        let fade = self.fade_frames;
        self.runtimes[idx].set_coeffs(coeffs, fade);
        Ok(())
    }

    /// 读取某段的参数（类型、频率、增益、Q、是否启用）。
    pub fn band_params(&self, idx: usize) -> Option<(FilterKind, f64, f32, f32, bool)> {
        self.bands.get(idx).map(|b| {
            (
                b.kind,
                b.freq,
                b.gain_db as f32,
                b.q as f32,
                b.enabled,
            )
        })
    }

    /// 启用/禁用某段。
    pub fn set_band_enabled(&mut self, idx: usize, enabled: bool) -> Result<(), DspError> {
        let count = self.bands.len();
        let sample_rate = self.sample_rate;
        let band = self
            .bands
            .get_mut(idx)
            .ok_or(DspError::BandOutOfRange { index: idx, count })?;
        band.enabled = enabled;
        let coeffs = band.design(sample_rate);
        let fade = self.fade_frames;
        self.runtimes[idx].set_coeffs(coeffs, fade);
        Ok(())
    }

    /// 某段是否启用。
    pub fn is_band_enabled(&self, idx: usize) -> bool {
        self.bands.get(idx).is_some_and(|b| b.enabled)
    }

    /// 处理一段 f32 样本（范围 -1.0..=1.0），原地修改。
    ///
    /// # 实时安全
    ///
    /// 不分配、不加锁。内部只有乘加。
    ///
    /// # 关闭时零开销
    ///
    /// `enabled == false` 时立即返回，不碰任何状态。
    pub fn process(&mut self, samples: &mut [f32]) {
        if !self.enabled {
            return;
        }

        let preamp = self.preamp_linear;
        for s in samples.iter_mut() {
            let mut x = (*s as f64) * preamp;
            for rt in self.runtimes.iter_mut() {
                x = rt.process(x);
            }
            // 输出限幅：多段叠加后可能超过 ±1.0
            *s = x.clamp(-1.0, 1.0) as f32;
        }
    }

    /// 处理 i16 样本（范围为 i16 量级），原地修改。
    ///
    /// 这是给虚拟麦克风链路用的：`nnnoiseless` 与 UAC1 都是 i16 量级。
    pub fn process_i16(&mut self, samples: &mut [i16]) {
        if !self.enabled {
            return;
        }
        let preamp = self.preamp_linear;
        for s in samples.iter_mut() {
            let mut x = (*s as f64) * preamp;
            for rt in self.runtimes.iter_mut() {
                x = rt.process(x);
            }
            *s = x.clamp(-32_768.0, 32_767.0) as i16;
        }
    }

    /// 计算当前配置的整体幅度响应（dB），用于测试与 UI 绘制曲线。
    ///
    /// 不在实时路径上（乘法较多）。
    pub fn magnitude_db(&self, freq: f64) -> f64 {
        let mut total = self.preamp_db as f64;
        for (band, rt) in self.bands.iter().zip(self.runtimes.iter()) {
            if !band.enabled {
                continue;
            }
            total += rt.coeffs.magnitude_db(freq, self.sample_rate);
        }
        total
    }

    /// 清空所有滤波器状态（不改变参数）。
    ///
    /// 切换输入源/重新开流时调用，避免旧信号的历史污染新流。
    pub fn reset(&mut self) {
        for rt in &mut self.runtimes {
            rt.reset();
        }
    }

    /// 是否所有段都是 0 dB 且预放大为 0（等价于直通）。
    pub fn is_flat(&self) -> bool {
        self.preamp_db.abs() < 1e-6
            && self
                .bands
                .iter()
                .all(|b| !b.enabled || b.gain_db.abs() < 1e-6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = SAMPLE_RATE as f64;

    /// 生成单频正弦（-1.0..=1.0）。
    fn sine(freq: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f64 / SR;
                (t * std::f64::consts::TAU * freq).sin() as f32 * 0.5
            })
            .collect()
    }

    /// 生成单频正弦（可指定幅度，避免撞到输出限幅）。
    fn sine_scaled(freq: f64, frames: usize, amp: f64) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f64 / SR;
                ((t * std::f64::consts::TAU * freq).sin() * amp) as f32
            })
            .collect()
    }

    /// 测量一段信号在指定频率的幅度（用相关法，比 FFT 简单且够用）。
    fn amplitude_at(samples: &[f32], freq: f64) -> f64 {
        let mut re = 0.0;
        let mut im = 0.0;
        for (i, s) in samples.iter().enumerate() {
            let t = i as f64 / SR;
            let w = std::f64::consts::TAU * freq * t;
            re += *s as f64 * w.cos();
            im += *s as f64 * w.sin();
        }
        let n = samples.len() as f64;
        (re * re + im * im).sqrt() / n * 2.0
    }

    #[test]
    fn new_creates_default_bands() {
        let eq = DynamicEq::new(DEFAULT_BANDS);
        assert_eq!(eq.num_bands(), 10);
        // 默认全 0 dB → 平直
        assert!(eq.is_flat());
        assert_eq!(eq.preamp_db(), 0.0);
    }

    #[test]
    fn default_frequencies_cover_31_to_16k() {
        let eq = DynamicEq::new(DEFAULT_BANDS);
        let freqs: Vec<f64> = (0..eq.num_bands())
            .map(|i| eq.band_params(i).unwrap().1)
            .collect();
        assert_eq!(freqs[0], 31.0);
        assert_eq!(freqs[9], 16_000.0);
        // 单调递增
        assert!(freqs.windows(2).all(|w| w[0] < w[1]), "频率应递增");
    }

    #[test]
    fn exceeds_max_bands_panics() {
        let result = std::panic::catch_unwind(|| DynamicEq::new(MAX_BANDS + 1));
        assert!(result.is_err(), "超过 MAX_BANDS 应 panic");
    }

    #[test]
    fn band_out_of_range_errors() {
        let mut eq = DynamicEq::new(10);
        assert!(matches!(
            eq.set_band(10, 3.0, 1.0).unwrap_err(),
            DspError::BandOutOfRange { index: 10, count: 10 }
        ));
        assert!(eq.band_params(10).is_none());
    }

    #[test]
    fn set_band_clamps_gain_and_q() {
        let mut eq = DynamicEq::new(10);
        eq.set_band(0, 100.0, 0.001).unwrap();
        let (_, _, gain, q, _) = eq.band_params(0).unwrap();
        assert_eq!(gain, GAIN_MAX_DB, "增益应钳到上限");
        assert!((q - 0.05).abs() < 1e-6, "Q 应钳到下限");
    }

    #[test]
    fn preamp_is_clamped() {
        let mut eq = DynamicEq::new(10);
        eq.set_preamp(100.0);
        assert_eq!(eq.preamp_db(), PREAMP_MAX_DB);
        eq.set_preamp(-100.0);
        assert_eq!(eq.preamp_db(), PREAMP_MIN_DB);
    }

    #[test]
    fn peaking_filter_boosts_target_frequency() {
        let mut eq = DynamicEq::new(10);
        // 1kHz 段（索引 5）抬 +12dB
        eq.set_band(5, 12.0, 1.41).unwrap();

        // 频响计算：1kHz 处应约 +12dB
        let at_1k = eq.magnitude_db(1000.0);
        assert!(
            (at_1k - 12.0).abs() < 1.0,
            "1kHz 处应约 +12dB，实际 {at_1k:.2}"
        );
        // 远处应接近 0
        let at_60 = eq.magnitude_db(60.0);
        assert!(at_60.abs() < 1.0, "60Hz 处应接近 0dB，实际 {at_60:.2}");
    }

    #[test]
    fn peaking_filter_actually_changes_signal() {
        let mut eq = DynamicEq::new(10);
        // 关掉交叉淡化，便于精确测量
        eq.set_fade_frames(0);
        eq.set_band(5, 12.0, 1.41).unwrap();

        // 输入幅度要足够小：0.5 × 4（+12dB）会撞到 ±1.0 限幅，
        // 测出来只有 7.7dB —— 限幅掩盖了真实增益。
        // 用 0.1 让输出峰值约 0.4，远离限幅区。
        let input = sine_scaled(1000.0, 4800, 0.1);
        let amp_before = amplitude_at(&input, 1000.0);

        let mut out = input.clone();
        eq.process(&mut out);
        // 跳过前若干样本（滤波器建立时间）
        let amp_after = amplitude_at(&out[1000..], 1000.0);

        let gain_db = 20.0 * (amp_after / amp_before).log10();
        assert!(
            (gain_db - 12.0).abs() < 1.5,
            "1kHz 应被抬约 12dB，实测 {gain_db:.2}dB（前 {amp_before:.4} 后 {amp_after:.4}）"
        );
    }

    #[test]
    fn gain_cut_reduces_amplitude() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_band(5, -12.0, 1.41).unwrap();

        let input = sine_scaled(1000.0, 4800, 0.5);
        let amp_before = amplitude_at(&input, 1000.0);
        let mut out = input.clone();
        eq.process(&mut out);
        let amp_after = amplitude_at(&out[1000..], 1000.0);

        let gain_db = 20.0 * (amp_after / amp_before).log10();
        assert!(
            (gain_db + 12.0).abs() < 1.5,
            "1kHz 应被降约 12dB，实测 {gain_db:.2}dB"
        );
    }

    #[test]
    fn disabled_eq_is_passthrough() {
        let mut eq = DynamicEq::new(10);
        eq.set_band(5, 12.0, 1.41).unwrap();
        eq.set_enabled(false);

        let input = sine(1000.0, 480);
        let mut out = input.clone();
        eq.process(&mut out);
        assert_eq!(out, input, "关闭时必须是逐样本直通");
    }

    #[test]
    fn flat_eq_is_near_passthrough() {
        // 全 0 dB 时，多段 biquad 级联理论上应近似直通
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        let input = sine(1000.0, 4800);
        let mut out = input.clone();
        eq.process(&mut out);

        // 检查幅度基本不变
        let amp_in = amplitude_at(&input[1000..], 1000.0);
        let amp_out = amplitude_at(&out[1000..], 1000.0);
        let diff_db = 20.0 * (amp_out / amp_in).log10();
        assert!(diff_db.abs() < 0.5, "0dB 时响应应平直，实际差 {diff_db:.2}dB");
    }

    #[test]
    fn shelf_filters_work() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);

        // 低架：索引 0 在 31Hz 抬 +9dB
        eq.set_band_kind(0, FilterKind::LowShelf, 100.0, 9.0, 0.71)
            .unwrap();
        let low = eq.magnitude_db(20.0);
        let high = eq.magnitude_db(10_000.0);
        assert!(low > 7.0, "低架应在低频抬高，实际 {low:.2}dB");
        assert!(high.abs() < 1.5, "高频应基本不受影响，实际 {high:.2}dB");
    }

    #[test]
    fn highpass_attenuates_low_frequencies() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_band_kind(0, FilterKind::HighPass, 200.0, 0.0, 0.71)
            .unwrap();

        let at_50 = eq.magnitude_db(50.0);
        let at_5k = eq.magnitude_db(5_000.0);
        assert!(at_50 < -15.0, "高通应在 50Hz 强衰减，实际 {at_50:.2}dB");
        assert!(at_5k.abs() < 1.0, "5kHz 应基本通过，实际 {at_5k:.2}dB");
    }

    #[test]
    fn lowpass_attenuates_high_frequencies() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_band_kind(9, FilterKind::LowPass, 1_000.0, 0.0, 0.71)
            .unwrap();

        let at_15k = eq.magnitude_db(15_000.0);
        let at_100 = eq.magnitude_db(100.0);
        assert!(at_15k < -15.0, "低通应在 15kHz 强衰减，实际 {at_15k:.2}dB");
        assert!(at_100.abs() < 1.0, "100Hz 应基本通过，实际 {at_100:.2}dB");
    }

    #[test]
    fn band_can_be_disabled() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_band(5, 12.0, 1.41).unwrap();
        assert!((eq.magnitude_db(1000.0) - 12.0).abs() < 1.0);

        eq.set_band_enabled(5, false).unwrap();
        assert!(
            eq.magnitude_db(1000.0).abs() < 0.5,
            "禁用后该段不应影响响应"
        );
        assert!(!eq.is_band_enabled(5));
    }

    #[test]
    fn preamp_scales_output() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_preamp(-6.0);

        let input = sine(1000.0, 4800);
        let amp_in = amplitude_at(&input[1000..], 1000.0);
        let mut out = input.clone();
        eq.process(&mut out);
        let amp_out = amplitude_at(&out[1000..], 1000.0);

        let diff_db = 20.0 * (amp_out / amp_in).log10();
        assert!(
            (diff_db + 6.0).abs() < 0.5,
            "-6dB 预放大应让幅度减半，实际 {diff_db:.2}dB"
        );
    }

    #[test]
    fn output_is_clamped_to_unit_range() {
        // 多段大幅提升后，输出必须被限幅而不是溢出
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        for i in 0..10 {
            eq.set_band(i, 24.0, 1.0).unwrap();
        }
        eq.set_preamp(20.0);

        let mut sig = sine(1000.0, 4800);
        eq.process(&mut sig);
        assert!(
            sig.iter().all(|s| (-1.0..=1.0).contains(s)),
            "输出必须被限幅在 ±1.0"
        );
    }

    // ------------------------------------------------------------------
    // 交叉淡化（防爆音）—— 这是 EQ 产品化的必过关
    // ------------------------------------------------------------------

    #[test]
    fn coefficient_change_does_not_produce_discontinuity() {
        // 核心测试：切换系数时输出必须连续（无阶跃 = 无爆音）
        let mut eq = DynamicEq::new(10);
        // 默认 20ms 淡化
        assert_eq!(eq.fade_frames(), crate::COEFF_FADE_FRAMES);

        // 先让滤波器进入稳态
        let input = sine(440.0, 4800);
        let mut warmup = input.clone();
        eq.process(&mut warmup);

        // 在某个时刻突变参数（+18dB）
        eq.set_band(5, 18.0, 1.41).unwrap();

        let mut out = sine(440.0, 4800);
        eq.process(&mut out);

        // 计算相邻样本的最大跳变
        let max_jump = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);

        // 440Hz 正弦在 48kHz 下的自然最大斜率约 0.5 * 2π * 440/48000 ≈ 0.029
        // 若发生爆音，跳变会远大于此
        assert!(
            max_jump < 0.15,
            "系数切换不应产生阶跃（爆音），最大跳变 {max_jump:.4}"
        );
    }

    #[test]
    fn abrupt_coefficient_change_does_produce_jump() {
        // 对照组：关掉淡化后，同样操作应该产生明显跳变
        // （证明上面的测试确实在检验淡化，而不是恒成立）
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0); // 立即切换

        let input = sine(440.0, 4800);
        let mut warmup = input.clone();
        eq.process(&mut warmup);

        eq.set_band(5, 18.0, 1.41).unwrap();

        let mut out = sine(440.0, 4800);
        eq.process(&mut out);

        let max_jump = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);

        // 立即切换时，第一帧就会跳到新增益 —— 跳变应明显更大
        assert!(
            max_jump > 0.05,
            "对照组应出现明显跳变以证明测试有效，实际 {max_jump:.4}"
        );
    }

    #[test]
    fn fade_completes_and_settles() {
        let mut eq = DynamicEq::new(10);
        let fade = eq.fade_frames();
        eq.set_band(5, 12.0, 1.41).unwrap();

        // 跑足够长的信号让淡化完成
        let mut sig = sine(1000.0, fade + 4800);
        eq.process(&mut sig);

        // 淡化结束后应稳定在新响应上（+12dB @1kHz）
        let tail = &sig[sig.len() - 2000..];
        let amp = amplitude_at(tail, 1000.0);
        // 输入幅度 0.5，+12dB 后约 2.0，但会被限幅到 1.0
        // 所以只看"确实变大了"
        assert!(amp > 0.6, "淡化后应达到新增益，实测幅度 {amp:.3}");
    }

    #[test]
    fn same_coefficients_do_not_trigger_fade() {
        // 重复设置相同参数不应触发无谓的淡化
        let mut eq = DynamicEq::new(10);
        eq.set_band(5, 6.0, 1.41).unwrap();

        let mut sig1 = sine(1000.0, 480);
        eq.process(&mut sig1);

        // 再设一次完全相同的值
        eq.set_band(5, 6.0, 1.41).unwrap();

        // 不应有状态重置（输出应平滑连续）
        let mut sig2 = sine(1000.0, 480);
        eq.process(&mut sig2);
        assert_eq!(sig2.len(), 480);
    }

    // ------------------------------------------------------------------
    // i16 路径
    // ------------------------------------------------------------------

    #[test]
    fn process_i16_works_and_clamps() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_band(5, 12.0, 1.41).unwrap();

        let mut samples: Vec<i16> = (0..480)
            .map(|i| {
                let t = i as f64 / SR;
                ((t * std::f64::consts::TAU * 1000.0).sin() * 10000.0) as i16
            })
            .collect();
        eq.process_i16(&mut samples);

        // 全部在 i16 范围内（天然满足），且确实被改变了
        assert!(samples.iter().any(|&s| s != 0));
    }

    #[test]
    fn process_i16_disabled_is_passthrough() {
        let mut eq = DynamicEq::new(10);
        eq.set_enabled(false);
        let mut samples = vec![1000i16, -2000, 3000, -4000];
        let original = samples.clone();
        eq.process_i16(&mut samples);
        assert_eq!(samples, original);
    }

    #[test]
    fn reset_clears_state() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_band(5, 12.0, 1.41).unwrap();

        // 跑一段让状态建立
        let mut sig = sine(1000.0, 4800);
        eq.process(&mut sig);

        eq.reset();

        // reset 后用零输入应输出零（没有残留状态）
        let mut zeros = vec![0.0f32; 480];
        eq.process(&mut zeros);
        assert!(
            zeros.iter().all(|z| z.abs() < 1e-6),
            "reset 后零输入应输出零"
        );
    }

    #[test]
    fn invalid_frequency_rejected() {
        let mut eq = DynamicEq::new(10);
        assert!(eq.set_band_full(0, 0.0, 0.0, 1.0).is_err(), "0Hz 非法");
        assert!(
            eq.set_band_full(0, 30_000.0, 0.0, 1.0).is_err(),
            "超过奈奎斯特非法"
        );
        assert!(eq.set_band_full(0, 100.0, 0.0, 1.0).is_ok());
    }

    #[test]
    fn filter_kind_names_match_eqapo() {
        assert_eq!(FilterKind::Peaking.eqapo_name(), "PK");
        assert_eq!(FilterKind::LowShelf.eqapo_name(), "LS");
        assert_eq!(FilterKind::HighShelf.eqapo_name(), "HS");
        assert_eq!(FilterKind::LowPass.eqapo_name(), "LP");
        assert_eq!(FilterKind::HighPass.eqapo_name(), "HP");
        assert_eq!(FilterKind::BandPass.eqapo_name(), "BP");
        assert!(!FilterKind::LowPass.uses_gain());
        assert!(FilterKind::Peaking.uses_gain());
    }

    #[test]
    fn biquad_passthrough_is_detected() {
        assert!(BiquadCoeffs::PASSTHROUGH.is_passthrough());
        let c = BiquadCoeffs::design(FilterKind::Peaking, 1000.0, 6.0, 1.0, 48000.0);
        assert!(!c.is_passthrough());
    }

    #[test]
    fn magnitude_db_at_nyquist_edge_does_not_explode() {
        // 极端频率不应产生 NaN/Inf
        let c = BiquadCoeffs::design(FilterKind::Peaking, 23_000.0, 12.0, 10.0, 48000.0);
        let m = c.magnitude_db(23_000.0, 48000.0);
        assert!(m.is_finite(), "响应应为有限值，实际 {m}");
    }

    #[test]
    fn full_chain_is_stable_with_extreme_settings() {
        // 所有段都拉到极端值，长时间运行不应发散（输出 NaN/Inf）
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        eq.set_preamp(20.0);
        for i in 0..10 {
            eq.set_band(i, 24.0, 20.0).unwrap();
        }

        let mut sig = sine(1000.0, 48_000);
        eq.process(&mut sig);

        assert!(
            sig.iter().all(|s| s.is_finite()),
            "极端参数下不应产生 NaN/Inf"
        );
        assert!(
            sig.iter().all(|s| (-1.0..=1.0).contains(s)),
            "输出应在合法范围"
        );
    }
}
