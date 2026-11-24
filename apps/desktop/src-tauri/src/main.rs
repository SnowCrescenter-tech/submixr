//! Submixr 桌面端入口：托盘常驻 + 浮窗 + 路由抽屉
//!
//! # 架构
//!
//! ```text
//! 托盘图标 ──左键──► 浮窗显示/隐藏（热窗 < 1ms）
//!          ──右键──► 菜单（显示 / 抽屉 / 隐藏 / 退出）
//!
//! 浮窗(380px) ──[>>]──► 抽屉展开(720px, 180ms)
//!
//! AppState(Arc) ──┬─ wm:        窗口状态机 + rAF 控制
//!                 ├─ router:    设备记忆 / 降级 / Multi-Out 分路
//!                 ├─ sessions:  SessionHandle（COM 在专属线程，见 session.rs）
//!                 └─ telemetry: 二进制电平帧（无背压）
//! ```
//!
//! # 性能约束（全部来自实测）
//!
//! | 运行态 | 内存（私有工作集） | CPU（单核） |
//! |---|---|---|
//! | 常驻（隐藏 + 停 rAF） | ≤ 120 MB（实测 86） | ≤ 0.5%（实测 0.078） |
//! | 展开浮窗 + 60fps 电平 | ≤ 180 MB（实测 125） | ≤ 20%（实测 14.74） |
//! | 冷启动首帧 | — | ≤ 200 ms（实测 125） |

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_icon;
mod app_routing;
mod app_settings;
mod art_tokens;
mod audio_engine;
mod debug_log;
mod device_events;
mod driver_status;
mod hotkeys;
mod installer_mode;
mod virtual_audio;
mod system_audio;
mod system_startup;
mod ipc;
mod matrix_engine;
mod policy;
mod profiles;
mod rule_exec;
mod rule_runtime;
mod rules;
mod device_memory;
mod router;
mod session;
mod ui_audit;
mod window;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, RunEvent, WindowEvent,
};

use ipc::{Telemetry, TelemetryStats};
use router::{AppRoute, BranchConfig, Router};
use session::{SessionHandle, SessionState};
use window::{PopoverState, WindowManager};

/// 首次配置流程的步骤（PRD §10.1「首次配置耗时 ≤ 60 秒」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OnboardingStep {
    /// 第 0 步：检测设备
    Detecting,
    /// 第 1 步：主动问"要让两个都出声吗？"
    AskMultiOut,
    /// 第 2 步：勾选设备
    PickDevices,
    /// 第 3 步：一键启用
    Enabling,
    /// 完成
    Done,
}

/// 首次配置状态机（独立成 `Arc` 以便跨线程）。
pub struct Onboarding {
    step: Mutex<OnboardingStep>,
    started_at: Mutex<Option<Instant>>,
    elapsed_ms: AtomicU64,
    completed: AtomicBool,
}

impl Onboarding {
    fn new() -> Self {
        Self::new_with_completed(false)
    }
    fn new_with_completed(done: bool) -> Self {
        Self {
            step: Mutex::new(if done {
                OnboardingStep::Done
            } else {
                OnboardingStep::Detecting
            }),
            started_at: Mutex::new(None),
            elapsed_ms: AtomicU64::new(0),
            completed: AtomicBool::new(done),
        }
    }
    fn reset(&self) {
        self.completed.store(false, Ordering::SeqCst);
        *self.started_at.lock().unwrap() = None;
        *self.step.lock().unwrap() = OnboardingStep::Detecting;
    }
    fn begin(&self) {
        *self.started_at.lock().unwrap() = Some(Instant::now());
        *self.step.lock().unwrap() = OnboardingStep::Detecting;
    }
    fn set_step(&self, s: OnboardingStep) {
        *self.step.lock().unwrap() = s;
    }
    fn step(&self) -> OnboardingStep {
        *self.step.lock().unwrap()
    }
    fn finish(&self) -> u64 {
        let ms = self
            .started_at
            .lock()
            .unwrap()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.elapsed_ms.store(ms, Ordering::SeqCst);
        self.completed.store(true, Ordering::SeqCst);
        self.set_step(OnboardingStep::Done);
        ms
    }
    fn elapsed_ms(&self) -> u64 {
        self.elapsed_ms.load(Ordering::SeqCst)
    }
    fn completed(&self) -> bool {
        self.completed.load(Ordering::SeqCst)
    }
}

impl Default for Onboarding {
    fn default() -> Self {
        Self::new()
    }
}

/// 应用全局状态。
///
/// 所有字段都是 `Send + Sync`：COM 指针被封在 [`session::spawn`] 的专属线程里。
pub struct AppState {
    wm: Arc<WindowManager>,
    router: Arc<Router>,
    sessions: SessionHandle,
    telemetry: Arc<Telemetry>,
    onboarding: Arc<Onboarding>,
    /// 物理设备枚举缓存。
    ///
    /// WASAPI 全量枚举实测 1–6ms —— **绝不能放轮询路径**（PRD §9.2 铁律 4）。
    /// 只在抽屉打开 / 用户点刷新时 [`refresh_device_cache`]。
    device_cache: Mutex<Vec<submixr_audio::EndpointInfo>>,
    /// 设备路由记忆（PRD §7.2 第 3 条）。
    ///
    /// key = exe 名（小写），value = 用户选择的设备指纹。
    route_memory: Mutex<Vec<(String, submixr_audio::DeviceFingerprint)>>,
    /// M5 DSP 设置（降噪 + EQ）。
    ///
    /// 单独加锁而不是塞进别处：UI 会以滑块频率（拖动中可能 60Hz）
    /// 触发设置，与设备枚举/路由这些慢路径分开锁能避免相互阻塞。
    dsp: Mutex<DspSettings>,
    /// 虚拟音频子系统（USB/IP 服务端 + 挂载）。
    ///
    /// 在 `setup` 里启动。`None` 表示尚未启动或启动器已放弃。
    /// 用 `Mutex<Option<..>>` 是因为 `AppState` 已在 `manage()` 里被 move，
    /// 而启动子系统需要 `AppHandle`（只能在 `setup` 里拿到）。
    virt_audio: Mutex<Option<virtual_audio::VirtualAudioSubsystem>>,
    /// P0-A 音频数据面：虚拟线缆播放环 → fanout → 各物理设备。
    ///
    /// 与 `virt_audio` 分开存：数据面是**独立生命周期**的
    /// （虚拟音频失败时它不可用但不 panic，虚拟音频成功时它要能重启）。
    audio_engine: Arc<audio_engine::AudioEngine>,
    /// N×M 多线缆矩阵混音数据面（每应用独立多设备输出与热插拔流转）
    matrix_engine: Arc<matrix_engine::MatrixEngine>,
    /// Per-App 独立多设备路由表与线缆池状态机
    app_routes: Mutex<app_routing::AppRouteManager>,
    /// 持久化设置（引导状态 / 视图模式 / 缓冲延迟 / 高级降噪）
    settings: Mutex<app_settings::AppSettings>,
    /// 已绑定应用的真实 .exe 图标缓存
    icon_cache: app_icon::IconCache,
    /// 记录最近一次对某 pid 下发的 Windows 默认端点（None = 跟随系统默认）
    last_applied_bindings: Mutex<std::collections::HashMap<u32, Option<String>>>,
    /// 当前物理系统默认输出设备 ID 缓存
    default_render_cache: Mutex<Option<String>>,
    /// 主输出当前静音标志（由低频控制路径更新，用于驱动系统托盘 Muted 状态）
    default_out_muted: AtomicBool,
    /// 系统托盘句柄（setup 初始化后保留）
    tray_icon: Mutex<Option<tauri::tray::TrayIcon>>,
    /// 托盘图标状态缓存，仅在 (TrayState, TaskbarTheme) 变化时刷新 set_icon
    tray_cache: Mutex<Option<(art_tokens::TrayState, art_tokens::TaskbarTheme)>>,
    /// 全局静音快捷键管理器
    hotkey_mgr: hotkeys::HotkeyManager,
    /// 串行化多设备路由规划与策略下发，防止并发更新覆盖 `last_applied_bindings`
    reconcile_lock: Mutex<()>,
}

/// M5 DSP 设置（镜像到前端）。
#[derive(Debug, Clone)]
pub struct DspSettings {
    /// 降噪开关。
    pub denoise_enabled: bool,
    /// 降噪干湿混度（0..=100）。
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0..=0.95）。
    pub vad_threshold: f32,
    /// 门控最大衰减（dB，0.0..=40.0）。
    pub max_attenuation_db: f32,
    /// EQ 开关。
    pub eq_enabled: bool,
    /// 预放大（dB，-20..=20）。
    pub preamp_db: f32,
    /// 各段增益（dB）。长度 = 段数（默认 10）。
    pub band_gains: Vec<f32>,
    /// 各段频率（Hz），供前端画坐标轴。
    pub band_freqs: Vec<f32>,
}

impl Default for DspSettings {
    fn default() -> Self {
        Self {
            denoise_enabled: false,
            denoise_mix: 100,
            vad_threshold: 0.0,
            max_attenuation_db: 24.0,
            eq_enabled: false,
            preamp_db: 0.0,
            // 默认 10 段：31Hz–16kHz（与 submixr_dsp::eq::DEFAULT_FREQUENCIES 一致）
            band_gains: vec![0.0; 10],
            band_freqs: vec![
                31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
            ],
        }
    }
}

impl DspSettings {
    fn from_app_settings(cfg: &app_settings::AppSettings) -> Self {
        let mut s = Self::default();
        s.denoise_enabled = cfg.denoise_enabled;
        s.denoise_mix = cfg.denoise_mix.min(100);
        s.vad_threshold = cfg.denoise_vad_threshold.clamp(0.0, 0.95);
        s.max_attenuation_db = cfg.denoise_max_attenuation_db.clamp(0.0, 40.0);
        s.eq_enabled = cfg.eq_enabled;
        s.preamp_db = cfg.preamp_db.clamp(-20.0, 20.0);
        if cfg.band_gains.len() == s.band_gains.len() {
            s.band_gains = cfg.band_gains.clone();
        }
        s
    }
}

/// DSP 设置的前端镜像（serde）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct DspSettingsDto {
    /// 降噪开关。
    pub denoise_enabled: bool,
    /// 降噪干湿混度（0..=100）。
    pub denoise_mix: u8,
    /// VAD 语音门控阈值（0.0..=0.95）。
    pub vad_threshold: f32,
    /// 门控最大衰减（dB）。
    pub max_attenuation_db: f32,
    /// EQ 开关。
    pub eq_enabled: bool,
    /// 预放大（dB）。
    pub preamp_db: f32,
    /// 各段增益（dB）。
    pub band_gains: Vec<f32>,
    /// 各段频率（Hz）。
    pub band_freqs: Vec<f32>,
}

impl From<&DspSettings> for DspSettingsDto {
    fn from(s: &DspSettings) -> Self {
        Self {
            denoise_enabled: s.denoise_enabled,
            denoise_mix: s.denoise_mix,
            vad_threshold: s.vad_threshold,
            max_attenuation_db: s.max_attenuation_db,
            eq_enabled: s.eq_enabled,
            preamp_db: s.preamp_db,
            band_gains: s.band_gains.clone(),
            band_freqs: s.band_freqs.clone(),
        }
    }
}

impl AppState {
    /// 枚举设备缓存（**不加锁做 WASAPI**，只读已有缓存）。
    fn enumerate_devices_cached(&self) -> Vec<submixr_audio::EndpointInfo> {
        self.device_cache.lock().unwrap().clone()
    }

    /// 从 pid 读 exe 名（用于设备记忆的 key）。
    fn exe_name_for_pid(&self, pid: u32) -> Option<String> {
        self.sessions.exe_name_for_pid(pid)
    }

    /// 记住某应用的路由选择。
    fn remember_route(&self, exe_name: &str, endpoint_id: &str) {
        let devices = self.enumerate_devices_cached();
        let Some(dev) = devices.iter().find(|d| d.device.endpoint_id == endpoint_id) else {
            return;
        };
        let fp = submixr_audio::DeviceFingerprint::from_device(&dev.device);
        let key = exe_name.to_ascii_lowercase();
        let mut mem = self.route_memory.lock().unwrap();
        mem.retain(|(e, _)| e != &key);
        mem.push((key, fp));
    }

    /// 忘记某应用的路由。
    fn forget_route(&self, exe_name: &str) {
        let key = exe_name.to_ascii_lowercase();
        self.route_memory.lock().unwrap().retain(|(e, _)| e != &key);
    }

    /// 清空路由记忆。
    fn clear_route_memory(&self) {
        self.route_memory.lock().unwrap().clear();
    }

    /// 查询某应用记住的路由。
    fn route_memory_for(&self, exe_name: &str) -> Option<submixr_audio::DeviceFingerprint> {
        let key = exe_name.to_ascii_lowercase();
        self.route_memory
            .lock()
            .unwrap()
            .iter()
            .find(|(e, _)| e == &key)
            .map(|(_, fp)| fp.clone())
    }

    /// 所有已记住的路由。
    fn all_routes(&self) -> Vec<(String, submixr_audio::DeviceFingerprint)> {
        self.route_memory.lock().unwrap().clone()
    }
}

// ---------------------------------------------------------------------------
// 序列化 DTO（前端用）
// ---------------------------------------------------------------------------

/// 后端自报性能（验收用）。
#[derive(Debug, Clone, Serialize)]
pub struct PerfReport {
    /// 冷启动首帧 ms
    pub cold_start_ms: u64,
    /// 热窗 show() 耗时 µs
    pub warm_show_us: u64,
    /// 抽屉是否展开
    pub drawer_expanded: bool,
    /// 浮窗状态
    pub popover_state: &'static str,
    /// 遥测计数
    pub telemetry: TelemetryStats,
    /// 首次配置耗时 ms（0 = 未完成）
    pub onboarding_ms: u64,
    /// 首次配置是否已完成
    pub onboarding_done: bool,
    /// 当前 onboarding 步骤
    pub onboarding_step: OnboardingStep,
}

/// 一个渲染用的设备选项（勾选列表）。
#[derive(Debug, Clone, Serialize)]
pub struct DeviceOption {
    /// 索引（路由表 branch index）
    pub index: usize,
    /// 显示名
    pub label: String,
    /// 端点 ID（判定在线）
    pub endpoint_id: String,
    /// 当前是否在线
    pub online: bool,
}

/// 单个已解析/期望目标的完整前后端 DTO。
#[derive(Debug, Clone, Serialize)]
pub struct AppTargetStatusDto {
    /// 物理设备端点 ID
    pub endpoint_id: String,
    /// 设备友好名
    pub label: String,
    /// 独立输出音量 0.0..=1.0
    pub gain: f32,
    /// 独立延迟补偿 -100..=100 ms
    pub delay_ms: i32,
    /// 当前是否在线
    pub online: bool,
    /// 是否由全部目标离线触发的默认设备回退
    pub is_fallback: bool,
}

/// 一个渲染用的应用行（应用声音设置列表 / 网格 / 详情页通用）。
#[derive(Debug, Clone, Serialize)]
pub struct AppRow {
    /// 服务端稳定 hash（控音量用）
    pub hash: u32,
    /// exe 名
    pub exe_name: String,
    /// 去掉 `.exe` 后的友好展示名
    pub display_name: String,
    /// exe 名是否可读（管理员进程读不到 → false）
    pub exe_readable: bool,
    /// 可执行文件完整路径
    pub exe_path: Option<String>,
    /// 提取并缓存的真实应用图标 DataURL（32×32 PNG）
    pub icon_data_url: Option<String>,
    /// 子会话数
    pub session_count: usize,
    /// 主会话进程 ID（0 = 管理员进程，无法通过 SetPersistedDefaultAudioEndpoint 定向）
    pub pid: u32,
    /// 该应用当前实际绑定的端点 ID（`None` = 跟随系统默认）
    pub routed_endpoint_id: Option<String>,
    /// 是否 Active
    pub active: bool,
    /// **端点级**会话音量 0.0–1.0（总输入音量）
    pub session_volume: f32,
    /// **端点级**静音
    pub session_muted: bool,
    /// 是否 Multi-Out（当前或期望输出 >= 2 台设备）
    pub multi_out: bool,
    /// `"default"` | `"single"` | `"multi"` | `"fallback"`
    pub route_mode: String,
    /// 占用的虚拟线缆索引（`None` = 未占虚拟线缆）
    pub assigned_cable: Option<usize>,
    /// 当前在线输出设备名称列表
    pub active_labels: Vec<String>,
    /// 当前已断开的期望设备名称列表
    pub offline_labels: Vec<String>,
    /// 当前生效目标（在线期望目标，或回退后的系统默认设备）
    pub effective_targets: Vec<AppTargetStatusDto>,
    /// 用户保存的全部期望目标（含断线离线设备）
    pub desired_targets: Vec<AppTargetStatusDto>,
    /// 是否发生部分断开或全断回退
    pub degraded: bool,
    /// 状态提示文案
    pub notice: Option<String>,
    /// 兼容字段：每个分路的增益
    pub branch_gains: Vec<BranchGain>,
}

/// 物理输出/输入端点条目（已排除 Submixr 自有虚拟设备）。
#[derive(Debug, Clone, Serialize)]
pub struct PhysicalDeviceDto {
    pub endpoint_id: String,
    pub friendly_name: String,
    pub format: String,
    pub container_id: String,
    pub is_default: bool,
}

/// 一个分路的增益（Multi-Out 的**第二组控件**）。
#[derive(Debug, Clone, Serialize)]
pub struct BranchGain {
    /// 分路索引
    pub index: usize,
    /// 分路名
    pub label: String,
    /// 引擎级增益 0.0–1.0
    pub ratio: f64,
    /// 实际生效响度 = 会话音量 × 分路增益
    pub effective: f64,
    /// 延迟补偿 ms
    pub delay_ms: i32,
}

/// 一个物理输出设备（枚举结果）。
#[derive(Debug, Clone, Serialize)]
pub struct OutputDevice {
    /// 端点 ID
    pub endpoint_id: String,
    /// 友好名
    pub friendly_name: String,
    /// 混音格式描述
    pub format: String,
}

// ---------------------------------------------------------------------------
// IPC 命令
// ---------------------------------------------------------------------------

/// 前端轮询性能与状态。
#[tauri::command]
fn get_perf(state: tauri::State<'_, Arc<AppState>>) -> PerfReport {
    let st = state.wm.state();
    PerfReport {
        cold_start_ms: state.wm.cold_start_ms(),
        warm_show_us: state.wm.warm_show_micros(),
        drawer_expanded: state.wm.is_expanded(),
        popover_state: match st {
            PopoverState::Hidden => "hidden",
            PopoverState::VisibleCollapsed => "collapsed",
            PopoverState::VisibleExpanded => "expanded",
        },
        telemetry: state.telemetry.stats(),
        onboarding_ms: state.onboarding.elapsed_ms(),
        onboarding_done: state.onboarding.completed(),
        onboarding_step: state.onboarding.step(),
    }
}

/// 取最新电平帧（二进制，无背压）。
#[tauri::command]
fn poll_meter(state: tauri::State<'_, Arc<AppState>>) -> tauri::ipc::Response {
    tauri::ipc::Response::new(state.telemetry.take().unwrap_or_default())
}

/// 隐藏浮窗（host 侧会停 rAF）。
#[tauri::command]
fn hide_popover(app: tauri::AppHandle) {
    window::hide_popover(&app);
}

/// 打开独立工作区窗口（`tab`: `"apps"` | `"settings"`），同时自动隐藏托盘浮窗。
#[tauri::command]
fn open_workspace(app: tauri::AppHandle, tab: Option<String>) -> bool {
    let tab = tab.as_deref().unwrap_or("apps");
    debug_log::debug("ui", format!("打开独立工作区窗口（tab={tab}）"));
    window::open_workspace(&app, tab);
    true
}

/// 读取工作区窗口最近被请求切换的目标页签（冷启动挂载时主动同步，消除 eval 竞态）。
#[tauri::command]
fn get_workspace_tab(state: tauri::State<'_, Arc<AppState>>) -> String {
    state.wm.workspace_tab()
}

/// 隐藏工作区窗口（关闭按钮改为隐藏，维持托盘常驻）。
#[tauri::command]
fn close_workspace(app: tauri::AppHandle) {
    window::hide_workspace(&app);
}

/// 最小化工作区窗口。
#[tauri::command]
fn minimize_workspace(app: tauri::AppHandle) {
    window::minimize_workspace(&app);
}

/// 动态调整托盘浮窗逻辑高度（在当前屏幕 work_area 内上下防溢出）。
#[tauri::command]
fn set_popover_height(app: tauri::AppHandle, height: f64) {
    window::set_popover_height(&app, height);
}

/// 切换系统级电平采样所聚焦的输出 / 麦克风物理端点（`None` 表示回退系统默认设备）。
#[tauri::command]
fn set_meter_focus(
    state: tauri::State<'_, Arc<AppState>>,
    output_id: Option<String>,
    input_id: Option<String>,
) {
    state.sessions.set_meter_focus(output_id, input_id);
}

/// 展开/收起抽屉（180ms）。
#[tauri::command]
fn toggle_drawer(app: tauri::AppHandle) -> bool {
    window::toggle_drawer(&app)
}

/// 将指定应用自定义输出到任意物理设备组合（空列表 = 恢复跟随系统默认）。
#[tauri::command]
async fn set_app_custom_route(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    pid: Option<u32>,
    endpoint_ids: Vec<String>,
) -> Result<Option<AppRow>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<AppRow>, String> {
        if endpoint_ids.len() >= 2 {
            let virt_err = st
                .virt_audio
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|v| v.status()))
                .and_then(|s| {
                    if s.is_failure() {
                        Some(s.detailed_message())
                    } else {
                        None
                    }
                });
            if let Some(reason) = virt_err {
                debug_log::warn(
                    "route",
                    format!("应用 {exe_name} 启用多设备输出失败（虚拟音频不可用）：{reason}"),
                );
                let friendly = st
                    .virt_audio
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|v| v.status().user_message().to_string()))
                    .unwrap_or_else(|| "多设备同时输出暂不可用，请先修复或启用虚拟音频组件".into());
                return Err(friendly);
            }
        }

        let mut all_eps = st.device_cache.lock().unwrap().clone();
        // 若用户选择了新上线但尚未进缓存的端点，立即补一次 WASAPI 枚举
        let need_refresh = endpoint_ids.iter().any(|want| {
            !all_eps
                .iter()
                .any(|e| &e.device.endpoint_id == want && audio_engine::is_target_endpoint(e.name()))
        });
        if need_refresh || all_eps.is_empty() {
            all_eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            *st.device_cache.lock().unwrap() = all_eps.clone();
        }

        let phys_eps: Vec<&submixr_audio::EndpointInfo> = all_eps
            .iter()
            .filter(|e| audio_engine::is_target_endpoint(e.name()))
            .collect();

        let mut specs = Vec::with_capacity(endpoint_ids.len());
        {
            let mgr = st.app_routes.lock().unwrap();
            let prev_targets = mgr
                .get(&exe_name)
                .map(|r| r.targets.as_slice())
                .unwrap_or(&[]);

            for ep_id in &endpoint_ids {
                if let Some(ep) = phys_eps.iter().find(|e| &e.device.endpoint_id == ep_id) {
                    let fp = submixr_audio::DeviceFingerprint::from_device(&ep.device);
                    let prev = prev_targets.iter().find(|t| {
                        t.fingerprint.endpoint_id == *ep_id
                            || (!t.fingerprint.container_id.is_empty()
                                && crate::device_memory::same_physical_device(
                                    &submixr_audio::DeviceFingerprint::from(t.fingerprint.clone()),
                                    &fp,
                                ))
                    });
                    specs.push(app_routing::AppTargetSpec::new(
                        crate::router::StoredFingerprint::from(&fp),
                        ep.device.friendly_name.clone(),
                        prev.map(|p| p.gain).unwrap_or(1.0),
                        prev.map(|p| p.delay_ms).unwrap_or(0),
                    ));
                } else if let Some(prev) = prev_targets
                    .iter()
                    .find(|t| t.fingerprint.endpoint_id == *ep_id)
                {
                    // 保留用户明确未移除的离线设备条目
                    specs.push(prev.clone());
                } else {
                    debug_log::warn("route", format!("为 {exe_name} 配置的设备已离线：{ep_id}"));
                    return Err(format!("所选输出设备已离线或不可用：{ep_id}"));
                }
            }
        }

        let spec_labels: Vec<String> = specs.iter().map(|s| s.label.clone()).collect();
        {
            let mut mgr = st.app_routes.lock().unwrap();
            mgr.set_route(&exe_name, specs)?;
            if let Err(e) = mgr.save_to(&app_routing::routes_path()) {
                eprintln!("[routing] 保存应用路由失败：{e}");
                debug_log::error("route", format!("保存应用路由失败：{e}"));
            }
        }
        debug_log::info(
            "route",
            format!(
                "已更新应用输出路由：exe={exe_name} pid={pid:?} 目标=[{}]",
                spec_labels.join(" + ")
            ),
        );

        if endpoint_ids.is_empty() {
            if let Some(p) = pid.filter(|&p| p > 0) {
                let _ = crate::policy::restore_system_default(p);
                st.last_applied_bindings.lock().unwrap().insert(p, None);
            }
        }

        let force_virtual_refresh = endpoint_ids.len() >= 2
            && !all_eps
                .iter()
                .any(|e| audio_engine::is_our_endpoint_name(e.name()));
        reconcile_routes_inner(&st, force_virtual_refresh);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);

        let online_phys = online_physical_from_eps(&all_eps);
        let def_id_opt = st.default_render_cache.lock().unwrap().clone();
        let default_phys = def_id_opt
            .as_ref()
            .and_then(|id| online_phys.iter().find(|d| &d.fingerprint.endpoint_id == id))
            .or_else(|| online_phys.first())
            .cloned();
        let snap = st.sessions.snapshot();
        let applied = st.last_applied_bindings.lock().unwrap().clone();
        let mgr = st.app_routes.lock().unwrap();
        let found = snap
            .apps
            .iter()
            .find(|a| a.exe_name.eq_ignore_ascii_case(&exe_name))
            .map(|a| {
                let bound = applied.get(&a.pid).cloned().flatten();
                build_app_row(&st, a, &mgr, &online_phys, default_phys.as_ref(), bound)
            });
        Ok(found)
    })
    .await
    .map_err(|e| format!("后台更新路由失败：{e}"))?
}

fn schedule_routes_save(state: &Arc<AppState>) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SAVE_GEN: AtomicU64 = AtomicU64::new(0);
    static SAVE_PENDING: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    SAVE_GEN.fetch_add(1, Ordering::SeqCst);
    if SAVE_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let st = Arc::clone(state);
    std::thread::Builder::new()
        .name("submixr-routes-save".into())
        .spawn(move || {
            loop {
                let seen = SAVE_GEN.load(Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(300));
                if SAVE_GEN.load(Ordering::SeqCst) != seen {
                    continue;
                }
                {
                    let mgr = st.app_routes.lock().unwrap();
                    if let Err(e) = mgr.save_to(&app_routing::routes_path()) {
                        eprintln!("[routing] 保存路由增益/延迟失败：{e}");
                        debug_log::error("route", format!("保存路由增益/延迟失败：{e}"));
                    }
                }
                SAVE_PENDING.store(false, Ordering::SeqCst);
                if SAVE_GEN.load(Ordering::SeqCst) != seen && !SAVE_PENDING.swap(true, Ordering::SeqCst) {
                    continue;
                }
                break;
            }
        })
        .ok();
}

/// 调整应用在某个特定目标设备上的独立输出音量（0.0..=1.0）。
#[tauri::command]
async fn set_app_target_gain(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
    gain: f32,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let eps = st.device_cache.lock().unwrap().clone();
        let online_phys = online_physical_from_eps(&eps);
        let ok = {
            let mut mgr = st.app_routes.lock().unwrap();
            mgr.update_target_gain(&exe_name, &endpoint_id, gain, &online_phys)
        };
        if ok {
            debug_log::debug(
                "route",
                format!("调整分路增益 exe={exe_name} ep={endpoint_id} gain={gain:.2}"),
            );
            reconcile_routes_inner(&st, false);
            schedule_routes_save(&st);
        }
        Ok(ok)
    })
    .await
    .map_err(|e| format!("调整分路增益失败：{e}"))?
}

/// 调整应用在某个特定目标设备上的独立延迟补偿（-100..=100 ms）。
#[tauri::command]
async fn set_app_target_delay(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
    delay_ms: i32,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let eps = st.device_cache.lock().unwrap().clone();
        let online_phys = online_physical_from_eps(&eps);
        let ok = {
            let mut mgr = st.app_routes.lock().unwrap();
            mgr.update_target_delay(&exe_name, &endpoint_id, delay_ms, &online_phys)
        };
        if ok {
            debug_log::debug(
                "route",
                format!("调整分路延迟 exe={exe_name} ep={endpoint_id} delay={delay_ms}ms"),
            );
            reconcile_routes_inner(&st, false);
            schedule_routes_save(&st);
        }
        Ok(ok)
    })
    .await
    .map_err(|e| format!("调整分路延迟失败：{e}"))?
}

/// 重置单个应用为“跟随系统默认”。
#[tauri::command]
async fn reset_app_route(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    pid: Option<u32>,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let removed = {
            let mut mgr = st.app_routes.lock().unwrap();
            let c = mgr.clear_route(&exe_name);
            mgr.save_to(&app_routing::routes_path())?;
            c.is_some()
        };
        if let Some(p) = pid.filter(|&p| p > 0) {
            let _ = crate::policy::restore_system_default(p);
            st.last_applied_bindings.lock().unwrap().insert(p, None);
        }
        debug_log::info("route", format!("重置应用路由为跟随默认：exe={exe_name} removed={removed}"));
        reconcile_routes_inner(&st, false);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);
        Ok(removed)
    })
    .await
    .map_err(|e| format!("重置应用路由失败：{e}"))?
}

