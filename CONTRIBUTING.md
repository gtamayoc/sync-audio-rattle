# Contributing to SyncAudio Rattle

Thanks for your interest in contributing! This guide covers our Gitflow branching model, tag-only release process, local development setup, and real-time audio invariants.

## Table of Contents

- [Development Setup](#development-setup)
- [Verification Before Opening a PR](#verification-before-opening-a-pr)
- [Gitflow Branching Model](#gitflow-branching-model)
- [Commit Messages](#commit-messages)
- [Pull Request Process](#pull-request-process)
- [Tag-Only Release Process](#tag-only-release-process)
- [Project-Specific Engineering Rules](#project-specific-engineering-rules)

---

## Development Setup

### Requirements

- **OS:** Windows 10 or 11 (required for live WASAPI/Win32 audio and GUI). Offline DSP/config/calibration tests also run on Linux.
- **Toolchain:** Rust stable (2021 edition) with `rustfmt` and `clippy`.
- **Optional:** [VB-Cable](https://vb-audio.com/Cable/) if you want to test experimental Dual-Out mode.

### Clone and Run

```powershell
git clone https://github.com/gtamayoc/sync-audio-rattle.git
cd sync-audio-rattle

# Run unit and integration tests
cargo test

# Build release binary
cargo build --release --locked

# Launch GUI
.\target\release\sync-audio-rattle.exe
```

---

## Verification Before Opening a PR

GitHub Actions (`.github/workflows/ci.yml`) runs these checks automatically. Run them locally first:

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

If your change touches live WASAPI, Win32 GUI, or audio routing (`#[cfg(windows)]`), also verify manually on Windows hardware:

- `sync-audio-rattle --list`
- `sync-audio-rattle --tone <idx>`
- `sync-audio-rattle --run --seconds 10`
- `sync-audio-rattle --gui` (check both Loopback and `Ajustes -> Habilitar modo Dual-Out (experimental)`)

---

## Gitflow Branching Model

This repository follows **Gitflow**:

| Branch | Purpose | Merges From | Merges Into |
| --- | --- | --- | --- |
| `main` | Production-ready releases only. Tagged `vX.Y.Z`. | `release/*`, `hotfix/*` | — |
| `develop` | Active integration branch for upcoming releases. | `feature/*`, `fix/*`, `main` (sync) | `release/*` |
| `feature/<name>` | New features or enhancements. | `develop` | `develop` |
| `fix/<name>` | Non-urgent bug fixes. | `develop` | `develop` |
| `release/vX.Y.Z` | Final stabilization, version bump, and changelog prep. | `develop` | `main` & `develop` |
| `hotfix/vX.Y.Z` | Critical fixes for the current production release. | `main` | `main` & `develop` |

> **Important:** Commits pushed to `main` or `develop` **never** publish a GitHub Release automatically. Releases are triggered **exclusively** by pushing a Semantic Versioning Git tag (`vX.Y.Z`).

---

## Commit Messages

Use [Conventional Commits](https://www.conventionalcommits.org/):

- `feat:` new feature
- `fix:` bug fix
- `perf:` performance or latency improvement
- `refactor:` code refactoring without behavior change
- `docs:` documentation only
- `test:` adding or updating tests
- `ci:` GitHub Actions or automation changes
- `chore:` maintenance, dependencies, or release metadata

Example: `fix(gui): keep Dual-Out band collapsed when disabled`

---

## Pull Request Process

1. Branch from `develop` (or `main` only for `hotfix/*`).
2. Keep PRs focused and well-scoped; do not bundle unrelated formatting or refactors.
3. Fill out the PR template completely and link related issues (`Closes #123`).
4. Ensure all CI checks (`windows-ci`, `linux-core-tests`, `security-audit`) pass.
5. Do **not** commit `sync-audio.ini` or paste private device GUIDs into code, tests, or screenshots.

---

## Tag-Only Release Process

`.github/workflows/release.yml` runs **only** when a semver tag (`v[0-9]+.[0-9]+.[0-9]+` or `v[0-9]+.[0-9]+.[0-9]+-*`) is pushed, and it verifies that the tagged commit is reachable from `main` (preventing accidental releases from `develop` or feature branches). Pushing commits does not trigger releases.

To publish a new version (e.g. `1.1.0`):

1. Create a release branch from `develop`:
   ```powershell
   git checkout develop
   git pull origin develop
   git checkout -b release/v1.1.0
   ```
2. Update `version = "1.1.0"` in `Cargo.toml`, run `cargo check` (to update `Cargo.lock`), and add the `## [1.1.0] - YYYY-MM-DD` section to `CHANGELOG.md`.
3. Commit and verify:
   ```powershell
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test
   git commit -am "chore(release): prepare v1.1.0"
   ```
4. Open a pull request from `release/v1.1.0` into `main` (GitHub Rulesets protect `main` from direct pushes, force-pushes, and deletion, and require all 3 CI checks to pass), merge it, then sync `develop`:
   ```powershell
   gh pr create --base main --head release/v1.1.0 --title "release: v1.1.0"
   # After CI checks pass and the PR is merged:
   git checkout main
   git pull origin main
   git checkout develop
   git merge --ff-only main
   git push origin develop
   ```
   > **Note:** When `develop` fast-forwards to the exact same commit as `main`, `.github/workflows/ci.yml` automatically skips the redundant CI jobs on `develop`.
5. Wait for the post-merge `CI` run on `main` to pass (green), then create and push the **annotated** release tag (this triggers `release.yml`, avoiding unnecessary overlap between `CI` and `Release`):
   ```powershell
   git checkout main
   git tag -a v1.1.0 -m "Release v1.1.0"
   git push origin v1.1.0
   ```
6. Confirm the workflow creates the GitHub Release with:
   - `sync-audio-rattle-v1.1.0-windows-x86_64.zip`
   - `sync-audio-rattle-windows-x86_64.exe`
   - `SHA256SUMS.txt`
   - Build provenance attestations

---

## Project-Specific Engineering Rules

- **Real-time audio thread (`src/engine.rs`, `src/sync_core.rs`):** Keep `audio_main`'s steady-state loop, `OutputPipeline::push`/`pull`, and `ResamplingFifo::read`/`write` strictly **allocation-free**. Never drop `LoopbackSource` or `ActiveTarget` on the audio thread—move them to `dead_sources`/`dead_targets` for `control_main` to drop.
- **RAM-locked buffers (`src/rt_mem.rs`):** Never resize or reallocate a slice after pinning it with `lock_slice_in_ram` (`VirtualUnlock` requires the original pointer and byte length).
- **Manual formal-spec parity:** If you change `MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `needs_instant_resync`, `clamp_packet_us`, or `inter_device_skew_exceeded` in `src/sync_core.rs`, update `rattle-spec/src/sync_kernel.rt` and `rattle-spec/specs/SyncSpecs.antt` in the same PR. Do **not** run `rattle-spec/verify-wsl.sh` during routine Windows tasks (it requires Linux x86-64 AVX2 and a multi-hour, ~32 GiB bootstrap).
- **Protect `sync-audio.ini`:** Automated tests must use `std::env::temp_dir()`, never the repository root `sync-audio.ini`.
- **UI/CLI language:** Keep all user-facing strings in `src/gui.rs` and `src/main.rs` in **Spanish**.
