//! 结构化调试日志与零漏报诊断系统。
//!
//! 特性：
//! - 5 档日志级别过滤：`ERROR < WARN < INFO < DEBUG < TRACE`。
//! - 关闭状态下**零磁盘写入**，同时在内存中保留最近 400 条 `ERROR/WARN/INFO/DEBUG` 启动与关键现场记录；
//!   用户在发生报错后随时打开「调试日志」开关时，自动将缓冲记录补刷写入当天日志文件。
//! - 日志默认落盘目录：`%APPDATA%\Submixr\logs\submixr-YYYYMMDD.log`（超过 `8 MB` 自动轮转为 `.prev.log`）。
//! - 支持一键导出完整诊断报告 `submixr-diag-YYYYMMDD-HHMMSS.txt`（含运行状态快照 + 内存缓冲 + 安装器日志尾部）。

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

/// 单日志文件大小上限（8 MB），超出后自动轮转保护磁盘空间。
pub const MAX_LOG_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// 内存启动/异常环形缓冲区容量（条数）。
pub const RING_BUFFER_CAPACITY: usize = 400;

/// 五档调试日志级别（数值越大输出越详尽）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum LogLevel {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
    Trace = 5,
}

impl LogLevel {
    /// 从字符串解析日志级别，未知串安全回退 `Info`。
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "error" | "err" => Self::Error,
            "warn" | "warning" => Self::Warn,
            "debug" | "dbg" => Self::Debug,
            "trace" => Self::Trace,
            _ => Self::Info,
        }
    }

    #[must_use]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Error,
            2 => Self::Warn,
            4 => Self::Debug,
            5 => Self::Trace,
            _ => Self::Info,
        }
    }

    /// 配置持久化用小写名（`error | warn | info | debug | trace`）。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    /// 日志文本行用全大写前缀（`ERROR | WARN | INFO | DEBUG | TRACE`）。
    #[must_use]
    pub fn as_upper(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }
}

#[derive(Debug, Clone)]
struct BufferedEntry {
    level: LogLevel,
    line: String,
}

static DEBUG_ENABLED: AtomicBool = AtomicBool::new(false);
static DEBUG_LEVEL: AtomicU8 = AtomicU8::new(LogLevel::Info as u8);
static LOG_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static RING_BUFFER: OnceLock<Mutex<VecDeque<BufferedEntry>>> = OnceLock::new();

fn write_lock() -> &'static Mutex<()> {
    LOG_WRITE_LOCK.get_or_init(|| Mutex::new(()))
}

fn ring_buffer() -> &'static Mutex<VecDeque<BufferedEntry>> {
    RING_BUFFER.get_or_init(|| Mutex::new(VecDeque::with_capacity(RING_BUFFER_CAPACITY)))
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
    /// 当前日志过滤级别（`"error" | "warn" | "info" | "debug" | "trace"`）
    pub level: String,
    /// 当前内存启动/最近缓冲条数
    pub buffered_count: usize,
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
fn local_date_and_timestamp() -> (String, String, String) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    let date = format!("{:04}{:02}{:02}", st.wYear, st.wMonth, st.wDay);
    let compact = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    );
    let ts = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    );
    (date, ts, compact)
}

#[cfg(not(windows))]
fn local_date_and_timestamp() -> (String, String, String) {
    (
        "19700101".to_string(),
        "1970-01-01 00:00:00.000".to_string(),
        "19700101-000000".to_string(),
    )
}

/// 构造当前日期对应的主日志文件路径。
#[must_use]
pub fn current_log_file_in(dir: &Path) -> PathBuf {
    let (date, _, _) = local_date_and_timestamp();
    dir.join(format!("submixr-{date}.log"))
}

/// 查询当前调试日志开关状态。
#[must_use]
pub fn is_enabled() -> bool {
    DEBUG_ENABLED.load(Ordering::Relaxed)
}

/// 查询当前日志过滤级别。
#[must_use]
pub fn current_level() -> LogLevel {
    LogLevel::from_u8(DEBUG_LEVEL.load(Ordering::Relaxed))
}

fn push_ring_entry(level: LogLevel, line: String) {
    let mut guard = ring_buffer().lock().unwrap_or_else(|p| p.into_inner());
    if guard.len() >= RING_BUFFER_CAPACITY {
        guard.pop_front();
    }
    guard.push_back(BufferedEntry { level, line });
}

