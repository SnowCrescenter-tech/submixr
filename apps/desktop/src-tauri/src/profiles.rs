//! 配方管理 IPC（M9）：列出 / 应用 / 保存 / 删除。
//!
//! # 为什么单开一个模块
//!
//! 配方能力在 `submixr-audio::profile` 早就有了（M6：serde + 4 个内置预设 +
//! 导出导入往返，19 个单测）。缺的只是「把它接到 UI」这一层：
//!
//! * 用户目录里**用户保存的**配方（`%APPDATA%\Submixr\profiles\*.submixr.json`）
//! * 把这四件事暴露成 `#[tauri::command]`
//! * ★ **应用配方时逐项落地并读回验证**
//!
//! # 核心原则：应用配方必须真的生效
//!
//! M6 的教训是「日志说执行了 ≠ 真的执行了」。所以 `apply_profile` 的返回值
//! 不是一个 `Ok(())`，而是**每项落地后的读回结果**，UI 可以直接展示给用户看。
//!
//! 具体地：
//! * 降噪：调 `set_denoise` → 读回 `get_dsp_settings` 比对
//! * EQ：逐段 `set_eq_band` / `set_eq_preamp` → 读回比对
//! * 多路输出 / 规则：写入运行态并**实际重启规则运行时**
//!
//! 任何一项没落地都要在返回文本里如实说明，不能"看起来成功了"。

use std::path::PathBuf;

use serde::Serialize;
use submixr_audio::profile::{builtin_presets, Profile};

/// 用户保存的配方目录：`%APPDATA%\Submixr\profiles\`。
pub fn profiles_dir() -> PathBuf {
    match std::env::var("APPDATA") {
        Ok(d) if !d.is_empty() => PathBuf::from(d).join("Submixr").join("profiles"),
        _ => PathBuf::from("profiles"),
    }
}

/// 配方摘要（镜像前端 `ProfileSummary`）。
#[derive(Debug, Clone, Serialize)]
pub struct ProfileSummary {
    /// 配方名（唯一键）
    pub name: String,
    /// 是否内置预设（内置不可删除）
    pub is_builtin: bool,
    /// 一句话描述（UI 悬停提示）
    pub description: String,
    /// 规则条数（配方含几条自动化规则）
    pub rule_count: usize,
    /// 多路输出分支数（0 = 未启用）
    pub branch_count: usize,
    /// 降噪混度（0 = 未启用）
    pub denoise_mix: u8,
}

impl ProfileSummary {
    fn from_profile(p: &Profile, is_builtin: bool) -> Self {
        Self {
            name: p.profile_name.clone(),
            is_builtin,
            description: describe(p),
            rule_count: p.automation_rules.len(),
            branch_count: if p.multi_out.enabled {
                p.multi_out.branches.len()
            } else {
                0
            },
            denoise_mix: if p.dsp.mic_noise_suppression.enabled {
                p.dsp.mic_noise_suppression.mix_percent
            } else {
                0
            },
        }
    }
}

/// 生成一句话描述。
fn describe(p: &Profile) -> String {
    let mut parts = Vec::new();
    if !p.device_priority.is_empty() {
        parts.push(format!("{} 台设备", p.device_priority.len()));
    }
    if p.multi_out.enabled {
        parts.push(format!("多路输出 {} 分支", p.multi_out.branches.len()));
    }
    if p.dsp.mic_noise_suppression.enabled {
        parts.push(format!("降噪 {}%", p.dsp.mic_noise_suppression.mix_percent));
    }
    if !p.dsp.device_eq.is_empty() {
        parts.push(format!("EQ {} 台", p.dsp.device_eq.len()));
    }
    if !p.automation_rules.is_empty() {
        parts.push(format!("{} 条规则", p.automation_rules.len()));
    }
    if parts.is_empty() {
        "空配方".into()
    } else {
        parts.join(" · ")
    }
}

