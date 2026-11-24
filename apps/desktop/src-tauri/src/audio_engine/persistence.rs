//! 用户勾选输出目标的原子持久化与启动期恢复解析。

use serde::{Deserialize, Serialize};
use submixr_audio::endpoint::enumerate_render_endpoints;

use crate::audio_common::{format_is_supported_for_render, is_target_endpoint};
use crate::storage::{config_dir, write_json_atomic};

use super::targets::BranchTarget;

/// 落盘的持久化结构。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedTargets {
    /// 用户勾选的端点（按勾选顺序）。
    pub targets: Vec<PersistedTarget>,
}

/// 单条持久化目标。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedTarget {
    /// WASAPI 端点 ID（稳定标识，恢复时按它精确匹配）。
    pub endpoint_id: String,
    /// 保存时的设备名（仅用于日志/提示，不作为匹配依据）。
    pub label: String,
}

/// 持久化文件路径：`%APPDATA%\Submixr\audio_targets.json`。
#[must_use]
pub fn persist_path() -> std::path::PathBuf {
    config_dir().join("audio_targets.json")
}

/// 保存勾选（原子写：先写 `.json.tmp` 再替换，避免断电留下损坏文件）。
pub fn save_targets(targets: &[BranchTarget]) -> std::io::Result<()> {
    let p = persist_path();
    let data = PersistedTargets {
        targets: targets
            .iter()
            .map(|t| PersistedTarget {
                endpoint_id: t.endpoint_id.clone(),
                label: t.label.clone(),
            })
            .collect(),
    };
    write_json_atomic(&p, &data, "输出目标").map_err(std::io::Error::other)
}

/// 读取上次保存的勾选；文件损坏时备份为 `.json.bad` 并返回 `None`。
#[must_use]
pub fn load_targets() -> Option<Vec<PersistedTarget>> {
    let p = persist_path();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("[audio] 读取勾选失败（{p:?}）：{e}");
            crate::debug_log::warn("audio", format!("读取设备配置失败（{p:?}）：{e}"));
            return None;
        }
    };
    match serde_json::from_str::<PersistedTargets>(&text) {
        Ok(d) => Some(d.targets),
        Err(e) => {
            eprintln!("[audio] 勾选文件损坏（{p:?}）：{e}；已备份为 .bad，本次按未保存处理");
            crate::debug_log::warn("audio", format!("设备配置文件损坏并已备份 .bad（{p:?}）：{e}"));
            let _ = std::fs::rename(&p, p.with_extension("json.bad"));
            None
        }
    }
}

/// 把保存的端点 ID 解析成当前还在线的目标（不猜测或顶替找不到/自有设备）。
#[must_use]
pub fn resolve_saved_targets(saved: &[PersistedTarget]) -> (Vec<BranchTarget>, Vec<String>) {
    let eps = enumerate_render_endpoints().unwrap_or_default();
    let mut out = Vec::new();
    let mut missing = Vec::new();

    for s in saved {
        if !is_target_endpoint(&s.label) {
            missing.push(format!("{}（自有虚拟设备，已拒绝）", s.label));
            continue;
        }
        let Some(ep) = eps
            .iter()
            .find(|e| e.device.endpoint_id == s.endpoint_id)
        else {
            missing.push(format!("{}（当前不在线）", s.label));
            continue;
        };
        if !format_is_supported_for_render(ep.mix_format) {
            missing.push(format!("{}（格式不受支持）", s.label));
            continue;
        }
        out.push(BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: ep.device.friendly_name.clone(),
            format: ep.mix_format,
        });
    }
    (out, missing)
}
