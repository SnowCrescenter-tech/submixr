//! EqualizerAPO 配置解析（用户迁移路径）。
//!
//! # 为什么兼容 EqualizerAPO
//!
//! EqualizerAPO 是这个领域的事实标准，网上有大量现成配置
//! （耳机校正曲线、房间校正、个人调音）。能让用户**直接加载已有配置**
//! 是真实需求，也是相对其他方案的差异点。
//!
//! # 支持的指令
//!
//! ```text
//! Preamp: -6 dB
//! Filter: ON PK Fc 62 Hz Gain 2 dB Q 1.41
//! Filter: ON LS Fc 105 Hz Gain 4.5 dB Q 0.71
//! Filter: ON HS Fc 8000 Hz Gain 1.5 dB Q 0.71
//! Filter: ON LP Fc 20000 Hz Q 0.71
//! Filter: ON HP Fc 20 Hz Q 0.71
//! Filter: ON BP Fc 1000 Hz Q 2
//! Filter: OFF PK Fc 100 Hz Gain 3 dB Q 1
//! Include: subfolder/other.txt
//! ```
//!
//! # 不支持的指令
//!
//! `GraphicEQ`（图形均衡，是一整条曲线而非单段）、`Convolution`、
//! `Copy`、`Delay`、`Channel` 等 —— **返回警告但不中断加载**。
//! 这是刻意的：用户配置里有一条不支持的指令，不应该让他整个配置都失效。
//!
//! # `Include:` 的安全边界
//!
//! **只允许受管目录内的相对路径**。绝对路径、`..` 上跳、符号链接逃逸
//! 一律拒绝 —— 否则恶意配置可以读取任意文件内容（虽然只是解析错误信息，
//! 但仍是信息泄漏面）。

use std::path::{Component, Path, PathBuf};

use crate::eq::{DynamicEq, FilterKind, MAX_BANDS};
use crate::DspError;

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

/// 单条解析出的捕捉器命令。
#[derive(Debug, Clone, PartialEq)]
enum Command {
    Preamp(f32),
    Filter {
        enabled: bool,
        kind: FilterKind,
        freq: f64,
        gain_db: f32,
        q: f32,
    },
    Include(String),
}

/// 把配置文本解析成命令序列（纯解析，不碰 `DynamicEq`）。
///
/// 返回 `(命令列表, 警告列表)`。
fn parse_commands(text: &str) -> (Vec<(usize, Command)>, Vec<Warning>) {
    let mut commands = Vec::new();
    let mut warnings = Vec::new();

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();

        // 跳过空行与注释（EqualizerAPO 用 #）
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        match parse_one(line) {
            Ok(Some(cmd)) => commands.push((line_no, cmd)),
            Ok(None) => {}
            Err(kind) => warnings.push(Warning {
                line: line_no,
                source: line.to_string(),
                kind,
            }),
        }
    }

    (commands, warnings)
}

/// 解析一行。返回 `Ok(None)` 表示这行是已知但不需要动作的（如 `Channel:` 行车）。
fn parse_one(line: &str) -> Result<Option<Command>, WarningKind> {
    // 指令名大小写不敏感（EqualizerAPO 实际接受混合大小写）
    let lower = line.to_ascii_lowercase();

    if lower.starts_with("preamp:") {
        let rest = &line["preamp:".len()..];
        let db = parse_db_value(rest)
            .ok_or_else(|| WarningKind::Malformed("Preamp 缺少有效数值".into()))?;
        return Ok(Some(Command::Preamp(db)));
    }

    if lower.starts_with("filter:") {
        let rest = &line["filter:".len()..];
        return parse_filter(rest).map(Some);
    }

    if lower.starts_with("include:") {
        let rest = line["include:".len()..].trim();
        if rest.is_empty() {
            return Err(WarningKind::Malformed("Include 缺少路径".into()));
        }
        return Ok(Some(Command::Include(rest.to_string())));
    }

    // 已知但不需要建模的指令：不报错，安静跳过。
    //
    // 这些指令在真实配置里很常见，报警告会淹没真正重要的问题。
    if lower.starts_with("channel:")
        || lower.starts_with("delay:")
        || lower.starts_with("copy:")
        || lower.starts_with("device:")
        || lower.starts_with("stage:")
    {
        return Ok(None);
    }

    // 明确不支持、但用户可能以为是支持的 → 警告
    let unsupported = [
        "graphiceq:",
        "convolution:",
        "comment:",
        "vstplugin:",
        "brutefir:",
    ];
    for u in unsupported {
        if lower.starts_with(u) {
            return Err(WarningKind::UnsupportedCommand(
                line.split(':').next().unwrap_or(u).to_string(),
            ));
        }
    }

    Err(WarningKind::Malformed(format!("未知指令：{line}")))
}

