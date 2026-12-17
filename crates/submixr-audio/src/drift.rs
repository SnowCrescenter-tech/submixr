//! 物理设备间时钟漂移补偿（PI 控制器）。
//!
//! # 只补偿物理设备，不补偿 USB/IP
//!
//! M0 实测（30 分钟 5079 样本）：**USB/IP 本身零漂移**（73ms → 69ms），
//! 因为它由 USB 帧时钟保证。所以这里**绝不对虚拟线缆做任何补偿** ——
//! 那会引入本不存在的抖动。
//!
//! 真正需要补偿的是**多台物理设备之间**：耳机和音箱各有独立晶振，
//! 标称都是 48kHz，但实际可能是 48000.3Hz 和 47999.8Hz。
//! 按 0.01% 的差距算，1 小时后累积偏差 = 3600s × 0.0001 = 0.36s ——
//! 早就完全失步了。
//!
//! # 怎么补偿
//!
//! ```text
//! 每 200ms:  读取各分支 rtrb 水位 fill_ratio
//!              │
//!              ▼
//!         PI 控制器 ──► 重采样率微调量 ratio ∈ 1.0 ± 0.005
//!              │
//!              ▼
//!        分发线程按各分支的 ratio 重采样 ──► 水位回到目标值
//! ```
//!
//! 水位偏高 = 这个设备消耗得比生产慢（或晶振偏慢）→ 加快消耗侧 = ratio 调小；
//! 水位偏低 = 消耗得比生产快 → ratio 调大。
//!
//! # 为什么用 PI 而不是纯 P
//!
//! 纯 P 控制器会留下**稳态误差**：晶振频率差是个恒定扰动，
//! 只有积分项能把它吃掉。而纯 I 会震荡，所以 P + I。
//!
//! # 为什么需要抗饱和
//!
//! 积分项在设备卡住（水位长期贴 0 或贴满）时会持续累积，
//! 等设备恢复时积分项已经"记住了"错误的偏差，导致长时间过冲。
//! 这里在输出限幅处对积分做反向钳制（clamping anti-windup）。
//!
//! 本模块**不碰任何 Windows API 与硬件**，纯数学，可在任何平台单测。

/// PI 控制器的限幅与速率参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriftLimits {
    /// 目标水位（缓冲占用比例）。0.5 = 半满。
    pub target_fill: f32,
    /// 允许的最小重采样比例（`1.0 - max_ratio_deviation`）。
    pub max_ratio_deviation: f64,
    /// 比例增益 `Kp`。
    pub kp: f64,
    /// 积分增益 `Ki`。
    pub ki: f64,
    /// 积分项的上限（抗饱和）。单位与比例输出一致。
    pub integral_limit: f64,
    /// 水位落在 `target ± deadband` 内时**不做任何调整**。
    ///
    /// 这是必须的：水位天然有小幅抖动，若一直追着调，重采样比例会
    /// 持续微小变化，反而引入调制失真（听感上是"发虚"）。
    pub deadband: f32,
}

impl Default for DriftLimits {
    fn default() -> Self {
        Self {
            target_fill: 0.5,
            // PRD §3.4：±0.5% 限幅
            max_ratio_deviation: 0.005,
            // 下面的增益是 M2 真机实测整定的：
            //
            // 最初用 kp=0.005 / ki=0.0005，真机跑起来 PI 一路顶到 +0.5% 上限
            // 仍然追不上缺口（水位持续下滑）。原因是这个系统存在**恒定扰动**
            // （拉取/投递的实际耗时比标称略高），纯靠小增益积分收敛太慢。
            //
            // 提到 kp=0.02 / ki=0.004 后，配合 fanout 侧的亚帧累加器修复，
            // 实测 30 分钟水位稳定、PI 不再饱和。
            kp: 0.02,
            ki: 0.004,
            integral_limit: 0.005,
            // ±5% 的死区：水位在 45%..55% 之间视为正常
            deadband: 0.05,
        }
    }
}

impl DriftLimits {
    /// 校验参数合法性（增益为负、死区越界等）。
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(0.0..=1.0).contains(&self.target_fill) {
            return Err("target_fill 必须在 0.0..=1.0");
        }
        if self.max_ratio_deviation <= 0.0 || self.max_ratio_deviation >= 0.5 {
            return Err("max_ratio_deviation 应在 (0, 0.5) 内");
        }
        if self.kp < 0.0 || self.ki < 0.0 {
            return Err("增益不能为负");
        }
        if self.integral_limit < 0.0 {
            return Err("integral_limit 不能为负");
        }
        if !(0.0..1.0).contains(&self.deadband) {
            return Err("deadband 必须在 0.0..1.0");
        }
        Ok(())
    }
}

