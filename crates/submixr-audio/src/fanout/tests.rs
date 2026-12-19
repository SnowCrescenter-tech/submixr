use std::time::Duration;

use crate::format::AudioFormat;
use crate::AudioError;

use super::source::EmptySource;
use super::*;

/// 测试用音源：从一段 `Vec` 里按需吐出数据。
struct FakeSource {
    data: std::collections::VecDeque<u8>,
    format: AudioFormat,
    active: bool,
}

impl FakeSource {
    fn new(format: AudioFormat) -> Self {
        Self {
            data: std::collections::VecDeque::new(),
            format,
            active: true,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.data.extend(bytes.iter().copied());
    }
}

impl SourceBuffer for FakeSource {
    fn read(&mut self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.data.len());
        for b in out.iter_mut().take(n) {
            *b = self.data.pop_front().unwrap_or(0);
        }
        n
    }
    fn buffered(&self) -> usize {
        self.data.len()
    }
    fn format(&self) -> AudioFormat {
        self.format
    }
    fn is_active(&self) -> bool {
        self.active
    }
}

fn fmt16() -> AudioFormat {
    AudioFormat::cd_quality()
}

#[test]
fn engine_requires_at_least_one_target() {
    let src = FakeSource::new(fmt16());
    let err = FanoutEngine::new(src, vec![]).unwrap_err();
    assert!(matches!(err, AudioError::InvalidState(_)));
}

#[test]
fn incompatible_target_leaves_every_branch_writable() {
    let mut incompatible = fmt16();
    incompatible.sample_rate = 44_100;
    let targets = vec![
        TargetSpec::new("a", fmt16()),
        TargetSpec::new("b", incompatible),
    ];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            engine.start(),
            Err(AudioError::UnsupportedFormat(_))
        ));
        for branch in engine.branches_mut() {
            assert_eq!(branch.write(&[0; 4]), 4, "格式校验失败不应丢失生产者");
        }
    }
}

#[test]
fn mixed_targets_receive_exact_pcm_in_branch_order() {
    let mut fmt24 = fmt16();
    fmt24.bits = crate::format::SampleBits::Int24;
    let float = AudioFormat::float32_stereo();
    let formats = [float, fmt16(), fmt24, float];
    let targets = formats.map(|f| TargetSpec::new("设备", f)).to_vec();
    let pcm: Vec<u8> = [i16::MIN, i16::MAX, 0, 16_384]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect();
    let mut src = FakeSource::new(fmt16());
    src.feed(&pcm);
    let mut engine = FanoutEngine::new(src, targets).unwrap();
    engine.start().unwrap();
    engine.stop();
    for (branch, format) in engine.branches_mut().iter_mut().zip(formats) {
        let mut expected = vec![0; 2 * format.frame_bytes()];
        crate::format::PcmConverter::new(fmt16(), format)
            .unwrap()
            .convert(&pcm, &mut expected);
        let mut consumer = branch.take_consumer().unwrap();
        assert_eq!(consumer.slots(), expected.len());
        for byte in expected {
            assert_eq!(consumer.pop().unwrap(), byte);
        }
    }
}

#[test]
fn branch_buffer_is_frame_aligned() {
    let b = FanoutBranch::new("dev", fmt16(), 1001);
    assert_eq!(b.capacity_bytes(), 1000, "容量必须对齐到整帧（4 字节）");
}

#[test]
fn branch_write_discards_when_full_without_blocking() {
    let mut b = FanoutBranch::new("dev", fmt16(), 16); // 只 4 帧
    let written = b.write(&vec![1u8; 64]);
    assert_eq!(written, 16, "只能写入容量上限");
    let st = b.stats(0);
    assert_eq!(st.overflows, 1, "写不下应计入上溢");
    assert_eq!(st.fill_ratio, 1.0);
}

