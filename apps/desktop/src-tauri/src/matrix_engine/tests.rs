//! 矩阵混音引擎单元测试：多馈送防溢出混音、延迟线以及连续重采样验证。

use std::collections::HashMap;

use super::dsp::{mix_cable_feeds_f32, mix_pcm16_feeds, BranchResampler, FeedDelayLine};
use super::dto::MatrixFeed;
use super::runtime::{copy_f32_samples_to_wasapi_bytes, evaluate_render_step};

#[test]
fn passthrough_matches_mixer_across_delay_changes_and_missing_input() {
    let mut pcm = HashMap::from([(
        0,
        (i16::MIN..=i16::MAX)
            .map(|s| s as f32 / 32_768.0)
            .collect::<Vec<_>>(),
    )]);
    let mut feeds = vec![MatrixFeed {
        cable_idx: 0,
        gain: 1.0,
        delay_ms: 0,
    }];
    let (mut delays, mut reference) = (HashMap::new(), HashMap::new());
    let (mut scratch, mut expected) = (Vec::new(), Vec::new());
    let direct = mix_pcm16_feeds(&pcm, &feeds, &mut delays, &mut scratch);
    assert_eq!(direct.as_ptr(), pcm[&0].as_ptr());
    mix_cable_feeds_f32(&pcm, &feeds, &mut reference, &mut expected);
    assert_eq!(direct.len(), expected.len());
    assert!(direct
        .iter()
        .zip(&expected)
        .all(|(a, b)| a.to_bits() == b.to_bits()));

    pcm.insert(1, vec![0.75; 192]);
    for (delay_ms, gain, len, dual) in [
        (1, 1.0, 192, false),
        (0, 1.0, 0, false),
        (1, 1.0, 96, false),
        (0, 1.0, 96, false),
        (1, 1.0, 96, false),
        (-2, 1.0, 48, false),
        (0, 1.0, 192, false),
        (-2, 1.0, 192, false),
        (0, 0.999_999, 192, false),
        (0, 1.0, 192, true),
    ] {
        feeds[0].gain = gain;
        feeds[0].delay_ms = delay_ms;
        if dual {
            feeds.push(MatrixFeed {
                cable_idx: 1,
                ..feeds[0].clone()
            });
        }
        pcm.insert(0, vec![0.5; len]);
        let mixed = mix_pcm16_feeds(&pcm, &feeds, &mut delays, &mut scratch);
        mix_cable_feeds_f32(&pcm, &feeds, &mut reference, &mut expected);
        assert_eq!(mixed, expected);
    }
}

#[test]
fn wasapi_copy_preserves_bits_across_wrap_without_touching_padding() {
    use submixr_audio::rtrb::RingBuffer;

    let (mut writer, mut reader) = RingBuffer::<f32>::new(8);
    writer.push_entire_slice(&[0.0; 6]).unwrap();
    reader.read_chunk(6).unwrap().commit_all();
    let samples = [
        -0.0,
        f32::INFINITY,
        f32::from_bits(0xffc0_0033),
        -0.75,
        0.125,
    ];
    writer.push_entire_slice(&samples).unwrap();
    let mut bytes = [0x55; 23];
    assert_eq!(
        copy_f32_samples_to_wasapi_bytes(&mut reader, &mut bytes[..15], 4),
        0
    );
    assert_eq!(
        copy_f32_samples_to_wasapi_bytes(&mut reader, &mut bytes[1..], 4),
        4
    );
    let expected: Vec<_> = samples[..4].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(&bytes[1..17], expected);
    assert_eq!(bytes[0], 0x55);
    assert_eq!(&bytes[17..], &[0x55; 6]);
    assert_eq!(
        copy_f32_samples_to_wasapi_bytes(&mut reader, &mut bytes, 2),
        0
    );
    assert_eq!(reader.pop().unwrap(), samples[4]);
}

