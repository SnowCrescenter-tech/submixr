//! EqualizerAPO 解析告警与解析结果类型定义。

/// 解析产出的非阻塞警告。
///
/// UI 应该用**黄色**展示（不是红色错误），且**不中断**配置加载。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// 行号（1 起）。
    pub line: usize,
    /// 原始行内容（已 trim）。
    pub source: String,
    /// 警告类型。
    pub kind: WarningKind,
}

/// 警告的具体原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WarningKind {
    /// 不支持的指令（如 `GraphicEQ`）。
    UnsupportedCommand(String),
    /// 语法无法识别。
    Malformed(String),
    /// `Include:` 的路径被拒绝（安全策略）。
    IncludeRejected(String),
    /// 段数超出上限，后续段被忽略。
    TooManyBands,
    /// 参数超出范围（已钳位）。
    ParameterClamped(String),
}

impl core::fmt::Display for Warning {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let reason = match &self.kind {
            WarningKind::UnsupportedCommand(c) => format!("不支持的指令 {c}"),
            WarningKind::Malformed(m) => format!("语法无法识别：{m}"),
            WarningKind::IncludeRejected(p) => format!("Include 路径被拒绝：{p}"),
            WarningKind::TooManyBands => "段数超上限，已忽略".to_string(),
            WarningKind::ParameterClamped(m) => format!("参数已钳位：{m}"),
        };
        write!(f, "第 {} 行：{reason}（{}）", self.line, self.source)
    }
}

/// 解析结果。
#[derive(Debug, Clone, Default)]
pub struct ParseOutcome {
    /// 已应用的段数。
    pub applied_bands: usize,
    /// 预放大（dB），若配置里有 `Preamp:`。
    pub preamp_db: Option<f32>,
    /// 警告列表（非阻塞）。
    pub warnings: Vec<Warning>,
}

impl ParseOutcome {
    /// 是否有警告。
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }
}