fn snapshot_ring_entries() -> Vec<BufferedEntry> {
    let guard = ring_buffer().lock().unwrap_or_else(|p| p.into_inner());
    guard.iter().cloned().collect()
}

/// 开启或关闭调试日志：关闭 -> 开启时自动把启动与近期内存缓冲刷入日志文件，避免遗漏启动期报错。
pub fn set_enabled(enabled: bool) {
    set_enabled_in(&log_dir(), enabled);
}

fn set_enabled_in(dir: &Path, enabled: bool) {
    let prev = DEBUG_ENABLED.swap(enabled, Ordering::SeqCst);
    let level = current_level();
    if enabled && !prev {
        let header = format!(
            "已开启底层调试日志记录（当前级别：{}）",
            level.as_upper()
        );
        let _ = write_entry_to_dir(dir, "INFO", "logger", &header);

        let buffered = snapshot_ring_entries();
        let matching: Vec<String> = buffered
            .into_iter()
            .filter(|e| e.level <= level)
            .map(|e| e.line)
            .collect();
        if !matching.is_empty() {
            let _ = write_entry_to_dir(
                dir,
                "INFO",
                "logger",
                &format!("开始补刷启动期/近期内存缓冲（{} 条）", matching.len()),
            );
            let _ = write_raw_lines_with_limit(dir, &matching, MAX_LOG_FILE_BYTES);
            let _ = write_entry_to_dir(dir, "INFO", "logger", "内存缓冲补刷结束");
        }
    } else if !enabled && prev {
        let _ = write_entry_to_dir(dir, "INFO", "logger", "已关闭底层调试日志记录");
    }
}

/// 动态更新日志过滤级别。
pub fn set_level(level: LogLevel) {
    let prev = LogLevel::from_u8(DEBUG_LEVEL.swap(level as u8, Ordering::SeqCst));
    if prev != level {
        let msg = format!(
            "调试日志记录级别已切换：{} -> {}",
            prev.as_upper(),
            level.as_upper()
        );
        log_line("INFO", "logger", &msg);
    }
}

/// 仅从持久化配置初始化开关与级别（不产生冗余切换行）。
pub fn init_from_settings(enabled: bool, level_str: &str) {
    let level = LogLevel::parse(level_str);
    DEBUG_LEVEL.store(level as u8, Ordering::SeqCst);
    DEBUG_ENABLED.store(enabled, Ordering::SeqCst);
    if enabled {
        let _ = write_entry_to_dir(
            &log_dir(),
            "INFO",
            "logger",
            &format!("Submixr 启动并延续调试日志记录（级别：{}）", level.as_upper()),
        );
    }
}

/// 写入一条日志：
/// - Error/Warn/Info/Debug（以及当设置为 Trace 时的 Trace）始终存入内存环形缓冲（零磁盘 I/O）；
/// - 仅当开关开启且消息级别 `<= current_level()` 时才写入磁盘。
pub fn log_line(level: &str, module: &str, msg: &str) {
    log_line_in(&log_dir(), level, module, msg);
}

fn log_line_in(dir: &Path, level: &str, module: &str, msg: &str) {
    let parsed = LogLevel::parse(level);
    let active_limit = current_level();
    let keep_in_ring = parsed <= LogLevel::Debug || parsed <= active_limit;

    let (_, ts, _) = local_date_and_timestamp();
    let clean_mod = module.trim();
    let clean_msg = msg.replace(['\r', '\n'], " ");
    let formatted = format!("[{ts}] [{}] [{clean_mod}] {clean_msg}\n", parsed.as_upper());

    if keep_in_ring {
        push_ring_entry(parsed, formatted.clone());
    }

    if !DEBUG_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if parsed > active_limit {
        return;
    }

    let _ = write_raw_lines_with_limit(dir, &[formatted], MAX_LOG_FILE_BYTES);
}

/// 便捷记录 `ERROR` 日志。
pub fn error(module: &str, msg: impl AsRef<str>) {
    log_line("ERROR", module, msg.as_ref());
}

/// 便捷记录 `WARN` 日志。
pub fn warn(module: &str, msg: impl AsRef<str>) {
    log_line("WARN", module, msg.as_ref());
}

/// 便捷记录 `INFO` 日志。
pub fn info(module: &str, msg: impl AsRef<str>) {
    log_line("INFO", module, msg.as_ref());
}