#[test]
fn drift_sampling_averages_callback_midpoints_and_skips_silence() {
    let stats = super::dto::OutStats::new(7680);
    assert_eq!(stats.take_drift_fill(), None);
    // 20ms 一包、10ms 一次渲染。水位以 60/50/40ms 波动，均值应为 50ms。
    stats.on_consumed(5760, 960);
    stats.on_consumed(4800, 960);
    assert_eq!(stats.take_drift_fill(), Some(0.625));
    assert_eq!(stats.take_drift_fill(), None);
}

#[test]
#[ignore = "发布模式下加速模拟四个独立设备各六小时的时钟漂移及周期性断流"]
fn long_running_outputs_track_independent_clocks_after_interruptions() {
    use super::dto::{cap_samples_for_ms, OutStats, MONITOR_TICK, STEREO_CH};
    use submixr_audio::{DriftCompensator, FRAMES_PER_MS};

    const BLOCK_MS: usize = 10;
    const FRAMES: usize = BLOCK_MS * FRAMES_PER_MS;
    const HOUR: usize = 3_600_000 / BLOCK_MS;
    let interval = MONITOR_TICK.as_millis() as usize / BLOCK_MS;
    let cap = cap_samples_for_ms(140);
    let input = [0.25; FRAMES * STEREO_CH];

    for ppm in [-1_000_i64, -80, 80, 1_000] {
        let stats = OutStats::new(cap);
        let mut controller = DriftCompensator::new(1);
        let mut resampler = BranchResampler::new();
        let mut output = Vec::new();
        let mut ratio = 1.0;
        let mut queued = 0;
        let mut phase = 0_i64;
        let mut preroll = 70 * FRAMES_PER_MS * STEREO_CH;
        let mut primed = false;
        let mut observations = 0;
        for tick in 0..6 * HOUR {
            // 各分支按自己的晶振消费，以整数余数跨包累计，独立于重采样器的浮点相位。
            phase += FRAMES as i64 * (1_000_000 + ppm);
            let taken = (phase / 1_000_000) as usize * STEREO_CH;
            phase %= 1_000_000;
            let since_pause = tick % HOUR;
            if tick >= HOUR && since_pause < 300 / BLOCK_MS {
                if since_pause == 0 {
                    queued = 0;
                    primed = false;
                    preroll = 40 * FRAMES_PER_MS * STEREO_CH;
                    controller.reset(0);
                    resampler = BranchResampler::new();
                    stats.take_drift_fill();
                    ratio = 1.0;
                }
                continue;
            }
            queued += resampler.process(&input, ratio, &mut output).len();
            assert!(queued <= cap, "{ppm} ppm 第 {tick} 块上溢");
            if !primed && queued < preroll {
                continue;
            }
            primed = true;
            assert!(queued >= taken, "{ppm} ppm 第 {tick} 块欠供");
            stats.on_consumed(queued, taken);
            queued -= taken;
            if (tick + 1) % interval == 0 {
                let fill = stats.take_drift_fill().unwrap();
                controller.observe(0, fill);
                ratio = (controller.target_ratio(0) * 1e6).round() / 1e6;
                if since_pause >= 140_000 / BLOCK_MS {
                    assert!((0.4..=0.6).contains(&fill), "{ppm} ppm 稳态水位 {fill}");
                    observations += 1;
                }
            }
        }
        assert!(observations > 100_000, "{ppm} ppm 稳态观测不足");
    }
}

