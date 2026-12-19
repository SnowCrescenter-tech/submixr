//! USB/IP URB 主循环、单线程等时最小堆调度器及控制/音频数据面分发。

use std::cmp::{Ordering as CmpOrdering, Reverse};
use std::collections::BinaryHeap;
use std::io::{self, BufReader, BufWriter};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::uac1::SetupPacket;

use super::super::protocol::{
    self, SubmitRequest, UsbIpError, CMD_SUBMIT, CMD_UNLINK, DIRECTION_IN, DIRECTION_OUT,
    STATUS_CONN_RESET, STATUS_OK, STATUS_PIPE,
};
use super::config::{
    lock, SharedDevice, ENDPOINT_CAPTURE, ENDPOINT_CONTROL, ENDPOINT_PLAYBACK, TIMER_IDLE_RELEASE,
};
use super::handshake::send_frame;
use super::timeline::IsoTimeline;
use super::timer::{InflightGate, WinTimerGuard};

/// 待调度等时 URB 任务（按完成截止时刻与入队序号严格保序）。
struct ScheduledIso {
    deadline: Instant,
    order: u64,
    cancelled: bool,
    submit: SubmitRequest,
    precomputed: Option<(i32, u32, Vec<u8>)>,
}

impl Eq for ScheduledIso {}

impl PartialEq for ScheduledIso {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.order == other.order
    }
}

impl Ord for ScheduledIso {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        self.deadline
            .cmp(&other.deadline)
            .then_with(|| self.order.cmp(&other.order))
    }
}

impl PartialOrd for ScheduledIso {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

/// 等时调度器共享队列状态。
struct IsoQueueState {
    heap: BinaryHeap<Reverse<ScheduledIso>>,
    next_order: u64,
    closed: bool,
}

impl IsoQueueState {
    fn new() -> Self {
        Self {
            heap: BinaryHeap::new(),
            next_order: 0,
            closed: false,
        }
    }

    fn cancel(&mut self, sequence: u32, timeline: &mut IsoTimeline) -> bool {
        // 队尾的取消请求也必须尽快归还在飞名额，否则满队列会阻塞另一端点。
        // 仅在取消时取出原有缓冲并重新建堆，正常收发无需维护额外的序号表。
        let mut jobs = std::mem::take(&mut self.heap).into_vec();
        let Some(Reverse(job)) = jobs
            .iter_mut()
            .find(|item| item.0.submit.header.sequence == sequence)
        else {
            self.heap = jobs.into();
            return false;
        };
        let header = job.submit.header;
        job.cancelled = true;
        job.deadline = job.deadline.min(Instant::now());
        self.heap = jobs.into();
        if endpoint_number(header.ep) == ENDPOINT_CAPTURE
            && header.effective_direction() == DIRECTION_IN
        {
            // 录音在到期时才取数，可以回收队尾。播放已写入设备，不能提前其时钟。
            // 已排队的有效请求保留原截止时间，包括被取消请求之后的预约。
            let last = self
                .heap
                .iter()
                .filter_map(|Reverse(item)| {
                    let h = item.submit.header;
                    (endpoint_number(h.ep) == ENDPOINT_CAPTURE && !item.cancelled)
                        .then_some(item.deadline)
                })
                .max();
            timeline.trim_endpoint(ENDPOINT_CAPTURE, last);
        }
        true
    }
}

/// 单连接常驻等时调度器（取代每 URB 创建 OS 线程与 2ms 切片轮询，消除无界泄漏）。
pub(super) struct IsoScheduler {
    shared: Arc<(Mutex<IsoQueueState>, Condvar)>,
    gate: Arc<InflightGate>,
    worker: Option<JoinHandle<()>>,
}

impl IsoScheduler {
    pub(super) fn spawn(
        writer: Arc<Mutex<BufWriter<TcpStream>>>,
        device: SharedDevice,
        gate: Arc<InflightGate>,
        shutdown: Arc<AtomicBool>,
        verbose: bool,
    ) -> Self {
        let shared = Arc::new((Mutex::new(IsoQueueState::new()), Condvar::new()));
        let shared_worker = Arc::clone(&shared);
        let gate_worker = Arc::clone(&gate);
        let worker = thread::Builder::new()
            .name("submixr-virt-iso".into())
            .spawn(move || {
                run_iso_scheduler(shared_worker, writer, device, gate_worker, shutdown, verbose);
            })
            .expect("无法启动 USB/IP 等时调度线程");

        Self {
            shared,
            gate,
            worker: Some(worker),
        }
    }

