**English** | [Español](README.es.md)

<p align="center">
  <img src="docs/assets/social-preview.jpg" alt="SyncAudio Rattle — Zero-Drift Dual-Device Audio Sync for Windows" width="100%" />
</p>

<h1 align="center">SyncAudio Rattle</h1>

**Low-latency dual-device audio synchronizer and splitter for Windows 10/11 (WASAPI).** Play system audio simultaneously on two different headphones or speakers (such as a **USB headset** and a **3.5 mm jack** output) with **zero drift**—even under heavy RAM and CPU pressure—powered by Rust, a hardware-clock PLL, RAM-locked ring buffers, optional acoustic mic auto-calibration, and a companion **Rattle / AnTT** formal kernel specification.

[![CI](https://github.com/gtamayoc/sync-audio-rattle/actions/workflows/ci.yml/badge.svg)](https://github.com/gtamayoc/sync-audio-rattle/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/gtamayoc/sync-audio-rattle)](https://github.com/gtamayoc/sync-audio-rattle/releases)
[![License: MIT](https://img.shields.io/github/license/gtamayoc/sync-audio-rattle)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(WASAPI)-0078D6)](#quick-start)
[![Rust](https://img.shields.io/badge/rust-2021%20edition-DEA584)](#build-from-source)
[![Formal Spec](https://img.shields.io/badge/formal%20spec-Rattle%20%2F%20AnTT-6E56CF)](rattle-spec/README.md)

---

## Screenshots

The native Win32 desktop UI (and CLI) is in **Spanish**, with no stray console window when launched directly.

### Compact Loopback Mode (Default — No Extra Drivers)
![SyncAudio Rattle main GUI in Loopback mode](docs/assets/gui-main-loopback.png)

### Experimental Dual-Out Mode (VB-Cable — Enable under `Ajustes`)
![SyncAudio Rattle GUI with experimental Dual-Out virtual cable controls enabled](docs/assets/gui-dual-out.png)

---

## Why SyncAudio Rattle Stays Locked Under Heavy RAM Load

1. **Isolated real-time audio thread:** Runs under **MMCSS `Pro Audio`** + `THREAD_PRIORITY_TIME_CRITICAL`, completely separated from the control thread that opens, closes, and hot-plugs WASAPI devices.
2. **Zero allocations on the hot path:** Capture, channel-matrix mapping, crossfade, and output buffers are pre-allocated at startup. COM/device drops are deferred to the control thread.
3. **Physical RAM locking (`VirtualLock`):** Pins ring-buffer pages in RAM to reduce page faults during memory pressure (degrades gracefully if Windows working-set quotas disallow locking).
4. **Hardware-clock PLL (`IAudioClock` + QPC):** Continuously measures each DAC's real crystal drift and compensates via a **Kaiser-windowed sinc resampler** (`±5000 ppm` / `±0.5%`, virtually inaudible).
5. **Instant resync with 3 ms cosine crossfade:** If a RAM stall freezes a thread and error exceeds threshold (or queue buildup occurs), it snaps straight to the target offset with a click-free crossfade while **preserving learned drift**.
6. **Fast safety-margin recovery:** After an isolated underrun, the margin bumps `+3 ms` and shrinks back after **20 seconds** of clean playback (instead of waiting 10 minutes).
7. **Acoustic microphone auto-calibration:** Emits exponential sine sweeps (250 Hz → 4 kHz), measures each device's delay via sub-sample parabolic cross-correlation, and applies the recommended `offset_ms`.
8. **100% offline & private:** Zero network requests, zero telemetry, tiny native executable.

---

## Quick Start

1. **Download** the latest Windows binary (`sync-audio-rattle-vX.Y.Z-windows-x86_64.zip` or `.exe`) from [GitHub Releases](https://github.com/gtamayoc/sync-audio-rattle/releases).
2. **Run** `sync-audio-rattle.exe` from a writable folder (where it stores `sync-audio.ini`).
3. **Check** your two output devices (e.g., USB headset + 3.5 mm jack), optionally click **Auto-Calibrar (Mic)**, and press **Iniciar**.

### Build from Source

```powershell
git clone https://github.com/gtamayoc/sync-audio-rattle.git
cd sync-audio-rattle
cargo build --release --locked
.\target\release\sync-audio-rattle.exe
```

You can also double-click `build-and-run.bat` on Windows to compile in release mode and launch the GUI.

---

## Routing Modes

| Mode | Extra Software | Relative Offset | Best For |
| --- | --- | --- | --- |
| **Loopback (default)** | None | Compensated via `offset_ms` | Fast zero-setup mirroring of the Windows default playback device |
| **Dual-Out (experimental)** | [VB-Cable](https://vb-audio.com/Cable/) (or similar) | Down to **0.0 ms** real relative | Parallel delivery to both physical devices from a shared virtual capture |

> To reveal Dual-Out controls in the GUI, open **Ajustes → Habilitar modo Dual-Out (experimental)**.

---

## Architecture

```mermaid
flowchart LR
    Src["Windows Default / Virtual Cable"] --> Cap["WASAPI Loopback Capture"]
    Cap --> RT["Real-Time Audio Thread (MMCSS Pro Audio)"]
    Ctrl["Control Thread (Hot-Plug & Drop)"] -.->|"Lock-free Swap / Config"| RT
    subgraph RT["Real-Time Audio Thread (Zero-Alloc)"]
        PLL["ClockTracker + Dual-Phase PLL"]
        FIFO["RAM-Locked ResamplingFifo (Kaiser Sinc)"]
        XF["3 ms Cosine Crossfade + Skew Watchdog"]
        PLL --> FIFO --> XF
    end
    XF --> DevA["Output A (USB Headphones)"]
    XF --> DevB["Output B (3.5 mm Jack / Speakers)"]
```

---

## CLI Reference & Auto-Calibration

The desktop executable doubles as a full CLI (attaches to the parent console when passed flags):

```powershell
# Launch GUI explicitly
.\sync-audio-rattle.exe --gui

# List detected output devices and microphones
.\sync-audio-rattle.exe --list

# Play a short test tone on device index 1
.\sync-audio-rattle.exe --tone 1

# Run headless sync for 30 seconds and print live telemetry
.\sync-audio-rattle.exe --run --mode loopback --seconds 30

# Acoustically auto-calibrate devices 0 and 4 using microphone 0
.\sync-audio-rattle.exe --calibrate 0 4 --mic 0

# Print version and help
.\sync-audio-rattle.exe --version
.\sync-audio-rattle.exe --help
```

---

## Formal Specification (`rattle-spec/`)

The mathematical invariants of the sync kernel (`MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `pll_step_ppm`, `needs_instant_resync`, `clamp_packet_us`, and `inter_device_skew_exceeded`) are formally specified in Anthropic's **Rattle** and **AnTT** under [`rattle-spec/`](rattle-spec/README.md) and mirrored 1:1 in [`src/sync_core.rs`](src/sync_core.rs).

---

## Security, Privacy & Release Verification

- **100% offline:** Opens no sockets, sends no analytics, never writes captured audio to disk.
- **Unsigned binary notice:** Independent open-source releases do not include a paid Authenticode certificate, so Windows Defender SmartScreen may display an "Unknown publisher" prompt. Verify every download:

```powershell
# Verify SHA-256 hash against SHA256SUMS.txt
Get-FileHash .\sync-audio-rattle-windows-x86_64.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt

# Verify GitHub build provenance attestation
gh attestation verify .\sync-audio-rattle-windows-x86_64.exe --repo gtamayoc/sync-audio-rattle
```

See [`SECURITY.md`](SECURITY.md) for our vulnerability reporting process and memory safety boundaries.

---

<details>
<summary><strong>Configuration (<code>sync-audio.ini</code>)</strong></summary>

`sync-audio-rattle` reads and writes `sync-audio.ini` relative to the current working directory. It stores routing mode, optional virtual source/microphone IDs, `resync_threshold_ms`, `base_margin_ms`, and per-device `offset_ms`, `gain`, and `invert_phase`. Because it contains local Windows audio endpoint GUIDs, it is listed in `.gitignore`.

</details>

<details>
<summary><strong>Troubleshooting & FAQ</strong></summary>

- **Microphone calibration fails:** Enable microphone access for desktop apps in Windows **Settings → Privacy & security → Microphone**, reduce ambient noise, and pass `--mic <idx>` if needed.
- **Bluetooth lag or mono audio:** Prefer wired USB / 3.5 mm or A2DP stereo rather than Bluetooth Hands-Free (HFP).
- **Config does not save:** Run `sync-audio-rattle.exe` from a writable user folder, not `C:\Program Files`.
- More tips in [`SUPPORT.md`](SUPPORT.md) and [GitHub Discussions](https://github.com/gtamayoc/sync-audio-rattle/discussions).

</details>

<details>
<summary><strong>Gitflow & Tag-Only Releases</strong></summary>

This repo uses **Gitflow** (`main` + `develop` + `feature/*` / `fix/*` / `release/*` / `hotfix/*`). Normal commits **never** publish a release; `.github/workflows/release.yml` runs **only** when a SemVer tag (`vX.Y.Z`) matching `Cargo.toml` is pushed. See [`CONTRIBUTING.md`](CONTRIBUTING.md) for exact steps.

</details>

---

## Community & License

- [Contributing (`CONTRIBUTING.md`)](CONTRIBUTING.md)
- [Security Policy (`SECURITY.md`)](SECURITY.md)
- [Support & Troubleshooting (`SUPPORT.md`)](SUPPORT.md)
- [Changelog (`CHANGELOG.md`)](CHANGELOG.md)
- [Code of Conduct (`CODE_OF_CONDUCT.md`)](CODE_OF_CONDUCT.md)
- Licensed under the [MIT License](LICENSE).