#[test]
fn startup_burst_waits_for_render_space_and_keeps_every_frame_in_order() {
    use super::dto::{cap_samples_for_ms, MatrixPlan, OutStats, PullerCmd};
    use super::puller::run_puller_loop;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    };
    use std::time::{Duration, Instant};
    use submixr_audio::{registry::DeviceRegistry, rtrb::RingBuffer};
    use submixr_virt::uac1::SetupPacket;

    let registry = Arc::new(DeviceRegistry::new_split(1, 80).unwrap());
    let dev = registry.device(0).unwrap();
    let cap = cap_samples_for_ms(80);
    let frames = 120 * 48;
    let input: Vec<u8> = (0..frames as i16)
        .flat_map(|f| [f, -f])
        .flat_map(i16::to_le_bytes)
        .collect();
    {
        let mut cable = dev.lock().unwrap();
        for (request, index) in [(0x09, 0), (0x0b, 1)] {
            let setup = SetupPacket::parse(&[0, request, 1, 0, index, 0, 0, 0]);
            assert_eq!(cable.handle_control(setup, &[]).1, 0);
        }
        // 首次排队 80ms，物理设备尚未启动时再到达两个 20ms 音频包。
        assert_eq!(cable.write_playback(&input[..cap * 2]), cap * 2);
    }
    let (producer, mut consumer) = RingBuffer::<f32>::new(cap);
    let stats = Arc::new(OutStats::new(cap));
    let (tx, rx) = mpsc::channel();
    let wake_tx = tx.clone();
    let worker = std::thread::spawn(move || {
        run_puller_loop(rx, wake_tx, Arc::new(AtomicBool::new(false)));
    });
    let feed = MatrixFeed {
        cable_idx: 0,
        gain: 1.0,
        delay_ms: 0,
    };
    tx.send(PullerCmd::SyncPlan {
        registry: Some(registry),
        plan: MatrixPlan::from([("out".into(), vec![feed])]),
    })
    .unwrap();
    tx.send(PullerCmd::AddBranch {
        endpoint_id: "out".into(),
        producer,
        stats: stats.clone(),
    })
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    while !stats.waiting_for_space.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    let prefetched = consumer.slots();
    assert!((cap / 2..=cap * 3 / 4).contains(&prefetched));
    for packet in input[cap * 2..].chunks(3840) {
        assert_eq!(dev.lock().unwrap().write_playback(packet), packet.len());
    }
    assert_eq!(
        dev.lock().unwrap().playback_buffered(),
        input.len() - prefetched * 2
    );
    stats.primed.store(true, Ordering::Release);
    let mut actual = Vec::new();
    while actual.len() < frames * 2 && Instant::now() < deadline {
        let available = consumer.slots();
        if available == 0 {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let taken = available.min(960);
        actual.extend(consumer.read_chunk(taken).unwrap());
        stats.on_consumed(available, taken);
    }
    tx.send(PullerCmd::Shutdown).unwrap();
    worker.join().unwrap();
    assert_eq!(stats.overflows.load(Ordering::Relaxed), 0);
    assert_eq!(actual.len(), frames * 2);
    for (idx, pair) in actual.chunks_exact(2).enumerate() {
        let left = idx as f32 / 32768.0;
        assert_eq!(pair, &[left, -left]);
    }
}

#[test]
fn mixes_multiple_cables_with_independent_gains_without_overflow() {
    let mut cable_pcm = HashMap::new();
    cable_pcm.insert(0, vec![0.4f32, -0.4, 0.9, -0.9]);
    cable_pcm.insert(1, vec![0.3f32, 0.2, 0.6, -0.6]);

    let feeds = vec![
        MatrixFeed {
            cable_idx: 0,
            gain: 0.5,
            delay_ms: 0,
        },
        MatrixFeed {
            cable_idx: 1,
            gain: 1.0,
            delay_ms: 0,
        },
    ];
    let mut delays = HashMap::new();
    let mut out = Vec::new();
    let samples = mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, &mut out);
    assert_eq!(samples, 4);
    assert_eq!(out.len(), 4);

    assert!((out[0] - 0.5).abs() < 1e-5);
    assert!(out[1].abs() < 1e-5);
    assert!((out[2] - 1.0).abs() < 1e-6);
    assert!((out[3] + 1.0).abs() < 1e-6);
}

#[test]
fn delay_line_pads_initial_zeros_then_outputs_original_signal() {
    let mut cable_pcm = HashMap::new();
    let input: Vec<f32> = (1..=480).map(|i| i as f32 / 1000.0).collect();
    cable_pcm.insert(0, input.clone());

    let feeds = vec![MatrixFeed {
        cable_idx: 0,
        gain: 1.0,
        delay_ms: 5,
    }];
    let mut delays = HashMap::new();
    let mut out = Vec::new();

    mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, &mut out);
    assert!(out.iter().all(|&v| v == 0.0));

    cable_pcm.insert(0, vec![0.0f32; 480]);
    mix_cable_feeds_f32(&cable_pcm, &feeds, &mut delays, &mut out);
    assert_eq!(out, input);
}

