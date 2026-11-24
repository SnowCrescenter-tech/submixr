use super::builder::string_descriptor;
use super::*;

/// 随便挑一条线缆，覆盖到所有描述符构造分支。
fn sample() -> Descriptors {
    Descriptors::new(1).expect("线缆 1 的描述符应当构造成功")
}

#[test]
fn device_descriptor_len() {
    let d = sample();
    assert_eq!(d.device().len(), 18, "设备描述符必须恰好 18 字节");
    assert_eq!(d.device()[0], 18, "bLength 必须为 18");
    assert_eq!(d.device()[1], DESC_DEVICE);
}

#[test]
fn device_descriptor_fields() {
    let d = sample();
    let b = d.device();

    assert_eq!(
        u16::from_le_bytes([b[2], b[3]]),
        BCD_USB,
        "bcdUSB 必须为 0x0110（USB 1.1 全速）"
    );
    assert_eq!(b[4], 0x00, "bDeviceClass 在接口上定义");
    assert_eq!(b[7], 64, "bMaxPacketSize0 必须为 64");
    assert_eq!(
        u16::from_le_bytes([b[8], b[9]]),
        0xFFFF,
        "idVendor 必须为 0xFFFF"
    );
    assert_eq!(
        u16::from_le_bytes([b[10], b[11]]),
        0xCA00 + 1,
        "idProduct 必须为 0xCA00 + 线缆号"
    );
    assert_eq!(u16::from_le_bytes([b[12], b[13]]), 0x0001, "bcdDevice");
    assert_eq!(b[14], 1, "iManufacturer");
    assert_eq!(b[15], 2, "iProduct");
    assert_eq!(b[16], 3, "iSerialNumber");
    assert_eq!(b[17], 1, "bNumConfigurations");
}

#[test]
fn product_id_tracks_cable_number() {
    for n in [1usize, 2, 17, 30] {
        let d = Descriptors::new(n).unwrap();
        assert_eq!(d.product_id(), 0xCA00 + n as u16);
    }
}

#[test]
fn cable_number_range_enforced() {
    assert!(Descriptors::new(0).is_err(), "线缆号 0 非法");
    assert!(Descriptors::new(31).is_err(), "线缆号超过上限应报错");
    assert!(Descriptors::new(1).is_ok());
    assert!(Descriptors::new(super::super::MAX_CABLE_NUMBER).is_ok());
}

#[test]
fn config_total_length() {
    let d = sample();
    let cfg = d.config();
    let declared = u16::from_le_bytes([cfg[2], cfg[3]]) as usize;
    assert_eq!(
        declared,
        cfg.len(),
        "wTotalLength 必须等于实际长度（declared={declared}, actual={}）",
        cfg.len()
    );
}

#[test]
fn config_walk() {
    let d = sample();
    let cfg = d.config();
    let mut pos = 0usize;
    let mut count = 0usize;
    while pos < cfg.len() {
        let len = cfg[pos] as usize;
        assert!(len >= 2, "偏移 {pos} 处 bLength={len} 非法");
        assert!(
            pos + len <= cfg.len(),
            "偏移 {pos} 处 bLength={len} 越界（总长 {}）",
            cfg.len()
        );
        pos += len;
        count += 1;
    }
    assert_eq!(pos, cfg.len(), "描述符遍历未恰好走到末尾");
    // 配置头1 + AC接口1 + AC类特定(Header+6实体)=7 + 2*(AS alt0 + AS alt1 + 4个类特定)=12 -> 21
    assert_eq!(count, 21, "描述符个数应为 21");
}

