//! 全路由场景方案（Audio Scenes）管理：列出 / 保存 / 覆盖 / 应用 / 重命名 / 复制 / 导入导出 / 删除。
//!
//! 持久化路径：`%APPDATA%\Submixr\scenes\*.scene.json`。
//! 每个场景方案可以保存并一键还原：
//! - 系统默认播放设备与默认录音设备（可选）
//! - 全部应用的定向与多设备同播路由表（含策略、分路增益、延迟补偿）
//! - 完整麦克风 AI 降噪与 10 段均衡器 DSP 参数（可选）

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::app_routing::{AppCustomRoute, MultiOutStrategy};
use crate::storage::{config_dir, read_json_opt, write_json_atomic};

const SCENE_SCHEMA_VERSION: u32 = 1;

fn default_scene_schema() -> u32 {
    SCENE_SCHEMA_VERSION
}

/// 场景方案内嵌的完整 DSP 参数快照（AI 降噪 + 完整 10 段 EQ）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneDspSnapshot {
    pub denoise_enabled: bool,
    pub denoise_mix: u8,
    pub vad_threshold: f32,
    pub max_attenuation_db: f32,
    pub eq_enabled: bool,
    pub preamp_db: f32,
    pub band_gains: Vec<f32>,
}

impl SceneDspSnapshot {
    fn sanitize(&mut self) {
        self.denoise_mix = self.denoise_mix.min(100);
        self.vad_threshold = if self.vad_threshold.is_finite() {
            self.vad_threshold.clamp(0.0, 0.95)
        } else {
            0.0
        };
        self.max_attenuation_db = if self.max_attenuation_db.is_finite() {
            self.max_attenuation_db.clamp(0.0, 40.0)
        } else {
            24.0
        };
        self.preamp_db = if self.preamp_db.is_finite() {
            self.preamp_db.clamp(-20.0, 20.0)
        } else {
            0.0
        };
        if self.band_gains.len() < 10 {
            self.band_gains.resize(10, 0.0);
        } else if self.band_gains.len() > 10 {
            self.band_gains.truncate(10);
        }
        for g in &mut self.band_gains {
            *g = if g.is_finite() {
                g.clamp(-24.0, 24.0)
            } else {
                0.0
            };
        }
    }
}

/// 完整的音频场景方案配置对象。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneProfile {
    #[serde(default = "default_scene_schema")]
    pub schema_version: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_output_id: Option<String>,
    #[serde(default)]
    pub default_output_name: Option<String>,
    #[serde(default)]
    pub default_input_id: Option<String>,
    #[serde(default)]
    pub default_input_name: Option<String>,
    #[serde(default)]
    pub apply_routes: bool,
    #[serde(default)]
    pub app_routes: Vec<AppCustomRoute>,
    #[serde(default)]
    pub include_dsp: bool,
    #[serde(default)]
    pub dsp: Option<SceneDspSnapshot>,
    #[serde(default)]
    pub updated_at_epoch_ms: u64,
}

impl SceneProfile {
    pub fn sanitize(&mut self) {
        self.schema_version = SCENE_SCHEMA_VERSION;
        self.name = self.name.trim().to_string();
        self.description = self.description.trim().to_string();
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.sanitize();
        }
        if !self.include_dsp {
            self.dsp = None;
        }
    }
}

/// 面向前端展示的场景方案摘要 DTO（兼容旧 `ProfileSummary` 字段并扩展全路由明细）。
#[derive(Debug, Clone, Serialize)]
pub struct ProfileSummary {
    pub name: String,
    pub is_builtin: bool,
    pub description: String,
    /// 兼容保留字段
    pub rule_count: usize,
    /// 兼容保留字段（等价 `app_route_count`）
    pub branch_count: usize,
    pub denoise_mix: u8,
    pub app_route_count: usize,
    pub apply_routes: bool,
    pub default_output_label: Option<String>,
    pub default_input_label: Option<String>,
    pub include_dsp: bool,
    pub eq_enabled: bool,
    pub updated_at_epoch_ms: u64,
    pub detail_lines: Vec<String>,
}

