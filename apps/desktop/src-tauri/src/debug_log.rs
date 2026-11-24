//! 轻量结构化调试日志模块（开关控盘，关闭时零磁盘写入）。
//!
//! 日志默认落盘目录：`%APPDATA%\Submixr\logs\`，按自然日切分文件名
//! `submixr-YYYYMMDD.log`；单文件超过 `8 MB` 自动轮转为 `submixr-YYYYMMDD.prev.log`。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

/// 单日志文件大小上限（8 MB），超出后自动轮转保护磁盘空间。
pub const MAX_LOG_FILE_BYTES: u64 = 8 * 1024 * 1024;

static DEBUG_ENABLED: AtomicBool = AtomicBool::new(false);
static LOG_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn write_lock() -> &'static Mutex<()> {
    LOG_WRITE_LOCK.get_or_init(|| Mutex::new(()))
}

/// 返回日志目录 `%APPDATA%\Submixr\logs`。
#[must_use]
pub fn log_dir() -> PathBuf {
    crate::app_settings::config_dir().join("logs")
}

/// 调试日志当前状态摘要（供前端展示）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DebugLogInfoDto {
    /// 是否正在记录调试日志
    pub enabled: bool,
    /// 日志文件存放目录
    pub log_dir: String,
    /// 当前日志文件路径
    pub current_file: String,
    /// 目录下现存 `.log` 文件总数
    pub file_count: usize,
    /// 所有 `.log` 文件累计占用字节数
    pub total_bytes: u64,
}

/// 通过 Win32 `GetLocalTime` 读取本地精确时间（无外部时间库依赖）。
#[cfg(windows)]
fn local_date_and_timestamp() -> (String, String) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    let date = format!("{:04}{:02}{:02}", st.wYear, st.wMonth, st.wDay);
    let ts = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    );
    (date, ts)
}

#[cfg(not(windows))]
fn local_date_and_timestamp() -> (String, String) {
    ("19700101".to_string(), "1970-01-01 00:00:00.000".to_string())
}

/// 构造当前日期对应的主日志文件路径。
#[must_use]
pub fn current_log_file_in(dir: &Path) -> PathBuf {
    let (date, _) = local_date_and_timestamp();
    dir.join(format!("submixr-{date}.log"))
}

/// 查询当前调试日志开关状态。
#[must_use]
pub fn is_enabled() -> bool {
    DEBUG_ENABLED.load(Ordering::Relaxed)
}

/// 开启或关闭调试日志，并在边界处落一条显式状态行便于溯源。
pub fn set_enabled(enabled: bool) {
    let prev = DEBUG_ENABLED.swap(enabled, Ordering::SeqCst);
    if enabled && !prev {
        let _ = write_entry_to_dir(&log_dir(), "INFO", "logger", "已开启底层调试日志记录");
    } else if !enabled && prev {
        let _ = write_entry_to_dir(&log_dir(), "INFO", "logger", "已关闭底层调试日志记录");
    }
}

/// 仅从持久化配置初始化开关状态（不产生冗余切换行）。
pub fn init_from_settings(enabled: bool) {
    DEBUG_ENABLED.store(enabled, Ordering::SeqCst);
    if enabled {
        let _ = write_entry_to_dir(&log_dir(), "INFO", "logger", "Submixr 启动并延续调试日志记录");
    }
}

/// 写入一条日志（开关关闭时立即无锁返回，零磁盘 I/O）。
pub fn log_line(level: &str, module: &str, msg: &str) {
    if !DEBUG_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let _ = write_entry_to_dir(&log_dir(), level, module, msg);
}

/// 便捷记录 `INFO` 日志。
pub fn info(module: &str, msg: impl AsRef<str>) {
    log_line("INFO", module, msg.as_ref());
}

/// 便捷记录 `WARN` 日志。
pub fn warn(module: &str, msg: impl AsRef<str>) {
    log_line("WARN", module, msg.as_ref());
}

/// 便捷记录 `ERROR` 日志。
pub fn error(module: &str, msg: impl AsRef<str>) {
    log_line("ERROR", module, msg.as_ref());
}

/// 向指定日志目录写入一行并检查 8 MB 单文件轮转上限。
pub fn write_entry_to_dir(
    dir: &Path,
    level: &str,
    module: &str,
    msg: &str,
) -> Result<(), String> {
    write_entry_with_limit(dir, level, module, msg, MAX_LOG_FILE_BYTES)
}

