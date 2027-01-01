<div align="center">

<p>
  <a href="README.md">简体中文</a> &nbsp;|&nbsp;
  <strong>English</strong> &nbsp;|&nbsp;
  <a href="#key-capabilities">Features</a> &nbsp;|&nbsp;
  <a href="#real-app-showcase">Showcase</a> &nbsp;|&nbsp;
  <a href="#download--quick-start">Download</a> &nbsp;|&nbsp;
  <a href="#architecture--licensing">Architecture</a> &nbsp;|&nbsp;
  <a href="#faq">FAQ</a> &nbsp;|&nbsp;
  <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers">Star on GitHub</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/hero-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/hero-banner-light.svg">
  <img alt="Submixr v0.5.2 - One Audio Stream. Every Device in Sync." src="docs/brand/readme/en/hero-banner-light.svg" width="100%">
</picture>

<p>
  <a href="https://github.com/SnowCrescenter-tech/submixr/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/SnowCrescenter-tech/submixr?style=flat-square&color=0066D6&labelColor=161B25&label=Release"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/actions/workflows/ci.yml"><img alt="CI Status" src="https://img.shields.io/github/actions/workflow/status/SnowCrescenter-tech/submixr/ci.yml?branch=main&style=flat-square&labelColor=161B25&label=CI"></a>
  <a href="#download--quick-start"><img alt="Platform" src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-007AFF?style=flat-square&labelColor=161B25"></a>
  <a href="#download--quick-start"><img alt="Installer Size" src="https://img.shields.io/badge/Installer-4.80%20MB-28B84C?style=flat-square&labelColor=161B25"></a>
  <a href="#architecture--licensing"><img alt="License" src="https://img.shields.io/github/license/SnowCrescenter-tech/submixr?style=flat-square&color=4F4CE0&labelColor=161B25&label=License"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers"><img alt="GitHub Stars" src="https://img.shields.io/github/stars/SnowCrescenter-tech/submixr?style=flat-square&color=FF9F0A&labelColor=161B25&label=Stars"></a>
</p>

<p>
  <strong>A modern zero-learning-curve per-app multi-device audio splitter and mixer for Windows 10/11.</strong><br>
  Powered by <code>Rust</code> + <code>WASAPI</code> + <code>USB/IP UAC 1.0</code> + <code>Tauri v2</code> + <code>Svelte 5</code>,<br>
  streaming any application simultaneously to headphones, desktop speakers, and virtual tracks in a <strong>4.80 MB</strong> installer.
</p>

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg">
  <img alt="" src="docs/brand/readme/divider-light.svg" width="100%">
</picture>

## Why Submixr?

Windows audio routing has long been stuck between two extremes: the built-in Volume Mixer locks **each app to a single output endpoint**, while traditional virtual consoles require wiring cryptic `A1/A2/B1/B2` bus matrices alongside proprietary drivers and heavy background footprints.

Submixr introduces **Harmonic Split** — simply check the physical or virtual endpoints you want active, and the lock-free Rust engine fans out PCM audio via either **Virtual Cable Multi-Output** or **WASAPI Loopback Mirror** with per-device single-ppm clock drift compensation:

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/harmonic-flow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/harmonic-flow-light.svg">
  <img alt="Submixr Harmonic Split Signal Flow" src="docs/brand/readme/en/harmonic-flow-light.svg" width="100%">
</picture>

</div>

---

## Key Capabilities

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/feature-bento-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/feature-bento-light.svg">
  <img alt="Submixr v0.5.2 Six-Pillar Feature Bento Grid" src="docs/brand/readme/en/feature-bento-light.svg" width="100%">
</picture>

</div>

### Features in the current source tree