#[test]
fn branches_have_independent_buffers() {
    let targets = vec![
        TargetSpec::new("a", fmt16()).with_capacity(64),
        TargetSpec::new("b", fmt16()).with_capacity(64),
        TargetSpec::new("c", fmt16()).with_capacity(64),
    ];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();

    // 只往分支 1 塞数据：其他分支必须保持空
    engine.branches_mut()[1].write(&[0xAAu8; 32]);

    let stats: Vec<BranchStats> = engine
        .branches()
        .iter()
        .enumerate()
        .map(|(i, b)| b.stats(i))
        .collect();
    assert_eq!(stats[1].written_bytes, 32);
    assert_eq!(stats[0].written_bytes, 0, "分支 0 不应受影响");
    assert_eq!(stats[2].written_bytes, 0, "分支 2 不应受影响");
}

#[test]
fn engine_start_stop_lifecycle() {
    let targets = vec![
        TargetSpec::new("a", fmt16()).with_capacity(4096),
        TargetSpec::new("b", fmt16()).with_capacity(4096),
    ];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![7u8; 4096]);

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(1));

    assert!(!engine.is_running());
    engine.start().unwrap();
    assert!(engine.is_running());
    assert!(engine.start().is_err(), "重复 start 应报错");

    std::thread::sleep(Duration::from_millis(40));

    let stats = engine.stats();
    assert!(stats.pull_iterations > 0, "puller 应已跑过多轮");
    assert!(stats.source_bytes_read > 0, "音源应被读取");
    assert_eq!(stats.branch_count(), 2);

    engine.stop();
    assert!(!engine.is_running());
}

#[test]
fn engine_can_restart_after_stop() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(4096)];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(1));

    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(10));
    engine.stop();

    // 停止后 producer 应交还，允许再次写入
    let written = engine.branches_mut()[0].write(&[1u8; 16]);
    assert!(written > 0, "stop 后 producer 应已交还");

    engine.start().expect("应能重新启动");
    std::thread::sleep(Duration::from_millis(10));
    engine.stop();
}

#[test]
fn fanout_duplicates_same_data_to_all_branches() {
    let targets = vec![
        TargetSpec::new("a", fmt16()).with_capacity(8192),
        TargetSpec::new("b", fmt16()).with_capacity(8192),
    ];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![0x5Au8; 4096]);

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(1));
    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(60));
    engine.stop();

    let stats = engine.stats();
    let w0 = stats.branches[0].written_bytes;
    let w1 = stats.branches[1].written_bytes;
    assert!(w0 > 0, "分支 0 应有数据");
    assert_eq!(w0, w1, "同源 fanout：两分支写入量必须相同");
}

#[test]
fn slow_branch_does_not_starve_fast_branch() {
    let targets = vec![
        TargetSpec::new("slow", fmt16()).with_capacity(16),
        TargetSpec::new("fast", fmt16()).with_capacity(65536),
    ];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![1u8; 65536]);

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(1));
    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(80));
    engine.stop();

    let stats = engine.stats();
    let slow = &stats.branches[0];
    let fast = &stats.branches[1];

    assert!(slow.overflows > 0, "小容量分支应该出现上溢");
    assert_eq!(slow.written_bytes, 16, "小分支最多写满自己的容量");
    assert!(
        fast.written_bytes > 16,
        "快分支不应被慢分支拖累（实际 {}）",
        fast.written_bytes
    );
    assert_eq!(fast.overflows, 0, "快分支不该上溢");
}

#[test]
fn source_underrun_is_counted() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1024)];
    let src = FakeSource::new(fmt16()); // 空音源 → 每轮都欠载

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(1));
    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    engine.stop();

    let stats = engine.stats();
    assert!(stats.source_underruns > 0, "空音源应记录欠载");
    assert_eq!(stats.source_bytes_read, 0);
}

#[test]
fn health_check_respects_band() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(3840)];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();

    engine.branches_mut()[0].write(&vec![0u8; 1920]);
    let stats = engine.stats();
    assert!(stats.is_healthy(0.2, 0.8), "半满应健康");

    engine.branches_mut()[0].write(&vec![0u8; 3840]);
    let stats = engine.stats();
    assert!(!stats.is_healthy(0.2, 0.8), "满水位应不健康");
}

