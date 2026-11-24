//! USB/IP URB 主循环、等时异步工作线程及控制/音频数据面分发。

use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::uac1::SetupPacket;

use super::super::protocol::{
    self, SubmitRequest, UsbIpError, CMD_SUBMIT, CMD_UNLINK, DIRECTION_IN, DIRECTION_OUT,
    STATUS_CONN_RESET, STATUS_OK, STATUS_PIPE,
};
use super::config::{
    lock, SharedDevice, DEFAULT_MAX_ISO_INFLIGHT, ENDPOINT_CAPTURE, ENDPOINT_CONTROL,
    ENDPOINT_PLAYBACK,
};
use super::handshake::send_frame;
use super::timeline::IsoTimeline;
use super::timer::{wait_until, InflightGate, WinTimerGuard};

/// URB 会话状态：等时完成时刻时间轴、未完成 URB 取消标志与并发闸门。
struct UrbSession {
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    timeline: IsoTimeline,
    pending: HashMap<u32, Arc<AtomicBool>>,
    handles: Vec<JoinHandle<()>>,
    gate: Arc<InflightGate>,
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

    /// 调度等时 URB：在单线程上下文预留时间轴，并在必要时立即顺序写入播放缓冲。
    fn spawn_iso(&mut self, mut submit: SubmitRequest) -> Result<(), UsbIpError> {
        let sequence = submit.header.sequence;
        let endpoint = endpoint_number(submit.header.ep);
        let deadline =
            self.timeline
                .reserve(endpoint, submit.body.number_of_packets, Instant::now());
        // 播放 OUT 在单线程调度阶段就地入队，防止并发工作线程抢锁造成帧序错乱
        let is_playback =
            endpoint == ENDPOINT_PLAYBACK && effective_direction(&submit) == DIRECTION_OUT;
        let precomputed = if is_playback {
            Some(process_data_urb(&self.device, &mut submit))
        } else {
            None
        };

        let cancel = Arc::new(AtomicBool::new(false));
        self.pending.insert(sequence, cancel.clone());

        let job = IsoJob {
            writer: self.writer.clone(),
            device: self.device.clone(),
            gate: self.gate.clone(),
            cancel,
            shutdown: self.shutdown.clone(),
            deadline,
            submit,
            precomputed,
            verbose: self.verbose,
        };
        self.gate.acquire();
        self.handles.push(thread::spawn(move || job.run()));
        self.handles.retain(|handle| !handle.is_finished());
        Ok(())
    }

    /// 输出 verbose 模式下的 URB 诊断日志。
    fn trace_submit(&self, submit: &SubmitRequest) {
        let direction = if effective_direction(submit) == DIRECTION_IN {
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
        match self.pending.remove(&sequence) {
            Some(cancel) => {
                cancel.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    fn drain(self) {
        for cancel in self.pending.values() {
            cancel.store(true, Ordering::SeqCst);
        }
        drop(self.pending);
        for handle in self.handles {
            let _ = handle.join();
        }
    }
}

/// 等时 URB 工作线程上下文。
struct IsoJob {
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    gate: Arc<InflightGate>,
    cancel: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    deadline: Instant,
    submit: SubmitRequest,
    precomputed: Option<(i32, u32, Vec<u8>)>,
    verbose: bool,
}

impl IsoJob {
    fn run(mut self) {
        let (status, actual_length, data) = if let Some(pre) = self.precomputed.take() {
            if wait_until(self.deadline, &self.cancel, &self.shutdown) {
                pre
            } else {
                cancelled(&mut self.submit)
            }
        } else if !wait_until(self.deadline, &self.cancel, &self.shutdown) {
            cancelled(&mut self.submit)
        } else {
            // 录音等时 IN 等到完成时刻再读取 capture_ring，避免超前采样导致漂移
            process_data_urb(&self.device, &mut self.submit)
        };

        let error_count = if status == STATUS_OK {
            0
        } else {
            self.submit.packets.len() as u32
        };
        let frame = protocol::encode_ret_submit(
            &self.submit,
            status,
            actual_length,
            &data,
            &self.submit.packets,
            error_count,
        );
        if let Err(error) = send_frame(&self.writer, &frame) {
            if self.verbose {
                eprintln!(
                    "submixr-virt: 等时回复失败 seq={}: {error}",
                    self.submit.header.sequence
                );
            }
        }
        self.gate.release();
    }
}

fn cancelled(submit: &mut SubmitRequest) -> (i32, u32, Vec<u8>) {
    protocol::mark_iso_error(&mut submit.packets, STATUS_CONN_RESET);
    (STATUS_CONN_RESET, 0, Vec::new())
}

/// URB 主循环：读命令并分发同步控制或异步等时执行。
pub(super) fn urb_loop(
    mut reader: BufReader<TcpStream>,
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    device: SharedDevice,
    shutdown: Arc<AtomicBool>,
    verbose: bool,
) -> Result<(), UsbIpError> {
    let _timer_guard = WinTimerGuard::acquire();
    let mut session = UrbSession {
        writer,
        device,
        timeline: IsoTimeline::new(),
        pending: HashMap::new(),
        handles: Vec::new(),
        gate: Arc::new(InflightGate::new(DEFAULT_MAX_ISO_INFLIGHT)),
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
    let direction = effective_direction(submit);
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

    if effective_direction(submit) == DIRECTION_OUT {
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

/// 综合 `header.direction` 与 `header.ep` 方向位计算有效传输方向。
pub(super) fn effective_direction(submit: &SubmitRequest) -> u32 {
    if submit.header.direction == DIRECTION_IN || submit.header.ep & 0x80 != 0 {
        DIRECTION_IN
    } else {
        DIRECTION_OUT
    }
}
