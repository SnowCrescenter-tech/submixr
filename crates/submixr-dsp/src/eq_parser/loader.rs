//! 将解析后的指令流统一应用到 `DynamicEq`（单文件与递归 Include 共用同一应用上下文）。

use std::path::{Path, PathBuf};

use crate::eq::{DynamicEq, MAX_BANDS};
use crate::DspError;

use super::lexer::{parse_commands, Command};
use super::security::{path_is_inside, sanitize_include_path};
use super::types::{Warning, WarningKind};

/// 在单文件或递归加载过程中维持统一的段索引、已访问集合与警告累加器。
struct LoadCtx {
    band_idx: usize,
    num_bands: usize,
    warnings: Vec<Warning>,
    visited: Vec<PathBuf>,
}

impl LoadCtx {
    fn new(num_bands: usize) -> Self {
        Self {
            band_idx: 0,
            num_bands,
            warnings: Vec::new(),
            visited: Vec::new(),
        }
    }

    /// 应用一批已经解析好的指令，通过回调处理 `Include`（保持非递归与递归两条入口完全一致）。
    fn apply_commands<OnInclude>(
        &mut self,
        eq: &mut DynamicEq,
        text: &str,
        mut on_include: OnInclude,
    ) where
        OnInclude: FnMut(&mut Self, &mut DynamicEq, usize, String),
    {
        let (commands, line_warnings) = parse_commands(text);
        self.warnings.extend(line_warnings);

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
                    if self.band_idx >= self.num_bands || self.band_idx >= MAX_BANDS {
                        self.warnings.push(Warning {
                            line: line_no,
                            source: format!("{} Fc {freq} Hz", kind.eqapo_name()),
                            kind: WarningKind::TooManyBands,
                        });
                        self.band_idx += 1;
                        continue;
                    }

                    // 参数越界时由 EQ 返回错误，这里统一转为告警并推进段索引
                    match eq.set_band_kind(self.band_idx, kind, freq, gain_db, q) {
                        Ok(()) => {
                            if !enabled {
                                let _ = eq.set_band_enabled(self.band_idx, false);
                            }
                        }
                        Err(e) => {
                            self.warnings.push(Warning {
                                line: line_no,
                                source: format!("{} Fc {freq} Hz", kind.eqapo_name()),
                                kind: WarningKind::ParameterClamped(e.to_string()),
                            });
                        }
                    }
                    self.band_idx += 1;
                }
                Command::Include(raw) => {
                    on_include(self, eq, line_no, raw);
                }
            }
        }
    }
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
    let mut ctx = LoadCtx::new(eq.num_bands());
    ctx.apply_commands(eq, text, |ctx, _, line_no, path| {
        // 仅校验路径；真正的文件读取交给 load_with_includes
        if let Err(reason) = sanitize_include_path(&path) {
            ctx.warnings.push(Warning {
                line: line_no,
                source: format!("Include: {path}"),
                kind: WarningKind::IncludeRejected(reason),
            });
        }
    });
    Ok(ctx.warnings)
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
    let mut ctx = LoadCtx::new(eq.num_bands());
    load_recursive(&mut ctx, eq, text, base_dir, &mut read_file);
    Ok(ctx.warnings)
}

fn load_recursive<F>(
    ctx: &mut LoadCtx,
    eq: &mut DynamicEq,
    text: &str,
    base_dir: &Path,
    read_file: &mut F,
) where
    F: FnMut(&Path) -> std::io::Result<String>,
{
    ctx.apply_commands(eq, text, |ctx, eq, line_no, raw| {
        let rel = match sanitize_include_path(&raw) {
            Ok(p) => p,
            Err(reason) => {
                ctx.warnings.push(Warning {
                    line: line_no,
                    source: format!("Include: {raw}"),
                    kind: WarningKind::IncludeRejected(reason),
                });
                return;
            }
        };

        let full = base_dir.join(&rel);

        // 二次校验：拼接后的路径必须仍在 base_dir 内
        // （防止 base_dir 本身是符号链接、或 Windows 短名绕过）
        if !path_is_inside(base_dir, &full) {
            ctx.warnings.push(Warning {
                line: line_no,
                source: format!("Include: {raw}"),
                kind: WarningKind::IncludeRejected("解析后的路径逃逸出受管目录".into()),
            });
            return;
        }

        // 防循环
        if ctx.visited.contains(&full) {
            ctx.warnings.push(Warning {
                line: line_no,
                source: format!("Include: {raw}"),
                kind: WarningKind::IncludeRejected("循环引用".into()),
            });
            return;
        }
        ctx.visited.push(full.clone());

        match read_file(&full) {
            Ok(content) => {
                load_recursive(ctx, eq, &content, base_dir, read_file);
            }
            Err(e) => {
                ctx.warnings.push(Warning {
                    line: line_no,
                    source: format!("Include: {raw}"),
                    kind: WarningKind::IncludeRejected(format!("读取失败：{e}")),
                });
            }
        }
    });
}
