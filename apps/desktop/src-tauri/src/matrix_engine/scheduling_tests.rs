//! 使用真实虚拟线缆和拉流线程，以受控消费代替物理声卡。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use submixr_audio::registry::DeviceRegistry;
use submixr_audio::rtrb::{Consumer, RingBuffer};
use submixr_virt::uac1::SetupPacket;

use super::dto::{cap_samples_for_ms, MatrixFeed, MatrixPlan, OutStats, PullerCmd};
use super::puller::run_puller_loop;

const TEN_MS: usize = 480 * 2;

struct Output {
    consumer: Consumer<f32>,
    stats: Arc<OutStats>,
}

struct Matrix {
    registry: Arc<DeviceRegistry>,
    outputs: Vec<Output>,
    tx: mpsc::Sender<PullerCmd>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Matrix {
    fn start(routes: &[&[usize]], buffer_ms: u32) -> Self {
        Self::start_with_delay(routes, buffer_ms, 0)
    }

    fn start_with_delay(routes: &[&[usize]], buffer_ms: u32, delay_ms: i32) -> Self {
        let count = routes.iter().flat_map(|route| route.iter()).max().unwrap() + 1;
        let registry = Arc::new(DeviceRegistry::new_split(count, buffer_ms).unwrap());
        for idx in 0..count {
            let device = registry.device(idx).unwrap();
            let mut cable = device.lock().unwrap();
            for (request, index) in [(0x09, 0), (0x0b, 1)] {
                let setup = SetupPacket::parse(&[0, request, 1, 0, index, 0, 0, 0]);
                assert_eq!(cable.handle_control(setup, &[]).1, 0);
            }
        }
        let cap = cap_samples_for_ms(buffer_ms);
        let (tx, rx) = mpsc::channel();
        let mut plan = MatrixPlan::new();
        let mut outputs = Vec::new();
        for (idx, route) in routes.iter().enumerate() {
            let feeds = route
                .iter()
                .map(|&cable_idx| MatrixFeed {
                    cable_idx,
                    gain: 1.0,
                    delay_ms,
                })
                .collect();
            plan.insert(idx.to_string(), feeds);
            let (producer, consumer) = RingBuffer::new(cap);
            let stats = Arc::new(OutStats::new(cap));
            tx.send(PullerCmd::AddBranch {
                endpoint_id: idx.to_string(),
                producer,
                stats: stats.clone(),
            })
            .unwrap();
            outputs.push(Output { consumer, stats });
        }
        // 所有输出先入队，避免起播时只注册了首个输出。
        tx.send(PullerCmd::SyncPlan {
            registry: Some(registry.clone()),
            plan,
        })
        .unwrap();
        let wake_tx = tx.clone();
        let worker = thread::spawn(move || {
            run_puller_loop(rx, wake_tx, Arc::new(AtomicBool::new(false)));
        });
        Self {
            registry,
            outputs,
            tx,
            worker: Some(worker),
        }
    }

    fn write(&self, idx: usize, packet: &[u8]) {
        let dev = self.registry.device(idx).unwrap();
        assert_eq!(dev.lock().unwrap().write_playback(packet), packet.len());
    }
}

impl Drop for Matrix {
    fn drop(&mut self) {
        let _ = self.tx.send(PullerCmd::Shutdown);
        if let Some(worker) = self.worker.take() {
            let result = worker.join();
            if !thread::panicking() {
                result.unwrap();
            }
        }
    }
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ready() {
        assert!(Instant::now() < deadline, "等待矩阵拉流超时");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn startup_burst_reaches_both_outputs_in_order() {
    let mut matrix = Matrix::start(&[&[0], &[0]], 80);
    let input: Vec<_> = (0..5760_i16)
        .flat_map(|i| [i, -i])
        .flat_map(i16::to_le_bytes)
        .collect();
    let first = 8 * TEN_MS * 2;
    matrix.write(0, &input[..first]);
    wait_until(|| {
        matrix
            .outputs
            .iter()
            .all(|out| out.consumer.slots() >= 4 * TEN_MS)
    });
    // 两个输出均未起播，此时到达的两个 20 ms 包不能从线缆提前读走后丢弃。
    for packet in input[first..].chunks_exact(2 * TEN_MS * 2) {
        matrix.write(0, packet);
    }
    for out in &matrix.outputs {
        out.stats.primed.store(true, Ordering::Release);
    }
    for block in 0..12 {
        wait_until(|| {
            matrix
                .outputs
                .iter()
                .all(|out| out.consumer.slots() >= TEN_MS)
        });
        // 两个设备同周期消费，全部提交后才唤醒拉流线程。
        let mut reads = Vec::new();
        for out in &mut matrix.outputs {
            let available = out.consumer.slots();
            let samples: Vec<_> = out
                .consumer
                .read_chunk(TEN_MS)
                .unwrap()
                .into_iter()
                .collect();
            reads.push((available, samples));
        }
        for (out, (available, samples)) in matrix.outputs.iter().zip(reads) {
            out.stats.on_consumed(available, TEN_MS);
            for (idx, pair) in samples.chunks_exact(2).enumerate() {
                let value = (block * 480 + idx) as f32 / 32768.0;
                assert_eq!(pair, &[value, -value]);
            }
        }
    }
    for out in &matrix.outputs {
        assert_eq!(out.consumer.slots(), 0);
        assert_eq!(out.stats.overflows.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn staggered_ten_ms_packets_share_one_mix_timeline() {
    let mut matrix = Matrix::start(&[&[0, 1]], 140);
    let mut expected = Vec::new();
    for i in 1..=6_i16 {
        let a = (1024 * i).to_le_bytes().repeat(TEN_MS);
        let b = (256 * i).to_le_bytes().repeat(TEN_MS);
        for (idx, packet) in [a, b].iter().enumerate() {
            matrix.write(idx, packet);
            // 模拟相差半包的两个声源，避免系统睡眠粒度把 5 ms 延长到整包以上。
            let next = Instant::now() + Duration::from_millis(5);
            while Instant::now() < next {
                thread::yield_now();
            }
        }
        expected.extend(std::iter::repeat_n(1280.0 * i as f32 / 32768.0, TEN_MS));
    }
    let out = &mut matrix.outputs[0];
    wait_until(|| out.consumer.slots() >= expected.len());
    assert_eq!(out.consumer.slots(), expected.len());
    for (idx, sample) in expected.into_iter().enumerate() {
        assert_eq!(out.consumer.pop().unwrap(), sample, "混音样本 {idx}");
    }
    assert_eq!(out.stats.overflows.load(Ordering::Relaxed), 0);
}

#[test]
fn disconnected_output_drains_its_private_input_without_stalling_a_peer() {
    let mut matrix = Matrix::start(&[&[0, 1], &[1]], 80);
    // 第一个端点断开，线缆 0 暂无听众，线缆 1 仍有在线输出。
    let (_producer, fresh) = RingBuffer::new(cap_samples_for_ms(80));
    matrix.outputs[0].consumer = fresh;
    matrix.write(0, &[0, 32].repeat(TEN_MS));
    matrix.write(1, &[0, 64].repeat(TEN_MS));
    let private = matrix.registry.device(0).unwrap();
    wait_until(|| {
        private.lock().unwrap().playback_buffered() == 0
            && matrix.outputs[1].consumer.slots() == TEN_MS
    });
    assert_eq!(matrix.outputs[1].consumer.pop().unwrap(), 0.5);
    assert_eq!(
        matrix.outputs[0].stats.fill_samples.load(Ordering::Relaxed),
        0
    );
}

#[test]
fn reopening_a_branch_drops_old_audio_and_delay_history() {
    let matrix = Matrix::start_with_delay(&[&[0]], 80, 10);
    matrix.write(0, &[0, 32].repeat(2 * TEN_MS));
    let old = &matrix.outputs[0];
    wait_until(|| old.consumer.slots() == 2 * TEN_MS);
    let (producer, mut fresh) = RingBuffer::new(cap_samples_for_ms(80));
    matrix
        .tx
        .send(PullerCmd::ResumeBranch {
            producer,
            stats: old.stats.clone(),
        })
        .unwrap();
    wait_until(|| old.consumer.is_abandoned());
    matrix.write(0, &[0, 64].repeat(2 * TEN_MS));
    wait_until(|| fresh.slots() == 2 * TEN_MS);
    // 新会话首段延迟必须是静音，随后才是新音源。不得携带旧会话的 0.25。
    for expected in [0.0, 0.5] {
        assert!(fresh
            .read_chunk(TEN_MS)
            .unwrap()
            .into_iter()
            .all(|value| value == expected));
    }
}

#[test]
fn independent_output_progresses_while_another_is_backpressured() {
    let mut matrix = Matrix::start(&[&[0], &[1]], 80);
    matrix.write(0, &[0, 32].repeat(8 * TEN_MS));
    let stalled = &matrix.outputs[0];
    wait_until(|| stalled.consumer.slots() >= 4 * TEN_MS);
    matrix.write(0, &[0, 32].repeat(2 * TEN_MS));
    matrix.write(1, &[0, 64].repeat(TEN_MS));
    // 第一组全程不消费，第二组仍应独立输出，同时第一组的余量应留在线缆内。
    let live = &mut matrix.outputs[1];
    wait_until(|| live.consumer.slots() >= TEN_MS);
    assert!(live
        .consumer
        .read_chunk(TEN_MS)
        .unwrap()
        .into_iter()
        .all(|s| s == 0.5));
    assert!(
        matrix
            .registry
            .device(0)
            .unwrap()
            .lock()
            .unwrap()
            .playback_buffered()
            > 0
    );
    assert_eq!(matrix.outputs[0].stats.overflows.load(Ordering::Relaxed), 0);
}

#[test]
fn shared_cable_can_advance_without_draining_a_stalled_outputs_private_cable() {
    // 输出 0 独占 A，同时和输出 1 共用 B。输出 1 有空间只能解锁 B。
    let mut matrix = Matrix::start(&[&[0, 1], &[1]], 80);
    matrix.write(0, &[0, 32].repeat(8 * TEN_MS));
    wait_until(|| {
        matrix.outputs[0]
            .stats
            .waiting_for_space
            .load(Ordering::Acquire)
    });
    let remaining = || {
        matrix
            .registry
            .device(0)
            .unwrap()
            .lock()
            .unwrap()
            .playback_buffered()
    };
    let before = remaining();
    assert!(before > 0);
    matrix.write(1, &[0, 64].repeat(TEN_MS));
    wait_until(|| matrix.outputs[1].consumer.slots() == TEN_MS);
    assert_eq!(remaining(), before);
    assert!(matrix.outputs[1]
        .consumer
        .read_chunk(TEN_MS)
        .unwrap()
        .into_iter()
        .all(|s| s == 0.5));
}

#[test]
fn bridge_output_mixes_both_inputs_without_double_reading() {
    let mut matrix = Matrix::start(&[&[0], &[1], &[0, 1]], 80);
    // 同时锁住两端，释放后全部就绪，避免把调度延迟混入拓扑检查。
    let a = matrix.registry.device(0).unwrap();
    let b = matrix.registry.device(1).unwrap();
    {
        let mut a = a.lock().unwrap();
        let mut b = b.lock().unwrap();
        assert_eq!(a.write_playback(&[0, 32].repeat(TEN_MS)), TEN_MS * 2);
        assert_eq!(b.write_playback(&[0, 64].repeat(TEN_MS)), TEN_MS * 2);
    }
    for (output, expected) in matrix.outputs.iter_mut().zip([0.25, 0.5, 0.75]) {
        wait_until(|| output.consumer.slots() >= TEN_MS);
        assert_eq!(output.consumer.slots(), TEN_MS);
        assert!(output
            .consumer
            .read_chunk(TEN_MS)
            .unwrap()
            .into_iter()
            .all(|s| s == expected));
    }
}

#[test]
fn idle_device_lock_does_not_block_an_independent_group() {
    let mut matrix = Matrix::start(&[&[0], &[1]], 80);
    // 第二组已经送达首包时，排在它之前的第一组一定已登记写入通知。
    matrix.write(1, &[0, 32].repeat(TEN_MS));
    wait_until(|| matrix.outputs[1].consumer.slots() == TEN_MS);
    let idle = matrix.registry.device(0).unwrap();
    {
        let _guard = idle.lock().unwrap();
        matrix.write(1, &[0, 32].repeat(TEN_MS));
        wait_until(|| matrix.outputs[1].consumer.slots() == 2 * TEN_MS);
    }
    matrix.write(0, &[0, 64].repeat(TEN_MS));
    wait_until(|| matrix.outputs[0].consumer.slots() == TEN_MS);
    assert_eq!(matrix.outputs[0].consumer.pop().unwrap(), 0.5);
}

#[test]
fn remapping_an_idle_group_registers_the_new_cable_waker() {
    let matrix = Matrix::start(&[&[0], &[1]], 80);
    matrix.write(1, &[0, 32].repeat(TEN_MS));
    wait_until(|| matrix.outputs[1].consumer.slots() == TEN_MS);
    let feed = |cable_idx| MatrixFeed {
        cable_idx,
        gain: 1.0,
        delay_ms: 0,
    };
    matrix
        .tx
        .send(PullerCmd::SyncPlan {
            registry: None,
            plan: MatrixPlan::from([("0".into(), vec![feed(1)]), ("1".into(), vec![feed(0)])]),
        })
        .unwrap();
    matrix.write(0, &[0, 32].repeat(TEN_MS));
    wait_until(|| matrix.outputs[1].consumer.slots() == 2 * TEN_MS);
    matrix.write(1, &[0, 64].repeat(TEN_MS));
    wait_until(|| matrix.outputs[0].consumer.slots() == TEN_MS);
}
