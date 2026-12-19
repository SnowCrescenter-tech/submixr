//! 桌面端全局共享状态 `AppState`、引导状态机及 DSP 运行期设置。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;

use crate::app_icon;
use crate::app_routing;
use crate::app_settings;
use crate::art_tokens;
use crate::audio_engine;
use crate::bluetooth_sink;
use crate::hotkeys;
use crate::ipc::Telemetry;
use crate::matrix_engine;
use crate::mirror_engine;
use crate::router::Router;
use crate::runtime_util::lock_unpoison;
use crate::session::SessionHandle;
use crate::virtual_audio;
use crate::window::WindowManager;
use crate::wireless_battery;

/// 首次配置流程的步骤（PRD §10.1「首次配置耗时 <= 60 秒」）。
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
    pub fn new() -> Self {
        Self::new_with_completed(false)
    }

    pub fn new_with_completed(done: bool) -> Self {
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

    pub fn reset(&self) {
        self.completed.store(false, Ordering::SeqCst);
        *lock_unpoison(&self.started_at) = None;
        *lock_unpoison(&self.step) = OnboardingStep::Detecting;
    }

    pub fn begin(&self) {
        *lock_unpoison(&self.started_at) = Some(Instant::now());
        *lock_unpoison(&self.step) = OnboardingStep::Detecting;
    }

    pub fn set_step(&self, s: OnboardingStep) {
        *lock_unpoison(&self.step) = s;
    }

    pub fn step(&self) -> OnboardingStep {
        *lock_unpoison(&self.step)
    }

    pub fn finish(&self) -> u64 {
        let ms = lock_unpoison(&self.started_at)
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.elapsed_ms.store(ms, Ordering::SeqCst);
        self.completed.store(true, Ordering::SeqCst);
        self.set_step(OnboardingStep::Done);
        ms
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed_ms.load(Ordering::SeqCst)
    }

    pub fn completed(&self) -> bool {
        self.completed.load(Ordering::SeqCst)
    }
}

impl Default for Onboarding {
    fn default() -> Self {
        Self::new()
    }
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
            band_gains: vec![0.0; 10],
            band_freqs: vec![
                31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
            ],
        }
    }
}

impl DspSettings {
    pub fn from_app_settings(cfg: &app_settings::AppSettings) -> Self {
        let mut s = Self {
            denoise_enabled: cfg.denoise_enabled,
            denoise_mix: cfg.denoise_mix.min(100),
            vad_threshold: cfg.denoise_vad_threshold.clamp(0.0, 0.95),
            max_attenuation_db: cfg.denoise_max_attenuation_db.clamp(0.0, 40.0),
            eq_enabled: cfg.eq_enabled,
            preamp_db: cfg.preamp_db.clamp(-20.0, 20.0),
            ..Self::default()
        };
        if cfg.band_gains.len() == s.band_gains.len() {
            s.band_gains = cfg.band_gains.clone();
        }
        s
    }
}

