//! 播放数据面 IPC 状态快照 DTO。

use serde::Serialize;

/// 单分支状态（给 UI / 日志）。
#[derive(Debug, Clone, Serialize)]
pub struct AudioBranchStatusDto {
    /// 分支索引（0 起）。
    pub index: usize,
    /// 目标端点友好名。
    pub label: String,
    /// WASAPI 端点 ID。
    pub endpoint_id: String,
    /// 分支生命周期：`starting` | `running` | `failed` | `stopped`。
    pub state: String,
    /// `failed` 时的中文原因 + 原始 HRESULT；其余为 `None`。
    pub error: Option<String>,
    /// 已尝试启动次数（最多 4 次）。
    pub attempts: u32,
    /// 是否由"默认策略"选中（而非用户手动勾选）。
    pub is_default_derived: bool,
    /// 该分支混音格式描述。
    pub format: String,
    /// 当前水位比例 0.0–1.0（PI 的目标是 0.5）。
    pub fill_ratio: f32,
    /// 下溢次数。
    pub underflows: u64,
    /// 上溢（丢弃）次数。
    pub overflows: u64,
    /// 已写入该分支的字节数。
    pub written_bytes: u64,
    /// 该分支已消耗的字节数。
    pub consumed_bytes: u64,
    /// 当前分路增益 0.0–1.0。
    pub gain: f64,
    /// 当前延迟补偿（毫秒）。
    pub delay_ms: i32,
    /// 缓冲容量（字节）。
    pub capacity_bytes: usize,
    /// 当前缓冲深度对应的延迟（毫秒）。
    pub buffer_latency_ms: f64,
    /// 该分支渲染线程是否活着。
    pub running: bool,
}

/// 引擎状态（IPC `get_audio_engine_status` 的载荷）。
#[derive(Debug, Clone, Serialize)]
pub struct AudioEngineStatusDto {
    /// 引擎是否在跑。
    pub running: bool,
    /// 是否可用。
    pub available: bool,
    /// 不可用原因（不可用时非空）。
    pub reason: Option<String>,
    /// 音源线缆名。
    pub source_label: String,
    /// 音源播放口是否激活。
    pub source_active: bool,
    /// 音源积压字节数。
    pub source_buffered: usize,
    /// 音源累计读出字节数。
    pub source_bytes_read: u64,
    /// 音源欠载次数。
    pub source_underruns: u64,
    /// 引擎运行时长（秒）。
    pub uptime_secs: f64,
    /// 各分支状态。
    pub branches: Vec<AudioBranchStatusDto>,
    /// 各分支当前 PI 补偿比例。
    pub drift_ratios: Vec<f64>,
    /// 被排除的自有虚拟设备数。
    pub excluded_own: usize,
    /// 因采样率/声道不匹配被跳过的端点数。
    pub unsupported_format: usize,
    /// 因超过分支上限未启用的端点数。
    pub over_capacity: usize,
    /// 真正在出声的分支数。
    pub ready_branches: usize,
    /// 失败的分支数。
    pub failed_branches: usize,
    /// 默认目标的选取依据。
    pub default_source: String,
    /// 需要提示用户的说明（正常时 `None`）。
    pub notice: Option<String>,
}
