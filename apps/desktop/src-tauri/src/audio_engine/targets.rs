//! 物理输出分支目标筛选、默认单设备策略与自激振荡防回环过滤。

use submixr_audio::endpoint::EndpointInfo;
use submixr_audio::format::AudioFormat;

use crate::audio_common::{format_is_supported_for_render, is_target_endpoint};

/// 最多同时打开的物理输出分支数量上限（防止虚拟设备全开耗尽句柄与 CPU）。
#[allow(dead_code)]
pub const MAX_BRANCHES: usize = 8;

/// 音源线缆在注册表里的索引（0 = `Submixr Virtual Audio 01`）。
pub const SOURCE_CABLE_INDEX: usize = 0;

/// 一个分支的目标描述（纯数据，可跨线程、可比较）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchTarget {
    /// WASAPI 端点 ID（渲染线程用它 `GetDevice` 重新打开）。
    pub endpoint_id: String,
    /// 用户看到的设备名（日志 / DTO）。
    pub label: String,
    /// 该端点的混音格式（`GetMixFormat()` 的结果）。
    pub format: AudioFormat,
}

/// 端点筛选结果（分项计数供诊断与 UI 透明提示）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetSelection {
    /// 真正要接的分支。
    pub targets: Vec<BranchTarget>,
    /// 被排除的我们自己的虚拟设备数（防自激振荡）。
    pub excluded_own: usize,
    /// 采样率/声道数超出支持范围的端点数。
    pub unsupported_format: usize,
    /// 超过 [`MAX_BRANCHES`] 上限而未启用的端点数。
    pub over_capacity: usize,
}

/// 默认目标的选取依据。
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultTargetSource {
    /// 就是系统默认渲染端点，无退化。
    SystemDefault,
    /// 用户自己勾选的目标。
    UserSelected,
    /// 系统默认是自有虚拟设备，已退化到第一条可用物理端点。
    FallbackFromOwnDevice {
        /// 被跳过的系统默认设备名（给用户看）。
        original: String,
    },
    /// 查不到系统默认端点，已退化。
    FallbackNoSystemDefault,
}

impl DefaultTargetSource {
    /// 是否发生了退化（UI 应提示）。
    #[allow(dead_code)]
    #[must_use]
    pub fn is_degraded(&self) -> bool {
        !matches!(self, Self::SystemDefault | Self::UserSelected)
    }

    /// 返回面向用户的退化说明（正常情况为 `None`）。
    #[must_use]
    pub fn note(&self) -> Option<String> {
        match self {
            Self::SystemDefault | Self::UserSelected => None,
            Self::FallbackFromOwnDevice { original } => Some(format!(
                "系统默认输出是「{original}」（Submixr 虚拟线缆本身），\
                 为避免自激振荡已自动改送到「第一条物理输出设备」。\
                 请在设备列表里手动选择你想要的输出。"
            )),
            Self::FallbackNoSystemDefault => Some(
                "读不到系统默认输出设备，已自动改送到「第一条物理输出设备」。\
                 请在设备列表里手动选择你想要的输出。"
                    .into(),
            ),
        }
    }
}

/// 默认目标的选择结果。
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultSelection {
    /// 选中的目标（`None` = 没有任何可用物理端点）。
    pub target: Option<BranchTarget>,
    /// 选择依据。
    pub source: DefaultTargetSource,
}

/// 首次启动的默认目标：只接 1 条系统默认渲染端点；若它是自有虚拟设备则退化至首条可用物理端点。
#[allow(dead_code)]
#[must_use]
pub fn select_default_target(
    endpoints: &[EndpointInfo],
    system_default_id: Option<&str>,
) -> DefaultSelection {
    let usable: Vec<&EndpointInfo> = endpoints
        .iter()
        .filter(|ep| is_target_endpoint(ep.name()))
        .filter(|ep| format_is_supported_for_render(ep.mix_format))
        .collect();

    let to_target = |ep: &EndpointInfo| BranchTarget {
        endpoint_id: ep.device.endpoint_id.clone(),
        label: ep.device.friendly_name.clone(),
        format: ep.mix_format,
    };

    if let Some(id) = system_default_id {
        if let Some(ep) = endpoints.iter().find(|e| e.device.endpoint_id == id) {
            if is_target_endpoint(ep.name()) && format_is_supported_for_render(ep.mix_format) {
                return DefaultSelection {
                    target: Some(to_target(ep)),
                    source: DefaultTargetSource::SystemDefault,
                };
            }
            if !is_target_endpoint(ep.name()) {
                return DefaultSelection {
                    target: usable.first().map(|e| to_target(e)),
                    source: DefaultTargetSource::FallbackFromOwnDevice {
                        original: ep.device.friendly_name.clone(),
                    },
                };
            }
        }
    }

    DefaultSelection {
        target: usable.first().map(|e| to_target(e)),
        source: DefaultTargetSource::FallbackNoSystemDefault,
    }
}

/// 从枚举结果中筛选用户显式勾选的可用物理输出目标。
#[allow(dead_code)]
#[must_use]
pub fn select_targets(endpoints: &[EndpointInfo], max_branches: usize) -> TargetSelection {
    let mut sel = TargetSelection::default();
    for ep in endpoints {
        if !is_target_endpoint(ep.name()) {
            sel.excluded_own += 1;
            continue;
        }
        if !format_is_supported_for_render(ep.mix_format) {
            sel.unsupported_format += 1;
            continue;
        }
        if sel.targets.len() >= max_branches {
            sel.over_capacity += 1;
            continue;
        }
        sel.targets.push(BranchTarget {
            endpoint_id: ep.device.endpoint_id.clone(),
            label: ep.device.friendly_name.clone(),
            format: ep.mix_format,
        });
    }
    sel
}
