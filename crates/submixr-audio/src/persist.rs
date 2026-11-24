//! 配置文件与配方系统共享的内部持久化原语（原子落盘、损坏隔离、版本校验与指纹 DTO）。

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fingerprint::DeviceFingerprint;

/// 设备复合指纹的 JSON 序列化镜像（供 `profile` 与 `route_store` 共用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DeviceFingerprintDto {
    /// 端点 ID（`IMMDevice::GetId()`）。
    #[serde(default)]
    pub endpoint_id: String,
    /// 容器 ID（USB 换口后不变）。
    #[serde(default)]
    pub container_id: String,
    /// 友好名（最终兜底匹配）。
    #[serde(default)]
    pub friendly_alias: String,
}

impl From<&DeviceFingerprint> for DeviceFingerprintDto {
    fn from(f: &DeviceFingerprint) -> Self {
        Self {
            endpoint_id: f.endpoint_id.clone(),
            container_id: f.container_id.clone(),
            friendly_alias: f.friendly_alias.clone(),
        }
    }
}

impl From<&DeviceFingerprintDto> for DeviceFingerprint {
    fn from(d: &DeviceFingerprintDto) -> Self {
        Self {
            endpoint_id: d.endpoint_id.clone(),
            container_id: d.container_id.clone(),
            friendly_alias: d.friendly_alias.clone(),
        }
    }
}

/// 原子写 JSON 文件：自动建父目录 → 写 `.json.tmp` → `rename`（Windows 目标已存在时删旧再替换）。
pub(crate) fn write_json_atomic(path: &Path, json: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        }
    }

    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("写临时文件失败：{e}"))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path).map_err(|e2| {
            let _ = std::fs::remove_file(&tmp);
            format!("替换目标文件失败：{e} / {e2}")
        })?;
    }
    Ok(())
}

/// 将损坏配置文件重命名为 `.json.bad` 隔离保存，返回备份路径。
pub(crate) fn quarantine_bad_file(path: &Path) -> std::path::PathBuf {
    let bad = path.with_extension("json.bad");
    let _ = std::fs::rename(path, &bad);
    bad
}

/// 解析 `"1.2"` 为 `(major, minor)`。
pub(crate) fn parse_version(v: &str) -> Option<(u32, u32)> {
    let mut parts = v.split('.');
    let major = parts.next()?.trim().parse().ok()?;
    let minor = parts.next().unwrap_or("0").trim().parse().unwrap_or(0);
    Some((major, minor))
}

/// 两个版本字符串的主版本是否相同。
pub(crate) fn same_major(a: &str, b: &str) -> bool {
    let ma = a.split('.').next().unwrap_or("");
    let mb = b.split('.').next().unwrap_or("");
    ma == mb
}