#### 1. Dual-Strategy Routing, Grouped Tray & Workspace
- **Dual-Strategy Multi-Device Split**: Open any app detail view to switch per app between **Virtual Cable Multi-Output** and **WASAPI Loopback Mirror** (process-level loopback on Windows 11, automatic device-level loopback on Windows 10), with independent per-branch gain, mute, and millisecond delay alignment.
- **Rebuilt 380px Grouped Tray Popover**: Tiles every online physical output device directly with embedded per-app icons and branch volume/meter sliders, collapsible groups, default-device switching, wheel volume control, and Bluetooth sink status; bottom bar distills down to **One-Click Mic Mute + Settings + Media Control (with active badge)**.
- **Custom Dual-Theme Context Menu & Deep Links**: 224px custom tray context menu adapts cleanly to multi-monitor work areas and jumps directly into specific app detail pages or settings subsections.
- **Full Routing Scenes & App Blacklist**: Workspace Media Control offers List/Grid views and `Ctrl+F` search; upgrades legacy profiles into full **Routing Scenes** (slide-over scene drawer, context menu actions, JSON import/export) plus an **App Blacklist** with instant undo toast; muted or idle apps stay visible and controllable while Submixr excludes its own process to prevent feedback loops.

#### 2. Parametric EQ, AI Voice Denoise & Personalization
- **10-Band Vertical EQ & AI Denoise**: Built-in 31Hz–16kHz vertical parametric equalizer with **EqualizerAPO** preset import, paired with pure-Rust `nnnoiseless` neural voice suppression and VAD gating (~`0.6%` of a `10 ms` frame budget).
- **Adaptive Themes & Four Icon Choices**: Switch live between Follow System, Obsidian Dark, and Porcelain Light themes under **Settings → Appearance**, and pick from four icon styles (Auto-follow split theme icon plus Ocean Blue / Obsidian / Porcelain); configure startup delay, global hotkeys, app blacklist, diagnostics export, virtual cable count, buffer presets, and driver health repair across the four settings sections (General, Denoise & EQ, Performance & Channels, Appearance).

#### 3. Device management and Bluetooth reception
Starting with **v0.5.2**, Device Management and Bluetooth Receiver appear in the workspace and tray menu by default. The receiver starts off on a new installation. Upgrades preserve your receiver preferences.

- **Playback and Recording** let you adjust volume, mute devices and select default and communications devices. Playback devices offer a 1.5-second stereo test tone. Battery levels appear to the left of the volume sliders when available, and expanding a device card shows the last update time.
- **Bluetooth Audio** lists paired headphones and speakers. Connect, disconnect or reconnect supported devices without removing their pairing. Disconnecting a headset may also disconnect its microphone. Open Bluetooth Settings to pair a new device or manage one that requires Windows controls.
- **Bluetooth Receiver** uses the native Windows A2DP Sink interface to play audio from a phone or tablet on your PC. Adjust the source volume, choose a device class, cancel a connection or resume playback.

#### 4. Ultra-Low Idle Footprint & Long-Run Engine Stability
- **Idle-First & On-Demand Architecture**: Suspends hidden WebView2 surfaces, relies on event-driven waits, batches COM calls, and releases idle `1 ms` system timer periods automatically; streams audio meters strictly on demand (sharing 20 Hz samples across visible windows, coalescing silent zero frames, and removing background push threads), bounds lossless PNG icon caches (`512` entries / `2 MiB`), and avoids hot-path allocations with zero-copy resampler passthrough.
- **Cross-Clock Sync & Hot-Plug Self-Healing**: Single-threaded min-heap USB/IP scheduler with split capture/playback interfaces; shared-cable output grouping with independent per-device **single-ppm clock drift compensation** and **dead-output isolation/recovery** (validated across four independent clock domains in 6-hour dropout recovery soak tests).
- **Production Purity**: Strips mock IPC completely from production frontend bundles, backed by 103 headless UI scenarios and 11 interactive regression checks alongside a modern dual-theme `720×540` installer/uninstaller wizard.

### How Submixr Compares

