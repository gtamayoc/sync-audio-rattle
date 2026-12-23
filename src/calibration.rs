//! Optional acoustic latency calibration using an exponential sine chirp
//! and normalized cross-correlation with parabolic sub-sample interpolation.

use core::f64::consts::PI;

/// Errors returned during acoustic latency measurement.
#[derive(Debug, Clone, PartialEq)]
pub enum CalibrationError {
    /// Captured buffer is shorter than the reference chirp.
    BufferTooShort,
    /// Detected correlation peak was too weak relative to background noise.
    SignalTooWeak { snr_ratio: f64 },
    /// Platform or device error message.
    DeviceError(String),
}

/// Measured delay estimate for one output device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DelayEstimate {
    pub delay_samples: f64,
    pub delay_ms: f64,
    pub snr_ratio: f64,
}

/// Recommended compensating offsets for a pair of output devices (A and B).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairCalibrationResult {
    pub device_a_ms: f64,
    pub device_b_ms: f64,
    pub delta_ms: f64,
    pub recommended_offset_a_ms: f64,
    pub recommended_offset_b_ms: f64,
}

/// Complete report returned by a live microphone calibration run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationReport {
    pub pair: PairCalibrationResult,
    pub snr_a: f64,
    pub snr_b: f64,
}

/// Generates a Hann-windowed exponential sine sweep (chirp) ideal for robust
/// room/microphone cross-correlation.
#[must_use]
pub fn generate_chirp(
    sample_rate: u32,
    duration_ms: f64,
    f0_hz: f64,
    f1_hz: f64,
    amplitude: f32,
) -> Vec<f32> {
    let sr = f64::from(sample_rate.max(8_000));
    let total_sec = (duration_ms / 1000.0).max(0.02);
    let len = (sr * total_sec).round() as usize;
    let f0 = f0_hz.max(20.0);
    let f1 = f1_hz.max(f0 + 10.0).min(sr * 0.45);
    let ratio = (f1 / f0).ln();
    let k = total_sec * f0 / ratio;

    let mut out = Vec::with_capacity(len);
    let fade_len = ((len as f64) * 0.08).round() as usize;
    for n in 0..len {
        let t = (n as f64) / sr;
        let phase = 2.0 * PI * k * ((t / total_sec * ratio).exp() - 1.0);
        let window = if n < fade_len {
            0.5 * (1.0 - (PI * (n as f64) / (fade_len as f64)).cos())
        } else if n + fade_len >= len {
            let rem = (len - 1 - n) as f64;
            0.5 * (1.0 - (PI * rem / (fade_len as f64)).cos())
        } else {
            1.0
        };
        out.push((phase.sin() * window) as f32 * amplitude);
    }
    out
}

fn correlation_at(reference: &[f32], recorded: &[f32], lag: usize) -> f64 {
    let mut sum = 0.0_f64;
    let mut rec_energy = 0.0_f64;
    for (i, &r) in reference.iter().enumerate() {
        let x = f64::from(recorded[lag + i]);
        sum += f64::from(r) * x;
        rec_energy += x * x;
    }
    if rec_energy <= 1e-12 {
        0.0
    } else {
        sum / rec_energy.sqrt()
    }
}

