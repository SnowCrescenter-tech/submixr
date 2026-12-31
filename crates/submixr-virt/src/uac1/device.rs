//! UAC1 设备状态机、控制请求处理与音频数据面接口。
//!
//! 播放与录音使用两条严格隔离的环形缓冲：
//! * 未激活的播放包按协议接受并丢弃（避免 Windows 拆连接）
//! * 未激活的录音请求返回等长数字静音 PCM
//! 控制请求具体路由见 [`control`] 子模块，Setup 包及常量见 [`setup`] 子模块。

mod control;
mod setup;

#[cfg(test)]
mod tests;

pub use setup::{
    CaptureWriteResult, SetupPacket, DEFAULT_LATENCY_MS, MAX_LATENCY_MS, MIN_LATENCY_MS,
    VOLUME_MAX_Q8, VOLUME_MIN_Q8, VOLUME_STEP_Q8,
};

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::ring::AudioRing;

use super::descriptors::{
    AudioDirection, Descriptors, BIT_RESOLUTION, CHANNELS,
    INTERFACE_STREAMING_PLAYBACK, PACKET_SIZE, SAMPLE_RATE_48K,
};
use super::Uac1Error;
use setup::FRAME_BYTES;

/// 一条虚拟线缆对应的 UAC1 设备（虚拟声卡实例）。
///
/// 全部方法要求 `&mut self` 且内部不含锁，由上层 `Arc<Mutex<Device>>` 保证同步。
#[derive(Debug)]
pub struct Device {
    /// 线缆序号（1..=30），决定 `bus_id`、`idProduct` 与产品名。
    number: usize,
    /// USB/IP 总线 ID，形如 `1-3`。
    bus_id: String,
    /// 描述符集合（枚举阶段返回给主机）。
    pub(super) descriptors: Descriptors,
    /// 播放方向的环形缓冲：主机写入，上层读取。
    pub(super) playback_ring: AudioRing,
    /// 录音方向的环形缓冲：上层写入，主机读取。
    pub(super) capture_ring: AudioRing,

    /// 当前配置值：0（未配置）或 1。
    pub(super) configuration: u8,
    /// 三个接口各自的 alt setting（索引 = 接口号）。
    pub(super) alt_setting: [u8; 3],
    /// 当前采样率（Hz），仅支持 48000。
    pub(super) sample_rate: u32,
    /// 静音状态。
    pub(super) mute: bool,
    /// 音量，单位 1/256 dB，有符号。
    pub(super) volume_q8: i16,

    /// 录音方向当前正在发送的 192 字节帧（跨 URB 对齐）。
    pub(super) capture_frame: [u8; FRAME_BYTES],
    /// 当前帧已经发出去的字节偏移（0..FRAME_BYTES）。
    pub(super) capture_carry: usize,
    /// 是否有一帧尚未发完。
    pub(super) capture_has_frame: bool,
    /// 录音端点激活状态变更通知（供上游麦克风链路在暂停态零轮询唤醒）。
    pub(super) capture_wake: Arc<(Mutex<()>, Condvar)>,
    /// 播放缓冲写入通知（供多路拉流在静音空闲时零忙等唤醒）。
    pub(super) playback_wake: Arc<(Mutex<()>, Condvar)>,
    /// 当前正在等待播放数据通知的消费者数量（无等待者时跳过锁通知，热路径零锁）。
    pub(super) playback_waiters: Arc<AtomicUsize>,
    /// 单消费者混音线程的单次通知，多个设备可共享同一唤醒目标。
    playback_reader: Option<std::task::Waker>,
}

impl Device {
    /// 创建一条虚拟线缆。
    ///
    /// * `number`：线缆序号，合法区间 `1..=`[`super::MAX_CABLE_NUMBER`]
    /// * `latency_ms`：环形缓冲深度（毫秒），会被夹到 [`MIN_LATENCY_MS`]..=[`MAX_LATENCY_MS`]
    pub fn new(number: usize, latency_ms: u32) -> Result<Self, Uac1Error> {
        Self::with_direction(number, latency_ms, AudioDirection::Duplex)
    }

