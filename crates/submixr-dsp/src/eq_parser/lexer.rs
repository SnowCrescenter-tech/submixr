//! EqualizerAPO 行词法解析器（纯解析，不触碰 `DynamicEq` 或文件系统）。

use crate::eq::FilterKind;

use super::types::{Warning, WarningKind};

/// 单条解析出的指令。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Command {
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
pub(super) fn parse_commands(text: &str) -> (Vec<(usize, Command)>, Vec<Warning>) {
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

/// 解析一行。返回 `Ok(None)` 表示这行是已知但不需要动作的（如 `Channel:` 行）。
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
            if FilterKind::from_eqapo_name(other).is_some() {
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

    let kind = FilterKind::from_eqapo_name(tokens[i])
        .ok_or_else(|| WarningKind::Malformed(format!("未知滤波器类型 {}", tokens[i])))?;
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
        return v.is_finite().then_some((v, 1));
    }
    // 少数情况："62Hz" 粘在一起
    let numeric: String = first
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
        .collect();
    if numeric.is_empty() {
        return None;
    }
    let v = numeric.parse::<f64>().ok()?;
    v.is_finite().then_some((v, 1))
}

/// 解析 `Preamp:` 后面的 dB 值。
fn parse_db_value(rest: &str) -> Option<f32> {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let (v, _) = take_number(&tokens)?;
    let db = v as f32;
    db.is_finite().then_some(db)
}
