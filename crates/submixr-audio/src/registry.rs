//! M6 应用集成层：单一 `DeviceRegistry` 持有全部虚拟设备实例。
//!
//! # 为什么必须有注册表（这是 M5 挂账 2 的根因）
//!
//! M5 末期发现：`mic-chain` 用的是**本地自建**的 `Device`，
//! 而 USB/IP 服务端持有的是**另一个** `Device` 实例。
//!
//! ```text
//! ❌ 错误架构（M5 实际状态）
//!   服务端 ──► Device A ──► 虚拟声卡的 capture_ring ──► Windows 读到的是 A
//!   DSP   ──► Device B ──► B 自己的 capture_ring    ──► 写进去了但没人读
//!                                                    ↑ "虚拟声卡和 DSP 各说各话"
//!
//! ✅ 正确架构（M6）
//!   DeviceRegistry ──► Arc<Mutex<Device>> ──┬──► USB/IP 服务端（读）
//!                                           └──► DSP 线程（写）
//!                                           ↑ 同一个实例，同一个 ring
//! ```
//!
//! # 硬约束：全进程只能 `Device::new()` 一次
//!
//! 注册表在构造时就创建全部设备，此后：
//! * USB/IP 服务端通过 [`DeviceRegistry::shared_devices`] 拿到 `Vec<Arc<Mutex<Device>>>`
//! * DSP 线程通过 [`DeviceRegistry::device`] 拿同一个 `Arc`
//! * UI IPC 命令也走注册表
//!
//! **任何地方再次 `Device::new()` 都是 bug** —— 见
//! [`DeviceRegistry::creation_count`]，测试用它做可证伪断言。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use submixr_virt::uac1::{AudioDirection, Device};
use submixr_virt::usbip::SharedDevice;

use crate::AudioError;

/// 全进程累计的 `Device::new()` 调用次数。
///
/// # 为什么是全局原子而不是注册表字段
///
/// 要能**证伪**「没有任何地方偷偷 new 了第二个实例」。
/// 如果计数只放在注册表里，别的模块 new 了它也不知道。
/// 全局计数器配合 [`assert_single_creation`] 就能在测试里硬性拦截。
static CREATION_COUNT: AtomicUsize = AtomicUsize::new(0);

/// 记录一次 `Device::new()`（由 [`DeviceRegistry`] 与测试辅助函数调用）。
fn note_creation() {
    CREATION_COUNT.fetch_add(1, Ordering::SeqCst);
}

/// 全进程累计创建过多少个 `Device` 实例。
pub fn creation_count() -> usize {
    CREATION_COUNT.load(Ordering::SeqCst)
}

/// 断言「自进程启动以来只创建过一个设备实例」。
///
/// 用于验证挂账 2 的核心约束。返回当前计数（便于测试报告实际值）。
pub fn assert_single_creation() -> Result<usize, String> {
    let n = creation_count();
    if n != 1 {
        return Err(format!(
            "期望全进程只创建 1 个 Device 实例，实际 {n} 个 —— \
             DSP/服务端各说各话了（M5 挂账 2 复发）"
        ));
    }
    Ok(n)
}

/// 全部虚拟设备的唯一持有者。
///
/// 见模块文档的架构图。**生命周期 = 进程生命周期**：
/// 在 `main` 里创建一次，之后通过 `Arc<DeviceRegistry>` 传给各子系统。
#[derive(Debug)]
pub struct DeviceRegistry {
    /// 桌面专用录音设备独立于播放线缆，避免被混音矩阵计入或分配。
    microphone: Option<SharedDevice>,
    /// 全部虚拟线缆设备（索引 0 对应线缆 1）。
    devices: Vec<SharedDevice>,
    /// 每条线缆的元信息（编号、总线 ID、产品名）。
    entries: Vec<RegistryEntry>,
}

/// 注册表里的一条设备元信息（避免每次都加锁去读）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryEntry {
    /// 线缆编号（1 起）。
    pub number: usize,
    /// USB/IP 总线 ID（形如 `1-1`）。
    pub bus_id: String,
    /// 产品名（形如 `Virtual Cable 01`）。
    pub product: String,
}