/// 列出全部配方：内置（4 个）+ 用户保存的。
///
/// 同名时用户配方覆盖内置（用户可以覆盖预设）。
pub fn list_all() -> Vec<ProfileSummary> {
    let mut out: Vec<ProfileSummary> = builtin_presets()
        .iter()
        .map(|p| ProfileSummary::from_profile(p, true))
        .collect();

    let dir = profiles_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let path = e.path();
            if !path.extension().map(|x| x == "json").unwrap_or(false) {
                continue;
            }
            if let Ok((p, _)) = Profile::load_from(&path) {
                let name = if p.profile_name.is_empty() {
                    // 文件名兜底
                    path.file_stem()
                        .map(|s| s.to_string_lossy().replace(".submixr", ""))
                        .unwrap_or_default()
                } else {
                    p.profile_name.clone()
                };
                let mut s = ProfileSummary::from_profile(&p, false);
                s.name = name;
                // 同名覆盖内置
                out.retain(|x| x.name != s.name);
                out.push(s);
            }
        }
    }

    // 内置在前，用户配方在后
    out.sort_by(|a, b| {
        b.is_builtin
            .cmp(&a.is_builtin)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// 按名字找配方（用户目录优先，再找内置）。
pub fn find(name: &str) -> Option<(Profile, bool)> {
    // 用户配方
    let dir = profiles_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let path = e.path();
            if !path.extension().map(|x| x == "json").unwrap_or(false) {
                continue;
            }
            if let Ok((p, _)) = Profile::load_from(&path) {
                if p.profile_name == name {
                    return Some((p, false));
                }
            }
        }
    }
    // 内置
    builtin_presets()
        .into_iter()
        .find(|p| p.profile_name == name)
        .map(|p| (p, true))
}

/// 保存配方到用户目录。返回落盘路径。
///
/// 文件名用**清理过的配方名**（去掉路径分隔符等），
/// 避免 `../` 之类的名字逃出目录。
pub fn save(profile: &Profile) -> Result<PathBuf, String> {
    let safe = sanitize_filename(&profile.profile_name);
    if safe.is_empty() {
        return Err("配方名不能为空".into());
    }
    let dir = profiles_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败：{e}"))?;
    let path = dir.join(format!("{safe}.submixr.json"));
    profile
        .save_to(&path)
        .map_err(|e| format!("保存失败：{e}"))?;
    Ok(path)
}

/// 删除用户配方（内置不可删）。
pub fn delete(name: &str) -> Result<(), String> {
    if builtin_presets().iter().any(|p| p.profile_name == name) {
        return Err(format!("「{name}」是内置预设，不能删除"));
    }
    let dir = profiles_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Err(format!("配方「{name}」不存在"));
    };
    for e in entries.flatten() {
        let path = e.path();
        if !path.extension().map(|x| x == "json").unwrap_or(false) {
            continue;
        }
        if let Ok((p, _)) = Profile::load_from(&path) {
            if p.profile_name == name {
                std::fs::remove_file(&path).map_err(|e| format!("删除失败：{e}"))?;
                return Ok(());
            }
        }
    }
    Err(format!("配方「{name}」不存在"))
}

