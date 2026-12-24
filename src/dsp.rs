//! Allocation-free sample conversion and ITU-style channel matrix mapping.

/// PCM/float sample representations supported by the WASAPI adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleType {
    /// Unsupported or unknown device format.
    Unsupported,
    /// 32-bit IEEE float in `[-1.0, 1.0]`.
    Float32,
    /// 16-bit signed little-endian integer.
    Int16,
    /// 24-bit packed signed little-endian integer.
    Int24,
    /// 32-bit signed little-endian integer.
    Int32,
}

impl SampleType {
    /// Bytes occupied by a single channel sample.
    #[must_use]
    pub fn bytes_per_sample(self) -> usize {
        match self {
            Self::Float32 | Self::Int32 => 4,
            Self::Int24 => 3,
            Self::Int16 => 2,
            Self::Unsupported => 0,
        }
    }
}

/// Converts `count` packed device samples from `src` into normalized floats in `dst`.
pub fn to_f32(sample_type: SampleType, src: &[u8], dst: &mut [f32], count: usize) {
    let n = count.min(dst.len());
    match sample_type {
        SampleType::Float32 => {
            let max_items = (src.len() / 4).min(n);
            for (i, out) in dst.iter_mut().take(max_items).enumerate() {
                let off = i * 4;
                *out = f32::from_le_bytes([src[off], src[off + 1], src[off + 2], src[off + 3]]);
            }
            if max_items < n {
                dst[max_items..n].fill(0.0);
            }
        }
        SampleType::Int16 => {
            let max_items = (src.len() / 2).min(n);
            for (i, out) in dst.iter_mut().take(max_items).enumerate() {
                let off = i * 2;
                let v = i16::from_le_bytes([src[off], src[off + 1]]);
                *out = f32::from(v) * (1.0 / 32_768.0);
            }
            if max_items < n {
                dst[max_items..n].fill(0.0);
            }
        }
        SampleType::Int24 => {
            let max_items = (src.len() / 3).min(n);
            for (i, out) in dst.iter_mut().take(max_items).enumerate() {
                let off = i * 3;
                let packed = (u32::from(src[off]) << 8)
                    | (u32::from(src[off + 1]) << 16)
                    | (u32::from(src[off + 2]) << 24);
                let v = (packed as i32) >> 8;
                *out = (v as f32) * (1.0 / 8_388_608.0);
            }
            if max_items < n {
                dst[max_items..n].fill(0.0);
            }
        }
        SampleType::Int32 => {
            let max_items = (src.len() / 4).min(n);
            for (i, out) in dst.iter_mut().take(max_items).enumerate() {
                let off = i * 4;
                let v = i32::from_le_bytes([src[off], src[off + 1], src[off + 2], src[off + 3]]);
                *out = (f64::from(v) * (1.0 / 2_147_483_648.0)) as f32;
            }
            if max_items < n {
                dst[max_items..n].fill(0.0);
            }
        }
        SampleType::Unsupported => dst[..n].fill(0.0),
    }
}

