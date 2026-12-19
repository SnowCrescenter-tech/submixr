//! 系统音频控制面（默认设备 / 主音量 / 静音 / 反馈提示音）
//!
//! 职责拆分：
//! * [`policy_cfg`]：未文档化 COM 接口 `IPolicyConfig` 封装与能力探测
//! * [`endpoints`]：默认渲染/采集端点读写、读回校验与设备枚举
//! * [`volume`]：`IAudioEndpointVolume` 主音量与静音控制
//! * [`chime`]：音量测试双音调反馈音生成与异步播放

mod chime;
mod endpoints;
mod policy_cfg;
mod volume;

#[cfg(test)]
mod tests;

pub use chime::play_volume_preview_tone;
pub use endpoints::{
    get_default_capture, get_default_render, get_endpoint_friendly_name_and_mute, get_multimedia_render,
    list_capture_devices, list_managed_endpoints, list_render_devices, open_windows_sound_panel,
    set_default_capture, set_default_capture_for_role, set_default_render,
    set_default_render_for_role, set_endpoint_enabled,
};
pub use policy_cfg::probe_capabilities;
pub use volume::{
    get_endpoint_mute, get_endpoint_volume, get_endpoints_volume_and_mute, set_endpoint_mute,
    set_endpoint_volume,
};
