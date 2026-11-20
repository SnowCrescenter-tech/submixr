//! 路由持久化（M4 挂账 8）。
//!
//! # 问题
//!
//! M4 的 `route_memory` 是**内存态**：
//!
//! ```text
//! route_memory: Mutex<Vec<(String, DeviceFingerprint)>>
//! ```
//!
//! 进程退出即失。用户配好「Chrome → 桌面音箱」，关掉 Submixr 再开就没了。
//!
//! # 解法
//!
//! 落盘到 `%APPDATA%\Submixr\routes.json`。
//!
//! # 为什么不用配方文件存
//!
//! | | 配方（profile） | 路由记忆（routes） |
//! |---|---|---|
//! | 谁来写 | 用户显式保存 | 系统自动记录 |
//! | 频率 | 偶尔 | 每次改路由 |
//! | 语义 | 「我想要这样」 | 「上次是这样」 |
//! | 分享 | 是 | 否 |
//!
//! 混在一起会导致：用户分享配方时把自己的全部历史路由带出去。
//!
//! # 写入策略
//!
//! **原子写**：先写 `routes.json.tmp` 再 `rename`。
//! 直接覆写有风险 —— 写到一半断电会得到半截 JSON，
//! 下次启动解析失败，用户的所有记忆丢失。
//!
//! # 损坏处理
//!
//! 解析失败**不报错、不阻断启动**：备份坏文件为 `routes.json.bad`，
//! 从空表开始。用户宁可丢记忆，也不能打不开程序。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fingerprint::DeviceFingerprint;

/// 路由记忆文件的 schema 版本。
pub const ROUTES_SCHEMA_VERSION: &str = "1.0";

/// 一条路由记忆。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouteEntry {
    /// exe 名（小写，含 `.exe`）。
    pub exe_name: String,
    /// 上次使用的设备指纹（复合，支持 USB 换口）。
    pub fingerprint: DeviceFingerprintDto,
    /// 记录时间（Unix 秒，便于 UI 显示"上次使用"并做 LRU 淘汰）。
    #[serde(default)]
    pub updated_at: u64,
}

/// 设备指纹的序列化镜像。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DeviceFingerprintDto {
    /// 端点 ID。
    #[serde(default)]
    pub endpoint_id: String,
    /// 容器 ID。
    #[serde(default)]
    pub container_id: String,
    /// 友好名。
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

/// 路由记忆的磁盘表示。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutesFile {
    /// schema 版本。
    pub schema_version: String,
    /// 记忆表：exe 名 → 路由。
    #[serde(default)]
    pub routes: BTreeMap<String, RouteEntry>,
}

impl Default for RoutesFile {
    fn default() -> Self {
        Self {
            schema_version: ROUTES_SCHEMA_VERSION.to_string(),
            routes: BTreeMap::new(),
        }
    }
}

/// 路由记忆存储。
#[derive(Debug)]
pub struct RouteStore {
    /// 落盘路径。
    path: PathBuf,
    /// 内存表。
    data: RoutesFile,
    /// 是否被修改过（用于延迟写盘）。
    dirty: bool,
    /// 累计写入次数（测试/诊断用）。
    save_count: u64,
}

impl RouteStore {
    /// 默认路径 `%APPDATA%\Submixr\routes.json`。
    ///
    /// 取不到 `APPDATA` 时退回当前目录（保证不 panic）。
    pub fn default_path() -> PathBuf {
        match std::env::var("APPDATA") {
            Ok(dir) if !dir.is_empty() => PathBuf::from(dir).join("Submixr").join("routes.json"),
            _ => PathBuf::from("routes.json"),
        }
    }

    /// 打开（或创建）默认位置的存储。
    pub fn open_default() -> Self {
        Self::open(Self::default_path())
    }

    /// 打开（或创建）指定位置。
    ///
    /// # 损坏处理
    ///
    /// 文件存在但解析失败 → 备份为 `<path>.bad` 并从空表开始。
    /// **绝不因记忆文件损坏而阻断启动**。
    pub fn open(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();

        let mut store = Self {
            path,
            data: RoutesFile::default(),
            dirty: false,
            save_count: 0,
        };

        if !store.path.exists() {
            return store;
        }

        let text = match std::fs::read_to_string(&store.path) {
            Ok(t) => t,
            Err(_) => return store,
        };

        match serde_json::from_str::<RoutesFile>(&text) {
            Ok(file) => {
                // schema 主版本不同 → 当作不认识，从空表开始
                if !same_major(&file.schema_version, ROUTES_SCHEMA_VERSION) {
                    store.quarantine("schema 主版本不兼容");
                    return store;
                }
                store.data = file;
            }
            Err(_) => {
                store.quarantine("JSON 解析失败");
            }
        }

        store
    }

