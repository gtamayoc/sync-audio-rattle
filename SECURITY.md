# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| `1.x` (latest release) | :white_check_mark: Yes |
| `< 1.0` (pre-release) | :x: No |

## Reporting a Vulnerability

**Please do NOT report security vulnerabilities via public GitHub Issues or Discussions.**

Report suspected vulnerabilities privately using **GitHub Private Vulnerability Reporting**:

- [Open a private security advisory](https://github.com/gtamayoc/sync-audio-rattle/security/advisories/new)

When reporting, include:
1. A clear description of the issue and potential impact.
2. Steps to reproduce or a minimal proof of concept.
3. Affected version (`sync-audio-rattle --version`) and Windows version.

### Response Timeline

- **Acknowledgment:** within **48 hours**.
- **Initial assessment:** within **7 days**.
- **Fix & coordinated disclosure:** prioritized based on severity; once patched, a new tag (`vX.Y.Z`) and advisory will be published.

---

## Security & Privacy Architecture

### 100% Offline / Zero Telemetry
- `sync-audio-rattle` opens **no network sockets**, performs **no HTTP requests**, and collects **no telemetry**.
- All audio processing happens strictly in memory on your local Windows machine.

### Audio & Microphone Access
- **Loopback capture:** captures system playback audio only while the user explicitly clicks **Iniciar** (or runs `--run`).
- **Microphone capture:** used **exclusively** when the user explicitly runs acoustic auto-calibration (`Auto-Calibrar (Mic)` or `--calibrate`). Audio is processed in memory to compute cross-correlation delay and is never saved to disk or sent anywhere.

### Memory Safety Boundary
- All DSP math, PLL control, acoustic calibration, configuration parsing, and INI validation are written in **safe Rust**.
- `unsafe` blocks are strictly confined to Win32 / WASAPI / COM / `VirtualLock` / `QueryPerformanceCounter` FFI boundaries (`src/wasapi.rs`, `src/rt_mem.rs`, `src/engine.rs`, `src/gui.rs`, `src/main.rs`).
- Core synchronization invariants are mirrored in the formal specification under `rattle-spec/` (`sync_kernel.rt`, `SyncSpecs.antt`).

### Local Configuration (`sync-audio.ini`)
- `sync-audio.ini` is read/written relative to the current working directory and stores Windows audio endpoint GUIDs, offsets, gains, and routing mode.
- **Privacy note:** Do not commit or share `sync-audio.ini` publicly if you prefer not to reveal your local hardware endpoint GUIDs.
- **Folder permission note:** Avoid running the executable from a shared or world-writable directory with untrusted users.

---

## Verifying Release Binaries

Because this is an independent open-source project without a paid commercial Authenticode certificate, **Windows Defender SmartScreen** may show an "Unknown publisher" warning when launching the downloaded `.exe` for the first time.

Always verify downloads using the checksums and provenance attestations published with every release:

### 1. Verify SHA-256 Checksum (PowerShell)

```powershell
Get-FileHash .\sync-audio-rattle-windows-x86_64.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

### 2. Verify GitHub Build Provenance Attestation

Using the [GitHub CLI](https://cli.github.com/):

```powershell
gh attestation verify .\sync-audio-rattle-windows-x86_64.exe --repo gtamayoc/sync-audio-rattle
```

### 3. Build from Source

If you prefer not to run prebuilt binaries, clone the repository and build locally:

```powershell
cargo build --release --locked
```

---

## Automated Dependency & Supply Chain Checks

- `.github/workflows/ci.yml` runs `rustsec/audit-check` weekly and on pushes/PRs.
- `.github/dependabot.yml` opens weekly update PRs for Cargo dependencies and GitHub Actions.
- `.github/workflows/release.yml` runs exclusively on SemVer tags (`v*.*.*`), uses `--locked`, publishes `SHA256SUMS.txt`, and attaches build provenance attestations.