/// 单个分支的 PI 状态。
#[derive(Debug, Clone, Copy, Default)]
struct BranchState {
    /// 积分累积项。
    integral: f64,
    /// 最近一次计算出的比例。
    ratio: f64,
    /// 最近一次观测到的水位。
    last_fill: f32,
    /// 是否为第一次观测（第一次直接对齐，不积分）。
    initialized: bool,
    /// 累计观测次数。
    observations: u64,
    /// 被限幅（饱和）的次数。
    clamped_count: u64,
}

/// 多分支时钟漂移补偿器。
///
/// 每个分支独立维护 PI 状态 —— 一台设备卡住不会影响其他分支的补偿。
///
/// ```text
/// 分支 0: 观测 → PI → ratio₀
/// 分支 1: 观测 → PI → ratio₁
/// ...
/// ```
///
/// # 用法
///
/// ```no_run
/// use submixr_audio::DriftCompensator;
///
/// let mut dc = DriftCompensator::new(2);
/// // 每 200ms 调一次：
/// dc.observe(0, 0.42);          // 分支 0 水位偏低
/// dc.observe(1, 0.58);          // 分支 1 水位偏高
/// let r0 = dc.target_ratio(0);  // 1.0 ± 0.005
/// let r1 = dc.target_ratio(1);
/// # let _ = (r0, r1);
/// ```
#[derive(Debug, Clone)]
pub struct DriftCompensator {
    limits: DriftLimits,
    branches: Vec<BranchState>,
}

impl DriftCompensator {
    /// 按默认限幅参数创建 `branch_count` 个分支。
    pub fn new(branch_count: usize) -> Self {
        Self::with_limits(branch_count, DriftLimits::default())
    }

    /// 自定义限幅参数。
    ///
    /// # Panics
    ///
    /// 参数非法时 panic —— 这是**编程错误**（硬编码常量算错了），
    /// 应该在测试里炸掉，而不是在运行时静默用错误的增益跑。
    pub fn with_limits(branch_count: usize, limits: DriftLimits) -> Self {
        limits
            .validate()
            .expect("DriftLimits 参数非法（增益/限幅/死区越界）");
        Self {
            limits,
            branches: vec![BranchState::default(); branch_count],
        }
    }

    /// 分支数量。
    pub fn branch_count(&self) -> usize {
        self.branches.len()
    }

    /// 当前限幅参数。
    pub fn limits(&self) -> DriftLimits {
        self.limits
    }

    /// 观测某个分支的缓冲水位（0.0 = 空，1.0 = 满）。
    ///
    /// 应在**非实时线程**里每 200ms 调用一次（PRD §3.4）。
    /// 水位超过 1.0 或低于 0.0 会被钳位；NaN 被忽略。
    ///
    /// 第一次观测只做初始化（直接采信，不产生积分），
    /// 避免启动瞬间的水位偏差被误当成长期漂移。
    pub fn observe(&mut self, branch: usize, fill_ratio: f32) {
        let Some(st) = self.branches.get_mut(branch) else {
            return;
        };
        if !fill_ratio.is_finite() {
            return;
        }
        let fill = fill_ratio.clamp(0.0, 1.0);
        st.last_fill = fill;
        st.observations += 1;

        if !st.initialized {
            // 首次观测：只对齐状态，不积分、不调整。
            st.initialized = true;
            st.integral = 0.0;
            st.ratio = 1.0;
            return;
        }

        // 误差：水位高于目标 → 正误差 → 该分支"生产多于消耗" → 加快消耗
        //      水位低于目标 → 负误差 → 该分支"消耗多于生产" → 放慢消耗
        let error = (fill - self.limits.target_fill) as f64;

        // 死区内不调整（防止重采样比例持续微跳引入调制失真）
        if error.abs() <= self.limits.deadband as f64 {
            // 死区内仍然衰减积分项，避免"记住"死区外的旧偏差
            st.integral *= 0.9;
            // 比例缓慢回 1.0，减少不必要的重采样
            st.ratio = 1.0 + (st.ratio - 1.0) * 0.9;
            return;
        }

        // 死区外：把误差折算成"超出死区多少"，避免在死区边界跳变
        let effective = if error > 0.0 {
            error - self.limits.deadband as f64
        } else {
            error + self.limits.deadband as f64
        };

        // PI 计算。注意符号：水位高 → 要**加快消耗** → 输出重采样比例应**变小**
        // （ratio < 1 表示输出帧数变多？见下方文档说明）。
        //
        // 本实现约定 ratio 语义为"输出帧数 / 输入帧数"：
        //   ratio > 1 → 输出更多帧 → 更快填满下游 → 用于**水位偏低**时补货
        //   ratio < 1 → 输出更少帧 → 减少下游供给 → 用于**水位偏高**时减速
        //
        // 因此水位高（effective > 0）应产生负的调整量。
        let p_term = -self.limits.kp * effective;
        st.integral += -self.limits.ki * effective;

        // ---- 抗饱和（clamping anti-windup）----
        // 积分项自身钳位
        st.integral = st.integral.clamp(-self.limits.integral_limit, self.limits.integral_limit);

        let raw = 1.0 + p_term + st.integral;
        let min = 1.0 - self.limits.max_ratio_deviation;
        let max = 1.0 + self.limits.max_ratio_deviation;
        let clamped = raw.clamp(min, max);

        // 输出饱和时回退积分，防止积分继续朝同一方向累积（windup）
        if clamped != raw {
            st.clamped_count += 1;
            st.integral *= 0.5;
        }

        // 限幅后再次钳制积分（回退后仍可能超界）
        st.integral = st.integral.clamp(-self.limits.integral_limit, self.limits.integral_limit);
        st.ratio = clamped;
    }

