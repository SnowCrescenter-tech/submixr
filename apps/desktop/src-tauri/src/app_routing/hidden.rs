//! 隐藏与撤销只在持有设置、路由两把锁时修改副本，持久化成功后再发布。
use super::{AppCustomRoute, AppRouteManager};
use crate::app_settings::{save_settings_to, AppSettings, MAX_BLACKLIST_APPS};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Debug)]
pub(super) struct HiddenApp {
    id: u32,
    key: String,
    route: Option<AppCustomRoute>,
}

pub(super) type UndoHistory = VecDeque<HiddenApp>;

impl AppRouteManager {
    /// 前端只持有操作编号，避免用缺少离线设备指纹的展示数据重建路由。
    pub(crate) fn hide_app(&mut self, key: &str) -> u32 {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.forget_hidden(key);
        // 管理窗口可以一次隐藏整批应用，最先隐藏的离线路由也要能撤销。
        if self.hidden.len() >= MAX_BLACKLIST_APPS {
            self.hidden.pop_front();
        }
        self.hidden.push_back(HiddenApp {
            id,
            key: key.to_owned(),
            route: self.routes.remove(key),
        });
        id
    }

    pub(crate) fn forget_hidden(&mut self, key: &str) {
        self.hidden.retain(|item| item.key != key);
    }

    pub(crate) fn undo_hide(&mut self, key: &str, id: u32) -> Result<bool, String> {
        let item = self
            .hidden
            .iter()
            .find(|item| item.id == id && item.key == key)
            .ok_or("撤销已失效，路由或黑名单已更改")?;
        if self.routes.contains_key(key) {
            return Err("该应用已有新路由，未覆盖当前配置".into());
        }
        let restored = item.route.is_some();
        if let Some(mut route) = item.route.clone() {
            if let Some(slot) = route.assigned_cable {
                if slot >= self.cable_limit || self.required_cables().contains(&slot) {
                    route.assigned_cable = Some(
                        self.find_free_cable(None)
                            .ok_or("没有可用的虚拟通道，未更改当前配置")?,
                    );
                }
            }
            self.routes.insert(key.to_owned(), route);
        }
        self.forget_hidden(key);
        Ok(restored)
    }

    /// 先写黑名单，路由写入失败时恢复原设置，避免丢失原路由。
    pub(crate) fn save_blacklist_change(
        &self,
        old: &AppSettings,
        next: &AppSettings,
        route_changed: bool,
        settings_path: &Path,
        routes_path: &Path,
    ) -> Result<(), String> {
        save_settings_to(settings_path, next)?;
        if route_changed {
            if let Err(error) = self.save_to(routes_path) {
                save_settings_to(settings_path, old)
                    .map_err(|rollback| format!("{error}，回滚黑名单也失败了：{rollback}"))?;
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_routing::{AppTargetSpec, MultiOutStrategy};
    use crate::router::StoredFingerprint;

    fn targets() -> Vec<AppTargetSpec> {
        ["离线耳机", "音箱"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                AppTargetSpec::new(
                    StoredFingerprint {
                        endpoint_id: name.into(),
                        container_id: format!("设备-{i}"),
                        friendly_alias: name.into(),
                    },
                    name,
                    0.35 + 0.1 * i as f32,
                    -30 + 50 * i as i32,
                )
            })
            .collect()
    }

    #[test]
    fn full_blacklist_batch_preserves_first_route_for_undo() {
        let mut mgr = AppRouteManager::new(2);
        mgr.set_route("first.exe", targets()).unwrap();
        let before = mgr.all_routes();
        let first = mgr.hide_app("first.exe");
        for i in 1..MAX_BLACKLIST_APPS {
            mgr.hide_app(&format!("app-{i}.exe"));
        }
        assert!(mgr.undo_hide("first.exe", first).unwrap());
        assert_eq!(mgr.all_routes(), before);
    }

    #[test]
    fn undo_restores_offline_targets_and_strategy_after_reload() {
        let mut mgr = AppRouteManager::new(2);
        mgr.set_route("a.exe", targets()).unwrap();
        mgr.set_strategy("a.exe", MultiOutStrategy::LoopbackMirror)
            .unwrap();
        let before = mgr.all_routes();
        let id = mgr.hide_app("a.exe");
        assert!(mgr.get("a.exe").is_none());
        assert!(mgr.undo_hide("a.exe", id).unwrap());
        assert!(mgr.undo_hide("a.exe", id).is_err());
        let path = std::env::temp_dir().join(format!("submixr-undo-{}.json", std::process::id()));
        mgr.save_to(&path).unwrap();
        assert_eq!(AppRouteManager::load_from(&path, 2).all_routes(), before);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn undo_never_overwrites_new_routes_or_consumes_occupied_slots() {
        let mut mgr = AppRouteManager::new(2);
        mgr.set_route("a.exe", targets()).unwrap();
        let id = mgr.hide_app("a.exe");
        mgr.set_route("b.exe", targets()).unwrap();
        mgr.set_route("c.exe", targets()).unwrap();
        let before = mgr.all_routes();
        assert!(mgr.undo_hide("a.exe", id).is_err());
        assert_eq!(mgr.all_routes(), before);
        mgr.clear_route("c.exe");
        assert!(mgr.undo_hide("a.exe", id).unwrap());
        assert_eq!(mgr.get("a.exe").unwrap().assigned_cable, Some(1));
        let id = mgr.hide_app("a.exe");
        mgr.set_route("a.exe", vec![targets().remove(1)]).unwrap();
        assert!(mgr.undo_hide("a.exe", id).is_err());
        mgr.replace_all_routes(vec![]);
        assert!(mgr.undo_hide("a.exe", id).is_err());
    }

    #[test]
    fn failed_route_write_rolls_back_blacklist() {
        let path =
            std::env::temp_dir().join(format!("submixr-rollback-{}.json", std::process::id()));
        let old = AppSettings::default();
        let mut next = old.clone();
        next.blacklisted_apps.push("a.exe".into());
        let mgr = AppRouteManager::default();
        // 以文件作父目录，确定性地模拟路由落盘失败。
        assert!(mgr
            .save_blacklist_change(&old, &next, true, &path, &path.join("routes.json"))
            .is_err());
        let saved: AppSettings = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.blacklisted_apps, old.blacklisted_apps);
        std::fs::remove_file(path).unwrap();
    }
}