    /// 把坏文件挪走并清空内存表。
    fn quarantine(&mut self, reason: &str) {
        let bad = self.path.with_extension("json.bad");
        let _ = std::fs::rename(&self.path, &bad);
        eprintln!(
            "[routes] 路由记忆文件损坏（{reason}），已备份到 {}，从空表开始",
            bad.display()
        );
        self.data = RoutesFile::default();
    }

    /// 文件路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 记忆条数。
    pub fn len(&self) -> usize {
        self.data.routes.len()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.data.routes.is_empty()
    }

    /// 累计写盘次数。
    pub fn save_count(&self) -> u64 {
        self.save_count
    }

    /// 是否有未落盘的修改。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 记录一条路由（内存）。需调 [`Self::save`] 落盘。
    pub fn remember(&mut self, exe_name: &str, fingerprint: &DeviceFingerprint) {
        let key = exe_name.to_ascii_lowercase();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        self.data.routes.insert(
            key.clone(),
            RouteEntry {
                exe_name: key,
                fingerprint: DeviceFingerprintDto::from(fingerprint),
                updated_at: now,
            },
        );
        self.dirty = true;
    }

    /// 取一条记忆。
    pub fn recall(&self, exe_name: &str) -> Option<DeviceFingerprint> {
        self.data
            .routes
            .get(&exe_name.to_ascii_lowercase())
            .map(|e| DeviceFingerprint::from(&e.fingerprint))
    }

    /// 删除一条记忆。
    pub fn forget(&mut self, exe_name: &str) -> bool {
        let removed = self
            .data
            .routes
            .remove(&exe_name.to_ascii_lowercase())
            .is_some();
        if removed {
            self.dirty = true;
        }
        removed
    }

    /// 清空全部记忆。
    pub fn clear(&mut self) {
        self.data.routes.clear();
        self.dirty = true;
    }

    /// 全部记忆（按 exe 名排序，`BTreeMap` 保证）。
    pub fn entries(&self) -> Vec<RouteEntry> {
        self.data.routes.values().cloned().collect()
    }

    /// 原子写盘：写临时文件 → rename。
    ///
    /// # 为什么必须原子
    ///
    /// 直接 `fs::write` 覆写时，若写到一半断电/崩溃，
    /// 得到的是**半截 JSON** → 下次启动解析失败 → 用户所有记忆丢失。
    /// `rename` 在同一文件系统内是原子的，要么旧文件、要么新文件。
    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建目录失败：{e}"))?;
            }
        }

        let json = serde_json::to_string_pretty(&self.data)
            .map_err(|e| format!("序列化失败：{e}"))?;

        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, &json).map_err(|e| format!("写临时文件失败：{e}"))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("替换目标文件失败：{e}"))?;

        self.dirty = false;
        self.save_count += 1;
        Ok(())
    }

    /// 立即写盘（忽略 dirty 标志，用于测试）。
    pub fn force_save(&mut self) -> Result<(), String> {
        self.dirty = true;
        self.save()
    }
}