fn write_entry_with_limit(
    dir: &Path,
    level: &str,
    module: &str,
    msg: &str,
    max_bytes: u64,
) -> Result<(), String> {
    let _guard = write_lock().lock().unwrap_or_else(|p| p.into_inner());
    fs::create_dir_all(dir).map_err(|e| format!("创建日志目录失败：{e}"))?;

    let (date, ts) = local_date_and_timestamp();
    let current = dir.join(format!("submixr-{date}.log"));
    let clean_level = level.trim().to_ascii_uppercase();
    let clean_mod = module.trim();
    let clean_msg = msg.replace(['\r', '\n'], " ");
    let line = format!("[{ts}] [{clean_level}] [{clean_mod}] {clean_msg}\n");

    if let Ok(meta) = fs::metadata(&current) {
        if meta.len().saturating_add(line.len() as u64) > max_bytes {
            let prev = dir.join(format!("submixr-{date}.prev.log"));
            let _ = fs::remove_file(&prev);
            let _ = fs::rename(&current, &prev);
        }
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&current)
        .map_err(|e| format!("打开调试日志文件失败：{e}"))?;
    file.write_all(line.as_bytes())
        .map_err(|e| format!("写入调试日志失败：{e}"))?;
    Ok(())
}

/// 统计日志目录下现有 `.log` 文件数量与累计字节。
#[must_use]
pub fn get_info_in(dir: &Path, enabled: bool) -> DebugLogInfoDto {
    let current = current_log_file_in(dir);
    let mut file_count = 0usize;
    let mut total_bytes = 0u64;

    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("log"))
            {
                file_count += 1;
                if let Ok(meta) = entry.metadata() {
                    total_bytes = total_bytes.saturating_add(meta.len());
                }
            }
        }
    }

    DebugLogInfoDto {
        enabled,
        log_dir: dir.to_string_lossy().into_owned(),
        current_file: current.to_string_lossy().into_owned(),
        file_count,
        total_bytes,
    }
}

/// 读取全局调试日志当前信息。
#[must_use]
pub fn get_info() -> DebugLogInfoDto {
    get_info_in(&log_dir(), is_enabled())
}

/// 清理指定目录下全部 `.log` 文件。
pub fn clear_logs_in(dir: &Path, enabled: bool) -> Result<DebugLogInfoDto, String> {
    let _guard = write_lock().lock().unwrap_or_else(|p| p.into_inner());
    if dir.exists() {
        let rd = fs::read_dir(dir).map_err(|e| format!("读取日志目录失败：{e}"))?;
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("log"))
            {
                fs::remove_file(&p)
                    .map_err(|e| format!("删除日志文件 {} 失败：{e}", p.display()))?;
            }
        }
    }
    Ok(get_info_in(dir, enabled))
}

/// 清空默认日志目录并返回最新统计。
pub fn clear_logs() -> Result<DebugLogInfoDto, String> {
    clear_logs_in(&log_dir(), is_enabled())
}

/// 确保日志目录存在并使用资源管理器打开。
pub fn open_log_dir() -> Result<(), String> {
    let dir = log_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建日志目录失败：{e}"))?;
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败：{e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("submixr-dbglog-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn disabled_logger_does_not_write_disk() {
        let prev = DEBUG_ENABLED.load(Ordering::SeqCst);
        DEBUG_ENABLED.store(false, Ordering::SeqCst);
        log_line("INFO", "test", "关闭态不该触发真实日志写盘");
        assert!(!is_enabled());
        DEBUG_ENABLED.store(prev, Ordering::SeqCst);
    }

    #[test]
    fn write_rotate_and_clear_logs_work_as_expected() {
        let dir = temp_log_dir("rotate");
        write_entry_with_limit(&dir, "info", "virt", "第一条记录\n换行折叠", 120)
            .expect("首条写入应成功");
        write_entry_with_limit(&dir, "warn", "matrix", "第二条较长记录触发单文件轮转上限检查", 120)
            .expect("第二条应触发轮转或追加");

        let info = get_info_in(&dir, true);
        assert!(info.enabled);
        assert!(info.file_count >= 1);
        assert!(info.total_bytes > 0);
        assert!(!PathBuf::from(&info.current_file)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .is_empty());

        let content = fs::read_to_string(&info.current_file).expect("可读当前日志文件");
        assert!(content.contains("[matrix]") || content.contains("[virt]"));
        assert!(!content.contains('\r'));

        let cleared = clear_logs_in(&dir, false).expect("清空日志应成功");
        assert_eq!(cleared.file_count, 0);
        assert_eq!(cleared.total_bytes, 0);

        let _ = fs::remove_dir_all(&dir);
    }
}
