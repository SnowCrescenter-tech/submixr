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
/// 目标被锁定时保留原文件并向调用者报告错误，避免替换失败时丢失配置。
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
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("替换{label}文件失败：{e}"));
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
