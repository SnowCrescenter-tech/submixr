<div align="center">

<p>
  <a href="README.md">简体中文</a> &nbsp;|&nbsp; <strong>English</strong> &nbsp;|&nbsp; <a href="#real-app-screenshots">Screenshots</a> &nbsp;|&nbsp; <a href="#quick-start--download">Download</a> &nbsp;|&nbsp; <a href="https://github.com/OWNER/Submixr/stargazers">Star on GitHub</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/hero-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/hero-banner-light.svg">
  <img alt="Submixr - One Audio Source. Many Outputs. Zero Friction." src="docs/brand/readme/en/hero-banner-light.svg" width="100%">
</picture>

<br/>
<br/>

<p>
  <a href="https://github.com/OWNER/Submixr/releases"><img alt="Latest Release" src="https://img.shields.io/github/v/release/OWNER/Submixr?style=for-the-badge&color=0066D6&labelColor=111318&label=Release"></a>
  <a href="https://github.com/OWNER/Submixr/actions/workflows/ci.yml"><img alt="CI Status" src="https://img.shields.io/github/actions/workflow/status/OWNER/Submixr/ci.yml?branch=main&style=for-the-badge&labelColor=111318&label=CI"></a>
  <a href="#quick-start--download"><img alt="Platform" src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-007AFF?style=for-the-badge&labelColor=111318"></a>
  <a href="https://github.com/OWNER/Submixr/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/OWNER/Submixr/total?style=for-the-badge&color=34C759&labelColor=111318&label=Downloads"></a>
  <a href="#architecture--licensing"><img alt="License" src="https://img.shields.io/github/license/OWNER/Submixr?style=for-the-badge&color=3E44E0&labelColor=111318&label=License"></a>
  <a href="https://github.com/OWNER/Submixr/stargazers"><img alt="GitHub Stars" src="https://img.shields.io/github/stars/OWNER/Submixr?style=for-the-badge&color=FF9F0A&labelColor=111318&label=Stars"></a>
</p>

<p>
  <strong>A modern per-app multi-device audio splitter and mixer for Windows 10/11.</strong><br/>
  Powered by Rust + WASAPI + Tauri v2, streaming any app simultaneously to speakers, headphones, and virtual endpoints.<br/>
  Promotional website source lives in <a href="apps/website/"><code>apps/website/</code></a> (bilingual CN/EN, dual-theme, GSAP scroll theater).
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

- **Multi-Output Sync Matrix**: Route one application or the entire system across two, three, or more hardware speakers, USB headsets, Bluetooth headphones, and UAC 1.0 virtual devices with per-branch volume and latency trimming.
- **Always-On Muted Session Visibility**: Even when a music player, browser, or game is muted or paused, it stays visible and controllable as long as an audio session exists — paired with automatic self-loop exclusion for Submixr itself.
- **10-Band EQ & AI Voice Denoise**: Built-in `31Hz–16kHz` parametric EQ presets alongside `nnnoiseless` (RNNoise-based) neural voice denoising and VAD gating.
- **Hot-Plug Auto Recovery & Clean Native Shell**: Instant fallback without stalling when headphones unplug; rounded solid Win11 frameless surfaces free of backdrop-blur frame drops.

---

## Real App Screenshots

Below is a crisp vector overview faithfully matching the actual **TrayPopover** and **WorkspaceWindow** surfaces of `v0.2.1`. Full high-resolution screenshots are tucked into collapsible sections below so the page stays scannable.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/readme/en/ui-showcase-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/readme/en/ui-showcase-light.svg">
  <img alt="Submixr Dual-Window UI & Brand Icons Showcase" src="docs/brand/readme/en/ui-showcase-light.svg" width="100%">
</picture>
</div>

<details>
<summary><strong>Expand: Obsidian Dark Theme Screenshots (6 views)</strong></summary>

<br/>

