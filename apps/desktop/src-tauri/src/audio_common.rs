//! 音频引擎公共契约：分支生命周期状态、设备过滤与格式兼容性判定、WASAPI 错误解释。
//!
//! 由 `audio_engine` 与 `matrix_engine` 共同依赖，打破两者间的反向耦合。

use submixr_audio::format::AudioFormat;
use submixr_audio::SAMPLE_RATE;
use submixr_virt::branding;
use submixr_virt::CHANNELS;

/// 延迟补偿的对称上限（毫秒）。
pub const DELAY_LIMIT_MS: i32 = 150;

/// 判断一个 WASAPI 端点友好名是否属于 Submixr 自有的虚拟设备，防止自激振荡回环。
#[must_use]
pub fn is_our_endpoint_name(display_name: &str) -> bool {
    branding::is_our_endpoint_name(display_name)
}

/// 该端点能否作为输出分支目标（仅检查身份，排除自有虚拟设备）。
#[must_use]
pub fn is_target_endpoint(display_name: &str) -> bool {
    !is_our_endpoint_name(display_name)
}

/// 该端点的混音格式能否被 `PcmConverter` 从音源格式直接转换。
#[must_use]
pub fn format_is_directly_convertible(fmt: AudioFormat) -> bool {
    fmt.sample_rate == SAMPLE_RATE && fmt.channels == CHANNELS
}

/// 该端点的原生混音格式能否经由 WASAPI `AUTOCONVERTPCM` 自动适配后参与渲染。
#[must_use]
pub fn format_is_supported_for_render(fmt: AudioFormat) -> bool {
    fmt.is_nyquist_ok() && fmt.channels >= 1
}

/// 单条输出分支的生命周期状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchState {
    /// 已配置，渲染线程尚未确认可用。
    Starting,
    /// 渲染线程已启动并成功 `Initialize`，数据在流。
    Running,
    /// 启动失败，`reason` 为可直接向用户展示的中文原因。
    Failed {
        /// 失败原因。
        reason: String,
        /// 已尝试次数（含首次）。
        attempts: u32,
    },
    /// 被主动停止（引擎重建或关闭）。
    Stopped,
}

impl BranchState {
    /// 是否算就绪态（真正建立了数据面通路）。
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Running)
    }

    /// 是否处于失败态。
    #[must_use]
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// 给 UI 的机器可读状态名。
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Failed { .. } => "failed",
            Self::Stopped => "stopped",
        }
    }

    /// 失败原因（非失败态返回 `None`）。
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Failed { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

/// 把 WASAPI HRESULT 翻译成用户可理解且可操作的原因说明。
#[must_use]
pub fn explain_audio_error(err: &submixr_audio::AudioError) -> String {
    use submixr_audio::AudioError;
    match err {
        AudioError::Wasapi { context, code } => {
            let detail = match *code as u32 {
                0x8889_000A => {
                    "该设备被其它程序独占（AUDCLNT_E_DEVICE_IN_USE）。\
                     常见于 VB-Audio 虚拟线缆 / Voicemeeter 被 OBS、Voicemeeter 或其它\
                     录音软件占用。关掉占用它的程序后点「重试」。"
                }
                0x8889_0001 => "该设备不支持当前格式（AUDCLNT_E_UNSUPPORTED_FORMAT）",
                0x8889_0004 => {
                    "设备已被系统移除或禁用（AUDCLNT_E_DEVICE_INVALIDATED）"
                }
                0x8889_0007 => {
                    "初始化被拒绝（AUDCLNT_E_EXCLUSIVE_MODE_ONLY / 共享模式不可用）"
                }
                0x8889_0008 => "音频引擎未运行（AUDCLNT_E_SERVICE_NOT_RUNNING）",
                _ => "WASAPI 调用失败",
            };
            format!("{detail}（{context} -> 0x{code:08X}）")
        }
        other => other.to_string(),
    }
}
