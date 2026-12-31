//! 音频环形缓冲。
//!
//! # 为什么需要它
//!
//! USB/IP 的等时传输是**主机驱动拉数据**，而我们的音频生产是**应用层推数据**，
//! 两者速率由各自的时钟决定，必然有微小偏差。环形缓冲就是这两个时钟域之间的
//! 弹性队列。
//!
//! # 设计约束（来自 PRD §4.2）
//!
//! 1. **不加锁**：这个缓冲的唯一写者是 USB/IP 服务端线程，读者是同一个线程
//!    （等时 URB 处理也在这个线程模型里串行化到设备上）。跨线程访问由外层
//!    `Mutex<Device>` 保证，本模块只做纯粹的读写。
//! 2. **不足时补静音**：录音端点读不到数据时必须是数字静音（全 0），
//!    不能返回旧数据或报错，否则 Windows 会认为设备故障。
//! 3. **写满时丢弃**：播放端写不进去时丢弃新数据而不是阻塞。音频数据
//!    过期就没意义了，阻塞会拖垮整个 URB 循环。
//!
//! # 容量
//!
//! 按毫秒配置。默认 250ms，对应：
//! `48000 Hz × 2 声道 × 2 字节 × 0.25 s = 48000 字节`

/// 单声道单样本字节数（16-bit PCM）。
const BYTES_PER_SAMPLE: usize = 2;
/// 声道数。
const CHANNELS: usize = 2;
/// 采样率。
const SAMPLE_RATE: usize = 48_000;

/// 每毫秒的字节数。USB 全速等时端点每帧 1ms，所以这个值同时也是
/// 每个等时包的典型大小（192 字节）。
pub const BYTES_PER_MS: usize = (SAMPLE_RATE / 1000) * CHANNELS * BYTES_PER_SAMPLE;

/// 固定容量的音频环形缓冲。
///
/// 用「写指针 + 读指针 + 计数」实现，而不是「满/空」标志位 ——
/// 后者在容量恰好整除时容易出错。
#[derive(Debug)]
pub struct AudioRing {
    buf: Box<[u8]>,
    /// 下一个要读的位置。
    read_pos: usize,
    /// 下一个要写的位置。
    write_pos: usize,
    /// 当前已存字节数。
    len: usize,
}

impl AudioRing {
    /// 单向设备不会启用另一条流，仅保留空状态以共用重置逻辑。
    pub(crate) fn disabled() -> Self {
        Self {
            buf: Box::default(),
            read_pos: 0,
            write_pos: 0,
            len: 0,
        }
    }

    /// 按字节容量创建。
    ///
    /// 容量会被向上取整到 `BYTES_PER_MS` 的整数倍，保证每次读写都是
    /// 完整的毫秒边界，避免声道撕裂（一个样本的高低字节分开）。
    pub fn new(capacity_bytes: usize) -> Self {
        let capacity = capacity_bytes.max(BYTES_PER_MS);
        let aligned = capacity.div_ceil(BYTES_PER_MS) * BYTES_PER_MS;
        Self {
            buf: vec![0u8; aligned].into_boxed_slice(),
            ..Self::disabled()
        }
    }

    /// 按毫秒数创建（更符合直觉）。
    pub fn with_latency_ms(latency_ms: u32) -> Self {
        Self::new(BYTES_PER_MS * latency_ms.max(1) as usize)
    }

