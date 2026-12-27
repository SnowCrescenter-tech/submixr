<div align="center">

<p>
  <a href="README.md">简体中文</a> &nbsp;|&nbsp; <strong>English</strong> &nbsp;|&nbsp; <a href="#real-app-screenshots">Screenshots</a> &nbsp;|&nbsp; <a href="#quick-start--download">Download</a> &nbsp;|&nbsp; <a href="#faq">FAQ</a> &nbsp;|&nbsp; <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers">Star on GitHub</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/hero-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/hero-banner-light.svg">
  <img alt="Submixr - One Audio Stream. Every Device in Sync." src="docs/brand/readme/en/hero-banner-light.svg" width="100%">
</picture>

<p>
  <a href="https://github.com/SnowCrescenter-tech/submixr/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/SnowCrescenter-tech/submixr?style=flat-square&color=0066D6&labelColor=1B202C&label=Release"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/actions/workflows/ci.yml"><img alt="CI Status" src="https://img.shields.io/github/actions/workflow/status/SnowCrescenter-tech/submixr/ci.yml?branch=main&style=flat-square&labelColor=1B202C&label=CI"></a>
  <a href="#quick-start--download"><img alt="Platform" src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-007AFF?style=flat-square&labelColor=1B202C"></a>
  <a href="#architecture--licensing"><img alt="License" src="https://img.shields.io/github/license/SnowCrescenter-tech/submixr?style=flat-square&color=3E44E0&labelColor=1B202C&label=License"></a>
  <a href="https://github.com/SnowCrescenter-tech/submixr/stargazers"><img alt="GitHub Stars" src="https://img.shields.io/github/stars/SnowCrescenter-tech/submixr?style=flat-square&color=FF9F0A&labelColor=1B202C&label=Stars"></a>
</p>

<p>
  <strong>A modern per-app multi-device audio splitter and mixer for Windows 10/11.</strong><br>
  Powered by Rust + WASAPI + Tauri v2, streaming any app simultaneously to speakers, headphones, and virtual endpoints.
</p>

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/divider-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/divider-light.svg">
  <img alt="" src="docs/brand/readme/divider-light.svg" width="100%">
</picture>

## Why Submixr?

Windows audio routing is traditionally stuck between two extremes: the built-in mixer locks **each app to a single output endpoint**, while complex virtual consoles force you to wire cryptic `A1/A2/B1/B2` bus matrices and install heavyweight kernel hooks.

Submixr introduces **Harmonic Split** — simply check the physical or virtual endpoints you want active, and the lock-free Rust engine mirrors and syncs PCM audio across every selected device in milliseconds:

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
  <img alt="Submixr Feature Bento Grid" src="docs/brand/readme/en/feature-bento-light.svg" width="100%">
</picture>

</div>

### Highlights in v0.4.0

- **Full Routing Scenes & Multi-Device Mirroring**: Switch per-app multi-device strategies between virtual cable fanout and WASAPI mirroring; upgrade device profiles to full **Routing Scenes** (with context menu management and import/export) plus an **App Blacklist** with undo protection.
- **Grouped Tray Volume Popover & Deep Links**: Rebuilt tray popover tiles active devices alongside per-app icons and volume faders; custom dual-theme tray context menu adapts to multi-monitor work areas, with deep-link jumps directly into app details and settings tabs.
- **Bluetooth A2DP Sink & Device Management (Experimental)**: Receive Bluetooth audio from phones/tablets on Windows with independent per-source volume control; manage output/capture devices in a responsive grid with 1.5 s stereo test tones and wireless peripheral battery telemetry.
- **Audio Engine Resilience & Ultra-Low Idle Footprint**: Suspends hidden WebView2 instances, batches COM calls, removes hot-path allocations, groups outputs by shared cable, and performs per-device single-ppm clock drift compensation with automatic dead-output isolation and recovery.

### How Submixr Compares