/// 两个版本字符串的主版本是否相同。
fn same_major(a: &str, b: &str) -> bool {
    let ma = a.split('.').next().unwrap_or("");
    let mb = b.split('.').next().unwrap_or("");
    ma == mb
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(endpoint: &str, container: &str, alias: &str) -> DeviceFingerprint {
        DeviceFingerprint {
            endpoint_id: endpoint.into(),
            container_id: container.into(),
            friendly_alias: alias.into(),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("submixr-routes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn default_path_is_under_appdata() {
        let p = RouteStore::default_path();
        let s = p.to_string_lossy();
        assert!(
            s.contains("Submixr") && s.ends_with("routes.json"),
            "默认路径应在 Submixr 目录下，实际 {s}"
        );
    }

    #[test]
    fn remember_and_recall() {
        let dir = temp_dir("recall");
        let mut s = RouteStore::open(dir.join("routes.json"));
        assert!(s.is_empty());

        s.remember("chrome.exe", &fp("ep1", "c1", "音箱"));
        assert_eq!(s.len(), 1);
        assert!(s.is_dirty());

        let got = s.recall("chrome.exe").unwrap();
        assert_eq!(got.endpoint_id, "ep1");
        assert_eq!(got.friendly_alias, "音箱");

        // 大小写不敏感（Windows exe 名）
        assert!(s.recall("CHROME.EXE").is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_reload_across_process() {
        let dir = temp_dir("persist");
        let path = dir.join("routes.json");

        {
            let mut s = RouteStore::open(&path);
            s.remember("chrome.exe", &fp("ep1", "c1", "音箱"));
            s.remember("spotify.exe", &fp("ep2", "c2", "耳机"));
            s.save().unwrap();
            assert_eq!(s.save_count(), 1);
            assert!(!s.is_dirty());
        }

        // 模拟重启：重新打开
        let s2 = RouteStore::open(&path);
        assert_eq!(s2.len(), 2, "重启后记忆应还在（这就是挂账 8 要修的）");
        assert_eq!(s2.recall("chrome.exe").unwrap().friendly_alias, "音箱");
        assert_eq!(s2.recall("spotify.exe").unwrap().friendly_alias, "耳机");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_is_noop_when_not_dirty() {
        let dir = temp_dir("nop");

        let mut s = RouteStore::open(dir.join("r.json"));
        s.remember("a.exe", &fp("x", "y", "z"));
        s.save().unwrap();
        assert_eq!(s.save_count(), 1);

        // 没改过再存：不写盘
        s.save().unwrap();
        assert_eq!(s.save_count(), 1, "无修改时不应重复写盘");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_creates_parent_dirs() {
        let dir = temp_dir("mkdir");
        let deep = dir.join("a/b/c/routes.json");
        let mut s = RouteStore::open(&deep);
        s.remember("x.exe", &fp("e", "c", "a"));
        s.save().unwrap();
        assert!(deep.exists(), "应自动创建父目录");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_leaves_no_tmp_file() {
        let dir = temp_dir("atomic");
        let path = dir.join("routes.json");
        let mut s = RouteStore::open(&path);
        s.remember("a.exe", &fp("1", "2", "3"));
        s.save().unwrap();

        assert!(path.exists());
        assert!(
            !path.with_extension("json.tmp").exists(),
            "原子写不应残留 .tmp 文件"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_file_is_quarantined_not_fatal() {
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("routes.json");
        std::fs::write(&path, "{ 这不是 JSON }").unwrap();

        // 关键：不能 panic，也要能继续用
        let mut s = RouteStore::open(&path);
        assert!(s.is_empty(), "损坏文件应从空表开始");
        assert!(
            path.with_extension("json.bad").exists(),
            "坏文件应被备份为 .bad"
        );

        // 还能正常记录
        s.remember("a.exe", &fp("1", "2", "3"));
        s.save().unwrap();
        assert_eq!(RouteStore::open(&path).len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn incompatible_major_schema_is_quarantined() {
        let dir = temp_dir("major");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("routes.json");
        // 主版本 2：不认识的未来格式
        std::fs::write(
            &path,
            r#"{"schema_version":"2.0","routes":{"a.exe":{"exe_name":"a.exe","fingerprint":{}}}}"#,
        )
        .unwrap();

        let s = RouteStore::open(&path);
        assert!(s.is_empty(), "主版本不同应从空表开始");
        assert!(path.with_extension("json.bad").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forget_and_clear() {
        let dir = temp_dir("forget");
        let mut s = RouteStore::open(dir.join("r.json"));

        s.remember("a.exe", &fp("1", "2", "3"));
        s.remember("b.exe", &fp("4", "5", "6"));
        assert_eq!(s.len(), 2);

        assert!(s.forget("a.exe"));
        assert!(!s.forget("a.exe"), "重复删除应返回 false");
        assert_eq!(s.len(), 1);

        s.clear();
        assert!(s.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn entries_are_sorted_by_exe_name() {
        let dir = temp_dir("sorted");
        let mut s = RouteStore::open(dir.join("r.json"));
        s.remember("zebra.exe", &fp("1", "1", "1"));
        s.remember("alpha.exe", &fp("2", "2", "2"));
        s.remember("mike.exe", &fp("3", "3", "3"));

        let names: Vec<String> = s.entries().into_iter().map(|e| e.exe_name).collect();
        assert_eq!(names, vec!["alpha.exe", "mike.exe", "zebra.exe"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_dto_roundtrip() {
        let f = fp("ep", "cid", "别名");
        let dto = DeviceFingerprintDto::from(&f);
        let back = DeviceFingerprint::from(&dto);
        assert_eq!(f, back, "指纹 DTO 转换应无损");
    }

    #[test]
    fn missing_file_starts_empty_without_error() {
        let dir = temp_dir("missing");
        let s = RouteStore::open(dir.join("nope.json"));
        assert!(s.is_empty());
        assert!(!s.path().exists());
    }

    #[test]
    fn same_major_logic() {
        assert!(same_major("1.0", "1.5"));
        assert!(!same_major("1.0", "2.0"));
        assert!(!same_major("2", "10"));
    }
}
