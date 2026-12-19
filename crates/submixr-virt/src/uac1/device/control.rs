//! UAC1 控制传输分发与状态重置实现。

use super::super::descriptors::{
    self, EP_CAPTURE_IN, EP_PLAYBACK_OUT, INTERFACE_AUDIO_CONTROL, INTERFACE_STREAMING_PLAYBACK,
    SAMPLE_RATE_48K,
};
use super::setup::{
    ok, rate_bytes, stall, AUDIO_GET_CUR, AUDIO_GET_MAX, AUDIO_GET_MIN, AUDIO_GET_RES,
    AUDIO_SET_CUR, FRAME_BYTES, RECIPIENT_ENDPOINT, RECIPIENT_INTERFACE, REQUEST_CLEAR_FEATURE,
    REQUEST_GET_CONFIGURATION, REQUEST_GET_DESCRIPTOR, REQUEST_GET_INTERFACE, REQUEST_GET_STATUS,
    REQUEST_SET_ADDRESS, REQUEST_SET_CONFIGURATION, REQUEST_SET_DESCRIPTOR, REQUEST_SET_FEATURE,
    REQUEST_SET_INTERFACE, REQUEST_SYNCH_FRAME, SELECTOR_MUTE, SELECTOR_SAMPLING_FREQ,
    SELECTOR_VOLUME, VOLUME_MAX_Q8, VOLUME_MIN_Q8, VOLUME_STEP_Q8,
};
use super::{Device, SetupPacket};

impl Device {
    /// 处理一次控制传输，返回 `(数据阶段数据, 状态码)`。
    ///
    /// * 状态码 `0` 表示成功，数据已按 `wLength` 截断。
    /// * 状态码 [`super::super::Uac1Error::STALL`]（-32 / EPIPE）表示 STALL 握手。
    ///
    /// `out` 是主机发来的数据阶段内容（仅 OUT 类请求有意义）。
    pub fn handle_control(&mut self, setup: SetupPacket, out: &[u8]) -> (Vec<u8>, i32) {
        if setup.is_standard() {
            return self.handle_standard(setup);
        }

        let recipient = setup.recipient();
        let selector = setup.value_high();
        let direction = self.descriptors.direction;

        // UAC1 端点采样率控制（EP 0x01 播放 OUT / 0x82 录音 IN）
        if recipient == RECIPIENT_ENDPOINT
            && selector == SELECTOR_SAMPLING_FREQ
            && ((direction.playback() && setup.index == EP_PLAYBACK_OUT as u16)
                || (direction.capture() && setup.index == EP_CAPTURE_IN as u16))
        {
            return self.handle_sampling_rate(setup, out);
        }

        // UAC1 Feature Unit 静音/音量（AudioControl 接口上的实体 2 与实体 5）
        if recipient == RECIPIENT_INTERFACE
            && setup.index_low() == INTERFACE_AUDIO_CONTROL
            && ((direction.playback()
                && setup.index_high() == descriptors::ENTITY_PLAYBACK_FEATURE_UNIT)
                || (direction.capture()
                    && setup.index_high() == descriptors::ENTITY_CAPTURE_FEATURE_UNIT))
        {
            return self.handle_feature_unit(setup, out);
        }

        stall()
    }

    /// 标准请求分发。
    fn handle_standard(&mut self, setup: SetupPacket) -> (Vec<u8>, i32) {
        match setup.request {
            REQUEST_GET_DESCRIPTOR => {
                let typ = setup.value_high();
                let index = setup.value_low();
                match self.descriptors.get_descriptor(typ, index) {
                    Some(d) => {
                        let n = (setup.length as usize).min(d.len());
                        (d[..n].to_vec(), 0)
                    }
                    // 全速设备对 DEVICE_QUALIFIER(0x06)/BOS(0x0F) 应答 STALL
                    None => stall(),
                }
            }

            // 设备地址由 USB/IP 层维护，直接确认
            REQUEST_SET_ADDRESS => ok(),

            REQUEST_SET_CONFIGURATION => {
                if setup.value > 1 {
                    return stall();
                }
                self.set_configured(setup.value == 1);
                ok()
            }

            REQUEST_GET_CONFIGURATION => {
                let current = self.configuration;
                self.fill_with(setup, 1, |_, buf| buf[0] = current)
            }

            REQUEST_SET_INTERFACE => {
                let interface = setup.index_low();
                let alt = setup.value_low();
                let direction = self.descriptors.direction;

                if self.configuration != 1
                    || setup.value > 1
                    || interface >= direction.interface_count()
                    || (interface == INTERFACE_AUDIO_CONTROL && alt != 0)
                {
                    return stall();
                }

                self.alt_setting[interface as usize] = alt;
                // 切回零带宽时仅清空对应方向缓冲，避免开关虚拟麦克风影响正在运行的播放流
                if direction.capture() && interface == direction.capture_interface() {
                    if alt == 0 {
                        self.reset_capture_state();
                    } else {
                        // 录音线程按设备锁、条件变量锁顺序等待，激活信号与入睡操作互斥。
                        let _guard = self.capture_wake.0.lock().unwrap_or_else(|p| p.into_inner());
                        self.capture_wake.1.notify_all();
                    }
                } else if interface == INTERFACE_STREAMING_PLAYBACK && alt == 0 {
                    self.reset_playback_state();
                }
                ok()
            }

            REQUEST_GET_INTERFACE => {
                let interface = setup.index_low();
                let Some(alt) = self.alt_setting(interface) else {
                    return stall();
                };
                self.fill_with(setup, 1, move |_, buf| buf[0] = alt)
            }

            // 不自供电、端点未 halt；SYNCH_FRAME 稳定返回 0 帧号以免主机反复重试
            REQUEST_GET_STATUS | REQUEST_SYNCH_FRAME => {
                self.fill_with(setup, 2, |_, buf| buf.fill(0))
            }

            REQUEST_CLEAR_FEATURE | REQUEST_SET_FEATURE => ok(),

            REQUEST_SET_DESCRIPTOR => stall(),

            _ => stall(),
        }
    }

