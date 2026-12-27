//! OS 级单应用定向路由 —— `IAudioPolicyConfigFactory`（PRD §3.3 通路 B）
//!
//! 职责拆分：
//! * [`ffi`]：WinRT 运行时类激活、19 存根 + 3 真实方法的 ABI 虚表及 `HSTRING` 编解码
//! * [`store`]：SWD 设备路径拼接及进程默认音频端点读写/清除
//! * [`probe`]：工厂变体探针、vtable/槽位扫描及真机峰值验证

mod bindings;
mod ffi;
mod probe;
mod store;

#[cfg(test)]
mod tests;

pub(crate) use bindings::{BindingCache, PolicyRequest};
pub use probe::{
    dump_vtable, monitor_endpoint_peaks, probe_clear_only, probe_factory, probe_get_only,
    probe_slot, probe_slot_clear_sig, probe_slot_variant, self_test_write,
};
pub use store::{
    clear_all_persisted, get_persisted_endpoint, list_windows_persisted_render_endpoints,
    restore_system_default, route_to_device, same_nt_and_dos_exe_path, set_persisted_endpoint,
};