impl DeviceRegistry {
    /// 创建 `count` 条虚拟线缆，**这是全进程唯一一次 `Device::new()`**。
    ///
    /// `latency_ms` 是环形缓冲深度（毫秒），会被 `Device` 钳到 10..=2000。
    pub fn new(count: usize, latency_ms: u32) -> Result<Self, AudioError> {
        Self::build(count, latency_ms, false)
    }

    /// 纯播放线缆与独立录音设备。只建立共享实例，挂载时机由桌面端决定。
    pub fn new_split(count: usize, latency_ms: u32) -> Result<Self, AudioError> {
        Self::build(count, latency_ms, true)
    }

    fn build(count: usize, latency_ms: u32, split: bool) -> Result<Self, AudioError> {
        if count == 0 {
            return Err(AudioError::InvalidState("必须至少创建 1 条虚拟线缆"));
        }
        if count > submixr_virt::MAX_CABLE_COUNT - usize::from(split) {
            return Err(AudioError::InvalidState("线缆数量超过 MAX_CABLE_COUNT"));
        }

        let mut devices = Vec::with_capacity(count);
        let mut entries = Vec::with_capacity(count);

        let create = |n, direction| {
            let device = Device::with_direction(n, latency_ms, direction)
                .map_err(|_| AudioError::InvalidState("创建虚拟音频设备失败"))?;
            note_creation();
            Ok::<_, AudioError>(device)
        };

        let direction = if split { AudioDirection::Playback } else { AudioDirection::Duplex };
        for n in 1..=count {
            let device = create(n, direction)?;

            let entry = RegistryEntry {
                number: device.number(),
                bus_id: device.bus_id().to_string(),
                product: device.product().to_string(),
            };
            entries.push(entry);
            devices.push(Arc::new(Mutex::new(device)));
        }

        let microphone = if split {
            Some(Arc::new(Mutex::new(create(count + 1, AudioDirection::Capture)?)))
        } else {
            None
        };
        Ok(Self { devices, entries, microphone })
    }

    /// 独立麦克风的共享句柄，录音线程和 USB/IP 服务端使用同一个实例。
    pub fn microphone(&self) -> Option<SharedDevice> {
        self.microphone.clone()
    }

    /// 设备数量。
    pub fn len(&self) -> usize {
        self.devices.len()
    }

    /// 是否为空（恒为 false，构造时已校验）。
    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    /// 取第 `index` 个设备的共享句柄（**同一个 `Arc`**，不是副本）。
    ///
    /// `index` 从 0 起（对应线缆 1）。
    pub fn device(&self, index: usize) -> Option<SharedDevice> {
        self.devices.get(index).cloned()
    }

    /// 按线缆编号（1 起）取共享句柄。
    pub fn device_by_number(&self, number: usize) -> Option<SharedDevice> {
        self.entries
            .iter()
            .position(|e| e.number == number)
            .and_then(|i| self.device(i))
    }

    /// 按 USB/IP 总线 ID 取共享句柄（形如 `1-1`）。
    pub fn device_by_bus_id(&self, bus_id: &str) -> Option<SharedDevice> {
        self.entries
            .iter()
            .position(|e| e.bus_id == bus_id)
            .and_then(|i| self.device(i))
    }

    /// 全部设备的共享句柄（直接喂给 `ServerConfig::devices`）。
    ///
    /// **返回的是 `Arc` 的克隆，不是设备副本** —— 服务端与 DSP 操作的是同一批实例。
    pub fn shared_devices(&self) -> Vec<SharedDevice> {
        self.devices.iter().chain(&self.microphone).cloned().collect()
    }

    /// 全部设备元信息。
    pub fn entries(&self) -> &[RegistryEntry] {
        &self.entries
    }