| Dimension | Submixr v0.5.2 | Windows Volume Mixer | EarTrumpet | VoiceMeeter |
|---|---|---|---|---|
| **Per-App Multi-Device Sync** | Native (Virtual Cable + WASAPI Mirror) | No (1 output device per app) | No (quick switch to single output) | Yes (manual virtual bus wiring) |
| **Learning Curve** | Minimal (check devices + grouped tray) | Minimal | Minimal | Steep (`A1/A2/B1/B2` routing matrix) |
| **Installer Size** | **4.80 MB** | Built-in | ~10 MB | ~15–50 MB |
| **Routing Scenes & Blacklist** | Full Routing Scenes (JSON I/O) + Hide Undo | None | None | Manual macro / XML config |
| **EQ & AI Voice Denoise** | 10-band vertical EQ (EqualizerAPO) + `nnnoiseless` | None | None | EQ on select tiers; no built-in AI denoise |
| **Bluetooth Audio & Battery Info** | Native BT headset connect/disconnect, WinRT A2DP Sink & wireless battery | System settings or external tools | None | None |
| **Muted / Idle Session Control** | Persistent visibility + self-loop guard | Hard to target when silent | Follows active OS sessions | Requires manual OS-side binding |
| **License & Driver Transparency** | GPL-3.0 / Apache-2.0 (signed stock UDE driver) | Proprietary | MIT (no virtual audio driver) | Proprietary (donationware) |

---

## Real App Showcase

The illustration shows the **v0.5.2** tray popover and workspace. Expand either theme to explore 24 screenshots captured at 2× resolution on Windows using sample apps, devices, and playback states.

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/ui-showcase-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/ui-showcase-light.svg">
  <img alt="Submixr v0.5.2 Grouped Tray Popover, Workspace & Official Brand Icons" src="docs/brand/readme/en/ui-showcase-light.svg" width="100%">
</picture>

</div>

| Obsidian Dark · Media Control & Routing Scenes | Porcelain Light · 380px Grouped Tray Popover |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-apps-list.png" alt="Obsidian Dark Media Control and Routing Scenes" width="460"> | <img src="docs/brand/screenshots/light-popover.png" alt="Porcelain Light 380px Grouped Tray Popover" width="290"> |

<details>
<summary><strong>Expand: Obsidian Dark Theme Screenshots (12 views)</strong></summary>

| Media Control Main Workspace | Routing Scenes Drawer & Presets |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-apps-list.png" alt="Dark Media Control Main Workspace" width="430"> | <img src="docs/brand/screenshots/dark-apps-profiles.png" alt="Dark Routing Scenes Drawer and Preset Management" width="430"> |

| Per-App Dual-Strategy Multi-Split | Audio Devices & Wireless Battery |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-app-detail.png" alt="Dark Per-App Dual-Strategy Multi-Split and Delay Alignment" width="430"> | <img src="docs/brand/screenshots/dark-devices-expanded.png" alt="Dark Audio Device Management, Stereo Test Tone, and Wireless Battery" width="430"> |

| Bluetooth Audio Device Management | Bluetooth A2DP Receiver |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-devices-bluetooth.png" alt="Dark Bluetooth Audio Device Connection and Management" width="430"> | <img src="docs/brand/screenshots/dark-bluetooth-streaming.png" alt="Dark Bluetooth A2DP Sink Active Audio Streaming" width="430"> |

| AI Voice Denoise & 10-Band Vertical EQ | Performance, Channels & Driver Health |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-denoise.png" alt="Dark AI Voice Denoise and 10-Band Vertical EQ" width="430"> | <img src="docs/brand/screenshots/dark-settings-engine.png" alt="Dark Performance, Virtual Channels, and Driver Health Settings" width="430"> |

| Appearance & Four Icon Options | 720x540 Modern Dual-Theme Setup Wizard |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-appearance.png" alt="Dark Appearance Theme and Four Brand Icon Options" width="430"> | <img src="docs/brand/screenshots/dark-installer-welcome.png" alt="Dark 720x540 Modern Dual-Theme Setup Wizard" width="430"> |

| 380px Grouped Tray Popover | 224px Custom Dual-Theme Tray Menu |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-popover.png" alt="Dark 380px Grouped Tray Popover" width="310"> | <img src="docs/brand/screenshots/dark-tray-menu.png" alt="Dark 224px Custom Dual-Theme Tray Context Menu" width="210"> |

</details>

<details>
<summary><strong>Expand: Porcelain Light Theme Screenshots (12 views)</strong></summary>

| Media Control Main Workspace | Routing Scenes Drawer & Presets |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-apps-list.png" alt="Light Media Control Main Workspace" width="430"> | <img src="docs/brand/screenshots/light-apps-profiles.png" alt="Light Routing Scenes Drawer and Preset Management" width="430"> |