    /// 总容量（字节）。
    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    /// 当前已存字节数。
    pub fn len(&self) -> usize {
        self.len
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 剩余可写空间。
    pub fn available(&self) -> usize {
        self.buf.len() - self.len
    }

    /// 清空缓冲（配置变更、接口切换时调用）。
    pub fn reset(&mut self) {
        self.read_pos = 0;
        self.write_pos = 0;
        self.len = 0;
        // 不擦除数据，只重置指针 —— 后续读取会被 len 挡住。
    }

    /// 写入数据，返回实际写入字节数。
    ///
    /// **写满时只写入能容纳的部分，剩余丢弃**，绝不阻塞。
    /// 音频数据过期即无意义，阻塞会拖垮 URB 循环。
    pub fn write(&mut self, data: &[u8]) -> usize {
        let n = data.len().min(self.available());
        if n == 0 {
            return 0;
        }
        let cap = self.buf.len();
        // 可能跨越环形边界，分两段拷贝
        let first = (cap - self.write_pos).min(n);
        self.buf[self.write_pos..self.write_pos + first].copy_from_slice(&data[..first]);
        if first < n {
            self.buf[..n - first].copy_from_slice(&data[first..n]);
        }
        self.write_pos = (self.write_pos + n) % cap;
        self.len += n;
        n
    }

    /// 读取数据，不足部分填 0（数字静音）。
    ///
    /// 返回实际从缓冲取出的字节数（不含填充部分）。
    ///
    /// # 为什么补静音而不是报错
    ///
    /// 录音端点（采集方向）的数据供给可能暂时跟不上。此时必须给 Windows
    /// 一段合法的静音 PCM，而不是缩短返回长度或报错 —— 后者会触发
    /// 端点错误甚至设备重枚举。
    pub fn read_silence(&mut self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.len);
        if n > 0 {
            let cap = self.buf.len();
            let first = (cap - self.read_pos).min(n);
            out[..first].copy_from_slice(&self.buf[self.read_pos..self.read_pos + first]);
            if first < n {
                out[first..n].copy_from_slice(&self.buf[..n - first]);
            }
            self.read_pos = (self.read_pos + n) % cap;
            self.len -= n;
        }
        // 不足部分补数字静音
        for b in &mut out[n..] {
            *b = 0;
        }
        n
    }