    /// 各设备的产品名（UI 展示用）。
    pub fn product_names(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.product.clone()).collect()
    }

    /// 按产品名找设备（UI 里用户看到的是产品名）。
    pub fn device_by_product(&self, product: &str) -> Option<SharedDevice> {
        self.entries
            .iter()
            .position(|e| e.product == product)
            .and_then(|i| self.device(i))
    }

    /// 对某个设备执行一次加锁操作。
    ///
    /// 封装锁与毒化处理，避免每个调用点都写一遍 `match ... Err(p) => p.into_inner()`。
    ///
    /// 返回 `None` 表示索引越界。
    pub fn with_device<T, F>(&self, index: usize, f: F) -> Option<T>
    where
        F: FnOnce(&mut Device) -> T,
    {
        let handle = self.device(index)?;
        let mut guard = match handle.lock() {
            Ok(g) => g,
            // 对端线程 panic 后锁被毒化：恢复数据继续跑，
            // 音频链路不该因为一次 panic 彻底死掉（与 M2 的 SharedSource 一致）。
            Err(poisoned) => poisoned.into_inner(),
        };
        Some(f(&mut guard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 全局创建计数的测试串行锁。
    ///
    /// # 为什么每个建注册表的测试都要持锁
    ///
    /// `CREATION_COUNT` 是**进程级全局原子**，而 `cargo test` 默认多线程并行。
    /// 若只有做差值断言的测试持锁、其他测试仍能自由 `Device::new()`，
    /// 差值会被并行测试污染 —— 实测「期望差 3，实际差 6」。
    ///
    /// 正确做法：**所有会创建注册表的测试都持同一把锁**。
    /// 代价可忽略（每个测试只 new 1–3 个轻量对象，微秒级）。
    ///
    /// 注意这把锁只用于 `registry` 模块的测试；
    /// 其他模块的测试不碰 `CREATION_COUNT`，不需要它。
    static COUNT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn split_registry_keeps_mic_out_of_playback_slots() {
        let _guard = COUNT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let reg = DeviceRegistry::new_split(12, 80).unwrap();
        assert_eq!(reg.len(), 12);
        assert!(reg.device(12).is_none());
        let devices = reg.shared_devices();
        assert_eq!(devices.len(), 13);
        let mic = reg.microphone().unwrap();
        assert!(Arc::ptr_eq(&devices[12], &mic));
        let device = mic.lock().unwrap();
        assert_eq!(device.bus_id(), "1-13");
        assert!(submixr_virt::branding::is_our_endpoint_name(device.product()));
        assert!(DeviceRegistry::new_split(submixr_virt::MAX_CABLE_COUNT, 80).is_err());
    }

    /// 持锁创建注册表。
    ///
    /// 返回的 guard 必须活到测试结束（绑定到 `_guard`），
    /// 否则锁提前释放，后面的 `Device::new()` 就又能插进来。
    fn locked_registry(count: usize) -> (std::sync::MutexGuard<'static, ()>, DeviceRegistry) {
        let guard = COUNT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        // 持锁期间创建：此时不可能有其他测试的 Device::new() 插入
        let reg = DeviceRegistry::new(count, 250).expect("创建注册表应成功");
        (guard, reg)
    }

    // ------------------------------------------------------------------
    // 结构验证（不依赖全局计数，天然并行安全）
    // ------------------------------------------------------------------

    #[test]
    fn creates_requested_number_of_devices() {
        let (_guard, reg) = locked_registry(3);

        assert_eq!(reg.len(), 3);
        assert!(!reg.is_empty());

        // 元信息正确
        let entries = reg.entries();
        assert_eq!(entries[0].number, 1);
        assert_eq!(entries[0].bus_id, "1-1");
        assert_eq!(entries[0].product, submixr_virt::branding::product_name(1));
        assert_eq!(entries[2].number, 3);
        assert_eq!(entries[2].bus_id, "1-3");
        assert_eq!(entries[2].product, submixr_virt::branding::product_name(3));
    }

    #[test]
    fn rejects_zero_and_too_many() {
        let _guard = COUNT_LOCK.lock().unwrap_or_else(|p| p.into_inner());

        assert!(DeviceRegistry::new(0, 250).is_err(), "0 条应报错");
        assert!(
            DeviceRegistry::new(submixr_virt::MAX_CABLE_COUNT + 1, 250).is_err(),
            "超过上限应报错"
        );
        assert!(DeviceRegistry::new(1, 250).is_ok());
    }

    #[test]
    fn device_returns_same_arc_not_copy() {
        // 核心约束：`device()` 返回的必须是同一个 Arc，
        // 否则服务端和 DSP 又会各说各话。
        let (_guard, reg) = locked_registry(2);

        let a = reg.device(0).unwrap();
        let b = reg.device(0).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "两次取到的必须是同一个 Arc");

        let c = reg.device(1).unwrap();
        assert!(!Arc::ptr_eq(&a, &c), "不同索引应指向不同实例");

        // 与 shared_devices 里的是同一批
        let all = reg.shared_devices();
        assert!(Arc::ptr_eq(&all[0], &a));
        assert!(Arc::ptr_eq(&all[1], &c));
    }

    #[test]
    fn lookup_by_number_and_bus_id() {
        let (_guard, reg) = locked_registry(3);

        let by_num = reg.device_by_number(2).unwrap();
        let by_bus = reg.device_by_bus_id("1-2").unwrap();
        let by_idx = reg.device(1).unwrap();
        assert!(Arc::ptr_eq(&by_num, &by_idx));
        assert!(Arc::ptr_eq(&by_bus, &by_idx));

        assert!(reg.device_by_number(99).is_none());
        assert!(reg.device_by_bus_id("9-9").is_none());
    }

    #[test]
    fn lookup_by_product_name() {
        let (_guard, reg) = locked_registry(2);
        let d = reg.device_by_product(&submixr_virt::branding::product_name(2)).unwrap();
        assert!(Arc::ptr_eq(&d, &reg.device(1).unwrap()));
        assert!(reg.device_by_product("不存在").is_none());

        assert_eq!(
            reg.product_names(),
            vec![submixr_virt::branding::product_name(1), submixr_virt::branding::product_name(2)]
        );
    }

    #[test]
    fn with_device_mutates_the_shared_instance() {
        // 证明「通过注册表改的东西，别处能看见」
        let (_guard, reg) = locked_registry(1);

        let active = reg
            .with_device(0, |d| {
                // 激活录音接口
                let cfg = submixr_virt::uac1::SetupPacket {
                    request_type: 0x00,
                    request: 0x09,
                    value: 1,
                    index: 0,
                    length: 0,
                };
                let _ = d.handle_control(cfg, &[]);
                let set_if = submixr_virt::uac1::SetupPacket {
                    request_type: 0x01,
                    request: 0x0B,
                    value: 1,
                    index: 2,
                    length: 0,
                };
                let _ = d.handle_control(set_if, &[]);
                d.capture_active()
            })
            .unwrap();
        assert!(active, "应已激活录音接口");

        // 从另一个 Arc 句柄读：状态一致
        let same = reg.device(0).unwrap();
        assert!(same.lock().unwrap().capture_active(), "共享实例状态应可见");
    }

    #[test]
    fn with_device_out_of_range_returns_none() {
        let (_guard, reg) = locked_registry(1);
        assert!(reg.with_device(5, |_| ()).is_none());
        assert!(reg.with_device(0, |_| ()).is_some());
    }

    // ------------------------------------------------------------------
    // 「禁止二次 Device::new()」的守护测试
    //
    // 单独一个测试，只做**增量**验证（不和其他断言混在一起）。
    // 持锁保证期间没有别的测试插入创建。
    // ------------------------------------------------------------------

    #[test]
    fn device_creation_is_counted_exactly() {
        let _guard = COUNT_LOCK.lock().unwrap_or_else(|p| p.into_inner());

        let before = creation_count();
        let reg = DeviceRegistry::new(3, 250).expect("创建应成功");
        let after = creation_count();

        // 这条断言就是「禁止二次 new」的核心守护：
        // 建 3 条线缆 → 计数必须精确 +3，不多不少。
        assert_eq!(
            after - before,
            3,
            "建 3 条线缆应恰好创建 3 个 Device 实例（实际 {}）",
            after - before
        );
        assert_eq!(reg.len(), 3);
    }

    #[test]
    fn mod_registry_never_targets_assert_single_creation_globally() {
        // `assert_single_creation()` 是给**产品进程**用的（全进程只应有 1 次）。
        // 在测试进程里跑了几十个 Device，所以它必然失败 —— 这是正确行为。
        // 这里只验证它**能检测出异常**，而不是静默通过。
        //
        // 注意：先自己创建一个，确保计数 >= 1，不依赖其他测试的执行顺序。
        let _guard = COUNT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let _reg = DeviceRegistry::new(1, 250).expect("创建应成功");

        let n = creation_count();
        assert!(n >= 1, "刚创建过，计数必然 >= 1");

        let result = assert_single_creation();
        if n == 1 {
            assert!(result.is_ok(), "计数为 1 时应通过");
        } else {
            let err = result.expect_err("计数 != 1 时必须报错");
            assert!(err.contains("各说各话"), "错误信息应指出根因，实际：{err}");
        }
    }
}
