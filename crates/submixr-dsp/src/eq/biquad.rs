//! 二阶 IIR（biquad）滤波器类型、RBJ 系数设计与单通道运行态。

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

    /// 从 EqualizerAPO 简写或常见全名（大小写不敏感）解析滤波器类型。
    pub fn from_eqapo_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "PK" | "PEAK" | "PEAKING" => Some(Self::Peaking),
            "LS" | "LOWSH" | "LOWSHELF" => Some(Self::LowShelf),
            "HS" | "HIGHSH" | "HIGHSHELF" => Some(Self::HighShelf),
            "LP" | "LOWPASS" => Some(Self::LowPass),
            "HP" | "HIGHPASS" => Some(Self::HighPass),
            "BP" | "BANDPASS" => Some(Self::BandPass),
            "AP" | "ALLPASS" => Some(Self::AllPass),
            _ => None,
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
        // 零增益时分子和分母完全相同，直接约去可避免递归舍入误差。
        if kind.uses_gain() && gain_db == 0.0 {
            return Self::PASSTHROUGH;
        }
        // 频率钳到 (1Hz, 0.49*fs)：太靠近奈奎斯特会导致 tan() 爆炸
        let nyquist = sample_rate * 0.5;
        let f = freq.clamp(1.0, nyquist * 0.98);
        // Q 太小会退化成无效滤波器；太大会极窄且数值不稳
        let q = q.clamp(0.05, 30.0);

        let w0 = 2.0 * std::f64::consts::PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        // 用于峰值/架式滤波器的幅度比 A
        let a = 10f64.powf(gain_db / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match kind {
            FilterKind::Peaking => (
                1.0 + alpha * a,
                -2.0 * cos_w0,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos_w0,
                1.0 - alpha / a,
            ),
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
            // 常峰值增益（0 dB @ Fc）
            FilterKind::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha),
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
pub(super) struct BiquadState {
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl BiquadState {
    /// 处理一个样本。
    #[inline]
    pub(super) fn process(&mut self, c: &BiquadCoeffs, x: f64) -> f64 {
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// 清零历史（切换系数时避免把旧状态带过来）。
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}