#[test]
fn underflow_and_latency_helpers() {
    let b = BranchStats {
        index: 0,
        written_bytes: 0,
        consumed_bytes: 0,
        underflows: 3,
        overflows: 1,
        fill_ratio: 0.5,
        capacity_bytes: 3840,
        running: true,
    };
    assert!((b.latency_ms(192) - 10.0).abs() < 0.01);
    assert_eq!(b.latency_ms(0), 0.0);

    let stats = FanoutStats {
        branches: vec![b, BranchStats { underflows: 7, ..b }],
        pull_iterations: 0,
        source_bytes_read: 0,
        source_underruns: 0,
        uptime_secs: 0.0,
        source_buffered: 0,
    };
    assert_eq!(stats.total_underflows(), 10);
    assert_eq!(stats.max_underflows(), 7);
    assert_eq!(stats.branch_count(), 2);
}

#[test]
fn empty_source_baseline() {
    let mut s = EmptySource;
    let mut buf = [0u8; 16];
    assert_eq!(s.read(&mut buf), 0);
    assert_eq!(s.buffered(), 0);
    assert!(!s.is_active());
    assert_eq!(s.format(), AudioFormat::cd_quality());
}

#[test]
fn consumer_can_be_taken_once() {
    let mut b = FanoutBranch::new("dev", fmt16(), 256);
    assert!(b.take_consumer().is_some());
    assert!(b.take_consumer().is_none(), "消费者只能取一次");
}

#[test]
fn drop_stops_threads() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1024)];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(1));
    engine.start().unwrap();
    drop(engine);
}

#[test]
fn supply_rate_matches_wallclock() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1 << 20)];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![0u8; 4 << 20]);

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(2));

    let run = Duration::from_millis(200);
    engine.start().unwrap();
    std::thread::sleep(run);
    engine.stop();

    let stats = engine.stats();
    let seconds = run.as_secs_f64();
    let expected = 192_000.0 * seconds;
    let actual = stats.source_bytes_read as f64;
    assert!(
        actual > expected * 0.75,
        "供给速率严重不足：{seconds:.2}s 内期望约 {expected:.0} 字节，实际 {actual:.0}"
    );
}

#[test]
fn fractional_frames_are_not_lost() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1 << 20)];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![0u8; 8 << 20]);

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(3));

    let run = Duration::from_millis(300);
    engine.start().unwrap();
    std::thread::sleep(run);
    engine.stop();

    let stats = engine.stats();
    let seconds = run.as_secs_f64();
    let expected = 192_000.0 * seconds;
    let actual = stats.source_bytes_read as f64;

    assert!(
        actual > expected * 0.85,
        "亚帧余量丢失导致供给不足：{seconds:.2}s 期望约 {expected:.0}，实际 {actual:.0}"
    );
}

#[test]
fn restart_keeps_partial_input_and_reports_live_backlog() {
    use std::sync::{Arc, Mutex};
    let data = Arc::new(Mutex::new(FakeSource::new(fmt16())));
    let source = SharedSource::new(
        data.clone(),
        fmt16(),
        FakeSource::read,
        FakeSource::buffered,
        FakeSource::is_active,
    );
    let target = TargetSpec::new("输出", fmt16()).with_capacity(fmt16().bytes_for_ms(80));
    let mut engine = FanoutEngine::new(source, vec![target]).unwrap();
    data.lock().unwrap().feed(&[1, 2]);
    engine.start().unwrap();
    engine.stop();
    assert_eq!(engine.stats().source_bytes_read, 2);
    {
        let mut src = data.lock().unwrap();
        src.feed(&[3, 4]);
        src.feed(&vec![5; fmt16().bytes_for_ms(1000)]);
    }
    engine.start().unwrap();
    assert!(engine.stats().source_buffered > 0);
    engine.stop();
    assert_eq!(engine.source_buffered(), data.lock().unwrap().buffered());
    let mut reader = engine.branches_mut()[0].take_consumer().unwrap();
    for expected in 1..=4 {
        assert_eq!(reader.pop().unwrap(), expected);
    }
}

