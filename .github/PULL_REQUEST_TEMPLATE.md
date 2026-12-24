## Summary

<!-- Briefly describe what this PR changes and why. -->

## Related Issue

<!-- e.g. Closes #123 -->

## Gitflow Target Branch

- [ ] `develop` (features, fixes, docs, refactors)
- [ ] `main` (release merge or critical `hotfix/*` only)

## Type of Change

- [ ] `feat`: New feature
- [ ] `fix`: Bug fix
- [ ] `perf`: Performance / latency improvement
- [ ] `refactor`: Refactoring (no behavior change)
- [ ] `docs`: Documentation
- [ ] `test`: Tests
- [ ] `ci`: CI/CD or automation
- [ ] `chore`: Maintenance / release prep

## Verification Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --all-targets -- -D warnings` passes
- [ ] `cargo test` passes
- [ ] Manual Windows check performed if touching `#[cfg(windows)]` / WASAPI / GUI (`--list`, `--run`, `--gui`)
- [ ] Real-time audio thread remains allocation-free and drops no devices on `audio_main`
- [ ] `VirtualLock`-ed buffers are never resized or reallocated
- [ ] If `src/sync_core.rs` constants/predicates changed, `rattle-spec/src/sync_kernel.rt` and `rattle-spec/specs/SyncSpecs.antt` were updated in lockstep
- [ ] User-facing strings in `src/gui.rs` and `src/main.rs` remain in Spanish
- [ ] `sync-audio.ini` and private device GUIDs are **not** included in this PR
