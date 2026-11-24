//! 安装/卸载向导 IPC 数据传输对象、请求校验与进度日志快照状态。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 进度快照内保留的最大历史日志行数。
pub(super) const MAX_PROGRESS_LOG_LINES: usize = 200;

/// 读取当前向导启动上下文（前端加载后拉取）。
#[derive(Debug, Clone, Serialize)]
pub struct InstallerContextDto {
    /// 运行模式（`"install"` / `"uninstall"`）。
    pub mode: String,
    /// 待安装或当前已装版本号。
    pub version: String,
    /// 默认推荐安装路径。
    pub default_install_dir: String,
    /// 注册表里检测到的既有安装路径。
    pub existing_install_dir: Option<String>,
    /// 注册表里检测到的既有版本号。
    pub existing_version: Option<String>,
    /// 随包驱动部署载荷是否齐全。
    pub driver_payload_available: bool,
    /// 本机当前虚拟驱动是否就绪。
    pub driver_installed: bool,
    /// 当前是否管理员上下文。
    pub is_admin: bool,
}

/// USB 启动安全检测结果（对应 `UsbBootGuard.ps1`）。
#[derive(Debug, Clone, Serialize)]
pub struct UsbBootCheckDto {
    /// `"ok"` | `"usb_boot"` | `"unknown"`
    pub status: String,
    /// 脚本退出码。
    pub exit_code: i32,
    /// 检测摘要结论。
    pub summary: String,
    /// 原始细节行列表。
    pub details: Vec<String>,
}

/// 系统恢复点创建结果。
#[derive(Debug, Clone, Serialize)]
pub struct RestorePointResultDto {
    /// 是否创建成功。
    pub ok: bool,
    /// 结果提示文案。
    pub message: String,
}

/// 前端提交的安装请求。
#[derive(Debug, Clone, Deserialize)]
pub struct InstallRequestDto {
    /// 目标安装目录。
    pub install_dir: String,
    /// 是否勾选安装虚拟音频驱动。
    pub install_driver: bool,
    /// 是否已勾选确认 USB 瞬断风险。
    pub risk_acknowledged: bool,
    /// 是否创建公共桌面快捷方式。
    pub create_desktop_shortcut: bool,
}

/// 前端提交的卸载请求。
#[derive(Debug, Clone, Deserialize)]
pub struct UninstallRequestDto {
    /// 是否勾选同时卸载虚拟驱动。
    pub uninstall_driver: bool,
    /// 是否已勾选确认 USB 瞬断风险。
    pub risk_acknowledged: bool,
    /// 是否清除用户配置与日志目录。
    pub purge_config: bool,
}

/// 异步进度/日志推送事件载荷。
#[derive(Debug, Clone, Serialize)]
pub struct InstallerProgressEvent {
    /// `"running"` | `"log"` | `"done"` | `"error"`
    pub kind: String,
    /// 百分比（0..=100）。
    pub percent: u8,
    /// 当前阶段标题。
    pub step_title: String,
    /// 当前详情消息。
    pub message: String,
    /// 安装/卸载结束后的驱动状态。
    pub driver_installed: Option<bool>,
    /// 非致命告警提示（如未重启或需手动补装驱动）。
    pub warning: Option<String>,
}

/// 安装/卸载进度与日志状态快照（供前端主动轮询兜底）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InstallerProgressSnapshot {
    /// 递增序号，供轮询去重。
    pub seq: u64,
    /// `"idle"` | `"running"` | `"log"` | `"done"` | `"error"`
    pub kind: String,
    /// 百分比（0..=100）。
    pub percent: u8,
    /// 当前阶段标题。
    pub step_title: String,
    /// 当前详情消息。
    pub message: String,
    /// 驱动安装状态。
    pub driver_installed: Option<bool>,
    /// 告警消息。
    pub warning: Option<String>,
    /// 累积日志行。
    pub logs: Vec<String>,
}

impl InstallerProgressSnapshot {
    /// 返回空闲初始快照。
    #[must_use]
    pub fn idle() -> Self {
        Self {
            seq: 0,
            kind: "idle".to_string(),
            percent: 0,
            step_title: String::new(),
            message: String::new(),
            driver_installed: None,
            warning: None,
            logs: Vec::new(),
        }
    }

    /// 重置为任务初始运行态（清空上一轮历史日志，序号从 1 起算）。
    pub fn begin_task(&mut self, percent: u8, step_title: &str, message: &str) {
        self.seq = 1;
        self.kind = "running".to_string();
        self.percent = percent;
        self.step_title = step_title.to_string();
        self.message = message.to_string();
        self.driver_installed = None;
        self.warning = None;
        self.logs.clear();
    }

    /// 写入一条进度更新并维护递增序列号与有界日志缓存。
    pub fn record(
        &mut self,
        kind: &str,
        percent: u8,
        step_title: &str,
        message: &str,
        driver_installed: Option<bool>,
        warning: Option<String>,
    ) {
        self.seq = self.seq.saturating_add(1);
        self.kind = kind.to_string();
        self.percent = percent;
        self.step_title = step_title.to_string();
        self.message = message.to_string();
        if driver_installed.is_some() {
            self.driver_installed = driver_installed;
        }
        if warning.is_some() {
            self.warning = warning;
        }
        if !message.is_empty() && kind != "done" {
            self.logs.push(format!("[{percent}%] {message}"));
            if self.logs.len() > MAX_PROGRESS_LOG_LINES {
                let overflow = self.logs.len() - MAX_PROGRESS_LOG_LINES;
                self.logs.drain(..overflow);
            }
        }
    }
}

/// 纯校验：检查安装请求是否合法并满足 USB 瞬断确认硬约束。
pub fn validate_install_request(req: &InstallRequestDto) -> Result<PathBuf, String> {
    let trimmed = req.install_dir.trim();
    if trimmed.is_empty() {
        return Err("安装目录不能为空".into());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err("请填写有效的绝对路径作为安装目录（如 C:\\Program Files\\Submixr）".into());
    }
    if req.install_driver && !req.risk_acknowledged {
        return Err("已勾选安装虚拟音频驱动，请先勾选确认「我已了解 USB 设备会短暂断开」".into());
    }
    Ok(path)
}

/// 纯校验：检查卸载请求是否满足 USB 瞬断确认硬约束。
pub fn validate_uninstall_request(req: &UninstallRequestDto) -> Result<(), String> {
    if req.uninstall_driver && !req.risk_acknowledged {
        return Err("已选择一并卸载虚拟音频驱动，请先勾选确认 USB 设备短暂断开提示".into());
    }
    Ok(())
}

/// 生成供控制面板 64 位注册表写入的卸载命令串。
#[must_use]
pub fn format_uninstall_string(install_dir: &Path) -> String {
    let exe = install_dir.join("submixr-desktop.exe");
    format!("\"{}\" --uninstall-mode", exe.display())
}