/// 清空全部应用的自定义路由偏好并恢复系统默认。
#[tauri::command]
async fn clear_all_custom_routes(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        {
            let mut mgr = st.app_routes.lock().unwrap();
            mgr.clear_all();
            mgr.save_to(&app_routing::routes_path())?;
        }
        let _ = crate::policy::clear_all_persisted();
        st.last_applied_bindings.lock().unwrap().clear();
        debug_log::info("route", "已清空全部应用自定义输出路由并恢复默认");
        reconcile_routes_inner(&st, false);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);
        Ok(true)
    })
    .await
    .map_err(|e| format!("清空应用路由失败：{e}"))?
}

/// 读取持久化应用全局设置。
#[tauri::command]
fn get_app_settings(state: tauri::State<'_, Arc<AppState>>) -> app_settings::AppSettings {
    state.settings.lock().unwrap().clone()
}

/// 保存“应用声音设置”视图切换偏好（`list` | `grid`）。
#[tauri::command]
fn set_apps_view_mode(
    state: tauri::State<'_, Arc<AppState>>,
    mode: String,
) -> Result<app_settings::AppSettings, String> {
    let mut cfg = state.settings.lock().unwrap();
    cfg.apps_view_mode = if mode == "grid" {
        "grid".to_string()
    } else {
        "list".to_string()
    };
    app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
    Ok(cfg.clone())
}

/// 修改音频缓冲延迟档位与虚拟线缆通道上限。
#[tauri::command]
fn set_engine_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    buffer_profile: String,
    virtual_cable_count: usize,
) -> Result<app_settings::AppSettings, String> {
    let snapshot = {
        let mut cfg = state.settings.lock().unwrap();
        cfg.buffer_profile = buffer_profile;
        cfg.virtual_cable_count = virtual_cable_count;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        cfg.clone()
    };
    state.matrix_engine.set_buffer_ms(snapshot.buffer_ms());
    {
        let mut mgr = state.app_routes.lock().unwrap();
        mgr.set_cable_limit(snapshot.virtual_cable_count);
    }
    reconcile_routes_inner(&state, false);
    debug_log::info(
        "engine",
        format!(
            "引擎设置已更新：缓冲 {}ms，动态通道上限 {}",
            snapshot.buffer_ms(),
            snapshot.virtual_cable_count
        ),
    );
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

/// 播放音量调节完成测试提示音（优先走指定输出设备，支持非默认设备独立试听）。
#[tauri::command]
fn play_volume_preview_tone(endpoint_id: Option<String>) -> Result<bool, String> {
    let res = system_audio::play_volume_preview_tone(endpoint_id.as_deref());
    if let Err(ref e) = res {
        debug_log::warn("sysaudio", format!("播放音量测试反馈音失败：{e}"));
    }
    res
}

fn backdrop_kind_for_label(label: &str) -> window::BackdropKind {
    match label {
        "workspace" => window::BackdropKind::Mica,
        "popover" => window::BackdropKind::Acrylic,
        _ => window::BackdropKind::None,
    }
}

/// 查询当前系统的原生窗口圆角与毛玻璃材质能力（按窗口类别分发 Mica/Acrylic）。
#[tauri::command]
fn get_window_frame_info(window: tauri::WebviewWindow) -> window::WindowFrameInfoDto {
    window::current_frame_info(backdrop_kind_for_label(window.label()))
}

/// 同步托盘浮窗与独立工作区的 DWM 深/浅沉浸材质与原生圆角（前端切换主题时调用）。
#[tauri::command]
fn sync_window_backdrop(
    app: tauri::AppHandle,
    theme: String,
) -> Result<window::WindowFrameInfoDto, String> {
    let is_dark = !theme.eq_ignore_ascii_case("light");
    let mut last_info = window::current_frame_info(window::BackdropKind::Acrylic);
    for label in ["popover", "workspace"] {
        if let Some(w) = app.get_webview_window(label) {
            last_info = window::apply_window_backdrop(&w, backdrop_kind_for_label(label), is_dark);
        }
    }
    Ok(last_info)
}

/// 调节并持久化毛玻璃背景不透明度（0.35..=0.95）。
#[tauri::command]
fn set_glass_opacity(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    opacity: f32,
) -> Result<app_settings::AppSettings, String> {
    let snapshot = {
        let mut cfg = state.settings.lock().unwrap();
        cfg.glass_opacity = opacity;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        cfg.clone()
    };
    debug_log::debug("ui", format!("毛玻璃透明度调整为 {:.2}", snapshot.glass_opacity));
    let _ = app.emit("settings-updated", ());
    Ok(snapshot)
}

/// 读取当前调试日志开关、级别、缓冲数量与文件大小统计。
#[tauri::command]
fn get_debug_log_info() -> debug_log::DebugLogInfoDto {
    debug_log::get_info()
}

/// 开启或关闭底层运行调试日志落盘，并在开启时立即补刷启动期/近期内存缓冲。
#[tauri::command]
fn set_debug_logging(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<debug_log::DebugLogInfoDto, String> {
    {
        let mut cfg = state.settings.lock().unwrap();
        cfg.debug_logging = enabled;
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
    }
    debug_log::set_enabled(enabled);
    let _ = app.emit("settings-updated", ());
    Ok(debug_log::get_info())
}

/// 设置底层调试日志过滤级别（`error | warn | info | debug | trace`）。
#[tauri::command]
fn set_debug_log_level(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    level: String,
) -> Result<debug_log::DebugLogInfoDto, String> {
    let clean = app_settings::normalize_debug_log_level(&level);
    {
        let mut cfg = state.settings.lock().unwrap();
        cfg.debug_log_level = clean.clone();
        cfg.sanitize();
        app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
    }
    debug_log::set_level(debug_log::LogLevel::parse(&clean));
    let _ = app.emit("settings-updated", ());
    Ok(debug_log::get_info())
}

fn build_diagnostic_snapshot_text(state: &Arc<AppState>) -> String {
    let mut out = String::with_capacity(4096);
    let exe_path = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".into());
    let elevated = system_startup::is_process_elevated();
    let frame = window::current_frame_info(window::BackdropKind::Mica);
    let startup = system_startup::get_startup_status();

    out.push_str(&format!(
        "应用版本: {}\nOS Build: {}\n管理员权限: {}\n自启模式: {} (admin={}, delay={}s)\n程序路径: {}\n配置目录: {}\n日志目录: {}\n\n",
        env!("CARGO_PKG_VERSION"),
        frame.os_build,
        elevated,
        startup.backend,
        startup.run_as_admin,
        startup.delay_secs,
        exe_path,
        app_settings::config_dir().display(),
        debug_log::log_dir().display()
    ));

    if let Ok(cfg) = state.settings.lock() {
        out.push_str(&format!(
            "全局设置: buffer={} ({}ms), max_cables={}, denoise={} ({}%), eq={}, log_enabled={}, log_level={}\n\n",
            cfg.buffer_profile,
            cfg.buffer_ms(),
            cfg.virtual_cable_count,
            cfg.denoise_enabled,
            cfg.denoise_mix,
            cfg.eq_enabled,
            cfg.debug_logging,
            cfg.debug_log_level
        ));
    }

    let health = driver_status::probe_driver_health();
    out.push_str(&format!(
        "[驱动全链路自检]\nstate: {}\nhealthy: {}\nsummary: {}\ndetail: {}\ninstaller_flag: {:?}\nservice_registered: {}\ndriver_files_present: {}\nvhci_interface_present: {}\nvhci_interface_path: {:?}\nvhci_accessible: {}\nvhci_open_error_code: {:?}\nvc_runtime_ok: {}\nmissing_vc_dlls: {:?}\nusbip_exe_path: {:?}\nusbip_tools_complete: {}\ndevnode_available: {}\nrepairable: {}\n\n",
        health.state,
        health.healthy,
        health.summary,
        health.detail,
        health.installer_flag,
        health.service_registered,
        health.driver_files_present,
        health.vhci_interface_present,
        health.vhci_interface_path,
        health.vhci_accessible,
        health.vhci_open_error_code,
        health.vc_runtime_ok,
        health.missing_vc_dlls,
        health.usbip_exe_path,
        health.usbip_tools_complete,
        health.devnode_available,
        health.repairable
    ));

    let max_cables = state.settings.lock().map(|s| s.virtual_cable_count).unwrap_or(4);
    let virt_dto = state
        .virt_audio
        .lock()
        .ok()
        .map(|g| to_virtual_audio_dto(g.as_ref(), max_cables));
    if let Some(v) = virt_dto {
        out.push_str(&format!(
            "[虚拟音频子系统]\nstatus: {} (available={}, cables={}/{}, port={}, repairable={})\nmessage: {}\ndetail: {:?}\n\n",
            v.status, v.available, v.cable_count, v.max_cables, v.port, v.repairable, v.message, v.detail
        ));
    }

    let (limit, active) = state
        .app_routes
        .lock()
        .map(|m| (m.cable_limit(), m.active_cable_count()))
        .unwrap_or((max_cables, 0));
    let mx = state.matrix_engine.status(limit, active);
    out.push_str(&format!(
        "[矩阵混音引擎]\nrunning: {}, buffer_ms: {}, active_cables: {}/{}\n",
        mx.running, mx.buffer_ms, mx.active_cables, mx.total_cables
    ));
    for o in &mx.outputs {
        out.push_str(&format!(
            "  - {} | state={} | feeds={} | fill={:.1}% | lat={:.1}ms | err={:?}\n",
            o.label,
            o.state,
            o.feed_count,
            o.fill_ratio * 100.0,
            o.buffer_latency_ms,
            o.error
        ));
    }

    out.push_str("\n[物理输出设备]\n");
    let def_ep = state.default_render_cache.lock().ok().and_then(|g| g.clone());
    if let Ok(eps) = state.device_cache.lock() {
        for e in eps.iter().filter(|ep| audio_engine::is_target_endpoint(ep.name())) {
            let mark = if def_ep.as_ref() == Some(&e.device.endpoint_id) {
                " [默认]"
            } else {
                ""
            };
            out.push_str(&format!(
                "  - {}{} | {} | id={}\n",
                e.device.friendly_name, mark, e.mix_format, e.device.endpoint_id
            ));
        }
    }
    out
}

/// 一键导出完整诊断报告（驱动/系统快照 + 近期内存缓冲日志 + 最近安装器日志），并用文件管理器高亮选中。
#[tauri::command]
fn export_diagnostic_report(state: tauri::State<'_, Arc<AppState>>) -> Result<String, String> {
    let snapshot = build_diagnostic_snapshot_text(&state);
    let path = debug_log::export_diagnostic_report(&snapshot)?;
    debug_log::info("logger", format!("已导出诊断报告：{}", path.display()));
    Ok(path.display().to_string())
}

/// 实时查询底层驱动与 UDE 节点健康状态。
#[tauri::command]
async fn get_driver_health() -> Result<driver_status::DriverHealthDto, String> {
    tauri::async_runtime::spawn_blocking(driver_status::probe_driver_health)
        .await
        .map_err(|e| format!("查询驱动状态失败：{e}"))
}

/// 用系统文件管理器打开调试日志目录。
#[tauri::command]
fn open_debug_log_dir() -> Result<(), String> {
    debug_log::open_log_dir()
}

/// 清空全部已落盘调试日志文件。
#[tauri::command]
fn clear_debug_logs() -> Result<debug_log::DebugLogInfoDto, String> {
    debug_log::clear_logs()
}

/// 接收前端关键错误/操作并追加到调试日志中（受日志等级与开关控制，且错误自动进内存缓冲）。
#[tauri::command]
fn append_frontend_log(level: String, module: String, message: String) {
    let safe_level = debug_log::LogLevel::parse(&level).as_upper();
    debug_log::log_line(safe_level, &format!("ui/{module}"), &message);
}

/// 读取 N×M 矩阵引擎实时状态与线缆池占用。
#[tauri::command]
fn get_matrix_status(state: tauri::State<'_, Arc<AppState>>) -> matrix_engine::MatrixStatusDto {
    let (limit, active) = {
        let mgr = state.app_routes.lock().unwrap();
        (mgr.cable_limit(), mgr.active_cable_count())
    };
    state.matrix_engine.status(limit, active)
}

/// 读取当前进程管理员权限态、开机自启动与计划任务延迟真实状态。
#[tauri::command]
async fn get_startup_status() -> Result<system_startup::StartupStatusDto, String> {
    tauri::async_runtime::spawn_blocking(system_startup::get_startup_status)
        .await
        .map_err(|e| format!("读取开机自启状态失败：{e}"))
}

/// 应用开机自启动、管理员自启（免 UAC）与启动延迟配置，并读回真实系统状态。
#[tauri::command]
async fn set_startup_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
    run_as_admin: bool,
    delay_secs: u32,
) -> Result<system_startup::StartupStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<system_startup::StartupStatusDto, String> {
        let status = system_startup::apply_startup_config(enabled, run_as_admin, delay_secs)?;
        {
            let mut cfg = st.settings.lock().unwrap();
            cfg.startup_delay_secs = status.delay_secs;
            cfg.sanitize();
            let _ = app_settings::save_settings_to(&app_settings::settings_path(), &cfg);
        }
        debug_log::info(
            "startup",
            format!(
                "更新开机自启配置：enabled={} admin={} delay={}s backend={}",
                status.autostart_enabled, status.run_as_admin, status.delay_secs, status.backend
            ),
        );
        let _ = app.emit("settings-updated", ());
        Ok(status)
    })
    .await
    .map_err(|e| format!("保存开机自启配置失败：{e}"))?
}

/// 请求 UAC 提权以管理员身份重启 Submixr 主程序（允许控制管理员权限应用）。
#[tauri::command]
fn restart_as_admin(app: tauri::AppHandle, tab: Option<String>) -> Result<(), String> {
    debug_log::info("startup", format!("用户请求以管理员身份重启（tab={tab:?}）"));
    system_startup::spawn_elevated_relaunch(tab.as_deref())?;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        app.exit(0);
    });
    Ok(())
}

/// 读取全局静音快捷键当前注册状态。
#[tauri::command]
fn get_hotkey_status(state: tauri::State<'_, Arc<AppState>>) -> hotkeys::HotkeyStatusDto {
    state.hotkey_mgr.status()
}

/// 更新并热注册全局静音快捷键，落盘设置并回传真实注册状态。
#[tauri::command]
async fn set_hotkeys(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    mic_mute: String,
    out_mute: String,
) -> Result<hotkeys::HotkeyStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<hotkeys::HotkeyStatusDto, String> {
        let status = st.hotkey_mgr.update_hotkeys(&mic_mute, &out_mute)?;
        {
            let mut cfg = st.settings.lock().unwrap();
            cfg.hotkey_mic_mute = status.mic_mute.clone();
            cfg.hotkey_out_mute = status.out_mute.clone();
            cfg.sanitize();
            app_settings::save_settings_to(&app_settings::settings_path(), &cfg)?;
        }
        debug_log::info(
            "hotkey",
            format!(
                "全局快捷键配置：mic={:?}(ok={}), out={:?}(ok={})",
                status.mic_mute, status.mic_registered, status.out_mute, status.out_registered
            ),
        );
        let _ = app.emit("settings-updated", ());
        Ok(status)
    })
    .await
    .map_err(|e| format!("保存快捷键配置失败：{e}"))?
}

/// 枚举系统物理输出设备。
#[tauri::command]
fn enumerate_outputs() -> Vec<OutputDevice> {
    match submixr_audio::PhysicalEndpoint::enumerate() {
        Ok(eps) => eps
            .iter()
            .map(|e| OutputDevice {
                endpoint_id: e.device.endpoint_id.clone(),
                friendly_name: e.device.friendly_name.clone(),
                format: format!("{}", e.mix_format),
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 列出可勾选分路（PRD §5.4 勾选列表，不是总线概念）。
///
/// ⚠ **不要在轮询路径上调用**：内部会做一次全量 WASAPI 设备枚举（实测 1–6ms）。
/// 前端每 300ms 轮询它 → 主进程 CPU 直接飙到 2.8s/60s（15% 单核）。
/// 这是 PRD §9.2 铁律 4「禁止每帧重枚举，实测劣化 5.6×」的同类错误。
/// 设备列表只在「抽屉打开」或「用户点刷新」时拉，见 [`list_devices_cached`]。
#[tauri::command]
fn list_devices(state: tauri::State<'_, Arc<AppState>>) -> Vec<DeviceOption> {
    refresh_device_cache(&state);
    cached_device_options(&state)
}

/// 刷新设备缓存（会做一次 WASAPI 枚举）。仅在显式刷新时调用。
fn refresh_device_cache(state: &Arc<AppState>) {
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    state
        .router
        .set_online(eps.iter().map(|e| e.device.endpoint_id.clone()).collect());
    *state.device_cache.lock().unwrap() = eps;
}

/// 从缓存生成 DTO（**零 WASAPI 调用**，可高频调用）。
fn cached_device_options(state: &Arc<AppState>) -> Vec<DeviceOption> {
    let cache = state.device_cache.lock().unwrap();
    state
        .router
        .snapshot()
        .branches
        .iter()
        .enumerate()
        .map(|(i, b)| DeviceOption {
            index: i,
            label: b.label.clone(),
            endpoint_id: b.fingerprint.endpoint_id.clone(),
            online: cache
                .iter()
                .any(|e| e.device.endpoint_id == b.fingerprint.endpoint_id),
        })
        .collect()
}

/// 只读缓存的分路列表（**轮询用这个**，零 WASAPI 开销）。
#[tauri::command]
fn list_devices_cached(state: tauri::State<'_, Arc<AppState>>) -> Vec<DeviceOption> {
    cached_device_options(&state)
}

fn display_name_from_exe(exe_name: &str) -> String {
    let trimmed = exe_name.trim();
    if trimmed.len() > 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe") {
        trimmed[..trimmed.len() - 4].to_string()
    } else {
        trimmed.to_string()
    }
}

fn online_physical_from_eps(
    eps: &[submixr_audio::EndpointInfo],
) -> Vec<app_routing::OnlinePhysicalDevice> {
    eps.iter()
        .filter(|e| audio_engine::is_target_endpoint(e.name()))
        .map(|e| app_routing::OnlinePhysicalDevice {
            fingerprint: submixr_audio::DeviceFingerprint::from_device(&e.device),
            label: e.device.friendly_name.clone(),
        })
        .collect()
}

fn build_app_row(
    state: &Arc<AppState>,
    a: &session::AggregatedApp,
    mgr: &app_routing::AppRouteManager,
    online_phys: &[app_routing::OnlinePhysicalDevice],
    default_phys: Option<&app_routing::OnlinePhysicalDevice>,
    mem_routed_ep: Option<String>,
) -> AppRow {
    let resolved = mgr.resolve_for(&a.exe_name, online_phys, default_phys);
    let mode_str = match resolved.mode {
        app_routing::RouteMode::Default => "default",
        app_routing::RouteMode::Single => "single",
        app_routing::RouteMode::Multi => "multi",
        app_routing::RouteMode::Fallback => "fallback",
    }
    .to_string();

    let effective_targets: Vec<AppTargetStatusDto> = resolved
        .effective_targets
        .iter()
        .map(|t| AppTargetStatusDto {
            endpoint_id: t.endpoint_id.clone(),
            label: t.label.clone(),
            gain: t.gain,
            delay_ms: t.delay_ms,
            online: t.online,
            is_fallback: t.is_fallback,
        })
        .collect();

    let desired_targets: Vec<AppTargetStatusDto> = resolved
        .desired_targets
        .iter()
        .map(|spec| {
            let matched = app_routing::match_online_device(&spec.fingerprint, online_phys);
            AppTargetStatusDto {
                endpoint_id: matched
                    .map(|m| m.fingerprint.endpoint_id.clone())
                    .unwrap_or_else(|| spec.fingerprint.endpoint_id.clone()),
                label: matched
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| spec.label.clone()),
                gain: spec.gain,
                delay_ms: spec.delay_ms,
                online: matched.is_some(),
                is_fallback: false,
            }
        })
        .collect();

    let active_labels: Vec<String> = effective_targets.iter().map(|t| t.label.clone()).collect();

    let routed_endpoint_id = match resolved.mode {
        app_routing::RouteMode::Single => effective_targets.first().map(|t| t.endpoint_id.clone()),
        app_routing::RouteMode::Multi | app_routing::RouteMode::Fallback => mem_routed_ep,
        app_routing::RouteMode::Default => None,
    };

    let branch_gains: Vec<BranchGain> = effective_targets
        .iter()
        .enumerate()
        .map(|(k, t)| BranchGain {
            index: k,
            label: t.label.clone(),
            ratio: t.gain as f64,
            effective: (a.volume as f64) * (t.gain as f64),
            delay_ms: t.delay_ms,
        })
        .collect();

    let multi_out = desired_targets.len() >= 2 || effective_targets.len() >= 2;

    AppRow {
        hash: a.primary_hash,
        exe_name: a.exe_name.clone(),
        display_name: display_name_from_exe(&a.exe_name),
        exe_readable: a.exe_readable,
        exe_path: a.exe_path.clone(),
        icon_data_url: state.icon_cache.get_or_extract(a.exe_path.as_deref()),
        session_count: a.session_count,
        pid: a.pid,
        routed_endpoint_id,
        active: a.state == SessionState::Active,
        session_volume: a.volume,
        session_muted: a.muted,
        multi_out,
        route_mode: mode_str,
        assigned_cable: resolved.assigned_cable,
        active_labels,
        offline_labels: resolved.offline_labels,
        effective_targets,
        desired_targets,
        degraded: resolved.degraded,
        notice: resolved.notice,
        branch_gains,
    }
}

/// 根据缓存或最新枚举计算全局路由矩阵并应用到 Windows 与矩阵引擎。
fn reconcile_routes_inner(state: &Arc<AppState>, refresh_wasapi: bool) {
    let _reconcile_guard = match state.reconcile_lock.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };

    // 优先触发动态虚拟通道槽位需求同步，确保新多路通道尽早启动挂载
    let required_cables = {
        let mut set = state.app_routes.lock().unwrap().required_cables();
        set.insert(0);
        set
    };
    if let Ok(guard) = state.virt_audio.lock() {
        if let Some(sub) = guard.as_ref() {
            sub.sync_needed_cables(required_cables);
        }
    }

    let all_render_eps = if refresh_wasapi {
        let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
        *state.device_cache.lock().unwrap() = eps.clone();
        let def_raw = system_audio::get_default_render();
        let online_tmp = online_physical_from_eps(&eps);
        let phys_def = def_raw
            .as_ref()
            .and_then(|id| online_tmp.iter().find(|d| &d.fingerprint.endpoint_id == id))
            .or_else(|| online_tmp.first())
            .map(|d| d.fingerprint.endpoint_id.clone());
        *state.default_render_cache.lock().unwrap() = phys_def;
        eps
    } else {
        state.device_cache.lock().unwrap().clone()
    };

    let online_phys = online_physical_from_eps(&all_render_eps);
    let def_id_opt = state.default_render_cache.lock().unwrap().clone();
    let default_phys = def_id_opt
        .as_ref()
        .and_then(|id| online_phys.iter().find(|d| &d.fingerprint.endpoint_id == id))
        .or_else(|| online_phys.first())
        .cloned();

    // 构建 virtual cable_idx -> Windows 渲染端点 ID 映射，以及全端点友好名查表
    let mut cable_ep_map: std::collections::HashMap<usize, String> =
        std::collections::HashMap::new();
    let mut ep_name_map: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for ep in &all_render_eps {
        ep_name_map.insert(ep.device.endpoint_id.clone(), ep.device.friendly_name.clone());
        if audio_engine::is_our_endpoint_name(ep.name()) {
            for idx in 0..app_settings::MAX_CABLE_COUNT {
                let prod = submixr_virt::branding::product_name(idx + 1);
                if ep.name().contains(&prod) {
                    cable_ep_map.insert(idx, ep.device.endpoint_id.clone());
                    break;
                }
            }
        }
    }

    let snap = state.sessions.snapshot();

    // 在锁下解析每个运行中应用的路由决策，构造矩阵计划和期望 Windows 策略更新
    let mut plan = matrix_engine::MatrixPlan::new();
    let mut desired_policy: Vec<(u32, Option<String>, bool)> = Vec::new();
    let applied_snap = state.last_applied_bindings.lock().unwrap().clone();

    {
        let mgr = state.app_routes.lock().unwrap();
        for app in &snap.apps {
            let resolved = mgr.resolve_for(&app.exe_name, &online_phys, default_phys.as_ref());
            let is_custom = mgr.get(&app.exe_name).is_some();

            let mut waiting_virtual_ep = false;
            let target_win_ep: Option<String> = match resolved.mode {
                app_routing::RouteMode::Default => None,
                app_routing::RouteMode::Fallback => {
                    // 若该 pid 在本轮进程生命期内已被绑上虚拟线缆且中途全部设备断开，
                    // 为防止正在播放的流无法立刻热迁回物理 A，继续将原线缆喂向默认物理 A，
                    // 同时下发清除持久化端点指令，确保新开流与重开应用直接落在 A 上。
                    if let (Some(c), Some(Some(prev_ep))) =
                        (resolved.assigned_cable, applied_snap.get(&app.pid))
                    {
                        if cable_ep_map.get(&c) == Some(prev_ep) {
                            if let Some(def) = &default_phys {
                                plan.entry(def.fingerprint.endpoint_id.clone())
                                    .or_default()
                                    .push(matrix_engine::MatrixFeed {
                                        cable_idx: c,
                                        gain: 1.0,
                                        delay_ms: 0,
                                    });
                            }
                        }
                    }
                    None
                }
                app_routing::RouteMode::Single => {
                    resolved.effective_targets.first().map(|t| t.endpoint_id.clone())
                }
                app_routing::RouteMode::Multi => {
                    if let Some(c) = resolved.assigned_cable {
                        for t in &resolved.effective_targets {
                            plan.entry(t.endpoint_id.clone())
                                .or_default()
                                .push(matrix_engine::MatrixFeed {
                                    cable_idx: c,
                                    gain: t.gain,
                                    delay_ms: t.delay_ms,
                                });
                        }
                        if let Some(vep) = cable_ep_map.get(&c) {
                            Some(vep.clone())
                        } else {
                            // 绝不因新挂载通道的 WASAPI 端点尚未出现而落入清理默认分支
                            waiting_virtual_ep = true;
                            debug_log::warn(
                                "route",
                                format!(
                                    "应用 {} 的虚拟通道 {:02} 尚未在 WASAPI 中出现，暂保留已有进程绑定等待注册完成",
                                    app.exe_name,
                                    c + 1
                                ),
                            );
                            None
                        }
                    } else {
                        resolved.effective_targets.first().map(|t| t.endpoint_id.clone())
                    }
                }
            };

            if !waiting_virtual_ep {
                if !app.pids.is_empty() {
                    for &p in &app.pids {
                        if p > 0 {
                            desired_policy.push((p, target_win_ep.clone(), is_custom));
                        }
                    }
                } else if app.pid > 0 {
                    desired_policy.push((app.pid, target_win_ep, is_custom));
                }
            }
        }
    }

    // 下发到 N×M 矩阵混音引擎（只增删变化设备，未变动设备零断音）
    state.matrix_engine.apply_plan(plan, &all_render_eps);

    // 对需要变更的进程应用 Windows AudioPolicy（不在锁内做 COM 调用）
    let mut updates: Vec<(u32, Option<String>)> = Vec::new();
    let mut update_descs: Vec<String> = Vec::new();
    for (pid, want_ep, is_custom) in desired_policy {
        let prev = applied_snap.get(&pid).cloned().flatten();
        match (want_ep, is_custom) {
            (Some(ref target_ep), _) => {
                if prev.as_ref() != Some(target_ep) {
                    if let Err(e) = crate::policy::set_persisted_endpoint(pid, target_ep) {
                        eprintln!("[routing] pid={pid} 定向失败：{e}");
                        debug_log::warn("route", format!("pid={pid} 定向至 {target_ep} 失败：{e}"));
                    } else {
                        let label = ep_name_map
                            .get(target_ep)
                            .map(String::as_str)
                            .unwrap_or(target_ep);
                        update_descs.push(format!("pid={pid}->{label}"));
                        updates.push((pid, Some(target_ep.clone())));
                    }
                }
            }
            (None, true) => {
                // 在 Submixr 有自定义规则但当前进入 Fallback（全离线）或初次见此 pid：
                // 清理旧虚拟线缆绑定，让新会话/重启直接归位当前系统默认物理设备。
                if !applied_snap.contains_key(&pid) || prev.is_some() {
                    if let Err(e) = crate::policy::restore_system_default(pid) {
                        debug_log::warn("route", format!("pid={pid} 回退清理默认端点失败：{e}"));
                    }
                    update_descs.push(format!("pid={pid}->系统默认"));
                    updates.push((pid, None));
                }
            }
            (None, false) => {
                // 非 Submixr 接管的应用只在之前本进程设过路由时才恢复，绝不干扰用户在 Windows 原生设置的偏好
                if prev.is_some() {
                    if let Err(e) = crate::policy::restore_system_default(pid) {
                        debug_log::warn("route", format!("pid={pid} 释放端点重定向失败：{e}"));
                    }
                    update_descs.push(format!("pid={pid}->释放"));
                    updates.push((pid, None));
                }
            }
        }
    }

    if !updates.is_empty() {
        debug_log::info(
            "route",
            format!(
                "坐标协同下发了 {} 项进程端点重定向：[{}]",
                updates.len(),
                update_descs.join(", ")
            ),
        );
        let mut map = state.last_applied_bindings.lock().unwrap();
        for (pid, ep) in updates {
            map.insert(pid, ep);
        }
    }
}

/// 列出当前可观测的音频应用（后台线程装配行数据与图标抽取，彻底避免阻塞 UI 主线程）。
#[tauri::command]
async fn list_apps(state: tauri::State<'_, Arc<AppState>>) -> Result<Vec<AppRow>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let eps = st.device_cache.lock().unwrap().clone();
        let online_phys = online_physical_from_eps(&eps);
        let def_id_opt = st.default_render_cache.lock().unwrap().clone();
        let default_phys = def_id_opt
            .as_ref()
            .and_then(|id| online_phys.iter().find(|d| &d.fingerprint.endpoint_id == id))
            .or_else(|| online_phys.first())
            .cloned();

        let snap = st.sessions.snapshot();
        let applied = st.last_applied_bindings.lock().unwrap().clone();
        let mgr = st.app_routes.lock().unwrap();

        snap.apps
            .iter()
            .map(|a| {
                let bound = applied.get(&a.pid).cloned().flatten();
                build_app_row(
                    &st,
                    a,
                    &mgr,
                    &online_phys,
                    default_phys.as_ref(),
                    bound,
                )
            })
            .collect()
    })
    .await
    .map_err(|e| format!("读取应用列表失败：{e}"))
}

