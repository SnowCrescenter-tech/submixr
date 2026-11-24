//! `IAudioPolicyConfigFactory` COM 探针与设备重定向诊断 CLI 模式。

use crate::policy;

use super::{parse_arg_u32, parse_arg_usize};

pub(super) fn handle(mode: &str) -> bool {
    match mode {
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
            true
        }
        "policy-slot" => {
            let slot = parse_arg_usize("--slot", 19);
            match policy::probe_slot(slot) {
                Ok(s) => eprintln!("[policy-slot] {s}"),
                Err(e) => eprintln!("[policy-slot] ❌ {e}"),
            }
            true
        }
        "policy-vtable" => {
            match policy::dump_vtable() {
                Ok(s) => eprintln!("{s}"),
                Err(e) => eprintln!("[policy-vtable] ❌ {e}"),
            }
            true
        }
        "policy-variant" => {
            let slot = parse_arg_usize("--slot", 24);
            for (n, is21) in [("21H2", true), ("Downlevel", false)] {
                match policy::probe_slot_variant(slot, is21) {
                    Ok(s) => eprintln!("[variant] {s}"),
                    Err(e) => eprintln!("[variant] {n} 失败：{e}"),
                }
            }
            true
        }
        "policy-restore" => {
            let pid = parse_arg_u32("--pid", 0);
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
            true
        }
        "policy-slot-clear" => {
            let slot = parse_arg_usize("--slot", 24);
            match policy::probe_slot_clear_sig(slot) {
                Ok(s) => eprintln!("[slot-clear] {s}"),
                Err(e) => eprintln!("[slot-clear] ❌ {e}"),
            }
            true
        }
        "policy-clear" => {
            match policy::probe_clear_only() {
                Ok(s) => eprintln!("[policy-clear] {s}"),
                Err(e) => eprintln!("[policy-clear] ❌ {e}"),
            }
            true
        }
        "policy-get" => {
            match policy::probe_get_only() {
                Ok(s) => eprintln!("{s}"),
                Err(e) => eprintln!("[policy-get] ❌ {e}"),
            }
            true
        }
        "policy-write" => {
            match policy::self_test_write() {
                Ok(report) => eprintln!("{report}"),
                Err(e) => eprintln!("[policy-write] ❌ {e}"),
            }
            true
        }
        _ => false,
    }
}