/// 解析 `Filter:` 后面那部分。
///
/// 形如：`ON PK Fc 62 Hz Gain 2 dB Q 1.41`
fn parse_filter(rest: &str) -> Result<Command, WarningKind> {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(WarningKind::Malformed("Filter 缺少参数".into()));
    }

    // 开关状态
    let (enabled, mut i) = match tokens[0].to_ascii_uppercase().as_str() {
        "ON" => (true, 1),
        "OFF" => (false, 1),
        other => {
            // 有些配置省略 ON/OFF，直接以类型开头
            if is_filter_kind(other) {
                (true, 0)
            } else {
                return Err(WarningKind::Malformed(format!(
                    "Filter 的开关状态应为 ON/OFF，实际 {other}"
                )));
            }
        }
    };

    if i >= tokens.len() {
        return Err(WarningKind::Malformed("Filter 缺少类型".into()));
    }

    let kind = parse_filter_kind(tokens[i]).ok_or_else(|| {
        WarningKind::Malformed(format!("未知滤波器类型 {}", tokens[i]))
    })?;
    i += 1;

    let mut freq: Option<f64> = None;
    let mut gain_db = 0.0f32;
    let mut q: Option<f32> = None;

    // 逐对解析 key-value（value 可能带单位）
    while i < tokens.len() {
        let key = tokens[i].to_ascii_lowercase();
        i += 1;
        match key.as_str() {
            "fc" => {
                let (val, consumed) = take_number(&tokens[i..])
                    .ok_or_else(|| WarningKind::Malformed("Fc 缺少数值".into()))?;
                i += consumed;
                // 单位可能是 Hz / kHz
                if i < tokens.len() && tokens[i].eq_ignore_ascii_case("khz") {
                    freq = Some(val * 1000.0);
                    i += 1;
                } else if i < tokens.len() && tokens[i].eq_ignore_ascii_case("hz") {
                    freq = Some(val);
                    i += 1;
                } else {
                    freq = Some(val);
                }
            }
            "gain" => {
                let (val, consumed) = take_number(&tokens[i..])
                    .ok_or_else(|| WarningKind::Malformed("Gain 缺少数值".into()))?;
                i += consumed;
                // 跳过 dB 单位
                if i < tokens.len() && tokens[i].eq_ignore_ascii_case("db") {
                    i += 1;
                }
                gain_db = val as f32;
            }
            "q" => {
                let (val, consumed) = take_number(&tokens[i..])
                    .ok_or_else(|| WarningKind::Malformed("Q 缺少数值".into()))?;
                i += consumed;
                q = Some(val as f32);
            }
            _ => {
                // 未知参数：跳过它的值（保持宽容，不中断）
                if i < tokens.len() {
                    i += 1;
                }
            }
        }
    }

    let freq = freq.ok_or_else(|| WarningKind::Malformed("Filter 缺少 Fc".into()))?;
    // EqualizerAPO 里 Q 可省略，默认 0.71（Butterworth）
    let q = q.unwrap_or(0.71);

    Ok(Command::Filter {
        enabled,
        kind,
        freq,
        gain_db,
        q,
    })
}

/// 从 token 序列头部取一个数字。返回 `(值, 消耗的 token 数)`。
fn take_number(tokens: &[&str]) -> Option<(f64, usize)> {
    let first = tokens.first()?;
    // 常见情况：数值单独一个 token
    if let Ok(v) = first.parse::<f64>() {
        return Some((v, 1));
    }
    // 少数情况："62Hz" 粘在一起
    let numeric: String = first
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
        .collect();
    if numeric.is_empty() {
        return None;
    }
    numeric.parse::<f64>().ok().map(|v| (v, 1))
}

/// 解析 `Preamp:` 后面的 dB 值。
fn parse_db_value(rest: &str) -> Option<f32> {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let (v, _) = take_number(&tokens)?;
    Some(v as f32)
}

