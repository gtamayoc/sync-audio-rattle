//! Decoupled two-thread real-time audio mirroring engine.
//!
//! - **Control thread**: monitors configuration changes, opens/reopens WASAPI streams
//!   without ever blocking playback, and handles hot-plug / invalidation retries.
//! - **Audio thread**: runs under MMCSS `Pro Audio` + `THREAD_PRIORITY_TIME_CRITICAL`,
//!   moves audio with zero heap allocations, tracks hardware `IAudioClock` drift,
//!   and auto-resyncs instantaneously with crossfade if the OS stalls.

use crate::config::RoutingMode;
use crate::sync_core::PipelineStats;

/// Per-target status snapshot exposed to the GUI and CLI.
#[derive(Debug, Clone)]
pub struct TargetStatus {
    pub id: String,
    pub state: TargetState,
    pub stats: PipelineStats,
    pub format: String,
    pub last_error: Option<String>,
}

/// Lifecycle state for each configured output endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    Idle,
    Playing,
    IsSource,
    Reopening,
    Error,
}

/// Thread-safe snapshot of the running engine.
#[derive(Debug, Clone, Default)]
pub struct EngineTelemetry {
    pub running: bool,
    pub mode: RoutingMode,
    pub source_id: String,
    pub source_format: String,
    pub source_error: Option<String>,
    pub capturing: bool,
    pub max_skew_ms: f64,
    pub targets: Vec<TargetStatus>,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::config::{AppConfig, DeviceConfig};
    use crate::rt_mem::qpc_seconds;
    use crate::sync_core::{inter_device_skew_exceeded, OutputPipeline, StreamFormat};
    use crate::wasapi::{
        create_enumerator, default_render_id, ComGuard, HandleGuard, LoopbackSource, MmcssGuard,
        RenderTarget,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{SetEvent, WaitForMultipleObjects};

    const MAXIMUM_WAIT_OBJECTS: usize = 64;

    const STATUS_INTERVAL_SEC: f64 = 0.20;
    const RETRY_INVALIDATED_SEC: f64 = 0.30;
    const RETRY_ERROR_SEC: f64 = 2.0;

    struct ActiveTarget {
        id: String,
        gen: u64,
        source_gen: u64,
        stream: RenderTarget,
        pipeline: OutputPipeline,
        out_scratch: Vec<f32>,
    }

    enum Command {
        SetSource {
            gen: u64,
            stream: Box<LoopbackSource>,
        },
        ClearSource,
        AddTarget(Box<ActiveTarget>),
        RemoveTarget(String),
        UpdateControls {
            id: String,
            offset_ms: f64,
            gain: f32,
            invert_phase: bool,
        },
    }

    struct Failure {
        is_source: bool,
        id: String,
        gen: u64,
        message: String,
        fast_retry: bool,
    }

    #[derive(Clone)]
    struct SlotSnapshot {
        id: String,
        state: TargetState,
        last_error: Option<String>,
    }

    struct Slot {
        id: String,
        state: TargetState,
        gen: u64,
        retry_at: f64,
        last_error: Option<String>,
    }

    struct Shared {
        mu: Mutex<SharedState>,
        quit: AtomicBool,
        force_resync: AtomicBool,
        audio_wake: HandleGuard,
        control_wake: HandleGuard,
    }

    // SAFETY: Win32 event handles are thread-safe kernel objects.
    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}

    struct SharedState {
        pending_config: AppConfig,
        config_dirty: bool,
        commands: Vec<Command>,
        failures: Vec<Failure>,
        dead_sources: Vec<LoopbackSource>,
        dead_targets: Vec<ActiveTarget>,
        control_slots: Vec<SlotSnapshot>,
        telemetry: EngineTelemetry,
    }

    /// Handle owning the control and audio threads.
    pub struct AudioEngine {
        shared: Arc<Shared>,
        audio_thread: Option<JoinHandle<()>>,
        control_thread: Option<JoinHandle<()>>,
    }

