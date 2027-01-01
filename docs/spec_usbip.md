# USB/IP 服务端实现规格（M1）

> 来源：Virtual Cables 0.5.13（BSD-2）源码逐行分析 + 本机实测
> 本文件是 `crates/submixr-virt/src/usbip/` 的实现契约。

## 1. 协议常量（必须逐字节精确）

```
ProtocolVersion = 0x0111        // 1.1.1，usbip-win2 强制要求

// OP 层（管理通道，大端）
OpReqImport  = 0x8003
OpRepImport  = 0x0003
OpReqDevlist = 0x8005
OpRepDevlist = 0x0005

// CMD 层（传输通道，大端）
CmdSubmit = 0x00000001
CmdUnlink = 0x00000002
RetSubmit = 0x00000003
RetUnlink = 0x00000004

DirectionOut = 0
DirectionIn  = 1

SpeedFull = 2

// 关键：非等时 URB 用此值，绝不可当负数或错误
NoIsoPackets = 0xFFFFFFFF

// 状态码（Linux errno 负数）
StatusOK        = 0
StatusNoEntry   = -2     // ENOENT
StatusInvalid   = -22    // EINVAL
StatusPipe      = -32    // EPIPE / STALL
StatusConnReset = -104   // ECONNRESET，UNLINK 成功时也用它
```

## 2. 报文结构（全部大端）

### 2.1 OP 头（8 字节）

```rust
struct OpHeader { version: u16, code: u16, status: u32 }
```

### 2.2 BasicHeader（20 字节）

```rust
struct BasicHeader {
    command:   u32,
    sequence:  u32,
    devid:     u32,
    direction: u32,
    ep:        u32,
}
```

### 2.3 CMD_SUBMIT 主体（追加在 BasicHeader 后，**28 字节**）

> **勘误（2026-11-17，实现时发现）**：本节初版误写为 48 字节。48 是
> **含 20 字节 `BasicHeader` 的总长度**；`SubmitBody` 本身是 **28 字节**
> （5×u32 + 8 字节 setup）。依据：Go 参考实现 `readSubmitBody` 逐字段读的正是
> 5 个 u32 + 8 字节；`RET_SUBMIT` 头也印证同样的结论。
>
> 换算：`20 (BasicHeader) + 28 (SubmitBody) = 48` ← 这才是"头部总共 48 字节"。

```rust
struct SubmitBody {
    transfer_flags:    u32,   // 4
    transfer_len:      u32,   // 4
    start_frame:       u32,   // 4
    number_of_packets: u32,   // 4
    interval:          u32,   // 4
    setup:        [u8; 8],    // 8  ← 合计 28
}
```

若 `direction == OUT && transfer_len > 0`，后面紧跟 `transfer_len` 字节数据。
若有等时包（`number_of_packets` 既非 `NoIsoPackets` 也非 0），后跟
`number_of_packets × 16 字节`的 `UsbipIsoPacketDescriptor`：

```rust
struct UsbipIsoPacketDescriptor {
    offset:        u32,
    length:        u32,
    actual_length: u32,
    status:        i32,
}
```

### 2.4 RET_SUBMIT（必须精确）

顺序：`BasicHeader` + `status(i32)` + `actual_length(u32)` + `start_frame(u32)`
+ `number_of_packets(u32)` + `error_count(u32)` + `padding(u64=0)`
+ `数据` + `等时包描述符`

**铁律**：返回时 `BasicHeader { command: RetSubmit, sequence: 请求的 seq,
devid: 0, direction: 0, ep: 0 }` —— 后三个**必须为 0**。

若 `status != 0`：`actual_length` 强制为 0，数据为空。

### 2.5 RET_UNLINK（48 字节）

```
BasicHeader { command: RetUnlink, sequence, 其余 0 }
+ status(i32)
+ 24 字节 0
```

## 3. 服务端流程

### 3.1 监听与握手

```
listen(127.0.0.1:3240)
每连接一个线程：
  读 OpHeader（8B，大端）
  校验 version == 0x0111，否则断开
  match code:
    OpReqDevlist → 回 OpRepDevlist
    OpReqImport  → 读 32 字节 busid（\0 截断），查找设备
                  找到：回 OpRepImport(status=0) + USB 设备信息
                        → 进入 URB 循环
                  找不到：回 OpRepImport(status=1)，断开
    其他 → 记录日志后断开
```