#[test]
fn missing_or_short_feed_drains_delayed_samples_exactly_once() {
    let feeds = [
        MatrixFeed {
            cable_idx: 0,
            gain: 0.5,
            delay_ms: 1,
        },
        MatrixFeed {
            cable_idx: 1,
            gain: 1.0,
            delay_ms: 0,
        },
    ];
    // 1 ms 延迟是 96 个交错样本。第二块足够长，必须播放完历史和短包的新尾音。
    for len in [None, Some(0), Some(48)] {
        let mut delays = HashMap::new();
        let mut out = Vec::new();
        let mut pcm = HashMap::from([(0, vec![0.5; 96]), (1, vec![0.125; 96])]);
        mix_cable_feeds_f32(&pcm, &feeds, &mut delays, &mut out);
        assert_eq!(out, vec![0.125; 96]);

        pcm.remove(&0);
        if let Some(n) = len {
            pcm.insert(0, vec![0.25; n]);
        }
        pcm.insert(1, vec![0.125; 192]);
        mix_cable_feeds_f32(&pcm, &feeds, &mut delays, &mut out);
        let mut expected = vec![0.125; 192];
        expected[..96].fill(0.375);
        expected[96..96 + len.unwrap_or(0)].fill(0.25);
        assert_eq!(out, expected, "缺包或短包长度 {len:?}");

        pcm.insert(0, vec![0.0; 192]);
        mix_cable_feeds_f32(&pcm, &feeds, &mut delays, &mut out);
        assert_eq!(out, vec![0.125; 192], "恢复后不应重放尾音");
    }
}

#[test]
fn muted_gap_preserves_delay_until_unmuted() {
    let mut feeds = [
        MatrixFeed {
            cable_idx: 0,
            gain: 1.0,
            delay_ms: 1,
        },
        MatrixFeed {
            cable_idx: 1,
            gain: 1.0,
            delay_ms: 0,
        },
    ];
    let mut pcm = HashMap::from([(0, vec![0.5; 96]), (1, vec![0.0; 96])]);
    let mut delays = HashMap::new();
    let mut out = Vec::new();
    mix_cable_feeds_f32(&pcm, &feeds, &mut delays, &mut out);
    pcm.remove(&0);
    feeds[0].gain = 0.0;
    mix_cable_feeds_f32(&pcm, &feeds, &mut delays, &mut out);
    assert_eq!(out, vec![0.0; 96]);
    feeds[0].gain = 1.0;
    mix_cable_feeds_f32(&pcm, &feeds, &mut delays, &mut out);
    assert_eq!(out, vec![0.5; 96]);
}

#[test]
fn delay_matches_sample_queue_across_wraps_and_parameter_changes() {
    use std::collections::VecDeque;

    let mut line = FeedDelayLine::new(0);
    let mut previous_ms = 0;
    let mut queue = VecDeque::new();
    let mut skip = 0;
    let mut seq = 0;
    for ms in [0_i32, 5, 5, 1, 150, 200, -150, -200, -2, 0, 5] {
        line.set_delay_ms(ms);
        let clamped = ms.clamp(-150, 150);
        if previous_ms != clamped {
            queue = VecDeque::from(vec![0.0_f32; clamped.max(0) as usize * 96]);
            skip = (-clamped).max(0) as usize * 96;
            previous_ms = clamped;
        }
        for len in [0, 2, 194, 95, 480, 5760, 5760, 5760, 97] {
            let src: Vec<_> = (seq..seq + len).map(|i| (i % 127) as f32 / 128.0).collect();
            seq += len;
            let gain = if len == 194 { 0.0 } else { 0.625 };
            let mut actual = vec![0.125; if len == 95 { 72 } else { len + 3 }];
            let mut expected = actual.clone();
            if gain > 0.0001 {
                let n = len.min(expected.len());
                let start = skip.min(n);
                skip -= start;
                for (dst, sample) in expected.iter_mut().zip(&src[start..n]) {
                    queue.push_back(*sample);
                    *dst += queue.pop_front().unwrap() * gain;
                }
            }
            line.accumulate(&src, gain, &mut actual);
            assert_eq!(actual, expected, "延迟 {ms} ms，块长 {len}");
        }
    }
}