| Per-App Dual-Strategy Split & Fallback | Audio Devices & Wireless Battery |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-app-detail-fallback.png" alt="Light Per-App Dual-Strategy Multi-Split and Fallback State" width="430"> | <img src="docs/brand/screenshots/light-devices-expanded.png" alt="Light Audio Device Management, Stereo Test Tone, and Wireless Battery" width="430"> |

| Bluetooth Audio Device Management | Bluetooth A2DP Receiver |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-devices-bluetooth.png" alt="Light Bluetooth Audio Device Connection and Management" width="430"> | <img src="docs/brand/screenshots/light-bluetooth-streaming.png" alt="Light Bluetooth A2DP Sink Active Audio Streaming" width="430"> |

| AI Voice Denoise & 10-Band Vertical EQ | Performance, Channels & Driver Health |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-denoise.png" alt="Light AI Voice Denoise and 10-Band Vertical EQ" width="430"> | <img src="docs/brand/screenshots/light-settings-engine.png" alt="Light Performance, Virtual Channels, and Driver Health Settings" width="430"> |

| Appearance & Four Icon Options | 720x540 Modern Dual-Theme Setup Wizard |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-appearance.png" alt="Light Appearance Theme and Four Brand Icon Options" width="430"> | <img src="docs/brand/screenshots/light-installer-welcome.png" alt="Light 720x540 Modern Dual-Theme Setup Wizard" width="430"> |

| 380px Grouped Tray Popover | 224px Custom Dual-Theme Tray Menu |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-popover.png" alt="Light 380px Grouped Tray Popover" width="310"> | <img src="docs/brand/screenshots/light-tray-menu.png" alt="Light 224px Custom Dual-Theme Tray Context Menu" width="210"> |

</details>

---

## Download & Quick Start

### Option 1: Official Prebuilt Installer (Recommended)