| Tray Quick Popover | Per-App Audio Routing List | Per-App Multi-Split & EQ |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/dark-popover.png" alt="Dark Tray Popover" width="320"> | <img src="docs/brand/screenshots/dark-apps-list.png" alt="Dark Apps List" width="320"> | <img src="docs/brand/screenshots/dark-app-detail.png" alt="Dark App Detail" width="320"> |

| AI Voice Denoise Settings | Appearance & Tray Style | Modern NSIS Installer |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/dark-settings-denoise.png" alt="Dark Denoise Settings" width="320"> | <img src="docs/brand/screenshots/dark-settings-appearance.png" alt="Dark Appearance Settings" width="320"> | <img src="docs/brand/screenshots/dark-installer-welcome.png" alt="Dark Installer" width="320"> |

</details>

<details>
<summary><strong>Expand: Porcelain Light Theme Screenshots (6 views)</strong></summary>

<br/>

| Tray Quick Popover | Per-App Audio Routing List | Per-App Detail & Fallback |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/light-popover.png" alt="Light Tray Popover" width="320"> | <img src="docs/brand/screenshots/light-apps-list.png" alt="Light Apps List" width="320"> | <img src="docs/brand/screenshots/light-app-detail-fallback.png" alt="Light App Detail" width="320"> |

| AI Voice Denoise Settings | Appearance & Tray Style | Modern NSIS Installer |
| :---: | :---: | :---: |
| <img src="docs/brand/screenshots/light-settings-denoise.png" alt="Light Denoise Settings" width="320"> | <img src="docs/brand/screenshots/light-settings-appearance.png" alt="Light Appearance Settings" width="320"> | <img src="docs/brand/screenshots/light-installer-welcome.png" alt="Light Installer" width="320"> |

</details>

---

## Quick Start & Download

### Option 1: Prebuilt Installer (Recommended)

Download the latest Windows x64 installer from [GitHub Releases](https://github.com/OWNER/Submixr/releases) (current baseline `v0.2.1`, ~`3.83 MB`):

1. Run `Submixr-0.2.1-x64-setup.exe` and complete the guided setup (optionally installing the `usbip-win2` virtual audio driver).
2. Click the system tray icon or launch the Workspace window, check multiple output devices, and enjoy synchronized playback.
3. Verify the downloaded binary against the `.sha256` checksum published alongside each release.

### Option 2: Build from Source

**Requirements**: Windows 10/11 x64 · Rust 1.85+ · Node.js 20+ · PowerShell 7 (`pwsh`)

```powershell
# 1. Clone the repository (public builds have no extra dependencies)
git clone https://github.com/OWNER/Submixr.git
cd Submixr

# 2. Run the full 6-step CI gate (Rust tests, Vite build, cargo-deny, script hygiene)
pwsh -File scripts\ci.ps1

# 3. Preview the bilingual GSAP promotional website (under apps\website\)
cd apps\website
npm install
npm run dev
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

Submixr enforces strict `cargo-deny` license boundaries: the desktop app & daemon are licensed under **GPL-3.0-only**, reusable audio/DSP/USBIP crates under **Apache-2.0**, and the upstream `usbip-win2` kernel UDE driver remains untouched with its Microsoft signature under **BSD-2-Clause**.

---

## Maintenance & Star History

> Maintainer Note: After pushing to your real GitHub repository, run `pwsh -File scripts\brand\sync-github-repo.ps1 -Repo <owner/repo>` to update all dynamic Shields badges, Releases links, website CTAs, and the Star History chart in one step.

If Submixr makes multi-device audio effortless on your desk, consider giving the repo a **Star**!

<div align="center">
<a href="https://www.star-history.com/#OWNER/Submixr&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=OWNER/Submixr&type=Date&theme=dark">
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=OWNER/Submixr&type=Date">
    <img alt="Submixr Star History Chart" src="https://api.star-history.com/svg?repos=OWNER/Submixr&type=Date" width="100%">
  </picture>
</a>
</div>

<br/>

<div align="center">
<sub>Open Source under GPL-3.0-only · Crafted for Windows Audio Routing</sub>
</div>