| Feature | Submixr | Windows Volume Mixer | EarTrumpet | VoiceMeeter |
|---|---|---|---|---|
| **Per-App Multi-Device Sync** | Native (check multiple outputs per app) | No (1 output device per app) | No (quick switch to single output) | Yes (manual virtual bus wiring) |
| **Learning Curve** | Minimal (check devices and play) | Minimal | Minimal | Steep (`A1/A2/B1/B2` routing matrix) |
| **Installer Size** | ~4.7 MB | Built-in | ~10 MB | ~15–50 MB |
| **Parametric EQ & AI Denoise** | Built-in 10-band EQ + `nnnoiseless` | None | None | EQ on select tiers; no built-in AI denoise |
| **Muted / Idle Session Control** | Persistent visibility + self-loop guard | Hard to target when silent | Follows active Windows sessions | Requires manual OS-side binding |
| **License & Driver Transparency** | GPL-3.0 / Apache-2.0 (signed stock driver) | Proprietary | MIT (no virtual audio driver) | Proprietary (donationware) |

---

## Real App Screenshots

Below is a crisp vector overview faithfully matching the actual **TrayPopover** and **WorkspaceWindow** surfaces. Full high-resolution screenshots are tucked into collapsible sections below so the page stays scannable.

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/ui-showcase-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/ui-showcase-light.svg">
  <img alt="Submixr Dual-Window UI & Brand Icons Showcase" src="docs/brand/readme/en/ui-showcase-light.svg" width="100%">
</picture>

</div>

<details>
<summary><strong>Expand: Obsidian Dark Theme Screenshots (6 views)</strong></summary>

| Per-App Audio Routing List | Per-App Multi-Split & EQ |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-apps-list.png" alt="Dark Apps List" width="420"> | <img src="docs/brand/screenshots/dark-app-detail.png" alt="Dark App Detail" width="420"> |

| AI Voice Denoise Settings | Appearance & Tray Style |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-denoise.png" alt="Dark Denoise Settings" width="420"> | <img src="docs/brand/screenshots/dark-settings-appearance.png" alt="Dark Appearance Settings" width="420"> |

| Tray Quick Popover | Modern NSIS Installer |
| :---: | :---: |
| <img src="docs/brand/screenshots/dark-popover.png" alt="Dark Tray Popover" width="315"> | <img src="docs/brand/screenshots/dark-installer-welcome.png" alt="Dark Installer" width="420"> |

</details>

<details>
<summary><strong>Expand: Porcelain Light Theme Screenshots (6 views)</strong></summary>

| Per-App Audio Routing List | Per-App Detail & Fallback |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-apps-list.png" alt="Light Apps List" width="420"> | <img src="docs/brand/screenshots/light-app-detail-fallback.png" alt="Light App Detail" width="420"> |

| AI Voice Denoise Settings | Appearance & Tray Style |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-denoise.png" alt="Light Denoise Settings" width="420"> | <img src="docs/brand/screenshots/light-settings-appearance.png" alt="Light Appearance Settings" width="420"> |

| Tray Quick Popover | Modern NSIS Installer |
| :---: | :---: |
| <img src="docs/brand/screenshots/light-popover.png" alt="Light Tray Popover" width="315"> | <img src="docs/brand/screenshots/light-installer-welcome.png" alt="Light Installer" width="420"> |

</details>

---

## Quick Start & Download

### Option 1: Prebuilt Installer (Recommended)

