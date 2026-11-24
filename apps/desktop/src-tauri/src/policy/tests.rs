//! `policy` 模块单元测试：虚表槽位数断言、SWD 路径格式与 IID 验证。

use windows::core::HRESULT;

use super::ffi::{
    format_guid, format_hr, IAudioPolicyConfigFactoryVtbl, IID_21H2, IID_DOWNLEVEL, SLOT_CLEAR,
    SLOT_GET, SLOT_SET,
};
use super::store::build_swd_path;

#[test]
fn vtable_is_6_plus_19_plus_3() {
    let slots =
        std::mem::size_of::<IAudioPolicyConfigFactoryVtbl>() / std::mem::size_of::<usize>();
    assert_eq!(slots, 28, "虚表必须是 6+19+3=28 槽");
}

#[test]
fn real_method_slots_match_measured() {
    assert_eq!(SLOT_SET, 6 + 19, "Set 在 IInspectable(6) + 19 个占位之后");
    assert_eq!(SLOT_GET, 6 + 19 + 1);
    assert_eq!(SLOT_CLEAR, 6 + 19 + 2);
}

#[test]
fn swd_path_uses_full_imm_device_id() {
    let full = "{0.0.0.00000000}.{3b00b85b-8384-4b1b-beeb-edd0d36d453f}";
    let got = build_swd_path(full);
    assert_eq!(
        got,
        "\\\\?\\SWD#MMDEVAPI#{0.0.0.00000000}.{3b00b85b-8384-4b1b-beeb-edd0d36d453f}#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
    );
    assert_eq!(build_swd_path("  "), "");
    assert_eq!(build_swd_path(&got), got);
}

#[test]
fn iids_are_documented_values() {
    assert_eq!(
        format_guid(&IID_DOWNLEVEL),
        "{2a59116d-6c4f-45e0-a74f-707e3fef9258}"
    );
    assert_eq!(
        format_guid(&IID_21H2),
        "{ab3d4648-e242-459f-b02f-541c70306324}"
    );
    assert_ne!(IID_DOWNLEVEL, IID_21H2);
}

#[test]
fn hr_format_is_8_hex_digits() {
    assert_eq!(format_hr(HRESULT(0x80004002u32 as i32)), "0x80004002");
}
