//! Core synchronization engine mirroring `rattle-spec/src/sync_kernel.rt`.
//!
//! Includes:
//! - Deterministic `clamp_ppm` / `ring_slot` / `needs_instant_resync` matching the Rattle contracts
//! - `ClockTracker` for hardware `IAudioClock` vs QPC drift estimation
//! - `SyncController` dual-phase PLL with learned-drift preservation across resyncs
//! - `ResamplingFifo` Kaiser-windowed sinc interpolator with mirrored double buffer and RAM locking
//! - `OutputPipeline` with per-device offset, zero-allocation hot path, fast recovery, and crossfade

use crate::dsp::{apply_channel_matrix, build_channel_matrix, is_identity_matrix};
use crate::rt_mem::{lock_slice_in_ram, RamLockGuard};

/// Maximum relative resampling adjustment in parts per million (`±0.5%`),
/// matching `SyncSpecs.MAX_ADJUST_PPM` in `rattle-spec/specs/SyncSpecs.antt`.
pub const MAX_ADJUST_PPM: i64 = 5_000;

/// Maximum relative resampling adjustment as a unitless ratio.
pub const MAX_ADJUST_RATIO: f64 = 0.005;

/// Clamps an adjustment in ppm to `[-MAX_ADJUST_PPM, MAX_ADJUST_PPM]`.
/// Mirrors `sync_kernel.rt::clamp_ppm`.
#[must_use]
pub const fn clamp_ppm(raw_ppm: i64) -> i64 {
    if raw_ppm < -MAX_ADJUST_PPM {
        -MAX_ADJUST_PPM
    } else if raw_ppm > MAX_ADJUST_PPM {
        MAX_ADJUST_PPM
    } else {
        raw_ppm
    }
}

/// Computes the physical ring-buffer slot for a power-of-two mask (`capacity - 1`).
/// Mirrors `sync_kernel.rt::ring_slot`.
#[must_use]
pub const fn ring_slot(pos: u64, cap_mask: u64) -> u64 {
    pos & cap_mask
}

/// Returns `true` when `|err_us| > threshold_us`.
/// Mirrors `sync_kernel.rt::needs_instant_resync`.
#[must_use]
pub const fn needs_instant_resync(err_us: i64, threshold_us: i64) -> bool {
    err_us > threshold_us || err_us < -threshold_us
}

/// Clamps nominal capture packet duration to `[5 ms, 20 ms]`.
/// Mirrors `sync_kernel.rt::clamp_packet_us` so OS burst packets never inflate latency.
#[must_use]
pub const fn clamp_packet_us(raw_us: i64) -> i64 {
    if raw_us < 5_000 {
        5_000
    } else if raw_us > 20_000 {
        20_000
    } else {
        raw_us
    }
}

/// Returns `true` when two physical outputs differ by more than `max_skew_us`.
/// Mirrors `sync_kernel.rt::inter_device_skew_exceeded`.
#[must_use]
pub const fn inter_device_skew_exceeded(lat_a_us: i64, lat_b_us: i64, max_skew_us: i64) -> bool {
    let diff = lat_a_us - lat_b_us;
    diff > max_skew_us || diff < -max_skew_us
}

/// Audio stream format description used by [`OutputPipeline`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamFormat {
    pub channels: usize,
    pub mask: u32,
    pub rate: f64,
}

impl Default for StreamFormat {
    fn default() -> Self {
        Self {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        }
    }
}

/// Runtime telemetry snapshot for one output pipeline.
#[derive(Debug, Clone, Copy, Default)]
pub struct PipelineStats {
    pub priming: bool,
    pub latency_ms: f64,
    pub target_ms: f64,
    pub offset_ms: f64,
    pub error_ms: f64,
    pub drift_ppm: f64,
    pub adjust_ppm: f64,
    pub hw_drift_ppm: f64,
    pub margin_ms: f64,
    pub underruns: u32,
    pub resyncs: u32,
    pub ram_locked: bool,
}

/// Estimates actual hardware clock drift (in ppm) from `(device_clock_sec, qpc_sec)` pairs.
///
/// Rejects extreme jumps caused by OS stalls or device invalidation so the learned
/// crystal offset remains rock-steady under heavy RAM/CPU pressure.
#[derive(Debug, Clone, Copy)]
pub struct ClockTracker {
    has_anchor: bool,
    start_dev_sec: f64,
    start_qpc_sec: f64,
    last_qpc_sec: f64,
    last_dev_sec: f64,
    estimated_ppm: f64,
    samples: u64,
}

