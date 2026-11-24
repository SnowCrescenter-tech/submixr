//! 配置目录解析与 JSON 原子持久化公共基础设施。
//!
//! 统一取代分散在 `app_settings`、`app_routing`、`rule_runtime`、`profiles`、
//! `debug_log` 中的重复目录拼接与 `.json.tmp` 写盘替换代码。

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

/// 返回 Submixr 用户配置目录：`%APPDATA%\Submixr`（环境变量不可用时回退当前目录）。
#[must_use]
pub fn config_dir() -> PathBuf {
    match std::env::var("APPDATA") {
        Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir).join("Submixr"),
        _ => PathBuf::from("."),
    }
}

/// 将任意可序列化对象原子写入目标 JSON 文件（先写同目录 `.json.tmp`，再原子替换）。
///
/// Windows 上 `fs::rename` 在目标已存在时偶发被旧锁阻断，失败后会自动尝试删除目标再重试并清理残留临时文件。
pub fn write_json_atomic<T: Serialize>(
    path: &Path,
    value: &T,
    label: &str,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建{label}目录失败：{e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| format!("序列化{label}失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("写临时{label}文件失败：{e}"))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path).map_err(|e2| {
            let _ = std::fs::remove_file(&tmp);
            format!("替换{label}文件失败：{e} / {e2}")
        })?;
    }
    Ok(())
}

/// 读取并反序列化 JSON 文件（缺失或解析失败返回 `None`）。
#[allow(dead_code)]
#[must_use]
pub fn read_json_opt<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<T>(&text).ok()
}