### 3.2 DEVLIST 回复格式

```
OpHeader { version, code: OpRepDevlist, status: 0 }
u32: 设备数量
每设备:
  [u8; 256] path        // "/sys/devices/platform/submixr/<busid>"
  [u8; 32]  busid       // "1-1" … "1-30"
  u32 busnum            // 1
  u32 devnum            // 线缆序号
  u32 speed             // 2 (full)
  u16 idVendor
  u16 idProduct
  u16 bcdDevice
  u8  bDeviceClass
  u8  bDeviceSubClass
  u8  bDeviceProtocol
  u8  bConfigurationValue  // 1
  u8  bNumConfigurations
  u8  bNumInterfaces       // 3
  // 然后每个接口 4 字节：{ class, subclass, protocol, padding }
  接口 1: { 0x01, 0x01, 0x00, 0 }   // AudioControl
  接口 2: { 0x01, 0x02, 0x00, 0 }   // AudioStreaming 播放
  接口 3: { 0x01, 0x02, 0x00, 0 }   // AudioStreaming 录音
```

### 3.3 URB 循环

```
loop {
  读 BasicHeader(20B)
  match command:
    CmdSubmit:
      解析 SubmitBody + OUT 数据 + 等时包
      若 ep == 0 或非等时 → 同步处理（控制传输必须保序）
      否则 → 预留完成时刻 → 异步调度（当前实现已演进为单线程最小堆定时调度与录放分离）
    CmdUnlink:
      读 u32 target_seq + 24 字节保留
      cancel(target_seq)
      回 RET_UNLINK（找到用 StatusConnReset=-104，没找到用 0）
    其他 → 断开
}
```

### 3.4 等时完成时刻预留（关键，不要简化）

Windows 会一次性排队多个 10ms URB。如果每个线程各自 sleep 10ms，
它们会同时醒来一起回复 → **捕获速度比实时快 10 倍**。

正确做法：为每个端点维护一条"时间轴"，逐个累加：

```rust
fn reserve_iso_completion(&mut self, ep: u32, packets: u32, now: Instant) -> Instant {
    let mut dur = Duration::from_millis(packets as u64);
    if dur > Duration::from_millis(250) { dur = Duration::from_millis(250); }
    let base = self.iso_next.get(&ep).copied().unwrap_or(now).max(now);
    let deadline = base + dur;
    self.iso_next.insert(ep, deadline);
    deadline
}
```

## 4. 端点映射

| 端点 | 方向 | 用途 |
|---|---|---|
| `0x00` | 双向 | 控制传输（枚举、UAC1 类请求） |
| `0x01` | OUT | 播放：主机 → 设备（写入环形缓冲） |
| `0x82` | IN | 录音：设备 → 主机（从环形缓冲读） |

## 5. 错误处理铁律

1. **首包早到不能拆连接**：Windows 可能在 `SET_INTERFACE` 前后立刻发第一个
   等时包。此时接口还没激活，**接受并丢弃**，不要返回错误。
2. **控制传输串行**：`ep == 0` 必须同步处理，否则枚举会随机失败。
3. **等时包状态**：成功时逐包 `status=0`、`actual_length` 按余量分配；
   失败时全部 `actual_length=0`、`status=错误码`。
4. **传输长度上限** 16 MB，超出视为协议错误断开。

## 6. 测试要求（`cargo test` 必须覆盖）

| 测试 | 内容 |
|---|---|
| `op_header_roundtrip` | 8 字节编解码 |
| `submit_body_parse` | 28 字节解析（不含 BasicHeader），含 `NoIsoPackets` |
| `ret_submit_layout` | 回复头部精确 48 字节（BasicHeader 20 + 6 个字段 28） |
| `ret_submit_zero_ids` | 回复的 devid/direction/ep 必须为 0 |
| `iso_packets_parse` | 16 字节 × N |
| `devlist_format` | 完整字节数：8 + 4 + N×(256+32+…+12) |
| `reserve_iso_timeline` | 连续预留 3 次，间隔各 10ms |
| `unlink_reply` | 48 字节，成功时 status=-104 |
| `integration_devlist` | 起服务端，真实 TCP 连接，解析回包 |
| `integration_import` | attach 握手全流程 |