#[test]
fn config_layout_matches_spec() {
    let d = sample();
    let cfg = d.config();

    assert_eq!(
        &cfg[..9],
        &[9, 0x02, cfg[2], cfg[3], 3, 1, 0, 0x80, 50],
        "配置头字节不符合 spec §2.2"
    );
    assert_eq!(
        &cfg[9..18],
        &[9, 0x04, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00],
        "AudioControl 接口描述符不符合 spec"
    );
    assert_eq!(
        &cfg[18..28],
        &[10, 0x24, 0x01, 0x00, 0x01, 0x48, 0x00, 0x02, 0x01, 0x02],
        "AC Header 不符合 spec §2.2（wTotalLength 必须为 0x0048=72）"
    );

    // 播放路径三实体（ID 1/2/3）
    assert_eq!(
        &cfg[28..40],
        &[12, 0x24, 0x02, 1, 0x01, 0x01, 0x00, 2, 0x03, 0x00, 0x00, 0x00],
        "播放 Input Terminal(1) 不符合 spec"
    );
    assert_eq!(
        &cfg[40..50],
        &[10, 0x24, 0x06, 2, 1, 1, 0x03, 0x00, 0x00, 0x00],
        "播放 Feature Unit(2) 不符合 spec"
    );
    assert_eq!(
        &cfg[50..59],
        &[9, 0x24, 0x03, 3, 0x01, 0x03, 0x00, 2, 0x00],
        "播放 Output Terminal(3) 不符合 spec"
    );

    // 录音路径三实体（ID 4/5/6）
    assert_eq!(
        &cfg[59..71],
        &[12, 0x24, 0x02, 4, 0x01, 0x02, 0x00, 2, 0x03, 0x00, 0x00, 0x00],
        "录音 Input Terminal(4) 不符合 spec"
    );
    assert_eq!(
        &cfg[71..81],
        &[10, 0x24, 0x06, 5, 4, 1, 0x03, 0x00, 0x00, 0x00],
        "录音 Feature Unit(5) 不符合 spec"
    );
    assert_eq!(
        &cfg[81..90],
        &[9, 0x24, 0x03, 6, 0x01, 0x01, 0x00, 5, 0x00],
        "录音 Output Terminal(6) 不符合 spec"
    );

    // AS1 alt0 / alt1 与类特定描述符
    assert_eq!(
        &cfg[90..99],
        &[9, 0x04, 0x01, 0x00, 0x00, 0x01, 0x02, 0x00, 0x00],
        "AS1 alt0 不符合 spec"
    );
    assert_eq!(
        &cfg[99..108],
        &[9, 0x04, 0x01, 0x01, 0x01, 0x01, 0x02, 0x00, 0x00],
        "AS1 alt1 不符合 spec"
    );
    assert_eq!(
        &cfg[108..115],
        &[7, 0x24, 0x01, 0x01, 0x01, 0x01, 0x00],
        "AS1 General 不符合 spec"
    );
    assert_eq!(
        &cfg[115..126],
        &[11, 0x24, 0x02, 0x01, 2, 2, 16, 1, 0x80, 0xBB, 0x00],
        "播放 Type I 格式描述符不符合 spec §2.2"
    );
    assert_eq!(
        &cfg[126..135],
        &[9, 0x05, 0x01, 0x09, 0xC0, 0x00, 0x01, 0x00, 0x00],
        "播放端点描述符不符合 spec（EP 0x01 OUT, 0x09, 192）"
    );
    assert_eq!(
        &cfg[135..142],
        &[7, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00],
        "播放 CS Endpoint 不符合 spec"
    );

    // AS2 alt0 / alt1 与类特定描述符
    assert_eq!(
        &cfg[142..151],
        &[9, 0x04, 0x02, 0x00, 0x00, 0x01, 0x02, 0x00, 0x00],
        "AS2 alt0 不符合 spec"
    );
    assert_eq!(
        &cfg[151..160],
        &[9, 0x04, 0x02, 0x01, 0x01, 0x01, 0x02, 0x00, 0x00],
        "AS2 alt1 不符合 spec"
    );
    assert_eq!(
        &cfg[160..167],
        &[7, 0x24, 0x01, 0x06, 0x01, 0x01, 0x00],
        "AS2 General 应符合 bTerminalLink=6"
    );
    assert_eq!(
        &cfg[167..178],
        &[11, 0x24, 0x02, 0x01, 2, 2, 16, 1, 0x80, 0xBB, 0x00],
        "录音 Type I 格式描述符不符合 spec"
    );
    assert_eq!(
        &cfg[178..187],
        &[9, 0x05, 0x82, 0x0D, 0xC0, 0x00, 0x01, 0x00, 0x00],
        "录音端点描述符不符合 spec（EP 0x82 IN, 0x0D, 192）"
    );
    assert_eq!(
        &cfg[187..194],
        &[7, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00],
        "录音 CS Endpoint 不符合 spec"
    );

    assert_eq!(cfg.len(), 194, "配置描述符总长应为 194 字节");
}