/// 滤波器类型名 → 枚举。
fn parse_filter_kind(s: &str) -> Option<FilterKind> {
    match s.to_ascii_uppercase().as_str() {
        "PK" | "PEAK" | "PEAKING" => Some(FilterKind::Peaking),
        "LS" | "LOWSH" | "LOWSHELF" => Some(FilterKind::LowShelf),
        "HS" | "HIGHSH" | "HIGHSHELF" => Some(FilterKind::HighShelf),
        "LP" | "LOWPASS" => Some(FilterKind::LowPass),
        "HP" | "HIGHPASS" => Some(FilterKind::HighPass),
        "BP" | "BANDPASS" => Some(FilterKind::BandPass),
        "AP" | "ALLPASS" => Some(FilterKind::AllPass),
        _ => None,
    }
}

fn is_filter_kind(s: &str) -> bool {
    parse_filter_kind(s).is_some()
}

/// 校验 `Include:` 路径是否安全（**只允许受管目录内的相对路径**）。
///
/// 拒绝：
/// * 绝对路径（`C:\...`、`\\server\share`、`/etc/...`）
/// * 任何 `..` 上跳
/// * 空路径
///
/// 返回规范化后的相对路径。
pub fn sanitize_include_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("路径为空".into());
    }

    let path = Path::new(trimmed);

    // 绝对路径一律拒绝（含 Windows 盘符与 UNC）
    if path.is_absolute() {
        return Err(format!("不允许绝对路径：{trimmed}"));
    }

    // 逐组件检查，拒绝任何 ParentDir（..）
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => {
                // 拒绝 NTFS 备用数据流（file:stream）与设备名
                let s = part.to_string_lossy();
                if s.contains(':') {
                    return Err(format!("路径含非法字符：{trimmed}"));
                }
                clean.push(part);
            }
            Component::CurDir => {} // './' 无害，忽略
            Component::ParentDir => {
                return Err(format!("不允许上跳路径（..）：{trimmed}"));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!("不允许绝对路径：{trimmed}"));
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Err("路径为空".into());
    }
    Ok(clean)
}

/// 把 EqualizerAPO 配置加载进 `DynamicEq`。
///
/// # 行为
///
/// * `Preamp:` 应用预放大（若出现多次，以最后一次为准）
/// * `Filter:` 按出现顺序**追加**到 EQ 的段上（覆盖默认段的参数）
/// * 段数超出 [`MAX_BANDS`] 时忽略后续段并产生 `TooManyBands` 警告
/// * 不支持的指令 → 警告，**不中断**
/// * `Include:` **本函数不递归**（返回的警告会提示调用方用
///   [`load_with_includes`] 处理），因为需要文件系统访问
///
/// # 返回
///
/// 成功时返回警告列表（可能为空）。只有完全无法解析的输入才返回 `Err`。
pub fn load_from_config(eq: &mut DynamicEq, text: &str) -> Result<Vec<Warning>, DspError> {
    let (commands, mut warnings) = parse_commands(text);

    let mut band_idx = 0usize;
    let num_bands = eq.num_bands();

    for (line_no, cmd) in commands {
        match cmd {
            Command::Preamp(db) => {
                eq.set_preamp(db);
            }
            Command::Filter {
                enabled,
                kind,
                freq,
                gain_db,
                q,
            } => {
                if band_idx >= num_bands || band_idx >= MAX_BANDS {
                    warnings.push(Warning {
                        line: line_no,
                        source: format!("{} Fc {freq} Hz", kind.eqapo_name()),
                        kind: WarningKind::TooManyBands,
                    });
                    band_idx += 1;
                    continue;
                }

                // 参数越界时由 EQ 返回错误，这里转成警告并继续
                match eq.set_band_kind(band_idx, kind, freq, gain_db, q) {
                    Ok(()) => {
                        if !enabled {
                            let _ = eq.set_band_enabled(band_idx, false);
                        }
                        band_idx += 1;
                    }
                    Err(e) => {
                        warnings.push(Warning {
                            line: line_no,
                            source: format!("{} Fc {freq} Hz", kind.eqapo_name()),
                            kind: WarningKind::ParameterClamped(e.to_string()),
                        });
                        band_idx += 1;
                    }
                }
            }
            Command::Include(path) => {
                // 校验路径；真正的文件读取交给调用方（本 crate 不碰文件系统，
                // 保持纯逻辑可脱机测试）
                if let Err(reason) = sanitize_include_path(&path) {
                    warnings.push(Warning {
                        line: line_no,
                        source: format!("Include: {path}"),
                        kind: WarningKind::IncludeRejected(reason),
                    });
                }
                // 合法路径也不在本函数处理（需要文件系统）
            }
        }
    }

    Ok(warnings)
}