/// Estimates the lag of `reference` inside `recorded` with sub-sample precision.
pub fn estimate_delay_samples(
    reference: &[f32],
    recorded: &[f32],
    sample_rate: u32,
    max_delay_ms: f64,
) -> Result<DelayEstimate, CalibrationError> {
    if reference.is_empty() || recorded.len() <= reference.len() {
        return Err(CalibrationError::BufferTooShort);
    }

    let max_lag_available = recorded.len() - reference.len();
    let max_lag = ((max_delay_ms / 1000.0) * f64::from(sample_rate))
        .round()
        .max(1.0) as usize;
    let search_end = max_lag.min(max_lag_available);

    // Coarse search (stride 4) keeps execution fast even in debug builds.
    let stride = 4_usize;
    let mut best_coarse_lag = 0_usize;
    let mut best_coarse_abs = 0.0_f64;
    let mut energy_sum = 0.0_f64;
    let mut count = 0_usize;

    let mut lag = 0_usize;
    while lag <= search_end {
        let c = correlation_at(reference, recorded, lag).abs();
        energy_sum += c * c;
        count += 1;
        if c > best_coarse_abs {
            best_coarse_abs = c;
            best_coarse_lag = lag;
        }
        lag += stride;
    }

    // Fine search around the best coarse peak.
    let fine_start = best_coarse_lag.saturating_sub(stride * 2);
    let fine_end = (best_coarse_lag + stride * 2).min(search_end);
    let mut best_lag = best_coarse_lag;
    let mut best_abs = 0.0_f64;

    for cand in fine_start..=fine_end {
        let c = correlation_at(reference, recorded, cand).abs();
        if c > best_abs {
            best_abs = c;
            best_lag = cand;
        }
    }

    let rms = if count > 0 {
        (energy_sum / count as f64).sqrt()
    } else {
        0.0
    };
    let snr_ratio = if rms > 1e-12 { best_abs / rms } else { 0.0 };
    if snr_ratio < 3.5 || best_abs < 1e-4 {
        return Err(CalibrationError::SignalTooWeak { snr_ratio });
    }

    // Parabolic interpolation around the peak for sub-sample precision.
    let sub_sample = if best_lag > 0 && best_lag < search_end {
        let y0 = correlation_at(reference, recorded, best_lag - 1).abs();
        let y1 = best_abs;
        let y2 = correlation_at(reference, recorded, best_lag + 1).abs();
        let denom = 2.0 * (y0 - 2.0 * y1 + y2);
        if denom.abs() > 1e-12 {
            ((y0 - y2) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        }
    } else {
        0.0
    };

    let delay_samples = best_lag as f64 + sub_sample;
    let delay_ms = delay_samples * 1000.0 / f64::from(sample_rate);
    Ok(DelayEstimate {
        delay_samples,
        delay_ms,
        snr_ratio,
    })
}

/// Converts two measured acoustic latencies into compensating non-negative offsets.
/// The faster device receives the delay difference so both arrive simultaneously.
#[must_use]
pub fn compute_pair_offsets(device_a_ms: f64, device_b_ms: f64) -> PairCalibrationResult {
    let delta_ms = device_b_ms - device_a_ms;
    let (recommended_offset_a_ms, recommended_offset_b_ms) = if delta_ms > 0.0 {
        (delta_ms, 0.0)
    } else {
        (0.0, -delta_ms)
    };
    PairCalibrationResult {
        device_a_ms,
        device_b_ms,
        delta_ms,
        recommended_offset_a_ms,
        recommended_offset_b_ms,
    }
}

#[cfg(windows)]
fn measure_single_device(
    device_id: &str,
    mic_id: Option<&str>,
    sample_rate: u32,
) -> Result<DelayEstimate, CalibrationError> {
    use crate::wasapi;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    let chirp = generate_chirp(sample_rate, 180.0, 250.0, 4_000.0, 0.25);
    let record_ms = 900_u64;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_rec = Arc::clone(&stop);
    let mic_owned = mic_id.map(str::to_owned);

    let recorder = thread::spawn(move || {
        wasapi::record_mono_f32(mic_owned.as_deref(), sample_rate, record_ms, stop_rec)
    });

    // Give capture a moment to start cleanly before emitting the chirp.
    thread::sleep(Duration::from_millis(80));
    if let Err(err) = wasapi::play_mono_once(device_id, &chirp, sample_rate) {
        stop.store(true, Ordering::Release);
        return Err(CalibrationError::DeviceError(err.to_string()));
    }

    let recorded = recorder
        .join()
        .map_err(|_| CalibrationError::DeviceError("capture thread panicked".to_owned()))?
        .map_err(|err| CalibrationError::DeviceError(err.to_string()))?;

    estimate_delay_samples(&chirp, &recorded, sample_rate, 600.0)
}

/// Runs a two-step acoustic chirp calibration comparing `dev_a_id` and `dev_b_id`
/// using a microphone endpoint (`mic_id = None` selects the Windows default mic).
#[cfg(windows)]
pub fn calibrate_two_devices(
    dev_a_id: &str,
    dev_b_id: &str,
    mic_id: Option<&str>,
) -> Result<CalibrationReport, CalibrationError> {
    let sample_rate = 48_000_u32;
    let est_a = measure_single_device(dev_a_id, mic_id, sample_rate)?;
    std::thread::sleep(std::time::Duration::from_millis(350));
    let est_b = measure_single_device(dev_b_id, mic_id, sample_rate)?;
    let pair = compute_pair_offsets(est_a.delay_ms, est_b.delay_ms);
    Ok(CalibrationReport {
        pair,
        snr_a: est_a.snr_ratio,
        snr_b: est_b.snr_ratio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_delay_recovers_exact_offset_with_noise() {
        let sr = 48_000_u32;
        let chirp = generate_chirp(sr, 120.0, 250.0, 4_000.0, 0.3);
        let true_delay_ms = 27.5;
        let true_delay = (true_delay_ms * sr as f64 / 1000.0).round() as usize;

        let mut recorded = vec![0.0_f32; sr as usize];
        // Simple deterministic low-level pseudo-noise.
        let mut seed = 0x1234_5678_u32;
        for sample in &mut recorded {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = ((seed >> 16) as f32 / 32_768.0 - 1.0) * 0.015;
            *sample = noise;
        }
        for (i, &c) in chirp.iter().enumerate() {
            recorded[true_delay + i] += c * 0.8;
        }

        let est = estimate_delay_samples(&chirp, &recorded, sr, 200.0)
            .expect("delay estimate should succeed");
        assert!(
            (est.delay_ms - true_delay_ms).abs() < 0.2,
            "got {} ms, expected {} ms",
            est.delay_ms,
            true_delay_ms
        );
    }

    #[test]
    fn estimate_delay_rejects_silence() {
        let sr = 48_000_u32;
        let chirp = generate_chirp(sr, 100.0, 250.0, 4_000.0, 0.25);
        let silence = vec![0.0_f32; sr as usize];
        assert!(estimate_delay_samples(&chirp, &silence, sr, 200.0).is_err());
    }

    #[test]
    fn compute_pair_offsets_delays_faster_device() {
        let res = compute_pair_offsets(12.0, 34.5);
        assert!((res.recommended_offset_a_ms - 22.5).abs() < 1e-6);
        assert_eq!(res.recommended_offset_b_ms, 0.0);
    }
}