/// 当前毫秒时间戳。
#[must_use]
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 用户场景方案目录：`%APPDATA%\Submixr\scenes\`。
#[must_use]
pub fn scenes_dir() -> PathBuf {
    config_dir().join("scenes")
}

/// 返回 3 个透明、可预测且实用的内置场景方案。
#[must_use]
pub fn builtin_scenes() -> Vec<SceneProfile> {
    vec![
        SceneProfile {
            schema_version: SCENE_SCHEMA_VERSION,
            name: "全局默认（还原纯净）".to_string(),
            description: "清空全部应用自定义分流，关闭降噪与均衡器，恢复系统默认播放".to_string(),
            default_output_id: None,
            default_output_name: None,
            default_input_id: None,
            default_input_name: None,
            apply_routes: true,
            app_routes: Vec::new(),
            include_dsp: true,
            dsp: Some(SceneDspSnapshot {
                denoise_enabled: false,
                denoise_mix: 0,
                vad_threshold: 0.0,
                max_attenuation_db: 24.0,
                eq_enabled: false,
                preamp_db: 0.0,
                band_gains: vec![0.0; 10],
            }),
            updated_at_epoch_ms: 0,
        },
        SceneProfile {
            schema_version: SCENE_SCHEMA_VERSION,
            name: "语音开黑".to_string(),
            description: "保留当前应用路由，开启 85% AI 麦克风降噪与语音门控".to_string(),
            default_output_id: None,
            default_output_name: None,
            default_input_id: None,
            default_input_name: None,
            apply_routes: false,
            app_routes: Vec::new(),
            include_dsp: true,
            dsp: Some(SceneDspSnapshot {
                denoise_enabled: true,
                denoise_mix: 85,
                vad_threshold: 0.30,
                max_attenuation_db: 24.0,
                eq_enabled: false,
                preamp_db: 0.0,
                band_gains: vec![0.0; 10],
            }),
            updated_at_epoch_ms: 0,
        },
        SceneProfile {
            schema_version: SCENE_SCHEMA_VERSION,
            name: "纯音乐高保真".to_string(),
            description: "保留当前应用路由，关闭麦克风降噪与均衡器，零额外麦克风处理开销".to_string(),
            default_output_id: None,
            default_output_name: None,
            default_input_id: None,
            default_input_name: None,
            apply_routes: false,
            app_routes: Vec::new(),
            include_dsp: true,
            dsp: Some(SceneDspSnapshot {
                denoise_enabled: false,
                denoise_mix: 0,
                vad_threshold: 0.0,
                max_attenuation_db: 24.0,
                eq_enabled: false,
                preamp_db: 0.0,
                band_gains: vec![0.0; 10],
            }),
            updated_at_epoch_ms: 0,
        },
    ]
}

fn is_builtin_name(name: &str) -> bool {
    builtin_scenes().iter().any(|s| s.name == name)
}

fn build_detail_lines(scene: &SceneProfile) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(out) = scene.default_output_name.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("默认播放：{out}"));
    }
    if let Some(inp) = scene.default_input_name.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("默认录音：{inp}"));
    }
    if scene.apply_routes {
        if scene.app_routes.is_empty() {
            lines.push("应用路由：清空全部自定义分流，所有应用跟随系统默认".to_string());
        } else {
            for r in &scene.app_routes {
                let targets: Vec<String> = r
                    .targets
                    .iter()
                    .map(|t| {
                        let pct = (t.gain * 100.0).round() as i32;
                        if t.delay_ms != 0 {
                            format!("{} ({pct}%, {}ms)", t.label, t.delay_ms)
                        } else if pct != 100 {
                            format!("{} ({pct}%)", t.label)
                        } else {
                            t.label.clone()
                        }
                    })
                    .collect();
                let mode = if r.targets.len() >= 2 {
                    match r.strategy {
                        MultiOutStrategy::LoopbackMirror => "多路镜像",
                        MultiOutStrategy::VirtualCable => "多路同播",
                    }
                } else {
                    "定向"
                };
                let friendly_app = r
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| crate::routing_coordinator::display_name_from_exe(&r.exe_name));
                lines.push(format!("{friendly_app} [{}] -> {}", mode, targets.join(" + ")));
            }
        }
    } else {
        lines.push("应用路由：保持当前各应用路由不变".to_string());
    }

    if scene.include_dsp {
        if let Some(dsp) = &scene.dsp {
            if dsp.denoise_enabled && dsp.denoise_mix > 0 {
                lines.push(format!(
                    "AI 降噪：开启 {}%（门控 {:.2} / 衰减 {:.0} dB）",
                    dsp.denoise_mix, dsp.vad_threshold, dsp.max_attenuation_db
                ));
            } else {
                lines.push("AI 降噪：关闭".to_string());
            }
            if dsp.eq_enabled {
                lines.push(format!("10 段均衡器：开启（预放大 {:.1} dB）", dsp.preamp_db));
            } else {
                lines.push("10 段均衡器：关闭".to_string());
            }
        }
    } else {
        lines.push("降噪与均衡器：保持当前设置不变".to_string());
    }
    lines
}

fn describe_scene(scene: &SceneProfile) -> String {
    if !scene.description.trim().is_empty() {
        return scene.description.trim().to_string();
    }
    let mut parts = Vec::new();
    if let Some(out) = scene.default_output_name.as_deref().filter(|s| !s.is_empty()) {
        parts.push(format!("默认 {out}"));
    }
    if scene.apply_routes {
        if scene.app_routes.is_empty() {
            parts.push("还原全默认路由".to_string());
        } else {
            parts.push(format!("{} 项应用路由", scene.app_routes.len()));
        }
    }
    if scene.include_dsp {
        if let Some(dsp) = &scene.dsp {
            if dsp.denoise_enabled && dsp.denoise_mix > 0 {
                parts.push(format!("降噪 {}%", dsp.denoise_mix));
            }
            if dsp.eq_enabled {
                parts.push("10 段 EQ".to_string());
            }
        }
    }
    if parts.is_empty() {
        "空白场景方案".to_string()
    } else {
        parts.join(" · ")
    }
}

impl ProfileSummary {
    #[must_use]
    pub fn from_scene(scene: &SceneProfile, is_builtin: bool) -> Self {
        let denoise_mix = if scene.include_dsp {
            scene
                .dsp
                .as_ref()
                .filter(|d| d.denoise_enabled)
                .map(|d| d.denoise_mix)
                .unwrap_or(0)
        } else {
            0
        };
        let eq_enabled = scene.include_dsp
            && scene.dsp.as_ref().is_some_and(|d| d.eq_enabled);
        let route_count = if scene.apply_routes {
            scene.app_routes.len()
        } else {
            0
        };
        Self {
            name: scene.name.clone(),
            is_builtin,
            description: describe_scene(scene),
            rule_count: 0,
            branch_count: route_count,
            denoise_mix,
            app_route_count: route_count,
            apply_routes: scene.apply_routes,
            default_output_label: scene.default_output_name.clone(),
            default_input_label: scene.default_input_name.clone(),
            include_dsp: scene.include_dsp,
            eq_enabled,
            updated_at_epoch_ms: scene.updated_at_epoch_ms,
            detail_lines: build_detail_lines(scene),
        }
    }
}

fn load_user_scenes_in(dir: &Path) -> Vec<(PathBuf, SceneProfile)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let path = e.path();
        if !path.extension().is_some_and(|ext| ext == "json") {
            continue;
        }
        if let Some(mut scene) = read_json_opt::<SceneProfile>(&path) {
            scene.sanitize();
            if scene.name.is_empty() {
                scene.name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().replace(".scene", ""))
                    .unwrap_or_default();
            }
            if !scene.name.is_empty() && !is_builtin_name(&scene.name) {
                out.push((path, scene));
            }
        }
    }
    out
}

/// 列出全部场景方案（自定义方案按更新时间倒序排在前或内置在前：内置在后便于用户快速选用自建方案，或内置在前+自定义按名称排序）。
pub fn list_all() -> Vec<ProfileSummary> {
    list_all_in(&scenes_dir())
}

pub(crate) fn list_all_in(dir: &Path) -> Vec<ProfileSummary> {
    let mut custom: Vec<ProfileSummary> = load_user_scenes_in(dir)
        .into_iter()
        .map(|(_, s)| ProfileSummary::from_scene(&s, false))
        .collect();
    custom.sort_by(|a, b| {
        b.updated_at_epoch_ms
            .cmp(&a.updated_at_epoch_ms)
            .then_with(|| a.name.cmp(&b.name))
    });

    let builtins: Vec<ProfileSummary> = builtin_scenes()
        .iter()
        .map(|s| ProfileSummary::from_scene(s, true))
        .collect();

    let mut out = Vec::with_capacity(custom.len() + builtins.len());
    out.extend(custom);
    out.extend(builtins);
    out
}

/// 按精确名称查找场景方案（先找用户自建，再找内置）。
pub fn find(name: &str) -> Option<(SceneProfile, bool)> {
    find_in(&scenes_dir(), name)
}

pub(crate) fn find_in(dir: &Path, name: &str) -> Option<(SceneProfile, bool)> {
    let target = name.trim();
    if target.is_empty() {
        return None;
    }
    for (_, scene) in load_user_scenes_in(dir) {
        if scene.name == target {
            return Some((scene, false));
        }
    }
    builtin_scenes()
        .into_iter()
        .find(|s| s.name == target)
        .map(|s| (s, true))
}

/// 保存或覆盖一个自定义场景方案。
pub fn save_scene(scene: &SceneProfile, overwrite: bool) -> Result<PathBuf, String> {
    save_scene_in(&scenes_dir(), scene, overwrite)
}

pub(crate) fn save_scene_in(
    dir: &Path,
    scene: &SceneProfile,
    overwrite: bool,
) -> Result<PathBuf, String> {
    let mut cleaned = scene.clone();
    cleaned.sanitize();
    if cleaned.name.is_empty() {
        return Err("场景方案名称不能为空".to_string());
    }
    if is_builtin_name(&cleaned.name) {
        return Err(format!("「{}」为系统内置方案名称，请换一个自定义名称", cleaned.name));
    }
    let safe = sanitize_filename(&cleaned.name);
    if safe.is_empty() {
        return Err("场景方案名称包含非法字符，请使用中文、字母或数字".to_string());
    }

    let existing = load_user_scenes_in(dir);
    let existing_path = existing
        .iter()
        .find(|(_, s)| s.name == cleaned.name)
        .map(|(p, _)| p.clone());
    if existing_path.is_some() && !overwrite {
        return Err(format!(
            "已存在同名场景方案「{}」，请使用其他名称或在右键菜单中选择覆盖更新",
            cleaned.name
        ));
    }

    if cleaned.updated_at_epoch_ms == 0 {
        cleaned.updated_at_epoch_ms = now_epoch_ms();
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("创建场景目录失败：{e}"))?;
    let path = existing_path.unwrap_or_else(|| dir.join(format!("{safe}.scene.json")));
    write_json_atomic(&path, &cleaned, "场景方案")?;
    Ok(path)
}

/// 重命名用户自定义场景方案。
pub fn rename_scene(old_name: &str, new_name: &str) -> Result<(), String> {
    rename_scene_in(&scenes_dir(), old_name, new_name)
}

pub(crate) fn rename_scene_in(dir: &Path, old_name: &str, new_name: &str) -> Result<(), String> {
    let old_trimmed = old_name.trim();
    let new_trimmed = new_name.trim();
    if new_trimmed.is_empty() {
        return Err("新名称不能为空".to_string());
    }
    if is_builtin_name(old_trimmed) {
        return Err(format!("「{old_trimmed}」是内置方案，不能重命名；可右键复制为自定义方案"));
    }
    if is_builtin_name(new_trimmed) {
        return Err(format!("「{new_trimmed}」为内置方案保留名称，请换一个名称"));
    }
    if old_trimmed == new_trimmed {
        return Ok(());
    }

    let existing = load_user_scenes_in(dir);
    if existing.iter().any(|(_, s)| s.name == new_trimmed) {
        return Err(format!("已存在名为「{new_trimmed}」的场景方案"));
    }
    let Some((old_path, mut scene)) = existing.into_iter().find(|(_, s)| s.name == old_trimmed) else {
        return Err(format!("找不到场景方案「{old_trimmed}」"));
    };

    scene.name = new_trimmed.to_string();
    scene.updated_at_epoch_ms = now_epoch_ms();
    let new_safe = sanitize_filename(&scene.name);
    if new_safe.is_empty() {
        return Err("新名称包含非法字符".to_string());
    }
    let new_path = dir.join(format!("{new_safe}.scene.json"));
    write_json_atomic(&new_path, &scene, "场景方案")?;
    if old_path != new_path {
        let _ = std::fs::remove_file(&old_path);
    }
    Ok(())
}

/// 复制任意方案（支持从内置或自定义方案复制出全新自定义副本）。
pub fn duplicate_scene(source_name: &str, new_name: &str) -> Result<SceneProfile, String> {
    duplicate_scene_in(&scenes_dir(), source_name, new_name)
}

pub(crate) fn duplicate_scene_in(
    dir: &Path,
    source_name: &str,
    new_name: &str,
) -> Result<SceneProfile, String> {
    let Some((mut scene, _)) = find_in(dir, source_name) else {
        return Err(format!("找不到源场景方案「{source_name}」"));
    };
    let target_name = if new_name.trim().is_empty() {
        next_unique_name_in(dir, &format!("{}（副本）", scene.name))
    } else {
        new_name.trim().to_string()
    };
    scene.name = target_name;
    scene.updated_at_epoch_ms = now_epoch_ms();
    save_scene_in(dir, &scene, false)?;
    Ok(scene)
}

/// 导出指定场景方案为格式化 JSON 字符串。
pub fn export_scene_json(name: &str) -> Result<String, String> {
    export_scene_json_in(&scenes_dir(), name)
}

pub(crate) fn export_scene_json_in(dir: &Path, name: &str) -> Result<String, String> {
    let Some((scene, _)) = find_in(dir, name) else {
        return Err(format!("找不到场景方案「{name}」"));
    };
    serde_json::to_string_pretty(&scene).map_err(|e| format!("序列化场景 JSON 失败：{e}"))
}

/// 从 JSON 字符串导入场景方案（若重名或与内置冲突自动分配不冲突名称）。
pub fn import_scene_json(json_text: &str) -> Result<SceneProfile, String> {
    import_scene_json_in(&scenes_dir(), json_text)
}

pub(crate) fn import_scene_json_in(dir: &Path, json_text: &str) -> Result<SceneProfile, String> {
    let trimmed = json_text.trim();
    if trimmed.is_empty() {
        return Err("粘贴的 JSON 内容不能为空".to_string());
    }
    let mut scene: SceneProfile =
        serde_json::from_str(trimmed).map_err(|e| format!("无法解析场景方案 JSON：{e}"))?;
    scene.sanitize();
    let base = if scene.name.is_empty() {
        "导入的场景方案".to_string()
    } else {
        scene.name.clone()
    };
    scene.name = next_unique_name_in(dir, &base);
    scene.updated_at_epoch_ms = now_epoch_ms();
    save_scene_in(dir, &scene, false)?;
    Ok(scene)
}

fn next_unique_name_in(dir: &Path, desired: &str) -> String {
    let existing: Vec<String> = load_user_scenes_in(dir)
        .into_iter()
        .map(|(_, s)| s.name)
        .collect();
    let taken = |cand: &str| is_builtin_name(cand) || existing.iter().any(|n| n == cand);
    if !taken(desired) {
        return desired.to_string();
    }
    for i in 2..=99 {
        let cand = format!("{desired} ({i})");
        if !taken(&cand) {
            return cand;
        }
    }
    format!("{desired}-{}", now_epoch_ms() % 10_000)
}

/// 删除用户自定义场景方案（内置不可删）。
pub fn delete(name: &str) -> Result<(), String> {
    delete_in(&scenes_dir(), name)
}

pub(crate) fn delete_in(dir: &Path, name: &str) -> Result<(), String> {
    let target = name.trim();
    if is_builtin_name(target) {
        return Err(format!("「{target}」是系统内置方案，不能删除"));
    }
    for (path, scene) in load_user_scenes_in(dir) {
        if scene.name == target {
            std::fs::remove_file(&path).map_err(|e| format!("删除场景方案失败：{e}"))?;
            return Ok(());
        }
    }
    Err(format!("找不到场景方案「{target}」"))
}

/// 把文件名里不安全的字符替换掉，并彻底消除任何 `..` 路径穿越序列。
fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.' | '(' | ')' | '（' | '）')
            {
                c
            } else {
                '_'
            }
        })
        .collect();

    let mut out = String::with_capacity(cleaned.len());
    let mut prev_dot = false;
    for c in cleaned.chars() {
        if c == '.' {
            if prev_dot {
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
    use crate::app_routing::AppTargetSpec;
    use crate::router::StoredFingerprint;

    fn temp_scenes_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("submixr-scenes-{tag}-{stamp}"))
    }

    #[test]
    fn builtin_scenes_are_listed_and_protected() {
        let dir = temp_scenes_dir("builtins");
        let all = list_all_in(&dir);
        let builtins: Vec<_> = all.iter().filter(|s| s.is_builtin).collect();
        assert_eq!(builtins.len(), 3);
        assert!(find_in(&dir, "全局默认（还原纯净）").is_some());
        assert!(find_in(&dir, "语音开黑").is_some());
        assert!(find_in(&dir, "纯音乐高保真").is_some());
        assert!(delete_in(&dir, "语音开黑").unwrap_err().contains("内置"));
        assert!(rename_scene_in(&dir, "语音开黑", "新名").unwrap_err().contains("内置"));
    }

    #[test]
    fn full_crud_and_json_roundtrip_work() {
        let dir = temp_scenes_dir("crud");
        let scene = SceneProfile {
            schema_version: SCENE_SCHEMA_VERSION,
            name: "游戏双输出".to_string(),
            description: String::new(),
            default_output_id: Some("ep-headset".to_string()),
            default_output_name: Some("USB 电竞耳机".to_string()),
            default_input_id: None,
            default_input_name: None,
            apply_routes: true,
            app_routes: vec![AppCustomRoute {
                exe_name: "chrome.exe".to_string(),
                display_name: Some("Google Chrome".to_string()),
                targets: vec![
                    AppTargetSpec::new(
                        StoredFingerprint {
                            endpoint_id: "ep-headset".to_string(),
                            container_id: String::new(),
                            friendly_alias: "USB 电竞耳机".to_string(),
                        },
                        "USB 电竞耳机",
                        0.9,
                        0,
                    ),
                    AppTargetSpec::new(
                        StoredFingerprint {
                            endpoint_id: "ep-speaker".to_string(),
                            container_id: String::new(),
                            friendly_alias: "桌面音箱".to_string(),
                        },
                        "桌面音箱",
                        0.75,
                        15,
                    ),
                ],
                assigned_cable: Some(0),
                strategy: MultiOutStrategy::VirtualCable,
            }],
            include_dsp: true,
            dsp: Some(SceneDspSnapshot {
                denoise_enabled: true,
                denoise_mix: 80,
                vad_threshold: 0.25,
                max_attenuation_db: 22.0,
                eq_enabled: true,
                preamp_db: 1.0,
                band_gains: vec![2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 1.0],
            }),
            updated_at_epoch_ms: 123456,
        };

        save_scene_in(&dir, &scene, false).expect("首次保存应成功");
        assert!(save_scene_in(&dir, &scene, false).is_err(), "同名未允许覆盖应拒绝");
        save_scene_in(&dir, &scene, true).expect("显式覆盖应成功");

        let list = list_all_in(&dir);
        let summary = list.iter().find(|s| s.name == "游戏双输出").unwrap();
        assert_eq!(summary.app_route_count, 1);
        assert_eq!(summary.denoise_mix, 80);
        assert!(summary.eq_enabled);
        assert!(
            summary.detail_lines.iter().any(|l| l.contains("Google Chrome")),
            "明细应优先展示友好软件名：{:?}",
            summary.detail_lines
        );
        assert!(
            summary.detail_lines.iter().all(|l| !l.contains(".exe")),
            "明细不应裸露 .exe 后缀：{:?}",
            summary.detail_lines
        );

        rename_scene_in(&dir, "游戏双输出", "深夜开黑").expect("重命名应成功");
        assert!(find_in(&dir, "游戏双输出").is_none());
        assert!(find_in(&dir, "深夜开黑").is_some());

        let dup = duplicate_scene_in(&dir, "语音开黑", "我的开黑").expect("内置方案可复制");
        assert_eq!(dup.name, "我的开黑");

        let json = export_scene_json_in(&dir, "深夜开黑").expect("导出 JSON 应成功");
        let imported = import_scene_json_in(&dir, &json).expect("导入同名 JSON 应自动避让命名");
        assert_eq!(imported.name, "深夜开黑 (2)");

        delete_in(&dir, "深夜开黑").expect("删除自定义方案应成功");
        assert!(find_in(&dir, "深夜开黑").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_blocks_path_traversal() {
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
            assert!(!s.contains(".."));
            assert!(!s.contains('/'));
            assert!(!s.contains('\\'));
            assert!(!s.contains(':'));
        }
        assert_eq!(sanitize_filename("游戏开黑"), "游戏开黑");
        assert_eq!(sanitize_filename("   "), "");
    }
}
