//! 虚拟设备独占租约（RAII），防止同一虚拟线缆被多个连接重复 IMPORT。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::config::lock;

/// 已占用设备登记表：`busid -> 占用者连接 ID`。
pub(super) type Occupancy = Arc<Mutex<HashMap<String, u64>>>;

/// IMPORT 成功后的设备租约：Drop 时自动从占用表摘除，保证异常断开也能归还。
pub(super) struct DeviceLease {
    occupancy: Occupancy,
    busid: String,
    connection_id: u64,
}

impl DeviceLease {
    /// 尝试占用设备；若已被其他连接占用则返回 `None`。
    pub(super) fn acquire(occupancy: &Occupancy, busid: &str, connection_id: u64) -> Option<Self> {
        let mut table = lock(occupancy);
        if table.contains_key(busid) {
            return None;
        }
        table.insert(busid.to_string(), connection_id);
        Some(Self {
            occupancy: occupancy.clone(),
            busid: busid.to_string(),
            connection_id,
        })
    }
}

impl Drop for DeviceLease {
    fn drop(&mut self) {
        let mut table = lock(&self.occupancy);
        // 仅在仍为当前持有者时移除，避免被拒绝的新连接误删原持有者租约
        if table.get(&self.busid) == Some(&self.connection_id) {
            table.remove(&self.busid);
        }
    }
}