Download the latest Windows x64 installer from [GitHub Releases (Latest)](https://github.com/SnowCrescenter-tech/submixr/releases/latest) (~`4.7 MB`):

1. Run `Submixr-<version>-x64-setup.exe` and complete the guided setup (optionally installing the `usbip-win2` virtual audio driver).
2. Click the system tray icon or launch the Workspace window, check multiple output devices, and enjoy synchronized playback.
3. Verify the downloaded binary against the `.sha256` checksum published alongside each release.

### Option 2: Build from Source

**Requirements**: Windows 10/11 x64 · Rust 1.88+ (with `1.95-x86_64-pc-windows-msvc` toolchain required for the desktop crate) · Node.js 20+ · PowerShell 7 (`pwsh`) · NSIS 3.x (only required when packaging the setup `.exe`)

```powershell
# 1. Clone the repository (public builds have zero private dependencies)
git clone https://github.com/SnowCrescenter-tech/submixr.git
Set-Location submixr

# 2. Install the Rust 1.95 toolchain required by the desktop workspace and frontend packages
rustup toolchain install 1.95-x86_64-pc-windows-msvc
Set-Location apps\desktop
npm install

# 3. Launch the Tauri desktop app in dev mode (or run `npm run dev` for frontend-only UI preview)
rustup run 1.95-x86_64-pc-windows-msvc npm run tauri dev

# 4. Optional: build the full NSIS installer from the repository root
Set-Location ..\..
pwsh -NoProfile -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

### Pre-Contribution CI Gate

```powershell
# Run all 6 local CI checks (root/desktop tests, frontend build, dual-workspace license audit, script hygiene)
pwsh -NoProfile -File scripts\ci.ps1
```

Explore more engineering documentation:
- [Documentation Index (CN)](docs/README.md)
- [CI & Build Guide (CN)](docs/CI与构建指南.md)
- [USB/IP Protocol Spec](docs/spec_usbip.md) · [UAC 1.0 Virtual Audio Spec](docs/spec_uac1.md)
- [Brand Visual Specification v2.1 (CN)](docs/brand/品牌视觉规范.md)

---

## Architecture & Licensing

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/architecture-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/architecture-light.svg">
  <img alt="Submixr Layered Architecture & Licensing" src="docs/brand/readme/en/architecture-light.svg" width="100%">
</picture>

</div>

Submixr enforces strict `cargo-deny` license boundaries: the desktop app & daemon are licensed under **[GPL-3.0-only](LICENSE)**, reusable audio/DSP/USBIP crates under **[Apache-2.0](LICENSE-APACHE-2.0)**, and the upstream `usbip-win2` kernel UDE driver remains untouched with its Microsoft signature under **BSD-2-Clause**. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for full details.

---

## FAQ

<details>
<summary><strong>Is the usbip-win2 virtual audio driver signed? Why do USB devices briefly reconnect during install/uninstall?</strong></summary>

Yes. Submixr redistributes the upstream `usbip-win2` UDE kernel driver binaries verbatim with their original Microsoft attestation signature (`.sys` and `.cat` files are completely unmodified and SHA-256 verified). Installing or uninstalling the driver resets the Windows USB 3.0 Root Hub, which may briefly disconnect USB mice, keyboards, storage drives, or USB DACs for a few seconds before auto-recovery — avoid running driver setup during critical file transfers or live calls. The installer also detects and blocks driver installation on Windows To Go USB boot drives.

</details>

<details>
<summary><strong>Will the virtual audio driver trigger game anti-cheat systems?</strong></summary>

Submixr relies on a Microsoft-signed standard UDE virtual USB audio stack, while all splitting, mixing, and routing logic runs strictly in user mode with zero game process injection or unsigned audio-kernel hooking. However, strict kernel-level anti-cheat policies vary across titles, so compatibility with specific competitive games should be verified on a per-title basis.

</details>

<details>
<summary><strong>What are the idle overhead, DSP budget, and clock-drift characteristics?</strong></summary>

The desktop shell suspends hidden WebView2 surfaces, batches COM queries, and waits on OS events while releasing idle 1 ms system timers and avoiding hot-path allocations. The 10-band parametric EQ plus `nnnoiseless` voice denoise pipeline consumes ~`0.6%` of a `10 ms` frame budget, and the matrix engine performs independent per-device single-ppm clock drift compensation with automatic dropout recovery and configurable buffer presets in Settings.

</details>

---

## Credits

Submixr builds upon the work of these open-source projects:

- [usbip-win2](https://github.com/vadimgrn/usbip-win2) (BSD-2-Clause): Microsoft-signed Windows USB/IP UDE client driver.
- [Virtual Cables](https://github.com/tarekwasfy01/Virtual-Cables) (BSD-2-Clause): Reference for UAC 1.0 USB descriptors and USB/IP protocol timing.
- [nnnoiseless](https://github.com/jneem/nnnoiseless) (BSD-3-Clause): Pure-Rust RNNoise neural speech denoising library.
- [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor) (GPL-3.0): Multi-protocol battery telemetry core for Bluetooth and wireless audio/gaming peripherals in the desktop app.
- [Tauri v2](https://github.com/tauri-apps/tauri) & [Svelte 5](https://github.com/sveltejs/svelte): Lightweight native desktop runtime and reactive UI stack.
- [rtrb](https://github.com/mgeier/rtrb) & [windows-rs](https://github.com/microsoft/windows-rs): Lock-free SPSC ring buffer and official Windows API bindings.

Full third-party license texts and attributions are documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [THIRD_PARTY_CODE_ATTRIBUTION.md](THIRD_PARTY_CODE_ATTRIBUTION.md).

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
  <sub>Open Source under GPL-3.0-only · Modern Multi-Device Audio Splitter for Windows</sub>
</p>