    /// UAC1 端点采样率控制（数据为 3 字节小端 24-bit 整数）。
    fn handle_sampling_rate(&mut self, setup: SetupPacket, out: &[u8]) -> (Vec<u8>, i32) {
        match setup.request {
            AUDIO_SET_CUR => {
                if out.len() < 3 {
                    return stall();
                }
                let rate = u32::from(out[0]) | (u32::from(out[1]) << 8) | (u32::from(out[2]) << 16);
                if rate != SAMPLE_RATE_48K {
                    // 描述符仅声明 48000 Hz 单一离散速率，其他速率必须 STALL
                    return stall();
                }
                self.sample_rate = SAMPLE_RATE_48K;
                ok()
            }
            AUDIO_GET_CUR => {
                let rate = self.sample_rate;
                self.fill_with(setup, 3, move |_, buf| {
                    buf.copy_from_slice(&rate_bytes(rate))
                })
            }
            AUDIO_GET_MIN | AUDIO_GET_MAX => self.fill_with(setup, 3, |_, buf| {
                buf.copy_from_slice(&rate_bytes(SAMPLE_RATE_48K))
            }),
            AUDIO_GET_RES => self.fill_with(setup, 3, |_, buf| buf.copy_from_slice(&rate_bytes(1))),
            _ => stall(),
        }
    }

    /// UAC1 Feature Unit 的静音 / 音量控制。
    fn handle_feature_unit(&mut self, setup: SetupPacket, out: &[u8]) -> (Vec<u8>, i32) {
        match setup.value_high() {
            SELECTOR_MUTE => match setup.request {
                AUDIO_SET_CUR => {
                    if let Some(&v) = out.first() {
                        self.mute = v != 0;
                    }
                    ok()
                }
                AUDIO_GET_CUR => {
                    let mute = self.mute;
                    self.fill_with(setup, 1, move |_, buf| buf[0] = u8::from(mute))
                }
                _ => stall(),
            },

            SELECTOR_VOLUME => match setup.request {
                AUDIO_SET_CUR => {
                    if out.len() >= 2 {
                        self.volume_q8 = i16::from_le_bytes([out[0], out[1]]);
                    }
                    ok()
                }
                AUDIO_GET_CUR => {
                    let v = self.volume_q8;
                    self.fill_with(setup, 2, move |_, buf| {
                        buf.copy_from_slice(&v.to_le_bytes())
                    })
                }
                AUDIO_GET_MIN => self.fill_with(setup, 2, |_, buf| {
                    buf.copy_from_slice(&VOLUME_MIN_Q8.to_le_bytes())
                }),
                AUDIO_GET_MAX => self.fill_with(setup, 2, |_, buf| {
                    buf.copy_from_slice(&VOLUME_MAX_Q8.to_le_bytes())
                }),
                AUDIO_GET_RES => self.fill_with(setup, 2, |_, buf| {
                    buf.copy_from_slice(&VOLUME_STEP_Q8.to_le_bytes())
                }),
                _ => stall(),
            },

            _ => stall(),
        }
    }

    /// 构造按 `wLength` 截断的应答数据，避免超过主机声明长度触发 babble。
    fn fill_with<F>(&mut self, setup: SetupPacket, want: usize, write_fn: F) -> (Vec<u8>, i32)
    where
        F: FnOnce(&mut Self, &mut [u8]),
    {
        let mut buf = vec![0u8; want];
        write_fn(self, &mut buf);
        let n = (setup.length as usize).min(want);
        buf.truncate(n);
        (buf, 0)
    }

    /// 仅清空播放环形缓冲。
    pub(super) fn reset_playback_state(&mut self) {
        self.playback_ring.reset();
    }

    /// 仅清空录音环形缓冲与帧对齐状态。
    pub(super) fn reset_capture_state(&mut self) {
        self.capture_ring.reset();
        self.capture_frame = [0u8; FRAME_BYTES];
        self.capture_carry = 0;
        self.capture_has_frame = false;
    }

    /// 重新配置和主机断开时都应关闭流接口，避免下一连接收到上一连接的残留音频。
    pub(crate) fn set_configured(&mut self, configured: bool) {
        self.configuration = u8::from(configured);
        self.alt_setting = [0; 3];
        self.reset_playback_state();
        self.reset_capture_state();
    }
}
