//! 多段参量均衡器 `DynamicEq` 与参数常量定义。

use crate::{DspError, SAMPLE_RATE};

use super::biquad::{BiquadCoeffs, FilterKind};
use super::fade::BandRuntime;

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
            let freq = if let Some(&freq) = DEFAULT_FREQUENCIES.get(i) {
                freq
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

    /// 设置预放大（dB），会钳到 [-20, +20]，非有限值保留原设置。
    pub fn set_preamp(&mut self, db: f32) {
        if !db.is_finite() {
            return;
        }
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
        self.configure_band(idx, kind, freq, gain_db, q, self.is_band_enabled(idx))
    }

    /// 导入配置时将开关和参数一起应用，避免在相邻两次设置间启动多余的淡化。
    pub(crate) fn configure_band(
        &mut self,
        idx: usize,
        kind: FilterKind,
        freq: f64,
        gain_db: f32,
        q: f32,
        enabled: bool,
    ) -> Result<(), DspError> {
        if !gain_db.is_finite() || !q.is_finite() {
            return Err(DspError::InvalidParameter("增益和 Q 必须是有限数值".into()));
        }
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

        band.enabled = enabled;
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

    /// 每块只筛选一次有效段。栈上的引用按级联顺序排列，淡出中的段仍参与计算。
    fn process_block<T: Copy + Into<f64>>(
        &mut self,
        samples: &mut [T],
        convert: impl Fn(f64) -> T,
    ) {
        let mut stages = self.runtimes.iter_mut().filter(|rt| !rt.can_bypass());
        let mut active: [_; MAX_BANDS] = std::array::from_fn(|_| stages.next());
        if active[0].is_none() {
            for sample in samples {
                *sample = convert((*sample).into() * self.preamp_linear);
            }
            return;
        }
        for sample in samples {
            let mut x = (*sample).into() * self.preamp_linear;
            for stage in active.iter_mut().map_while(Option::as_deref_mut) {
                x = stage.process(x);
            }
            *sample = convert(x);
        }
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
        self.process_block(samples, |x| x.clamp(-1.0, 1.0) as f32);
    }

    /// 处理 i16 样本（范围为 i16 量级），原地修改。
    ///
    /// 这是给虚拟麦克风链路用的：`nnnoiseless` 与 UAC1 都是 i16 量级。
    pub fn process_i16(&mut self, samples: &mut [i16]) {
        if !self.enabled || self.is_flat() {
            return;
        }
        self.process_block(samples, |x| x.clamp(-32_768.0, 32_767.0) as i16);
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

    /// 是否所有段都已直通、淡化已结束且预放大为单位增益。
    pub fn is_flat(&self) -> bool {
        self.preamp_linear == 1.0 && self.runtimes.iter().all(BandRuntime::can_bypass)
    }
}