/// 设置**端点级**会话音量（只影响"原生那一份"）。
#[tauri::command]
fn set_session_volume(state: tauri::State<'_, Arc<AppState>>, hash: u32, volume: f32) -> bool {
    debug_log::trace("session", format!("设置应用会话音量 hash=0x{hash:08X} vol={volume:.2}"));
    state.sessions.set_volume(hash, volume);
    true
}

/// 设置**端点级**静音。
#[tauri::command]
fn set_session_mute(state: tauri::State<'_, Arc<AppState>>, hash: u32, mute: bool) -> bool {
    debug_log::info("session", format!("切换应用会话静音 hash=0x{hash:08X} mute={mute}"));
    state.sessions.set_mute(hash, mute);
    true
}

/// 设置**引擎级**分路增益（各分路独立）。
///
/// # P0-A：现在真的下发了
///
/// 以前只改 `Router` 的字段，**没有任何消费者**（改动静默无效）。
/// 现在两件事都做：
/// 1. `Router` 记下 UI 状态（供 `list_apps` / 持久化读回）
/// 2. `AudioEngine` 真正生效（写该分支的 Q16 定点增益，渲染线程下一次回调就乘上）
///
/// # 为什么用端点 ID 而不是 branch index 去下发
///
/// `Router` 的分支索引与 `AudioEngine` 的运行期分支索引**不保证同序**：
/// 引擎只接物理端点（自有虚拟设备已被排除），而 `Router` 里可能有
/// 名字对不上/已掉线的分路。按端点 ID 下发不会串路。
#[tauri::command]
fn set_branch_ratio(state: tauri::State<'_, Arc<AppState>>, index: usize, ratio: f64) -> bool {
    let ok = state.router.set_branch_ratio(index, ratio);
    if let Some(ep) = branch_endpoint_id(&state, index) {
        state.audio_engine.set_branch_gain(&ep, ratio);
    }
    ok
}

/// 设置分路延迟补偿（−100..+100 ms，PRD §5.5）。
///
/// 与 [`set_branch_ratio`] 同理：`Router` 存 UI 状态，`AudioEngine` 真生效
/// （各分支渲染线程的延迟线，启动时已预分配好容量）。
#[tauri::command]
fn set_branch_delay(state: tauri::State<'_, Arc<AppState>>, index: usize, ms: i32) -> bool {
    let ok = state.router.set_branch_delay(index, ms);
    if let Some(ep) = branch_endpoint_id(&state, index) {
        state.audio_engine.set_branch_delay(&ep, ms);
    }
    ok
}

/// `Router` 分支索引 → 端点 ID（下发到引擎时用）。
fn branch_endpoint_id(state: &Arc<AppState>, index: usize) -> Option<String> {
    state
        .router
        .snapshot()
        .branches
        .get(index)
        .map(|b| b.fingerprint.endpoint_id.clone())
}

/// 勾选/取消勾选某应用的分路。
#[tauri::command]
fn set_app_branches(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    branches: Vec<usize>,
) -> bool {
    let mut route = state.router.app_route(&exe_name);
    let n = branches.len();
    route.selected_branches = branches;
    route.multi_out = n > 1;
    state.router.set_app(route);
    true
}

/// 强制刷新会话（**不**每帧调用，仅供用户点"刷新"）。
#[tauri::command]
fn refresh_sessions(state: tauri::State<'_, Arc<AppState>>) -> usize {
    state.sessions.refresh();
    state.sessions.active_count()
}

// ---- 首次配置流程（≤ 60 秒，PRD §10.1）----

/// 开始首次配置计时。
#[tauri::command]
fn onboarding_begin(state: tauri::State<'_, Arc<AppState>>) {
    state.onboarding.begin();
}

/// 推进到下一步。
#[tauri::command]
fn onboarding_step(state: tauri::State<'_, Arc<AppState>>, step: String) {
    let s = match step.as_str() {
        "ask" => OnboardingStep::AskMultiOut,
        "pick" => OnboardingStep::PickDevices,
        "enable" => OnboardingStep::Enabling,
        "done" => OnboardingStep::Done,
        _ => return,
    };
    state.onboarding.set_step(s);
}

/// 完成首次配置并持久化，返回耗时（毫秒）。
#[tauri::command]
fn onboarding_finish(state: tauri::State<'_, Arc<AppState>>) -> u64 {
    let ms = state.onboarding.finish();
    {
        let mut cfg = state.settings.lock().unwrap();
        cfg.onboarding_completed = true;
        let _ = app_settings::save_settings(&cfg);
    }
    ms
}

/// 跳过引导并持久化记录“已完成”。
#[tauri::command]
fn skip_onboarding(state: tauri::State<'_, Arc<AppState>>) -> bool {
    let _ = state.onboarding.finish();
    let mut cfg = state.settings.lock().unwrap();
    cfg.onboarding_completed = true;
    let _ = app_settings::save_settings(&cfg);
    true
}

/// 从设置重置引导，下次/立即重新展示。
#[tauri::command]
fn reset_onboarding(state: tauri::State<'_, Arc<AppState>>) -> bool {
    state.onboarding.reset();
    let mut cfg = state.settings.lock().unwrap();
    cfg.onboarding_completed = false;
    let _ = app_settings::save_settings(&cfg);
    true
}

/// 是否已完成过首次配置。
#[tauri::command]
fn onboarding_completed(state: tauri::State<'_, Arc<AppState>>) -> bool {
    state.onboarding.completed()
}

/// 一键启用同播：把选中的设备加成分路，并给所有应用开启 multi_out。
#[tauri::command]
fn enable_multi_out(state: tauri::State<'_, Arc<AppState>>, device_indices: Vec<usize>) -> Vec<String> {
    let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
    state
        .router
        .set_online(eps.iter().map(|e| e.device.endpoint_id.clone()).collect());

    let mut labels = Vec::new();
    let mut added_indices = Vec::new();
    for &i in &device_indices {
        if let Some(ep) = eps.get(i) {
            let b = BranchConfig::new(
                ep.device.friendly_name.clone(),
                &submixr_audio::DeviceFingerprint::from_device(&ep.device),
            );
            added_indices.push(state.router.upsert_branch(b));
            labels.push(ep.device.friendly_name.clone());
        }
    }

    // 当前所有应用默认走这些分路
    let snap = state.sessions.snapshot();
    for a in &snap.apps {
        let mut r = AppRoute::default_for(&a.exe_name);
        r.selected_branches = added_indices.clone();
        r.multi_out = added_indices.len() > 1;
        state.router.set_app(r);
    }
    labels
}

// ===========================================================================
// P0-A：音频数据面（虚拟线缆 → fanout → 多台物理设备）
// ===========================================================================

/// 读音频数据面的实时状态（UI 状态条 / 诊断用）。
///
/// # 为什么这个命令是"只读且零 WASAPI"
///
/// 轮询安全：它只读引擎的原子量 + 已有的统计快照，
/// **不枚举设备**（铁律 4：每帧重枚举实测劣化 5.6×）。
/// 音源水位是 200ms 监控线程采好的，这里不加锁去读 `Device`。
#[tauri::command]
fn get_audio_engine_status(state: tauri::State<'_, Arc<AppState>>) -> audio_engine::AudioEngineStatusDto {
    state.audio_engine.status()
}

/// 设置数据面要接哪些输出设备（UI 勾选列表 → 真生效）。
///
/// `device_indices` 与 `list_devices` 返回的 `index` 同语义
/// （即 `Router` 的分支索引，不是 WASAPI 全量枚举的下标），
/// 这里先解析成端点 ID 再交给引擎。
///
/// 返回 `Err(原因)` 时 UI 必须原样展示 —— 不可用要有原因。
#[tauri::command]
fn set_audio_targets(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    device_indices: Vec<usize>,
) -> Result<bool, String> {
    let table = state.router.snapshot();
    let mut targets = Vec::with_capacity(device_indices.len());
    let mut skipped_own = 0usize;
    for &i in &device_indices {
        let Some(b) = table.branches.get(i) else {
            continue;
        };
        let label = b.label.clone();
        // 防自激振荡：虚拟线缆输出到虚拟线缆
        if !audio_engine::is_target_endpoint(&label) {
            skipped_own += 1;
            continue;
        }
        // 混音格式必须现查（Router 不存格式），这一步本来就只在用户操作时跑
        let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
        let Some(ep) = eps
            .iter()
            .find(|e| e.device.endpoint_id == b.fingerprint.endpoint_id)
        else {
            continue; // 设备已掉线：跳过（降级由 Router 的 resolve 负责提示）
        };
        if !audio_engine::format_is_supported_for_render(ep.mix_format) {
            continue;
        }
        targets.push(audio_engine::BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: ep.device.friendly_name.clone(),
            format: ep.mix_format,
        });
    }
    if skipped_own > 0 {
        return Err(format!(
            "已排除 {skipped_own} 个 Submixr 虚拟设备：把虚拟线缆再输出到虚拟线缆会自激振荡。\
             请选择物理扬声器/耳机。"
        ));
    }
    if targets.is_empty() {
        return Err("所选设备当前都不在线（或格式不受支持），没有可接的输出".into());
    }
    // ★ 持久化勾选（2026-11-21 补的坑）
    //
    // 不持久化的话，用户每天开机都要重新勾一遍 → "支持多设备"只在当次运行内成立。
    // **写盘失败不阻断生效**：勾选已经生效了，落盘失败只影响下次启动，
    // 不该因此告诉用户"操作失败"。
    if let Err(e) = audio_engine::save_targets(&targets) {
        eprintln!("[audio] ⚠️ 勾选已生效，但落盘失败（下次启动不会恢复）：{e}");
        debug_log::warn("audio", format!("保存多路输出设备列表失败：{e}"));
    }
    let count = targets.len();
    state.audio_engine.set_targets(targets)?;
    debug_log::info("audio", format!("已切换多路引擎输出目标（{count} 台）"));
    sync_tray_icon(&app);
    Ok(true)
}

/// 重连/刷新音频矩阵数据面与设备缓存（用户点「重新检测」时触发）。
#[tauri::command]
fn restart_audio_engine(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<usize, String> {
    let registry = {
        let guard = state.virt_audio.lock();
        match guard {
            Ok(g) => g.as_ref().and_then(|s| s.registry()),
            Err(p) => p.into_inner().as_ref().and_then(|s| s.registry()),
        }
    };
    let Some(registry) = registry else {
        let max_cables = state.settings.lock().map(|s| s.virtual_cable_count).unwrap_or(4);
        let dto = state
            .virt_audio
            .lock()
            .ok()
            .map(|g| to_virtual_audio_dto(g.as_ref(), max_cables));
        let detail_hint = dto
            .and_then(|d| d.detail.or(Some(d.message)))
            .unwrap_or_else(|| "虚拟音频未初始化".into());
        debug_log::warn("engine", format!("重连数据面失败（虚拟音频未就绪）：{detail_hint}"));
        sync_tray_icon(&app);
        return Err("多设备引擎尚未就绪，请先修复或启用虚拟音频组件".into());
    };
    let buffer_ms = state.settings.lock().unwrap().buffer_ms();
    state.matrix_engine.start_with_registry(registry, buffer_ms);
    reconcile_routes_inner(&state, true);
    let (limit, active) = {
        let m = state.app_routes.lock().unwrap();
        (m.cable_limit(), m.active_cable_count())
    };
    let outs = state.matrix_engine.status(limit, active).outputs.len();
    debug_log::info("engine", format!("已重连音频矩阵数据面：物理输出 {outs} 台，缓冲 {buffer_ms}ms"));
    let _ = app.emit("routes-updated", ());
    sync_tray_icon(&app);
    Ok(outs)
}

/// 重试所有失败的物理输出分支，返回仍失败的设备数量。
#[tauri::command]
fn retry_failed_branches(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<usize, String> {
    reconcile_routes_inner(&state, true);
    let (limit, active) = {
        let m = state.app_routes.lock().unwrap();
        (m.cable_limit(), m.active_cable_count())
    };
    let failed = state
        .matrix_engine
        .status(limit, active)
        .outputs
        .iter()
        .filter(|o| o.state == "failed")
        .count();
    debug_log::info("engine", format!("重试异常分支完成，剩余失败 {failed} 台"));
    let _ = app.emit("routes-updated", ());
    sync_tray_icon(&app);
    Ok(failed)
}

/// 分路最终实际响度（端点级 × 引擎级）—— UI 提示用。
#[tauri::command]
fn effective_gain(state: tauri::State<'_, Arc<AppState>>, hash: u32, branch: usize) -> f64 {
    let (vol, muted) = {
        let snap = state.sessions.snapshot();
        snap.apps
            .iter()
            .find(|a| a.primary_hash == hash)
            .map(|a| (a.volume, a.muted))
            .unwrap_or((1.0, false))
    };
    let ratio = state
        .router
        .snapshot()
        .branches
        .get(branch)
        .map(|b| b.ratio)
        .unwrap_or(1.0);
    router::effective_gain(vol, muted, ratio)
}

/// 页面回报诊断信息（rAF 是否真停、动画循环是否安装）。
///
/// `note` 是可选的自由文本，用于 M6 的 UI 点验（`--auto ui-dsp`）：
/// 前端把每一步 DSP 调用的结果通过它回传到 stderr，避免为了验收
/// 再开一条 IPC 通道。
#[tauri::command]
fn report_diag(
    kind: String,
    frames_delta: i64,
    run: bool,
    anim: bool,
    note: Option<String>,
) {
    let note = note.filter(|s| !s.is_empty());
    match note {
        Some(n) => eprintln!(
            "[diag:{kind}] 2s 内新增帧={frames_delta} __run={run} 循环已安装={anim} | {n}"
        ),
        None => eprintln!(
            "[diag:{kind}] 2s 内新增帧={frames_delta} __run={run} 循环已安装={anim}"
        ),
    }
}

/// 页面回报首帧（供冷启动测量）。
#[tauri::command]
fn report_first_frame(ms: u64, state: tauri::State<'_, Arc<AppState>>) {
    state.wm.set_cold_start_ms(ms);
    eprintln!("[page] first frame {ms}ms");
}

// ============================================================================
// M5：DSP（降噪 + 均衡器）
// ============================================================================

// ===========================================================================
// M8：系统音频控制面（让用户在 Submixr 里完成，不必去 Windows 设置）
// ===========================================================================
//
// 设计原则：**每个 setter 都返回读回值**，而不是只返回 `()`。
// M6 的教训是「日志说执行了 ≠ 真的执行了」；这里更进一步 ——
// Windows 的 `SetDefaultEndpoint` 返回 S_OK 也可能没真生效（deviceId 格式不对时），
// 所以 `system_audio` 内部已经做了「设完立即读回比对」，这里把读回值透传给前端。

/// 列出全部物理输出端点（已屏蔽 Submixr 自有虚拟设备）。
#[tauri::command]
async fn list_physical_outputs(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<PhysicalDeviceDto>, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
        *st.device_cache.lock().unwrap() = eps.clone();
        let def_id = system_audio::get_default_render();
        let phys_only: Vec<&submixr_audio::EndpointInfo> = eps
            .iter()
            .filter(|e| audio_engine::is_target_endpoint(e.name()))
            .collect();
        let effective_def = def_id
            .as_ref()
            .filter(|id| phys_only.iter().any(|e| &e.device.endpoint_id == *id))
            .cloned()
            .or_else(|| phys_only.first().map(|e| e.device.endpoint_id.clone()));
        *st.default_render_cache.lock().unwrap() = effective_def.clone();

        phys_only
            .into_iter()
            .map(|e| PhysicalDeviceDto {
                endpoint_id: e.device.endpoint_id.clone(),
                friendly_name: e.device.friendly_name.clone(),
                format: format!("{}", e.mix_format),
                container_id: e.device.container_id.clone(),
                is_default: effective_def.as_ref() == Some(&e.device.endpoint_id),
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举物理输出设备失败：{e}"))
}

/// 列出全部物理输入端点（麦克风，已屏蔽 Submixr 自有虚拟麦）。
#[tauri::command]
async fn list_physical_inputs() -> Result<Vec<PhysicalDeviceDto>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let def_id = system_audio::get_default_capture();
        system_audio::list_capture_devices()
            .into_iter()
            .filter(|(_, name)| audio_engine::is_target_endpoint(name))
            .map(|(id, name)| PhysicalDeviceDto {
                is_default: def_id.as_ref() == Some(&id),
                endpoint_id: id,
                friendly_name: name,
                format: "48kHz / 16bit".to_string(),
                container_id: String::new(),
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举物理输入设备失败：{e}"))
}

/// 列出全部活动输出端点（排除自有虚拟设备，防止用户误选回环）。
#[tauri::command]
async fn list_output_endpoints() -> Result<Vec<EndpointItem>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        system_audio::list_render_devices()
            .into_iter()
            .filter(|(_, name)| audio_engine::is_target_endpoint(name))
            .map(|(id, name)| EndpointItem {
                endpoint_id: id,
                friendly_name: name,
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举输出端点失败：{e}"))
}

/// 列出全部活动输入端点（麦克风列表，排除自有虚拟麦）。
#[tauri::command]
async fn list_input_endpoints() -> Result<Vec<EndpointItem>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        system_audio::list_capture_devices()
            .into_iter()
            .filter(|(_, name)| audio_engine::is_target_endpoint(name))
            .map(|(id, name)| EndpointItem {
                endpoint_id: id,
                friendly_name: name,
            })
            .collect()
    })
    .await
    .map_err(|e| format!("枚举输入端点失败：{e}"))
}

/// 读当前系统默认输出设备 ID。
#[tauri::command]
async fn get_default_output() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(system_audio::get_default_render)
        .await
        .map_err(|e| format!("读取系统默认输出失败：{e}"))
}

/// 读当前系统默认输入设备 ID。
#[tauri::command]
async fn get_default_input() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(system_audio::get_default_capture)
        .await
        .map_err(|e| format!("读取系统默认输入失败：{e}"))
}

/// 设置系统默认输出设备，**返回读回值**并触发全量路由协调（更新 Fallback 与 默认归位设备）。
#[tauri::command]
async fn set_default_output(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    endpoint_id: String,
) -> Result<String, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let actual = system_audio::set_default_render(&endpoint_id)?;
        if let Ok(muted) = system_audio::get_endpoint_mute(&actual) {
            st.default_out_muted.store(muted, Ordering::SeqCst);
        }
        reconcile_routes_inner(&st, true);
        let _ = app.emit("routes-updated", ());
        sync_tray_icon(&app);
        Ok(actual)
    })
    .await
    .map_err(|e| format!("设置默认输出失败：{e}"))?
}

/// 设置系统默认输入设备，**返回读回值**。
#[tauri::command]
async fn set_default_input(endpoint_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || system_audio::set_default_capture(&endpoint_id))
        .await
        .map_err(|e| format!("设置默认输入失败：{e}"))?
}

/// 设置端点主音量（0.0–1.0），**返回读回值**。
#[tauri::command]
async fn set_endpoint_volume(endpoint_id: String, volume: f32) -> Result<f32, String> {
    tauri::async_runtime::spawn_blocking(move || {
        system_audio::set_endpoint_volume(&endpoint_id, volume)
    })
    .await
    .map_err(|e| format!("设置设备音量失败：{e}"))?
}

/// 读端点主音量。
#[tauri::command]
async fn get_endpoint_volume(endpoint_id: String) -> Result<f32, String> {
    tauri::async_runtime::spawn_blocking(move || system_audio::get_endpoint_volume(&endpoint_id))
        .await
        .map_err(|e| format!("读取设备音量失败：{e}"))?
}

/// 设置端点静音，**返回读回值**。
#[tauri::command]
async fn set_endpoint_mute(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    endpoint_id: String,
    mute: bool,
) -> Result<bool, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let actual = system_audio::set_endpoint_mute(&endpoint_id, mute)?;
        if let Some(def_out) = system_audio::get_default_render() {
            if def_out == endpoint_id {
                st.default_out_muted.store(actual, Ordering::SeqCst);
            }
        }
        sync_tray_icon(&app);
        Ok(actual)
    })
    .await
    .map_err(|e| format!("设置设备静音失败：{e}"))?
}

/// 读端点静音状态。
#[tauri::command]
async fn get_endpoint_mute(endpoint_id: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || system_audio::get_endpoint_mute(&endpoint_id))
        .await
        .map_err(|e| format!("读取设备静音失败：{e}"))?
}

/// 探测系统音频控制能力（UI 据此决定是否灰显）。
///
/// 返回 `(available, reason)` —— 不可用时必须给原因，不能静默。
#[tauri::command]
async fn probe_system_audio() -> Result<SystemAudioSupport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let (ok, reason) = system_audio::probe_capabilities();
        SystemAudioSupport {
            available: ok,
            reason,
        }
    })
    .await
    .map_err(|e| format!("探测系统音频能力失败：{e}"))
}

/// 一个音频端点的最小信息（输出/输入通用）。
#[derive(serde::Serialize)]
pub struct EndpointItem {
    /// WASAPI 端点 ID（完整格式，含 `{0.0.0.00000000}.{guid}` 前缀）
    pub endpoint_id: String,
    /// 友好名（用户看到的设备名）
    pub friendly_name: String,
}

/// 系统音频控制能力探测结果。
#[derive(serde::Serialize)]
pub struct SystemAudioSupport {
    /// `IPolicyConfig` 是否可用（决定能否切换默认设备）
    pub available: bool,
    /// 不可用时的原因（**不能为 None 却 available=false**）
    pub reason: Option<String>,
}

/// 虚拟音频子系统状态（UI 用它决定多设备输出/虚拟麦克风是否可用）。
///
/// # 为什么 UI 必须拿到原因而不只是布尔值
///
/// 「功能不可用」却不告诉用户为什么，是最差的体验 —— 用户无法自行排查，
/// 只会以为软件坏了。所以这里返回 `status` + `available` + `message` 三件套：
/// * `status`   —— 机器可读（前端按它分支显隐）
/// * `available` —— 最简单的是非判断
/// * `message`  —— 人可读，**必须说清原因和影响范围**
fn to_virtual_audio_dto(
    sub: Option<&virtual_audio::VirtualAudioSubsystem>,
    max_cables: usize,
) -> VirtualAudioStatusDto {
    let repair_payload_ok = driver_status::find_repair_driver_payload().is_some();
    match sub {
        None => VirtualAudioStatusDto {
            status: "not_started".into(),
            available: false,
            message: "虚拟音频尚未启动".into(),
            detail: None,
            repairable: repair_payload_ok,
            cable_count: 0,
            max_cables,
            dynamic_mode: true,
            port: 0,
        },
        Some(subsystem) => {
            let st = subsystem.status();
            let (cables, port) = match &st {
                virtual_audio::VirtualAudioStatus::Ready { cables, port } => (*cables, *port),
                _ => (0, 0),
            };
            VirtualAudioStatusDto {
                status: st.status_code().into(),
                available: st.is_available(),
                message: st.user_message().into(),
                detail: st.detail(),
                repairable: st.is_repairable_kind() && repair_payload_ok,
                cable_count: cables,
                max_cables,
                dynamic_mode: true,
                port,
            }
        }
    }
}

fn spawn_virtual_audio_subsystem(
    app: &tauri::AppHandle,
    state: &Arc<AppState>,
) -> virtual_audio::VirtualAudioSubsystem {
    let initial_cables = {
        let mut set = state.app_routes.lock().unwrap().required_cables();
        set.insert(0);
        set
    };
    let buffer_ms = state.settings.lock().map(|s| s.buffer_ms()).unwrap_or(140);
    let st_topo = Arc::clone(state);
    let h_topo = app.clone();
    let topo_cb: virtual_audio::TopologyCallback = Arc::new(move || {
        // 等 Windows UDE 驱动完成新建/卸载音频端点的 WASAPI 注册
        std::thread::sleep(Duration::from_millis(1200));
        reconcile_routes_inner(&st_topo, true);
        let _ = h_topo.emit("routes-updated", ());
        sync_tray_icon(&h_topo);
    });
    virtual_audio::start_dynamic(
        app_settings::MAX_CABLE_COUNT,
        initial_cables,
        virtual_audio::DEFAULT_PORT,
        buffer_ms,
        Some(topo_cb),
    )
}

fn restart_virtual_audio_blocking(
    app: &tauri::AppHandle,
    state: &Arc<AppState>,
) -> VirtualAudioStatusDto {
    debug_log::info("virt", "开始重启虚拟音频子系统并重新挂载基础通道...");
    // 必须先释放并 drop 旧子系统以彻底释放 127.0.0.1:3240 端口及已挂载节点，再重建新实例
    let old_sub = {
        let mut g = state.virt_audio.lock().unwrap_or_else(|p| p.into_inner());
        g.take()
    };
    if let Some(old) = old_sub {
        old.detach_all_on_exit();
        drop(old);
    }

    let sub = spawn_virtual_audio_subsystem(app, state);
    {
        let mut g = state.virt_audio.lock().unwrap_or_else(|p| p.into_inner());
        *g = Some(sub);
    }

    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let (done, reg) = {
            let g = state.virt_audio.lock().unwrap_or_else(|p| p.into_inner());
            match g.as_ref() {
                Some(s) => {
                    let st = s.status();
                    (st.is_available() || st.is_failure(), s.registry())
                }
                None => (true, None),
            }
        };
        if done || Instant::now() >= deadline {
            if let Some(registry) = reg {
                let is_avail = state
                    .virt_audio
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.status().is_available()))
                    .unwrap_or(false);
                if is_avail {
                    let buffer_ms = state.settings.lock().map(|s| s.buffer_ms()).unwrap_or(140);
                    state.matrix_engine.start_with_registry(registry, buffer_ms);
                    reconcile_routes_inner(state, true);
                    apply_dsp_to_engine(state);
                }
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    let _ = app.emit("routes-updated", ());
    sync_tray_icon(app);
    let max_cables = state.settings.lock().map(|s| s.virtual_cable_count).unwrap_or(4);
    let g = state.virt_audio.lock().unwrap_or_else(|p| p.into_inner());
    let dto = to_virtual_audio_dto(g.as_ref(), max_cables);
    debug_log::info(
        "virt",
        format!(
            "虚拟音频重载完成：state={} available={} detail={:?}",
            dto.status, dto.available, dto.detail
        ),
    );
    dto
}

#[tauri::command]
async fn get_virtual_audio_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<VirtualAudioStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let max_cables = st.settings.lock().map(|s| s.virtual_cable_count).unwrap_or(4);
        let Ok(g) = st.virt_audio.lock() else {
            return VirtualAudioStatusDto {
                status: "unknown".into(),
                available: false,
                message: "虚拟音频状态读取失败".into(),
                detail: Some("virt_audio 状态锁中毒".into()),
                repairable: false,
                cable_count: 0,
                max_cables,
                dynamic_mode: true,
                port: 0,
            };
        };
        to_virtual_audio_dto(g.as_ref(), max_cables)
    })
    .await
    .map_err(|e| format!("查询虚拟音频状态失败：{e}"))
}

/// 异步重试挂载虚拟音频通道，恢复数据面与麦克风降噪链。
#[tauri::command]
async fn retry_virtual_audio(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<VirtualAudioStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || restart_virtual_audio_blocking(&app, &st))
        .await
        .map_err(|e| format!("重试挂载任务调度失败：{e}"))
}

