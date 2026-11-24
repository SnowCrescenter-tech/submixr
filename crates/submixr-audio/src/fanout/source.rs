//! 音源缓冲抽象与共享设备包装。

use std::sync::{Arc, Mutex};

use crate::format::AudioFormat;
use crate::lock_unpoison;

/// 音源抽象：从虚拟线缆的 `playback_ring` 读 PCM。
///
/// 用 trait 而不是直接绑 `submixr_virt::Device` 的原因：
/// 单测可以塞一个假的音源进来，完全不需要 USB/IP 或 WASAPI。
pub trait SourceBuffer: Send + 'static {
    /// 读出至多 `out.len()` 字节的播放数据，返回实际读到的字节数。
    ///
    /// 返回 0 表示当前没有数据（欠载）。
    fn read(&mut self, out: &mut [u8]) -> usize;

    /// 当前积压的字节数（用于水位观测）。
    fn buffered(&self) -> usize;

    /// 音源格式。fanout 会据此把数据转换成各目标需要的格式。
    fn format(&self) -> AudioFormat;

    /// 音源是否处于激活状态（虚拟线缆的播放接口是否为 alt 1）。
    fn is_active(&self) -> bool;
}

/// 共享音源：包装 `Arc<Mutex<T>>`（生产环境里就是 `Arc<Mutex<uac1::Device>>`）。
///
/// 加锁只发生在 **puller 线程**，渲染线程完全不碰它。
pub struct SharedSource<T> {
    inner: Arc<Mutex<T>>,
    format: AudioFormat,
    /// 读数据回调（通常是 `Device::read_playback_data`）。
    reader: fn(&mut T, &mut [u8]) -> usize,
    /// 水位回调（通常是 `Device::playback_buffered`）。
    buffered: fn(&T) -> usize,
    /// 激活状态回调（通常是 `Device::playback_active`）。
    active: fn(&T) -> bool,
}

impl<T: Send + 'static> SharedSource<T> {
    /// 用三个适配函数包装一个共享设备。
    pub fn new(
        inner: Arc<Mutex<T>>,
        format: AudioFormat,
        reader: fn(&mut T, &mut [u8]) -> usize,
        buffered: fn(&T) -> usize,
        active: fn(&T) -> bool,
    ) -> Self {
        Self {
            inner,
            format,
            reader,
            buffered,
            active,
        }
    }
}

impl<T: Send + 'static> std::fmt::Debug for SharedSource<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedSource")
            .field("format", &self.format)
            .finish()
    }
}

impl<T: Send + 'static> SourceBuffer for SharedSource<T> {
    fn read(&mut self, out: &mut [u8]) -> usize {
        // 锁竞争风险：USB/IP 的等时 OUT 线程也会拿这把锁。
        // 但临界区极短（一次 memcpy）且发生在非实时的 puller 线程，
        // 不会造成音频毛刺。
        let mut guard = lock_unpoison(&self.inner);
        (self.reader)(&mut guard, out)
    }

    fn buffered(&self) -> usize {
        let guard = lock_unpoison(&self.inner);
        (self.buffered)(&guard)
    }

    fn format(&self) -> AudioFormat {
        self.format
    }

    fn is_active(&self) -> bool {
        let guard = lock_unpoison(&self.inner);
        (self.active)(&guard)
    }
}

/// 空音源占位（`start()` 期间把真实音源换进线程后留下）。
#[derive(Debug, Default)]
pub(super) struct EmptySource;

impl SourceBuffer for EmptySource {
    fn read(&mut self, _out: &mut [u8]) -> usize {
        0
    }
    fn buffered(&self) -> usize {
        0
    }
    fn format(&self) -> AudioFormat {
        AudioFormat::cd_quality()
    }
    fn is_active(&self) -> bool {
        false
    }
}