/// 便捷记录 `DEBUG` 日志。
pub fn debug(module: &str, msg: impl AsRef<str>) {
    log_line("DEBUG", module, msg.as_ref());
}

/// 便捷记录 `TRACE` 日志。
pub fn trace(module: &str, msg: impl AsRef<str>) {
    log_line("TRACE", module, msg.as_ref());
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
    let (_, ts, _) = local_date_and_timestamp();
    let parsed = LogLevel::parse(level);
    let clean_mod = module.trim();
    let clean_msg = msg.replace(['\r', '\n'], " ");
    let line = format!("[{ts}] [{}] [{clean_mod}] {clean_msg}\n", parsed.as_upper());
    write_raw_lines_with_limit(dir, &[line], max_bytes)
}

fn write_raw_lines_with_limit(
    dir: &Path,
    lines: &[String],
    max_bytes: u64,
) -> Result<(), String> {
    if lines.is_empty() {
        return Ok(());
    }
    let _guard = write_lock().lock().unwrap_or_else(|p| p.into_inner());
    fs::create_dir_all(dir).map_err(|e| format!("创建日志目录失败：{e}"))?;

    let (date, _, _) = local_date_and_timestamp();
    let current = dir.join(format!("submixr-{date}.log"));
    let total_add: u64 = lines.iter().map(|s| s.len() as u64).sum();

    if let Ok(meta) = fs::metadata(&current) {
        if meta.len().saturating_add(total_add) > max_bytes {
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
    for line in lines {
        file.write_all(line.as_bytes())
            .map_err(|e| format!("写入调试日志失败：{e}"))?;
    }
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

    let buffered_count = ring_buffer()
        .lock()
        .map(|g| g.len())
        .unwrap_or(0);

    DebugLogInfoDto {
        enabled,
        level: current_level().as_str().to_string(),
        buffered_count,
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

fn find_latest_installer_log(dirs: &[PathBuf]) -> Option<(PathBuf, Vec<String>)> {
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    for dir in dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if name.starts_with("installer-") && name.ends_with(".log") {
                    candidates.push((name, p));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let (_, path) = candidates.into_iter().next()?;
    let content = fs::read_to_string(&path).ok()?;
    let lines: Vec<String> = content.lines().map(str::to_string).collect();
    let tail_start = lines.len().saturating_sub(120);
    Some((path, lines[tail_start..].to_vec()))
}

/// 将运行态诊断摘要、内存近期事件缓冲与最近一次安装日志导出到指定目录 `.txt` 文件。
pub fn export_diagnostic_report_in(
    dir: &Path,
    snapshot_text: &str,
    installer_log_dirs: &[PathBuf],
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建诊断输出目录失败：{e}"))?;
    let (_, ts, compact) = local_date_and_timestamp();
    let out_path = dir.join(format!("submixr-diag-{compact}.txt"));

    let mut report = String::with_capacity(8192);
    report.push_str(&format!("Submixr 诊断报告（生成时间：{ts}）\n"));
    report.push_str("============================================================\n\n");
    report.push_str(snapshot_text);
    if !snapshot_text.ends_with('\n') {
        report.push('\n');
    }

    report.push_str("\n==================== 近期运行事件环形缓冲 ====================\n");
    let buffered = snapshot_ring_entries();
    if buffered.is_empty() {
        report.push_str("（当前缓冲区暂无事件记录）\n");
    } else {
        for entry in &buffered {
            report.push_str(&entry.line);
        }
    }

    report.push_str("\n==================== 最近安装/卸载向导日志 ====================\n");
    if let Some((inst_path, tail)) = find_latest_installer_log(installer_log_dirs) {
        report.push_str(&format!("来源：{}\n", inst_path.display()));
        for line in tail {
            report.push_str(&line);
            report.push('\n');
        }
    } else {
        report.push_str("（未检测到 installer-*.log 记录）\n");
    }

    fs::write(&out_path, report.as_bytes())
        .map_err(|e| format!("写入诊断报告 {} 失败：{e}", out_path.display()))?;
    Ok(out_path)
}

/// 导出诊断报告到默认日志目录并使用资源管理器选中该文件。
pub fn export_diagnostic_report(snapshot_text: &str) -> Result<PathBuf, String> {
    let dir = log_dir();
    let mut inst_dirs = vec![dir.clone()];
    if let Ok(pd) = std::env::var("ProgramData") {
        inst_dirs.insert(0, PathBuf::from(pd).join("Submixr").join("logs"));
    }
    let out_path = export_diagnostic_report_in(&dir, snapshot_text, &inst_dirs)?;
    #[cfg(windows)]
    {
        let select_arg = format!("/select,{}", out_path.display());
        let _ = Command::new("explorer.exe").arg(&select_arg).spawn();
    }
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_SERIAL: OnceLock<Mutex<()>> = OnceLock::new();

    fn lock_globals() -> std::sync::MutexGuard<'static, ()> {
        TEST_SERIAL
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    fn temp_log_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("submixr-dbglog-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn log_level_parse_and_ordering() {
        assert_eq!(LogLevel::parse("error"), LogLevel::Error);
        assert_eq!(LogLevel::parse("WARN"), LogLevel::Warn);
        assert_eq!(LogLevel::parse("info"), LogLevel::Info);
        assert_eq!(LogLevel::parse("debug"), LogLevel::Debug);
        assert_eq!(LogLevel::parse("Trace"), LogLevel::Trace);
        assert_eq!(LogLevel::parse("unknown"), LogLevel::Info);

        assert!(LogLevel::Error < LogLevel::Warn);
        assert!(LogLevel::Warn < LogLevel::Info);
        assert!(LogLevel::Info < LogLevel::Debug);
        assert!(LogLevel::Debug < LogLevel::Trace);
    }

    #[test]
    fn global_level_filter_and_ring_buffer_flush_work() {
        let _serial = lock_globals();
        let prev_enabled = DEBUG_ENABLED.load(Ordering::SeqCst);
        let prev_level = DEBUG_LEVEL.load(Ordering::SeqCst);

        let dir = temp_log_dir("ring-flush");
        DEBUG_ENABLED.store(false, Ordering::SeqCst);
        DEBUG_LEVEL.store(LogLevel::Info as u8, Ordering::SeqCst);

        let marker_warn = "环形启动现场测试WARN-7721";
        let marker_debug = "环形启动现场测试DEBUG-8832";
        log_line_in(&dir, "WARN", "virt", marker_warn);
        log_line_in(&dir, "DEBUG", "virt", marker_debug);
        assert!(!dir.exists(), "关闭态严禁写入任何日志文件到磁盘");

        // 开启开关时应自动把符合级别（WARN <= INFO）的缓冲刷进日志，但不刷 DEBUG
        set_enabled_in(&dir, true);
        let current_file = current_log_file_in(&dir);
        let content = fs::read_to_string(&current_file).expect("开启后应自动创建并补刷日志文件");
        assert!(content.contains(marker_warn));
        assert!(!content.contains(marker_debug), "INFO 级别不应落盘 DEBUG 缓冲");

        // 切换到 TRACE 后应立即允许 DEBUG 与 TRACE 写入
        DEBUG_LEVEL.store(LogLevel::Trace as u8, Ordering::SeqCst);
        log_line_in(&dir, "TRACE", "matrix", "TRACE精细跟踪消息-9943");
        let content2 = fs::read_to_string(&current_file).unwrap();
        assert!(content2.contains("TRACE精细跟踪消息-9943"));

        DEBUG_ENABLED.store(prev_enabled, Ordering::SeqCst);
        DEBUG_LEVEL.store(prev_level, Ordering::SeqCst);
        let _ = fs::remove_dir_all(&dir);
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

    #[test]
    fn diagnostic_report_includes_snapshot_ring_and_installer_tail() {
        let dir = temp_log_dir("diag");
        let inst_dir = dir.join("inst");
        fs::create_dir_all(&inst_dir).unwrap();
        fs::write(
            inst_dir.join("installer-20261124.log"),
            "[2026-11-24][96%][log] 虚拟驱动节点自检成功\n",
        )
        .unwrap();

        let out = export_diagnostic_report_in(&dir, "驱动状态：healthy\n系统版本：Win11", &[inst_dir])
            .expect("导出诊断报告应成功");
        let text = fs::read_to_string(&out).expect("诊断文件应可读");
        assert!(text.contains("驱动状态：healthy"));
        assert!(text.contains("虚拟驱动节点自检成功"));

        let _ = fs::remove_dir_all(&dir);
    }
}