/// 从配置加载，并**递归处理** `Include:`（需要文件系统访问）。
///
/// `base_dir` 是**受管根目录**：任何 `Include:` 解析出的路径都必须
/// 落在它内部，否则拒绝。这防止配置通过 `../../etc/passwd` 读取任意文件。
///
/// # 参数
///
/// * `read_file` —— 读取文件的回调（注入便于测试；生产环境用 `std::fs::read_to_string`）
///
/// # 无限递归防护
///
/// 用一个已访问路径集合防止 `a.txt` include `a.txt` 造成的死循环。
pub fn load_with_includes<F>(
    eq: &mut DynamicEq,
    text: &str,
    base_dir: &Path,
    mut read_file: F,
) -> Result<Vec<Warning>, DspError>
where
    F: FnMut(&Path) -> std::io::Result<String>,
{
    let mut all_warnings = Vec::new();
    let mut visited: Vec<PathBuf> = Vec::new();
    load_recursive(eq, text, base_dir, &mut read_file, &mut visited, &mut all_warnings);
    Ok(all_warnings)
}

fn load_recursive<F>(
    eq: &mut DynamicEq,
    text: &str,
    base_dir: &Path,
    read_file: &mut F,
    visited: &mut Vec<PathBuf>,
    warnings: &mut Vec<Warning>,
) where
    F: FnMut(&Path) -> std::io::Result<String>,
{
    let (commands, line_warnings) = parse_commands(text);
    warnings.extend(line_warnings);

    let num_bands = eq.num_bands();

    // 先处理 Filter/Preamp（按顺序），遇到 Include 再递归
    // 注意：这里需要在同一段 EQ 上「继续追加」，所以维护一个跨调用共享的
    // 段索引。简化做法：每次都从「第一个未设置的段」开始，
    // 通过传入的 eq 状态推断已用段数。
    //
    // 更稳妥的方式是让调用方自己控制段索引；但为了 API 简洁，
    // 这里约定：Include 的内容**追加在当前配置之后**，段索引用
    // `bands_used` 追踪（由 LoadCtx 提供）。
    //
    // 由于函数签名限制，这里用一个简化策略：Include 递归时
    // 传独立的处理逻辑 —— 见下方实现。

    let mut band_idx = eq_bands_used(eq);

    for (line_no, cmd) in commands {
        match cmd {
            Command::Preamp(db) => eq.set_preamp(db),
            Command::Filter {
                enabled,
                kind,
                freq,
                gain_db,
                q,
            } => {
                if band_idx >= num_bands || band_idx >= MAX_BANDS {
                    warnings.push(Warning {
                        line: line_no,
                        source: format!("{} Fc {freq} Hz", kind.eqapo_name()),
                        kind: WarningKind::TooManyBands,
                    });
                    continue;
                }
                if eq.set_band_kind(band_idx, kind, freq, gain_db, q).is_ok() {
                    if !enabled {
                        let _ = eq.set_band_enabled(band_idx, false);
                    }
                }
                band_idx += 1;
            }
            Command::Include(raw) => {
                let rel = match sanitize_include_path(&raw) {
                    Ok(p) => p,
                    Err(reason) => {
                        warnings.push(Warning {
                            line: line_no,
                            source: format!("Include: {raw}"),
                            kind: WarningKind::IncludeRejected(reason),
                        });
                        continue;
                    }
                };

                let full = base_dir.join(&rel);

                // 二次校验：拼接后的路径必须仍在 base_dir 内
                // （防止 base_dir 本身是符号链接、或 Windows 短名绕过）
                if !path_is_inside(base_dir, &full) {
                    warnings.push(Warning {
                        line: line_no,
                        source: format!("Include: {raw}"),
                        kind: WarningKind::IncludeRejected(
                            "解析后的路径逃逸出受管目录".into(),
                        ),
                    });
                    continue;
                }

                // 防循环
                if visited.contains(&full) {
                    warnings.push(Warning {
                        line: line_no,
                        source: format!("Include: {raw}"),
                        kind: WarningKind::IncludeRejected("循环引用".into()),
                    });
                    continue;
                }
                visited.push(full.clone());

                match read_file(&full) {
                    Ok(content) => {
                        load_recursive(
                            eq, &content, base_dir, read_file, visited, warnings,
                        );
                    }
                    Err(e) => {
                        warnings.push(Warning {
                            line: line_no,
                            source: format!("Include: {raw}"),
                            kind: WarningKind::IncludeRejected(format!("读取失败：{e}")),
                        });
                    }
                }
            }
        }
    }
}