impl Default for ClockTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockTracker {
    #[must_use]
    pub fn new() -> Self {
        Self {
            has_anchor: false,
            start_dev_sec: 0.0,
            start_qpc_sec: 0.0,
            last_qpc_sec: 0.0,
            last_dev_sec: 0.0,
            estimated_ppm: 0.0,
            samples: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Feeds a hardware clock measurement: `position / frequency` and monotonic `qpc_sec`.
    pub fn observe(&mut self, dev_sec: f64, qpc_sec: f64) {
        if !dev_sec.is_finite() || !qpc_sec.is_finite() {
            return;
        }
        if !self.has_anchor {
            self.has_anchor = true;
            self.start_dev_sec = dev_sec;
            self.start_qpc_sec = qpc_sec;
            self.last_dev_sec = dev_sec;
            self.last_qpc_sec = qpc_sec;
            return;
        }

        let dt_qpc = qpc_sec - self.last_qpc_sec;
        let dt_dev = dev_sec - self.last_dev_sec;
        // Reject stalled or backwards readings.
        if dt_qpc <= 0.0 || dt_qpc > 0.25 || dt_dev < 0.0 {
            self.start_dev_sec = dev_sec;
            self.start_qpc_sec = qpc_sec;
            self.last_dev_sec = dev_sec;
            self.last_qpc_sec = qpc_sec;
            return;
        }

        self.last_qpc_sec = qpc_sec;
        self.last_dev_sec = dev_sec;

        let span_qpc = qpc_sec - self.start_qpc_sec;
        if span_qpc < 0.5 {
            return;
        }
        let span_dev = dev_sec - self.start_dev_sec;
        let ratio = span_dev / span_qpc;
        let ppm = (ratio - 1.0) * 1_000_000.0;
        // Physical audio crystals sit well within ±5000 ppm.
        if ppm.abs() <= MAX_ADJUST_PPM as f64 {
            let alpha = if self.samples < 20 { 0.15 } else { 0.03 };
            self.estimated_ppm += alpha * (ppm - self.estimated_ppm);
            self.samples += 1;
        }
    }

    /// Estimated hardware clock drift in ppm relative to the system QPC clock.
    #[must_use]
    pub fn drift_ppm(&self) -> f64 {
        self.estimated_ppm
    }
}

/// Dual-phase PI/PLL controller keeping the virtual FIFO fill pinned to `target_sec`.
#[derive(Debug, Clone, Copy)]
pub struct SyncController {
    target_sec: f64,
    smoothed_sec: f64,
    integral: f64,
    adjust: f64,
    elapsed_sec: f64,
    fast_lock_remaining: f64,
    primed: bool,
}

impl SyncController {
    const SMOOTHING_SEC: f64 = 0.6;
    const SMOOTHING_FAST_SEC: f64 = 0.25;
    const ACQUIRE_SEC: f64 = 8.0;
    const ACQUIRE_P: f64 = 0.60;
    const ACQUIRE_I: f64 = 0.05;
    const TRACK_P: f64 = 0.14;
    const TRACK_I: f64 = 0.002;

    #[must_use]
    pub fn new(target_sec: f64) -> Self {
        Self {
            target_sec,
            smoothed_sec: target_sec,
            integral: 0.0,
            adjust: 0.0,
            elapsed_sec: 0.0,
            fast_lock_remaining: 0.0,
            primed: false,
        }
    }

    pub fn reset(&mut self, target_sec: f64) {
        self.target_sec = target_sec;
        self.smoothed_sec = target_sec;
        self.integral = 0.0;
        self.adjust = 0.0;
        self.elapsed_sec = 0.0;
        self.fast_lock_remaining = 0.0;
        self.primed = false;
    }

    pub fn set_target(&mut self, target_sec: f64) {
        self.target_sec = target_sec;
    }

    /// Re-anchors the smoothed level after a seek/resync while keeping the learned drift.
    pub fn resync(&mut self, fill_sec: f64) {
        self.smoothed_sec = fill_sec;
        self.primed = true;
    }

    /// Activates rapid re-acquisition for `duration_sec` while preserving the learned drift.
    pub fn trigger_fast_reacquire(&mut self, duration_sec: f64) {
        self.fast_lock_remaining = duration_sec.max(0.0);
    }

    /// Updates the PLL with the current virtual fill (seconds) and elapsed `dt`.
    /// Hardware drift is tracked separately for telemetry so it never fights the closed loop.
    pub fn update(&mut self, fill_sec: f64, dt: f64, _hw_drift_ppm: f64) -> f64 {
        if !self.primed {
            self.resync(fill_sec);
        }
        let dt = dt.clamp(0.0, 0.1);
        let fast = self.elapsed_sec < Self::ACQUIRE_SEC || self.fast_lock_remaining > 0.0;
        let smooth_tc = if fast {
            Self::SMOOTHING_FAST_SEC
        } else {
            Self::SMOOTHING_SEC
        };
        let alpha = 1.0 - (-dt / smooth_tc).exp();
        self.smoothed_sec += alpha * (fill_sec - self.smoothed_sec);

        self.elapsed_sec += dt;
        if self.fast_lock_remaining > 0.0 {
            self.fast_lock_remaining = (self.fast_lock_remaining - dt).max(0.0);
        }
        let (kp, ki) = if fast {
            (Self::ACQUIRE_P, Self::ACQUIRE_I)
        } else {
            (Self::TRACK_P, Self::TRACK_I)
        };

        let err = self.smoothed_sec - self.target_sec;
        self.integral = (self.integral + ki * err * dt).clamp(-MAX_ADJUST_RATIO, MAX_ADJUST_RATIO);

        let raw_adjust = kp * err + self.integral;
        let clamped_ppm = clamp_ppm((raw_adjust * 1_000_000.0).round() as i64);
        self.adjust = (clamped_ppm as f64) * 1e-6;
        self.adjust
    }

    #[must_use]
    pub fn adjust(&self) -> f64 {
        self.adjust
    }

    #[must_use]
    pub fn drift(&self) -> f64 {
        self.integral
    }

    #[must_use]
    pub fn smoothed_fill(&self) -> f64 {
        self.smoothed_sec
    }

    #[must_use]
    pub fn target(&self) -> f64 {
        self.target_sec
    }
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..100 {
        let kf = k as f64;
        term *= q / (kf * kf);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// Kaiser-windowed sinc resampling FIFO with mirrored double buffer so every
/// tap window is contiguous in memory.
pub struct ResamplingFifo {
    channels: usize,
    half: usize,
    step: f64,
    capacity: usize,
    cap_mask: u64,
    data: Vec<f32>,
    phases: Vec<f32>,
    coeffs: Vec<f32>,
    wpos: i64,
    rpos: i64,
    rfrac: f64,
    ram_lock: RamLockGuard,
}

impl ResamplingFifo {
    const BASE_HALF_TAPS: usize = 24;
    const PHASES: usize = 256;
    const CUTOFF: f64 = 0.95;
    const BETA: f64 = 8.0;

    #[must_use]
    pub fn new(channels: usize, src_rate: f64, dst_rate: f64, capacity_sec: f64) -> Self {
        let channels = channels.max(1);
        let src_rate = src_rate.max(1.0);
        let dst_rate = dst_rate.max(1.0);
        let step = src_rate / dst_rate;
        let scale = (dst_rate / src_rate).min(1.0);
        let half = ((Self::BASE_HALF_TAPS as f64) / scale).ceil() as usize;
        let taps = 2 * half;
        let cutoff = Self::CUTOFF * scale;
        let i0_beta = bessel_i0(Self::BETA);

        let mut phases = vec![0.0_f32; (Self::PHASES + 1) * taps];
        let mut h = vec![0.0_f64; taps];
        for p in 0..=Self::PHASES {
            let frac = (p as f64) / (Self::PHASES as f64);
            let mut sum = 0.0_f64;
            h.fill(0.0);
            for (k, hk) in h.iter_mut().enumerate() {
                let t = (k as f64 - half as f64 + 1.0) - frac;
                let x = t / (half as f64);
                if x.abs() >= 1.0 {
                    continue;
                }
                let a = core::f64::consts::PI * cutoff * t;
                let sinc = if a.abs() < 1e-12 { 1.0 } else { a.sin() / a };
                let val = sinc * bessel_i0(Self::BETA * (1.0 - x * x).sqrt()) / i0_beta;
                *hk = val;
                sum += val;
            }
            let row = &mut phases[p * taps..(p + 1) * taps];
            let norm = if sum.abs() > 1e-12 { 1.0 / sum } else { 1.0 };
            for (r, hk) in row.iter_mut().zip(h.iter()) {
                *r = (*hk * norm) as f32;
            }
        }

        let want = (src_rate * capacity_sec) as usize + 4 * half;
        let mut capacity = 1_usize;
        while capacity < want {
            capacity <<= 1;
        }
        let data = vec![0.0_f32; 2 * capacity * channels];
        let ram_lock = lock_slice_in_ram(&data);

        Self {
            channels,
            half,
            step,
            capacity,
            cap_mask: (capacity - 1) as u64,
            data,
            phases,
            coeffs: vec![0.0_f32; taps],
            wpos: 0,
            rpos: 0,
            rfrac: 0.0,
            ram_lock,
        }
    }

    pub fn clear(&mut self) {
        self.data.fill(0.0);
        self.wpos = 0;
        self.rpos = 0;
        self.rfrac = 0.0;
    }

    #[must_use]
    pub fn half_width(&self) -> usize {
        self.half
    }

    #[must_use]
    pub fn is_ram_locked(&self) -> bool {
        self.ram_lock.is_locked()
    }

    /// Input frames currently buffered ahead of the fractional read position.
    #[must_use]
    pub fn fill(&self) -> f64 {
        (self.wpos - self.rpos) as f64 - self.rfrac
    }

    /// Appends interleaved frames (or silence when `input` is `None`).
    pub fn write(&mut self, input: Option<&[f32]>, frames: usize) {
        let ch = self.channels;
        let mut remaining = frames;
        let mut src_off = 0_usize;

        while remaining > 0 {
            let slot = ring_slot(self.wpos as u64, self.cap_mask) as usize;
            let n = remaining.min(self.capacity - slot);
            let count = n * ch;
            let a_start = slot * ch;
            let b_start = (slot + self.capacity) * ch;

            if let Some(src) = input {
                let slice = &src[src_off..src_off + count];
                self.data[a_start..a_start + count].copy_from_slice(slice);
                self.data[b_start..b_start + count].copy_from_slice(slice);
                src_off += count;
            } else {
                self.data[a_start..a_start + count].fill(0.0);
                self.data[b_start..b_start + count].fill(0.0);
            }

            self.wpos += n as i64;
            remaining -= n;
        }
    }

    /// Produces up to `frames` resampled interleaved frames. Zero-fills any tail
    /// if the FIFO runs dry and returns the number of real frames produced.
    pub fn read(&mut self, output: &mut [f32], frames: usize, ratio_adjust: f64) -> usize {
        let ch = self.channels;
        let taps = 2 * self.half;
        let step = self.step * (1.0 + ratio_adjust);
        let mut produced = 0_usize;

        while produced < frames {
            if self.rpos + self.half as i64 >= self.wpos {
                break;
            }
            let pf = self.rfrac * Self::PHASES as f64;
            let p = (pf as usize).min(Self::PHASES - 1);
            let a = (pf - p as f64) as f32;
            let r0 = &self.phases[p * taps..(p + 1) * taps];
            let r1 = &self.phases[(p + 1) * taps..(p + 2) * taps];
            for k in 0..taps {
                self.coeffs[k] = r0[k] + a * (r1[k] - r0[k]);
            }

            let first = self.rpos - self.half as i64 + 1;
            let slot = ring_slot(first as u64, self.cap_mask) as usize;
            let x_start = slot * ch;
            let y_start = produced * ch;

            if ch == 2 {
                let mut acc_l = 0.0_f32;
                let mut acc_r = 0.0_f32;
                for k in 0..taps {
                    let w = self.coeffs[k];
                    let base = x_start + k * 2;
                    acc_l += w * self.data[base];
                    acc_r += w * self.data[base + 1];
                }
                output[y_start] = acc_l;
                output[y_start + 1] = acc_r;
            } else {
                for c in 0..ch {
                    output[y_start + c] = 0.0;
                }
                for k in 0..taps {
                    let w = self.coeffs[k];
                    let base = x_start + k * ch;
                    for c in 0..ch {
                        output[y_start + c] += w * self.data[base + c];
                    }
                }
            }

            self.rfrac += step;
            let whole = self.rfrac.floor();
            self.rpos += whole as i64;
            self.rfrac -= whole;
            produced += 1;
        }

        if produced < frames {
            let tail_start = produced * ch;
            let tail_end = frames * ch;
            output[tail_start..tail_end].fill(0.0);
        }
        produced
    }

    /// Repositions the read head so exactly `fill_frames` input frames remain queued.
    pub fn seek_to_fill(&mut self, fill_frames: f64) {
        let max_fill = (self.capacity as f64) - 2.0 * (self.half as f64) - 1.0;
        let clamped = fill_frames.clamp(0.0, max_fill);
        let pos = (self.wpos as f64) - clamped;
        self.rpos = pos.floor() as i64;
        self.rfrac = pos - (self.rpos as f64);
    }
}

/// Complete per-output pipeline: channel mapping, offset delay, drift PLL,
/// fast resync with crossfade, gain, and phase inversion.
pub struct OutputPipeline {
    src: StreamFormat,
    dst: StreamFormat,
    chunk_sec: f64,
    wasapi_queue_sec: f64,
    group_base_sec: Option<f64>,
    base_margin_sec: f64,
    margin_sec: f64,
    offset_sec: f64,
    resync_threshold_sec: f64,
    calm_sec: f64,
    packet_sec: f64,
    gain: f32,
    invert_phase: bool,
    matrix: Vec<f32>,
    passthrough: bool,
    mapped_scratch: Vec<f32>,
    crossfade_buf: Vec<f32>,
    crossfade_len: usize,
    crossfade_pos: usize,
    fifo: ResamplingFifo,
    controller: SyncController,
    clock_tracker: ClockTracker,
    last_arrival: f64,
    last_update: f64,
    have_input: bool,
    priming: bool,
    fade_in_left: usize,
    underruns: u32,
    resyncs: u32,
}

impl OutputPipeline {
    const MAX_EXCESS_SEC: f64 = 0.040;
    const MARGIN_GROW_SEC: f64 = 0.003;
    const MAX_MARGIN_SEC: f64 = 0.035;
    /// Shrinks temporary margin after 20 seconds of clean playback (vs 600s in typical repeaters).
    const CALM_SEC: f64 = 20.0;
    const FADE_SEC: f64 = 0.005;
    const MAX_OFFSET_SEC: f64 = 0.500;

    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors explicit DSP configuration fields without extra wrapper boilerplate"
    )]
    pub fn new(
        src: StreamFormat,
        dst: StreamFormat,
        chunk_sec: f64,
        base_margin_ms: f64,
        offset_ms: f64,
        resync_threshold_ms: f64,
        gain: f32,
        invert_phase: bool,
    ) -> Self {
        let matrix = build_channel_matrix(src.channels, src.mask, dst.channels, dst.mask);
        let passthrough = is_identity_matrix(&matrix, src.channels, dst.channels);
        let offset_sec = (offset_ms / 1000.0).clamp(0.0, Self::MAX_OFFSET_SEC);
        let base_margin_sec = (base_margin_ms / 1000.0).clamp(0.002, Self::MAX_MARGIN_SEC);
        let resync_threshold_sec = (resync_threshold_ms / 1000.0).clamp(0.002, 0.050);

        // Allocate enough ring-buffer headroom for up to max offset + 0.65 s burst.
        let capacity_sec = offset_sec + 0.65;
        let fifo = ResamplingFifo::new(dst.channels, src.rate, dst.rate, capacity_sec);

        // Pre-allocate scratch for up to 100 ms of source frames so push() never allocates.
        let max_scratch_frames = ((src.rate * 0.1) as usize).max(4_096);
        let mapped_scratch = vec![0.0_f32; max_scratch_frames * dst.channels.max(1)];
        let fade_frames = ((dst.rate * Self::FADE_SEC) as usize).max(32);
        let crossfade_buf = vec![0.0_f32; fade_frames * dst.channels.max(1)];

        let mut pipeline = Self {
            src,
            dst,
            chunk_sec: chunk_sec.max(0.001),
            wasapi_queue_sec: 0.0,
            group_base_sec: None,
            base_margin_sec,
            margin_sec: base_margin_sec,
            offset_sec,
            resync_threshold_sec,
            calm_sec: 0.0,
            packet_sec: 0.010,
            gain,
            invert_phase,
            matrix,
            passthrough,
            mapped_scratch,
            crossfade_buf,
            crossfade_len: fade_frames,
            crossfade_pos: fade_frames,
            fifo,
            controller: SyncController::new(0.0),
            clock_tracker: ClockTracker::new(),
            last_arrival: 0.0,
            last_update: 0.0,
            have_input: false,
            priming: true,
            fade_in_left: 0,
            underruns: 0,
            resyncs: 0,
        };
        pipeline.controller.reset(pipeline.target_sec());
        pipeline
    }

    /// Sets the average hardware render queue delay contributed by WASAPI outside the FIFO.
    pub fn set_wasapi_queue_sec(&mut self, queue_sec: f64) {
        self.wasapi_queue_sec = queue_sec.max(0.0);
    }

    /// Minimum total end-to-end latency (FIFO + WASAPI queue) excluding user `offset_ms`.
    #[must_use]
    pub fn min_total_latency_sec(&self) -> f64 {
        self.min_fifo_sec() + self.wasapi_queue_sec
    }

    /// Pins this output to a shared base total latency across all active devices so
    /// differences in WASAPI queue depth or temporary margins never introduce A↔B skew.
    pub fn set_group_base_latency(&mut self, base_sec: f64) {
        self.group_base_sec = Some(base_sec.max(0.0));
    }

    fn min_fifo_sec(&self) -> f64 {
        self.packet_sec
            + self.chunk_sec
            + self.margin_sec
            + (self.fifo.half_width() as f64) / self.src.rate
    }

    #[must_use]
    pub fn target_sec(&self) -> f64 {
        let min_fifo = self.min_fifo_sec();
        let base_fifo = match self.group_base_sec {
            Some(group_base) => (group_base - self.wasapi_queue_sec).max(min_fifo),
            None => min_fifo,
        };
        base_fifo + self.offset_sec
    }

    pub fn set_user_controls(&mut self, offset_ms: f64, gain: f32, invert_phase: bool) {
        self.offset_sec = (offset_ms / 1000.0).clamp(0.0, Self::MAX_OFFSET_SEC);
        self.gain = gain.clamp(0.0, 4.0);
        self.invert_phase = invert_phase;
    }

    pub fn observe_hardware_clock(&mut self, dev_sec: f64, qpc_sec: f64) {
        self.clock_tracker.observe(dev_sec, qpc_sec);
    }

    /// Resets transient margin/packet estimates before recomputing a shared group target.
    pub fn reset_transient_latency(&mut self) {
        self.margin_sec = self.base_margin_sec;
        self.packet_sec = 0.010;
        self.calm_sec = 0.0;
    }

    /// Forces an immediate jump back to the target buffer level with a smooth cosine
    /// crossfade and activates rapid re-acquisition while preserving learned drift.
    pub fn force_resync(&mut self, now: f64) {
        if !self.have_input {
            return;
        }
        self.reset_transient_latency();
        if !self.priming {
            let got_old = self.fifo.read(
                &mut self.crossfade_buf,
                self.crossfade_len,
                self.controller.adjust(),
            );
            if got_old > 0 {
                self.crossfade_pos = 0;
            }
        } else {
            self.fade_in_left = self.crossfade_len;
        }
        let target = self.target_sec();
        let seek_sec = (target - self.inflight_sec(now)).max(0.0);
        self.fifo.seek_to_fill(seek_sec * self.src.rate);
        self.controller.set_target(target);
        self.controller.resync(target);
        self.controller.trigger_fast_reacquire(3.0);
        self.resyncs += 1;
    }

    /// Pushes interleaved source frames (`None` for silence). Never allocates.
    pub fn push(&mut self, input: Option<&[f32]>, frames: usize, now: f64) {
        if frames == 0 {
            return;
        }
        // Clamp packet estimate to [5 ms, 20 ms] so OS stall bursts never inflate latency.
        let pkt_us = (((frames as f64) / self.src.rate) * 1_000_000.0).round() as i64;
        let clamped_pkt_sec = (clamp_packet_us(pkt_us) as f64) * 1e-6;
        self.packet_sec = self.packet_sec.max(clamped_pkt_sec).min(0.020);
        let ch = self.dst.channels;
        match input {
            None => self.fifo.write(None, frames),
            Some(samples) if self.passthrough => self.fifo.write(Some(samples), frames),
            Some(samples) => {
                let cap_frames = self.mapped_scratch.len() / ch.max(1);
                let mut offset_frames = 0_usize;
                while offset_frames < frames {
                    let batch = (frames - offset_frames).min(cap_frames);
                    let src_start = offset_frames * self.src.channels;
                    let src_end = src_start + batch * self.src.channels;
                    let dst_len = batch * ch;
                    apply_channel_matrix(
                        &self.matrix,
                        self.src.channels,
                        ch,
                        &samples[src_start..src_end],
                        &mut self.mapped_scratch[..dst_len],
                        batch,
                    );
                    self.fifo
                        .write(Some(&self.mapped_scratch[..dst_len]), batch);
                    offset_frames += batch;
                }
            }
        }
        self.last_arrival = now;
        self.have_input = true;

        // If the output stalled (e.g. heavy RAM paging), shed backlog immediately.
        let target = self.target_sec();
        if !self.priming && self.fifo.fill() > (target + Self::MAX_EXCESS_SEC) * self.src.rate {
            self.fifo.seek_to_fill(target * self.src.rate);
            self.controller.resync(target);
            self.fade_in_left = self.crossfade_len;
            self.resyncs += 1;
        }
    }

    /// Pulls `frames` interleaved output frames. Returns `false` while (re)priming.
    /// Never allocates.
    pub fn pull(&mut self, output: &mut [f32], frames: usize, now: f64) -> bool {
        let ch = self.dst.channels;
        let samples = frames * ch;
        let target = self.target_sec();

        if self.priming {
            if !self.have_input || self.virtual_fill_sec(now) < target {
                output[..samples].fill(0.0);
                return false;
            }
            let seek_sec = (target - self.inflight_sec(now)).max(0.0);
            self.fifo.seek_to_fill(seek_sec * self.src.rate);
            self.controller.set_target(target);
            self.controller.resync(target);
            self.last_update = now;
            self.priming = false;
            self.fade_in_left = self.crossfade_len;
        }

        let dt = now - self.last_update;
        self.last_update = now;
        // Clamp update step after long OS stalls so transient inflight spikes don't swing smoothed fill.
        let ctrl_dt = if dt > 0.05 { 0.010 } else { dt };

        self.calm_sec += ctrl_dt.max(0.0);
        if self.calm_sec > Self::CALM_SEC && self.margin_sec > self.base_margin_sec {
            self.margin_sec = (self.margin_sec - Self::MARGIN_GROW_SEC).max(self.base_margin_sec);
            self.calm_sec = 0.0;
        }

        let target = self.target_sec();
        self.controller.set_target(target);
        let adjust = self.controller.update(
            self.virtual_fill_sec(now),
            ctrl_dt,
            self.clock_tracker.drift_ppm(),
        );

        // Instant resync with click-free crossfade when drift error exceeds threshold.
        let err_us = ((self.controller.smoothed_fill() - target) * 1_000_000.0).round() as i64;
        let thr_us = (self.resync_threshold_sec * 1_000_000.0).round() as i64;
        if needs_instant_resync(err_us, thr_us) {
            // Capture a short tail from the old read position to crossfade out.
            let old_frames = self.crossfade_len;
            let got_old = self.fifo.read(&mut self.crossfade_buf, old_frames, adjust);
            if got_old > 0 {
                self.crossfade_pos = 0;
            }
            let seek_sec = (target - self.inflight_sec(now)).max(0.0);
            self.fifo.seek_to_fill(seek_sec * self.src.rate);
            self.controller.resync(target);
            self.resyncs += 1;
        }

        let got = self.fifo.read(output, frames, adjust);
        if got < frames {
            self.underruns += 1;
            self.margin_sec = (self.margin_sec + Self::MARGIN_GROW_SEC).min(Self::MAX_MARGIN_SEC);
            self.calm_sec = 0.0;
            self.priming = true;
            return false;
        }

        // Apply smooth cosine crossfade tail from previous read position if active.
        if self.crossfade_pos < self.crossfade_len {
            let total = self.crossfade_len as f32;
            for f in 0..frames {
                if self.crossfade_pos >= self.crossfade_len {
                    break;
                }
                let t = (self.crossfade_pos as f32) / total;
                let fade_in = 0.5 * (1.0 - (core::f32::consts::PI * t).cos());
                let fade_out = 1.0 - fade_in;
                for c in 0..ch {
                    let idx = f * ch + c;
                    let old_idx = self.crossfade_pos * ch + c;
                    output[idx] = output[idx] * fade_in + self.crossfade_buf[old_idx] * fade_out;
                }
                self.crossfade_pos += 1;
            }
        }

        // Apply smooth cosine fade-in after (re)priming.
        if self.fade_in_left > 0 {
            let total = self.crossfade_len as f32;
            for f in 0..frames {
                if self.fade_in_left == 0 {
                    break;
                }
                let t = (total - self.fade_in_left as f32) / total;
                let g = 0.5 * (1.0 - (core::f32::consts::PI * t).cos());
                for c in 0..ch {
                    output[f * ch + c] *= g;
                }
                self.fade_in_left -= 1;
            }
        }

        // Apply per-device gain and polarity.
        let polarity = if self.invert_phase { -1.0_f32 } else { 1.0_f32 };
        let g = self.gain * polarity;
        if (g - 1.0).abs() > f32::EPSILON {
            for sample in output.iter_mut().take(samples) {
                *sample *= g;
            }
        }
        true
    }

    #[must_use]
    pub fn stats(&self) -> PipelineStats {
        let target_ms = (self.target_sec() + self.wasapi_queue_sec) * 1000.0;
        let latency_ms = (self.controller.smoothed_fill() + self.wasapi_queue_sec) * 1000.0;
        PipelineStats {
            priming: self.priming,
            latency_ms,
            target_ms,
            offset_ms: self.offset_sec * 1000.0,
            error_ms: latency_ms - target_ms,
            drift_ppm: self.controller.drift() * 1_000_000.0,
            adjust_ppm: self.controller.adjust() * 1_000_000.0,
            hw_drift_ppm: self.clock_tracker.drift_ppm(),
            margin_ms: self.margin_sec * 1000.0,
            underruns: self.underruns,
            resyncs: self.resyncs,
            ram_locked: self.fifo.is_ram_locked(),
        }
    }

    fn inflight_sec(&self, now: f64) -> f64 {
        (now - self.last_arrival).clamp(0.0, self.packet_sec)
    }

    fn virtual_fill_sec(&self, now: f64) -> f64 {
        self.fifo.fill() / self.src.rate + self.inflight_sec(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_ppm_enforces_rattle_contract_bounds() {
        assert_eq!(clamp_ppm(20_000), MAX_ADJUST_PPM);
        assert_eq!(clamp_ppm(-20_000), -MAX_ADJUST_PPM);
        assert_eq!(clamp_ppm(125), 125);
    }

    #[test]
    fn ring_slot_stays_within_power_of_two_mask() {
        let mask = 1023_u64;
        assert_eq!(ring_slot(1024, mask), 0);
        assert_eq!(ring_slot(2050, mask), 2);
    }

    #[test]
    fn pipeline_tracks_250ppm_clock_drift_without_underrun() {
        let src = StreamFormat {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        };
        let dst = StreamFormat {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        };
        let mut pipe = OutputPipeline::new(src, dst, 0.010, 6.0, 0.0, 8.0, 1.0, false);

        let src_chunk = 480_usize;
        let dst_chunk = 480_usize;
        let mut in_buf = vec![0.25_f32; src_chunk * 2];
        let mut out_buf = vec![0.0_f32; dst_chunk * 2];

        // Destination clock runs 250 ppm faster than source clock.
        let src_period = 0.010;
        let dst_period = 0.010 / 1.000_250;
        let mut next_src = 0.0;
        let mut next_dst = 0.0;
        let mut t = 0.0;

        while t < 25.0 {
            if next_src <= next_dst {
                t = next_src;
                in_buf[0] = (t * 440.0 * core::f64::consts::TAU).sin() as f32 * 0.25;
                pipe.push(Some(&in_buf), src_chunk, t);
                next_src += src_period;
            } else {
                t = next_dst;
                let _ = pipe.pull(&mut out_buf, dst_chunk, t);
                next_dst += dst_period;
            }
        }

        let stats = pipe.stats();
        assert_eq!(stats.underruns, 0);
        assert!(stats.error_ms.abs() < 2.0, "error_ms={}", stats.error_ms);
    }

    #[test]
    fn pipeline_recovers_immediately_from_120ms_ram_stall() {
        let src = StreamFormat {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        };
        let mut pipe = OutputPipeline::new(src, src, 0.010, 6.0, 0.0, 8.0, 1.0, false);
        let chunk = 480_usize;
        let in_buf = vec![0.1_f32; chunk * 2];
        let mut out_buf = vec![0.0_f32; chunk * 2];

        // Warm up for 2 seconds.
        let mut t = 0.0;
        for _ in 0..200 {
            pipe.push(Some(&in_buf), chunk, t);
            let _ = pipe.pull(&mut out_buf, chunk, t);
            t += 0.010;
        }
        assert_eq!(pipe.stats().resyncs, 0);

        // Simulate a 120 ms OS stall where capture keeps arriving while output is stalled.
        for _ in 0..12 {
            pipe.push(Some(&in_buf), chunk, t);
            t += 0.010;
        }
        let _ = pipe.pull(&mut out_buf, chunk, t);

        let stats = pipe.stats();
        assert!(stats.resyncs >= 1, "expected instant resync after stall");
        assert!(stats.error_ms.abs() < 2.0, "error_ms={}", stats.error_ms);
    }

    #[test]
    fn burst_packet_during_stall_does_not_inflate_target_latency() {
        let src = StreamFormat {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        };
        let mut pipe = OutputPipeline::new(src, src, 0.010, 6.0, 0.0, 5.0, 1.0, false);
        let baseline_target = pipe.target_sec();
        // Simulate a 100 ms burst packet (4800 frames at 48 kHz).
        let burst = vec![0.0_f32; 4_800 * 2];
        pipe.push(Some(&burst), 4_800, 0.100);
        // Target may rise by at most 10 ms (from 10 ms nominal up to the 20 ms clamp).
        let delta_ms = (pipe.target_sec() - baseline_target) * 1000.0;
        assert!(
            delta_ms <= 10.5,
            "target inflated too much after burst: {delta_ms:.2} ms"
        );
    }

    #[test]
    fn force_resync_snaps_immediately_without_multi_second_lag() {
        let src = StreamFormat {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        };
        let mut pipe = OutputPipeline::new(src, src, 0.010, 6.0, 0.0, 5.0, 1.0, false);
        let chunk = 480_usize;
        let in_buf = vec![0.2_f32; chunk * 2];
        let mut out_buf = vec![0.0_f32; chunk * 2];
        let mut t = 0.0;
        for _ in 0..100 {
            pipe.push(Some(&in_buf), chunk, t);
            let _ = pipe.pull(&mut out_buf, chunk, t);
            t += 0.010;
        }
        // Inject a 35 ms backlog then call force_resync.
        for _ in 0..4 {
            pipe.push(Some(&in_buf), chunk, t);
            t += 0.010;
        }
        pipe.force_resync(t);
        let _ = pipe.pull(&mut out_buf, chunk, t);
        let stats = pipe.stats();
        assert!(
            stats.error_ms.abs() < 1.5,
            "expected immediate snap, got error_ms={:.3}",
            stats.error_ms
        );
    }

    #[test]
    fn dual_pipelines_keep_same_total_latency_across_different_queues() {
        let fmt = StreamFormat {
            channels: 2,
            mask: 0,
            rate: 48_000.0,
        };
        let mut a = OutputPipeline::new(fmt, fmt, 0.010, 6.0, 0.0, 5.0, 1.0, false);
        let mut b = OutputPipeline::new(fmt, fmt, 0.010, 6.0, 0.0, 5.0, 1.0, false);
        a.set_wasapi_queue_sec(0.010);
        b.set_wasapi_queue_sec(0.025);

        let common = a.min_total_latency_sec().max(b.min_total_latency_sec());
        a.set_group_base_latency(common);
        b.set_group_base_latency(common);

        let diff_ms = (a.stats().target_ms - b.stats().target_ms).abs();
        assert!(
            diff_ms < 0.01,
            "expected matched total target latency, diff={diff_ms:.4} ms"
        );
    }
}