    pub(super) fn enqueue(
        &self,
        submit: SubmitRequest,
        deadline: Instant,
        precomputed: Option<(i32, u32, Vec<u8>)>,
    ) {
        self.gate.acquire();
        let (ref mtx, ref cv) = *self.shared;
        let mut st = lock(mtx);
        if st.closed {
            drop(st);
            self.gate.release();
            return;
        }
        let order = st.next_order;
        st.next_order = st.next_order.wrapping_add(1);
        // 调度线程只等待最早的截止时刻，后续同端点排队无需打断它。
        let wake = st.heap.peek().is_none_or(|head| deadline < head.0.deadline);
        st.heap.push(Reverse(ScheduledIso {
            deadline,
            order,
            cancelled: false,
            submit,
            precomputed,
        }));
        if wake {
            cv.notify_one();
        }
    }

    pub(super) fn cancel(&self, sequence: u32, timeline: &mut IsoTimeline) -> bool {
        let (ref mtx, ref cv) = *self.shared;
        let mut st = lock(mtx);
        if st.cancel(sequence, timeline) {
            cv.notify_one();
            true
        } else {
            false
        }
    }

    pub(super) fn drain(mut self) {
        {
            let (ref mtx, ref cv) = *self.shared;
            let mut st = lock(mtx);
            st.closed = true;
            cv.notify_one();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }

    #[cfg(test)]
    pub(super) fn active_len(&self) -> (usize, usize) {
        let st = lock(&self.shared.0);
        (
            st.heap.len(),
            st.heap.iter().filter(|job| job.0.cancelled).count(),
        )
    }
}

fn send_iso_reply(
    writer: &Arc<Mutex<BufWriter<TcpStream>>>,
    frame: &mut Vec<u8>,
    submit: &SubmitRequest,
    (status, actual_length, data): (i32, u32, Vec<u8>),
) -> Result<(), UsbIpError> {
    let error_count = if status == STATUS_OK {
        0
    } else {
        submit.packets.len() as u32
    };
    protocol::encode_ret_submit_into(
        frame,
        submit,
        status,
        actual_length,
        &data,
        &submit.packets,
        error_count,
    );
    let result = send_frame(writer, frame);
    // 覆盖 250 ms 标准音频及其描述符，偶发超大回复不应让长连接长期持有大块内存。
    if frame.capacity() > 64 * 1024 {
        *frame = Vec::new();
    }
    result
}

fn run_iso_scheduler(
    shared: Arc<(Mutex<IsoQueueState>, Condvar)>,
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    gate: Arc<InflightGate>,
    shutdown: Arc<AtomicBool>,
    verbose: bool,
) {
    let (ref mtx, ref cv) = *shared;
    let mut timer_guard: Option<WinTimerGuard> = None;
    let mut empty_since: Option<Instant> = None;
    let mut frame = Vec::new();

    loop {
        let mut st = lock(mtx);
        if st.closed || shutdown.load(Ordering::SeqCst) {
            while let Some(Reverse(mut job)) = st.heap.pop() {
                drop(st);
                let reply = cancelled(&mut job.submit);
                let _ = send_iso_reply(&writer, &mut frame, &job.submit, reply);
                gate.release();
                st = lock(mtx);
            }
            break;
        }

        let Some(Reverse(top)) = st.heap.peek() else {
            if timer_guard.is_some() {
                let since = *empty_since.get_or_insert_with(Instant::now);
                let elapsed = since.elapsed();
                if elapsed >= TIMER_IDLE_RELEASE {
                    timer_guard = None;
                    empty_since = None;
                    drop(cv.wait(st).unwrap_or_else(|p| p.into_inner()));
                } else {
                    drop(
                        cv.wait_timeout(st, TIMER_IDLE_RELEASE - elapsed)
                            .unwrap_or_else(|p| p.into_inner()),
                    );
                }
            } else {
                drop(cv.wait(st).unwrap_or_else(|p| p.into_inner()));
            }
            continue;
        };

        empty_since = None;
        if timer_guard.is_none() {
            timer_guard = Some(WinTimerGuard::acquire());
        }

        let top_deadline = top.deadline;
        let now = Instant::now();

        if top.cancelled || now >= top_deadline {
            let Some(Reverse(mut job)) = st.heap.pop() else {
                continue;
            };
            drop(st);

            let reply = if job.cancelled || shutdown.load(Ordering::SeqCst) {
                cancelled(&mut job.submit)
            } else if let Some(pre) = job.precomputed.take() {
                pre
            } else {
                // 录音等时 IN 等到完成时刻再读取 capture_ring，避免超前采样导致漂移
                process_data_urb(&device, &mut job.submit)
            };

            if let Err(error) = send_iso_reply(&writer, &mut frame, &job.submit, reply) {
                if verbose {
                    eprintln!(
                        "submixr-virt: 等时回复失败 seq={}: {error}",
                        job.submit.header.sequence
                    );
                }
            }
            gate.release();
        } else {
            drop(
                cv.wait_timeout(st, top_deadline.saturating_duration_since(now))
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
    }
}

/// URB 会话状态：等时完成时刻时间轴与单线程等时调度器。
struct UrbSession {
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    timeline: IsoTimeline,
    scheduler: IsoScheduler,
    shutdown: Arc<AtomicBool>,
    verbose: bool,
}

impl UrbSession {
    fn send(&self, frame: &[u8]) -> Result<(), UsbIpError> {
        send_frame(&self.writer, frame)
    }

    fn reply(
        &self,
        submit: &SubmitRequest,
        status: i32,
        actual_length: u32,
        data: &[u8],
        error_count: u32,
    ) -> Result<(), UsbIpError> {
        let frame = protocol::encode_ret_submit(
            submit,
            status,
            actual_length,
            data,
            &submit.packets,
            error_count,
        );
        self.send(&frame)
    }

    /// 同步处理控制传输或非等时传输，保持枚举阶段严格保序。
    fn process_submit_sync(&mut self, mut submit: SubmitRequest) -> Result<(), UsbIpError> {
        let (status, actual_length, data) = process_data_urb(&self.device, &mut submit);
        self.reply(&submit, status, actual_length, &data, 0)
    }

    /// 调度等时 URB：在单线程上下文预留时间轴并就地顺序写入播放缓冲，再投递至单线程最小堆调度器。
    fn spawn_iso(&mut self, mut submit: SubmitRequest) -> Result<(), UsbIpError> {
        let endpoint = endpoint_number(submit.header.ep);
        let deadline =
            self.timeline
                .reserve(endpoint, submit.body.number_of_packets, Instant::now());
        // 播放 OUT 在主循环阶段就地入队，防止并发或延迟写入造成帧序错乱
        let is_playback =
            endpoint == ENDPOINT_PLAYBACK && submit.header.effective_direction() == DIRECTION_OUT;
        let precomputed = if is_playback {
            let result = process_data_urb(&self.device, &mut submit);
            // 播放数据已交给设备，待回复队列仅需保留包描述符和处理结果。
            submit.out = Vec::new();
            Some(result)
        } else {
            None
        };

        self.scheduler.enqueue(submit, deadline, precomputed);
        Ok(())
    }

    /// 输出 verbose 模式下的 URB 诊断日志。
    fn trace_submit(&self, submit: &SubmitRequest) {
        let direction = if submit.header.effective_direction() == DIRECTION_IN {
            "IN"
        } else {
            "OUT"
        };
        if endpoint_number(submit.header.ep) == ENDPOINT_CONTROL {
            let setup = SetupPacket::parse(&submit.body.setup);
            eprintln!(
                "submixr-virt: URB CTRL seq={} dir={} bmRequestType=0x{:02X} bRequest=0x{:02X} \
                 wValue=0x{:04X} wIndex=0x{:04X} wLength={}",
                submit.header.sequence,
                direction,
                setup.request_type,
                setup.request,
                setup.value,
                setup.index,
                setup.length
            );
        } else {
            eprintln!(
                "submixr-virt: URB DATA seq={} ep=0x{:02X} dir={} len={} iso_packets={}",
                submit.header.sequence,
                submit.header.ep,
                direction,
                submit.body.transfer_len,
                submit.body.number_of_packets
            );
        }
    }

    fn cancel(&mut self, sequence: u32) -> bool {
        self.scheduler.cancel(sequence, &mut self.timeline)
    }

    fn drain(self) {
        self.scheduler.drain();
        // 等所有在飞任务结束后再清空。此时连接仍持有独占租约，不会误伤新会话。
        lock(&self.device).set_configured(false);
    }
}

fn cancelled(submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    protocol::mark_iso_error(&mut submit.packets, STATUS_CONN_RESET);
    (STATUS_CONN_RESET, 0, Vec::new())
}

/// URB 主循环：读命令并分发同步控制或单调度器等时执行。
pub(super) fn urb_loop(
    mut reader: BufReader<TcpStream>,
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    shutdown: Arc<AtomicBool>,
    max_iso_inflight: usize,
    verbose: bool,
) -> Result<(), UsbIpError> {
    let gate = Arc::new(InflightGate::new(max_iso_inflight));
    let scheduler = IsoScheduler::spawn(
        writer.clone(),
        device.clone(),
        gate,
        shutdown.clone(),
        verbose,
    );
    let mut session = UrbSession {
        writer,
        device,
        timeline: IsoTimeline::new(),
        scheduler,
        shutdown,
        verbose,
    };

    let result = (|| -> Result<(), UsbIpError> {
        loop {
            if session.shutdown.load(Ordering::SeqCst) {
                return Ok(());
            }
            let header = match protocol::read_basic_header(&mut reader) {
                Ok(header) => header,
                Err(UsbIpError::Io(error))
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    // 空闲期无音频 URB 属正常状态，只要未请求关机就继续等待，绝不误断长连接
                    continue;
                }
                Err(UsbIpError::Io(error))
                    if matches!(
                        error.kind(),
                        io::ErrorKind::UnexpectedEof
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::BrokenPipe
                    ) =>
                {
                    return Ok(());
                }
                Err(error) => return Err(error),
            };

            match header.command {
                CMD_SUBMIT => {
                    let submit = protocol::read_submit(&mut reader, header)?;
                    if session.verbose {
                        session.trace_submit(&submit);
                    }
                    if endpoint_number(header.ep) == ENDPOINT_CONTROL || !submit.is_isochronous() {
                        session.process_submit_sync(submit)?;
                    } else {
                        session.spawn_iso(submit)?;
                    }
                }
                CMD_UNLINK => {
                    let (target, _reserved) = protocol::read_unlink(&mut reader)?;
                    let found = session.cancel(target);
                    let status = if found { STATUS_CONN_RESET } else { STATUS_OK };
                    let frame = protocol::encode_ret_unlink(header.sequence, status);
                    session.send(&frame)?;
                }
                other => return Err(UsbIpError::UnsupportedCommand(other)),
            }
        }
    })();

    session.drain();
    result
}

/// 处理一条 SUBMIT 的纯数据面操作（不含网络 I/O）。
fn process_data_urb(device: &SharedDevice, submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    let endpoint = endpoint_number(submit.header.ep);
    let direction = submit.header.effective_direction();
    match (endpoint, direction) {
        (ENDPOINT_CONTROL, _) => handle_control(device, submit),
        (ENDPOINT_PLAYBACK, DIRECTION_OUT) => handle_playback(device, submit),
        (ENDPOINT_CAPTURE, DIRECTION_IN) => handle_capture(device, submit),
        _ => {
            protocol::mark_iso_error(&mut submit.packets, STATUS_PIPE);
            (STATUS_PIPE, 0, Vec::new())
        }
    }
}

fn handle_control(device: &SharedDevice, submit: &SubmitRequest) -> (i32, u32, Vec<u8>) {
    let setup = SetupPacket::parse(&submit.body.setup);
    let (mut data, status) = {
        let mut guard = lock(device);
        guard.handle_control(setup, &submit.out)
    };
    let limit = submit.body.transfer_len as usize;
    if data.len() > limit {
        data.truncate(limit);
    }

    if submit.header.effective_direction() == DIRECTION_OUT {
        let actual_length = if status == STATUS_OK {
            submit.out.len() as u32
        } else {
            0
        };
        (status, actual_length, Vec::new())
    } else if status == STATUS_OK {
        (STATUS_OK, data.len() as u32, data)
    } else {
        (status, 0, Vec::new())
    }
}

fn handle_playback(device: &SharedDevice, submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    let written = {
        let mut guard = lock(device);
        if guard.playback_active() {
            guard.write_playback(&submit.out)
        } else {
            submit.out.len()
        }
    };
    protocol::mark_iso_packets(&mut submit.packets, written);
    (STATUS_OK, written as u32, Vec::new())
}

fn handle_capture(device: &SharedDevice, submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    let length = protocol::response_payload_length(&submit.body, &submit.packets);
    let mut data = vec![0u8; length];
    {
        let mut guard = lock(device);
        if guard.capture_active() {
            guard.read_capture(&mut data);
        }
    }
    protocol::mark_iso_packets(&mut submit.packets, data.len());
    (STATUS_OK, data.len() as u32, data)
}

/// 剥离方向位提取 7-bit 端点号，兼容带方向位（如 `0x82`）与裸端点号（如 `2`）。
pub(super) fn endpoint_number(ep: u32) -> u32 {
    ep & 0x7F
}

#[test]
fn cancel_only_trims_unused_capture_tail() {
    let mut queue = IsoQueueState::new();
    let mut timeline = IsoTimeline::new();
    let now = Instant::now();
    let mut enqueue = |sequence, ep, direction| {
        let deadline = timeline.reserve(endpoint_number(ep), 10, now);
        queue.heap.push(Reverse(ScheduledIso {
            deadline,
            order: u64::from(sequence),
            cancelled: false,
            submit: SubmitRequest {
                header: protocol::BasicHeader {
                    command: CMD_SUBMIT,
                    sequence,
                    devid: 1,
                    direction,
                    ep,
                },
                body: protocol::SubmitBody::default(),
                out: Vec::new(),
                packets: Vec::new(),
            },
            precomputed: None,
        }));
        deadline
    };
    let first = enqueue(1, 0x82, DIRECTION_IN);
    let playback = enqueue(2, ENDPOINT_PLAYBACK, DIRECTION_OUT);
    enqueue(3, ENDPOINT_CAPTURE, DIRECTION_IN);
    let last = enqueue(4, 0x82, DIRECTION_IN);

    assert!(queue.cancel(3, &mut timeline));
    assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), Some(last));
    assert!(queue.cancel(4, &mut timeline));
    assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), Some(first));
    assert!(queue.cancel(1, &mut timeline));
    assert_eq!(timeline.next_deadline(ENDPOINT_CAPTURE), None);
    assert!(queue.cancel(2, &mut timeline));
    assert_eq!(timeline.next_deadline(ENDPOINT_PLAYBACK), Some(playback));
}