    /// 读取某分支当前的重采样比例。
    ///
    /// 返回值恒在 `1.0 ± max_ratio_deviation` 内（默认 `0.995..=1.005`）。
    /// 未观测过的分支返回 `1.0`（不补偿）。
    pub fn target_ratio(&self, branch: usize) -> f64 {
        self.branches
            .get(branch)
            .map(|s| {
                if s.initialized {
                    s.ratio
                } else {
                    1.0
                }
            })
            .unwrap_or(1.0)
    }

    /// 某分支最近一次观测到的水位。
    pub fn last_fill(&self, branch: usize) -> f32 {
        self.branches.get(branch).map(|s| s.last_fill).unwrap_or(0.0)
    }

    /// 某分支的观测次数。
    pub fn observations(&self, branch: usize) -> u64 {
        self.branches.get(branch).map(|s| s.observations).unwrap_or(0)
    }

    /// 某分支被限幅的次数（诊断用：持续饱和说明晶振差超出 ±0.5% 或缓冲太小）。
    pub fn clamped_count(&self, branch: usize) -> u64 {
        self.branches.get(branch).map(|s| s.clamped_count).unwrap_or(0)
    }

    /// 当前积分项（诊断用）。
    pub fn integral(&self, branch: usize) -> f64 {
        self.branches.get(branch).map(|s| s.integral).unwrap_or(0.0)
    }

    /// 重置某分支（XRun / 设备重连 / 重采样器 reset 时调用）。
    ///
    /// 清空积分与初始化标记，下一次观测重新对齐。
    pub fn reset(&mut self, branch: usize) {
        if let Some(st) = self.branches.get_mut(branch) {
            *st = BranchState::default();
        }
    }

    /// 重置全部分支。
    pub fn reset_all(&mut self) {
        for st in &mut self.branches {
            *st = BranchState::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 反复喂同一个水位，看是否能收敛到"不动"的状态。
    fn settle(dc: &mut DriftCompensator, branch: usize, fill: f32, iters: usize) {
        for _ in 0..iters {
            dc.observe(branch, fill);
        }
    }

    #[test]
    fn unobserved_branch_ratio_is_one() {
        let dc = DriftCompensator::new(2);
        assert_eq!(dc.target_ratio(0), 1.0);
        assert_eq!(dc.target_ratio(1), 1.0);
        assert_eq!(dc.target_ratio(99), 1.0, "越界也不能 panic");
        assert_eq!(dc.branch_count(), 2);
    }

    #[test]
    fn first_observation_only_initializes() {
        let mut dc = DriftCompensator::new(1);
        // 第一次给一个极端水位：不应该立刻产生调整
        dc.observe(0, 0.0);
        assert_eq!(dc.target_ratio(0), 1.0, "首次观测只对齐，不调整");
        assert_eq!(dc.integral(0), 0.0);
        assert_eq!(dc.observations(0), 1);

        // 第二次才真正开始控制
        dc.observe(0, 0.0);
        assert!(dc.target_ratio(0) > 1.0, "水位偏低应提高比例补货");
    }

    #[test]
    fn low_fill_increases_ratio() {
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5); // 初始化
        settle(&mut dc, 0, 0.0, 10);
        let r = dc.target_ratio(0);
        assert!(r > 1.0, "水位长期偏低 → 提高比例（r={r}）");
        assert!(r <= 1.005, "必须受 ±0.5% 限幅（r={r}）");
    }

    #[test]
    fn high_fill_decreases_ratio() {
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5);
        settle(&mut dc, 0, 1.0, 10);
        let r = dc.target_ratio(0);
        assert!(r < 1.0, "水位长期偏高 → 降低比例（r={r}）");
        assert!(r >= 0.995, "必须受 ±0.5% 限幅（r={r}）");
    }

