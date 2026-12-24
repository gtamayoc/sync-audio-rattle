# Scope & routing

- Keep each kind of project knowledge in its assigned file:
  - `AGENTS.md`: only non-discoverable commands, landmines, and invariants (do not add architecture overviews, task lists, or session logs here).
  - `MEMORY.md`: persistent architectural decisions ("why"), verified empirical findings, and cross-session context (never store private device GUIDs from `sync-audio.ini`).
  - `TASKS.md`: active backlog and the task-to-file assignment matrix (consult when routing new work to modules).
  - `README.md` / `rattle-spec/README.md`: user-facing usage and setup docs.

# Non-discoverable commands & verification

- `.github/workflows/ci.yml` runs on push/PR. Before finishing changes, run locally from `sync-audio-rattle/`:
  - `cargo fmt --all -- --check`
  - `cargo test`
  - `cargo clippy --all-targets -- -D warnings`
- Automated tests only cover offline DSP, config, and calibration math; live WASAPI/Win32 paths (`#[cfg(windows)]`) are not covered by `cargo test` and require manual verification (`--list`, `--run`, `--gui`).

# Landmines / do-not-touch areas

- **Manual formal-spec parity**: `src/sync_core.rs` mirrors `rattle-spec/src/sync_kernel.rt` and `rattle-spec/specs/SyncSpecs.antt` (`MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `needs_instant_resync`, `clamp_packet_us`, `inter_device_skew_exceeded`). Nothing in `cargo test` checks `rattle-spec/`—update all three files together whenever changing those bounds or contracts.
- **Do not run `rattle-spec/verify-wsl.sh` during routine tasks**: It requires Linux x86-64 AVX2 in WSL2 and triggers a multi-hour, ~32 GiB RAM Rattle bootstrap if not already built.
- **Protect local `sync-audio.ini`**: Both `--run` and the GUI read/write `sync-audio.ini` relative to the current working directory, and `sync-audio-rattle/sync-audio.ini` (gitignored) holds the user's real device GUIDs. Never overwrite or delete it during tests or experiments (write test files under `std::env::temp_dir()`).

# Task-specific constraints

- **Real-time audio thread (`src/engine.rs`, `src/sync_core.rs`)**: Keep `audio_main`'s steady-state loop, `OutputPipeline::push`/`pull`, and `ResamplingFifo::read`/`write` allocation-free. Never drop `LoopbackSource` or `ActiveTarget` on the audio thread—move them to `dead_sources`/`dead_targets` so `control_main` drops them.
- **RAM-locked buffers (`src/rt_mem.rs`, `src/sync_core.rs`)**: Never resize or reallocate a buffer after pinning it with `lock_slice_in_ram` (`VirtualUnlock` uses the original pointer and byte length).
- **UI/CLI language**: Keep all user-facing strings in `src/gui.rs` and `src/main.rs` in Spanish.