#[test]
fn startup_limits_prefill_to_smallest_branch() {
    use std::sync::atomic::{AtomicU64, Ordering};

    let f32_format = AudioFormat::float32_stereo();
    let targets = vec![
        TargetSpec::new("短缓冲", f32_format).with_capacity(f32_format.bytes_for_ms(80)),
        TargetSpec::new("长缓冲", fmt16()).with_capacity(fmt16().bytes_for_ms(250)),
    ];
    let mut source = FakeSource::new(fmt16());
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();
    let mut state = engine.prepare_puller().unwrap();
    let bytes = AtomicU64::new(0);
    source.feed(&vec![1; fmt16().bytes_for_ms(200)]);
    state.prime(&mut source, &bytes);
    let stats = engine.stats();
    eprintln!(
        "预灌读取 {} 字节，剩余 {} 字节，短分支上溢 {} 次",
        bytes.load(Ordering::Relaxed),
        source.buffered(),
        stats.branches[0].overflows
    );
    assert_eq!(stats.branches[0].overflows, 0);
    assert_eq!(
        bytes.load(Ordering::Relaxed) as usize,
        fmt16().bytes_for_ms(60)
    );
    assert_eq!(source.buffered(), fmt16().bytes_for_ms(140));
    assert_eq!(engine.branches()[0].buffered(), f32_format.bytes_for_ms(60));
    assert_eq!(engine.branches()[1].buffered(), fmt16().bytes_for_ms(60));
    state.prime(&mut source, &bytes);
    assert_eq!(source.buffered(), fmt16().bytes_for_ms(140));
}

#[test]
fn startup_reassembles_split_stereo_frame() {
    let mut src = FakeSource::new(fmt16());
    let mut engine = FanoutEngine::new(
        FakeSource::new(fmt16()),
        vec![TargetSpec::new("分帧", fmt16())],
    )
    .unwrap();
    let mut reader = engine.branches_mut()[0].take_consumer().unwrap();
    let mut state = engine.prepare_puller().unwrap();
    let bytes = std::sync::atomic::AtomicU64::new(0);
    src.feed(&[1, 2, 3, 4, 5, 6]);
    state.prime(&mut src, &bytes);
    src.feed(&[7, 8, 9, 10, 11, 12]);
    state.prime(&mut src, &bytes);
    assert_eq!(reader.slots(), 12);
    for expected in 1..=12 {
        assert_eq!(reader.pop().unwrap(), expected);
    }
}

#[test]
fn prime_fills_branches_before_start() {
    let targets = vec![
        TargetSpec::new("a", fmt16()).with_capacity(19_200),
        TargetSpec::new("b", fmt16()).with_capacity(19_200),
    ];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![0x11u8; 100_000]);

    let mut engine = FanoutEngine::new(src, targets).unwrap();
    engine.start().unwrap();
    engine.stop();

    let stats = engine.stats();
    for (i, b) in stats.branches.iter().enumerate() {
        assert!(
            b.fill_ratio > 0.5,
            "分支 {i} 预灌不足：水位 {:.1}%",
            b.fill_ratio * 100.0
        );
    }
}

#[test]
fn branch_ratio_is_applied_to_supply() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(1 << 20)];
    let mut src = FakeSource::new(fmt16());
    src.feed(&vec![0u8; 4 << 20]);

    let mut engine = FanoutEngine::new(src, targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(2));

    assert!((engine.branch_ratio(0) - 1.0).abs() < 1e-9, "初始应为 1.0");

    engine.set_branch_ratio(0, 1.004).unwrap();
    assert!(engine.set_branch_ratio(0, f64::NAN).is_err());
    assert!((engine.branch_ratio(0) - 1.004).abs() < 1e-5);

    engine.set_branch_ratio(0, 5.0).unwrap();
    assert!(engine.branch_ratio(0) <= 1.1);

    assert!(engine.set_branch_ratio(9, 1.0).is_err());
}