    impl AudioEngine {
        pub fn start(initial_config: AppConfig) -> windows::core::Result<Self> {
            let shared = Arc::new(Shared {
                mu: Mutex::new(SharedState {
                    pending_config: initial_config.clone(),
                    config_dirty: true,
                    commands: Vec::new(),
                    failures: Vec::new(),
                    dead_sources: Vec::new(),
                    dead_targets: Vec::new(),
                    control_slots: Vec::new(),
                    telemetry: EngineTelemetry {
                        running: true,
                        mode: initial_config.mode,
                        ..EngineTelemetry::default()
                    },
                }),
                quit: AtomicBool::new(false),
                force_resync: AtomicBool::new(false),
                audio_wake: HandleGuard::create_auto_event()?,
                control_wake: HandleGuard::create_auto_event()?,
            });

            let shared_audio = Arc::clone(&shared);
            let audio_thread = thread::Builder::new()
                .name("sync-audio-rt".to_owned())
                .spawn(move || audio_main(shared_audio))
                .expect("spawn audio thread");

            let shared_ctrl = Arc::clone(&shared);
            let control_thread = thread::Builder::new()
                .name("sync-audio-ctrl".to_owned())
                .spawn(move || control_main(shared_ctrl))
                .expect("spawn control thread");

            Ok(Self {
                shared,
                audio_thread: Some(audio_thread),
                control_thread: Some(control_thread),
            })
        }

        pub fn update_config(&self, cfg: AppConfig) {
            if let Ok(mut state) = self.shared.mu.lock() {
                state.pending_config = cfg;
                state.config_dirty = true;
            }
            unsafe {
                let _ = SetEvent(self.shared.control_wake.raw());
            }
        }

        pub fn force_resync(&self) {
            self.shared.force_resync.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(self.shared.audio_wake.raw());
            }
        }

        #[must_use]
        pub fn telemetry(&self) -> EngineTelemetry {
            self.shared
                .mu
                .lock()
                .map(|s| s.telemetry.clone())
                .unwrap_or_default()
        }