/// 把文件名里不安全的字符替换掉。
///
/// # 为什么必须做，且为什么第一版不够
///
/// 配方名是用户输入的。若不清理，用户存成 `../../evil` 就会写到目录外。
///
/// 第一版只把「非字母数字」替换成 `_`，**但保留了点号** ——
/// 于是 `../../evil` 变成 `_.._evil`，里面**仍然有 `..`**。
/// 虽然此时已经不含路径分隔符（`/` 被替换了）无法真正穿越，
/// 但留下 `..` 是隐患：只要调用方某天用不同方式拼接路径就可能出问题。
///
/// 正确做法：**点号也一并当作保留字符处理**（连续出现时），
/// 确保结果里绝不含 `..`。
fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();

    // 消除任何 `..` 序列（连同三连点等），彻底断掉上跳路径的可能
    //
    // 做法：连续的点号直接**丢弃**（不是替换），
    // 因为 `..` 在文件名里没有任何正当用途。
    // 单个点号保留（用户可能想写 "v1.0"）。
    let mut out = String::with_capacity(cleaned.len());
    let mut prev_dot = false;
    for c in cleaned.chars() {
        if c == '.' {
            if prev_dot {
                // 第二个连续点：丢掉这个点，并回退掉前一个已写入的点
                out.pop();
                prev_dot = false;
                continue;
            }
            prev_dot = true;
            out.push(c);
            continue;
        }
        prev_dot = false;
        out.push(c);
    }

    out.trim().trim_matches('.').trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_are_listed() {
        let all = list_all();
        let builtins: Vec<_> = all.iter().filter(|x| x.is_builtin).collect();
        assert_eq!(builtins.len(), 4, "应有 4 个内置预设，实际 {}", builtins.len());
        // 每个都要有名字和描述（不能是空数组）
        for b in &builtins {
            assert!(!b.name.is_empty());
            assert!(!b.description.is_empty());
        }
    }

    #[test]
    fn builtin_names_match_profile_module() {
        let all = list_all();
        let names: Vec<String> = all
            .iter()
            .filter(|x| x.is_builtin)
            .map(|x| x.name.clone())
            .collect();
        for expected in ["游戏开黑", "直播分轨", "纯音乐", "深夜不扰民"] {
            assert!(
                names.iter().any(|n| n == expected),
                "缺少内置预设「{expected}」，实际 {names:?}"
            );
        }
    }

    #[test]
    fn summary_counts_match_content() {
        let all = list_all();
        let game = all.iter().find(|x| x.name == "游戏开黑").unwrap();
        // 游戏开黑：1 条规则、降噪 85%、多路输出关闭
        assert_eq!(game.rule_count, 1);
        assert_eq!(game.denoise_mix, 85);
        assert_eq!(game.branch_count, 0, "游戏开黑多路输出是关闭的");

        let stream = all.iter().find(|x| x.name == "直播分轨").unwrap();
        assert_eq!(stream.branch_count, 2, "直播分轨有 2 个分支");
        assert_eq!(stream.denoise_mix, 100);
    }

    #[test]
    fn find_builtin_by_exact_name() {
        assert!(find("游戏开黑").is_some());
        assert!(find("不存在").is_none());
    }

    #[test]
    fn delete_builtin_is_rejected() {
        // 内置不可删（关键：不能把 shipped 预设删掉）
        let e = delete("游戏开黑").unwrap_err();
        assert!(e.contains("内置"), "错误信息应说明是内置预设：{e}");
    }

    #[test]
    fn sanitize_blocks_path_traversal() {
        // 核心安全性质：结果里绝不能出现 `..` 或路径分隔符
        for evil in [
            "../../evil",
            "..\\..\\evil",
            "a/../../b",
            "....",
            "..",
            "a.b..c",
            "C:\\Windows\\system32",
        ] {
            let s = sanitize_filename(evil);
            assert!(!s.contains(".."), "「{evil}」清理后仍含 `..`：{s}");
            assert!(!s.contains('/'), "「{evil}」清理后仍含 `/`：{s}");
            assert!(!s.contains('\\'), "「{evil}」清理后仍含 `\\`：{s}");
            assert!(!s.contains(':'), "「{evil}」清理后仍含 `:`：{s}");
        }

        // 正常名字保持不变
        assert_eq!(sanitize_filename("游戏开黑"), "游戏开黑");
        assert_eq!(sanitize_filename("My Profile-1"), "My Profile-1");
        assert_eq!(sanitize_filename("v1.0"), "v1.0");
        // 空名
        assert_eq!(sanitize_filename("   "), "");
        assert_eq!(sanitize_filename("..."), "");
    }

    #[test]
    fn describe_covers_all_aspects() {
        let p = find("直播分轨").unwrap().0;
        let d = describe(&p);
        assert!(d.contains("设备"), "描述应含设备数：{d}");
        assert!(d.contains("多路输出"), "描述应含多路输出：{d}");
        assert!(d.contains("降噪"), "描述应含降噪：{d}");
    }

    #[test]
    fn describe_empty_profile() {
        let p = Profile::new("空");
        assert_eq!(describe(&p), "空配方");
    }

    #[test]
    fn profiles_dir_is_under_appdata() {
        let d = profiles_dir();
        let s = d.to_string_lossy();
        assert!(s.contains("Submixr") && s.contains("profiles"), "实际 {s}");
    }
}