#[test]
fn config_has_two_as() {
    let d = sample();
    let cfg = d.config();

    let mut as_interfaces = Vec::new();
    let mut pos = 0usize;
    while pos < cfg.len() {
        let len = cfg[pos] as usize;
        if cfg[pos + 1] == DESC_INTERFACE && cfg[pos + 5] == 0x01 && cfg[pos + 6] == 0x02 {
            as_interfaces.push(cfg[pos + 2]);
        }
        pos += len;
    }

    assert_eq!(
        as_interfaces,
        vec![1, 1, 2, 2],
        "应当有 2 个 AS 接口，每个含 alt0/alt1：接口 1 与接口 2"
    );

    if let [_, _, a, _, b, _] = as_interfaces[..] {
        assert_ne!(a, b, "两个 AS 接口编号必须不同");
    }
}

#[test]
fn endpoint_packet_size() {
    assert_eq!(
        (SAMPLE_RATE_48K as usize / 1000) * CHANNELS as usize * 2,
        PACKET_SIZE as usize,
        "48000 Hz x 2ch x 2byte / 1000ms 必须等于 192"
    );
    assert_eq!(PACKET_SIZE, 192);
    assert_eq!(PACKET_SIZE, 0x00C0);

    let d = sample();
    let cfg = d.config();

    assert_eq!(cfg[126 + 4], 0xC0, "播放端点 wMaxPacketSize 低字节");
    assert_eq!(cfg[126 + 5], 0x00, "播放端点 wMaxPacketSize 高字节");
    assert_eq!(
        u16::from_le_bytes([cfg[126 + 4], cfg[126 + 5]]),
        192,
        "播放端点每帧必须 192 字节"
    );

    assert_eq!(cfg[178 + 4], 0xC0, "录音端点 wMaxPacketSize 低字节");
    assert_eq!(cfg[178 + 5], 0x00, "录音端点 wMaxPacketSize 高字节");
    assert_eq!(
        u16::from_le_bytes([cfg[178 + 4], cfg[178 + 5]]),
        192,
        "录音端点每帧必须 192 字节"
    );
}

#[test]
fn format_rate_bytes() {
    let d = sample();
    let cfg = d.config();

    let play_rate = &cfg[115 + 8..115 + 11];
    assert_eq!(play_rate, &[0x80, 0xBB, 0x00], "播放采样率字节必须为 80 BB 00");
    let rate = play_rate[0] as u32 | (play_rate[1] as u32) << 8 | (play_rate[2] as u32) << 16;
    assert_eq!(rate, 48_000, "3 字节小端 24-bit 必须解出 48000");
    assert_eq!(rate, 0x00BB80);

    let cap_rate = &cfg[167 + 8..167 + 11];
    assert_eq!(cap_rate, &[0x80, 0xBB, 0x00], "录音采样率字节必须为 80 BB 00");
    let rate = cap_rate[0] as u32 | (cap_rate[1] as u32) << 8 | (cap_rate[2] as u32) << 16;
    assert_eq!(rate, 48_000);
}