Download the verified Windows x64 installer from [GitHub Releases v0.5.2](https://github.com/SnowCrescenter-tech/submixr/releases/tag/v0.5.2) or [Latest Release](https://github.com/SnowCrescenter-tech/submixr/releases/latest):

| Release Asset | Verified Value |
|---|---|
| **Installer Binary** | [`Submixr-0.5.2-x64-setup.exe`](https://github.com/SnowCrescenter-tech/submixr/releases/download/v0.5.2/Submixr-0.5.2-x64-setup.exe) |
| **File Size** | `4.80 MB` (`5,036,566` bytes) |
| **SHA-256 Digest** | `6D09DC52E7B5B17E2E2F17929C486FC0CC5AB9654835E5A29903E4F7853FF5F4` |
| **Platform** | Windows 10 (1903+) / Windows 11 64-bit (x64) with WebView2 |

#### Verify Integrity (PowerShell)

```powershell
# Verify the downloaded installer SHA-256 digest
(Get-FileHash .\Submixr-0.5.2-x64-setup.exe -Algorithm SHA256).Hash -eq `
  '6D09DC52E7B5B17E2E2F17929C486FC0CC5AB9654835E5A29903E4F7853FF5F4'
```

#### Setup Notes

1. **Windows SmartScreen**: As an independently distributed open-source release, Windows Defender SmartScreen may warn on first run. After verifying the SHA-256 above, click **More info → Run anyway**.
2. **Guided Setup & Safety Checks**: Follow the modern `720×540` dual-theme setup wizard and optionally install the Microsoft-signed `usbip-win2` virtual audio driver (verbose driver trace logging is disabled automatically post-install). On **Windows To Go (USB boot)** installations, the wizard automatically blocks virtual driver writes to protect your USB system drive; WASAPI Loopback Mirror and all non-driver features remain fully usable.
3. **Start Splitting**: Left-click the tray icon for grouped device and per-app faders, or open **Media Control** to check multiple outputs per app.

### Option 2: Build from Source

This repository contains **two independent Rust workspaces**: the root workspace (`crates/submixr-*`, Apache-2.0, Rust `1.88+`) and the desktop workspace (`apps\desktop\src-tauri`, GPL-3.0-only, requiring `1.95-x86_64-pc-windows-msvc` — see [CI & Build Guide (CN)](docs/CI与构建指南.md)). Public builds have zero private dependencies.

**Requirements**: Windows 10/11 x64 · Rust 1.88+ & `1.95-x86_64-pc-windows-msvc` · Node.js 20+ · PowerShell 7 (`pwsh`) · NSIS 3.x (only needed to build the `.exe` installer)

```powershell
# 1. Clone the repository
git clone https://github.com/SnowCrescenter-tech/submixr.git
Set-Location submixr

# 2. Install the Rust 1.95 toolchain required by the desktop workspace and frontend packages
rustup toolchain install 1.95-x86_64-pc-windows-msvc
Set-Location apps\desktop
npm install

# 3. Launch the Tauri desktop app in dev mode (or `npm run dev` for frontend-only UI preview)
rustup run 1.95-x86_64-pc-windows-msvc npm run tauri dev

# 4. Optional: build desktop release binary or full NSIS installer from repo root
Set-Location ..\..
pwsh -NoProfile -File scripts\build-desktop.ps1
pwsh -NoProfile -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

### Pre-Contribution Full CI Gate

```powershell
# Run all 6 local CI checks:
# [1/6] Root workspace tests  [2/6] Desktop tests (1.95)  [3/6] Isolated Vite build
# [4/6] Root license audit    [5/6] Desktop license audit [6/6] Script hygiene & version sync
pwsh -NoProfile -File scripts\ci.ps1
```

Explore more engineering documentation:
- [Documentation Index (CN)](docs/README.md)
- [CI & Build Guide (CN)](docs/CI与构建指南.md)
- [Bluetooth A2DP Verification Guide (CN)](docs/蓝牙接收验证.md)
- [USB/IP Protocol Spec (CN)](docs/spec_usbip.md) · [UAC 1.0 Virtual Audio Spec (CN)](docs/spec_uac1.md)
- [Brand Visual Specification v2.3 (CN)](docs/brand/品牌视觉规范.md)

---

## Architecture & Licensing

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/architecture-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/architecture-light.svg">
  <img alt="Submixr Layered Architecture & Three-Tier Licensing" src="docs/brand/readme/en/architecture-light.svg" width="100%">
</picture>

</div>

Submixr enforces strict three-tier license boundaries guarded continuously by `cargo-deny` across both workspaces:

| Module | License | Responsibility & Boundary |
|---|---|---|
| `apps\desktop` | **[GPL-3.0-only](LICENSE)** | Tauri v2 desktop host, Svelte 5 dual-theme UI, grouped tray & workspace shell, WinRT Bluetooth A2DP sink, multi-protocol wireless battery telemetry (includes `Wireless-Device-Battery-Monitor`) |
| `crates\submixr-audio`<br>`crates\submixr-dsp`<br>`crates\submixr-virt` | **[Apache-2.0](LICENSE-APACHE-2.0)** | Reusable core crates: WASAPI dual-strategy capture & 1-ppm mixer, 10-band EQ & `nnnoiseless` DSP, user-mode USB/IP UAC 1.0 virtual audio server (strictly free of GPL/LGPL dependencies) |
| `installer\driver` | **BSD-2-Clause** | Upstream `usbip-win2` Microsoft attestation-signed UDE kernel driver binaries, zero-byte modification, SHA-256 verified |

Full third-party notices and attributions are documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [THIRD_PARTY_CODE_ATTRIBUTION.md](THIRD_PARTY_CODE_ATTRIBUTION.md).

---

## FAQ

<details>
<summary><strong>What is the difference between Virtual Cable Split and WASAPI Loopback Mirror?</strong></summary>

- **Virtual Cable Multi-Output (recommended)**: Routes an app into a Submixr UAC 1.0 virtual cable and fans out PCM frames in parallel to every selected endpoint with independent per-branch gain, mute, and millisecond delay. Requires the Microsoft-signed `usbip-win2` driver.
- **WASAPI Loopback Mirror (driver-free)**: Requires no virtual audio driver and leaves the app's own output untouched. On Windows 11, it uses **Process Loopback** to capture only that app's stream; on Windows 10, it falls back automatically to **Device Loopback** mirroring. Ideal for driver-free setups, Windows To Go, or apps sensitive to virtual cables.

</details>

<details>
<summary><strong>Where do I connect headphones or receive audio from my phone?</strong></summary>

Open **Device Management → Bluetooth Audio** to connect paired headphones or speakers. You can also expand their Playback or Recording rows. Select the default output separately if needed. If the device only offers a settings shortcut, use the Windows controls.

To play audio from your phone on the PC, turn on **Bluetooth Receiver**. You can leave it off when managing headphones. See the [Bluetooth audio verification guide (Chinese)](docs/蓝牙接收验证.md).

</details>

<details>
<summary><strong>Is the usbip-win2 virtual audio driver signed? Why do USB devices briefly reconnect during install/uninstall?</strong></summary>

Yes. Submixr redistributes the upstream `usbip-win2` UDE kernel driver binaries verbatim with their original Microsoft attestation signature (`.sys` and `.cat` files are completely unmodified and SHA-256 verified). Installing or uninstalling the driver resets the Windows USB 3.0 Root Hub, which may briefly disconnect USB keyboards, mice, storage drives, or USB DACs for a few seconds before auto-recovery — avoid running driver setup during critical file transfers or live calls. The installer also detects and blocks driver writes on Windows To Go USB boot drives.

</details>

<details>
<summary><strong>Will the virtual audio driver trigger game anti-cheat systems?</strong></summary>

Submixr relies on a Microsoft-signed standard UDE virtual USB audio stack, while all splitting, mirroring, EQ, and mixing logic runs strictly in user mode with zero game process injection or unsigned audio-kernel hooking. You can also opt for driver-free WASAPI Loopback Mirror per app. Because strict kernel-level anti-cheat policies vary across titles, compatibility with specific competitive games should be verified on a per-title basis.

</details>

<details>
<summary><strong>Does Submixr send telemetry? What are the idle overhead and clock-sync characteristics?</strong></summary>

Submixr runs 100% locally offline with zero telemetry, ads, or cloud accounts; all routing profiles and scenes remain on your machine. Hidden windows suspend WebView2 automatically, while the backend uses event-driven waits, batched COM queries, zero hot-path audio heap allocations, and automatic release of idle `1 ms` system timer periods. The 10-band EQ + `nnnoiseless` voice denoise chain uses ~`0.6%` of a `10 ms` frame budget, and the matrix engine performs independent per-device single-ppm clock drift compensation with dead-output isolation and auto-recovery (soak-tested across four independent clock domains for 6 hours each).

</details>

---

## Credits

Submixr builds upon the work of these open-source projects:

- [usbip-win2](https://github.com/vadimgrn/usbip-win2) (BSD-2-Clause): Microsoft-signed Windows USB/IP UDE client driver.
- [Virtual Cables](https://github.com/tarekwasfy01/Virtual-Cables) (BSD-2-Clause): Reference for UAC 1.0 USB descriptors and USB/IP protocol timing.
- [nnnoiseless](https://github.com/jneem/nnnoiseless) (BSD-3-Clause): Pure-Rust RNNoise neural speech denoising library.
- [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor) (GPL-3.0): Multi-protocol battery telemetry core for wireless headphones, speakers, and peripherals in the desktop app.
- [Tauri v2](https://github.com/tauri-apps/tauri) & [Svelte 5](https://github.com/sveltejs/svelte): Lightweight native desktop runtime and reactive UI stack.
- [rtrb](https://github.com/mgeier/rtrb) & [windows-rs](https://github.com/microsoft/windows-rs): Lock-free SPSC ring buffer and official Windows API bindings.

---

## Star History

If Submixr makes multi-device audio effortless on your desk, consider giving the repo a **Star**!

<div align="center">

<a href="https://www.star-history.com/#SnowCrescenter-tech/submixr&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=SnowCrescenter-tech/submixr&type=Date&theme=dark">
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=SnowCrescenter-tech/submixr&type=Date">
    <img alt="Submixr Star History Chart" src="https://api.star-history.com/svg?repos=SnowCrescenter-tech/submixr&type=Date" width="100%">
  </picture>
</a>

</div>

<p align="center">
  <sub>Submixr v0.5.2 · Open Source under GPL-3.0-only / Apache-2.0 / BSD-2-Clause · Modern Multi-Device Audio Splitter for Windows</sub>
</p>