#[test]
fn per_branch_ratio_is_independent() {
    let targets = vec![
        TargetSpec::new("a", fmt16()).with_capacity(4096),
        TargetSpec::new("b", fmt16()).with_capacity(4096),
    ];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets).unwrap();

    engine.set_branch_ratio(0, 1.004).unwrap();
    engine.set_branch_ratio(1, 0.996).unwrap();

    assert!((engine.branch_ratio(0) - 1.004).abs() < 1e-5);
    assert!((engine.branch_ratio(1) - 0.996).abs() < 1e-5);
}

#[test]
fn opposite_clocks_keep_both_rings_stable() {
    // 固定上游每 2ms 一块，两个 48kHz 设备分别快、慢 1000ppm。
    // 用真实分发和环形缓冲模拟 180 秒，不依赖线程调度或声卡。
    let format = AudioFormat::float32_stereo();
    let frame = format.frame_bytes();
    let targets = ["快", "慢"].map(|name| TargetSpec::new(name, format));
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets.into()).unwrap();
    let mut readers: Vec<_> = engine
        .branches_mut()
        .iter_mut()
        .map(|b| b.take_consumer().unwrap())
        .collect();
    let mut state = engine.prepare_puller().unwrap();
    let mut drift = crate::DriftCompensator::new(2);
    let mut underflows = [0; 2];
    let mut drained = [0; 2];
    let mut min_fill = [1.0f32; 2];
    let mut max_fill = [0.0f32; 2];
    state.dispatch_to_branches(fmt16().bytes_for_ms(BRANCH_BUFFER_MS / 2));
    for tick in 1..=90_000u64 {
        state.dispatch_to_branches(fmt16().bytes_for_ms(2));
        for (i, speed) in [1001, 999].into_iter().enumerate() {
            let total = tick * 96 * speed / 1000;
            let want = (total - drained[i]) as usize * frame;
            drained[i] = total;
            let available = readers[i].slots().min(want);
            if available < want {
                underflows[i] += 1;
            }
            readers[i].read_chunk(available).unwrap().commit_all();
        }
        if tick % 100 == 0 {
            for (i, fill) in engine.fill_ratios().into_iter().enumerate() {
                min_fill[i] = min_fill[i].min(fill);
                max_fill[i] = max_fill[i].max(fill);
                drift.observe(i, fill);
                engine.set_branch_ratio(i, drift.target_ratio(i)).unwrap();
            }
        }
    }
    let stats = engine.stats();
    let overflows = [0, 1].map(|i| stats.branches[i].overflows);
    let error = [0, 1]
        .map(|i| stats.branches[i].written_bytes as i64 / frame as i64 - 6000 - drained[i] as i64);
    eprintln!(
        "水位 {min_fill:?} 至 {max_fill:?}，下溢 {underflows:?}，上溢 {overflows:?}，供需差（帧）{error:?}"
    );
    assert_eq!(underflows, [0, 0]);
    assert_eq!(overflows, [0, 0]);
    assert!(min_fill.iter().all(|&v| v >= 0.4));
    assert!(max_fill.iter().all(|&v| v <= 0.6));
    assert!(error.iter().all(|v| v.abs() < 1200));
}

#[test]
fn source_starvation_reports_actual_ring_fill_instead_of_zero() {
    let targets = vec![TargetSpec::new("a", fmt16()).with_capacity(4096)];
    let mut engine = FanoutEngine::new(FakeSource::new(fmt16()), targets)
        .unwrap()
        .with_pull_interval(Duration::from_millis(2));
    engine.branches_mut()[0].write(&vec![0x33u8; 2048]);
    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(25));
    let st = engine.stats();
    engine.stop();
    assert!(
        st.branches[0].fill_ratio > 0.4,
        "上游断供不应擦除已存在的水位，实际={:.2}",
        st.branches[0].fill_ratio
    );
}
