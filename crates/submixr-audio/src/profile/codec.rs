//! 配方 schema 版本兼容检查、内容校验与原子文件读写。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use submixr_dsp::eq::FilterKind;

use crate::persist::{parse_version, write_json_atomic};

use super::types::{
    DspConfig, MultiOutConfig, Profile, ProfileError, PROFILE_EXTENSION, SCHEMA_VERSION,
};

/// schema 兼容性判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaCompat {
    /// 完全一致。
    Exact,
    /// 文件次版本更高（本程序能读，但可能忽略新特性）。
    OlderReader {
        /// 文件版本
        file: String,
        /// 本程序版本
        ours: String,
    },
}

/// 检查 schema 版本兼容性。
///
/// # 规则
///
/// | 情况 | 结果 |
/// |---|---|
/// | 主版本不同 | **拒绝**（有破坏性变更） |
/// | 次版本相同 | 接受 |
/// | 次版本更低（文件更老） | 接受（字段都有默认值） |
/// | 次版本更高（文件更新） | 接受 + 警告 |
pub fn check_schema(version: &str) -> Result<SchemaCompat, ProfileError> {
    let Some((file_major, file_minor)) = parse_version(version) else {
        return Err(ProfileError::Invalid(format!(
            "schema_version '{version}' 不是 '主.次' 格式"
        )));
    };
    let Some((our_major, our_minor)) = parse_version(SCHEMA_VERSION) else {
        return Err(ProfileError::Invalid("本程序的 SCHEMA_VERSION 不合法".into()));
    };

    if file_major != our_major {
        return Err(ProfileError::SchemaIncompatible {
            found: version.to_string(),
            supported: SCHEMA_VERSION.to_string(),
        });
    }

    if file_minor > our_minor {
        Ok(SchemaCompat::OlderReader {
            file: version.to_string(),
            ours: SCHEMA_VERSION.to_string(),
        })
    } else {
        Ok(SchemaCompat::Exact)
    }
}

impl Profile {
    /// 新建一个空配方（带当前 schema 版本）。
    pub fn new(name: &str) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            profile_name: name.to_string(),
            device_priority: Vec::new(),
            pinned_apps: Vec::new(),
            ignored_apps: Vec::new(),
            app_routes: Vec::new(),
            multi_out: MultiOutConfig::default(),
            dsp: DspConfig::default(),
            automation_rules: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// 校验内部一致性。
    ///
    /// 这些都是「能加载但行为会古怪」的问题，不适合直接拒绝加载，
    /// 但要在导入时告诉用户。
    pub fn validate(&self) -> Vec<String> {
        let mut warnings = Vec::new();

        // 规则 ID 唯一性
        let mut seen = std::collections::HashSet::new();
        for r in &self.automation_rules {
            if !seen.insert(r.id.clone()) {
                warnings.push(format!("规则 ID 重复：{}", r.id));
            }
            if r.id.trim().is_empty() {
                warnings.push("存在空 ID 的规则".into());
            }
        }

        // 分支增益与延迟越界
        for b in &self.multi_out.branches {
            if !(0.0..=2.0).contains(&b.gain) {
                warnings.push(format!(
                    "分支「{}」增益 {} 超出建议范围 0.0–2.0",
                    b.device_alias, b.gain
                ));
            }
            if b.delay_ms > 100 {
                warnings.push(format!(
                    "分支「{}」延迟 {}ms 超出 PRD 的 ±100ms 范围",
                    b.device_alias, b.delay_ms
                ));
            }
        }

        // 分配模型
        if self.multi_out.enabled && self.multi_out.allocation_model != "same_source_fanout" {
            warnings.push(format!(
                "不认识的 allocation_model「{}」，将按 same_source_fanout 处理",
                self.multi_out.allocation_model
            ));
        }

        // 路由里的音量
        for r in &self.app_routes {
            if r.volume_percent > 100 {
                warnings.push(format!(
                    "应用「{}」音量 {}% 超过 100%",
                    r.process_name, r.volume_percent
                ));
            }
        }

        // 降噪混度
        if self.dsp.mic_noise_suppression.mix_percent > 100 {
            warnings.push("降噪混度超过 100%".into());
        }

        // EQ 类型统一复用 submixr_dsp::eq::FilterKind 的标准简写集合
        for (dev, eq) in &self.dsp.device_eq {
            for f in &eq.filters {
                let is_known_abbrev = FilterKind::from_eqapo_name(&f.kind)
                    .is_some_and(|k| k.eqapo_name().eq_ignore_ascii_case(f.kind.trim()));
                if !is_known_abbrev {
                    warnings.push(format!(
                        "设备「{dev}」的滤波器类型「{}」不支持（已支持 PK/LS/HS/LP/HP/BP/AP）",
                        f.kind
                    ));
                }
            }
        }

        warnings
    }

    /// 序列化为带缩进的 JSON（人类可读，便于分享和 diff）。
    pub fn to_json(&self) -> Result<String, ProfileError> {
        serde_json::to_string_pretty(self).map_err(|e| ProfileError::Json(e.to_string()))
    }

    /// 从 JSON 解析（含 schema 检查）。
    pub fn from_json(text: &str) -> Result<(Self, SchemaCompat), ProfileError> {
        // 先探一下 schema_version：缺失要给出友好错误，而不是 serde 的一句
        // "missing field schema_version"
        let probe: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ProfileError::Json(e.to_string()))?;
        let Some(version) = probe.get("schema_version").and_then(|v| v.as_str()) else {
            return Err(ProfileError::SchemaMissing);
        };

        let compat = check_schema(version)?;

        let profile: Self =
            serde_json::from_str(text).map_err(|e| ProfileError::Json(e.to_string()))?;

        Ok((profile, compat))
    }

    /// 原子写到文件（导出）。
    ///
    /// 若路径不以 `.json` 结尾，自动补 `.submixr.json`。
    pub fn save_to(&self, path: impl AsRef<Path>) -> Result<PathBuf, ProfileError> {
        let path = normalize_profile_path(path.as_ref());
        let json = self.to_json()?;
        write_json_atomic(&path, &json).map_err(ProfileError::Io)?;
        Ok(path)
    }

    /// 从文件读（导入）。
    pub fn load_from(path: impl AsRef<Path>) -> Result<(Self, SchemaCompat), ProfileError> {
        let text = std::fs::read_to_string(path.as_ref())
            .map_err(|e| ProfileError::Io(format!("读取失败：{e}")))?;
        Self::from_json(&text)
    }
}

/// 确保路径带正确后缀。
fn normalize_profile_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s.ends_with(".json") {
        path.to_path_buf()
    } else {
        PathBuf::from(format!("{s}.{PROFILE_EXTENSION}"))
    }
}
