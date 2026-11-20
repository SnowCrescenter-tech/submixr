//! 诊断：VB-CABLE 环回捕获是否真的能拿到数据。
//!
//! 目的：确认「物理麦克风 → 降噪 → 虚拟麦克风」链路中
//! **捕获侧**本身是否工作，把问题隔离在 DSP 之前。
//!
//! 跑法：
//! ```powershell
//! cargo run --release -p submixr-audio --example capture_probe -- "CABLE Output"
//! ```

use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let target = args.first().cloned().unwrap_or_default();

    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::{
        eCapture, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceCollection,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED, CLSCTX_ALL,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();

        let col: IMMDeviceCollection = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE).unwrap();
        let n = col.GetCount().unwrap_or(0);

        println!("录音端点 {n} 个，查找包含 '{target}' 的设备…");

        let mut found: Option<(IMMDevice, String)> = None;
        for i in 0..n {
            let Ok(d) = col.Item(i) else { continue };
            let name = d
                .OpenPropertyStore(windows::Win32::System::Com::STGM_READ)
                .and_then(|s| s.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .unwrap_or_default();
            if !target.is_empty() && name.contains(&target) {
                found = Some((d, name));
                break;
            }
        }

        let Some((dev, name)) = found else {
            println!("找不到 '{target}'");
            return;
        };
        println!("选中：{name}");

        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).unwrap();
        let mix = client.GetMixFormat().unwrap();
        let (rate, ch, bits, tag) = {
            let f = &*mix;
            (f.nSamplesPerSec, f.nChannels, f.wBitsPerSample, f.wFormatTag)
        };
        println!("混音格式：{rate}Hz {ch}ch {bits}bit tag={tag}");

        let hr = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, mix, None);
        println!("Initialize: {hr:?}");
        if hr.is_err() {
            return;
        }

        let bsize = client.GetBufferSize().unwrap_or(0);
        println!("GetBufferSize: {bsize} 帧");

        let cap: IAudioCaptureClient = client.GetService().unwrap();
        let hr = client.Start();
        println!("Start: {hr:?}");

        let start = Instant::now();
        let mut total_frames = 0u64;
        let mut packets = 0u64;
        let mut zero_polls = 0u64;
        let mut peak = 0.0f32;

        while start.elapsed() < Duration::from_secs(6) {
            match cap.GetNextPacketSize() {
                Ok(0) => {
                    zero_polls += 1;
                    std::thread::sleep(Duration::from_millis(2));
                }
                Ok(_) => {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if cap
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                        .is_ok()
                    {
                        packets += 1;
                        total_frames += frames as u64;
                        if frames > 0 && !data.is_null() {
                            // 检查是否有非零数据
                            let cnt = frames as usize * ch as usize;
                            if tag == 3 && bits == 32 {
                                let s = std::slice::from_raw_parts(data as *const f32, cnt);
                                for &v in s {
                                    if v.abs() > peak {
                                        peak = v.abs();
                                    }
                                }
                            }
                        }
                        let _ = cap.ReleaseBuffer(frames);
                    }
                }
                Err(e) => {
                    println!("GetNextPacketSize 错误：{e:?}");
                    break;
                }
            }
        }

        let _ = client.Stop();
        println!();
        println!("=== 结果 ===");
        println!("包数        : {packets}");
        println!("总帧数      : {total_frames}");
        println!("空轮询次数  : {zero_polls}");
        println!("峰值        : {peak:.6}");
        if total_frames == 0 {
            println!();
            println!("⚠️ 完全没收到数据。可能原因：");
            println!("   1. 该端点当前无音源（对 CABLE Output 需要往 CABLE Input 播放）");
            println!("   2. 端点被独占/被其他进程占用");
        }

        let _ = CoTaskMemFree(None);
    }
}
