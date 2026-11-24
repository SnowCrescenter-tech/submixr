//! `Include:` 路径白名单校验与目录逃逸防御。

use std::path::{Component, Path, PathBuf};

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

/// 判断 `child` 是否在 `parent` 内部（按组件比较，避免字符串前缀的误判）。
pub(super) fn path_is_inside(parent: &Path, child: &Path) -> bool {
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