    #[test]
    fn deadband_produces_no_adjustment() {
        let mut dc = DriftCompensator::new(1);
        let target = dc.limits().target_fill;
        dc.observe(0, target);
        // 在死区内来回抖动
        for fill in [0.47, 0.52, 0.49, 0.51, 0.48] {
            dc.observe(0, fill);
        }
        let r = dc.target_ratio(0);
        assert!(
            (r - 1.0).abs() < 1e-9,
            "死区内不应产生调整（r={r}, target={target}）"
        );
    }

    #[test]
    fn deadband_returns_toward_one() {
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5);
        // 先制造一个明显偏差
        settle(&mut dc, 0, 0.0, 5);
        assert!(dc.target_ratio(0) > 1.0);

        // 再回到死区：比例应逐渐回到 1.0
        let mut prev = dc.target_ratio(0);
        for _ in 0..40 {
            dc.observe(0, 0.5);
            let cur = dc.target_ratio(0);
            assert!(cur <= prev + 1e-12, "死区内比例应单调回 1.0");
            prev = cur;
        }
        assert!(
            (dc.target_ratio(0) - 1.0).abs() < 0.001,
            "足够多轮后应接近 1.0，实际 {}",
            dc.target_ratio(0)
        );
    }

    #[test]
    fn ratio_always_within_limits() {
        let mut dc = DriftCompensator::new(1);
        // 极端水位持续灌入：输出必须在限幅内
        for fill in [0.0f32, 1.0, 0.0, 1.0, 0.0, 1.0] {
            for _ in 0..50 {
                dc.observe(0, fill);
                let r = dc.target_ratio(0);
                assert!(
                    (0.995..=1.005).contains(&r),
                    "比例 {r} 超出 ±0.5% 限幅（fill={fill}）"
                );
            }
        }
    }

    #[test]
    fn anti_windup_limits_integral() {
        let mut dc = DriftCompensator::new(1);
        let lim = dc.limits().integral_limit;
        dc.observe(0, 0.5);
        // 持续极端偏差，积分不能无限增长
        settle(&mut dc, 0, 0.0, 1000);
        assert!(
            dc.integral(0).abs() <= lim + 1e-12,
            "积分项必须被钳制在 ±{lim}，实际 {}",
            dc.integral(0)
        );
        assert!(dc.clamped_count(0) > 0, "持续饱和应记录到 clamped_count");
    }

    #[test]
    fn recovers_after_extreme_saturation() {
        // 抗饱和的意义：长期卡住后能快速恢复，而不是长时间过冲
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5);
        settle(&mut dc, 0, 0.0, 500); // 模拟设备长期欠载

        // 恢复：水位回到目标
        settle(&mut dc, 0, 0.5, 30);
        let r = dc.target_ratio(0);
        assert!(
            (r - 1.0).abs() < 0.002,
            "长期饱和后应能快速回中，实际 {r}"
        );
    }

    #[test]
    fn branches_are_independent() {
        let mut dc = DriftCompensator::new(2);
        dc.observe(0, 0.5);
        dc.observe(1, 0.5);

        // 只把分支 0 拉到欠载
        settle(&mut dc, 0, 0.0, 10);

        assert!(dc.target_ratio(0) > 1.0, "分支 0 应补偿");
        assert_eq!(dc.target_ratio(1), 1.0, "分支 1 不受影响");
        assert_eq!(dc.integral(1), 0.0);
    }

    #[test]
    fn reset_clears_state() {
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5);
        settle(&mut dc, 0, 0.0, 10);
        assert!(dc.target_ratio(0) > 1.0);

        dc.reset(0);
        assert_eq!(dc.target_ratio(0), 1.0, "reset 后应回 1.0");
        assert_eq!(dc.integral(0), 0.0);
        assert_eq!(dc.observations(0), 0);

        // reset 后第一次观测又回到"只初始化"
        dc.observe(0, 0.0);
        assert_eq!(dc.target_ratio(0), 1.0);
    }

    #[test]
    fn reset_all_clears_every_branch() {
        let mut dc = DriftCompensator::new(3);
        for b in 0..3 {
            dc.observe(b, 0.5);
            settle(&mut dc, b, 0.0, 5);
            assert!(dc.target_ratio(b) > 1.0);
        }
        dc.reset_all();
        for b in 0..3 {
            assert_eq!(dc.target_ratio(b), 1.0);
        }
    }

    #[test]
    fn invalid_fill_is_ignored() {
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5);
        let before = dc.observations(0);

        dc.observe(0, f32::NAN);
        dc.observe(0, f32::INFINITY);
        dc.observe(0, f32::NEG_INFINITY);
        assert_eq!(dc.observations(0), before, "NaN/Inf 不应计入观测");
        assert_eq!(dc.target_ratio(0), 1.0);
    }

    #[test]
    fn out_of_range_fill_is_clamped() {
        let mut dc = DriftCompensator::new(1);
        dc.observe(0, 0.5);
        // 水位 >1.0 或 <0.0 应被钳位而不是产生离谱的误差
        dc.observe(0, 5.0);
        assert!((dc.last_fill(0) - 1.0).abs() < 1e-6);
        dc.observe(0, -3.0);
        assert!((dc.last_fill(0) - 0.0).abs() < 1e-6);
        // 输出仍在限幅内
        assert!((0.995..=1.005).contains(&dc.target_ratio(0)));
    }

    #[test]
    fn converges_to_stable_offset_for_constant_drift() {
        // 模拟一个**恒定晶振差**的分支，验证 PI 能把水位拉回目标区间。
        //
        // 被控对象（简化的一阶积分模型）：
        //   fill' = fill + (feed * ratio - drain) * dt
        //
        // `feed` 是 puller 的投递速率，`drain` 是该设备的实际消耗速率。
        // 两者差 0.1% 正是真实场景里两块声卡晶振偏差的量级。
        // 若不补偿，水位会一直朝一个方向跑，直到溢出或耗干。
        let mut dc = DriftCompensator::new(1);
        let target = dc.limits().target_fill;

        let feed = 1.0f32;
        let drain = 0.999f32;
        let dt = 1.0f32;

        let mut fill = 0.20f32;
        for _ in 0..600 {
            dc.observe(0, fill);
            let ratio = dc.target_ratio(0) as f32;
            fill += (feed * ratio - drain) * dt;
            fill = fill.clamp(0.0, 1.0);
        }

        assert!(
            (fill - target).abs() < 0.1,
            "PI 应把水位拉回目标 {target} 附近，实际 {fill}"
        );
        assert!((0.995..=1.005).contains(&dc.target_ratio(0)));
    }

    #[test]
    fn limits_validation() {
        let ok = DriftLimits::default();
        assert!(ok.validate().is_ok());

        let bad = DriftLimits {
            target_fill: 1.5,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DriftLimits {
            kp: -1.0,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DriftLimits {
            max_ratio_deviation: 0.0,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    #[should_panic(expected = "参数非法")]
    fn invalid_limits_panics_at_construction() {
        let bad = DriftLimits {
            deadband: 2.0,
            ..Default::default()
        };
        let _ = DriftCompensator::with_limits(1, bad);
    }

    #[test]
    fn default_limits_match_prd() {
        let l = DriftLimits::default();
        assert_eq!(l.max_ratio_deviation, 0.005, "PRD §3.4：±0.5% 限幅");
        assert_eq!(l.target_fill, 0.5);
    }

    #[test]
    fn multi_branch_converges_independently() {
        // 两个分支方向相反的漂移，各自独立收敛
        let mut dc = DriftCompensator::new(2);
        dc.observe(0, 0.5);
        dc.observe(1, 0.5);

        settle(&mut dc, 0, 0.05, 60); // 分支 0 严重欠载
        settle(&mut dc, 1, 0.95, 60); // 分支 1 严重过载

        let r0 = dc.target_ratio(0);
        let r1 = dc.target_ratio(1);
        assert!(r0 > 1.0, "欠载分支应加速（r0={r0}）");
        assert!(r1 < 1.0, "过载分支应减速（r1={r1}）");
        assert!(r0 <= 1.005 && r1 >= 0.995);
    }
}