#[test]
#[ignore = "发布模式下单独测量延迟线每块耗时"]
fn bench_feed_delay() {
    use std::hint::black_box;
    use std::time::Instant;

    for (ms, len) in [(0, 192), (1, 960), (5, 192), (30, 960), (150, 5760)] {
        let mut line = FeedDelayLine::new(ms);
        let src: Vec<_> = (0..len).map(|i| (i % 127) as f32 / 128.0).collect();
        let mut dst = vec![0.0; len];
        let iterations = 20_000_000 / len;
        let mut elapsed = [0; 5];
        for sample in &mut elapsed {
            let start = Instant::now();
            for _ in 0..iterations {
                line.accumulate(black_box(&src), black_box(0.625), black_box(&mut dst));
            }
            *sample = start.elapsed().as_nanos() / iterations as u128;
        }
        elapsed.sort_unstable();
        println!("延迟 {ms} ms，{len} 样本，每块中位数 {} ns", elapsed[2]);
    }
}

#[test]
fn resampler_identity_passthrough_is_bit_exact() {
    let mut res = BranchResampler::new();
    let input = [-0.0, 0.0, f32::from_bits(1), 0.75, -0.5];
    let mut scratch = vec![9.0; 2];
    for ratio in [1.0, f64::NAN, f64::INFINITY] {
        let actual = res.process(&input, ratio, &mut scratch);
        assert!(std::ptr::eq(actual, &input[..4]));
        assert!(scratch.is_empty());
        assert!(res.process(&[], ratio, &mut scratch).is_empty());
        assert!(res.process(&input[..1], ratio, &mut scratch).is_empty());
    }
}

#[test]
fn resampler_matches_continuous_interpolation_across_ratio_changes() {
    let mut res = BranchResampler::new();
    let mut scratch = Vec::new();
    let mut previous = [0.0_f32; 2];
    let mut phase = 0.0_f64;
    // 回到等比后仍可能需要跨包插值。用逐帧参考实现核对帧数和每个声道的位型。
    let blocks = [
        (1.0, 960),
        (1.000001, 193),
        (1.0, 0),
        (1.0, 1),
        (1.0, 2),
        (0.999999, 961),
        (1.0, 96),
        (1.005, 384),
        (0.995, 960),
        (1.0, 192),
    ];
    for (block, (ratio, len)) in blocks.into_iter().enumerate() {
        let input: Vec<_> = (0..len)
            .map(|i| ((block * 17 + i * 37) % 257) as f32 / 128.0 - 1.0)
            .collect();
        let (frames, _) = input.as_chunks::<2>();
        let mut expected = Vec::new();
        if let Some(&last) = frames.last() {
            if ratio == 1.0 && phase == 0.0 {
                expected.extend_from_slice(frames.as_flattened());
            } else {
                while phase < frames.len() as f64 - 1.0 {
                    let base = phase.floor();
                    let left = if base < 0.0 {
                        previous
                    } else {
                        frames[base as usize]
                    };
                    let right = frames[(base + 1.0) as usize];
                    let fraction = (phase - base) as f32;
                    for ch in 0..2 {
                        expected.push(left[ch] + (right[ch] - left[ch]) * fraction);
                    }
                    phase += 1.0 / ratio;
                }
                phase -= frames.len() as f64;
            }
            previous = last;
        }
        let actual = res.process(&input, ratio, &mut scratch);
        assert_eq!(actual.len(), expected.len(), "第 {block} 块");
        for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "第 {block} 块第 {i} 个样本");
        }
    }
}