/// Converts normalized floats in `src` into packed device samples in `dst`.
pub fn from_f32(sample_type: SampleType, src: &[f32], dst: &mut [u8], count: usize) {
    let n = count.min(src.len());
    match sample_type {
        SampleType::Float32 => {
            let max_items = (dst.len() / 4).min(n);
            for (i, &sample) in src.iter().take(max_items).enumerate() {
                let off = i * 4;
                dst[off..off + 4].copy_from_slice(&sample.to_le_bytes());
            }
        }
        SampleType::Int16 => {
            let max_items = (dst.len() / 2).min(n);
            for (i, &sample) in src.iter().take(max_items).enumerate() {
                let scaled = (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
                let off = i * 2;
                dst[off..off + 2].copy_from_slice(&scaled.to_le_bytes());
            }
        }
        SampleType::Int24 => {
            let max_items = (dst.len() / 3).min(n);
            for (i, &sample) in src.iter().take(max_items).enumerate() {
                let scaled = (sample * 8_388_608.0)
                    .round()
                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                let off = i * 3;
                dst[off] = scaled as u8;
                dst[off + 1] = (scaled >> 8) as u8;
                dst[off + 2] = (scaled >> 16) as u8;
            }
        }
        SampleType::Int32 => {
            let max_items = (dst.len() / 4).min(n);
            for (i, &sample) in src.iter().take(max_items).enumerate() {
                let scaled = (f64::from(sample) * 2_147_483_648.0)
                    .round()
                    .clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
                let off = i * 4;
                dst[off..off + 4].copy_from_slice(&scaled.to_le_bytes());
            }
        }
        SampleType::Unsupported => {}
    }
}

/// Standard Windows `SPEAKER_*` channel-mask bit definitions.
pub mod speaker {
    pub const FL: u32 = 0x0001;
    pub const FR: u32 = 0x0002;
    pub const FC: u32 = 0x0004;
    pub const LFE: u32 = 0x0008;
    pub const BL: u32 = 0x0010;
    pub const BR: u32 = 0x0020;
    pub const FLC: u32 = 0x0040;
    pub const FRC: u32 = 0x0080;
    pub const BC: u32 = 0x0100;
    pub const SL: u32 = 0x0200;
    pub const SR: u32 = 0x0400;
    pub const TC: u32 = 0x0800;
    pub const TFL: u32 = 0x1000;
    pub const TFC: u32 = 0x2000;
    pub const TFR: u32 = 0x4000;
    pub const TBL: u32 = 0x8000;
    pub const TBC: u32 = 0x10000;
    pub const TBR: u32 = 0x20000;
}

/// Default Windows channel mask when a format descriptor omits one.
#[must_use]
pub fn default_channel_mask(channels: usize) -> u32 {
    match channels {
        1 => speaker::FC,
        2 => speaker::FL | speaker::FR,
        3 => speaker::FL | speaker::FR | speaker::FC,
        4 => speaker::FL | speaker::FR | speaker::BL | speaker::BR,
        5 => speaker::FL | speaker::FR | speaker::FC | speaker::BL | speaker::BR,
        6 => speaker::FL | speaker::FR | speaker::FC | speaker::LFE | speaker::BL | speaker::BR,
        7 => {
            speaker::FL
                | speaker::FR
                | speaker::FC
                | speaker::LFE
                | speaker::BL
                | speaker::BR
                | speaker::BC
        }
        8 => {
            speaker::FL
                | speaker::FR
                | speaker::FC
                | speaker::LFE
                | speaker::BL
                | speaker::BR
                | speaker::SL
                | speaker::SR
        }
        _ => 0,
    }
}

fn channel_positions(channels: usize, mask: u32) -> Vec<u32> {
    let effective = if mask == 0 {
        default_channel_mask(channels)
    } else {
        mask
    };
    let mut positions = vec![0_u32; channels];
    let mut bit = 1_u32;
    let mut ch = 0_usize;
    while bit != 0 && ch < channels {
        if effective & bit != 0 {
            positions[ch] = bit;
            ch += 1;
        }
        bit <<= 1;
    }
    positions
}

fn route_speaker(pos: u32, gain: f32, depth: u8, dst: &[u32], src_all: u32, column: &mut [f32]) {
    if depth > 3 {
        return;
    }
    if let Some(d) = dst.iter().position(|&cand| cand == pos) {
        column[d] += gain;
        return;
    }
    const H: f32 = core::f32::consts::FRAC_1_SQRT_2;
    let has = |p: u32| dst.contains(&p);
    let next = depth + 1;
    match pos {
        speaker::FL | speaker::FR => {
            route_speaker(speaker::FC, gain * H, next, dst, src_all, column)
        }
        speaker::FC | speaker::TFC | speaker::TC => {
            if has(speaker::FC) {
                route_speaker(speaker::FC, gain * H, next, dst, src_all, column);
            } else {
                route_speaker(speaker::FL, gain * H, next, dst, src_all, column);
                route_speaker(speaker::FR, gain * H, next, dst, src_all, column);
            }
        }
        speaker::LFE => {}
        speaker::FLC | speaker::TFL => route_speaker(speaker::FL, gain, next, dst, src_all, column),
        speaker::FRC | speaker::TFR => route_speaker(speaker::FR, gain, next, dst, src_all, column),
        speaker::SL | speaker::TBL => {
            if has(speaker::BL) {
                let g = if src_all & speaker::BL != 0 {
                    gain * H
                } else {
                    gain
                };
                route_speaker(speaker::BL, g, next, dst, src_all, column);
            } else {
                route_speaker(speaker::FL, gain * H, next, dst, src_all, column);
            }
        }
        speaker::SR | speaker::TBR => {
            if has(speaker::BR) {
                let g = if src_all & speaker::BR != 0 {
                    gain * H
                } else {
                    gain
                };
                route_speaker(speaker::BR, g, next, dst, src_all, column);
            } else {
                route_speaker(speaker::FR, gain * H, next, dst, src_all, column);
            }
        }
        speaker::BL => {
            if has(speaker::SL) {
                let g = if src_all & speaker::SL != 0 {
                    gain * H
                } else {
                    gain
                };
                route_speaker(speaker::SL, g, next, dst, src_all, column);
            } else {
                route_speaker(speaker::FL, gain * H, next, dst, src_all, column);
            }
        }
        speaker::BR => {
            if has(speaker::SR) {
                let g = if src_all & speaker::SR != 0 {
                    gain * H
                } else {
                    gain
                };
                route_speaker(speaker::SR, g, next, dst, src_all, column);
            } else {
                route_speaker(speaker::FR, gain * H, next, dst, src_all, column);
            }
        }
        speaker::BC | speaker::TBC => {
            if has(speaker::BL) && has(speaker::BR) {
                route_speaker(speaker::BL, gain * H, next, dst, src_all, column);
                route_speaker(speaker::BR, gain * H, next, dst, src_all, column);
            } else if has(speaker::SL) && has(speaker::SR) {
                route_speaker(speaker::SL, gain * H, next, dst, src_all, column);
                route_speaker(speaker::SR, gain * H, next, dst, src_all, column);
            } else {
                route_speaker(speaker::FL, gain * 0.5, next, dst, src_all, column);
                route_speaker(speaker::FR, gain * 0.5, next, dst, src_all, column);
            }
        }
        _ => {}
    }
}

/// Builds a row-major `dst_ch x src_ch` gain matrix (`m[d * src_ch + s]`).
#[must_use]
pub fn build_channel_matrix(
    src_ch: usize,
    src_mask: u32,
    dst_ch: usize,
    dst_mask: u32,
) -> Vec<f32> {
    let mut matrix = vec![0.0_f32; src_ch.saturating_mul(dst_ch)];
    if src_ch == 0 || dst_ch == 0 {
        return matrix;
    }

    if dst_ch == 1 {
        if src_ch == 1 {
            matrix[0] = 1.0;
            return matrix;
        }
        let stereo = build_channel_matrix(src_ch, src_mask, 2, speaker::FL | speaker::FR);
        for s in 0..src_ch {
            matrix[s] = 0.5 * (stereo[s] + stereo[src_ch + s]);
        }
        return matrix;
    }

    let dp = channel_positions(dst_ch, dst_mask);
    if src_ch == 1 {
        let l = dp.iter().position(|&p| p == speaker::FL);
        let r = dp.iter().position(|&p| p == speaker::FR);
        let c = dp.iter().position(|&p| p == speaker::FC);
        if let (Some(left), Some(right)) = (l, r) {
            matrix[left] = 1.0;
            matrix[right] = 1.0;
        } else {
            matrix[c.unwrap_or(0)] = 1.0;
        }
        return matrix;
    }

    let sp = channel_positions(src_ch, src_mask);
    let src_all = sp.iter().copied().fold(0_u32, |acc, p| acc | p);
    let mut column = vec![0.0_f32; dst_ch];

    for (s, &pos) in sp.iter().enumerate() {
        column.fill(0.0);
        if pos == 0 {
            if s < dst_ch {
                column[s] = 1.0;
            }
        } else {
            route_speaker(pos, 1.0, 0, &dp, src_all, &mut column);
        }
        for (d, &val) in column.iter().enumerate() {
            matrix[d * src_ch + s] = val;
        }
    }

    matrix
}

/// Returns `true` if `matrix` is an exact `src_ch x src_ch` identity matrix.
#[must_use]
pub fn is_identity_matrix(matrix: &[f32], src_ch: usize, dst_ch: usize) -> bool {
    if src_ch != dst_ch || matrix.len() != src_ch.saturating_mul(dst_ch) {
        return false;
    }
    for d in 0..dst_ch {
        for s in 0..src_ch {
            let expected = if d == s { 1.0 } else { 0.0 };
            if (matrix[d * src_ch + s] - expected).abs() > f32::EPSILON {
                return false;
            }
        }
    }
    true
}

/// Applies a precomputed row-major channel matrix with zero heap allocations.
pub fn apply_channel_matrix(
    matrix: &[f32],
    src_ch: usize,
    dst_ch: usize,
    input: &[f32],
    output: &mut [f32],
    frames: usize,
) {
    if src_ch == 0 || dst_ch == 0 || frames == 0 {
        return;
    }
    let available_in = input.len() / src_ch;
    let available_out = output.len() / dst_ch;
    let total = frames.min(available_in).min(available_out);
    for f in 0..total {
        let in_frame = &input[f * src_ch..(f + 1) * src_ch];
        let out_frame = &mut output[f * dst_ch..(f + 1) * dst_ch];
        for (d, out_sample) in out_frame.iter_mut().enumerate() {
            let row = &matrix[d * src_ch..(d + 1) * src_ch];
            let mut acc = 0.0_f32;
            for (w, x) in row.iter().zip(in_frame.iter()) {
                acc += *w * *x;
            }
            *out_sample = acc;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int16_round_trip_is_accurate() {
        let input = [0.0_f32, 0.5, -0.5, 0.25];
        let mut bytes = [0_u8; 8];
        let mut output = [0.0_f32; 4];
        from_f32(SampleType::Int16, &input, &mut bytes, 4);
        to_f32(SampleType::Int16, &bytes, &mut output, 4);
        for (a, b) in input.iter().zip(output.iter()) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn int24_round_trip_is_accurate() {
        let input = [0.0_f32, 0.5, -0.75, 0.123_456];
        let mut bytes = [0_u8; 12];
        let mut output = [0.0_f32; 4];
        from_f32(SampleType::Int24, &input, &mut bytes, 4);
        to_f32(SampleType::Int24, &bytes, &mut output, 4);
        for (a, b) in input.iter().zip(output.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn stereo_to_stereo_is_identity() {
        let m = build_channel_matrix(2, 0, 2, 0);
        assert!(is_identity_matrix(&m, 2, 2));
    }

    #[test]
    fn surround_7_1_folds_center_into_stereo() {
        let m = build_channel_matrix(8, 0, 2, speaker::FL | speaker::FR);
        assert!((m[2] - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((m[8 + 2] - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    }

    #[test]
    fn mono_duplicates_to_stereo() {
        let m = build_channel_matrix(1, speaker::FC, 2, speaker::FL | speaker::FR);
        let mut out = [0.0_f32; 2];
        apply_channel_matrix(&m, 1, 2, &[0.6], &mut out, 1);
        assert_eq!(out, [0.6, 0.6]);
    }
}