        pub fn stop(&mut self) {
            self.shared.quit.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(self.shared.audio_wake.raw());
                let _ = SetEvent(self.shared.control_wake.raw());
            }
            if let Some(h) = self.audio_thread.take() {
                let _ = h.join();
            }
            if let Some(h) = self.control_thread.take() {
                let _ = h.join();
            }
        }
    }

    impl Drop for AudioEngine {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn send_cmd(shared: &Shared, cmd: Command) {
        if let Ok(mut st) = shared.mu.lock() {
            st.commands.push(cmd);
        }
        unsafe {
            let _ = SetEvent(shared.audio_wake.raw());
        }
    }

    fn control_main(shared: Arc<Shared>) {
        let _com = match ComGuard::init_mta() {
            Ok(g) => g,
            Err(_) => return,
        };
        let enumerator = match create_enumerator() {
            Ok(e) => e,
            Err(err) => {
                if let Ok(mut st) = shared.mu.lock() {
                    st.telemetry.source_error = Some(err.to_string());
                }
                return;
            }
        };

        let mut cfg = AppConfig::default();
        let mut slots: Vec<Slot> = Vec::new();
        let mut source_open = false;
        let mut source_id = String::new();
        let mut source_gen = 0_u64;
        let mut source_fmt = StreamFormat::default();
        let mut source_retry_at = 0.0_f64;
        let mut source_error: Option<String> = None;
        let mut next_gen = 1_u64;
        let mut last_default_check = 0.0_f64;

        while !shared.quit.load(Ordering::Acquire) {
            let mut dirty = false;
            let mut failures = Vec::new();
            let mut old_sources = Vec::new();
            let mut old_targets = Vec::new();
            {
                if let Ok(mut st) = shared.mu.lock() {
                    if st.config_dirty {
                        let new_cfg = st.pending_config.clone();
                        let mode_changed = new_cfg.mode != cfg.mode
                            || new_cfg.virtual_source_id != cfg.virtual_source_id;
                        if mode_changed {
                            source_retry_at = 0.0;
                            source_error = None;
                        }
                        // Fast path: push updated offset/gain/phase live without reopening streams.
                        for dev in &new_cfg.devices {
                            if dev.selected {
                                st.commands.push(Command::UpdateControls {
                                    id: dev.id.clone(),
                                    offset_ms: f64::from(dev.offset_ms),
                                    gain: dev.gain,
                                    invert_phase: dev.invert_phase,
                                });
                            }
                        }
                        cfg = new_cfg;
                        st.config_dirty = false;
                        dirty = true;
                    }
                    std::mem::swap(&mut failures, &mut st.failures);
                    std::mem::swap(&mut old_sources, &mut st.dead_sources);
                    std::mem::swap(&mut old_targets, &mut st.dead_targets);
                }
            }
            // Drop old WASAPI objects here, off the real-time audio thread.
            drop(old_targets);
            drop(old_sources);
            unsafe {
                let _ = SetEvent(shared.audio_wake.raw());
            }

            let now = qpc_seconds();

            for fail in failures {
                let delay = if fail.fast_retry {
                    RETRY_INVALIDATED_SEC
                } else {
                    RETRY_ERROR_SEC
                };
                if fail.is_source {
                    if source_open && fail.gen == source_gen {
                        source_open = false;
                        source_error = Some(fail.message);
                        source_retry_at = now + delay;
                        for s in &mut slots {
                            if s.state == TargetState::Playing {
                                s.state = TargetState::Reopening;
                                s.retry_at = 0.0;
                            }
                        }
                    }
                } else if let Some(slot) = slots.iter_mut().find(|s| s.id == fail.id) {
                    if slot.gen == fail.gen {
                        slot.state = if fail.fast_retry {
                            TargetState::Reopening
                        } else {
                            TargetState::Error
                        };
                        slot.last_error = Some(fail.message);
                        slot.retry_at = now + delay;
                    }
                }
                dirty = true;
            }

            // Periodically check if Windows default device changed in Loopback mode.
            if now - last_default_check >= 1.0 {
                last_default_check = now;
                if cfg.mode == RoutingMode::Loopback {
                    if let Ok(def_id) = default_render_id(&enumerator) {
                        if def_id != source_id {
                            dirty = true;
                        }
                    }
                }
                if !source_open && now >= source_retry_at {
                    dirty = true;
                }
                if slots.iter().any(|s| {
                    s.state != TargetState::Playing
                        && s.state != TargetState::IsSource
                        && now >= s.retry_at
                }) {
                    dirty = true;
                }
            }

            if dirty {
                // Reconcile selected target slots.
                let selected: Vec<&DeviceConfig> =
                    cfg.devices.iter().filter(|d| d.selected).collect();
                let mut next_slots = Vec::with_capacity(selected.len());
                for dev in &selected {
                    if let Some(pos) = slots.iter().position(|s| s.id == dev.id) {
                        next_slots.push(slots.remove(pos));
                    } else {
                        next_slots.push(Slot {
                            id: dev.id.clone(),
                            state: TargetState::Idle,
                            gen: 0,
                            retry_at: 0.0,
                            last_error: None,
                        });
                    }
                }
                for removed in slots.drain(..) {
                    if removed.state == TargetState::Playing {
                        send_cmd(&shared, Command::RemoveTarget(removed.id));
                    }
                }
                slots = next_slots;

                // Determine desired source endpoint.
                let wanted_source = match cfg.mode {
                    RoutingMode::Loopback => default_render_id(&enumerator).unwrap_or_default(),
                    RoutingMode::DualOutVirtual => {
                        cfg.virtual_source_id.clone().unwrap_or_default()
                    }
                };

                if source_open && wanted_source != source_id {
                    send_cmd(&shared, Command::ClearSource);
                    source_open = false;
                    for s in &mut slots {
                        if s.state == TargetState::Playing {
                            s.state = TargetState::Idle;
                            s.retry_at = 0.0;
                        }
                    }
                }

                source_id = wanted_source;
                if !source_open && !source_id.is_empty() && now >= source_retry_at {
                    match LoopbackSource::open(&enumerator, &source_id) {
                        Ok(src) => {
                            source_fmt = StreamFormat {
                                channels: src.format.channels as usize,
                                mask: src.format.channel_mask,
                                rate: f64::from(src.format.sample_rate),
                            };
                            source_gen = next_gen;
                            next_gen += 1;
                            source_open = true;
                            source_error = None;
                            send_cmd(
                                &shared,
                                Command::SetSource {
                                    gen: source_gen,
                                    stream: Box::new(src),
                                },
                            );
                        }
                        Err(err) => {
                            source_error = Some(err.to_string());
                            source_retry_at = now + RETRY_ERROR_SEC;
                        }
                    }
                } else if source_id.is_empty() && cfg.mode == RoutingMode::DualOutVirtual {
                    source_error = Some("Selecciona un dispositivo de cable virtual".to_owned());
                }

                // Reconcile each target slot.
                for slot in &mut slots {
                    if cfg.mode == RoutingMode::Loopback && slot.id == source_id {
                        if slot.state == TargetState::Playing {
                            send_cmd(&shared, Command::RemoveTarget(slot.id.clone()));
                        }
                        slot.state = TargetState::IsSource;
                        continue;
                    }
                    if !source_open {
                        slot.state = TargetState::Idle;
                        continue;
                    }
                    if slot.state == TargetState::Playing || now < slot.retry_at {
                        continue;
                    }
                    let Some(dev_cfg) = cfg.find_device(&slot.id) else {
                        continue;
                    };
                    match RenderTarget::open(&enumerator, &slot.id) {
                        Ok(stream) => {
                            let dst_fmt = StreamFormat {
                                channels: stream.format.channels as usize,
                                mask: stream.format.channel_mask,
                                rate: f64::from(stream.format.sample_rate),
                            };
                            let chunk_sec = f64::from(stream.period_frames) / dst_fmt.rate;
                            let wasapi_queue_sec = (f64::from(stream.queue_frames)
                                - f64::from(stream.period_frames) * 0.5)
                                / dst_fmt.rate;
                            let mut pipeline = OutputPipeline::new(
                                source_fmt,
                                dst_fmt,
                                chunk_sec,
                                cfg.base_margin_ms,
                                f64::from(dev_cfg.offset_ms),
                                cfg.resync_threshold_ms,
                                dev_cfg.gain,
                                dev_cfg.invert_phase,
                            );
                            pipeline.set_wasapi_queue_sec(wasapi_queue_sec);
                            let out_scratch =
                                vec![0.0_f32; stream.buffer_frames as usize * dst_fmt.channels];
                            let gen = next_gen;
                            next_gen += 1;
                            slot.gen = gen;
                            slot.state = TargetState::Playing;
                            slot.last_error = None;
                            send_cmd(
                                &shared,
                                Command::AddTarget(Box::new(ActiveTarget {
                                    id: slot.id.clone(),
                                    gen,
                                    source_gen,
                                    stream,
                                    pipeline,
                                    out_scratch,
                                })),
                            );
                        }
                        Err(err) => {
                            slot.state = TargetState::Error;
                            slot.last_error = Some(err.to_string());
                            slot.retry_at = now + RETRY_ERROR_SEC;
                        }
                    }
                }

                if let Ok(mut st) = shared.mu.lock() {
                    st.telemetry.mode = cfg.mode;
                    st.telemetry.source_id = source_id.clone();
                    st.telemetry.source_error = source_error.clone();
                    let slot_snaps: Vec<SlotSnapshot> = slots
                        .iter()
                        .map(|s| SlotSnapshot {
                            id: s.id.clone(),
                            state: s.state,
                            last_error: s.last_error.clone(),
                        })
                        .collect();
                    for s in &slot_snaps {
                        if let Some(t) = st.telemetry.targets.iter_mut().find(|t| t.id == s.id) {
                            t.state = s.state;
                            t.last_error = s.last_error.clone();
                        } else {
                            st.telemetry.targets.push(TargetStatus {
                                id: s.id.clone(),
                                state: s.state,
                                stats: PipelineStats::default(),
                                format: String::new(),
                                last_error: s.last_error.clone(),
                            });
                        }
                    }
                    st.telemetry
                        .targets
                        .retain(|t| slot_snaps.iter().any(|s| s.id == t.id));
                    st.control_slots = slot_snaps;
                }
            }

            unsafe {
                windows::Win32::System::Threading::WaitForSingleObject(
                    shared.control_wake.raw(),
                    250,
                );
            }
        }
    }

    fn audio_main(shared: Arc<Shared>) {
        let _com = match ComGuard::init_mta() {
            Ok(g) => g,
            Err(_) => return,
        };
        let _mmcss = MmcssGuard::enter_pro_audio();

        let mut source: Option<(u64, LoopbackSource)> = None;
        let mut targets: Vec<ActiveTarget> = Vec::new();
        let mut last_publish = 0.0_f64;
        let mut last_skew_check = 0.0_f64;
        let mut last_watchdog_resync = 0.0_f64;
        let mut max_skew_ms = 0.0_f64;

        while !shared.quit.load(Ordering::Acquire) {
            // Drain pending control commands.
            let mut cmds = Vec::new();
            if let Ok(mut st) = shared.mu.lock() {
                if !st.commands.is_empty() {
                    std::mem::swap(&mut cmds, &mut st.commands);
                }
            }
            for cmd in cmds {
                match cmd {
                    Command::SetSource { gen, stream } => {
                        drop_source(&shared, &mut source, &mut targets, None);
                        source = Some((gen, *stream));
                    }
                    Command::ClearSource => {
                        drop_source(&shared, &mut source, &mut targets, None);
                    }
                    Command::AddTarget(target) => {
                        let same_source = source
                            .as_ref()
                            .map(|(g, _)| *g == target.source_gen)
                            .unwrap_or(false);
                        if same_source {
                            targets.push(*target);
                        } else if let Ok(mut st) = shared.mu.lock() {
                            st.failures.push(Failure {
                                is_source: false,
                                id: target.id.clone(),
                                gen: target.gen,
                                message: "source changed".to_owned(),
                                fast_retry: true,
                            });
                            st.dead_targets.push(*target);
                        }
                    }
                    Command::RemoveTarget(id) => {
                        if let Some(idx) = targets.iter().position(|t| t.id == id) {
                            let removed = targets.remove(idx);
                            if let Ok(mut st) = shared.mu.lock() {
                                st.dead_targets.push(removed);
                            }
                            unsafe {
                                let _ = SetEvent(shared.control_wake.raw());
                            }
                        }
                    }
                    Command::UpdateControls {
                        id,
                        offset_ms,
                        gain,
                        invert_phase,
                    } => {
                        if let Some(t) = targets.iter_mut().find(|t| t.id == id) {
                            t.pipeline.set_user_controls(offset_ms, gain, invert_phase);
                        }
                    }
                }
            }

            let mut publish_now = false;
            if shared.force_resync.swap(false, Ordering::AcqRel) {
                let now = qpc_seconds();
                // First reset transient margins/packets across all targets before computing shared base.
                for t in &mut targets {
                    t.pipeline.reset_transient_latency();
                }
                let common_base = targets
                    .iter()
                    .map(|t| t.pipeline.min_total_latency_sec())
                    .fold(0.0_f64, f64::max);
                for t in &mut targets {
                    t.pipeline.set_group_base_latency(common_base);
                    t.pipeline.force_resync(now);
                }
                last_watchdog_resync = now;
                publish_now = true;
            }

            // Wait on control wake + source + target events.
            let mut handles = [HANDLE::default(); MAXIMUM_WAIT_OBJECTS];
            let mut count = 0_usize;
            handles[count] = shared.audio_wake.raw();
            count += 1;
            if let Some((_, ref src)) = source {
                if let Some(ev) = src.event_handle() {
                    if count < handles.len() {
                        handles[count] = ev;
                        count += 1;
                    }
                }
            }
            for t in &targets {
                if count < handles.len() {
                    handles[count] = t.stream.event_handle();
                    count += 1;
                }
            }
            let timeout = if source.is_some() { 10 } else { 150 };
            unsafe {
                WaitForMultipleObjects(&handles[..count], false, timeout);
            }
            if shared.quit.load(Ordering::Acquire) {
                break;
            }

            let now = qpc_seconds();

            // Drain loopback capture packets into all target pipelines.
            let mut source_failed: Option<(String, bool)> = None;
            if let Some((_, ref mut src)) = source {
                loop {
                    match src.read_packet() {
                        Ok(Some((frames, silent, samples))) => {
                            let input = if silent { None } else { Some(samples) };
                            for t in &mut targets {
                                t.pipeline.push(input, frames as usize, now);
                            }
                        }
                        Ok(None) => break,
                        Err(err) => {
                            let invalidated = err.code().0 == 0x8889_0004_u32 as i32;
                            source_failed = Some((err.to_string(), invalidated));
                            break;
                        }
                    }
                }
                src.feed_keepalive_silence();
            }
            if let Some((msg, fast)) = source_failed {
                drop_source(&shared, &mut source, &mut targets, Some((msg, fast)));
            }

            // Keep all active outputs pinned to the same total end-to-end latency.
            if !targets.is_empty() {
                let common_base = targets
                    .iter()
                    .map(|t| t.pipeline.min_total_latency_sec())
                    .fold(0.0_f64, f64::max);
                for t in &mut targets {
                    t.pipeline.set_group_base_latency(common_base);
                }
            }

            // Service each active render target using hardware clock + zero-alloc scratch.
            let mut i = 0_usize;
            while i < targets.len() {
                let target = &mut targets[i];
                if let Some((dev_sec, qpc_sec)) = target.stream.clock_sample() {
                    target.pipeline.observe_hardware_clock(dev_sec, qpc_sec);
                }
                let res = (|| -> windows::core::Result<()> {
                    let padding = target.stream.current_padding()?;
                    if padding >= target.stream.queue_frames {
                        return Ok(());
                    }
                    let frames = target.stream.queue_frames - padding;
                    let sample_count = frames as usize * target.stream.format.channels as usize;
                    let out = &mut target.out_scratch[..sample_count];
                    let audible = target.pipeline.pull(out, frames as usize, now);
                    target.stream.write_frames(frames, out, audible)
                })();
                if let Err(err) = res {
                    let invalidated = err.code().0 == 0x8889_0004_u32 as i32;
                    let dead = targets.remove(i);
                    if let Ok(mut st) = shared.mu.lock() {
                        st.failures.push(Failure {
                            is_source: false,
                            id: dead.id.clone(),
                            gen: dead.gen,
                            message: err.to_string(),
                            fast_retry: invalidated,
                        });
                        st.dead_targets.push(dead);
                    }
                    unsafe {
                        let _ = SetEvent(shared.control_wake.raw());
                    }
                } else {
                    i += 1;
                }
            }

            // Group skew watchdog: resync all outputs simultaneously if A<->B skew > 3.5 ms.
            if now - last_skew_check >= 0.10 {
                last_skew_check = now;
                let mut min_lat = f64::INFINITY;
                let mut max_lat = f64::NEG_INFINITY;
                let mut active_count = 0_usize;
                for t in &targets {
                    let st = t.pipeline.stats();
                    if !st.priming {
                        let norm = st.latency_ms - st.offset_ms;
                        min_lat = min_lat.min(norm);
                        max_lat = max_lat.max(norm);
                        active_count += 1;
                    }
                }
                if active_count >= 2 {
                    max_skew_ms = (max_lat - min_lat).max(0.0);
                    let max_us = (max_lat * 1000.0).round() as i64;
                    let min_us = (min_lat * 1000.0).round() as i64;
                    if inter_device_skew_exceeded(max_us, min_us, 3_500)
                        && now - last_watchdog_resync >= 0.50
                    {
                        for t in &mut targets {
                            t.pipeline.reset_transient_latency();
                        }
                        let common_base = targets
                            .iter()
                            .map(|t| t.pipeline.min_total_latency_sec())
                            .fold(0.0_f64, f64::max);
                        for t in &mut targets {
                            t.pipeline.set_group_base_latency(common_base);
                            t.pipeline.force_resync(now);
                        }
                        last_watchdog_resync = now;
                        publish_now = true;
                    }
                } else {
                    max_skew_ms = 0.0;
                }
            }

            if publish_now || now - last_publish >= STATUS_INTERVAL_SEC {
                last_publish = now;
                let source_format = source
                    .as_ref()
                    .map(|(_, s)| s.format.describe())
                    .unwrap_or_default();
                let capturing = source.is_some();
                let snap_targets: Vec<TargetStatus> = targets
                    .iter()
                    .map(|t| TargetStatus {
                        id: t.id.clone(),
                        state: TargetState::Playing,
                        stats: t.pipeline.stats(),
                        format: t.stream.format.describe(),
                        last_error: None,
                    })
                    .collect();
                if let Ok(mut st) = shared.mu.lock() {
                    st.telemetry.capturing = capturing;
                    st.telemetry.source_format = source_format;
                    st.telemetry.max_skew_ms = max_skew_ms;
                    let mut merged = snap_targets;
                    for slot in &st.control_slots {
                        if !merged.iter().any(|t| t.id == slot.id) {
                            merged.push(TargetStatus {
                                id: slot.id.clone(),
                                state: slot.state,
                                stats: PipelineStats::default(),
                                format: String::new(),
                                last_error: slot.last_error.clone(),
                            });
                        }
                    }
                    st.telemetry.targets = merged;
                }
            }
        }

        drop_source(&shared, &mut source, &mut targets, None);
    }

    fn drop_source(
        shared: &Shared,
        source: &mut Option<(u64, LoopbackSource)>,
        targets: &mut Vec<ActiveTarget>,
        failure: Option<(String, bool)>,
    ) {
        if source.is_none() && targets.is_empty() {
            return;
        }
        if let Ok(mut st) = shared.mu.lock() {
            if let Some((gen, src)) = source.take() {
                if let Some((msg, fast)) = failure {
                    st.failures.push(Failure {
                        is_source: true,
                        id: src.id.clone(),
                        gen,
                        message: msg,
                        fast_retry: fast,
                    });
                }
                st.dead_sources.push(src);
            }
            st.dead_targets.append(targets);
        }
        unsafe {
            let _ = SetEvent(shared.control_wake.raw());
        }
    }
}

#[cfg(windows)]
pub use imp::AudioEngine;