#[test]
#[ignore = "发布模式下对比等比零相位时先复制再入队与直接借用入队的耗时"]
fn bench_resampler_identity_queue() {
    use std::hint::black_box;
    use std::time::Instant;
    use submixr_audio::rtrb::RingBuffer;

    for len in [96, 192, 960, 5760] {
        let input: Vec<_> = (0..len).map(|i| (i % 127) as f32 / 128.0).collect();
        let mut res = BranchResampler::new();
        let mut scratch = Vec::with_capacity(len);
        let mut staging = Vec::with_capacity(len);
        let (mut writer, mut reader) = RingBuffer::<f32>::new(2 * len);
        let iterations = 20_000_000 / len;
        for copy in [true, false] {
            let mut elapsed = [0; 5];
            for sample in &mut elapsed {
                let start = Instant::now();
                for _ in 0..iterations {
                    let pcm = res.process(black_box(&input), black_box(1.0), &mut scratch);
                    let pcm = if copy {
                        staging.clear();
                        staging.extend_from_slice(pcm);
                        staging.as_slice()
                    } else {
                        pcm
                    };
                    writer.push_entire_slice(black_box(pcm)).unwrap();
                    let chunk = reader.read_chunk(len).unwrap();
                    black_box(chunk.as_slices());
                    chunk.commit_all();
                }
                *sample = start.elapsed().as_nanos() / iterations as u128;
            }
            elapsed.sort_unstable();
            let mode = if copy { "复制入队" } else { "借用入队" };
            println!("等比{mode}，{len} 样本，每块中位数 {} ns", elapsed[2]);
        }
    }
}

#[test]
fn resampler_produces_more_or_fewer_frames_continuously_across_chunks() {
    let mut up = BranchResampler::new();
    let mut down = BranchResampler::new();
    let mut up_total_frames = 0usize;
    let mut down_total_frames = 0usize;
    let mut out = Vec::new();
    let mut prev_ramp = -1.0f32;

    for chunk_idx in 0..10usize {
        let mut input = Vec::with_capacity(480 * 2);
        for f in 0..480usize {
            let val = (chunk_idx * 480 + f) as f32 * 0.0001;
            input.push(val);
            input.push(-val);
        }

        let samples = up.process(&input, 1.005, &mut out);
        up_total_frames += samples.len() / 2;
        for frame in samples.chunks_exact(2) {
            assert!(
                frame[0] >= prev_ramp - 1e-6,
                "跨块重采样发现非单调跳变：{prev_ramp} -> {}",
                frame[0]
            );
            prev_ramp = frame[0];
        }

        down_total_frames += down.process(&input, 0.995, &mut out).len() / 2;
    }

    assert!(
        (4820..=4828).contains(&up_total_frames),
        "1.005 增帧总数异常：{up_total_frames}"
    );
    assert!(
        (4772..=4780).contains(&down_total_frames),
        "0.995 减帧总数异常：{down_total_frames}"
    );
}

#[test]
fn render_step_ignores_partial_fill_and_buffered_padding_empty_reads() {
    let mut primed = true;
    let mut active_preroll = 3840;
    let mut dry_streak = 0;

    // 1. 有数据时仅部分满足 max_samples，绝不误计 underflow
    let d1 = evaluate_render_step(
        &mut primed,
        &mut active_preroll,
        &mut dry_streak,
        960,
        1152,
        0,
        1920,
    );
    assert_eq!(d1.should_read_samples, 960);
    assert!(!d1.count_underflow);
    assert!(primed);

    // 2. rtrb 读空但硬件 padding_frames > 0，不计 underflow 且不重置 primed
    let d2 = evaluate_render_step(
        &mut primed,
        &mut active_preroll,
        &mut dry_streak,
        0,
        1152,
        480,
        1920,
    );
    assert_eq!(d2.should_read_samples, 0);
    assert!(!d2.count_underflow);
    assert!(!d2.reset_to_reprime);
    assert!(primed);

    // 3. 硬件彻底见底 (padding_frames == 0) 连续 3 次才回退 re-prime，采用温和门限 1920
    let d3 = evaluate_render_step(
        &mut primed,
        &mut active_preroll,
        &mut dry_streak,
        0,
        1152,
        0,
        1920,
    );
    assert!(d3.count_underflow);
    assert!(!d3.reset_to_reprime);
    let d4 = evaluate_render_step(
        &mut primed,
        &mut active_preroll,
        &mut dry_streak,
        0,
        1152,
        0,
        1920,
    );
    assert!(d4.count_underflow);
    assert!(!d4.reset_to_reprime);
    let d5 = evaluate_render_step(
        &mut primed,
        &mut active_preroll,
        &mut dry_streak,
        0,
        1152,
        0,
        1920,
    );
    assert!(d5.count_underflow);
    assert!(d5.reset_to_reprime);
    assert!(!primed);
    assert_eq!(active_preroll, 1920);
}

