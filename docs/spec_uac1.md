# UAC1 设备模拟规格（M1）

> 来源：Virtual Cables 0.5.13（BSD-2）`internal/uac1/` 逐行分析 + 本机实测
> 本文件是 `crates/submixr-virt/src/uac1/` 的实现契约。
> **这是最容易出错的部分** —— 描述符错一个字节，Windows 就认不出设备。

## 1. 设备描述符（18 字节，全小端）

```
偏移  值      含义
0     18      bLength
1     0x01    bDescriptorType = DEVICE
2-3   0x0110  bcdUSB = USB 1.1（全速，不需要 BOS/qualifier）
4     0x00    bDeviceClass       = 每接口定义
5     0x00    bDeviceSubClass
6     0x00    bDeviceProtocol
7     64      bMaxPacketSize0    = 64
8-9   0xFFFF  idVendor           = 实验性本地 VID
10-11 0xCA00+线缆号  idProduct
12-13 0x0001  bcdDevice
14    1       iManufacturer
15    2       iProduct
16    3       iSerialNumber
17    1       bNumConfigurations
```

## 2. 配置描述符（动态长度，全小端）

### 2.1 整体结构

```
配置头 (9) [wTotalLength 最后回填]
├─ AudioControl 接口 (9)  bInterfaceNumber=0
│  ├─ AC Header (10)                 bInCollection=1, [interface 1,2]
│  ├─ Input Terminal   (12) ID=1     播放路径：USB流 → ...
│  ├─ Feature Unit     (10) ID=2     src=1
│  └─ Output Terminal  (9)  ID=3     src=3, 指向 Spealer
├─ AudioControl 接口（录音路径，同接口号 0）
│  ├─ Input Terminal   (12) ID=4     录音路径：MIC → ...
│  ├─ Feature Unit     (10) ID=5     src=4
│  └─ Output Terminal  (9)  ID=6     src=1, 指向 USB流
├─ AS 接口 1 alt0 (9)   零带宽
├─ AS 接口 1 alt1 (9)   bNumEndpoints=1
│  ├─ AS General (7)
│  ├─ Type I 格式 (11)   2ch / 16bit / 48kHz(0x00BB80)
│  ├─ 端点描述符 (9)     bEndpointAddress=0x01, OUT, ISO, 192 字节/ms
│  └─ CS 端点 (7)
└─ AS 接口 2 alt0 (9)   零带宽
   AS 接口 2 alt1 (9)   bNumEndpoints=1
   ├─ AS General (7)
   ├─ Type I 格式 (11)
   ├─ 端点描述符 (9)     bEndpointAddress=0x82, IN, ISO, 192 字节/ms
   └─ CS 端点 (7)
```

### 2.2 关键字节（照抄，别自己推算）

**配置头**：
```
09 02 <wTotal> <wTotal>>8 03 01 00 0x80 50
                            ↑  ↑  ↑  ↑    ↑
                    bNumInterfaces=3  bmAttr=0x80(总线供电) MaxPower=50(100mA)
```

**AudioControl 接口**：
```
09 04 00 00 00 01 01 00 00
                        ↑  ↑
              bInterfaceClass=01(Audio) bInterfaceSubClass=01(AudioControl)
```

**AC Header**（bInCollection=2，引用的接口是 1 和 2）：
```
0A 24 01 00 01 48 00 02 01 02
      ↑     ↑  ↑  ↑  ↑  ↑  └ 接口2
      │     │  │  │  │  └ bInCollection=2
      │     │  │  │  └ baInterfaceNr[0]=1
      │     │  │  └ wTotalLength=0x0048 (72)
      │     │  └ bcdADC=0x0100
      │     └ bDescriptorSubtype=1 (HEADER)
      └ CS_INTERFACE=0x24
```

**播放路径三个实体**（ID 1 / 2 / 3）：
```
Input Terminal  (12B): 0C 24 02 01 01 01 00 02 03 00 00 00
Feature Unit     (10B): 0A 24 06 02 01 01 03 00 00 00
Output Terminal   (9B): 09 24 03 03 01 03 00 02 00
```

**录音路径三个实体**（ID 4 / 5 / 6）：
```
Input Terminal  (12B): 0C 24 02 04 01 02 00 02 03 00 00 00
Feature Unit     (10B): 0A 24 06 05 04 01 03 00 00 00
Output Terminal   (9B): 09 24 03 06 01 01 00 05 00
```

**AS 接口 1（播放）alt1 + 端点**：
```
09 04 01 01 01 01 02 00 00            // alt1, 1 endpoint
07 24 01 01 01 01 00                  // AS General
0B 24 02 01 02 02 10 01 80 BB 00      // Type I: 2ch 16bit 0xBB80=48000
09 05 01 09 C0 00 01 00 00            // EP 0x01 OUT ISO, wMaxPacketSize=0x00C0=192
07 25 01 00 00 00 00                  // CS Endpoint (SAMPLING_FREQ_CONTROL)
```

**AS 接口 2（录音）alt1 + 端点**：
```
09 04 02 01 01 01 02 00 00
07 24 01 06 01 01 00
0B 24 02 01 02 02 10 01 80 BB 00
09 05 82 0D C0 00 01 00 00            // EP 0x82 IN ISO, bmAttributes=0x0D
07 25 01 00 00 00 00
```

