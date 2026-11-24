# 内嵌驱动文件清单（审计用）

本文件由 `stage-driver.ps1` 自动生成，记录随 Subsmixture 安装包分发的驱动文件。

## 许可

全部文件来自 **usbip-win2** 项目，采用 **BSD-2-Clause** 许可：

```
Copyright (c) 2022-2026 Vadym Hrynchyshyn <vadimgrn@gmail.com>
```

BSD-2-Clause 要求再分发时保留上述版权声明（安装器许可页已显示）。

## 文件清单

| 文件 | 字节 | SHA256 | 说明 |
|---|---|---|---|
| `usbip2_ude.sys` | 157200 | `ABD4FC43DCE40E027E4ACC884CBFE92433E026206F6565C5EE5284A39441169A` | UDE 设备仿真驱动（微软 WHQL 签名） |
| `usbip2_ude.inf` | 2964 | `1AE9E8DC497929DE1A6BE1291AE1DCA6A19E7FD6C0351E8C266F65DD91F15073` | 驱动安装信息 |
| `usbip2_ude.cat` | 11404 | `84DD6CC5985857ADF1514A9EE202210FF3EE1384C9BE40FD49D6810E23E25F3A` | 驱动目录签名（Catalog） |
| `usbip2_filter.sys` | 61928 | `B93A5FC3C23D56F9B49634742374E32F269E53F764CAA2D5FCB43E3259F7ECED` | USB 过滤器驱动（微软 WHQL 签名） |
| `usbip2_filter.inf` | 2051 | `B7FE01B04793D2F83CF3407601F2C835F1A10C2618E32A52C8FDEF1DA6B79BFF` | 驱动安装信息 |
| `usbip2_filter.cat` | 11425 | `F259D60BDB5AD9D7A976418BFC9156B788DFCEC9B67C8D05D036EB03FB18FFE1` | 驱动目录签名（Catalog） |
| `usbip.exe` | 1399544 | `817DA219FA153B4B37C3BC1AA8FCC63F33E046188C57CC3DD2C60A6EF0883C56` | USB/IP 客户端工具（诊断用） |
| `libusbip.dll` | 368128 | `F123EF5D288B817A890CBE39A3C2D212B3D8B1765C691C8703CCB76C7337986C` | usbip.exe 运行时依赖库（BSD-2-Clause） |
| `resources.dll` | 3584 | `4BFC862E5891D9B4C12A8EBD43D3BA871EBF94B65F7A00C22527C905949E0FFF` | usbip.exe 本地化资源库（BSD-2-Clause） |
| `devnode.exe` | 524112 | `CCBF1813C7EF33303A7FEBE6E288F27BFA9B0EA189D1BAAFCBABF2ADA7105964` | UDE 根枚举设备节点安装/移除工具（BSD-2-Clause） |

## 来源路径（本机）

- `usbip2_ude.sys` ← `C:\Windows\System32\DriverStore\FileRepository\usbip2_ude.inf_amd64_bcfb5e9b79f800fa\usbip2_ude.sys`
- `usbip2_ude.inf` ← `C:\Windows\System32\DriverStore\FileRepository\usbip2_ude.inf_amd64_bcfb5e9b79f800fa\usbip2_ude.inf`
- `usbip2_ude.cat` ← `C:\Windows\System32\DriverStore\FileRepository\usbip2_ude.inf_amd64_bcfb5e9b79f800fa\usbip2_ude.cat`
- `usbip2_filter.sys` ← `C:\Windows\System32\DriverStore\FileRepository\usbip2_filter.inf_amd64_2af67c4689565fb6\usbip2_filter.sys`
- `usbip2_filter.inf` ← `C:\Windows\System32\DriverStore\FileRepository\usbip2_filter.inf_amd64_2af67c4689565fb6\usbip2_filter.inf`
- `usbip2_filter.cat` ← `C:\Windows\System32\DriverStore\FileRepository\usbip2_filter.inf_amd64_2af67c4689565fb6\usbip2_filter.cat`
- `usbip.exe` ← `C:\Program Files\USBip\usbip.exe`
- `libusbip.dll` ← `C:\Program Files\USBip\libusbip.dll`
- `resources.dll` ← `C:\Program Files\USBip\resources.dll`
- `devnode.exe` ← `C:\Program Files\USBip\devnode.exe`

## 签名验证

两个 `.sys` 驱动均由微软 WHQL 签名：

```
CN=Microsoft Windows Hardware Compatibility Publisher, O=Microsoft Corporation,
L=Redmond, S=Washington, C=US
```

**铁律：这些文件一个字节都不能改。** 签名与文件哈希绑定，改动会导致签名失效、驱动无法加载。
本清单的 SHA256 值就是基线，`Install-Driver.ps1` 安装前会逐个核对。