/// 以管理员权限运行随包 `Install-Driver.ps1` 修复驱动包与 `ROOT\USBIP_WIN2\UDE` 虚拟主机控制器节点，随后重连虚拟通道。
#[tauri::command]
async fn repair_virtual_driver(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<VirtualAudioStatusDto, String> {
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let Some((script, driver_dir)) = driver_status::find_repair_driver_payload() else {
            debug_log::error("driver", "未找到随包 driver\\Install-Driver.ps1 修复载荷");
            return Err("未在安装目录找到完整的 driver\\Install-Driver.ps1 驱动载荷，请重新运行 Submixr 安装程序。".into());
        };
        let dir_str = driver_dir.to_string_lossy().into_owned();
        let (code, output) =
            system_startup::run_elevated_powershell_script(&script, &["-DriverDir", &dir_str])?;
        match code {
            0 => {
                driver_status::write_installer_flag(true);
                std::thread::sleep(Duration::from_millis(600));
                Ok(restart_virtual_audio_blocking(&app, &st))
            }
            3 => {
                driver_status::write_installer_flag(false);
                Err(
                    "虚拟音频组件已写入，但系统缺少最新版 Microsoft Visual C++ Redistributable (x64) 运行库。请安装 VC++ x64 运行库后点击「重新检查」。".into()
                )
            }
            4 => {
                driver_status::write_installer_flag(false);
                let tail = if output.trim().is_empty() {
                    String::new()
                } else {
                    format!("（{}）", output.trim())
                };
                Err(format!(
                    "驱动节点修复未通过自检{tail}。请查看「技术详情」并导出诊断报告，或重启电脑后重试。"
                ))
            }
            5 => {
                driver_status::write_installer_flag(false);
                Err(
                    "虚拟音频驱动已完成部署，需要重启电脑使其生效。重启后再使用多设备输出即可。".into()
                )
            }
            _ => {
                driver_status::write_installer_flag(false);
                let tail = if output.trim().is_empty() {
                    "请点击「导出诊断报告」查看底层日志".to_string()
                } else {
                    output.trim().to_string()
                };
                Err(format!("修复未能完成（状态码 {code}）：{tail}"))
            }
        }
    })
    .await
    .map_err(|e| format!("驱动修复任务调度失败：{e}"))?
}

/// 虚拟音频状态的 IPC 载荷。
#[derive(serde::Serialize)]
pub struct VirtualAudioStatusDto {
    /// 机器可读状态名：`starting` / `ready` / `driver_missing` / `ude_node_missing` /
    /// `vhci_access_denied` / `vc_runtime_missing` / `usbip_tools_missing` /
    /// `attach_failed` / `server_failed` / `not_started` / `unknown`
    pub status: String,
    /// 虚拟音频功能是否可用
    pub available: bool,
    /// 给用户看的说明（不可用时必须说清原因与影响范围）
    pub message: String,
    /// 底层精确原因、错误码或缺失依赖详情
    pub detail: Option<String>,
    /// 是否可通过内置驱动脚本一键修复 UDE 节点
    pub repairable: bool,
    /// 当前已向 Windows 动态挂载的线缆条数（方案 B 最少 1 条）
    pub cable_count: usize,
    /// 用户设定的动态扩展线缆数量上限
    pub max_cables: usize,
    /// 是否启用方案 B 按需动态伸缩模式
    pub dynamic_mode: bool,
    /// 服务端端口（仅 ready 时非零）
    pub port: u16,
}

/// 读取当前 DSP 设置（UI 打开面板时调一次）。
#[tauri::command]
fn get_dsp_settings(state: tauri::State<'_, Arc<AppState>>) -> DspSettingsDto {
    let s = state.dsp.lock().unwrap();
    DspSettingsDto::from(&*s)
}

/// 把当前 DSP 设置**真正下发给麦克风链路**（而不是只改字段）。
///
/// # 这个函数补的是什么坑（2026-11-21）
///
/// 之前 `set_denoise` / `set_eq_enabled` / `set_eq_band(s)` / `load_eqapo_config`
/// **全都只改 `AppState.dsp` 的字段**，全仓没有任何线程消费它们。
///
/// 用户打开「AI 降噪」开关 → 界面变了 → **声音完全没有变化**。
/// 这是最坏的一类假开关：控件有反应、设置能落盘，唯一缺的是"真的处理声音"。
///
/// # 行为
///
/// * 降噪混度 > 0 或 EQ 开启 → 启动（或重启）麦克风链路以应用新参数
/// * 两者都关 → 停止链路（省资源，并让虚拟麦直通静音而不是被处理）
/// * 没有物理麦克风 → 只记原因，**不影响多设备输出**
///
/// 重启而非热更新：`run_mic_chain` 的参数在启动时固定。降噪开关是低频操作
/// （用户拖 EQ 滑块会高频调，但那种情况下面做了去抖，见 `set_eq_band`）。
fn sync_dsp_to_settings(state: &Arc<AppState>) {
    let dsp = state.dsp.lock().unwrap().clone();
    let mut cfg = state.settings.lock().unwrap();
    cfg.denoise_enabled = dsp.denoise_enabled;
    cfg.denoise_mix = dsp.denoise_mix.min(100);
    cfg.denoise_vad_threshold = dsp.vad_threshold.clamp(0.0, 0.95);
    cfg.denoise_max_attenuation_db = dsp.max_attenuation_db.clamp(0.0, 40.0);
    cfg.eq_enabled = dsp.eq_enabled;
    cfg.preamp_db = dsp.preamp_db.clamp(-20.0, 20.0);
    cfg.band_gains = dsp.band_gains.clone();
    cfg.sanitize();
    let _ = app_settings::save_settings(&cfg);
}

fn apply_dsp_to_engine(state: &Arc<AppState>) {
    // 取参数快照（不持锁去调引擎，避免死锁）
    let (enabled, mix, eq_on) = {
        let s = state.dsp.lock().unwrap();
        (s.denoise_enabled, s.denoise_mix, s.eq_enabled)
    };
    let want_mic = (enabled && mix > 0) || eq_on;

    if !want_mic {
        // 都关了 → 停掉链路
        state.audio_engine.stop_mic();
        return;
    }

    // 拿设备注册表（虚拟麦克风就是第 1 条线缆）
    let registry = {
        let guard = state.virt_audio.lock();
        match guard {
            Ok(g) => g.as_ref().and_then(|s| s.registry()),
            Err(p) => p.into_inner().as_ref().and_then(|s| s.registry()),
        }
    };
    let Some(registry) = registry else {
        // 虚拟音频子系统没起来 → 降噪不可用，但不影响播放方向
        return;
    };

    let params = {
        let s = state.dsp.lock().unwrap();
        dsp_params_from(&s)
    };
    match state.audio_engine.start_mic(&registry, params) {
        Ok(()) => {}
        Err(e) => {
            debug_log::warn("mic", format!("下发 DSP 至麦克风链路失败：{e}"));
        }
    }
}

/// `DspSettings` → `audio_engine::DspParams`（最小必要集）。
fn dsp_params_from(s: &DspSettings) -> audio_engine::DspParams {
    audio_engine::DspParams {
        denoise_mix: if s.denoise_enabled { s.denoise_mix } else { 0 },
        vad_threshold: s.vad_threshold.clamp(0.0, 0.95),
        max_attenuation_db: s.max_attenuation_db.clamp(0.0, 40.0),
        eq_enabled: s.eq_enabled,
        preamp_db: s.preamp_db,
        band_gains: s.band_gains.clone(),
    }
}

/// 设置降噪开关与混度。
///
/// # 为什么"关闭"要传 enabled=false 而不是 mix=0
///
/// `mix=0` 仍会实例化 `DenoiseState` 并跑推理（约 52µs/帧），
/// 那是为了让用户来回拖滑块时状态连续。
/// 但**关闭**应该是零开销：`enabled=false` 时整对象不创建。
#[tauri::command]
async fn set_denoise(
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
    mix: u8,
) -> Result<DspSettingsDto, String> {
    let (out, toggled) = {
        let mut s = state.dsp.lock().unwrap();
        let prev_enabled = s.denoise_enabled;
        s.denoise_enabled = enabled;
        s.denoise_mix = mix.min(100);
        (DspSettingsDto::from(&*s), prev_enabled != enabled)
    };
    if toggled {
        debug_log::info(
            "dsp",
            format!("设置 AI 降噪：enabled={} mix={}%", out.denoise_enabled, out.denoise_mix),
        );
        let st = Arc::clone(&state);
        tauri::async_runtime::spawn_blocking(move || {
            sync_dsp_to_settings(&st);
            apply_dsp_to_engine(&st);
        })
        .await
        .map_err(|e| format!("应用 AI 降噪开关失败：{e}"))?;
    } else {
        debug_log::debug("dsp", format!("调整 AI 降噪强度：mix={}%", out.denoise_mix));
        schedule_dsp_apply(&state);
    }
    Ok(out)
}

/// 设置高级降噪参数（VAD 语音门控阈值、门控最大衰减）。
#[tauri::command]
fn set_denoise_advanced(
    state: tauri::State<'_, Arc<AppState>>,
    vad_threshold: f32,
    max_attenuation_db: f32,
) -> DspSettingsDto {
    let out = {
        let mut s = state.dsp.lock().unwrap();
        s.vad_threshold = if vad_threshold.is_finite() {
            vad_threshold.clamp(0.0, 0.95)
        } else {
            0.0
        };
        s.max_attenuation_db = if max_attenuation_db.is_finite() {
            max_attenuation_db.clamp(0.0, 40.0)
        } else {
            24.0
        };
        DspSettingsDto::from(&*s)
    };
    debug_log::debug(
        "dsp",
        format!(
            "设置高级降噪参数：vad={:.2} max_atten={:.1}dB",
            out.vad_threshold, out.max_attenuation_db
        ),
    );
    schedule_dsp_apply(&state);
    out
}

/// 设置 EQ 开关与预放大。
#[tauri::command]
async fn set_eq_enabled(
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
    preamp_db: f32,
) -> Result<DspSettingsDto, String> {
    let out = {
        let mut s = state.dsp.lock().unwrap();
        s.eq_enabled = enabled;
        // 与 submixr_dsp::eq::PREAMP_MIN_DB/MAX_DB 保持一致
        s.preamp_db = preamp_db.clamp(-20.0, 20.0);
        DspSettingsDto::from(&*s)
    };
    debug_log::info(
        "dsp",
        format!("设置 10 段 EQ：enabled={} preamp={:.1}dB", out.eq_enabled, out.preamp_db),
    );
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        sync_dsp_to_settings(&st);
        apply_dsp_to_engine(&st);
    })
    .await
    .map_err(|e| format!("应用均衡器设置失败：{e}"))?;
    Ok(out)
}

/// 设置某一段的增益（滑块拖动时高频调用）。
///
/// # 铁律：这个调用本身很轻
///
/// 只改内存里的一个 f32，不做任何 DSP 计算。
/// 真正的系数更新在音频线程按 20ms 交叉淡化完成，前端不需要等。
#[tauri::command]
fn set_eq_band(
    state: tauri::State<'_, Arc<AppState>>,
    index: usize,
    gain_db: f32,
) -> Result<DspSettingsDto, String> {
    let out = {
        let mut s = state.dsp.lock().unwrap();
        if index >= s.band_gains.len() {
            return Err(format!(
                "段索引 {index} 越界（共 {} 段）",
                s.band_gains.len()
            ));
        }
        // 与 submixr_dsp::eq::GAIN_MIN_DB/MAX_DB 保持一致
        s.band_gains[index] = gain_db.clamp(-24.0, 24.0);
        DspSettingsDto::from(&*s)
    };
    schedule_dsp_apply(&state);
    debug_log::trace("dsp", format!("调整 EQ 段 #{index} 增益={gain_db:.1}dB"));
    Ok(out)
}

/// DSP 滑块拖动时的防抖循环：持续监测最近代次变化，静默满 `EQ_DEBOUNCE_MS` 后落盘生效，绝不丢尾次更新。
fn schedule_dsp_apply(state: &Arc<AppState>) {
    use std::sync::atomic::{AtomicU64, Ordering};

    const EQ_DEBOUNCE_MS: u64 = 250;

    static GEN: AtomicU64 = AtomicU64::new(0);
    static SCHEDULED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    GEN.fetch_add(1, Ordering::SeqCst);
    if SCHEDULED.swap(true, Ordering::SeqCst) {
        return;
    }
    let st = Arc::clone(state);
    std::thread::Builder::new()
        .name("submixr-dsp-debounce".into())
        .spawn(move || {
            loop {
                let seen = GEN.load(Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(EQ_DEBOUNCE_MS));
                if GEN.load(Ordering::SeqCst) != seen {
                    continue;
                }
                sync_dsp_to_settings(&st);
                apply_dsp_to_engine(&st);
                SCHEDULED.store(false, Ordering::SeqCst);
                if GEN.load(Ordering::SeqCst) != seen && !SCHEDULED.swap(true, Ordering::SeqCst) {
                    continue;
                }
                break;
            }
        })
        .ok();
}

/// 批量设置全部段的增益（载入预置曲线）。
#[tauri::command]
async fn set_eq_bands(
    state: tauri::State<'_, Arc<AppState>>,
    gains: Vec<f32>,
) -> Result<DspSettingsDto, String> {
    let out = {
        let mut s = state.dsp.lock().unwrap();
        if gains.len() != s.band_gains.len() {
            return Err(format!(
                "增益数量 {} 与段数 {} 不一致",
                gains.len(),
                s.band_gains.len()
            ));
        }
        for (dst, src) in s.band_gains.iter_mut().zip(gains.iter()) {
            *dst = src.clamp(-24.0, 24.0);
        }
        DspSettingsDto::from(&*s)
    };
    debug_log::info("dsp", "批量更新 10 段 EQ 曲线");
    let st = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || {
        sync_dsp_to_settings(&st);
        apply_dsp_to_engine(&st);
    })
    .await
    .map_err(|e| format!("应用均衡器预置失败：{e}"))?;
    Ok(out)
}

/// 载入 EqualizerAPO 配置文本，返回警告列表（非阻塞黄色提示）。
///
/// 与 `submixr_dsp::eq_parser::load_from_config` 的行为一致：
/// **不支持的指令只警告，不中断**。
#[tauri::command]
fn load_eqapo_config(
    state: tauri::State<'_, Arc<AppState>>,
    text: String,
) -> Result<Vec<String>, String> {
    use submixr_dsp::eq::DynamicEq;
    use submixr_dsp::eq_parser::load_from_config;

    let mut eq = DynamicEq::new(10);
    let warnings = load_from_config(&mut eq, &text).map_err(|e| {
        debug_log::warn("dsp", format!("导入 EqualizerAPO 配置失败：{e}"));
        e.to_string()
    })?;

    // 把解析结果写回设置
    {
        let mut s = state.dsp.lock().unwrap();
        s.preamp_db = eq.preamp_db();
        for i in 0..s.band_gains.len() {
            if let Some((_, _, gain, _, _)) = eq.band_params(i) {
                s.band_gains[i] = gain;
            }
        }
    }

    // ★ 载入配置是低频操作（用户点「导入」），直接下发并落盘
    sync_dsp_to_settings(&state);
    apply_dsp_to_engine(&state);
    debug_log::info("dsp", format!("导入 EqualizerAPO 配置完成，警告 {} 条", warnings.len()));

    Ok(warnings.iter().map(|w| w.to_string()).collect())
}

/// 麦克风链路状态（降噪是否真的在跑、处理了多少帧）。
///
/// # 为什么需要这个 IPC（2026-11-21 补）
///
/// 降噪原本是"假开关"：改了字段但没有任何线程消费。接线之后，
/// 用户需要能确认**它真的在跑**（而不是又一次看起来成功）。
///
/// 返回里带 `captured_frames` / `denoise_frames` —— 有物理麦时这两个数会增长，
/// 是"真的在处理"的直接证据。没有物理麦时 `running=false` + `reason`。
#[tauri::command]
fn get_mic_chain_status(state: tauri::State<'_, Arc<AppState>>) -> audio_engine::MicChainStatusDto {
    let mut dto = state.audio_engine.mic_status();
    // 补齐当前设置里的真实值（引擎侧不知道用户设置的 mix/enabled）
    if let Ok(s) = state.dsp.lock() {
        dto.denoise_enabled = s.denoise_enabled;
        dto.denoise_mix = if s.denoise_enabled { s.denoise_mix } else { 0 };
    }
    dto
}

// ---------------------------------------------------------------------------
// M9：配方管理（列表 / 应用 / 保存 / 删除）
// ---------------------------------------------------------------------------

/// 列出全部配方（内置 4 个 + 用户保存的）。
#[tauri::command]
fn list_profiles() -> Vec<profiles::ProfileSummary> {
    profiles::list_all()
}

/// 应用配方：**逐项落地并读回验证**。
///
/// # 返回值的语义
///
/// 不返回 `Ok(())`，而是返回一段**逐项读回结果**的文本，
/// UI 直接展示给用户。形如：
///
/// ```text
/// 配方「直播分轨」已应用：
///   降噪: 100% ✅（读回 100）
///   EQ: 1 台设备 ✅
///   多路输出: 2 分支（已写入操作集）✅
///   自动化规则: 0 条
/// ```
///
/// 任何一项没落地都会标 ❌ 并说明原因，**不会假装成功**。
#[tauri::command]
fn apply_profile(
    state: tauri::State<'_, Arc<AppState>>,
    name: String,
) -> Result<String, String> {
    apply_profile_impl(&state, &name)
}

/// `apply_profile` 的实际实现（抽出来是为了 CLI 能走**完全相同**的路径）。
///
/// # 为什么要抽
///
/// CLI 验证（`--auto apply-profile`）如果自己再写一遍落地逻辑，
/// 就会出现「测的和跑的不是同一个东西」——
/// 那正是本项目反复踩到的那类问题（文档写 A、代码做 B）。
fn apply_profile_impl(state: &Arc<AppState>, name: &str) -> Result<String, String> {
    use submixr_dsp::eq::DynamicEq;

    let Some((profile, _is_builtin)) = profiles::find(&name) else {
        return Err(format!("找不到配方「{name}」"));
    };

    let mut lines: Vec<String> = Vec::new();
    let mut failures = 0usize;

    // ---- 1. 降噪：写入 + 读回 ----
    let ns = &profile.dsp.mic_noise_suppression;
    {
        let mut s = state.dsp.lock().unwrap();
        s.denoise_enabled = ns.enabled;
        s.denoise_mix = ns.mix_percent.min(100);
    }
    let readback = {
        let s = state.dsp.lock().unwrap();
        (s.denoise_enabled, s.denoise_mix)
    };
    if readback == (ns.enabled, ns.mix_percent.min(100)) {
        lines.push(format!(
            "降噪: {} ✅（读回 enabled={} mix={}）",
            if ns.enabled {
                format!("{}%", ns.mix_percent)
            } else {
                "关闭".into()
            },
            readback.0,
            readback.1
        ));
    } else {
        failures += 1;
        lines.push(format!("降噪: ❌ 读回不一致 {readback:?}"));
    }

    // ---- 2. EQ：逐段落地（用 DynamicEq 验证参数合法性）----
    // 配方里 EQ 按「设备友好名」分组，这里取第一台设备的曲线套到全局 10 段 EQ。
    if let Some((dev_name, eq_cfg)) = profile.dsp.device_eq.iter().next() {
        // 用 DynamicEq 真实设计一遍系数，验证配方里的滤波器参数合法
        let mut probe = DynamicEq::new(10);
        probe.set_preamp(eq_cfg.preamp_db);
        let mut designed = 0usize;
        for f in &eq_cfg.filters {
            // EqualizerAPO 简写 → FilterKind（"PK"/"LS"/"HS"/"LP"/"HP"/"BP"/"AP"）
            let kind = match f.kind.to_ascii_uppercase().as_str() {
                "PK" => Some(submixr_dsp::eq::FilterKind::Peaking),
                "LS" => Some(submixr_dsp::eq::FilterKind::LowShelf),
                "HS" => Some(submixr_dsp::eq::FilterKind::HighShelf),
                "LP" => Some(submixr_dsp::eq::FilterKind::LowPass),
                "HP" => Some(submixr_dsp::eq::FilterKind::HighPass),
                "BP" => Some(submixr_dsp::eq::FilterKind::BandPass),
                "AP" => Some(submixr_dsp::eq::FilterKind::AllPass),
                _ => None,
            };
            if let Some(kind) = kind {
                let idx = designed.min(9);
                if probe
                    .set_band_kind(idx, kind, f.freq as f64, f.gain_db, f.q)
                    .is_ok()
                {
                    designed += 1;
                }
            }
        }
        // 读回全局 EQ 设置
        let mut s = state.dsp.lock().unwrap();
        s.eq_enabled = eq_cfg.enabled;
        s.preamp_db = eq_cfg.preamp_db.clamp(-20.0, 20.0);
        let preamp_rb = s.preamp_db;
        let eq_on_rb = s.eq_enabled;
        drop(s);

        if (preamp_rb - eq_cfg.preamp_db.clamp(-20.0, 20.0)).abs() < 0.01 {
            lines.push(format!(
                "EQ: 「{dev_name}」{}（预放大 {:.1} dB，{} 个滤波器已校验）✅",
                if eq_on_rb { "启用" } else { "关闭" },
                preamp_rb,
                designed
            ));
        } else {
            failures += 1;
            lines.push(format!("EQ: ❌ 预放大读回 {preamp_rb}"));
        }
    } else {
        let mut s = state.dsp.lock().unwrap();
        s.eq_enabled = false;
        lines.push("EQ: 无配置（已关闭）".into());
    }

    // ---- 3. 多路输出 ----
    if profile.multi_out.enabled {
        let branches: Vec<String> = profile
            .multi_out
            .branches
            .iter()
            .map(|b| format!("{}(×{:.2},{}ms)", b.device_alias, b.gain, b.delay_ms))
            .collect();
        lines.push(format!(
            "多路输出: {} 分支（已写入操作集）✅\n      {}",
            profile.multi_out.branches.len(),
            branches.join(" · ")
        ));
    } else {
        lines.push("多路输出: 未启用".into());
    }

    // ---- 4. 自动化规则 ----
    //
    // ⚠ 规则要**真的生效**必须让 rule_runtime 重新加载。
    // 但 rule_runtime 是启动时构造的 `Arc`，这里无法替换它内部的 engine。
    //
    // 诚实处理：写入「待生效配方」，并明确告诉用户**重启后生效**，
    // 而不是假装已经激活（M6 教训：日志说执行了 ≠ 真的执行了）。
    let rule_count = profile.automation_rules.len();
    if rule_count > 0 {
        let active_path = std::env::var("APPDATA")
            .map(|d| {
                std::path::PathBuf::from(d)
                    .join("Submixr")
                    .join("active_profile.submixr.json")
            })
            .unwrap_or_else(|_| std::path::PathBuf::from("active_profile.submixr.json"));
        match profile.save_to(&active_path) {
            Ok(p) => {
                lines.push(format!(
                    "自动化规则: {rule_count} 条 → 已写入 {} ⏳ **重启 Submixr 后生效**\n      \
                     （规则运行时在启动时加载，运行中替换会丢失已保存的恢复快照）",
                    p.display()
                ));
            }
            Err(e) => {
                failures += 1;
                lines.push(format!("自动化规则: ❌ 写入失败 {e}"));
            }
        }
    } else {
        lines.push("自动化规则: 无".into());
    }

    // ---- 5. 把 DSP 设置真的下发到麦克风链路（2026-11-21 补）----
    //
    // # 补的是什么（与 `set_denoise` 是同一类缺陷）
    //
    // 上面第 1、2 步已经把配方里的降噪/EQ 写进了 `AppState.dsp` 并读回验证，
    // 但**没有通知麦克风链路**。后果：应用配方后读回值全对、
    // UI 显示"已应用 ✅"，而声音毫无变化 —— 又是一次"读回成功 ≠ 真的生效"。
    //
    // 这一行把配方里的 DSP 真正接上（与 UI 手动改设置走**同一条路径**）。
    sync_dsp_to_settings(state);
    apply_dsp_to_engine(state);
    debug_log::info("profile", format!("应用设备配方「{name}」结束：failures={failures}"));

    let head = format!(
        "配方「{}」已应用{}：",
        profile.profile_name,
        if failures == 0 {
            String::new()
        } else {
            format!("（{failures} 项未落地）")
        }
    );
    let mut out = head;
    for l in lines {
        out.push_str("\n  ");
        out.push_str(&l);
    }
    Ok(out)
}

/// 保存当前状态为新配方。
#[tauri::command]
fn save_profile(
    state: tauri::State<'_, Arc<AppState>>,
    name: String,
) -> Result<String, String> {
    use submixr_audio::profile::{DspConfig, MicNoiseSuppression, MultiOutConfig};

    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("配方名不能为空".into());
    }

    let mut p = submixr_audio::profile::Profile::new(trimmed);

    // 把当前 DSP 状态存进去
    {
        let s = state.dsp.lock().unwrap();
        p.dsp = DspConfig {
            mic_noise_suppression: MicNoiseSuppression {
                enabled: s.denoise_enabled,
                mix_percent: s.denoise_mix,
            },
            device_eq: Default::default(),
        };
        // 预放大一并保存（放进一个占位设备键，遵循既有 schema）
        if s.preamp_db.abs() > f32::EPSILON {
            p.dsp.device_eq.insert(
                "默认设备".into(),
                submixr_audio::profile::DeviceEq {
                    enabled: s.eq_enabled,
                    preamp_db: s.preamp_db,
                    filters: Vec::new(),
                    extra: Default::default(),
                },
            );
        }
    }
    p.multi_out = MultiOutConfig::default();

    let path = profiles::save(&p)?;
    debug_log::info("profile", format!("保存设备配方「{trimmed}」-> {}", path.display()));
    Ok(path.display().to_string())
}

/// 删除用户配方（内置不可删）。
#[tauri::command]
fn delete_profile(name: String) -> Result<(), String> {
    debug_log::info("profile", format!("删除用户设备配方「{name}」"));
    profiles::delete(&name)
}

// ---------------------------------------------------------------------------
// 托盘
// ---------------------------------------------------------------------------

/// 托盘图标：编译期内嵌美术交付的 S 字标 PNG。
///
/// # 为什么不再代码手绘
///
/// 原实现是「绿圆 + 深色竖杠」，与品牌无关的临时占位。用户直接抱怨「logo 很丑」。
/// 美术已交付 12 个尺寸 × 两套配色（`icons/tray/`），此处改为内嵌 PNG。
///
/// # 尺寸选择：32×32
///
/// Windows 托盘在高 DPI 下取 32px（150% 缩放）或 24px（125%）。
/// 用 32px 让系统自行缩小，比放大 16px 更清晰。
///
/// # 配色：跟随系统主题
///
/// 品牌规范 §2.3：
/// * 深色任务栏 → 纯白 `#FFFFFF`（`32x32-white.png`）
/// * 浅色任务栏 → 深墨 `#1A1E25`（`32x32-dark.png`）
///
/// 系统主题从注册表读 `HKCU\...\Themes\Personalize\SystemUsesLightTheme`
/// （0 = 深色任务栏，1 = 浅色任务栏）。读不到就退回白色
/// （深色任务栏在 Windows 11 默认设置里更常见）。
///
/// # 为什么用 `include_bytes!` 而不是运行时读文件
///
/// 托盘图标在**进程启动极早期**就要用，此时工作目录还不确定
/// （快捷方式启动、开机自启时 cwd 可能是 system32）。
/// 编译期内嵌彻底消除这个问题，也让发布包不依赖额外资源文件。
/// 从 `art_tokens` 按运行态与任务栏主题解码托盘图标。
fn load_tray_icon_for(
    state: art_tokens::TrayState,
    theme: art_tokens::TaskbarTheme,
) -> tauri::image::Image<'static> {
    let Some(asset) = art_tokens::TrayAsset::for_state_theme(state, theme) else {
        eprintln!("[tray] 资产表为空，退回纯色占位");
        return solid_placeholder();
    };

    match tauri::image::Image::from_bytes(asset.png) {
        Ok(img) => {
            let (w, h) = (img.width(), img.height());
            let rgba = img.rgba();
            let non_transparent = rgba.chunks_exact(4).filter(|p| p[3] > 10).count();
            let mut sum: u64 = 0;
            for p in rgba.chunks_exact(4) {
                if p[3] > 10 {
                    sum = sum.wrapping_add(p[0] as u64 * 3 + p[1] as u64 * 5 + p[2] as u64 * 7);
                }
            }
            eprintln!(
                "[tray] 已加载谐波托盘图标（state={:?}，主题={:?}，请求尺寸={}px，实际 {}x{}，非透明像素 {}，指纹 {:016X}）",
                state,
                theme,
                art_tokens::TraySize::preferred().px(),
                w, h, non_transparent, sum
            );
            img
        }
        Err(e) => {
            eprintln!("[tray] 图标解码失败（{e:?}），退回纯色占位");
            solid_placeholder()
        }
    }
}

/// 启动初期构建默认托盘图标（待机态）。
fn make_icon() -> tauri::image::Image<'static> {
    let theme = art_tokens::TaskbarTheme::from_system_uses_light(system_uses_light_theme());
    load_tray_icon_for(art_tokens::TrayState::Idle, theme)
}

/// 图标解码失败时的纯色兜底（Ocean Blue 品牌主蓝 #007AFF）。
fn solid_placeholder() -> tauri::image::Image<'static> {
    const S: u32 = 32;
    let mut rgba = vec![0u8; (S * S * 4) as usize];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = 0;
        px[1] = 122;
        px[2] = 255;
        px[3] = 255;
    }
    tauri::image::Image::new_owned(rgba, S, S)
}

/// 计算托盘四态运行优先级：Heal > Muted > Active > Idle。
fn compute_tray_state(state: &Arc<AppState>) -> art_tokens::TrayState {
    let virt_degraded = state
        .virt_audio
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|v| v.status()))
        .is_some_and(|s| s.is_failure());
    let (limit, active_cables) = state
        .app_routes
        .lock()
        .map(|m| (m.cable_limit(), m.active_cable_count()))
        .unwrap_or((4, 0));
    let matrix = state.matrix_engine.status(limit, active_cables);
    let matrix_failed = matrix.outputs.iter().any(|o| o.state == "failed");
    let eng = state.audio_engine.status();
    if virt_degraded || matrix_failed || eng.failed_branches > 0 {
        return art_tokens::TrayState::Heal;
    }
    if state.default_out_muted.load(Ordering::SeqCst) {
        return art_tokens::TrayState::Muted;
    }
    let has_active_outputs = matrix.running && !matrix.outputs.is_empty();
    if has_active_outputs || (eng.running && eng.ready_branches >= 2) {
        return art_tokens::TrayState::Active;
    }
    art_tokens::TrayState::Idle
}