    /// 仅向主机发布需要的方向，避免无数据的录音端点成为系统默认麦克风。
    pub fn with_direction(
        number: usize,
        latency_ms: u32,
        direction: AudioDirection,
    ) -> Result<Self, Uac1Error> {
        if number < 1 || number > super::MAX_CABLE_NUMBER {
            return Err(Uac1Error::InvalidCableNumber(number));
        }

        let latency = latency_ms.clamp(MIN_LATENCY_MS, MAX_LATENCY_MS);
        let stream_buffer = |enabled: bool| {
            if enabled {
                AudioRing::new(FRAME_BYTES * latency as usize)
            } else {
                AudioRing::disabled()
            }
        };

        Ok(Self {
            number,
            bus_id: format!("1-{number}"),
            descriptors: Descriptors::with_direction(number, direction)?,
            playback_ring: stream_buffer(direction.playback()),
            capture_ring: stream_buffer(direction.capture()),
            configuration: 0,
            alt_setting: [0; 3],
            sample_rate: SAMPLE_RATE_48K,
            mute: false,
            volume_q8: VOLUME_MAX_Q8,
            capture_frame: [0u8; FRAME_BYTES],
            capture_carry: 0,
            capture_has_frame: false,
            capture_wake: Arc::new((Mutex::new(()), Condvar::new())),
            playback_wake: Arc::new((Mutex::new(()), Condvar::new())),
            playback_waiters: Arc::new(AtomicUsize::new(0)),
            playback_reader: None,
        })
    }

    /// 获取录音端点激活状态变更的条件变量句柄。
    pub fn capture_wake_handle(&self) -> Arc<(Mutex<()>, Condvar)> {
        Arc::clone(&self.capture_wake)
    }

    /// 获取播放缓冲数据写入的条件变量与等待者计数句柄。
    pub fn playback_wake_handle(&self) -> (Arc<(Mutex<()>, Condvar)>, Arc<AtomicUsize>) {
        (Arc::clone(&self.playback_wake), Arc::clone(&self.playback_waiters))
    }

    /// USB/IP 总线 ID，形如 `1-3`（`busnum-devnum`）。
    pub fn bus_id(&self) -> &str {
        &self.bus_id
    }

    /// 线缆序号（1 起），同时作为 USB/IP 设备号。
    pub fn number(&self) -> usize {
        self.number
    }

    /// 产品名，形如 `Virtual Cable 01`。
    pub fn product(&self) -> &str {
        self.descriptors.product()
    }

    /// 描述符集合，供 USB/IP 服务端填充 DEVLIST / IMPORT 回包。
    pub fn descriptors(&self) -> &Descriptors {
        &self.descriptors
    }

    /// 当前配置值（0 或 1）。
    pub fn configuration(&self) -> u8 {
        self.configuration
    }

    /// 指定接口的当前 alt setting；接口号越界返回 `None`。
    pub fn alt_setting(&self, interface: u8) -> Option<u8> {
        (interface < self.descriptors.direction.interface_count())
            .then(|| self.alt_setting[interface as usize])
    }

    /// 当前采样率（Hz）。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 当前静音状态。
    pub fn mute(&self) -> bool {
        self.mute
    }

    /// 当前音量（单位 1/256 dB，有符号）。
    pub fn volume_q8(&self) -> i16 {
        self.volume_q8
    }

    /// 播放是否激活：已配置且接口 1 处于 alt 1。
    pub fn playback_active(&self) -> bool {
        self.descriptors.direction.playback()
            && self.configuration == 1
            && self.alt_setting[INTERFACE_STREAMING_PLAYBACK as usize] == 1
    }

    /// 独立麦克风的录音接口是 1，双向设备是 2。
    pub fn capture_active(&self) -> bool {
        let direction = self.descriptors.direction;
        direction.capture()
            && self.configuration == 1
            && self.alt_setting[direction.capture_interface() as usize] == 1
    }

