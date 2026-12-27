//! USB/IP OP 阶段握手（DEVLIST / IMPORT）、设备信息映射与帧发送。

use std::io::{BufReader, BufWriter, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::uac1::Device;

use super::super::protocol::{
    self, DeviceInfo, UsbIpError, BUSID_SIZE, OP_REQ_DEVLIST, OP_REQ_IMPORT, SPEED_FULL,
};
use super::config::{lock, SharedDevice, HANDSHAKE_TIMEOUT};
use super::lease::{DeviceLease, Occupancy};
use super::urb_session::urb_loop;

/// 处理一条 TCP 连接的完整生命周期：OP 握手（DEVLIST/IMPORT）及随后的 URB 循环。
pub(super) fn handle_connection(
    stream: TcpStream,
    devices: &[SharedDevice],
    occupancy: &Occupancy,
    connection_id: u64,
    shutdown: &Arc<AtomicBool>,
    max_iso_inflight: usize,
    verbose: bool,
) -> Result<(), UsbIpError> {
    // 仅对实际执行读操作的 reader 句柄设置握手超时，避免 Windows Winsock 下
    // try_clone() 继承 SO_RCVTIMEO 导致后续只清除原始 stream 时 reader 残留 30s 超时。
    let mut reader = BufReader::with_capacity(64 * 1024, stream.try_clone()?);
    let writer = Arc::new(Mutex::new(BufWriter::with_capacity(
        64 * 1024,
        stream.try_clone()?,
    )));
    reader.get_ref().set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;

    let header = protocol::read_op_header(&mut reader)?;
    if verbose {
        eprintln!("submixr-virt: OP 请求 0x{:04X}", header.code);
    }

    match header.code {
        OP_REQ_DEVLIST => {
            let infos = device_infos(devices);
            let frame = protocol::encode_devlist_reply(&infos);
            send_frame(&writer, &frame)
        }
        OP_REQ_IMPORT => {
            let mut busid_raw = [0u8; BUSID_SIZE];
            reader.read_exact(&mut busid_raw)?;
            let busid = protocol::read_fixed_string(&busid_raw);
            let Some(device) = find_device(devices, &busid) else {
                send_frame(&writer, &protocol::encode_import_reply(1, None))?;
                if verbose {
                    eprintln!("submixr-virt: IMPORT 找不到设备 {busid:?}");
                }
                return Ok(());
            };
            let info = {
                let guard = lock(&device);
                device_info_from(&guard)
            };
            let Some(_lease) = DeviceLease::acquire(occupancy, &busid, connection_id) else {
                // 复用 status = 1 拒绝重复 attach，保持独占语义
                send_frame(&writer, &protocol::encode_import_reply(1, None))?;
                if verbose {
                    eprintln!("submixr-virt: IMPORT 拒绝 {busid}（已被其他连接占用）");
                }
                return Ok(());
            };
            send_frame(&writer, &protocol::encode_import_reply(0, Some(&info)))?;
            // 必须显式清除 reader 句柄自身的读超时，防止空闲 30s 后触发 WSAETIMEDOUT 踢断虚拟声卡
            reader.get_ref().set_read_timeout(None)?;
            let _ = stream.set_read_timeout(None);
            if verbose {
                eprintln!("submixr-virt: IMPORT 成功 {busid}");
            }
            urb_loop(
                reader,
                writer,
                device,
                shutdown.clone(),
                max_iso_inflight,
                verbose,
            )
        }
        other => Err(UsbIpError::UnsupportedOperation(other)),
    }
}

/// 按 `busid` 查找虚拟设备句柄。
fn find_device(devices: &[SharedDevice], busid: &str) -> Option<SharedDevice> {
    devices
        .iter()
        .find(|device| lock(device).bus_id() == busid)
        .cloned()
}

/// 收集所有设备信息用于 DEVLIST 回复。
fn device_infos(devices: &[SharedDevice]) -> Vec<DeviceInfo> {
    devices
        .iter()
        .map(|device| device_info_from(&lock(device)))
        .collect()
}

/// 把 `uac1::Device` 转换为 USB/IP 协议层 [`DeviceInfo`]。
pub(super) fn device_info_from(device: &Device) -> DeviceInfo {
    let busid = device.bus_id().to_string();
    let number = device.number();
    let descriptor = device.descriptors().get_descriptor(0x01, 0).unwrap_or(&[]);

    // 设备描述符布局采用小端，未生成完整描述符时回退默认 VID/PID
    let (id_vendor, id_product, bcd_device, class, subclass, protocol, num_configurations) =
        if descriptor.len() >= 18 {
            (
                u16::from_le_bytes([descriptor[8], descriptor[9]]),
                u16::from_le_bytes([descriptor[10], descriptor[11]]),
                u16::from_le_bytes([descriptor[12], descriptor[13]]),
                descriptor[4],
                descriptor[5],
                descriptor[6],
                descriptor[17],
            )
        } else {
            (
                0xFFFF,
                0xCA00u16.wrapping_add(number as u16),
                0x0001,
                0x00,
                0x00,
                0x00,
                1,
            )
        };

    DeviceInfo {
        path: format!("/sys/devices/platform/submixr/{busid}"),
        busid,
        busnum: 1,
        devnum: number as u32,
        speed: SPEED_FULL,
        id_vendor,
        id_product,
        bcd_device,
        class,
        subclass,
        protocol,
        configuration_value: 1,
        num_configurations,
        num_interfaces: device.descriptors().config()[4],
    }
}

/// 向连接写入一帧并立即 flush，确保低延迟音频及时送达主机。
pub(super) fn send_frame(
    writer: &Arc<Mutex<BufWriter<TcpStream>>>,
    frame: &[u8],
) -> Result<(), UsbIpError> {
    let mut guard = lock(writer);
    guard.write_all(frame)?;
    guard.flush()?;
    Ok(())
}