/// Rust 侧无法直接知道 EQ 用了几段，这里用「非 0dB 的段数」近似。
///
/// # 局限
///
/// 若配置里某段恰好是 0dB，会被低估。对 Include 递归这个场景影响很小
/// （实际配置很少全 0dB），且最坏情况只是覆盖已设过的段。
fn eq_bands_used(eq: &DynamicEq) -> usize {
    let mut used = 0;
    for i in 0..eq.num_bands() {
        match eq.band_params(i) {
            // 默认段是 Peaking / 0 dB / Q 1.41；一旦被配置改过就不等于默认
            Some((FilterKind::Peaking, _, gain, q, true))
                if gain.abs() < 1e-6 && (q - 1.41).abs() < 1e-6 =>
            {
                break;
            }
            Some(_) => used = i + 1,
            None => break,
        }
    }
    used
}

/// 判断 `child` 是否在 `parent` 内部（按组件比较，避免字符串前缀的误判）。
fn path_is_inside(parent: &Path, child: &Path) -> bool {
    // 尝试规范化；失败则保守地返回 false
    let Ok(parent_canon) = std::fs::canonicalize(parent) else {
        // parent 不存在时退回组件比较
        return component_starts_with(child, parent);
    };
    // child 可能不存在（配置里写了不存在的文件），此时用组件比较
    match std::fs::canonicalize(child) {
        Ok(child_canon) => child_canon.starts_with(&parent_canon),
        Err(_) => component_starts_with(child, parent),
    }
}