    /// 已有完整采样帧时返回 true，否则登记下一次写入通知。
    /// 在同一次设备借用中检查和登记，避免首包落在两步之间。
    pub fn poll_playback_ready(&mut self, waker: &std::task::Waker) -> bool {
        let sample_frame = CHANNELS as usize * (BIT_RESOLUTION as usize / 8);
        if self.playback_buffered() >= sample_frame {
            return true;
        }
        self.playback_reader = Some(waker.clone());
        false
    }

    /// 写入播放数据（主机 -> 设备方向）。
    ///
    /// 未激活时接受并丢弃输入（返回 `data.len()`），避免 Windows 抢跑首包触发重置；
    /// 已激活时返回实际写入缓冲的字节数。
    pub fn write_playback(&mut self, data: &[u8]) -> usize {
        if !self.playback_active() {
            return data.len();
        }
        let written = self.playback_ring.write(data);
        if written > 0 {
            if let Some(reader) = self.playback_reader.take() {
                reader.wake();
            }
        }
        if written > 0 && self.playback_waiters.load(Ordering::Relaxed) > 0 {
            self.playback_wake.1.notify_all();
        }
        written
    }

    /// 上层从播放缓冲取走音频数据（设备 -> 上层），空缓冲返回 0 且不补静音。
    pub fn read_playback_data(&mut self, out: &mut [u8]) -> usize {
        self.playback_ring.read(out)
    }

    /// 上层向录音缓冲写入音频数据（上层 -> 设备）。
    ///
    /// 明确区分端点未激活（`Inactive`）与激活态缓冲溢出（`Overflow`），
    /// 供上游信号处理线程决定暂停降噪还是告警。
    pub fn write_capture_data(&mut self, data: &[u8]) -> CaptureWriteResult {
        if !self.capture_active() {
            return CaptureWriteResult::Inactive;
        }

        let written = self.capture_ring.write(data);
        if written == data.len() {
            CaptureWriteResult::Written(written)
        } else {
            CaptureWriteResult::Overflow { written }
        }
    }

    /// 播放缓冲当前积压字节数。
    pub fn playback_buffered(&self) -> usize {
        self.playback_ring.len()
    }

    /// 录音缓冲当前积压字节数。
    pub fn capture_buffered(&self) -> usize {
        self.capture_ring.len()
    }

    /// 读取录音数据（设备 -> 主机方向），保持每毫秒 192 字节整帧对齐，欠载时补数字静音。
    pub fn read_capture(&mut self, out: &mut [u8]) -> usize {
        if !self.capture_active() {
            out.fill(0);
            return out.len();
        }

        // 上次请求若只取了部分帧，已补入的静音也必须原样交付。
        let mut remaining = &mut out[..];
        if self.capture_has_frame {
            let pending = &self.capture_frame[self.capture_carry..];
            let take = pending.len().min(remaining.len());
            remaining[..take].copy_from_slice(&pending[..take]);
            self.capture_carry += take;
            self.capture_has_frame = self.capture_carry < FRAME_BYTES;
            remaining = &mut remaining[take..];
        }

        // 整个请求独占设备，中途不会有新样本写入，整帧可直接批量读取并补零。
        let full = remaining.len() / FRAME_BYTES * FRAME_BYTES;
        let (frames, tail) = remaining.split_at_mut(full);
        if !frames.is_empty() {
            self.capture_ring.read_silence(frames);
        }
        if !tail.is_empty() {
            self.capture_ring.read_silence(&mut self.capture_frame);
            tail.copy_from_slice(&self.capture_frame[..tail.len()]);
            self.capture_carry = tail.len();
            self.capture_has_frame = true;
        }
        out.len()
    }
}

/// 编译期校验描述符常量与每毫秒包长的一致性。
const _: () = assert!(
    (SAMPLE_RATE_48K as usize / 1000) * (CHANNELS as usize) * (BIT_RESOLUTION as usize / 8)
        == PACKET_SIZE as usize,
    "每毫秒包长必须等于 48000/1000 x 声道数 x 每样本字节数"
);