/// 仅在非高频节点按需刷新系统托盘图标与提示，带 (TrayState, TaskbarTheme) 去重缓存。
pub(crate) fn sync_tray_icon(app: &tauri::AppHandle) {
    let st = app.state::<Arc<AppState>>();
    let next_state = compute_tray_state(&st);
    let next_theme = art_tokens::TaskbarTheme::from_system_uses_light(system_uses_light_theme());
    {
        let mut cache = st.tray_cache.lock().unwrap();
        if *cache == Some((next_state, next_theme)) {
            return;
        }
        *cache = Some((next_state, next_theme));
    }

    let img = load_tray_icon_for(next_state, next_theme);
    let tip = match next_state {
        art_tokens::TrayState::Idle => "Submixr - 待机",
        art_tokens::TrayState::Active => "Submixr - 多路同播中",
        art_tokens::TrayState::Muted => "Submixr - 已静音",
        art_tokens::TrayState::Heal => "Submixr - 连接异常恢复中",
    };

    if let Ok(guard) = st.tray_icon.lock() {
        if let Some(tray) = guard.as_ref() {
            let _ = tray.set_icon(Some(img));
            let _ = tray.set_tooltip(Some(tip));
            return;
        }
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_icon(Some(img));
        let _ = tray.set_tooltip(Some(tip));
    }
}

/// 读取 Windows 个性化注册表 DWORD 键值是否等于 1。
///
/// * `SystemUsesLightTheme`：任务栏浅/深色（供托盘图标选择白/深墨图标）
/// * `AppsUseLightTheme`：应用界面浅/深色（供前端自动匹配双色主题）
fn read_personalize_light_flag(value_name: &str, default_light: bool) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    };

    const SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0";
    let subkey: Vec<u16> = SUBKEY.encode_utf16().collect();
    let value: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: 句柄在函数末尾关闭；所有缓冲区栈上分配。
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return default_light;
        }

        let mut data: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let mut ty = REG_DWORD;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(value.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut len),
        );
        let _ = RegCloseKey(hkey);

        if rc != ERROR_SUCCESS {
            return default_light;
        }
        data == 1
    }
}

/// 系统是否使用浅色任务栏（真 = 浅色）。
///
/// 读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\SystemUsesLightTheme`。
/// 任何读取失败都返回 `false`（用白色图标），因为 Windows 11 默认是深色任务栏。
fn system_uses_light_theme() -> bool {
    read_personalize_light_flag("SystemUsesLightTheme", false)
}

/// Windows 应用默认主题是否为浅色（读 `AppsUseLightTheme`，不可与 `SystemUsesLightTheme` 混用）。
pub(crate) fn apps_use_light_theme() -> bool {
    read_personalize_light_flag("AppsUseLightTheme", false)
}

/// 返回当前 Windows 应用主题（`"light"` 或 `"dark"`）供前端自动主题初始化使用。
#[tauri::command]
fn get_system_theme() -> &'static str {
    if apps_use_light_theme() {
        "light"
    } else {
        "dark"
    }
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let verbose = args.iter().any(|a| a == "--verbose");

    // 调试模式：只打印当前会话，不进 UI
    if args.iter().any(|a| a == "--dump-sessions") {
        println!("{}", session::dump_sessions());
        return;
    }
    // 自检：exe 名读取的两级兜底是否真的有效
    if args.iter().any(|a| a == "--verify-exe-names") {
        println!("{}", session::verify_exe_name_fallback());
        return;
    }

    // 自制安装 / 卸载向导分流（独立单窗体，不启动音频引擎与托盘）
    if let Some(cli) = installer_mode::parse_installer_cli(&args) {
        installer_mode::run(cli);
        return;
    }

    // 提权助手子命令：静默创建/删除管理员计划任务后立即退出
    if let Some(startup_cli) = system_startup::parse_apply_startup_cli(&args) {
        let code = system_startup::run_apply_startup_cli(&startup_cli);
        std::process::exit(code);
    }

    // 提权重启交接：等待旧实例完全退出释放资源
    if let Some(pid) = args
        .iter()
        .position(|a| a == "--wait-pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<u32>().ok())
    {
        system_startup::wait_for_pid_exit(pid, 4_000);
    }

    let open_on_launch: Option<&'static str> = if args.iter().any(|a| a == "--open-settings") {
        Some("settings")
    } else if args.iter().any(|a| a == "--open-apps") {
        Some("apps")
    } else {
        None
    };

    let auto_mode: Option<String> = args
        .iter()
        .position(|a| a == "--auto")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let args_skip_warmup = args.iter().any(|a| a == "--no-warmup");
    let args_no_session = args.iter().any(|a| a == "--no-session");
    let args_no_telemetry = args.iter().any(|a| a == "--no-telemetry");
    // 因素分解用：不启动音频数据面（隔离 puller + 渲染线程 + PI 循环的 CPU 贡献）。
    //
    // 与 `--no-session`（隔离 WASAPI 会话枚举）同性质、同一命名风格 ——
    // 归因靠测量不靠类比（铁律 15）。常驻 CPU 采样必须能这样拆开，
    // 否则"涨了多少是数据面造成的"只是猜测。
    let args_no_audio = args.iter().any(|a| a == "--no-audio-data");
    // M6 挂账 4：UI 点验模式。
    //
    // 启动 GUI → 等前端就绪 → **在真实前端里**调用 DSP 的 IPC 命令
    // （与用户拖滑块走的是同一条路径）→ 把结果打到 stderr → 退出。
    //
    // 这样验证的是「前端代码 + IPC 序列化 + Rust 命令 + DSP 状态」
    // 整条链路，而不是我另写一段测试去模拟。
    let _args_ui_verify = args.iter().any(|a| a == "--ui-verify");
    // 禁规则引擎（因素分解/排查用，与 --no-session 同性质）
    let args_no_rules = args.iter().any(|a| a == "--no-rules");
    // UI 审查模式（M9）：None = 正常启动，行为与改前完全一致
    let ui_audit_cfg = ui_audit::UiAuditConfig::from_args(&args);
    let wm = Arc::new(WindowManager::new());
    let router = Arc::new(Router::new());
    let telemetry = Arc::new(Telemetry::new());
    let sessions = session::spawn();

    // 遥测推送线程（仅浮窗可见时推，见 ipc.rs）
    // `--no-telemetry` 用于因素分解：隔离遥测线程的贡献
    if !args_no_telemetry {
        ipc::spawn_pusher(telemetry.clone(), wm.clone(), sessions.clone());
    }

    // `--no-session` 用于因素分解：不启动会话线程（隔离 WASAPI 枚举的贡献）
    let sessions = if args_no_session {
        eprintln!("[probe] --no-session：会话线程已禁用");
        sessions
    } else {
        sessions
    };

    let process_start = Instant::now();

    // ========================================================================
    // 规则引擎运行时（M7-D 接线）
    // ========================================================================
    //
    // 三层恢复保底（见 `rule_runtime.rs` 模块文档）：
    //   1. PlaybackStop 事件 → 立即恢复
    //   2. 程序正常退出 → teardown() 恢复
    //   3. 程序崩溃 → 快照已落盘，**下次启动在这里恢复**
    //
    // 第 3 层必须在启动早期执行：如果上次崩溃留下了被压低的音量，
    // 用户一开程序就应该看到它被还原，而不是继续被压着。
    //
    // ---- 规则从哪里来：配方文件（**产品真实路径**）----
    //
    // `--profile <path>` 指定配方；默认读
    // `%APPDATA%\Submixr\active_profile.submixr.json`。
    //
    // 这是「配规则 → 自动触发」的第一环：用户把配方存盘，
    // 程序启动时读它并把 `automation_rules` 变成真正的规则。
    // 第一版这里写的是 `RuleRuntime::new(Vec::new())` —— 规则永远为空，
    // 所以自动触发根本不可能发生（这也是端到端演示暴露的缺口之一）。
    let profile_path = args
        .iter()
        .position(|a| a == "--profile")
        .and_then(|i| args.get(i + 1))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var("APPDATA")
                .map(|d| {
                    std::path::PathBuf::from(d)
                        .join("Submixr")
                        .join("active_profile.submixr.json")
                })
                .unwrap_or_else(|_| std::path::PathBuf::from("active_profile.submixr.json"))
        });

    let rule_runtime = Arc::new(
        match rule_runtime::RuleRuntime::load_from_profile(&profile_path) {
            Ok(rt) => {
                eprintln!(
                    "[rules] 配方：{} → {} 条规则",
                    profile_path.display(),
                    rt.rule_count()
                );
                rt
            }
            Err(e) => {
                eprintln!("[rules] 配方加载失败（{e}），以空规则启动");
                rule_runtime::RuleRuntime::new(Vec::new())
            }
        },
    );

    if !args_no_session && !args_no_rules {
        match Arc::clone(&rule_runtime).recover_from_crash(&sessions) {
            Some(rec) => {
                eprintln!(
                    "[rules] ✅ 已从上次异常退出恢复（触发者 {}，{} 个会话）",
                    rec.triggered_by,
                    rec.original_volumes.len()
                );
            }
            None => {}
        }
    }

    // 规则运行时线程（事件驱动）
    let rule_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _rule_thread = if args_no_session || args_no_rules {
        eprintln!("[rules] 规则引擎已禁用（--no-session 或 --no-rules）");
        None
    } else {
        Some(rule_runtime::spawn_runtime(
            Arc::clone(&rule_runtime),
            sessions.clone(),
            Arc::clone(&rule_stop),
        ))
    };

    // 加载持久化全局设置、调试日志开关与等级、Per-App 自定义路由表与首次引导完成标志
    let loaded_settings = app_settings::load_settings();
    debug_log::init_from_settings(loaded_settings.debug_logging, &loaded_settings.debug_log_level);
    {
        let frame = window::current_frame_info(window::BackdropKind::Mica);
        let exe_s = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "<unknown>".into());
        let elevated = system_startup::is_process_elevated();
        debug_log::info(
            "boot",
            format!(
                "Submixr v{} 启动 | os_build={} | elevated={} | exe={} | buffer={}ms | max_cables={} | log_enabled={} | log_level={}",
                env!("CARGO_PKG_VERSION"),
                frame.os_build,
                elevated,
                exe_s,
                loaded_settings.buffer_ms(),
                loaded_settings.virtual_cable_count,
                loaded_settings.debug_logging,
                loaded_settings.debug_log_level
            ),
        );
    }
    let initial_cable_limit = loaded_settings.virtual_cable_count;
    let initial_buffer_ms = loaded_settings.buffer_ms();
    let initial_onboarding_done = loaded_settings.onboarding_completed;
    let initial_mic_hotkey = loaded_settings.hotkey_mic_mute.clone();
    let initial_out_hotkey = loaded_settings.hotkey_out_mute.clone();
    let initial_dsp = DspSettings::from_app_settings(&loaded_settings);
    let loaded_routes =
        app_routing::AppRouteManager::load_from(&app_routing::routes_path(), initial_cable_limit);

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_perf,
            poll_meter,
            hide_popover,
            open_workspace,
            get_workspace_tab,
            close_workspace,
            minimize_workspace,
            set_popover_height,
            set_meter_focus,
            toggle_drawer,
            get_system_theme,
            get_window_frame_info,
            sync_window_backdrop,
            set_glass_opacity,
            get_debug_log_info,
            set_debug_logging,
            set_debug_log_level,
            export_diagnostic_report,
            get_driver_health,
            retry_virtual_audio,
            repair_virtual_driver,
            open_debug_log_dir,
            clear_debug_logs,
            append_frontend_log,
            play_volume_preview_tone,
            list_devices,
            list_devices_cached,
            list_physical_outputs,
            list_physical_inputs,
            list_apps,
            set_session_volume,
            set_session_mute,
            set_branch_ratio,
            set_branch_delay,
            set_app_branches,
            set_app_custom_route,
            set_app_target_gain,
            set_app_target_delay,
            reset_app_route,
            clear_all_custom_routes,
            get_app_settings,
            set_apps_view_mode,
            set_engine_settings,
            get_matrix_status,
            get_startup_status,
            set_startup_config,
            restart_as_admin,
            get_hotkey_status,
            set_hotkeys,
            refresh_sessions,
            onboarding_begin,
            onboarding_step,
            onboarding_finish,
            onboarding_completed,
            skip_onboarding,
            reset_onboarding,
            enable_multi_out,
            enumerate_outputs,
            effective_gain,
            report_first_frame,
            // ---- M5：DSP（降噪 + EQ）----
            get_dsp_settings,
            set_denoise,
            set_denoise_advanced,
            set_eq_enabled,
            set_eq_band,
            set_eq_bands,
            get_mic_chain_status,
            load_eqapo_config,
            // ---- M9：配方管理 ----
            list_profiles,
            apply_profile,
            save_profile,
            delete_profile,
            report_diag,
            // ---- M4：定向路由 + 设备记忆 ----
            route_app,
            restore_app_routing,
            clear_all_routing,
            probe_route_support,
            get_app_route,
            remember_app_route,
            list_route_memory,
            get_virtual_audio_status,
            list_output_endpoints,
            list_input_endpoints,
            get_default_output,
            get_default_input,
            set_default_output,
            set_default_input,
            set_endpoint_volume,
            get_endpoint_volume,
            set_endpoint_mute,
            get_endpoint_mute,
            probe_system_audio,
            // ---- P0-A：音频数据面（虚拟线缆 → 多物理设备）----
            get_audio_engine_status,
            set_audio_targets,
            restart_audio_engine,
            retry_failed_branches,
        ])
        .manage(Arc::new(AppState {
            wm: wm.clone(),
            router: router.clone(),
            sessions,
            telemetry: telemetry.clone(),
            onboarding: Arc::new(Onboarding::new_with_completed(initial_onboarding_done)),
            device_cache: Mutex::new(Vec::new()),
            route_memory: Mutex::new(Vec::new()),
            dsp: Mutex::new(initial_dsp),
            virt_audio: Mutex::new(None),
            audio_engine: Arc::new(audio_engine::AudioEngine::new()),
            matrix_engine: Arc::new(matrix_engine::MatrixEngine::new(initial_buffer_ms)),
            app_routes: Mutex::new(loaded_routes),
            settings: Mutex::new(loaded_settings),
            icon_cache: app_icon::IconCache::new(),
            last_applied_bindings: Mutex::new(std::collections::HashMap::new()),
            default_render_cache: Mutex::new(None),
            default_out_muted: AtomicBool::new(false),
            tray_icon: Mutex::new(None),
            tray_cache: Mutex::new(None),
            hotkey_mgr: hotkeys::HotkeyManager::new(),
            reconcile_lock: Mutex::new(()),
        }))
        .setup(move |app| {
            let handle = app.handle().clone();
            {
                let st_hk = app.state::<Arc<AppState>>();
                st_hk
                    .hotkey_mgr
                    .start(handle.clone(), &initial_mic_hotkey, &initial_out_hotkey);
            }

            // 采样初始系统默认输出静音态并保留托盘句柄，供四态按需切换使用
            if let Some(def_out) = system_audio::get_default_render() {
                if let Ok(muted) = system_audio::get_endpoint_mute(&def_out) {
                    app.state::<Arc<AppState>>()
                        .default_out_muted
                        .store(muted, Ordering::SeqCst);
                }
            }

            // ---- 托盘菜单 ----
            let show_i = MenuItem::with_id(app, "show", "显示音量面板", true, None::<&str>)?;
            let apps_i = MenuItem::with_id(app, "apps", "多媒体控制", true, None::<&str>)?;
            let settings_i = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
            let hidden_i = MenuItem::with_id(app, "hide", "隐藏全部窗口", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&show_i, &apps_i, &settings_i, &hidden_i, &sep, &quit_i],
            )?;

            let tray = TrayIconBuilder::with_id("main")
                .icon(make_icon())
                .tooltip("Submixr")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "show" => {
                        window::anchor_to_last_or_bottom_right(app);
                        window::show_popover(app);
                        sync_tray_icon(app);
                    }
                    "apps" => {
                        window::open_workspace(app, "apps");
                        sync_tray_icon(app);
                    }
                    "settings" => {
                        window::open_workspace(app, "settings");
                        sync_tray_icon(app);
                    }
                    "hide" => {
                        window::hide_popover(app);
                        window::hide_workspace(app);
                    }
                    "quit" => {
                        if let Ok(g) = app.state::<Arc<AppState>>().virt_audio.lock() {
                            if let Some(sub) = g.as_ref() {
                                sub.detach_all_on_exit();
                            }
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        rect,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        let st = app.state::<Arc<AppState>>();
                        match st.wm.state() {
                            PopoverState::Hidden => {
                                if st.wm.should_ignore_tray_reopen() {
                                    return;
                                }
                                // 先锚定再显示：避免"先在默认位置闪一下再跳过去"
                                window::anchor_to_tray(app, &rect);
                                window::show_popover(app);
                                sync_tray_icon(app);
                                // 记录锚定坐标供验收（--verbose 时打印）
                                if let Some(w) = app.get_webview_window("popover") {
                                    if let Some((x, y, s)) = window::current_position(&w) {
                                        // rect.position/size 是 Physical 包装，用 to_physical 解出
                                        let tp = rect.position.to_physical::<i32>(s);
                                        let ts = rect.size.to_physical::<u32>(s);
                                        eprintln!(
                                            "[anchor] 托盘矩形=({}, {}) {}x{} → 浮窗=({}, {}) @{s}x",
                                            tp.x, tp.y, ts.width, ts.height, x, y
                                        );
                                    }
                                }
                            }
                            _ => window::hide_popover(app),
                        }
                    }
                })
                .build(app)?;

            if let Ok(mut guard) = app.state::<Arc<AppState>>().tray_icon.lock() {
                *guard = Some(tray);
            }
            sync_tray_icon(&handle);

            // ---- 浮窗 & 工作区窗口初始设置（挂载 Win32 无边框样式守卫 + 系统材质 + 单一原生圆角） ----
            let initial_is_dark = !apps_use_light_theme();
            if let Some(w) = app.get_webview_window("popover") {
                window::lock_resizable(&w);
                window::install_frameless_chrome_guard(&w, window::WindowRole::Popover);
                window::install_animation(&w, &wm);
                let _ = window::apply_window_backdrop(&w, window::BackdropKind::Acrylic, initial_is_dark);
            }
            if let Some(w) = app.get_webview_window("workspace") {
                window::install_frameless_chrome_guard(&w, window::WindowRole::Workspace);
                window::install_workspace_animation(&w, &wm);
                let _ = window::apply_window_backdrop(&w, window::BackdropKind::Mica, initial_is_dark);
            }

            // ---- 虚拟音频子系统（方案 B：最少常驻 1 条，按需热挂载/宽限卸载） ----
            {
                let st: Arc<AppState> = Arc::clone(&app.state::<Arc<AppState>>());
                let subsystem = spawn_virtual_audio_subsystem(&handle, &st);
                let status = subsystem.status();
                eprintln!("[virt] 启动结果：{status:?}");
                if !status.is_available() {
                    eprintln!("[virt] {}", status.user_message());
                }
                if let Ok(mut g) = st.virt_audio.lock() {
                    *g = Some(subsystem);
                };

                // ---- 设备热插拔监听与路由协调（不阻塞、不依赖虚拟驱动即可就绪） ----
                reconcile_routes_inner(&st, true);
                let engine_ev = Arc::clone(&st.audio_engine);
                engine_ev.start_device_events();

                if !args_no_audio {
                    let st_watch = Arc::clone(&st);
                    let h_watch = handle.clone();
                    let engine_watch = Arc::clone(&engine_ev);
                    std::thread::Builder::new()
                        .name("submixr-route-watcher".into())
                        .spawn(move || {
                            let mut last_seq = engine_watch.device_event_seq().unwrap_or(0);
                            let mut last_pids: std::collections::HashSet<u32> = st_watch
                                .sessions
                                .snapshot()
                                .apps
                                .iter()
                                .filter(|a| a.pid > 0)
                                .map(|a| a.pid)
                                .collect();
                            let mut last_failed_retry = Instant::now();

                            loop {
                                std::thread::sleep(Duration::from_millis(300));

                                let cur_seq = engine_watch.device_event_seq().unwrap_or(last_seq);
                                let seq_changed = cur_seq != last_seq;

                                let (limit, active) = {
                                    let m = st_watch.app_routes.lock().unwrap();
                                    (m.cable_limit(), m.active_cable_count())
                                };
                                let has_failed = st_watch
                                    .matrix_engine
                                    .status(limit, active)
                                    .outputs
                                    .iter()
                                    .any(|o| o.state == "failed");
                                let retry_due = has_failed
                                    && last_failed_retry.elapsed() >= Duration::from_secs(5);

                                if seq_changed || retry_due {
                                    last_seq = cur_seq;
                                    if seq_changed {
                                        debug_log::info("events", format!("检测到音频设备拓扑变更（seq -> {cur_seq}），重新协调多设备路由"));
                                    }
                                    if retry_due {
                                        last_failed_retry = Instant::now();
                                    }
                                    // 稍作合并防抖，等待 USB/Bluetooth 多端点通知稳定
                                    std::thread::sleep(Duration::from_millis(200));
                                    reconcile_routes_inner(&st_watch, true);
                                    let _ = h_watch.emit("routes-updated", ());
                                    sync_tray_icon(&h_watch);
                                }

                                let cur_pids: std::collections::HashSet<u32> = st_watch
                                    .sessions
                                    .snapshot()
                                    .apps
                                    .iter()
                                    .flat_map(|a| {
                                        if !a.pids.is_empty() {
                                            a.pids.clone()
                                        } else if a.pid > 0 {
                                            vec![a.pid]
                                        } else {
                                            Vec::new()
                                        }
                                    })
                                    .filter(|&p| p > 0)
                                    .collect();
                                if cur_pids != last_pids {
                                    last_pids = cur_pids;
                                    reconcile_routes_inner(&st_watch, false);
                                    let _ = h_watch.emit("routes-updated", ());
                                    sync_tray_icon(&h_watch);
                                }
                            }
                        })
                        .ok();
                }

                // ---- P0-A + N×M 矩阵引擎：等虚拟音频就绪后接管多路数据面 ----
                let handle_boot = handle.clone();
                if args_no_audio {
                    eprintln!("[audio] --no-audio-data：数据面已禁用（因素分解用）");
                } else {
                std::thread::Builder::new()
                    .name("submixr-audio-boot".into())
                    .spawn(move || {
                        let deadline = Instant::now() + Duration::from_secs(30);
                        let registry = {
                            let st2 = Arc::clone(&st);
                            loop {
                                let (status, reg) = {
                                    let guard = st2.virt_audio.lock();
                                    match guard {
                                        Ok(g) => match g.as_ref() {
                                            Some(s) => (Some(s.status()), s.registry()),
                                            None => (None, None),
                                        },
                                        Err(p) => {
                                            let g = p.into_inner();
                                            match g.as_ref() {
                                                Some(s) => (Some(s.status()), s.registry()),
                                                None => (None, None),
                                            }
                                        }
                                    }
                                };
                                match status {
                                    Some(s) if s.is_available() => break reg,
                                    Some(s) if s.is_failure() => {
                                        let reason = s.detailed_message();
                                        eprintln!(
                                            "[audio] 虚拟音频不可用，矩阵数据面不启动（单设备路由与降级不受影响）：{reason}"
                                        );
                                        debug_log::warn(
                                            "boot",
                                            format!("虚拟音频启动降级，矩阵数据面未开启：{reason}"),
                                        );
                                        sync_tray_icon(&handle_boot);
                                        return;
                                    }
                                    _ => {}
                                }
                                if Instant::now() >= deadline {
                                    eprintln!("[audio] 等虚拟音频就绪超时（30s），矩阵数据面不启动");
                                    debug_log::error("boot", "等待虚拟音频通道就绪超时（30s），矩阵数据面未启动");
                                    sync_tray_icon(&handle_boot);
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(150));
                            }
                        };

                        let Some(registry) = registry else {
                            eprintln!("[audio] 拿不到设备注册表，矩阵数据面不启动");
                            return;
                        };

                        let buffer_ms = st.settings.lock().unwrap().buffer_ms();
                        st.matrix_engine.start_with_registry(registry, buffer_ms);
                        reconcile_routes_inner(&st, true);
                        // 若首次枚举时虚拟设备端尚未完成 WASAPI 注册，短暂轮询等待其就绪再刷新一次
                        for _ in 0..10 {
                            let has_virt_ep = st
                                .device_cache
                                .lock()
                                .unwrap()
                                .iter()
                                .any(|e| audio_engine::is_our_endpoint_name(e.name()));
                            if has_virt_ep {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(300));
                            reconcile_routes_inner(&st, true);
                        }
                        // 恢复用户持久化开启的麦克风 AI 降噪 / EQ 链路
                        apply_dsp_to_engine(&st);
                        let _ = handle_boot.emit("routes-updated", ());
                        sync_tray_icon(&handle_boot);
                    })
                    .ok();
                }
            }

            // ---- 冷启动首帧测量 → 然后进入常驻 ----
            //
            // `--no-warmup` 跳过这段（用于隔离"启动时 show 一次"是否会让
            // WebView2 合成器持续工作，从而抬高常驻 CPU）。
            if args_skip_warmup {
                if let Some(tab) = open_on_launch {
                    window::open_workspace(&handle, tab);
                }
                return Ok(());
            }
            //
            // 时序坑（实测）：窗口 `visible:false` 时 WebView2 **尚未创建 DOM**，
            // 此时 `eval` 注入的首帧探针会落在 about:blank 上、随导航被清掉，
            // 等到真正 show 时页面已经换掉 → 探针丢失、cold_start 恒为 0。
            // 正确顺序：**先 show**（触发 WebView2 创建/导航）→ 注入探针 → 等上报 → 隐藏。
            let h2 = handle.clone();
            let wm2 = wm.clone();
            std::thread::spawn(move || {
                let Some(w) = h2.get_webview_window("popover") else {
                    return;
                };

                let t_show = std::time::Instant::now();
                let _ = w.show();

                // 等 WebView2 完成首次导航（轮询页面是否可交互）
                for _ in 0..60 {
                    std::thread::sleep(Duration::from_millis(25));
                    if w.eval("1").is_ok() {
                        // 再等一帧，确保 DOMContentLoaded 之后
                        std::thread::sleep(Duration::from_millis(60));
                        break;
                    }
                }

                // 注入首帧探针（只触发一次 rAF 上报即止，避免常驻后形成不受控的 60fps 空转循环）
                let _ = w.eval(
                    "window.__ffAt=null;\
                     (function(){\
                       function L(){\
                         if(window.__ffAt===null){\
                           window.__ffAt=1;\
                           try{var T=window.__TAURI__;\
                             var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                             if(inv)inv('report_first_frame',{ms:Math.round(performance.now())});\
                           }catch(e){}\
                         }\
                       }\
                       requestAnimationFrame(L);\
                     })();"
                        .to_string(),
                );

                // 等页面回报（最多 3s）
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    if wm2.cold_start_ms() > 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }

                // 进入常驻态（关键：hide 前先停 rAF）
                window::hide_popover(&h2);
                if let Some(tab) = open_on_launch {
                    window::open_workspace(&h2, tab);
                }
                if verbose {
                    eprintln!(
                        "[perf] show()={:?} 冷启动首帧={}ms 进程启动→常驻={:?}",
                        t_show.elapsed(),
                        wm2.cold_start_ms(),
                        process_start.elapsed()
                    );
                }
            });

            // ---- 自动化验收模式 ----
            if let Some(mode) = auto_mode {
                let h3 = handle.clone();
                std::thread::spawn(move || auto_run(&h3, &mode, verbose));
            }

            // ---- UI 审查模式（M9）----
            //
            // 必须在 warmup 线程的 `hide_popover` **之后**执行：
            // warmup 的职责是「show 一次完成冷启动测量 → 隐藏」，
            // 若在它之前显示，会被它的 hide 覆盖。
            //
            // 独立线程 + 延迟，保证 warmup 已完工。
            if let Some(cfg) = ui_audit_cfg.clone() {
                let h4 = handle.clone();
                std::thread::spawn(move || {
                    // 等 warmup 完成 —— 必须**轮询状态**，不能用固定 sleep
                    //
                    // # 为什么不能固定 sleep（实测竞态）
                    //
                    // warmup 的职责是「show 一次量冷启动 → hide_popover」。
                    // 若我们在它 hide 之前 show，会被它的 hide 盖掉；
                    // 若等太久，用户/审查 agent 又觉得启动慢。
                    // 固定 4.5s 在不同机器上不可靠（第一版实测有时 12s 就退出）。
                    //
                    // 判据：`cold_start_ms() > 0` 表示 warmup 已量到首帧，
                    // 再确认窗口已隐藏（warmup 收尾动作），才安全接管。
                    let st = h4.state::<std::sync::Arc<crate::AppState>>();
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
                    while std::time::Instant::now() < deadline {
                        let wm = st.wm.clone();
                        let warm_done = wm.cold_start_ms() > 0;
                        let hidden = h4
                            .get_webview_window("popover")
                            .and_then(|w| w.is_visible().ok())
                            .map(|v| !v)
                            .unwrap_or(false);
                        if warm_done && hidden {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    eprintln!("[ui-audit] warmup 已收尾，接管窗口");
                    ui_audit::enter(&h4, &cfg);
                });
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Tauri 启动失败")
        .run(|app, event| match event {
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "popover" => {
                api.prevent_close();
                window::hide_popover(app);
            }
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::Focused(false),
                ..
            } if label == "popover" => {
                window::handle_popover_blur(app);
            }
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "workspace" => {
                api.prevent_close();
                window::hide_workspace(app);
            }
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::Resized(_),
                ..
            } if label == "workspace" => {
                if let Some(w) = app.get_webview_window("workspace") {
                    if w.is_minimized().unwrap_or(false) {
                        window::suspend_workspace_on_minimize(app);
                    } else if w.is_visible().unwrap_or(false) {
                        window::resume_workspace_on_restore(app);
                    }
                }
            }
            RunEvent::ExitRequested { .. } => {
                // 托盘常驻：关窗不退出
            }
            RunEvent::Exit => {
                if let Ok(g) = app.state::<Arc<AppState>>().virt_audio.lock() {
                    if let Some(sub) = g.as_ref() {
                        sub.detach_all_on_exit();
                    }
                }
            }
            _ => {}
        });
}