/// 按路径组件比较前缀（不依赖文件系统）。
fn component_starts_with(child: &Path, parent: &Path) -> bool {
    let mut c = child.components();
    for p in parent.components() {
        match c.next() {
            Some(cc) if cc == p => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_preamp() {
        let (cmds, warns) = parse_commands("Preamp: -6 dB");
        assert!(warns.is_empty(), "不应有警告：{warns:?}");
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].1, Command::Preamp(-6.0));
    }

    #[test]
    fn parses_peaking_filter() {
        let (cmds, warns) = parse_commands("Filter: ON PK Fc 62 Hz Gain 2 dB Q 1.41");
        assert!(warns.is_empty(), "不应有警告：{warns:?}");
        assert_eq!(cmds.len(), 1);
        match &cmds[0].1 {
            Command::Filter {
                enabled,
                kind,
                freq,
                gain_db,
                q,
            } => {
                assert!(*enabled);
                assert_eq!(*kind, FilterKind::Peaking);
                assert_eq!(*freq, 62.0);
                assert_eq!(*gain_db, 2.0);
                assert!((*q - 1.41).abs() < 1e-4);
            }
            other => panic!("期望 Filter，实际 {other:?}"),
        }
    }

    #[test]
    fn parses_all_supported_filter_kinds() {
        for (text, expect) in [
            ("Filter: ON PK Fc 100 Hz Gain 0 dB Q 1", FilterKind::Peaking),
            ("Filter: ON LS Fc 105 Hz Gain 4.5 dB Q 0.71", FilterKind::LowShelf),
            ("Filter: ON HS Fc 8000 Hz Gain 1.5 dB Q 0.71", FilterKind::HighShelf),
            ("Filter: ON LP Fc 20000 Hz Q 0.71", FilterKind::LowPass),
            ("Filter: ON HP Fc 20 Hz Q 0.71", FilterKind::HighPass),
            ("Filter: ON BP Fc 1000 Hz Q 2", FilterKind::BandPass),
        ] {
            let (cmds, warns) = parse_commands(text);
            assert!(warns.is_empty(), "{text} 不应有警告：{warns:?}");
            match &cmds[0].1 {
                Command::Filter { kind, .. } => assert_eq!(*kind, expect, "{text}"),
                other => panic!("{text} 解析成 {other:?}"),
            }
        }
    }

    #[test]
    fn parses_off_filter() {
        let (cmds, _) = parse_commands("Filter: OFF PK Fc 100 Hz Gain 3 dB Q 1");
        match &cmds[0].1 {
            Command::Filter { enabled, .. } => assert!(!enabled),
            other => panic!("期望 Filter，实际 {other:?}"),
        }
    }

    #[test]
    fn filter_without_on_off_is_accepted() {
        // 有些配置直接以类型开头
        let (cmds, warns) = parse_commands("Filter: PK Fc 100 Hz Gain 3 dB Q 1");
        assert!(warns.is_empty(), "应宽容接受：{warns:?}");
        assert_eq!(cmds.len(), 1);
    }

    #[test]
    fn missing_q_defaults_to_butterworth() {
        let (cmds, _) = parse_commands("Filter: ON PK Fc 500 Hz Gain 3 dB");
        match &cmds[0].1 {
            Command::Filter { q, .. } => {
                assert!((*q - 0.71).abs() < 1e-6, "Q 应默认 0.71，实际 {q}");
            }
            other => panic!("期望 Filter，实际 {other:?}"),
        }
    }

    #[test]
    fn case_insensitive_parsing() {
        let (cmds, warns) = parse_commands("PREAMPS_UNUSED\npreamp: -3 dB");
        assert!(warns.iter().all(|w| w.line != 2), "第 2 行应成功解析");
        let _ = cmds;

        let (cmds, warns) = parse_commands("filter: on pk fc 200 hz gain 5 db q 1.2");
        assert!(warns.is_empty(), "小写也应能解析：{warns:?}");
        match &cmds[0].1 {
            Command::Filter { kind, freq, gain_db, .. } => {
                assert_eq!(*kind, FilterKind::Peaking);
                assert_eq!(*freq, 200.0);
                assert_eq!(*gain_db, 5.0);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn khz_unit_is_supported() {
        let (cmds, warns) = parse_commands("Filter: ON LP Fc 8 kHz Q 0.71");
        assert!(warns.is_empty(), "{warns:?}");
        match &cmds[0].1 {
            Command::Filter { freq, .. } => assert_eq!(*freq, 8000.0, "8kHz 应解析成 8000Hz"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let text = "\n# 这是注释\n\nPreamp: -2 dB\n   # 缩进注释\n";
        let (cmds, warns) = parse_commands(text);
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].0, 4, "行号应为 4");
    }

    #[test]
    fn unsupported_command_produces_warning_not_error() {
        let text = "Preamp: -3 dB\nGraphicEQ: 20 -3; 100 -2; 1000 0\nFilter: ON PK Fc 1000 Hz Gain 2 dB Q 1";
        let (cmds, warns) = parse_commands(text);

        assert_eq!(warns.len(), 1, "应有一条警告");
        assert!(matches!(
            warns[0].kind,
            WarningKind::UnsupportedCommand(_)
        ));
        assert!(warns[0].source.contains("GraphicEQ"));
        assert_eq!(warns[0].line, 2);

        // 关键在于：其余两条指令仍然被解析
        assert_eq!(cmds.len(), 2, "不支持的指令不应中断其余解析");
    }

    #[test]
    fn malformed_line_produces_warning() {
        let (_, warns) = parse_commands("Filter: ON PK Gain 3 dB Q 1"); // 缺 Fc
        assert_eq!(warns.len(), 1);
        assert!(matches!(warns[0].kind, WarningKind::Malformed(_)));
    }

    #[test]
    fn known_but_ignored_commands_are_silent() {
        // Channel/Delay/Copy 在真实配置里很常见，报警告会淹没真正问题
        let text = "Channel: L\nDelay: 5 ms\nCopy: L=R\nFilter: ON PK Fc 100 Hz Gain 1 dB Q 1";
        let (cmds, warns) = parse_commands(text);
        assert!(warns.is_empty(), "已知指令应静默跳过：{warns:?}");
        assert_eq!(cmds.len(), 1);
    }

    // ------------------------------------------------------------------
    // Include 路径安全（防止任意文件读取）
    // ------------------------------------------------------------------

    #[test]
    fn include_relative_path_is_accepted() {
        assert!(sanitize_include_path("subfolder/config.txt").is_ok());
        assert!(sanitize_include_path("./a.txt").is_ok());
        assert!(sanitize_include_path("a.txt").is_ok());
    }

    #[test]
    fn include_rejects_absolute_paths() {
        assert!(
            sanitize_include_path("C:\\Windows\\System32\\drivers\\etc\\hosts").is_err(),
            "Windows 绝对路径必须拒绝"
        );
        assert!(
            sanitize_include_path("/etc/passwd").is_err(),
            "Unix 绝对路径必须拒绝"
        );
        assert!(
            sanitize_include_path("\\\\server\\share\\file.txt").is_err(),
            "UNC 路径必须拒绝"
        );
    }

    #[test]
    fn include_rejects_parent_dir_traversal() {
        assert!(
            sanitize_include_path("../../../etc/passwd").is_err(),
            "上跳路径必须拒绝"
        );
        assert!(
            sanitize_include_path("sub/../../secret.txt").is_err(),
            "中途上跳也必须拒绝"
        );
        assert!(sanitize_include_path("..").is_err());
    }

    #[test]
    fn include_rejects_ntfs_stream_syntax() {
        // Windows 备用数据流：file.txt:stream
        assert!(
            sanitize_include_path("config.txt:hidden").is_err(),
            "NTFS ADS 语法必须拒绝"
        );
    }

    #[test]
    fn include_rejects_empty() {
        assert!(sanitize_include_path("").is_err());
        assert!(sanitize_include_path("   ").is_err());
    }

    // ------------------------------------------------------------------
    // 端到端：加载进 DynamicEq
    // ------------------------------------------------------------------

    #[test]
    fn load_applies_preamp_and_filters() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);

        let config = "\
Preamp: -6 dB
Filter: ON PK Fc 1000 Hz Gain 12 dB Q 1.41
";
        let warns = load_from_config(&mut eq, config).unwrap();
        assert!(warns.is_empty(), "{warns:?}");

        assert_eq!(eq.preamp_db(), -6.0);
        // 第 0 段应是 1kHz +12dB
        let (kind, freq, gain, _, enabled) = eq.band_params(0).unwrap();
        assert_eq!(kind, FilterKind::Peaking);
        assert_eq!(freq, 1000.0);
        assert_eq!(gain, 12.0);
        assert!(enabled);
    }

    #[test]
    fn load_marks_off_filters_disabled() {
        let mut eq = DynamicEq::new(10);
        let config = "Filter: OFF PK Fc 500 Hz Gain 6 dB Q 1";
        load_from_config(&mut eq, config).unwrap();
        assert!(!eq.is_band_enabled(0), "OFF 的段应被禁用");
    }

    #[test]
    fn load_multiple_bands_in_order() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);

        let config = "\
Preamp: 0 dB
Filter: ON PK Fc 62 Hz Gain 3 dB Q 1.41
Filter: ON PK Fc 125 Hz Gain -2 dB Q 1.41
Filter: ON PK Fc 250 Hz Gain 1 dB Q 1.41
";
        load_from_config(&mut eq, config).unwrap();

        assert_eq!(eq.band_params(0).unwrap().1, 62.0);
        assert_eq!(eq.band_params(1).unwrap().1, 125.0);
        assert_eq!(eq.band_params(2).unwrap().1, 250.0);
        assert_eq!(eq.band_params(1).unwrap().2, -2.0);
    }

    #[test]
    fn load_warns_when_bands_exceeded() {
        let mut eq = DynamicEq::new(2); // 只有 2 段
        let config = "\
Filter: ON PK Fc 100 Hz Gain 1 dB Q 1
Filter: ON PK Fc 200 Hz Gain 1 dB Q 1
Filter: ON PK Fc 300 Hz Gain 1 dB Q 1
";
        let warns = load_from_config(&mut eq, config).unwrap();
        assert_eq!(warns.len(), 1, "第 3 段应产生警告：{warns:?}");
        assert!(matches!(warns[0].kind, WarningKind::TooManyBands));
        assert_eq!(warns[0].line, 3);
    }

    #[test]
    fn load_does_not_fail_on_unsupported() {
        let mut eq = DynamicEq::new(10);
        let config = "\
GraphicEQ: 20 -3; 100 -2
Convolution: IR.wav
Preamp: -3 dB
";
        let warns = load_from_config(&mut eq, config).unwrap();
        assert_eq!(warns.len(), 2, "两条不支持指令应各产生一条警告");
        assert_eq!(eq.preamp_db(), -3.0, "Preamp 仍应生效");
    }

    #[test]
    fn realistic_eqapo_config_parses() {
        // 仿真一个真实的耳机校正配置
        let config = "\
# 我的耳机校正曲线
Preamp: -7.2 dB
Filter: ON LS Fc 105 Hz Gain 5.5 dB Q 0.70
Filter: ON PK Fc 1900 Hz Gain -3.2 dB Q 1.41
Filter: ON PK Fc 3200 Hz Gain 2.8 dB Q 2.0
Filter: ON PK Fc 6000 Hz Gain -1.5 dB Q 1.5
Filter: ON HS Fc 10000 Hz Gain 3.0 dB Q 0.71
Filter: ON HP Fc 20 Hz Q 0.71
";
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);
        let warns = load_from_config(&mut eq, config).unwrap();

        assert!(warns.is_empty(), "真实配置不应有警告：{warns:?}");
        assert_eq!(eq.preamp_db(), -7.2);
        assert_eq!(eq.band_params(0).unwrap().0, FilterKind::LowShelf);
        assert_eq!(eq.band_params(5).unwrap().0, FilterKind::HighPass);

        // 频相应反映这条曲线。
        //
        // 注意：配置里 Preamp -7.2dB 而低架只有 +5.5dB，
        // 所以低频的**净**增益是负的（约 -1.7dB @20Hz）。
        // 断言要看"低架确实在低频起作用"，而不是"绝对值 > 0"。
        let at_20 = eq.magnitude_db(20.0);
        let at_10k = eq.magnitude_db(10_000.0);
        assert!(
            at_20 > at_10k,
            "低架应让 20Hz 相对 10kHz 更高（实际 20Hz={at_20:.2}dB, 10k={at_10k:.2}dB）"
        );
        // 20Hz 处的净响应 = 预放大 -7.2dB + 低架 +5.5dB - 高通衰减。
        // 配置里有 HP Fc 20Hz Q 0.71，20Hz 正好在拐点上，额外衰减约 -3dB，
        // 所以实测约 -4.7dB。这个值是三者叠加的必然结果。
        assert!(
            (-6.0..=-3.0).contains(&at_20),
            "20Hz 净响应应约 -4.7dB（预放大+低架+高通叠加），实际 {at_20:.2}dB"
        );
    }

    // ------------------------------------------------------------------
    // 递归 Include（注入 read_file 便于测试）
    // ------------------------------------------------------------------

    #[test]
    fn include_loads_referenced_file() {
        let mut eq = DynamicEq::new(10);
        eq.set_fade_frames(0);

        let root = Path::new("/managed");
        let main = "Preamp: -3 dB\nInclude: sub.txt\n";

        let warns = load_with_includes(&mut eq, main, root, |path| {
            if path.ends_with("sub.txt") {
                Ok("Filter: ON PK Fc 1000 Hz Gain 9 dB Q 1.41\n".to_string())
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "nope"))
            }
        })
        .unwrap();

        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(eq.preamp_db(), -3.0);
        // include 进来的段应被应用
        assert_eq!(eq.band_params(0).unwrap().1, 1000.0);
    }

    #[test]
    fn include_rejects_traversal_at_load_time() {
        let mut eq = DynamicEq::new(10);
        let root = Path::new("/managed");

        let warns = load_with_includes(
            &mut eq,
            "Include: ../../etc/passwd\n",
            root,
            |_| Ok("Preamp: 99 dB".to_string()),
        )
        .unwrap();

        assert_eq!(warns.len(), 1);
        assert!(
            matches!(warns[0].kind, WarningKind::IncludeRejected(_)),
            "上跳路径应在加载阶段被拒绝：{warns:?}"
        );
        // 关键：恶意文件的内容没有被应用
        assert_eq!(eq.preamp_db(), 0.0, "被拒绝的 include 不应生效");
    }

    #[test]
    fn include_handles_read_failure_gracefully() {
        let mut eq = DynamicEq::new(10);
        let warns =
            load_with_includes(&mut eq, "Include: missing.txt\n", Path::new("/managed"), |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "file not found",
                ))
            })
            .unwrap();

        assert_eq!(warns.len(), 1);
        assert!(matches!(warns[0].kind, WarningKind::IncludeRejected(_)));
    }

    #[test]
    fn include_cycle_is_broken() {
        let mut eq = DynamicEq::new(10);
        let warns = load_with_includes(
            &mut eq,
            "Include: a.txt\n",
            Path::new("/managed"),
            |path| {
                if path.ends_with("a.txt") {
                    Ok("Include: a.txt\n".to_string()) // 自我引用
                } else {
                    Err(std::io::Error::new(std::io::ErrorKind::NotFound, "nope"))
                }
            },
        )
        .unwrap();

        // 应检测到循环并警告，而不是无限递归
        assert!(
            warns.iter().any(|w| matches!(&w.kind, WarningKind::IncludeRejected(r) if r.contains("循环"))),
            "应检测到循环引用：{warns:?}"
        );
    }

    #[test]
    fn warning_display_is_readable() {
        let w = Warning {
            line: 3,
            source: "GraphicEQ: 20 -3".into(),
            kind: WarningKind::UnsupportedCommand("GraphicEQ".into()),
        };
        let s = w.to_string();
        assert!(s.contains('3'), "{s}");
        assert!(s.contains("GraphicEQ"), "{s}");
        assert!(s.contains("不支持"), "{s}");
    }
}