    /// 只读取可用数据，不补静音。返回实际读出字节数。
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.len);
        if n == 0 {
            return 0;
        }
        let cap = self.buf.len();
        let first = (cap - self.read_pos).min(n);
        out[..first].copy_from_slice(&self.buf[self.read_pos..self.read_pos + first]);
        if first < n {
            out[first..n].copy_from_slice(&self.buf[..n - first]);
        }
        self.read_pos = (self.read_pos + n) % cap;
        self.len -= n;
        n
    }

    /// 丢弃指定字节数（用于下游不需要但需要腾出空间的场景）。
    pub fn discard(&mut self, bytes: usize) -> usize {
        let n = bytes.min(self.len);
        if n == 0 {
            return 0;
        }
        self.read_pos = (self.read_pos + n) % self.buf.len();
        self.len -= n;
        n
    }

    /// 当前水位（占容量的比例，0.0..=1.0）。供 PI 控制器使用。
    pub fn fill_ratio(&self) -> f32 {
        if self.buf.is_empty() {
            return 0.0;
        }
        self.len as f32 / self.buf.len() as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_ring_has_no_storage_or_stale_data() {
        let mut ring = AudioRing::disabled();
        assert_eq!(ring.capacity(), 0);
        assert_eq!(ring.write(&[1; BYTES_PER_MS]), 0);
        assert_eq!(ring.discard(BYTES_PER_MS), 0);
        assert_eq!(ring.fill_ratio(), 0.0);
        let mut out = [0xFF; BYTES_PER_MS];
        assert_eq!(ring.read(&mut out), 0);
        assert_eq!(ring.read_silence(&mut out), 0);
        assert_eq!(out, [0; BYTES_PER_MS]);
        assert_eq!(AudioRing::new(0).capacity(), BYTES_PER_MS);
    }

    #[test]
    fn new_aligns_capacity() {
        let r = AudioRing::new(1);
        assert_eq!(r.capacity(), BYTES_PER_MS);
        assert_eq!(r.capacity() % BYTES_PER_MS, 0);
    }

    #[test]
    fn with_latency_ms_matches_bytes() {
        let r = AudioRing::with_latency_ms(250);
        assert_eq!(r.capacity(), BYTES_PER_MS * 250);
        // 48000 * 2 * 2 * 0.25 = 48000
        assert_eq!(r.capacity(), 48_000);
    }

    #[test]
    fn write_then_read_roundtrip() {
        let mut r = AudioRing::with_latency_ms(10);
        let data: Vec<u8> = (0..BYTES_PER_MS).map(|i| i as u8).collect();
        assert_eq!(r.write(&data), data.len());
        assert_eq!(r.len(), data.len());

        let mut out = vec![0u8; data.len()];
        assert_eq!(r.read(&mut out), data.len());
        assert_eq!(out, data);
        assert!(r.is_empty());
    }

    #[test]
    fn write_when_full_discards_excess() {
        let mut r = AudioRing::with_latency_ms(1);
        let a = vec![1u8; BYTES_PER_MS];
        let b = vec![2u8; BYTES_PER_MS];
        assert_eq!(r.write(&a), BYTES_PER_MS);
        // 满了，第二次写入应被丢弃
        assert_eq!(r.write(&b), 0);
        assert_eq!(r.len(), BYTES_PER_MS);
    }

    #[test]
    fn read_below_available_fills_silence() {
        let mut r = AudioRing::with_latency_ms(10);
        r.write(&[9u8; BYTES_PER_MS]);
        let mut out = vec![0xAAu8; BYTES_PER_MS * 2];
        let got = r.read_silence(&mut out);
        assert_eq!(got, BYTES_PER_MS);
        // 前半是数据
        assert_eq!(&out[..BYTES_PER_MS], &vec![9u8; BYTES_PER_MS][..]);
        // 后半补 0
        assert!(out[BYTES_PER_MS..].iter().all(|&b| b == 0));
    }

    #[test]
    fn read_empty_returns_all_silence() {
        let mut r = AudioRing::with_latency_ms(10);
        let mut out = vec![0xFFu8; BYTES_PER_MS];
        let got = r.read_silence(&mut out);
        assert_eq!(got, 0);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn wraparound_works() {
        let mut r = AudioRing::with_latency_ms(4);
        let cap = r.capacity();
        // 反复写读，让指针绕环多圈
        for round in 0..10u8 {
            let data = vec![round; BYTES_PER_MS];
            assert_eq!(r.write(&data), BYTES_PER_MS);
            let mut out = vec![0u8; BYTES_PER_MS];
            assert_eq!(r.read(&mut out), BYTES_PER_MS);
            assert!(out.iter().all(|&b| b == round));
        }
        assert_eq!(r.len(), 0);
        assert!(cap > 0);
    }

    #[test]
    fn reset_clears() {
        let mut r = AudioRing::with_latency_ms(10);
        r.write(&[1u8; BYTES_PER_MS * 5]);
        r.reset();
        assert_eq!(r.len(), 0);
        assert!(r.is_empty());
    }

    #[test]
    fn fill_ratio_tracks_level() {
        let mut r = AudioRing::with_latency_ms(10);
        assert_eq!(r.fill_ratio(), 0.0);
        r.write(&[1u8; BYTES_PER_MS * 5]);
        let ratio = r.fill_ratio();
        assert!((ratio - 0.5).abs() < 0.01, "ratio={ratio}");
        r.reset();
        assert_eq!(r.fill_ratio(), 0.0);
    }

    #[test]
    fn available_reported_correctly() {
        let mut r = AudioRing::with_latency_ms(2);
        let cap = r.capacity();
        assert_eq!(r.available(), cap);
        r.write(&[1u8; BYTES_PER_MS]);
        assert_eq!(r.available(), cap - BYTES_PER_MS);
    }

    #[test]
    fn discard_frees_space() {
        let mut r = AudioRing::with_latency_ms(4);
        r.write(&[1u8; BYTES_PER_MS * 2]);
        assert_eq!(r.discard(BYTES_PER_MS), BYTES_PER_MS);
        assert_eq!(r.len(), BYTES_PER_MS);
    }
}