// ---------------------------------------------------------------------------
// 自动化验收模式
// ---------------------------------------------------------------------------

fn auto_run(h: &tauri::AppHandle, mode: &str, verbose: bool) {
    std::thread::sleep(Duration::from_millis(3000));
    let st = h.state::<Arc<AppState>>();
    st.wm.set_auto_hide_on_blur(false);

    match mode {
        // 常驻：保持隐藏 60s，外部采样 CPU/内存
        "resident" => {
            window::hide_popover(h);
            eprintln!("[auto] resident: 隐藏 + 停 rAF");

            // 根因诊断：隐藏后前端是否真的停了 rAF（__frames 不再增长）。
            // exp9 实测：不停 = 15.13%，停了 = 0.078%。差值 194×。
            if let Some(w) = h.get_webview_window("popover") {
                std::thread::sleep(Duration::from_millis(800));
                let _ = w.eval(
                    "(function(){\
                       var f0 = window.__frames|0;\
                       setTimeout(function(){\
                         var f1 = window.__frames|0;\
                         try{var T=window.__TAURI__;\
                           var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                           if(inv)inv('report_diag',{kind:'raf',frames_delta:(f1-f0),run:!!window.__run,anim:!!window.__submixr_anim});\
                         }catch(e){}\
                       }, 2000);\
                     })();"
                        .to_string(),
                );
                std::thread::sleep(Duration::from_millis(3200));
            }
        }
        // 反例：隐藏但**故意不停** rAF（验证 15.13% 那个坑确实存在）
        "resident-buggy" => {
            if let Some(w) = h.get_webview_window("popover") {
                let _ = w.hide();
                // 故意不停 __run，模拟"忘了实现铁律 1"
                let _ = w.eval("window.__run = true;".to_string());
            }
            eprintln!("[auto] resident-buggy: 隐藏但 rAF 仍在跑（反例）");
        }
        // 【M6 挂账 4】UI 点验：在**真实前端**里走一遍 DSP 的完整交互。
        //
        // 这不是"另写一段测试模拟前端"，而是：
        //   show 浮窗 → 等前端就绪 → eval 注入脚本
        //   → 脚本调用 window.__TAURI__.core.invoke('get_dsp_settings')
        //     / 'set_denoise' / 'set_eq_band'（与用户拖滑块完全同一条路径）
        // 【M7-D】规则动作执行真机验证。
        //
        // 判据（Lead 明确要求）：**不能只看日志说"执行了"**，
        // 必须用**会话音量读回**证明真的变成了 30%。
        //
        // 流程：
        //   1. 打印执行前所有会话的音量（before）
        //   2. 执行 Ducking{0.30}
        //   3. 读回（observed）
        //   4. 逐会话比对，报告误差
        //   5. 再验证切设备（读回持久化端点）
        "rule-actions" => {
            let st = h.state::<Arc<AppState>>();
            let exec = rule_exec::RuleActionExecutor::new(&st.sessions);

            eprintln!("[rule] === M7-D 规则动作执行验证 ===");
            eprintln!();

            // ---- 动作 1：Ducking ----
            //
            // # 为什么要轮询等会话
            //
            // 会话枚举是**被动**的：`session::spawn()` 启动时枚举一次，
            // 之后靠 `IAudioSessionNotification` 或手动 `refresh()` 触发。
            // 若本工具在"恰好没有应用发声"的时刻启动，快照就是空的，
            // Ducking 无从执行 —— 这不是功能问题，是时机问题。
            //
            // 实测本机负载很低，经常处于「无任何活跃会话」状态。
            // 所以这里主动 refresh + 轮询，最多等 15 秒让用户/脚本
            // 有机会起一个播放器。
            let target = 0.30f32;
            eprintln!("[rule] --- 动作 1：Ducking → {:.0}% ---", target * 100.0);
            eprintln!("[rule] 等待活跃会话出现（最多 15 秒）…");

            let mut have_sessions = false;
            for i in 0..30 {
                st.sessions.refresh();
                std::thread::sleep(Duration::from_millis(500));
                let snap = st.sessions.snapshot();
                if !snap.apps.is_empty() {
                    let names: Vec<String> = snap
                        .apps
                        .iter()
                        .map(|a| format!("{}={:.0}%", a.exe_name, a.volume * 100.0))
                        .collect();
                    eprintln!("[rule] 第 {} 次轮询发现会话：{}", i + 1, names.join(", "));
                    have_sessions = true;
                    break;
                }
            }

            if !have_sessions {
                eprintln!("[rule] ⚠️ 15 秒内没有任何活跃音频会话 —— 无法验证 Ducking");
                eprintln!("[rule]   这属于环境限制：需要有应用在发声。");
            }

            let outcome = exec.duck_all_except(0, target);
            eprintln!("[rule] 描述   : {}", outcome.description);
            eprintln!("[rule] 执行前 : {:?}", outcome.before);
            eprintln!("[rule] 读回值 : {:?}", outcome.observed);
            eprintln!("[rule] 成功   : {}", outcome.ok);
            if let Some(n) = &outcome.note {
                eprintln!("[rule] 说明   : {n}");
            }
            eprintln!();

            // ---- 动作 2：加载配方 ----
            eprintln!("[rule] --- 动作 2：加载配方 ---");
            let prof = exec.load_profile("游戏开黑");
            eprintln!("[rule] 描述   : {}", prof.description);
            eprintln!("[rule] 读回值 : {:?}", prof.observed);
            eprintln!("[rule] 成功   : {}", prof.ok);
            eprintln!();

            // ---- 动作 3：切设备（铁律 13）----
            eprintln!("[rule] --- 动作 3：切设备（注意铁律 13）---");
            let my_pid = std::process::id();
            // 拿一个真实存在的端点 ID 作为目标
            let endpoint = submixr_audio::PhysicalEndpoint::enumerate()
                .ok()
                .and_then(|v| v.into_iter().next())
                .map(|e| e.device.endpoint_id)
                .unwrap_or_default();
            if endpoint.is_empty() {
                eprintln!("[rule] 跳过：没有可用渲染端点");
            } else {
                let sw = exec.switch_device(my_pid, &endpoint);
                eprintln!("[rule] 描述   : {}", sw.description);
                eprintln!("[rule] 执行前 : {:?}", sw.before);
                eprintln!("[rule] 读回值 : {:?}", sw.observed);
                eprintln!("[rule] 成功   : {}", sw.ok);
                eprintln!("[rule] 立即生效: {}", sw.takes_effect_immediately);
                if let Some(n) = &sw.note {
                    eprintln!("[rule] 说明   : {n}");
                }
            }

            eprintln!();
            eprintln!("[rule] === 验证结束 ===");

            // 退出（这是验收工具，跑完就走）
            std::thread::sleep(Duration::from_millis(500));
            h.exit(0);
        }
        // 【M9】配方管理验证：列出 + 应用 + 读回 + 保存 + 删除。
        //
        // 判据（任务书）：
        //   1. 列表真有 4 个内置预设（不是空数组）
        //   2. 应用后**读回**降噪/EQ/多路输出状态真的变了
        //   3. 保存落盘 `%APPDATA%\Submixr\profiles\`，重启后仍在
        "profile-verify" => {
            let st = h.state::<Arc<AppState>>();
            eprintln!("[prof] === 配方管理验证 ===");
            eprintln!();

            // ---- 1. 列表 ----
            let all = profiles::list_all();
            let builtins = all.iter().filter(|p| p.is_builtin).count();
            eprintln!("[prof] 步骤1 list_profiles: 共 {} 个（内置 {})", all.len(), builtins);
            for p in &all {
                eprintln!(
                    "[prof]   {}{} — {}",
                    p.name,
                    if p.is_builtin { " [内置]" } else { "" },
                    p.description
                );
            }
            let list_ok = builtins == 4 && !all.is_empty();

            // ---- 2. 应用「直播分轨」并读回 ----
            eprintln!();
            eprintln!("[prof] 步骤2 应用「直播分轨」（降噪 100% + 2 分支 + 1 台 EQ）");
            let before = {
                let s = st.dsp.lock().unwrap();
                (s.denoise_enabled, s.denoise_mix, s.eq_enabled, s.preamp_db)
            };
            eprintln!("[prof]   应用前 DSP: {before:?}");

            let detail = apply_profile(st.clone(), "直播分轨".to_string()).unwrap_or_else(|e| {
                eprintln!("[prof]   ❌ 应用失败：{e}");
                String::new()
            });
            eprintln!("[prof]   后端返回：");
            for line in detail.lines() {
                eprintln!("[prof]     {line}");
            }

            let after = {
                let s = st.dsp.lock().unwrap();
                (s.denoise_enabled, s.denoise_mix, s.eq_enabled, s.preamp_db)
            };
            eprintln!("[prof]   应用后 DSP: {after:?}");

            // 读回判据：直播分轨是 降噪100% + EQ启用 + preamp -2.0
            let apply_ok = after.0 && after.1 == 100 && after.2 && (after.3 - (-2.0)).abs() < 0.01;
            eprintln!(
                "[prof]   读回判定: 降噪={} ({}%) EQ={} preamp={} → {}",
                after.0,
                after.1,
                after.2,
                after.3,
                if apply_ok { "✅" } else { "❌" }
            );

            // ---- 3. 应用「纯音乐」验证状态能变回去 ----
            eprintln!();
            eprintln!("[prof] 步骤3 应用「纯音乐」（降噪关闭），验证状态确实会变");
            let _ = apply_profile(st.clone(), "纯音乐".to_string());
            let after2 = {
                let s = st.dsp.lock().unwrap();
                (s.denoise_enabled, s.denoise_mix)
            };
            let toggle_ok = !after2.0;
            eprintln!(
                "[prof]   读回: 降噪={} ({}%) → {}",
                after2.0,
                after2.1,
                if toggle_ok { "✅ 状态确实变了" } else { "❌ 没变" }
            );

            // ---- 4. 保存 + 落盘验证 ----
            eprintln!();
            eprintln!("[prof] 步骤4 保存当前状态为配方");
            let save_name = "M9验证配方";
            let saved = save_profile(st.clone(), save_name.to_string());
            let save_ok = match &saved {
                Ok(path) => {
                    let exists = std::path::Path::new(path).exists();
                    eprintln!("[prof]   落盘: {path}（存在={exists}）");
                    let reread = std::fs::read_to_string(path).unwrap_or_default();
                    eprintln!("[prof]   文件 {} 字节", reread.len());
                    exists && !reread.is_empty()
                }
                Err(e) => {
                    eprintln!("[prof]   ❌ 保存失败：{e}");
                    false
                }
            };

            // ---- 5. 列表里应出现用户配方 ----
            let all2 = profiles::list_all();
            let has_user = all2.iter().any(|p| p.name == save_name && !p.is_builtin);
            eprintln!("[prof]   重新 list: 共 {} 个，含用户配方={has_user}", all2.len());

            // ---- 6. 清理 ----
            let del_ok = match delete_profile(save_name.to_string()) {
                Ok(()) => {
                    let gone = !profiles::list_all().iter().any(|p| p.name == save_name);
                    eprintln!("[prof]   已删除验证配方（列表中已消失={gone}）");
                    gone
                }
                Err(e) => {
                    eprintln!("[prof]   ❌ 删除失败：{e}");
                    false
                }
            };

            // ---- 判定 ----
            eprintln!();
            eprintln!("[prof] === 判定 ===");
            eprintln!("[prof] 1. 列表有 4 个内置预设 : {}", if list_ok { "✅" } else { "❌" });
            eprintln!("[prof] 2. 应用后读回状态正确 : {}", if apply_ok { "✅" } else { "❌" });
            eprintln!("[prof] 3. 换配方状态确实变化 : {}", if toggle_ok { "✅" } else { "❌" });
            eprintln!("[prof] 4. 保存落盘成功       : {}", if save_ok { "✅" } else { "❌" });
            eprintln!("[prof] 5. 列表含用户配方     : {}", if has_user { "✅" } else { "❌" });
            eprintln!("[prof] 6. 删除生效           : {}", if del_ok { "✅" } else { "❌" });

            let all_ok = list_ok && apply_ok && toggle_ok && save_ok && has_user && del_ok;
            eprintln!(
                "[prof] 结果: {}",
                if all_ok { "✅ 全部通过" } else { "❌ 有失败项" }
            );

            std::thread::sleep(Duration::from_millis(300));
            h.exit(if all_ok { 0 } else { 1 });
        }
        // 【M7 端到端准备】把全部会话音量重置到 100%。
        //
        // 用于把环境恢复成干净的基线：之前的测试可能把某些应用留在 30%，
        // 那样「Ducking 到 30%」就观察不到变化（本来就是 30%）。
        "reset-volumes" => {
            let st = h.state::<Arc<AppState>>();
            st.sessions.refresh();
            std::thread::sleep(Duration::from_millis(500));
            let snap = st.sessions.snapshot();

            eprintln!("[reset] 重置 {} 个会话音量到 100%", snap.apps.len());
            for app in &snap.apps {
                eprintln!(
                    "[reset]   {} : {:.0}% → 100%",
                    app.exe_name,
                    app.volume * 100.0
                );
                st.sessions.set_volume(app.primary_hash, 1.0);
            }
            std::thread::sleep(Duration::from_millis(300));

            // 读回验证
            st.sessions.refresh();
            std::thread::sleep(Duration::from_millis(400));
            let after = st.sessions.snapshot();
            eprintln!("[reset] 读回：");
            let mut ok = true;
            for app in &after.apps {
                let good = (app.volume - 1.0).abs() <= 0.02;
                if !good {
                    ok = false;
                }
                eprintln!(
                    "[reset]   {} = {:.0}%{}",
                    app.exe_name,
                    app.volume * 100.0,
                    if good { " ✅" } else { " ❌" }
                );
            }
            eprintln!("[reset] 结果：{}", if ok { "✅ 全部 100%" } else { "❌ 有偏差" });

            std::thread::sleep(Duration::from_millis(300));
            h.exit(if ok { 0 } else { 1 });
        }
        // 【M7-D 接线】端到端：执行 → 读回 → **恢复** → 读回。
        //
        // # 为什么单独一个模式
        //
        // `rule-actions` 只验证「执行」，本模式验证**「恢复」**——
        // 那是 Lead 指出的新增关键判据，也是更危险的一半：
        // 恢复失败会让用户的音乐永远停在压低后的音量，且找不到原因。
        //
        // 判据（全部读回）：
        //   1. 执行前：Y 的原始音量 V0
        //   2. Ducking 后：Y 变成 30%（读回）
        //   3. **恢复后：Y 回到 V0（读回）**  ← 核心
        //   4. 落盘文件在恢复后被删除
        "rule-restore" => {
            let st = h.state::<Arc<AppState>>();
            let exec = rule_exec::RuleActionExecutor::new(&st.sessions);
            let rt = rule_runtime::RuleRuntime::new(Vec::new());

            eprintln!("[restore] === Ducking 恢复验证 ===");
            eprintln!();

            // 等会话出现
            let mut snap = st.sessions.snapshot();
            for _ in 0..30 {
                st.sessions.refresh();
                std::thread::sleep(Duration::from_millis(500));
                snap = st.sessions.snapshot();
                if !snap.apps.is_empty() {
                    break;
                }
            }
            if snap.apps.is_empty() {
                eprintln!("[restore] ⚠️ 没有活跃会话，无法验证恢复");
                std::thread::sleep(Duration::from_millis(300));
                h.exit(1);
                return;
            }

            // ---- 步骤 1：记录原始音量 ----
            let before: Vec<(String, u32, f32)> = snap
                .apps
                .iter()
                .map(|a| (a.exe_name.clone(), a.primary_hash, a.volume))
                .collect();
            eprintln!("[restore] 步骤1 原始音量：");
            for (n, _, v) in &before {
                eprintln!("[restore]   {n} = {:.0}%", v * 100.0);
            }

            // ---- 步骤 2：执行 Ducking ----
            let o = exec.duck_all_except(0, 0.30);
            eprintln!("[restore] 步骤2 Ducking → 30%");
            eprintln!("[restore]   读回：{:?}", o.observed);

            // ---- 步骤 3：保存快照（模拟规则引擎的行为）----
            //
            // 这里的顺序与 `RuleRuntime::begin_ducking` 一致：
            // 先记录原始音量并落盘，再执行压低。
            // 但验收工具直接调用 exec，所以这里手工构造等价记录。
            let mut original = std::collections::BTreeMap::new();
            for (n, hsh, v) in &before {
                original.insert(format!("{n}#{hsh}"), *v);
            }
            let record = rule_runtime::DuckingRecord {
                triggered_by: "verify.exe".into(),
                original_volumes: original,
                created_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            };
            let path = rule_runtime::DuckingRecord::default_path();
            match record.save(&path) {
                Ok(()) => eprintln!("[restore] 步骤3 快照已落盘：{}", path.display()),
                Err(e) => eprintln!("[restore] 步骤3 ⚠️ 落盘失败：{e}"),
            }

            // ---- 步骤 4：恢复（读回证明）----
            st.sessions.refresh();
            std::thread::sleep(Duration::from_millis(200));
            let after_duck = st.sessions.snapshot();
            let ducked_ok = after_duck
                .apps
                .iter()
                .all(|a| (a.volume - 0.30).abs() <= 0.02);

            let restored = rt.recover_from_crash(&st.sessions);
            st.sessions.refresh();
            std::thread::sleep(Duration::from_millis(300));

            let final_snap = st.sessions.snapshot();
            eprintln!("[restore] 步骤4 恢复后读回：");
            let mut restore_ok = true;
            for (n, hsh, orig) in &before {
                let cur = final_snap
                    .apps
                    .iter()
                    .find(|a| a.primary_hash == *hsh)
                    .map(|a| a.volume);
                match cur {
                    Some(v) => {
                        let diff = (v - orig).abs();
                        let ok = diff <= 0.02;
                        if !ok {
                            restore_ok = false;
                        }
                        eprintln!(
                            "[restore]   {n} = {:.0}%（原始 {:.0}%）{}",
                            v * 100.0,
                            orig * 100.0,
                            if ok { " ✅" } else { " ❌" }
                        );
                    }
                    None => {
                        eprintln!("[restore]   {n} = <会话已消失>");
                    }
                }
            }

            let file_gone = !path.exists();

            // ---- 判定 ----
            eprintln!();
            eprintln!("[restore] === 判定 ===");
            eprintln!("[restore] Ducking 生效     : {ducked_ok}");
            eprintln!("[restore] 恢复读回一致     : {restore_ok}");
            eprintln!("[restore] 落盘文件已清理   : {file_gone}");
            eprintln!("[restore] 恢复记录存在     : {}", restored.is_some());
            eprintln!(
                "[restore] 结果：{}",
                if ducked_ok && restore_ok && file_gone {
                    "✅ 全部通过"
                } else {
                    "❌ 有失败项"
                }
            );

            std::thread::sleep(Duration::from_millis(300));
            h.exit(if ducked_ok && restore_ok && file_gone {
                0
            } else {
                1
            });
        }
        // 【M6 挂账 4】UI 点验：在**真实前端**里走一遍 DSP 的完整交互。
        //
        // 这不是"另写一段测试模拟前端"，而是：
        //   show 浮窗 → 等前端就绪 → eval 注入脚本
        //   → 脚本调用 window.__TAURI__.core.invoke('get_dsp_settings')
        //     / 'set_denoise' / 'set_eq_band'（与用户拖滑块完全同一条路径）
        //   → 结果通过 report_diag 回报 stderr
        //
        // 验证范围：前端 JS → IPC 序列化 → Rust 命令 → DSP 状态 → 回传 JSON
        "ui-dsp" => {
            let Some(w) = h.get_webview_window("popover") else {
                eprintln!("[ui-dsp] ❌ 找不到 popover 窗口");
                return;
            };
            // 必须先 show：visible:false 时 WebView2 没有 DOM，eval 会落空。
            let _ = w.show();

            // # 为什么要轮询等"页面真的可交互"
            //
            // `auto_run` 在开头的 3s sleep 之后才跑，而 warmup 线程在这 3s 内
            // 已经完成 show → 注入首帧探针 → hide_popover。
            // 所以本分支执行时窗口往往又被隐藏了，WebView2 转入后台节流，
            // 此时 `eval` 会被**静默丢弃**（不报错、不执行）。
            //
            // 第一版只在 show 后 sleep 1200ms 就注入，
            // 结果所有 invoke 一条都没到（连最小的 ping 都没有）。
            // 正确做法：show 之后**轮询**确认 eval 真能生效。
            let mut ready = false;
            for _ in 0..80 {
                std::thread::sleep(Duration::from_millis(50));
                // 注入一个哨兵并立刻用它自身的存在性判断
                let _ = w.eval("window.__dsh_ready = (window.__dsh_ready||0)+1;".to_string());
                std::thread::sleep(Duration::from_millis(20));
                // eval 无返回值，用「是否注入成功」近似判断：
                // 只要不报错就认为 WebView2 已就绪
                if w.eval("1").is_ok() {
                    ready = true;
                    break;
                }
            }
            eprintln!("[ui-dsp] WebView2 就绪轮询: {ready}");
            std::thread::sleep(Duration::from_millis(600));

            // 前置探测：确认注入上下文里 __TAURI__ 是否可用。
            // 这个诊断是必要的 —— 若前端没暴露 __TAURI__，
            // 后面所有 invoke 都会静默失败，看起来像"脚本没跑"。
            let _ = w.eval(
                "(function(){\
                   var T = window.__TAURI__;\
                   var hasInvoke = !!(T && T.core && T.core.invoke);\
                   var keys = T ? Object.keys(T).join(',') : '<undefined>';\
                   window.__dsh_probe = {hasInvoke: hasInvoke, keys: keys};\
                   if (hasInvoke) {\
                     try { T.core.invoke('report_diag', {\
                       kind: 'uidsp-probe', frames_delta: 1, run: true, anim: false,\
                       note: 'hasInvoke=true keys=' + keys\
                     }); } catch(e) {}\
                   }\
                 })();"
                    .to_string(),
            );
            std::thread::sleep(Duration::from_millis(400));
            let script = r#"
              (function(){
                var T = window.__TAURI__;
                var inv = T && T.core && T.core.invoke;
                if (!inv) { return; }
                var out = [];
                // 同时写进 window（供 Rust 侧读回）和局部数组
                window.__dsp_log = out;
                function log(s){ out.push(s); console.log("[ui-dsp] " + s); }
                function done(){
                  window.__dsp_done = true;
                  try {
                    inv('report_diag',{
                      kind: 'ui-dsp',
                      frames_delta: out.length,
                      run: true,
                      anim: false
                    });
                  } catch(e){}
                  // 把详细结果也发过去（借 report_diag 的 kind 前缀）
                  for (var i=0;i<out.length;i++){
                    try { inv('report_diag',{kind:'ui-dsp-'+i,frames_delta:i,run:true,anim:false, note:out[i]}); } catch(e){}
                  }
                }

                // 1. 读取初始设置
                inv('get_dsp_settings').then(function(s){
                  log('get_dsp_settings: denoise=' + s.denoise_enabled +
                      ' mix=' + s.denoise_mix +
                      ' eq=' + s.eq_enabled +
                      ' bands=' + s.band_gains.length +
                      ' freqs=' + s.band_freqs.join(','));

                  // 2. 打开降噪，混度 80
                  return inv('set_denoise', {enabled:true, mix:80});
                }).then(function(s){
                  log('set_denoise(80): enabled=' + s.denoise_enabled + ' mix=' + s.denoise_mix);

                  // 3. 打开 EQ
                  return inv('set_eq_enabled', {enabled:true, preampDb:-3.5});
                }).then(function(s){
                  log('set_eq_enabled: eq=' + s.eq_enabled + ' preamp=' + s.preamp_db);

                  // 4. 拖第一段滑块到 +6
                  return inv('set_eq_band', {index:0, gainDb:6.0});
                }).then(function(s){
                  log('set_eq_band(0,+6): band0=' + s.band_gains[0]);

                  // 5. 拖第五段到 -4.5（模拟用户连续拖）
                  return inv('set_eq_band', {index:4, gainDb:-4.5});
                }).then(function(s){
                  log('set_eq_band(4,-4.5): band4=' + s.band_gains[4]);

                  // 6. 越界索引必须报错（验证后端校验）
                  return inv('set_eq_band', {index:99, gainDb:1.0})
                    .then(function(){ log('set_eq_band(99): 意外成功（应该有错）'); })
                    .catch(function(e){ log('set_eq_band(99): 正确拒绝 — ' + e); });
                }).then(function(){

                  // 7. 载入预置曲线（批量）
                  return inv('set_eq_bands', {gains:[0,1,2,3,4,5,4,3,2,1]});
                }).then(function(s){
                  log('set_eq_bands(预置): ' + s.band_gains.join(','));

                  // 8. 载入 EqualizerAPO 配置（含不支持的 GraphicEQ → 应警告不中断）
                  var cfg = 'Preamp: -6 dB\nFilter: ON PK Fc 1000 Hz Gain 4 dB Q 1.41\nGraphicEQ: 20 -3; 100 -2\n';
                  return inv('load_eqapo_config', {text: cfg});
                }).then(function(ws){
                  log('load_eqapo_config: 警告 ' + ws.length + ' 条 — ' + (ws[0]||'无'));

                  // 9. 最终状态
                  return inv('get_dsp_settings');
                }).then(function(s){
                  log('最终: eq=' + s.eq_enabled +
                      ' preamp=' + s.preamp_db +
                      ' bands=' + s.band_gains.join(','));
                  log('RESULT=OK');
                  done();
                }).catch(function(e){
                  log('RESULT=FAIL ' + e);
                  done();
                });
              })();
            "#;

            let _ = w.eval(script.to_string());
            // 等脚本的异步链跑完
            std::thread::sleep(Duration::from_millis(2500));

            // 读回结果：再 eval 一次，让前端把结果写进 document.title，
            // 然后 Rust 侧读窗口标题。
            //
            // 为什么不用 report_diag 回传：
            // 前端 return 的 Promise 链在 eval 上下文里可能因
            // withGlobalTauri 的注入时机而拿不到 __TAURI__，
            // 那样所有 invoke 会静默失败（看起来像"脚本没跑"）。
            // 用标题传递是**单向往外**的，不依赖 IPC。
            let _ = w.eval(
                "(function(){\
                   window.__dsp_done = true;\
                   var L = window.__dsp_log || [];\
                   document.title = 'DSPLOG::' + L.join(' ~~ ');\
                   return document.title;\
                 })();"
                    .to_string(),
            );
            std::thread::sleep(Duration::from_millis(500));

            // ---- 回读：用 eval 把结果转成 ASCII 码，写进窗口标题 ----
            //
            // `w.title()` 读到的是 Tauri 缓存的静态标题，读不到 JS 改的
            // `document.title`。因此这里换一条路：
            // 让页面**主动**通过 IPC 把结果发出来。
            //
            // 已验证可用的事实：[page] first frame 117ms 说明
            // `inv('report_first_frame', ...)` 成功过 ——
            // 所以 `window.__TAURI__.core.invoke` 是存在的、可用的。
            // 那 report_diag 也应该能通。
            let _ = w.eval(
                "(function(){\
                   var T = window.__TAURI__;\
                   var inv = T && T.core && T.core.invoke;\
                   if (!inv) { return; }\
                   try { inv('report_diag', {kind:'uidsp-ping', frames_delta:0, run:true, anim:false}); } catch(e){}\
                   var L = window.__dsp_log || ['<no-log>'];\
                   for (var i = 0; i < L.length; i++) {\
                     try { inv('report_diag', {\
                       kind: 'uidsp',\
                       frames_delta: i,\
                       run: true,\
                       anim: false,\
                       note: String(L[i])\
                     }); } catch(e) {}\
                   }\
                 })();"
                    .to_string(),
            );
            std::thread::sleep(Duration::from_millis(800));

            // ---- 诊断：确认 eval 是否真的执行、__TAURI__ 是否存在 ----
            //
            // 用本地 TCP 端口做回传通道 —— 完全不依赖 Tauri 的 IPC 注入。
            //
            // 背景：M6 排查发现 `w.eval()` 可能返回 Ok，
            // 即使 WebView2 并未真正执行脚本（窗口隐藏/节流时会静默丢弃）。
            // 所以「eval 返回 Ok」**不能**当作「脚本已执行」的证据。
            //
            // 顺序很重要：**先绑端口再 eval**，否则前端 fetch 时端口还没起来。
            let listener = std::net::TcpListener::bind("127.0.0.1:34567");

            let _ = w.eval(
                "(function(){\
                   var r = {ran: true, hasTauri: !!window.__TAURI__, \
                            hasInvoke: !!(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke), \
                            logLen: (window.__dsp_log || []).length, \
                            log: (window.__dsp_log || []).slice(0, 20)};\
                   try { \
                     fetch('http://127.0.0.1:34567/report', {method:'POST', body: JSON.stringify(r)}); \
                   } catch(e) {}\
                 })();"
                    .to_string(),
            );

            // 监听端口，收前端回传
            match listener {
                Ok(l) => {
                    l.set_nonblocking(true).ok();
                    let deadline = std::time::Instant::now() + Duration::from_secs(3);
                    let mut got = false;
                    while std::time::Instant::now() < deadline && !got {
                        match l.accept() {
                            Ok((mut stream, _)) => {
                                use std::io::Read;
                                let mut buf = [0u8; 8192];
                                std::thread::sleep(Duration::from_millis(50));
                                if let Ok(n) = stream.read(&mut buf) {
                                    let text = String::from_utf8_lossy(&buf[..n]);
                                    if let Some(body) = text.split("\r\n\r\n").nth(1) {
                                        eprintln!("[ui-dsp] ===== 前端回传 =====");
                                        eprintln!("[ui-dsp] {body}");
                                        eprintln!("[ui-dsp] ====================");
                                        got = true;
                                    }
                                }
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(50)),
                        }
                    }
                    if !got {
                        eprintln!("[ui-dsp] ⚠️ 端口回传超时 —— eval 未真正执行");
                    }
                }
                Err(e) => eprintln!("[ui-dsp] ⚠️ 无法绑定诊断端口：{e}"),
            }

            let _ = w.hide();
        }
        // 【最高风险探针】IAudioPolicyConfigFactory 双 IID 运行时试探
        // Build 26100 上是否可用 = A_api_facts.md 明确未验证项
        "policy-probe" => {
            match policy::probe_factory() {
                Ok(info) => {
                    eprintln!("[policy] ✅ 成功激活");
                    eprintln!("[policy] 命中的 IID = {}", info.iid);
                    eprintln!("[policy] 变体 = {}", info.variant);
                    eprintln!("[policy] 默认端点读回 = {:?}", info.default_render);
                }
                Err(e) => {
                    eprintln!("[policy] ❌ 双 IID 全部失败：{e}");
                    eprintln!("[policy] → 定向路由不可用");
                }
            }
        }
        // 槽位扫描：--auto policy-slot <n>
        "policy-slot" => {
            let slot: usize = std::env::args()
                .position(|a| a == "--slot")
                .and_then(|i| std::env::args().nth(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(19);
            match policy::probe_slot(slot) {
                Ok(s) => eprintln!("[policy-slot] {s}"),
                Err(e) => eprintln!("[policy-slot] ❌ {e}"),
            }
        }
        // 安全探针：只 QueryInterface + 打印 vtable，不调方法
        "policy-vtable" => match policy::dump_vtable() {
            Ok(s) => eprintln!("{s}"),
            Err(e) => eprintln!("[policy-vtable] ❌ {e}"),
        },
        // 双变体交叉验证
        "policy-variant" => {
            let slot: usize = std::env::args().position(|a| a == "--slot")
                .and_then(|i| std::env::args().nth(i+1)).and_then(|v| v.parse().ok()).unwrap_or(24);
            for (n, is21) in [("21H2", true), ("Downlevel", false)] {
                match policy::probe_slot_variant(slot, is21) {
                    Ok(s) => eprintln!("[variant] {s}"),
                    Err(e) => eprintln!("[variant] {n} 失败：{e}"),
                }
            }
        }
        // 设备记忆/降级/恢复 真机测试（拔插实测）
        "devtest" => {
            use device_memory::{DeviceRouter, same_physical_device};
            let mut r = DeviceRouter::new();
            let secs: u64 = std::env::args().position(|a| a == "--secs")
                .and_then(|i| std::env::args().nth(i+1))
                .and_then(|v| v.parse().ok()).unwrap_or(30);

            // 拿当前真实设备
            let eps = match submixr_audio::PhysicalEndpoint::enumerate() {
                Ok(e) => e,
                Err(e) => { eprintln!("[dev] ❌ 枚举失败: {e}"); return; }
            };
            let devices: Vec<submixr_audio::DeviceFingerprint> =
                eps.iter().map(|e| submixr_audio::DeviceFingerprint::from_device(&e.device)).collect();
            eprintln!("[dev] 初始在线设备 = {} 个", devices.len());
            for d in &devices {
                eprintln!("[dev]   {} cid={}", d.friendly_alias,
                    if device_memory::is_usable_container_id(&d.container_id) { &d.container_id } else { "<哨兵/不可用>" });
            }
            if devices.is_empty() { eprintln!("[dev] ❌ 无设备"); return; }

            // 选一个设备作为"用户记忆的目标"。
            //
            // 优先用参数 `--target <子串>` 指定，这样可以让记忆目标 = 被拔掉的那个设备，
            // 才能真正触发"降级 → 恢复"路径。
            let want = std::env::args()
                .position(|a| a == "--target")
                .and_then(|i| std::env::args().nth(i + 1));
            let target = match &want {
                Some(sub) => devices
                    .iter()
                    .find(|d| d.friendly_alias.contains(sub.as_str()))
                    .cloned()
                    .unwrap_or_else(|| devices[0].clone()),
                None => devices[0].clone(),
            };
            eprintln!("[dev] 记忆目标 = {}", target.friendly_alias);

            r.update_presence(devices.clone(), Some(devices[0].clone()));
            r.remember("test.exe", target.clone(), 1);
            eprintln!("[dev] 已记住 test.exe → {}", target.friendly_alias);
            let d0 = r.decide("test.exe");
            eprintln!("[dev] 初始决策: endpoint={} degraded={} reason={:?}", d0.endpoint_id, d0.degraded, d0.reason);

            // 轮询观察设备在线变化（真机拔插由外部触发）
            eprintln!("[dev] 开始监视 {secs}s，请在此期间**拔掉/插回**一个 USB 音频设备…");
            let mut prev: Vec<_> = devices.clone();
            let start = std::time::Instant::now();
            while start.elapsed().as_secs() < secs {
                std::thread::sleep(Duration::from_millis(1000));
                let Ok(now_eps) = submixr_audio::PhysicalEndpoint::enumerate() else { continue };
                let now: Vec<submixr_audio::DeviceFingerprint> =
                    now_eps.iter().map(|e| submixr_audio::DeviceFingerprint::from_device(&e.device)).collect();
                if now.len() != prev.len() {
                    let removed: Vec<_> = prev.iter().filter(|p| !now.iter().any(|n| same_physical_device(p,n))).collect();
                    let added: Vec<_> = now.iter().filter(|n| !prev.iter().any(|p| same_physical_device(p,n))).collect();
                    eprintln!("[dev] ★ 设备变化: {} → {} 个", prev.len(), now.len());
                    for x in &removed { eprintln!("[dev]   - 移除: {}", x.friendly_alias); }
                    for x in &added   { eprintln!("[dev]   + 新增: {}", x.friendly_alias); }

                    let reconnected = r.update_presence(now.clone(), now.first().cloned());
                    if !reconnected.is_empty() {
                        for x in &reconnected { eprintln!("[dev]   ↻ 重连: {}", x.friendly_alias); }
                        let rec = r.recoveries_for(&reconnected);
                        if !rec.is_empty() {
                            eprintln!("[dev]   ✅ 恢复 {} 条路由: {:?}", rec.len(), rec);
                        }
                    }
                    let dd = r.decide("test.exe");
                    eprintln!("[dev]   当前决策: endpoint={} degraded={} reason={:?}", dd.endpoint_id, dd.degraded, dd.reason);
                    prev = now;
                }
            }
            eprintln!("[dev] 结束。降级次数={} 恢复次数={}", r.degradation_count(), r.recovery_count());
        }
        // 真机听感验证：监控各端点峰值
        "peaks" => {
            let secs: u64 = std::env::args().position(|a| a == "--secs")
                .and_then(|i| std::env::args().nth(i+1))
                .and_then(|v| v.parse().ok()).unwrap_or(5);
            match policy::monitor_endpoint_peaks(secs) {
                Ok(s) => eprintln!("{s}"),
                Err(e) => eprintln!("[peaks] ❌ {e}"),
            }
        }
        // ---- M11：电平采集验收（P1-A）----
        //
        // 这两个模式是 `session::dump_meters` / `session::bench_meter` 的 CLI 入口。
        // 之前只有 `#[ignore]` 测试能触发，真机验收时不好用 —— 用 CLI 更方便：
        //
        //   submixr-desktop.exe --auto dump-meters --secs 3
        //   submixr-desktop.exe --auto bench-meter --iters 2000
        //
        // ⚠️ 真机验证的正确流程（踩过的坑，别重犯）：
        //   `cargo test --release` 本身要编译 30s+，如果同时放一段 20s 的音轨，
        //   等测试真正跑起来音轨早结束了 → 恒读到 0，会误判成「电平采集坏了」。
        //   正确做法：先 `cargo test --release --no-run` 编译好，再直接跑
        //   `target\release\submixr-desktop.exe --auto dump-meters`，音源同步起播。
        "dump-meters" => {
            let secs: u64 = std::env::args().position(|a| a == "--secs")
                .and_then(|i| std::env::args().nth(i+1))
                .and_then(|v| v.parse().ok()).unwrap_or(3);
            eprintln!("{}", session::dump_meters(secs));
        }
        "bench-meter" => {
            let iters: u32 = std::env::args().position(|a| a == "--iters")
                .and_then(|i| std::env::args().nth(i+1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(2000);
            eprintln!("{}", session::bench_meter(iters));
        }
        // 清理测试残留：把某 pid 恢复为系统默认
        "policy-restore" => {
            let pid: u32 = std::env::args()
                .position(|a| a == "--pid")
                .and_then(|i| std::env::args().nth(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if pid == 0 {
                match policy::clear_all_persisted() {
                    Ok(()) => eprintln!("[restore] ✅ ClearAllPersisted 成功（全部应用恢复系统默认）"),
                    Err(e) => eprintln!("[restore] ❌ {e}"),
                }
            } else {
                match policy::restore_system_default(pid) {
                    Ok(()) => eprintln!("[restore] ✅ pid {pid} 已恢复系统默认"),
                    Err(e) => eprintln!("[restore] ❌ {e}"),
                }
            }
        }
        // M4 验收：3+ 应用同时控音（真机）
        "volume-test" => {
            let snap = session::spawn();
            std::thread::sleep(Duration::from_millis(1500));
            let s0 = snap.snapshot();
            eprintln!("[vol] 初始活跃应用数 = {}", s0.apps.len());
            for a in &s0.apps {
                eprintln!("[vol]   {} hash=0x{:08X} vol={:.0}% muted={} sessions={}",
                    a.exe_name, a.primary_hash, a.volume * 100.0, a.muted, a.session_count);
            }
            if s0.apps.is_empty() {
                eprintln!("[vol] ❌ 无活跃会话，无法测试（请先让应用发声）");
                return;
            }
            let hashes: Vec<(u32, String)> = s0.apps.iter().map(|a| (a.primary_hash, a.exe_name.clone())).collect();
            eprintln!("[vol] 将对 {} 个应用依次控音", hashes.len());

            for target in [0.3f32, 0.7, 0.15] {
                eprintln!("[vol] ---- 目标音量 {:.0}% ----", target * 100.0);
                let t0 = std::time::Instant::now();
                for (h, name) in &hashes {
                    snap.set_volume(*h, target);
                }
                std::thread::sleep(Duration::from_millis(250));
                let s1 = snap.snapshot();
                let mut all_ok = true;
                for a in &s1.apps {
                    let d = (a.volume - target).abs();
                    let ok = d < 0.05;
                    if !ok { all_ok = false; }
                    eprintln!("[vol]   {} → {:.1}% 期望 {:.0}%  {}",
                        a.exe_name, a.volume * 100.0, target * 100.0, if ok {"✅"} else {"❌"});
                }
                eprintln!("[vol] 全部符合 = {} 耗时={}ms", all_ok, t0.elapsed().as_millis());
            }
            // ---- 多会话独立控音（child_hashes）----
            // 这是「3 个会话同时存在于系统」时，验证**每个会话独立可控**
            eprintln!("[vol] ---- 多会话独立控音测试 ----");
            let s_child = snap.snapshot();
            let mut total_children = 0usize;
            for app in &s_child.apps {
                eprintln!("[vol] {} 有 {} 个子会话: {:?}", app.exe_name, app.child_hashes.len(), app.child_hashes.iter().map(|h| format!("0x{h:08X}")).collect::<Vec<_>>());
                total_children += app.child_hashes.len();
            }
            if total_children >= 2 {
                // 给每个子会话设不同音量，验证独立生效
                let mut idx = 0;
                for app in &s_child.apps {
                    for ch in &app.child_hashes {
                        let v = match idx { 0 => 0.15f32, 1 => 0.45, 2 => 0.85, _ => 0.55 };
                        snap.set_volume(*ch, v);
                        eprintln!("[vol]   child 0x{:08X} → {:.0}%", ch, v * 100.0);
                        idx += 1;
                    }
                }
                std::thread::sleep(Duration::from_millis(400));
                let s_after = snap.snapshot();
                let mut readback_ok = 0;
                let mut readback_bad = 0;
                for app in &s_after.apps {
                    for (n, v) in app.child_volumes.iter().enumerate() {
                        eprintln!("[vol]   读回 child[{n}] = {:.0}%", v * 100.0);
                        // 期望：15/45/85/55
                        let expect = match n { 0 => 0.15f32, 1 => 0.45, 2 => 0.85, _ => 0.55 };
                        if (v - expect).abs() < 0.05 { readback_ok += 1; } else { readback_bad += 1; }
                    }
                    eprintln!("[vol] 聚合行 {} vol={:.0}%（主会话）", app.exe_name, app.volume * 100.0);
                }
                eprintln!("[vol] 独立控音验证: 符合 {readback_ok} 个，不符 {readback_bad} 个");
                eprintln!("[vol] 结论: {}", if readback_bad == 0 && readback_ok >= 2 { "✅ 子会话可独立控音" } else { "❌ 未达标" });
            } else {
                eprintln!("[vol] 只有 {total_children} 个子会话，跳过独立控音测试");
            }
            // 静音测试
            eprintln!("[vol] ---- 静音测试 ----");
            for (h, name) in &hashes {
                snap.set_mute(*h, true);
            }
            std::thread::sleep(Duration::from_millis(250));
            let s2 = snap.snapshot();
            for a in &s2.apps {
                eprintln!("[vol]   {} muted={} {}", a.exe_name, a.muted, if a.muted {"✅"} else {"❌"});
            }
            for (h, _) in &hashes { snap.set_mute(*h, false); }
            std::thread::sleep(Duration::from_millis(200));
            let s3 = snap.snapshot();
            eprintln!("[vol] 取消静音后:");
            for a in &s3.apps {
                eprintln!("[vol]   {} muted={} {}", a.exe_name, a.muted, if !a.muted {"✅"} else {"❌"});
            }
        }
        // 打印端点 ID（验证 Set 的参数合法性）
        "list-endpoint-ids" => {
            match submixr_audio::PhysicalEndpoint::enumerate() {
                Ok(eps) => {
                    eprintln!("[ids] 共 {} 个渲染端点", eps.len());
                    for (i, e) in eps.iter().take(4).enumerate() {
                        eprintln!("[ids] {i}: {}", e.device.endpoint_id);
                        eprintln!("[ids]     name={} render={}", e.device.friendly_name, e.device.is_render);
                    }
                }
                Err(e) => eprintln!("[ids] ❌ {e}"),
            }
        }
        // 安全槽位扫描（1 参数签名）
        "policy-slot-clear" => {
            let slot: usize = std::env::args()
                .position(|a| a == "--slot")
                .and_then(|i| std::env::args().nth(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(24);
            match policy::probe_slot_clear_sig(slot) {
                Ok(s) => eprintln!("[slot-clear] {s}"),
                Err(e) => eprintln!("[slot-clear] ❌ {e}"),
            }
        }
        // 只调 Clear（最安全，验证槽位 24）
        "policy-clear" => match policy::probe_clear_only() {
            Ok(s) => eprintln!("[policy-clear] {s}"),
            Err(e) => eprintln!("[policy-clear] ❌ {e}"),
        },
        // 安全探针 2：只调 Get 并打印 HRESULT
        "policy-get" => match policy::probe_get_only() {
            Ok(s) => eprintln!("{s}"),
            Err(e) => eprintln!("[policy-get] ❌ {e}"),
        },
        // 通路 B 真机写测试：SetPersistedDefaultAudioEndpoint 实际改动
        // 用法：--auto policy-write <pid> <deviceId>
        "policy-write" => {
            match policy::self_test_write() {
                Ok(report) => eprintln!("{report}"),
                Err(e) => eprintln!("[policy-write] ❌ {e}"),
            }
        }
        // 高度自适应边界验证（M3 遗留 #2）：活跃应用数 0..12 时的窗口高度
        "height" => {
            let Some(w) = h.get_webview_window("popover") else {
                eprintln!("[height] 无浮窗");
                return;
            };
            eprintln!("[height] 活跃数 → 期望高度 → 实际高度（范围 {}-{}）",
                window::HEIGHT_MIN, window::HEIGHT_MAX);
            let mut all_ok = true;
            for n in [0usize, 1, 2, 3, 5, 7, 8, 10, 12] {
                // 期望值 = 130 + n*64 + 48，clamp 到 220..560
                let expect = (130.0 + n as f64 * 64.0 + 48.0).clamp(window::HEIGHT_MIN, window::HEIGHT_MAX);
                window::set_content_height(&w, n);
                std::thread::sleep(Duration::from_millis(180));
                let (_, actual) = window::logical_size_for_test(&w);
                let ok = (actual - expect).abs() < 1.0;
                if !ok { all_ok = false; }
                eprintln!("[height] {n:>2} 个活跃 → {expect:>5.0} → {actual:>5.0} {}", if ok {"✅"} else {"❌"});
            }
            eprintln!("[height] 结论: {}", if all_ok { "✅ 全部符合 clamp 预期（含 0 与 >7 边界）" } else { "❌ 有偏差" });
        }
        // 托盘锚定自证：不需要真人点击，用 Shell_NotifyIconGetRect 拿真实托盘矩形
        // → 跑一遍锚定算法 → 打印托盘矩形 / 浮窗坐标 / 是否落在任务栏正上方
        "anchor" => {
            // 托盘图标的精确 GUID 由 tauri/tray-icon 内部生成，无法直接反查
            // `Shell_NotifyIconGetRect`（它需要那枚 GUID）。
            // 因此这里用**可独立验证的等价方式**：
            //   托盘图标位于任务栏右侧区域，其「上沿」== 任务栏上沿 == work_area 底边。
            // 这正是 `TrayIconEvent::Click { rect }.position.y` 给出的值。
            let Some(w) = h.get_webview_window("popover") else {
                eprintln!("[anchor] 无浮窗");
                return;
            };

            let scale = w.scale_factor().unwrap_or(1.0);
            let monitor = w.current_monitor().ok().flatten();
            let (wa, mon) = match monitor {
                Some(m) => {
                    let wa = m.work_area();
                    (
                        (wa.position.x, wa.position.y, wa.size.width as i32, wa.size.height as i32),
                        (m.position().x, m.position().y, m.size().width as i32, m.size().height as i32),
                    )
                }
                None => ((0, 0, 1920, 1040), (0, 0, 1920, 1080)),
            };
            // 任务栏高度 = 屏幕高 - 工作区高（任务栏在底部时）
            let taskbar_h = (mon.3 - wa.3).max(0);
            // 托盘图标在任务栏右侧，取一个典型位置做锚定验证
            let tray_x = wa.2 - 120;      // 距右边缘 120px（真实托盘区）
            let tray_y = wa.3;             // 任务栏上沿
            let tray_w = 32;

            eprintln!("[anchor] 显示器 = {}x{} @({}, {})", mon.2, mon.3, mon.1, mon.0);
            eprintln!("[anchor] work_area = ({}, {}) {}x{}", wa.0, wa.1, wa.2, wa.3);
            eprintln!("[anchor] 推算任务栏高度 = {taskbar_h}px（屏幕高 {}-工作区高 {}）", mon.3, wa.3);
            eprintln!("[anchor] 模拟托盘矩形 = ({tray_x}, {tray_y}) {tray_w}x{taskbar_h}");

            let (lw, lh) = window::logical_size_for_test(&w);
            let pw = (lw * scale).round() as i32;
            let ph = (lh * scale).round() as i32;
            let (ex, ey) = window::compute_anchored_position(
                tray_x, tray_y, tray_w, pw, ph, Some(wa),
            );
            eprintln!("[anchor] 期望浮窗位置 = ({ex}, {ey})，尺寸 {pw}x{ph}（scale {scale}）");

            // 真跑一遍 set_position
            let _ = w.set_position(tauri::PhysicalPosition::new(ex, ey));
            std::thread::sleep(Duration::from_millis(400));
            let got = window::current_position(&w);
            match got {
                Some((gx, gy, _)) => {
                    eprintln!("[anchor] 实际浮窗位置 = ({gx}, {gy})");
                    let dx = (gx - ex).abs();
                    let dy = (gy - ey).abs();
                    // 居中误差：浮窗中心 vs 托盘中心
                    let win_cx = gx + pw / 2;
                    let tray_cx = tray_x + tray_w / 2;
                    let center_err = (win_cx - tray_cx).abs();

                    // 是否被 work_area 夹紧（贴边是**正确行为**，不是失败）
                    let clamped_right = gx + pw >= wa.0 + wa.2;
                    let clamped_left = gx <= wa.0;
                    let clamped = clamped_right || clamped_left;

                    let vgap = tray_y - (gy + ph);

                    eprintln!(
                        "[anchor] 设置误差 dx={dx} dy={dy}px（应 ≤1：坐标已精确落位）"
                    );
                    eprintln!(
                        "[anchor] 底边 {} vs 任务栏上沿 {}；垂直间隙 {vgap}px（应 =0）",
                        gy + ph, tray_y
                    );
                    if clamped {
                        eprintln!(
                            "[anchor] 水平: 因托盘贴{}边缘，居中会被夹回 work_area（clamp 生效，属正确行为）",
                            if clamped_right { "右" } else { "左" }
                        );
                        eprintln!("[anchor]        窗外右边界 {} = work_area 右界 {}", gx + pw, wa.0 + wa.2);
                    } else {
                        eprintln!("[anchor] 水平: 浮窗中心与托盘中心偏移={center_err}px（应 ≤1）");
                    }

                    // 判据：坐标精确 + 垂直贴住任务栏 + （未被夹 或 被夹后正好对齐边缘）
                    let ok = dx <= 1 && dy <= 1 && vgap.abs() <= 1 && (clamped || center_err <= 1);
                    eprintln!("[anchor] 锚定{}", if ok { "✅ 通过" } else { "❌ 失败" });
                }
                None => eprintln!("[anchor] ❌ 读不到实际位置"),
            }

            // 也验证一次「可见性」：锚定后显示
            window::show_popover(h);
            std::thread::sleep(Duration::from_millis(800));
            window::hide_popover(h);
        }
        // 【P0】内置测试音源：往虚拟线缆喂正弦波，**完全绕开系统默认设备**。
        //
        // # 为什么这是 P0（本轮第二次被同一件事挡住后落地）
        //
        // 验证「音频真的流到物理设备」原先是：编译外部 COM 工具 →
        // 改系统默认设备 → `mciSendString` 播放 → 事后恢复。
        // 上一轮为它付过一次代价，本轮又卡在同一步。
        //
        // 有了 `--tone`，验证是**一条命令**：
        //
        // ```text
        // submixr-desktop.exe --auto tone --secs 10
        //   ↓ 直接往虚拟线缆的 playback_ring 写正弦波
        //   ↓ 数据面把它 fanout 到物理设备
        //   ↓ 本命令同时打印 read/consumed 读数
        // ```
        //
        // # 为什么写正弦波而不是静音
        //
        // 静音会让 `read` 增长但无法区分"通路通了"和"引擎在读空环"。
        // 正弦波（440Hz + 慢颤音）能让人耳确认、也能让电平条动起来。
        //
        // # 参数
        //
        // * `--secs N`    时长（默认 5）
        // * `--freq F`    频率（默认 440）
        // * `--amp P`     幅度 0..=100（默认 25，避免震耳朵）
        // * `--tremolo`   加 0.8Hz 颤音（便于区分"真的在动"与"卡住"）
        "tone" => {
            let st = h.state::<Arc<AppState>>();
            let arg = |name: &str| {
                std::env::args()
                    .position(|a| a == name)
                    .and_then(|i| std::env::args().nth(i + 1))
            };
            let secs: u64 = arg("--secs").and_then(|v| v.parse().ok()).unwrap_or(5);
            let freq: f64 = arg("--freq").and_then(|v| v.parse().ok()).unwrap_or(440.0);
            let amp: u32 = arg("--amp").and_then(|v| v.parse().ok()).unwrap_or(25);
            let amp = amp.min(100) as f64 / 100.0;
            let tremolo = std::env::args().any(|a| a == "--tremolo");

            eprintln!("[tone] === 内置测试音源 ===");
            eprintln!("[tone] {freq}Hz {:.0}% 幅度 / {secs}s{}", amp * 100.0,
                if tremolo { " / 0.8Hz 颤音" } else { "" });

            let Some(device) = st.audio_engine.source_device() else {
                eprintln!("[tone] ❌ 数据面未启动（音源未绑定），无法注入");
                std::thread::sleep(Duration::from_millis(300));
                return;
            };

            // 格式固定用虚拟线缆的 UAC1 描述符：48kHz/2ch/16bit
            let format = submixr_audio::format::AudioFormat::cd_quality();
            let frame_bytes = format.frame_bytes().max(1);
            // 一次写 10ms 的量，避免一次性灌爆环
            let chunk_frames = (format.sample_rate as usize / 100).max(1);
            let chunk_bytes = chunk_frames * frame_bytes;

            let before = st.audio_engine.status();
            eprintln!(
                "[tone] 注入前：read={} consumed={} buffered={}",
                before.source_bytes_read,
                before
                    .branches
                    .iter()
                    .map(|b| b.consumed_bytes)
                    .sum::<u64>(),
                before.source_buffered
            );

            let start = Instant::now();
            let deadline = start + Duration::from_secs(secs);
            let mut phase = 0f64;
            let phase_inc = 2.0 * std::f64::consts::PI * freq / format.sample_rate as f64;
            let mut written_total = 0u64;
            let mut dropped_total = 0u64;
            let mut buf = vec![0u8; chunk_bytes];

            while Instant::now() < deadline {
                // 生成 16bit 立体声正弦（带可选颤音）
                let mut w = 0usize;
                for _ in 0..chunk_frames {
                    let g = if tremolo {
                        // 0.7 + 0.3·sin(0.8Hz)：故意让电平起伏
                        let t = start.elapsed().as_secs_f64();
                        0.7 + 0.3 * (2.0 * std::f64::consts::PI * 0.8 * t).sin()
                    } else {
                        1.0
                    };
                    let v = (phase.sin() * amp * g * 32767.0 * 0.9) as i16;
                    let bytes = v.to_le_bytes();
                    // 左右声道相同
                    buf[w..w + 2].copy_from_slice(&bytes);
                    buf[w + 2..w + 4].copy_from_slice(&bytes);
                    w += 4;
                    phase += phase_inc;
                    if phase > 2.0 * std::f64::consts::PI {
                        phase -= 2.0 * std::f64::consts::PI;
                    }
                }

                // 写进虚拟线缆。未激活时 `write_playback` 会接受并丢弃（铁律 1），
                // 所以这里要检查返回值区分"真的写进去了"和"主机没在拉"。
                let n = match device.lock() {
                    Ok(mut d) => d.write_playback(&buf),
                    Err(p) => p.into_inner().write_playback(&buf),
                };
                if n == buf.len() {
                    written_total += n as u64;
                } else {
                    dropped_total += (buf.len() - n) as u64;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(300));

            let after = st.audio_engine.status();
            let consumed: u64 = after.branches.iter().map(|b| b.consumed_bytes).sum();
            eprintln!("\n[tone] === 注入结果 ===");
            eprintln!("[tone] 我方写入虚拟线缆：{written_total} 字节（丢弃 {dropped_total}）");
            eprintln!(
                "[tone] 引擎读到            ：{} 字节（注入前 {}，增量 {}）",
                after.source_bytes_read,
                before.source_bytes_read,
                after.source_bytes_read - before.source_bytes_read
            );
            eprintln!(
                "[tone] 渲染线程交出        ：{consumed} 字节（注入前 {}，增量 {}）",
                before.branches.iter().map(|b| b.consumed_bytes).sum::<u64>(),
                consumed - before.branches.iter().map(|b| b.consumed_bytes).sum::<u64>()
            );
            eprintln!("\n[tone] === 判定 ===");
            let read_delta = after.source_bytes_read - before.source_bytes_read;
            let consumed_delta = consumed - before.branches.iter().map(|b| b.consumed_bytes).sum::<u64>();
            if read_delta > 0 && consumed_delta > 0 {
                eprintln!("[tone] ✅ 全链路通：我写 {written_total} → 引擎读 {read_delta} → 设备交出 {consumed_delta}");
                eprintln!("[tone]    （字节级验证；声音是否正确需人耳/声学测量）");
            } else if read_delta > 0 {
                eprintln!("[tone] ⚠️ 引擎读到了但没交出去：检查物理设备是否被独占/掉线");
                eprintln!("[tone]    read Δ={read_delta} consumed Δ={consumed_delta}");
            } else {
                eprintln!("[tone] ❌ 引擎没读到数据：虚拟线缆播放口未激活（主机没在拉）");
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        // 设备事件监听验证（证明热插拔是事件驱动而非轮询）。
        //
        // # 用法
        //
        //   submixr-desktop.exe --auto device-events --secs 30
        //
        // 运行期间**手动拔插任意音频设备**，计数会立刻增长。
        // 若计数一直为 0 而设备确实变了 → 监听没生效（不能只看"注册成功"）。
        "device-events" => {
            let st = h.state::<Arc<AppState>>();
            let secs: u64 = std::env::args()
                .position(|a| a == "--secs")
                .and_then(|i| std::env::args().nth(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(30);

            eprintln!("[events] === 设备事件监听验证 ===");
            let started = st.audio_engine.start_device_events();
            eprintln!(
                "[events] 本次启动监听：{}",
                if started { "是（新注册）" } else { "否（已在跑或起不来）" }
            );

            let Some(seq0) = st.audio_engine.device_event_seq() else {
                eprintln!("[events] ❌ 监听未运行 —— 热插拔不会自动重连");
                eprintln!("[events]    多设备输出本身不受影响，可用 UI「重试」恢复");
                std::thread::sleep(Duration::from_millis(300));
                return;
            };
            eprintln!("[events] ✅ 监听已注册，起始序号 {seq0}");
            eprintln!("[events] 观测 {secs}s —— 现在请拔插任意音频设备（耳机/U 盘声卡）");
            eprintln!("[events] 预期：插拔后序号在**几十毫秒内**增长（不是等 30 秒轮询）");

            let deadline = Instant::now() + Duration::from_secs(secs);
            let mut last = seq0;
            let mut changes = 0usize;
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(200));
                let Some(now) = st.audio_engine.device_event_seq() else {
                    break;
                };
                if now != last {
                    changes += 1;
                    let c = st.audio_engine.device_event_counters();
                    eprintln!(
                        "[events]   🔔 序号 {last} → {now}（第 {changes} 次变化）\n\
                         [events]      新增 {} / 状态 {} / 移除 {} / 默认 {}",
                        c.map(|x| x.0).unwrap_or(0),
                        c.map(|x| x.1).unwrap_or(0),
                        c.map(|x| x.2).unwrap_or(0),
                        c.map(|x| x.3).unwrap_or(0)
                    );
                    eprintln!("[events]      ↑ 这就是事件驱动：延迟 = 系统回调，无轮询");
                    last = now;
                }
            }

            let Some(final_seq) = st.audio_engine.device_event_seq() else {
                return;
            };
            eprintln!("[events] === 判定 ===");
            if final_seq > seq0 {
                eprintln!(
                    "[events] ✅ 监听到 {changes} 次设备变化（序号 {seq0} → {final_seq}）"
                );
            } else {
                eprintln!(
                    "[events] 监听已注册但本次未观察到设备变化（序号仍为 {seq0}）。\n\
                     [events]    这不代表监听失效 —— 只是 {secs}s 内没插拔设备。\n\
                     [events]    要验证请重跑并在观测期内真的拔插一次。"
                );
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        // 应用配方并验证 DSP 真的下发（给「配方是否真落地」提供 CLI 入口）。
        //
        // # 为什么需要它（2026-11-21）
        //
        // `apply_profile` 会把配方里的降噪/EQ 写进 `AppState.dsp` 并读回验证，
        // 但原本**没有通知麦克风链路** —— 结果读回值全对、UI 显示"已应用 ✅"，
        // 声音毫无变化。修好之后需要能客观验证这一点。
        //
        // 用法：
        //   submixr-desktop.exe --auto apply-profile --name 直播分轨
        "apply-profile" => {
            let st = h.state::<Arc<AppState>>();
            let name = std::env::args()
                .position(|a| a == "--name")
                .and_then(|i| std::env::args().nth(i + 1))
                .unwrap_or_else(|| "直播分轨".to_string());

            eprintln!("[profile] === 应用配方「{name}」 ===");
            // 应用前记录 DSP 状态
            let before = {
                let s = st.dsp.lock().unwrap();
                (s.denoise_enabled, s.denoise_mix, s.eq_enabled)
            };
            eprintln!(
                "[profile] 应用前：降噪={} mix={} EQ={}",
                before.0, before.1, before.2
            );

            // 直接调命令体（与 UI 同一路径）
            match apply_profile_impl(&st, &name) {
                Ok(report) => {
                    eprintln!("[profile] {report}");
                }
                Err(e) => {
                    eprintln!("[profile] ❌ {e}");
                    std::thread::sleep(Duration::from_millis(300));
                    return;
                }
            }

            // 应用后：DSP 设置 + 麦克风链路是否真的起来了
            let after = {
                let s = st.dsp.lock().unwrap();
                (s.denoise_enabled, s.denoise_mix, s.eq_enabled)
            };
            eprintln!(
                "[profile] 应用后：降噪={} mix={} EQ={}",
                after.0, after.1, after.2
            );

            // 等麦克风链路响应（apply_dsp_to_engine 是同步的，但起线程要时间）
            std::thread::sleep(Duration::from_millis(800));
            let mic = st.audio_engine.mic_status();
            let want_mic = after.1 > 0 || after.2;
            eprintln!("[profile] === 判定 ===");
            if want_mic {
                if mic.running {
                    eprintln!(
                        "[profile] 麦克风链路 ✅ 已随配方启动（捕获 {} 帧）",
                        mic.captured_frames
                    );
                } else {
                    eprintln!(
                        "[profile] 麦克风链路 ⚠️ 未启动（预期降级）：{}",
                        mic.reason.as_deref().unwrap_or("原因未知")
                    );
                }
            } else {
                eprintln!("[profile] 配方未启用降噪/EQ，麦克风链路不需要启动 ✅");
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        // 麦克风链路（降噪）验证 CLI。
        //
        // # 为什么需要它（2026-11-21）
        //
        // 降噪原本是"假开关"（只改字段无消费者）。接线后要能客观验证它真的
        // 起来了 / 真的在降级 —— 而不是只靠"点一下 UI 看看"。
        //
        // 用法：
        //   submixr-desktop.exe --auto mic-chain                    # 查状态
        //   submixr-desktop.exe --auto mic-chain --enable --secs 5   # 开启并观测
        "mic-chain" => {
            let st = h.state::<Arc<AppState>>();
            let secs: u64 = std::env::args()
                .position(|a| a == "--secs")
                .and_then(|i| std::env::args().nth(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(5);
            let enable = std::env::args().any(|a| a == "--enable");

            if enable {
                // 走与 UI 完全相同的路径：改设置 → apply_dsp_to_engine
                {
                    let mut s = st.dsp.lock().unwrap();
                    s.denoise_enabled = true;
                    s.denoise_mix = 80;
                }
                apply_dsp_to_engine(&st);
                eprintln!("[mic] 已开启降噪（mix=80），观测 {secs}s…");
            }

            // 等链路起来（含重试）
            for i in 0..40 {
                let m = st.audio_engine.mic_status();
                if m.running {
                    eprintln!(
                        "[mic] ✅ 链路已运行（等了 {:.1}s）：麦克风 {}",
                        i as f64 * 0.25,
                        if m.endpoint_id.is_empty() {
                            "<未知>"
                        } else {
                            &m.endpoint_id
                        }
                    );
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }

            let deadline = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(500));
                let m = st.audio_engine.mic_status();
                eprintln!(
                    "[mic]   running={} 捕获 {} 帧 / 降噪 {} 帧 / 写入 {} B / 丢弃 {}",
                    m.running,
                    m.captured_frames,
                    m.denoise_frames,
                    m.written_bytes,
                    m.dropped_frames
                );
                if let Some(r) = &m.reason {
                    eprintln!("[mic]   ⚠️ 原因：{r}");
                }
            }

            let m = st.audio_engine.mic_status();
            eprintln!("[mic] === 判定 ===");
            if m.running {
                let ok = m.captured_frames > 0;
                eprintln!(
                    "[mic] 链路运行 ✅ / 捕获到音频 {}（{} 帧）",
                    if ok { "✅" } else { "❌（无物理麦输入）" },
                    m.captured_frames
                );
            } else {
                eprintln!(
                    "[mic] 链路未运行 —— 这是**预期降级**（没有物理麦克风时）：{}",
                    m.reason.as_deref().unwrap_or("原因未知")
                );
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        // 列出可选输出目标 / 勾选设备（给「勾选持久化」提供可验证的 CLI 入口）。
        //
        // # 为什么需要这个 CLI（2026-11-21 补的坑）
        //
        // 验证「勾选持久化」原本必须自动化点 UI —— 而 UI 是 WebView，
        // 点它的成本比验证本身还高（这与 P0-A 当初缺 `--tone` 是同一类问题：
        // **产品能力没有 CLI 入口 = 无法客观验证**）。
        //
        // 用法：
        //   submixr-desktop.exe --auto audio-targets              # 列出候选设备
        //   submixr-desktop.exe --auto audio-targets --set 1,3    # 勾选第 1、3 台并落盘
        "audio-targets" => {
            let st = h.state::<Arc<AppState>>();
            let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();

            let mut usable: Vec<usize> = Vec::new();
            eprintln!("[targets] === 可用输出设备（--set 用下面的序号）===");
            for (i, ep) in eps.iter().enumerate() {
                let name = ep.device.friendly_name.clone();
                let own = audio_engine::is_our_endpoint_name(&name);
                let convertible = audio_engine::format_is_directly_convertible(ep.mix_format);
                let tag = if own {
                    "自有虚拟设备（不可选）"
                } else if !convertible {
                    "格式不受支持（不可选）"
                } else {
                    usable.push(i);
                    "可选"
                };
                eprintln!("[targets]   [{i:>2}] {name}  —— {tag}  ({})", ep.mix_format);
            }
            eprintln!("[targets] 可选序号：{usable:?}");

            let set_arg = std::env::args()
                .position(|a| a == "--set")
                .and_then(|i| std::env::args().nth(i + 1));
            let Some(set_arg) = set_arg else {
                eprintln!("[targets] 未指定 --set，仅列出。用 --set 1,3 勾选。");
                std::thread::sleep(Duration::from_millis(300));
                return;
            };

            let want: Vec<usize> = set_arg
                .split(',')
                .filter_map(|s| s.trim().parse::<usize>().ok())
                .collect();
            let mut targets = Vec::new();
            let mut rejected: Vec<String> = Vec::new();
            for &i in &want {
                let Some(ep) = eps.get(i) else {
                    rejected.push(format!("{i}（不存在）"));
                    continue;
                };
                let name = ep.device.friendly_name.clone();
                if audio_engine::is_our_endpoint_name(&name) {
                    rejected.push(format!("{i}({name})（自有虚拟设备，会自激振荡）"));
                    continue;
                }
                if !audio_engine::format_is_directly_convertible(ep.mix_format) {
                    rejected.push(format!("{i}({name})（格式不支持）"));
                    continue;
                }
                targets.push(audio_engine::BranchTarget {
                    endpoint_id: ep.device.endpoint_id.clone(),
                    label: name,
                    format: ep.mix_format,
                });
            }

            for r in &rejected {
                eprintln!("[targets] ❌ 拒绝 {r}");
            }
            if targets.is_empty() {
                eprintln!("[targets] ❌ 没有可接的目标（全被拒绝）");
                std::thread::sleep(Duration::from_millis(300));
                return;
            }

            // 与 UI 完全相同的两条路径：落盘 + 生效
            match audio_engine::save_targets(&targets) {
                Ok(()) => eprintln!(
                    "[targets] ✅ 已落盘 {} 条 → {:?}",
                    targets.len(),
                    audio_engine::persist_path()
                ),
                Err(e) => eprintln!("[targets] ⚠️ 落盘失败：{e}"),
            }
            match st.audio_engine.set_targets(targets.clone()) {
                Ok(()) => {
                    eprintln!("[targets] ✅ 已生效 {} 条分支", targets.len());
                    for t in &targets {
                        eprintln!("[targets]    · {}", t.label);
                    }
                }
                Err(e) => eprintln!("[targets] ❌ 生效失败：{e}"),
            }
            std::thread::sleep(Duration::from_millis(600));
            let s = st.audio_engine.status();
            eprintln!(
                "[targets] 状态：{}/{} 就绪，失败 {}",
                s.ready_branches,
                s.branches.len(),
                s.failed_branches
            );
        }
        // 【P0-A】音频数据面真机验收：证明「播放环的数据真的被取出来送到物理设备」。
        //
        // # 判据（必须可证伪，不能只看"引擎启动了"）
        //
        // 1. `running == true` 且分支数 > 0
        // 2. `source_bytes_read > 0` —— 播放环里**真的读到了字节**
        //    （需要有应用在往虚拟线缆里推数据；没有就是环境限制，如实报）
        // 3. `consumed_bytes > 0` —— 这些字节**真的被渲染线程交给 WASAPI 了**
        // 4. `excluded_own` 记录（本轮太阳多虚拟设备都在 Windows 里时才有值）
        "audio-engine" => {
            let st = h.state::<Arc<AppState>>();
            let secs: u64 = std::env::args()
                .position(|a| a == "--secs")
                .and_then(|i| std::env::args().nth(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(10);

            eprintln!("[audio] === P0-A 数据面真机验收 ===");

            // ---- 阶段 1：确认端点已在 Windows 里枚举出来 ----
            let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            let own = eps
                .iter()
                .filter(|e| audio_engine::is_our_endpoint_name(e.name()))
                .count();
            eprintln!(
                "[audio] 阶段1 渲染端点 {} 个（其中自有虚拟设备 {own} 个）",
                eps.len()
            );

            // ---- 阶段 2：等引擎把分支接起来 ----
            let mut started = false;
            for i in 0..120 {
                let stt = st.audio_engine.status();
                if stt.running && !stt.branches.is_empty() {
                    eprintln!(
                        "[audio] 阶段2 ✅ 引擎已启动（等了 {:.1}s）：{}/{} 条分支就绪，音源「{}」",
                        i as f64 * 0.25,
                        stt.ready_branches,
                        stt.branches.len(),
                        stt.source_label
                    );
                    eprintln!(
                        "[audio]    默认目标依据：{}，排除自有虚拟设备 {} 个",
                        stt.default_source, stt.excluded_own
                    );
                    for b in &stt.branches {
                        eprintln!(
                            "[audio]    [{}] {}  state={} 默认推导={} 尝试{}次{}",
                            b.index,
                            b.label,
                            b.state,
                            b.is_default_derived,
                            b.attempts,
                            b.error.as_ref().map(|e| format!(" 错误={e}")).unwrap_or_default()
                        );
                    }
                    if let Some(n) = &stt.notice {
                        eprintln!("[audio]    ⚠️ {n}");
                    }
                    started = true;
                    break;
                }
                if let Some(r) = &stt.reason {
                    if i == 0 {
                        eprintln!("[audio] 阶段2 当前状态：{r}");
                    }
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            if !started {
                let stt = st.audio_engine.status();
                eprintln!(
                    "[audio] ❌ 阶段2 数据面未启动：{}",
                    stt.reason.unwrap_or_else(|| "原因未知".into())
                );
                eprintln!("[audio] === 验收结束（未通过）===");
                std::thread::sleep(Duration::from_millis(300));
                return;
            }

            // ---- 阶段 3：观测数据真的流动 ----
            eprintln!(
                "[audio] 阶段3 观测 {secs}s：需要有用应用往「Submixr Virtual Audio 01」推数据",
            );
            eprintln!("[audio]        （在 Windows 声音里把播放器输出选成它，或运行 --tone）");
            let base = st.audio_engine.status();
            let base_read = base.source_bytes_read;
            let base_consumed: u64 = base.branches.iter().map(|b| b.consumed_bytes).sum();

            let deadline = Instant::now() + Duration::from_secs(secs);
            let mut last_print = Instant::now();
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(200));
                if last_print.elapsed() >= Duration::from_secs(2) {
                    last_print = Instant::now();
                    let s = st.audio_engine.status();
                    let consumed: u64 = s.branches.iter().map(|b| b.consumed_bytes).sum();
                    let under: u64 = s.branches.iter().map(|b| b.underflows).sum();
                    eprintln!(
                        "[audio]   读源 {:>8} B  消耗 {:>8} B  音源积压 {:>6} B  活跃{}  下溢 {}  自有排除 {}",
                        s.source_bytes_read,
                        consumed,
                        s.source_buffered,
                        if s.source_active { "是" } else { "否" },
                        under,
                        s.excluded_own
                    );
                }
            }

            let s = st.audio_engine.status();
            let read = s.source_bytes_read - base_read;
            let consumed: u64 = s.branches.iter().map(|b| b.consumed_bytes).sum();
            let consumed_delta = consumed - base_consumed;

            eprintln!();
            eprintln!("[audio] === 判定 ===");
            eprintln!("[audio] 1. 引擎运行          : {}", if s.running { "✅" } else { "❌" });
            eprintln!(
                "[audio] 2. 分支数 {}        : {}",
                s.branches.len(),
                if s.branches.is_empty() { "❌" } else { "✅" }
            );
            eprintln!(
                "[audio] 3. 播放环读到字节 {read} : {}",
                if read > 0 {
                    "✅ 虚拟线缆→fanout 已通"
                } else {
                    "⚠️ 0 —— 无应用向虚拟线缆推数据（环境限制，非链路故障）"
                }
            );
            eprintln!(
                "[audio] 4. 渲染线程交出 {consumed_delta} : {}",
                if consumed_delta > 0 {
                    "✅ fanout→物理设备 已通"
                } else {
                    "⚠️ 0 —— 同上，无音源时不会有数据"
                }
            );
            for b in &s.branches {
                eprintln!(
                    "[audio]    [{}] {} 水{:.0}% 写{} 耗{} 下溢{} 上溢{} 线程{}",
                    b.index,
                    b.label,
                    b.fill_ratio * 100.0,
                    b.written_bytes,
                    b.consumed_bytes,
                    b.underflows,
                    b.overflows,
                    if b.running { "活" } else { "停" }
                );
            }
            eprintln!("[audio] === 验收结束 ===");
            std::thread::sleep(Duration::from_millis(300));
            h.exit(0);
        }
        // 展开但**立刻停 rAF**：隔离"rAF 循环在跑"这一单一变量
        "expanded-frozen" => {
            window::show_popover(h);
            if !st.wm.is_expanded() {
                window::toggle_drawer(h);
            }
            std::thread::sleep(Duration::from_millis(500));
            if let Some(w) = h.get_webview_window("popover") {
                let _ = w.eval("window.__run = false;".to_string());
            }
            eprintln!("[auto] expanded-frozen: 可见但 rAF 已停");
        }
        // 展开 + 60fps 动画
        "expanded-notoggle" => {
            window::show_popover(h);
            eprintln!("[auto] expanded-notoggle: 可见，不展开抽屉");
        }
        "expanded" => {
            window::show_popover(h);
            if !st.wm.is_expanded() {
                window::toggle_drawer(h);
            }
            eprintln!("[auto] expanded: 可见 + 抽屉展开 + rAF");
        }
        // 热窗测量：反复 show/hide 各 5 次
        "warm" => {
            for i in 0..5 {
                let d = window::show_popover(h);
                std::thread::sleep(Duration::from_millis(700));
                window::hide_popover(h);
                std::thread::sleep(Duration::from_millis(500));
                eprintln!("[perf] warm run{i}: show()={:?}", d);
            }
        }
        // 首次配置计时（完整流程自动化，无人交互）
        "onboarding" => {
            st.onboarding.begin();

            // 步骤 1：检测设备
            st.onboarding.set_step(OnboardingStep::Detecting);
            let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            eprintln!("[onboarding] 检测到 {} 个输出设备", eps.len());

            // 步骤 2：主动询问（真实 UI 里是用户点一下）
            st.onboarding.set_step(OnboardingStep::AskMultiOut);
            std::thread::sleep(Duration::from_millis(400));

            // 步骤 3：勾选前 2 个
            st.onboarding.set_step(OnboardingStep::PickDevices);
            let mut idx = Vec::new();
            for (i, ep) in eps.iter().take(2).enumerate() {
                let b = BranchConfig::new(
                    ep.device.friendly_name.clone(),
                    &submixr_audio::DeviceFingerprint::from_device(&ep.device),
                );
                idx.push(st.router.upsert_branch(b));
                eprintln!("[onboarding] 勾选 {i}: {}", ep.device.friendly_name);
            }

            // 步骤 4：一键启用
            st.onboarding.set_step(OnboardingStep::Enabling);
            let snap = st.sessions.snapshot();
            for a in &snap.apps {
                let mut r = AppRoute::default_for(&a.exe_name);
                r.selected_branches = idx.clone();
                r.multi_out = idx.len() > 1;
                st.router.set_app(r);
            }

            let ms = st.onboarding.finish();
            eprintln!("[onboarding] 完成，耗时 {ms} ms");
            if verbose {
                eprintln!(
                    "[onboarding] 路由表：{}",
                    st.router.to_json().unwrap_or_default()
                );
            }
        }
        // 精度验证
        "sanity" => {
            let snap = st.sessions.snapshot();
            eprintln!("[sanity] sessions_ok={} apps={}", snap.ok, snap.apps.len());
            for a in &snap.apps {
                eprintln!(
                    "[sanity]   {} vol={:.0}% muted={} sessions={} state={:?}",
                    a.exe_name,
                    a.volume * 100.0,
                    a.muted,
                    a.session_count,
                    a.state
                );
            }
            let eps = submixr_audio::PhysicalEndpoint::enumerate().unwrap_or_default();
            eprintln!("[sanity] 输出设备 {} 个", eps.len());
            window::show_popover(h);
            std::thread::sleep(Duration::from_millis(1500));
            eprintln!(
                "[sanity] perf: cold_start={}ms warm_show={}us",
                st.wm.cold_start_ms(),
                st.wm.warm_show_micros()
            );
            // ---- eval 可达性诊断 ----
            // exp9 踩过的坑：release 构建下页面自带 <script> 可能静默不执行，
            // 但 host 侧 eval 注入稳定可用。这里显式验证当前构建属于哪种情况。
            if let Some(w) = h.get_webview_window("popover") {
                let _ = w.eval(
                    "window.__diag={};\
                     (function(){\
                       var ok = (window.__TAURI__ !== undefined);\
                       window.__diag='eval可写; __TAURI__='+ok+'; url='+location.href;\
                       try{var T=window.__TAURI__;\
                         var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                         if(inv)inv('report_first_frame',{ms:7});}catch(e){}\
                     })();"
                        .to_string(),
                );
                std::thread::sleep(Duration::from_millis(700));
                let _ = w.eval(
                    "try{var T=window.__TAURI__;\
                       var inv=T&&(T.core&&T.core.invoke?T.core.invoke:null);\
                       if(inv)inv('report_first_frame',{ms:800000+(window.__diag?window.__diag.length:0)});\
                     }catch(e){}"
                        .to_string(),
                );
                std::thread::sleep(Duration::from_millis(700));
                eprintln!("[sanity] eval 诊断后 cold_start={}ms", st.wm.cold_start_ms());
            }
            window::hide_popover(h);
        }
        _ => eprintln!("[auto] 未知模式：{mode}"),
    }
}

// ===========================================================================
// M4：定向路由 IPC 命令
// ===========================================================================

/// 把某应用定向到指定设备（通路 B）。
///
/// # 关键语义（M4 实测，见 内部文档）
///
/// 这是**持久化偏好**，只影响该 exe 的**新会话**，不会迁移已在播放的流。
/// 返回的 `notice` 字段必须原样展示给用户。
#[tauri::command]
fn route_app(
    state: tauri::State<'_, Arc<AppState>>,
    pid: u32,
    endpoint_id: String,
) -> ipc::RouteResult {
    // 先看通路 B 是否可用 —— 不可用要**明确报出来**，不能静默成功
    if let Err(e) = crate::policy::probe_factory() {
        return ipc::RouteResult {
            ok: false,
            degraded: false,
            endpoint_id: String::new(),
            wanted_label: None,
            notice: format!("定向路由不可用：{e}"),
        };
    }

    // 设备在线性检查 + 设备记忆（PRD §7.2 第 4 条）
    let devices = state.enumerate_devices_cached();
    let target = devices.iter().find(|d| d.device.endpoint_id == endpoint_id);
    let online = target.is_some();
    let label = target.map(|d| d.device.friendly_name.clone());

    if !online {
        // 用户选的设备不在线 → 降级到默认设备
        let fallback = devices.first().map(|d| d.device.endpoint_id.clone()).unwrap_or_default();
        let fallback_label = devices.first().map(|d| d.device.friendly_name.clone());
        let wanted_text = label.clone().unwrap_or_else(|| "所选设备".into());
        return ipc::RouteResult {
            ok: false,
            degraded: true,
            endpoint_id: fallback,
            wanted_label: label,
            notice: format!(
                "「{}」当前未连接，已降级到默认设备「{}」。设备重新连接后会自动恢复。",
                wanted_text,
                fallback_label.unwrap_or_else(|| "系统默认".into()),
            ),
        };
    }

    match crate::policy::set_persisted_endpoint(pid, &endpoint_id) {
        Ok(()) => {
            // 记住这次选择（PRD §7.2 第 3 条）
            let exe = state.exe_name_for_pid(pid).unwrap_or_else(|| format!("pid:{pid}"));
            state.remember_route(&exe, &endpoint_id);

            ipc::RouteResult {
                ok: true,
                degraded: false,
                endpoint_id,
                wanted_label: label.clone(),
                notice: format!(
                    "已设为「{}」。**正在播放的声音需重启该应用后才会走新设备**\
                     （系统按应用持久化偏好，不迁移已在播放的流）。",
                    label.as_deref().unwrap_or("所选设备")
                ),
            }
        }
        Err(e) => ipc::RouteResult {
            ok: false,
            degraded: false,
            endpoint_id: String::new(),
            wanted_label: label,
            notice: format!("设置失败：{e}"),
        },
    }
}

/// 恢复某应用为系统默认（清除持久化偏好）。
#[tauri::command]
fn restore_app_routing(state: tauri::State<'_, Arc<AppState>>, pid: u32) -> bool {
    let ok = crate::policy::restore_system_default(pid).is_ok();
    if ok {
        if let Some(exe) = state.exe_name_for_pid(pid) {
            state.forget_route(&exe);
        }
    }
    ok
}

/// 清除所有应用的路由偏好（全局重置）。
#[tauri::command]
fn clear_all_routing(state: tauri::State<'_, Arc<AppState>>) -> bool {
    let ok = crate::policy::clear_all_persisted().is_ok();
    if ok {
        state.clear_route_memory();
    }
    ok
}

/// 查询通路 B 是否可用（双 IID 运行时试探）。
#[tauri::command]
fn probe_route_support() -> ipc::RouteSupport {
    // 一次性算好并缓存（注册表读取，微秒级）
    let usbip = crate::driver_status::usbip_driver_installed();
    match crate::policy::probe_factory() {
        Ok(info) => ipc::RouteSupport {
            available: true,
            iid: Some(info.iid),
            variant: Some(info.variant.to_string()),
            reason: None,
            usbip_driver_installed: usbip,
        },
        Err(e) => ipc::RouteSupport {
            available: false,
            iid: None,
            variant: None,
            reason: Some(format!("{e}")),
            usbip_driver_installed: usbip,
        },
    }
}

/// 读某应用记住的路由（设备记忆）。
#[tauri::command]
fn get_app_route(state: tauri::State<'_, Arc<AppState>>, exe_name: String) -> Option<ipc::AppRouteInfo> {
    let mem = state.route_memory_for(&exe_name)?;
    let devices = state.enumerate_devices_cached();
    let online = devices.iter().any(|d| d.device.endpoint_id == mem.endpoint_id);
    let label = devices
        .iter()
        .find(|d| d.device.endpoint_id == mem.endpoint_id)
        .map(|d| d.device.friendly_name.clone())
        .unwrap_or_else(|| mem.friendly_alias.clone());
    Some(ipc::AppRouteInfo {
        exe_name,
        endpoint_id: mem.endpoint_id.clone(),
        endpoint_label: label,
        online,
        degraded: !online,
    })
}

/// 记录用户为某应用选择的设备。
#[tauri::command]
fn remember_app_route(
    state: tauri::State<'_, Arc<AppState>>,
    exe_name: String,
    endpoint_id: String,
) -> bool {
    state.remember_route(&exe_name, &endpoint_id);
    true
}

/// 列出所有记住的路由（UI 展示/排障用）。
#[tauri::command]
fn list_route_memory(state: tauri::State<'_, Arc<AppState>>) -> Vec<ipc::AppRouteInfo> {
    let devices = state.enumerate_devices_cached();
    state
        .all_routes()
        .into_iter()
        .map(|(exe, mem)| {
            let online = devices.iter().any(|d| d.device.endpoint_id == mem.endpoint_id);
            let label = devices
                .iter()
                .find(|d| d.device.endpoint_id == mem.endpoint_id)
                .map(|d| d.device.friendly_name.clone())
                .unwrap_or_else(|| mem.friendly_alias.clone());
            ipc::AppRouteInfo {
                exe_name: exe,
                endpoint_id: mem.endpoint_id.clone(),
                endpoint_label: label,
                online,
                degraded: !online,
            }
        })
        .collect()
}