#[test]
fn string_descriptor_utf16() {
    let d = sample();

    let lang = d.string(0).expect("语言描述符必须存在");
    assert_eq!(lang, &[4, 0x03, 0x09, 0x04], "LANGID 必须为 en-US 0x0409");

    let vendor = d.string(1).unwrap();
    assert_eq!(vendor[0] as usize, vendor.len(), "bLength 必须等于实际长度");
    assert_eq!(vendor[1], DESC_STRING);
    assert_eq!(vendor.len(), 2 + crate::branding::MANUFACTURER.len() * 2);
    assert_eq!(&vendor[2..4], &[0x53, 0x00]);

    let product = d.string(2).unwrap();
    assert_eq!(product.len(), 2 + d.product().len() * 2);
    assert_eq!(product[0] as usize, product.len());
    assert_eq!(d.product(), crate::branding::product_name(1));
    assert!(
        d.product().starts_with(crate::branding::DEVICE_PREFIX),
        "产品名必须以统一前缀开头，否则设备过滤会失效：{}",
        d.product()
    );

    let serial = d.string(3).unwrap();
    assert_eq!(serial.len(), 2 + d.serial().len() * 2);
    assert_eq!(serial[0] as usize, serial.len());
    assert_eq!(d.serial(), crate::branding::serial_number(1));

    let decode = |b: &[u8]| -> String {
        let units: Vec<u16> = b[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).expect("必须是合法 UTF-16")
    };
    assert_eq!(decode(vendor), crate::branding::MANUFACTURER);
    assert_eq!(decode(product), crate::branding::product_name(1));
    assert_eq!(decode(serial), crate::branding::serial_number(1));

    assert!(d.string(4).is_none());
}

#[test]
fn string_descriptor_truncates_long_input() {
    let long = "x".repeat(200);
    let b = string_descriptor(&long);
    assert!(b[0] as usize <= u8::MAX as usize);
    assert_eq!(b[0] as usize, b.len(), "截断后长度前缀仍须自洽");
    assert_eq!((b.len() - 2) % 2, 0, "必须保持完整 UTF-16 码元");
}

#[test]
fn string_descriptor_handles_non_bmp() {
    // 非 BMP 字符（U+1F3B5 音符）编码为 UTF-16 代理对，占 2 个码元
    let b = string_descriptor("\u{1F3B5}");
    assert_eq!(b.len(), 2 + 4, "代理对占 2 个 UTF-16 码元");
    let units: Vec<u16> = b[2..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    assert_eq!(String::from_utf16(&units).unwrap(), "\u{1F3B5}");
}

#[test]
fn get_descriptor_dispatch() {
    let d = sample();

    assert_eq!(d.get_descriptor(DESC_DEVICE, 0).unwrap(), d.device());
    assert_eq!(d.get_descriptor(DESC_CONFIGURATION, 0).unwrap(), d.config());
    assert_eq!(d.get_descriptor(DESC_STRING, 1).unwrap(), d.string(1).unwrap());

    assert!(d.get_descriptor(DESC_DEVICE, 1).is_none());
    assert!(d.get_descriptor(DESC_CONFIGURATION, 1).is_none());
    assert!(d.get_descriptor(DESC_STRING, 9).is_none());
    assert!(d.get_descriptor(0x06, 0).is_none(), "全速设备没有 device_qualifier");
    assert!(d.get_descriptor(0x0F, 0).is_none(), "USB 1.1 没有 BOS");
}

#[test]
fn validate_accepts_good_descriptors() {
    for n in 1..=super::super::MAX_CABLE_NUMBER {
        Descriptors::new(n)
            .unwrap_or_else(|e| panic!("线缆 {n} 描述符构造/校验失败：{e}"))
            .validate()
            .unwrap();
    }
}

#[test]
fn validate_rejects_bad_total_length() {
    let mut d = sample();
    let wrong = (d.config.len() as u16) + 1;
    d.config[2] = (wrong & 0xFF) as u8;
    d.config[3] = (wrong >> 8) as u8;
    assert!(matches!(
        d.validate(),
        Err(Uac1Error::TotalLengthMismatch { .. })
    ));
}

#[test]
fn validate_rejects_overrun_descriptor() {
    let mut d = sample();
    let last = d.config.len() - 7;
    d.config[last] = 200;
    assert!(matches!(d.validate(), Err(Uac1Error::BadDescriptorAt(_))));
}