### 2.3 为什么 `wMaxPacketSize = 192`

```
48000 Hz × 2 声道 × 2 字节/样本 ÷ 1000 ms = 192 字节/ms
```

USB 全速等时端点每毫秒一帧，所以每帧 192 字节正好。

## 3. 字符串描述符

```
索引 0: 04 03 09 04                       // LANGID = en-US (0x0409)
索引 1: "Submixr"                          // 厂商
索引 2: "Virtual Cable NN"                 // 产品
索引 3: "SUBMIXR-NNN"                      // 序列号
```

格式：`[u8 len][0x03][UTF-16LE 每字符 2 字节]`，len = 2 + 字符数×2。

## 4. 控制请求处理

### 4.1 标准请求（`bmRequestType & 0x60 == 0`）

| bRequest | 名称 | 行为 |
|---|---|---|
| `0x06` | GET_DESCRIPTOR | `wValue` 高字节=类型，低字节=索引。支持 `0x01` 设备 / `0x02` 配置 / `0x03` 字符串。**找不到返回 STALL(-32)** |
| `0x05` | SET_ADDRESS | 无操作，返回 0 |
| `0x09` | SET_CONFIGURATION | 只接受 0 或 1；接受时**重置所有接口为 alt 0** + 清空缓冲 |
| `0x08` | GET_CONFIGURATION | 返回 1 字节当前配置 |
| `0x0B` | SET_INTERFACE | 校验：配置必须是 1，接口 ≤2，alt ≤1，接口 0 只能 alt 0。接受时若 `alt==0 && 接口∈{1,2}` 则清空缓冲 |
| `0x0A` | GET_INTERFACE | 返回 1 字节当前 alt |
| `0x00` | GET_STATUS | 返回 `[0, 0]` |
| `0x0C` | SYNCH_FRAME | 返回 `[0, 0]`（全速 1 帧/ms，稳定 0 即可） |
| `0x01/0x03` | CLEAR/SET_FEATURE | 返回 0 |

数据长度必须按 `wLength` 截断。

### 4.2 UAC1 端点采样率请求

条件：`recipient == 0x02`（endpoint）且 `selector == 0x01`（SAMPLING_FREQ_CONTROL）
且 `wIndex ∈ {0x01, 0x82}`。

数据是 **3 字节小端 24-bit 整数**。

| bRequest | 行为 |
|---|---|
| `0x01` SET_CUR | 解析 3 字节；**只接受 48000**，否则 STALL |
| `0x81` GET_CUR | 返回当前采样率 |
| `0x82` GET_MIN | 返回 48000 |
| `0x83` GET_MAX | 返回 48000 |
| `0x84` GET_RES | 返回 1 |

### 4.3 Feature Unit 静音/音量

条件：`recipient == 0x01`（interface）且 `wIndex` 低字节 == 0
（即接口 0）且实体 ID（`wIndex` 高字节）∈ {2, 5}。

`control_selector = wValue 高字节`：

| selector | 名称 | 数据 |
|---|---|---|
| `0x01` | MUTE | 1 字节；SET_CUR 存起来，GET_CUR 返回 |
| `0x02` | VOLUME | **2 字节有符号小端，单位 1/256 dB**；范围 -60dB..0dB，步进 1dB |

## 5. 设备状态机

```rust
struct Device {
    number: usize,              // 1..=30
    bus_id: String,             // "1-N"
    descriptors: Descriptors,
    ring: AudioRing,            // 环形缓冲

    configuration: u8,          // 0 或 1
    alt_setting: [u8; 3],       // 接口 0/1/2 的当前 alt
    sample_rate: u32,           // 48000
    mute: bool,
    volume_q8: i16,             // 1/256 dB
}
```

**播放激活条件**：`configuration == 1 && alt_setting[1] == 1`
**录音激活条件**：`configuration == 1 && alt_setting[2] == 1`

未激活时：
- 播放：**接受并丢弃**（不能报错，见 USB/IP 规格 §5 铁律 1）
- 录音：填充**数字静音**（全 0），返回成功

## 6. 测试要求（`cargo test` 必须覆盖）

| 测试 | 内容 |
|---|---|
| `device_descriptor_len` | 恰好 18 字节，`bLength==18` |
| `device_descriptor_fields` | VID=0xFFFF, PID=0xCA00+n, bcdUSB=0x0110 |
| `config_total_length` | `wTotalLength` 回填后等于实际长度 |
| `config_walk` | 遍历每个描述符，`bLength >= 2` 且不越界 |
| `config_has_two_as` | 有两个 AudioStreaming 接口 |
| `endpoint_packet_size` | 0xC0 == 192 |
| `format_rate_bytes` | 0x80 0xBB 0x00 == 48000 |
| `string_descriptor_utf16` | 长度与 UTF-16LE 编码正确 |
| `control_get_descriptor` | 设备/配置/字符串都能取到 |
| `control_set_configuration` | 设置后 alt 全归 0 |
| `control_set_interface` | 非法组合返回 -32 |
| `control_sampling_rate` | SET 48000 成功，44100 STALL |
| `control_mute_volume` | 读写往返 |
| `playback_inactive_discard` | 未激活时写入不报错 |
| `capture_inactive_silence` | 未激活时读出全 0 |