#[test]
fn silent_matrix_resumes_from_second_cable_and_accepts_shutdown() {
    use super::dto::{MatrixPlan, OutStats, PullerCmd};
    use super::puller::run_puller_loop;
    use std::sync::{atomic::AtomicBool, mpsc, Arc};
    use std::time::{Duration, Instant};
    use submixr_audio::{registry::DeviceRegistry, rtrb::RingBuffer};
    use submixr_virt::uac1::SetupPacket;

    let registry = Arc::new(DeviceRegistry::new(2, 140).unwrap());
    let first = registry.device(0).unwrap();
    let second = registry.device(1).unwrap();
    for cable in [&first, &second] {
        let mut dev = cable.lock().unwrap();
        for (request, index) in [(0x09, 0), (0x0b, 1)] {
            let setup = SetupPacket::parse(&[0, request, 1, 0, index, 0, 0, 0]);
            assert_eq!(dev.handle_control(setup, &[]).1, 0);
        }
    }
    // 第一条线缆只有一帧，第二条多出一帧。超时后必须继续输出剩余数据。
    first.lock().unwrap().write_playback(&[0, 32, 0, 224]);
    second
        .lock()
        .unwrap()
        .write_playback(&[0, 64, 0, 192, 0, 16, 0, 240]);
    let feeds = (0..2)
        .map(|cable_idx| MatrixFeed {
            cable_idx,
            gain: 1.0,
            delay_ms: 0,
        })
        .collect();
    let (producer, mut consumer) = RingBuffer::<f32>::new(1024);
    let (tx, rx) = mpsc::channel();
    let wake_tx = tx.clone();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        run_puller_loop(rx, wake_tx, Arc::new(AtomicBool::new(false)));
        done_tx.send(()).unwrap();
    });
    tx.send(PullerCmd::SyncPlan {
        registry: Some(registry),
        plan: MatrixPlan::from([("out".into(), feeds)]),
    })
    .unwrap();
    tx.send(PullerCmd::AddBranch {
        endpoint_id: "out".into(),
        producer,
        stats: Arc::new(OutStats::new(1024)),
    })
    .unwrap();
    let mut expect_frame = |left: f32| {
        let deadline = Instant::now() + Duration::from_secs(2);
        while consumer.slots() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(consumer.pop().unwrap(), left);
        assert_eq!(consumer.pop().unwrap(), -left);
    };
    expect_frame(0.75);
    expect_frame(0.125);
    first.lock().unwrap().write_playback(&[0, 32]);
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(60));
        second.lock().unwrap().write_playback(&[0, 64, 0, 192]);
        expect_frame(0.5);
    }
    // 另一条线缆的读操作不应吃掉未凑齐的半帧。
    first.lock().unwrap().write_playback(&[0, 224]);
    expect_frame(0.25);
    // 常规 4ms 包会直接登记下一次写入，连续两包必须都能送达。
    for _ in 0..2 {
        second
            .lock()
            .unwrap()
            .write_playback(&[0, 64, 0, 192].repeat(192));
        for _ in 0..192 {
            expect_frame(0.5);
        }
    }
    std::thread::sleep(Duration::from_millis(60));
    tx.send(PullerCmd::Shutdown).unwrap();
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.join().unwrap();
}