/// 应用全局共享状态（所有字段均可安全跨线程访问）。
pub struct AppState {
    pub wm: Arc<WindowManager>,
    pub router: Arc<Router>,
    pub sessions: SessionHandle,
    pub telemetry: Arc<Telemetry>,
    pub onboarding: Arc<Onboarding>,
    /// 物理设备枚举缓存（仅在显式刷新或拓扑回调时更新）。
    pub device_cache: Mutex<Vec<submixr_audio::EndpointInfo>>,
    /// 设备路由记忆（PRD §7.2 第 3 条）。
    pub route_memory: Mutex<Vec<(String, submixr_audio::DeviceFingerprint)>>,
    /// M5 DSP 设置（降噪 + EQ）。
    pub dsp: Mutex<DspSettings>,
    /// 虚拟音频子系统（USB/IP 服务端 + 动态挂载池）。
    pub virt_audio: Mutex<Option<virtual_audio::VirtualAudioSubsystem>>,
    pub registrations: Arc<virtual_audio::RegistrationWatch>,
    /// 蓝牙音频接收子系统（Windows 原生 A2DP Sink + 可选 CoD 伪装）。
    pub bt_sink: Arc<bluetooth_sink::BluetoothSinkManager>,
    /// 无线外设电量监测（低频缓存 + 惰性按需采样，避免干扰高回报率外设）。
    pub wireless_battery: Arc<wireless_battery::WirelessBatteryManager>,
    /// 兼容数据面与虚拟麦克风链路宿主。
    pub audio_engine: Arc<audio_engine::AudioEngine>,
    /// N×M 多线缆矩阵混音数据面。
    pub matrix_engine: Arc<matrix_engine::MatrixEngine>,
    /// 拷贝镜像引擎（Process Loopback / Device Loopback，兼容设备池锁死应用）。
    pub mirror_engine: Arc<mirror_engine::MirrorEngine>,
    /// Per-App 独立多设备路由表与线缆池状态机。
    pub app_routes: Mutex<app_routing::AppRouteManager>,
    /// 持久化设置（引导状态 / 视图模式 / 缓冲延迟 / 高级降噪）。
    pub settings: Mutex<app_settings::AppSettings>,
    /// 已绑定应用的真实 `.exe` 图标缓存。
    pub icon_cache: app_icon::IconCache,
    /// 已成功提交的进程端点及失败退避状态，写入由协调锁串行化。
    pub last_applied_bindings: Mutex<crate::policy::BindingCache>,
    /// 当前物理系统默认输出设备 ID 缓存。
    pub default_render_cache: Mutex<Option<String>>,
    /// 主输出当前静音标志（用于驱动系统托盘 Muted 状态）。
    pub default_out_muted: AtomicBool,
    /// 系统托盘句柄。
    pub tray_icon: Mutex<Option<tauri::tray::TrayIcon>>,
    /// 托盘图标状态缓存，仅在 `(TrayState, TaskbarTheme, tooltip)` 变化时刷新。
    pub tray_cache: Mutex<Option<(art_tokens::TrayState, art_tokens::TaskbarTheme, String)>>,
    /// 全局静音快捷键管理器。
    pub hotkey_mgr: hotkeys::HotkeyManager,
    /// 串行化多设备路由规划与策略下发，防止并发更新覆盖 `last_applied_bindings`。
    pub reconcile_lock: Mutex<()>,
}

impl AppState {
    /// 读取设备枚举缓存（不加锁访问 WASAPI）。
    pub fn enumerate_devices_cached(&self) -> Vec<submixr_audio::EndpointInfo> {
        lock_unpoison(&self.device_cache).clone()
    }

    /// 从 pid 读 exe 名（用于设备记忆键）。
    pub fn exe_name_for_pid(&self, pid: u32) -> Option<String> {
        self.sessions.exe_name_for_pid(pid)
    }

    /// 记住某应用的路由选择。
    pub fn remember_route(&self, exe_name: &str, endpoint_id: &str) {
        let devices = self.enumerate_devices_cached();
        let Some(dev) = devices.iter().find(|d| d.device.endpoint_id == endpoint_id) else {
            return;
        };
        let fp = submixr_audio::DeviceFingerprint::from_device(&dev.device);
        let key = exe_name.to_ascii_lowercase();
        let mut mem = lock_unpoison(&self.route_memory);
        mem.retain(|(e, _)| e != &key);
        mem.push((key, fp));
    }

    /// 忘记某应用的路由。
    pub fn forget_route(&self, exe_name: &str) {
        let key = exe_name.to_ascii_lowercase();
        lock_unpoison(&self.route_memory).retain(|(e, _)| e != &key);
    }

    /// 清空路由记忆。
    pub fn clear_route_memory(&self) {
        lock_unpoison(&self.route_memory).clear();
    }

    /// 查询某应用记住的路由。
    pub fn route_memory_for(&self, exe_name: &str) -> Option<submixr_audio::DeviceFingerprint> {
        let key = exe_name.to_ascii_lowercase();
        lock_unpoison(&self.route_memory)
            .iter()
            .find(|(e, _)| e == &key)
            .map(|(_, fp)| fp.clone())
    }

    /// 所有已记住的路由。
    pub fn all_routes(&self) -> Vec<(String, submixr_audio::DeviceFingerprint)> {
        lock_unpoison(&self.route_memory).clone()
    }
}
