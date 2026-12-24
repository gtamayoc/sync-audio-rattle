# Changelog

All notable changes to **SyncAudio Rattle** are documented in this file.

The format follows [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.1] - 2026-12-24

### Changed
- Upgraded the `windows` crate from `0.61.3` to `0.101.0` (migrating `windows::core::Error::from_win32()` to `windows::core::Error::from_thread()` in `src/wasapi.rs`).
- Upgraded GitHub Actions (`actions/checkout` v7, `actions/attest-build-provenance` v4, `softprops/action-gh-release` v3) for native Node 24 runner compatibility.

### Fixed
- Shortened the `Fuente virtual Dual-Out:` label in `src/gui.rs` so it never wraps or clips behind the `Iniciar` button in experimental Dual-Out mode.

### Docs & Security
- Added the `1280×640` hero banner (`docs/assets/social-preview.jpg`, compressed under 1 MB for GitHub Social Preview) to the top of `README.md` and `README.es.md`.
- Enabled GitHub Repository Rulesets protecting `main` (no force-push, no deletion, required PR with resolved review threads, and all 3 CI status checks) and `develop` (no force-push, no deletion).

## [1.0.0] - 2026-12-24

Initial public release of **SyncAudio Rattle**, a low-latency dual-device audio synchronizer for Windows 10/11 (WASAPI) built in Rust with a companion formal kernel specification in Rattle/AnTT.

### Added
- **Real-time dual-thread WASAPI audio engine** (`src/engine.rs`, `src/wasapi.rs`) with an isolated audio thread running under MMCSS `Pro Audio` and `THREAD_PRIORITY_TIME_CRITICAL`.
- **Zero-allocation steady-state audio loop** with pre-allocated capture, channel-mapping, crossfade, and output buffers, deferring COM/device `Drop` work to the control thread.
- **Physical RAM locking (`VirtualLock`)** in `src/rt_mem.rs` to reduce page faults under heavy memory pressure, with graceful degradation if Windows quotas deny locking.
- **Hardware-clock PLL & Kaiser-windowed sinc resampler** (`src/sync_core.rs`) tracking `IAudioClock` vs QPC drift up to `±5000 ppm` (`±0.5%`), plus shared group latency and A↔B skew watchdog.
- **Instant resynchronization with 3 ms cosine crossfade** when error exceeds threshold or queue buildup occurs, preserving learned crystal drift across resyncs.
- **Fast margin recovery** shrinking temporary underrun safety margins after 20 seconds of clean playback.
- **Two routing modes:**
  - **Loopback (default):** mirrors the Windows default playback device with no extra drivers required.
  - **Dual-Out via virtual cable (experimental):** captures a virtual endpoint (e.g. VB-Cable) and drives multiple physical outputs in parallel for `0.0 ms` relative offset. Toggleable under `Ajustes -> Habilitar modo Dual-Out (experimental)`.
- **Optional acoustic microphone auto-calibration** (`src/calibration.rs`, GUI button & `--calibrate <a> <b> [--mic <idx>]`) using exponential sine sweeps (250 Hz → 4 kHz) and sub-sample parabolic cross-correlation.
- **Native Win32 desktop UI in Spanish** (`src/gui.rs`) compiled with `IMAGE_SUBSYSTEM_WINDOWS_GUI` (no stray console window) and dynamic compact layout (`UiLayout`).
- **CLI interface in Spanish** (`src/main.rs`) with `--gui`, `--list`, `--tone <idx>`, `--run [--mode loopback|dual] [--seconds N]`, `--calibrate <a> <b> [--mic <idx>]`, `--version` / `-V`, and `--help` / `-h`.
- **Companion formal specification** in [`rattle-spec/`](rattle-spec/README.md) mirroring `MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `needs_instant_resync`, `clamp_packet_us`, and `inter_device_skew_exceeded` in Rattle and AnTT.
- **GitHub automation, community health & Gitflow:** CI workflow (Windows fmt/clippy/test/release build, Linux core tests, RustSec audit), **tag-only** release workflow (`v*.*.*`) with SHA-256 checksums and build provenance attestations, Dependabot, bilingual README (`README.md` + `README.es.md`), issue/PR templates, `CONTRIBUTING.md`, `SECURITY.md`, `SUPPORT.md`, and `CODE_OF_CONDUCT.md`.

### Security & Privacy
- 100% offline operation: zero network sockets, zero telemetry, zero external runtime dependencies.
- Local device configuration (`sync-audio.ini`) is gitignored and never transmitted.
- `unsafe` blocks are strictly isolated to Win32/WASAPI/COM/`VirtualLock` FFI boundaries.
- Release artifacts include `SHA256SUMS.txt` and GitHub build provenance attestations.
