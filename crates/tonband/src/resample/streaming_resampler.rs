//! Band-limited Kaiser-windowed sinc interpolation and streaming sample-rate conversion.
//!
//! Combines:
//! - Compile-time `.rodata` `128 × 64` Kaiser-windowed sinc table (`0 B` SRAM) for unity/upsampling.
//! - Zero-soft-float Q32.32 fixed-point phase/ratio accumulation for MCU (`thumbv7em`/`thumbv8m`) safety.
//! - O(1) power-of-two circular ring buffers (`& HISTORY_MASK`) per channel.
//! - Anti-aliased downsampling cutoff scaling (`> 70 dB` stopband attenuation, unit DC gain).
//! - Deterministic group-delay reporting (`latency_samples`) and EOF tail flushing (`flush`).

use alloc::vec::Vec;
use core::f32::consts::PI as PI_F32;

#[cfg(feature = "simd")]
use wide::f32x8;

use crate::fast_math::{
    Q32_ONE_U64, Q32_SHIFT, f64_is_finite_soft_free, f64_is_pos_soft_free, f64_to_f32_soft_free,
    f64_to_u64_q32_32_soft_free, ratio_f32_to_q64_soft_free, u64_q32_32_to_f32_soft_free,
    u64_q32_32_to_f64_soft_free,
};

const MAX_CHANNELS: usize = 16;

/// Number of fractional polyphase subdivisions per sample interval.
pub const SINC_PHASES: usize = 128;

/// Number of filter taps per polyphase kernel (power of two for bitmask ring indexing).
pub const SINC_POINTS: usize = 64;

/// Total rows stored in dynamic downsampling tables (`0..=SINC_PHASES`) to support linear phase
/// interpolation across `[0.0, 1.0]` without clamping distortion.
const SINC_TABLE_ROWS: usize = SINC_PHASES + 1;

/// Half the filter tap count (`SINC_POINTS / 2`), equal to the filter group delay in source frames.
const SINC_HALF_LEN: usize = SINC_POINTS / 2;

/// Half-span of the 64-tap Kaiser window in `f64` for compile-time `.rodata` synthesis.
const SINC_HALF_SPAN: f64 = SINC_HALF_LEN as f64;

/// Signed center tap offset (`31`) inside the 64-point kernel (`-31..=+32`).
const SINC_CENTER_OFFSET: isize = (SINC_HALF_LEN - 1) as isize;

/// Unsigned index of the `n = 0` center tap inside the 64-point kernel.
const SINC_CENTER_INDEX: usize = SINC_HALF_LEN - 1;

/// Bitmask for O(1) circular ring indexing (`SINC_POINTS - 1`, valid because `SINC_POINTS` is a power of two).
const HISTORY_MASK: usize = SINC_POINTS - 1;

/// Minimum weight sum guard when normalizing polyphase kernel rows.
const SINC_MIN_WEIGHT_SUM: f64 = 1e-12;

/// Kaiser window shape parameter in `f32` for runtime downsampling kernel synthesis (`~80 dB` stopband).
const KAISER_BETA_F32: f32 = crate::dsp::sinc_interp::KAISER_BETA as f32;

/// Cutoff margin applied during downsampling so the transition band rolls off before target Nyquist.
const DOWNSAMPLE_CUTOFF_MARGIN_F32: f32 = 0.94;

/// Minimum normalized cutoff ratio for downsampling kernels.
const MIN_CUTOFF_F32: f32 = 1e-4;

/// Minimum change in effective cutoff ratio before regenerating the downsampling kernel table.
const CUTOFF_CHANGE_EPS_F32: f32 = 1e-6;

/// Threshold below which `sinc(x)` uses its analytic limit at `x = 0` (`f32`).
const SINC_ZERO_EPS_F32: f32 = 1e-6;

/// Maximum series iterations for `f32` modified Bessel function `I_0(x)`.
const BESSEL_I0_F32_MAX_TERMS: usize = 24;

/// Convergence tolerance for `f32` modified Bessel function `I_0(x)`.
const BESSEL_I0_F32_EPS: f32 = 1e-7;

/// Threshold below which linear phase interpolation snaps to the exact lower phase row.
const PHASE_INTERP_SNAP_EPS: f32 = 1e-6;

/// Minimum sanitized streaming resampler ratio (`1e-6` in Q32.32: `~4295`).
const MIN_RESAMPLE_RATIO_Q32: u64 = 4_295;

/// Maximum sanitized streaming resampler ratio (`1e6` in Q32.32).
const MAX_RESAMPLE_RATIO_Q32: u64 = 1_000_000_u64 << Q32_SHIFT;

/// Source frames fed per stack chunk during [`StreamingLinearResampler::flush`].
const FLUSH_IN_CHUNK_FRAMES: usize = SINC_HALF_LEN;

/// Output frames produced per stack chunk during [`StreamingLinearResampler::flush`].
const FLUSH_OUT_CHUNK_FRAMES: usize = 64;

/// Bit pattern of `1.0_f64` for zero-soft-float phase sync checks.
const ONE_F64_BITS: u64 = 1.0_f64.to_bits();

/// Builds one phase row of the compile-time Kaiser-windowed sinc table (`cutoff = 1.0`).
const fn build_sinc_phase_row(phase: usize) -> [f32; SINC_POINTS] {
    let mut row = [0.0f32; SINC_POINTS];
    let inv_i0_beta =
        1.0 / crate::dsp::sinc_interp::const_bessel_i0(crate::dsp::sinc_interp::KAISER_BETA);
    let frac = (phase as f64) / (SINC_PHASES as f64);
    let mut raw_row = [0.0f64; SINC_POINTS];
    let mut weight_sum = 0.0f64;
    let mut i = 0;
    while i < SINC_POINTS {
        let n = (i as isize - SINC_CENTER_OFFSET) as f64;
        let x = frac - n;
        let sinc_val = crate::dsp::sinc_interp::const_sinc(x);
        let u = (n - frac) / SINC_HALF_SPAN;
        let arg_sq = 1.0 - u * u;
        let window = if arg_sq <= 0.0 {
            0.0
        } else {
            crate::dsp::sinc_interp::const_bessel_i0(
                crate::dsp::sinc_interp::KAISER_BETA * crate::dsp::sinc_interp::const_sqrt(arg_sq),
            ) * inv_i0_beta
        };
        let w = sinc_val * window;
        raw_row[i] = w;
        weight_sum += w;
        i += 1;
    }
    let inv_sum = if weight_sum > SINC_MIN_WEIGHT_SUM {
        1.0 / weight_sum
    } else {
        1.0
    };
    let mut f32_sum = 0.0f64;
    let mut j = 0;
    while j < SINC_POINTS {
        let wt = (raw_row[j] * inv_sum) as f32;
        row[j] = wt;
        f32_sum += wt as f64;
        j += 1;
    }
    let center = if frac >= 0.5 {
        SINC_CENTER_INDEX + 1
    } else {
        SINC_CENTER_INDEX
    };
    row[center] = ((row[center] as f64) + (1.0 - f32_sum)) as f32;
    row
}

macro_rules! build_sinc_rows_128 {
    ($($p:expr),+ $(,)?) => {
        [$(build_sinc_phase_row($p)),+]
    };
}

/// Number of unique half-symmetric polyphase rows (`0..=64`) covering all `0..=128` phases (`16.25 KiB` `.rodata`).
const SINC_HALF_PHASES: usize = SINC_PHASES / 2 + 1;

/// Compile-time 128-phase × 64-tap Kaiser-windowed sinc table stored in `.rodata` (`0 B` SRAM).
pub static SINC_TABLE: [[f32; SINC_POINTS]; SINC_PHASES] = build_sinc_rows_128!(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73,
    74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97,
    98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116,
    117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127,
);

/// Half-symmetric 65-row × 64-tap `.rodata` sinc LUT (`row[128 - p][63 - t] == row[p][t]`),
/// halving `.rodata` Flash and XIP cache footprint under LTO `--gc-sections`.
pub(crate) static SINC_TABLE_HALF: [[f32; SINC_POINTS]; SINC_HALF_PHASES] = build_sinc_rows_128!(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64,
);

/// Evaluates modified Bessel `I_0(x)` in hardware `f32` (zero soft-float on Cortex-M4F/M33).
#[must_use]
fn bessel_i0_f32(x: f32) -> f32 {
    let half_x = 0.5 * x;
    let half_x_sq = half_x * half_x;
    let mut sum = 1.0_f32;
    let mut term = 1.0_f32;
    for k in 1..=BESSEL_I0_F32_MAX_TERMS {
        let kf = k as f32;
        term *= half_x_sq / (kf * kf);
        sum += term;
        if term <= sum * BESSEL_I0_F32_EPS {
            break;
        }
    }
    sum
}

/// Computes the normalized low-pass cutoff ratio in hardware `f32` (zero soft-float).
///
/// Returns `1.0` for unity or upsampling (`source_rate <= target_rate`), and scales by
/// `(target_rate / source_rate) * DOWNSAMPLE_CUTOFF_MARGIN_F32` when downsampling.
#[must_use]
const fn effective_cutoff_ratio_f32(source_rate: f64, target_rate: f64) -> f32 {
    let src = f64_to_f32_soft_free(source_rate);
    let dst = f64_to_f32_soft_free(target_rate);
    if src.is_finite() && dst.is_finite() && src > dst && dst > 0.0 {
        let scaled = (dst / src) * DOWNSAMPLE_CUTOFF_MARGIN_F32;
        if scaled < MIN_CUTOFF_F32 {
            MIN_CUTOFF_F32
        } else if scaled > 1.0 {
            1.0
        } else {
            scaled
        }
    } else {
        1.0
    }
}

/// Populates a band-limited downsampling Kaiser-windowed sinc table in hardware `f32` (`0` soft-float).
///
/// Every fractional phase row is normalized to exact unit DC gain (`sum(weights) == 1.0`).
fn fill_downsample_table(cutoff: f32, table: &mut [[f32; SINC_POINTS]]) {
    let cutoff = cutoff.clamp(MIN_CUTOFF_F32, 1.0);
    let inv_i0_beta = 1.0 / bessel_i0_f32(KAISER_BETA_F32);
    let half_len = SINC_HALF_LEN as f32;
    let center_f32 = SINC_CENTER_INDEX as f32;

    for (phase, row) in table.iter_mut().enumerate() {
        let frac = (phase as f32) / (SINC_PHASES as f32);
        let mut weight_sum = 0.0_f32;

        for (i, slot) in row.iter_mut().enumerate() {
            let n = (i as f32) - center_f32; // range [-31, +32]
            let t = frac - n;
            let pi_t = PI_F32 * t;
            let sinc_val = if pi_t.abs() < SINC_ZERO_EPS_F32 {
                cutoff
            } else {
                crate::fast_math::sin_exact_f32(cutoff * pi_t) / pi_t
            };

            let r = t / half_len;
            let rad = (1.0 - r * r).max(0.0);
            let window = bessel_i0_f32(KAISER_BETA_F32 * libm::sqrtf(rad)) * inv_i0_beta;
            let w = sinc_val * window;
            *slot = w;
            weight_sum += w;
        }

        if weight_sum.abs() > SINC_ZERO_EPS_F32 {
            let inv_sum = 1.0 / weight_sum;
            let mut normalized_sum = 0.0_f32;
            for w in row.iter_mut() {
                *w *= inv_sum;
                normalized_sum += *w;
            }
            let center = if frac >= 0.5 {
                SINC_CENTER_INDEX + 1
            } else {
                SINC_CENTER_INDEX
            };
            row[center] += 1.0 - normalized_sum;
        } else {
            row.fill(0.0);
            row[SINC_CENTER_INDEX] = 1.0;
        }
    }
}

/// Computes the dot product of two equal-length `f32` slices using `f32x8` SIMD when enabled.
#[inline]
#[must_use]
fn dot_product_slice(samples: &[f32], weights: &[f32]) -> f32 {
    let len = samples.len().min(weights.len());
    let samples = &samples[..len];
    let weights = &weights[..len];

    #[cfg(feature = "simd")]
    {
        let mut sum_vec = f32x8::ZERO;
        let (s_chunks, s_rem) = samples.as_chunks::<8>();
        let (w_chunks, w_rem) = weights.as_chunks::<8>();
        for (s_arr, w_arr) in s_chunks.iter().zip(w_chunks.iter()) {
            sum_vec += f32x8::from_array(*s_arr) * f32x8::from_array(*w_arr);
        }
        let mut sum = sum_vec.reduce_add();
        for (&s, &w) in s_rem.iter().zip(w_rem.iter()) {
            sum += s * w;
        }
        sum
    }

    #[cfg(not(feature = "simd"))]
    {
        let mut sum = 0.0_f32;
        let (s_chunks, s_rem) = samples.as_chunks::<8>();
        let (w_chunks, w_rem) = weights.as_chunks::<8>();
        for (s_chunk, w_chunk) in s_chunks.iter().zip(w_chunks.iter()) {
            sum += s_chunk[0] * w_chunk[0]
                + s_chunk[1] * w_chunk[1]
                + s_chunk[2] * w_chunk[2]
                + s_chunk[3] * w_chunk[3]
                + s_chunk[4] * w_chunk[4]
                + s_chunk[5] * w_chunk[5]
                + s_chunk[6] * w_chunk[6]
                + s_chunk[7] * w_chunk[7];
        }
        for (&s, &w) in s_rem.iter().zip(w_rem.iter()) {
            sum += s * w;
        }
        sum
    }
}

/// Convolves a 64-sample circular ring buffer starting at `oldest_pos` with `weights`.
#[inline]
#[must_use]
fn convolve_ring(
    ring: &[f32; SINC_POINTS],
    oldest_pos: usize,
    weights: &[f32; SINC_POINTS],
) -> f32 {
    let split = SINC_POINTS - oldest_pos;
    dot_product_slice(&ring[oldest_pos..], &weights[..split])
        + dot_product_slice(&ring[..oldest_pos], &weights[split..])
}

/// Convolves a 64-sample circular ring buffer starting at `oldest_pos` with `weights` in reverse tap order.
#[inline]
#[must_use]
fn convolve_ring_reversed(
    ring: &[f32; SINC_POINTS],
    oldest_pos: usize,
    weights: &[f32; SINC_POINTS],
) -> f32 {
    let mut acc0 = 0.0_f32;
    let mut acc1 = 0.0_f32;
    let mut acc2 = 0.0_f32;
    let mut acc3 = 0.0_f32;
    let mut k = 0usize;
    while k < SINC_POINTS {
        acc0 += ring[(oldest_pos + k) & HISTORY_MASK] * weights[SINC_POINTS - 1 - k];
        acc1 += ring[(oldest_pos + k + 1) & HISTORY_MASK] * weights[SINC_POINTS - 2 - k];
        acc2 += ring[(oldest_pos + k + 2) & HISTORY_MASK] * weights[SINC_POINTS - 3 - k];
        acc3 += ring[(oldest_pos + k + 3) & HISTORY_MASK] * weights[SINC_POINTS - 4 - k];
        k += 4;
    }
    (acc0 + acc1) + (acc2 + acc3)
}

#[inline]
#[must_use]
fn convolve_half_sinc_phase(ring: &[f32; SINC_POINTS], oldest_pos: usize, phase_idx: usize) -> f32 {
    if phase_idx < SINC_HALF_PHASES {
        convolve_ring(ring, oldest_pos, &SINC_TABLE_HALF[phase_idx])
    } else {
        convolve_ring_reversed(ring, oldest_pos, &SINC_TABLE_HALF[SINC_PHASES - phase_idx])
    }
}

/// Evaluates [`SINC_TABLE_HALF`] (`0..=64` folded onto `0..=128`) against a circular ring buffer.
#[inline]
#[must_use]
fn interpolate_ring_half_table(
    ring: &[f32; SINC_POINTS],
    oldest_pos: usize,
    frac: f32,
    bypass_at_zero_frac: bool,
) -> f32 {
    let clamped = frac.clamp(0.0, 1.0);
    if bypass_at_zero_frac && clamped == 0.0 {
        return ring[(oldest_pos + SINC_CENTER_INDEX) & HISTORY_MASK];
    }

    let phase_pos = clamped * (SINC_PHASES as f32);
    let idx = (phase_pos as usize).min(SINC_PHASES - 1);
    let alpha = phase_pos - (idx as f32);

    let y0 = convolve_half_sinc_phase(ring, oldest_pos, idx);
    if alpha <= PHASE_INTERP_SNAP_EPS {
        return y0;
    }
    let y1 = convolve_half_sinc_phase(ring, oldest_pos, idx + 1);
    y0 + alpha * (y1 - y0)
}

/// Evaluates a dynamic downsampling polyphase sinc table against a circular ring buffer.
#[inline]
#[must_use]
fn interpolate_ring_with_table(
    ring: &[f32; SINC_POINTS],
    oldest_pos: usize,
    frac: f32,
    table: &[[f32; SINC_POINTS]],
    phase_one_row: &[f32; SINC_POINTS],
    bypass_at_zero_frac: bool,
) -> f32 {
    let clamped = frac.clamp(0.0, 1.0);
    if bypass_at_zero_frac && clamped == 0.0 {
        return ring[(oldest_pos + SINC_CENTER_INDEX) & HISTORY_MASK];
    }

    let phase_pos = clamped * (SINC_PHASES as f32);
    let idx = (phase_pos as usize).min(SINC_PHASES - 1);
    let alpha = phase_pos - (idx as f32);

    let y0 = convolve_ring(ring, oldest_pos, &table[idx]);
    if alpha <= PHASE_INTERP_SNAP_EPS {
        return y0;
    }
    let next_row = if idx + 1 < table.len() {
        &table[idx + 1]
    } else {
        phase_one_row
    };
    let y1 = convolve_ring(ring, oldest_pos, next_row);
    y0 + alpha * (y1 - y0)
}

/// Sinc interpolation struct for high-quality resampling matching DAW capabilities.
#[derive(Debug, Clone)]
pub struct SincInterpolator {}

impl Default for SincInterpolator {
    fn default() -> Self {
        Self::new()
    }
}

impl SincInterpolator {
    /// Creates a new [`SincInterpolator`].
    #[must_use]
    pub const fn new() -> Self {
        Self {}
    }

    /// Process a sinc interpolation.
    ///
    /// `samples` contains 64 samples (from index `-31` to `+32`).
    /// `frac` is the fractional offset in `[0.0, 1.0]` between sample `31` and `32`.
    #[inline]
    #[must_use]
    pub fn interpolate(samples: &[f32; SINC_POINTS], frac: f32) -> f32 {
        interpolate_ring_half_table(samples, 0, frac, true)
    }
}

/// A streaming band-limited windowed-sinc resampler for real-time and offline sample-rate conversion.
///
/// Uses an O(1) circular ring buffer per channel, zero-soft-float Q32.32 phase accumulation,
/// compile-time `.rodata` Kaiser-windowed sinc tables for upsampling, dynamically scaled low-pass
/// anti-aliasing kernels for downsampling, and deterministic group-delay / EOF tail flushing.
#[derive(Debug, Clone)]
pub struct StreamingLinearResampler {
    /// Input sample rate in Hz.
    pub source_rate: f64,
    /// Target output sample rate in Hz.
    pub target_rate: f64,
    /// Input-to-output step ratio (`source_rate / target_rate`).
    pub ratio: f64,
    /// Phase accumulator in source-sample units (`>= 1.0` signals that another input frame is needed).
    pub phase: f64,
    ratio_q32: u64,
    phase_q32: u64,
    last_synced_ratio_bits: u64,
    last_synced_phase_bits: u64,
    /// Circular history ring buffer per channel (`SINC_POINTS` samples each), heap-boxed so
    /// [`StreamingLinearResampler`] moves in `< 128 B` on embedded Core 1 stacks (`4,096 B` off stack).
    pub history: alloc::boxed::Box<[[f32; SINC_POINTS]; MAX_CHANNELS]>,
    /// Active channel count (`<= 16`).
    pub channels: usize,
    /// Current write cursor in `history` (also points to the oldest sample in the ring).
    write_pos: usize,
    /// Active low-pass cutoff ratio (`1.0` when upsampling/unity, `< 1.0` when downsampling).
    cutoff_ratio: f32,
    /// Precomputed downsampling polyphase kernel table (`None` while upsampling/unity).
    downsample_table: Option<Vec<[f32; SINC_POINTS]>>,
    /// Cutoff ratio currently baked into `downsample_table`.
    downsample_table_cutoff: f32,
}

impl StreamingLinearResampler {
    #[must_use]
    const fn sanitize_ratio_q32(source_rate: f64, target_rate: f64) -> u64 {
        let src = f64_to_f32_soft_free(source_rate);
        let dst = f64_to_f32_soft_free(target_rate);
        if src.is_finite() && dst.is_finite() && src > 0.0 && dst > 0.0 {
            let ratio_q64 = ratio_f32_to_q64_soft_free(1, src, 1.0, 1, dst);
            let shifted_i128 = ratio_q64 >> Q32_SHIFT;
            let shifted = if shifted_i128 <= 0 {
                0_u64
            } else {
                shifted_i128 as u64
            };
            if shifted < MIN_RESAMPLE_RATIO_Q32 {
                MIN_RESAMPLE_RATIO_Q32
            } else if shifted > MAX_RESAMPLE_RATIO_Q32 {
                MAX_RESAMPLE_RATIO_Q32
            } else {
                shifted
            }
        } else {
            Q32_ONE_U64
        }
    }

    /// Ensures the downsampling polyphase kernel table matches `self.cutoff_ratio`.
    fn update_filter_kernel(&mut self) {
        if self.cutoff_ratio >= 1.0 {
            return;
        }
        let needs_rebuild = self.downsample_table.is_none()
            || (self.downsample_table_cutoff - self.cutoff_ratio).abs() > CUTOFF_CHANGE_EPS_F32;
        if !needs_rebuild {
            return;
        }
        let table = self
            .downsample_table
            .get_or_insert_with(|| alloc::vec![[0.0_f32; SINC_POINTS]; SINC_TABLE_ROWS]);
        if table.len() != SINC_TABLE_ROWS {
            table.resize(SINC_TABLE_ROWS, [0.0_f32; SINC_POINTS]);
        }
        fill_downsample_table(self.cutoff_ratio, table);
        self.downsample_table_cutoff = self.cutoff_ratio;
    }

    #[inline]
    #[must_use]
    fn alloc_zeroed_history() -> alloc::boxed::Box<[[f32; SINC_POINTS]; MAX_CHANNELS]> {
        let vec = alloc::vec![[0.0_f32; SINC_POINTS]; MAX_CHANNELS];
        let Ok(boxed) = vec.into_boxed_slice().try_into() else {
            unreachable!("MAX_CHANNELS history Vec has exact length MAX_CHANNELS")
        };
        boxed
    }

    /// Create a new resampler (`0` soft-float on Cortex-M4F/M33).
    #[must_use]
    pub fn new(source_rate: f64, target_rate: f64, channels: usize) -> Self {
        let ratio_q32 = Self::sanitize_ratio_q32(source_rate, target_rate);
        let ratio = u64_q32_32_to_f64_soft_free(ratio_q32);
        let cutoff_ratio = effective_cutoff_ratio_f32(source_rate, target_rate);
        let mut resampler = Self {
            source_rate,
            target_rate,
            ratio,
            phase: 1.0,
            ratio_q32,
            phase_q32: Q32_ONE_U64,
            last_synced_ratio_bits: ratio.to_bits(),
            last_synced_phase_bits: ONE_F64_BITS,
            history: Self::alloc_zeroed_history(),
            channels: channels.min(MAX_CHANNELS),
            write_pos: 0,
            cutoff_ratio,
            downsample_table: None,
            downsample_table_cutoff: 1.0,
        };
        resampler.update_filter_kernel();
        resampler
    }

    /// Resets the internal circular ring history and phase accumulator.
    pub fn reset(&mut self) {
        self.history.fill([0.0; SINC_POINTS]);
        self.write_pos = 0;
        self.phase = 1.0;
        self.phase_q32 = Q32_ONE_U64;
        self.last_synced_phase_bits = ONE_F64_BITS;
    }

    /// Update rates, reusing any existing downsampling kernel allocation in place.
    pub fn set_rates(&mut self, source_rate: f64, target_rate: f64) {
        self.source_rate = source_rate;
        self.target_rate = target_rate;
        self.ratio_q32 = Self::sanitize_ratio_q32(source_rate, target_rate);
        self.ratio = u64_q32_32_to_f64_soft_free(self.ratio_q32);
        self.last_synced_ratio_bits = self.ratio.to_bits();
        self.cutoff_ratio = effective_cutoff_ratio_f32(source_rate, target_rate);
        self.update_filter_kernel();
    }

    /// Update active channel count without reallocating, resetting history if changed.
    pub fn set_channels(&mut self, channels: usize) {
        let clamped = channels.min(MAX_CHANNELS);
        if self.channels != clamped {
            self.channels = clamped;
            self.reset();
        }
    }

    /// Returns the filter group-delay latency in target-rate output frames (`0` soft-float).
    #[must_use]
    pub const fn latency_samples(&self) -> usize {
        if self.channels == 0 || self.ratio_q32 == 0 {
            return 0;
        }
        let num = (SINC_HALF_LEN as u128) << Q32_SHIFT;
        let denom = self.ratio_q32 as u128;
        ((num + denom / 2) / denom) as usize
    }

    /// Pushes one interleaved source frame into the O(1) circular ring buffers.
    #[inline]
    fn push_frame(&mut self, frame: &[f32]) {
        let pos = self.write_pos;
        for (c, &sample) in frame.iter().enumerate().take(self.channels) {
            self.history[c][pos] = sample;
        }
        self.write_pos = (pos + 1) & HISTORY_MASK;
    }

    /// Resample a block of interleaved samples into the target output buffer (`0` soft-float).
    ///
    /// Returns a tuple of `(frames_consumed, frames_produced)`.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> (usize, usize) {
        if self.ratio.to_bits() != self.last_synced_ratio_bits {
            self.ratio_q32 =
                if f64_is_finite_soft_free(self.ratio) && f64_is_pos_soft_free(self.ratio) {
                    f64_to_u64_q32_32_soft_free(self.ratio)
                } else {
                    0
                };
            self.last_synced_ratio_bits = self.ratio.to_bits();
        }
        if input.is_empty() || self.channels == 0 || output.is_empty() || self.ratio_q32 == 0 {
            return (0, 0);
        }
        if self.phase.to_bits() != self.last_synced_phase_bits {
            self.phase_q32 = f64_to_u64_q32_32_soft_free(self.phase);
            self.last_synced_phase_bits = self.phase.to_bits();
        }

        let channels = self.channels;
        let in_frames = input.len() / channels;
        let max_out_frames = output.len() / channels;
        if in_frames == 0 || max_out_frames == 0 {
            return (0, 0);
        }

        let mut out_idx = 0;
        let mut input_idx = 0;
        let mut phase_q32 = self.phase_q32;
        let ratio_q32 = self.ratio_q32;
        let bypass_at_zero_frac = self.cutoff_ratio >= 1.0;

        loop {
            while phase_q32 >= Q32_ONE_U64 {
                if input_idx >= in_frames {
                    self.phase_q32 = phase_q32;
                    self.phase = u64_q32_32_to_f64_soft_free(phase_q32);
                    self.last_synced_phase_bits = self.phase.to_bits();
                    return (input_idx, out_idx);
                }
                let start = input_idx * channels;
                self.push_frame(&input[start..start + channels]);
                input_idx += 1;
                phase_q32 -= Q32_ONE_U64;
            }

            while phase_q32 < Q32_ONE_U64 {
                if out_idx >= max_out_frames {
                    self.phase_q32 = phase_q32;
                    self.phase = u64_q32_32_to_f64_soft_free(phase_q32);
                    self.last_synced_phase_bits = self.phase.to_bits();
                    return (input_idx, out_idx);
                }

                let frac = u64_q32_32_to_f32_soft_free(phase_q32);
                let out_base = out_idx * channels;
                if self.cutoff_ratio < 1.0
                    && let Some(t) = self.downsample_table.as_deref()
                    && t.len() == SINC_TABLE_ROWS
                {
                    let (table, phase_one_row) = (&t[..SINC_PHASES], &t[SINC_PHASES]);
                    for c in 0..channels {
                        output[out_base + c] = interpolate_ring_with_table(
                            &self.history[c],
                            self.write_pos,
                            frac,
                            table,
                            phase_one_row,
                            bypass_at_zero_frac,
                        );
                    }
                } else {
                    for c in 0..channels {
                        output[out_base + c] = interpolate_ring_half_table(
                            &self.history[c],
                            self.write_pos,
                            frac,
                            bypass_at_zero_frac,
                        );
                    }
                }

                out_idx += 1;
                phase_q32 = phase_q32.saturating_add(ratio_q32);
            }
        }
    }

    /// Flushes the remaining filter tail at EOF by feeding zero-padding equal to the
    /// filter half-length (`32` source frames) and appending all produced interleaved samples
    /// to `output`.
    ///
    /// Returns the number of output frames appended to `output`.
    pub fn flush(&mut self, output: &mut Vec<f32>) -> usize {
        if self.channels == 0 || self.ratio_q32 == 0 {
            return 0;
        }

        let channels = self.channels;
        let zeros = [0.0_f32; FLUSH_IN_CHUNK_FRAMES * MAX_CHANNELS];
        let mut scratch = [0.0_f32; FLUSH_OUT_CHUNK_FRAMES * MAX_CHANNELS];
        let mut remaining_zero_frames = SINC_HALF_LEN;
        let mut total_produced_frames = 0;

        while remaining_zero_frames > 0 {
            let chunk_frames = remaining_zero_frames.min(FLUSH_IN_CHUNK_FRAMES);
            let (consumed, produced) = self.process(
                &zeros[..chunk_frames * channels],
                &mut scratch[..FLUSH_OUT_CHUNK_FRAMES * channels],
            );
            if produced > 0 {
                output.extend_from_slice(&scratch[..produced * channels]);
                total_produced_frames += produced;
            }
            if consumed == 0 && produced == 0 {
                break;
            }
            remaining_zero_frames = remaining_zero_frames.saturating_sub(consumed);
        }

        total_produced_frames
    }
}

/// Resamples an entire interleaved buffer from `source_rate` to `target_rate` offline (`0` soft-float).
///
/// Discards the leading filter group delay and flushes the EOF tail so the output is
/// phase-aligned and has the exact expected length `round(input_frames * target_rate / source_rate)`.
#[must_use]
pub fn offline_resample_interleaved(
    input: &[f32],
    source_rate: f64,
    target_rate: f64,
    channels: usize,
) -> Vec<f32> {
    let src_f32 = f64_to_f32_soft_free(source_rate);
    let dst_f32 = f64_to_f32_soft_free(target_rate);
    if input.is_empty()
        || channels == 0
        || !src_f32.is_finite()
        || !dst_f32.is_finite()
        || src_f32 <= 0.0
        || dst_f32 <= 0.0
    {
        return Vec::new();
    }
    let ch = channels.min(MAX_CHANNELS);
    let in_frames = input.len() / ch;
    if in_frames == 0 {
        return Vec::new();
    }
    if (src_f32 - dst_f32).abs() < 1.0 {
        return input[..in_frames * ch].to_vec();
    }

    let inv_ratio_q64 = ratio_f32_to_q64_soft_free(1, dst_f32, 1.0, 1, src_f32);
    if inv_ratio_q64 <= 0 {
        return Vec::new();
    }
    let scaled_q64 = (in_frames as u128).saturating_mul(inv_ratio_q64 as u128);
    let expected_frames = ((scaled_q64.saturating_add(1_u128 << 63)) >> 64) as usize;
    if expected_frames == 0 {
        return Vec::new();
    }

    let mut resampler = StreamingLinearResampler::new(source_rate, target_rate, ch);
    let latency = resampler.latency_samples();
    let total_needed_frames = latency + expected_frames;

    let mut raw_output = Vec::with_capacity((total_needed_frames + 8) * ch);
    let mut chunk_scratch = alloc::vec![0.0_f32; FLUSH_OUT_CHUNK_FRAMES * ch];

    let mut in_offset_frames = 0;
    let mut total_produced_frames = 0;
    while in_offset_frames < in_frames {
        let (consumed, produced) = resampler.process(
            &input[in_offset_frames * ch..in_frames * ch],
            &mut chunk_scratch,
        );
        if produced > 0 {
            raw_output.extend_from_slice(&chunk_scratch[..produced * ch]);
            total_produced_frames += produced;
        }
        if consumed == 0 && produced == 0 {
            break;
        }
        in_offset_frames += consumed;
    }

    total_produced_frames += resampler.flush(&mut raw_output);

    // Handle the rare rounding edge case where `latency + expected_frames` exceeds
    // produced frames by 1 due to simultaneous half-sample round-ups.
    let zero_frame = [0.0_f32; MAX_CHANNELS];
    while total_produced_frames < total_needed_frames {
        let (consumed, produced) = resampler.process(&zero_frame[..ch], &mut chunk_scratch);
        if produced > 0 {
            raw_output.extend_from_slice(&chunk_scratch[..produced * ch]);
            total_produced_frames += produced;
        }
        if consumed == 0 && produced == 0 {
            break;
        }
    }

    let start_sample = (latency * ch).min(raw_output.len());
    let end_sample = (total_needed_frames * ch).min(raw_output.len());
    raw_output[start_sample..end_sample].to_vec()
}

/// Resample an entire mono buffer from `source_rate` to `target_rate` offline.
///
/// Returns a newly allocated, phase-aligned buffer at the target sample rate with exact
/// expected length `round(input.len() * target_rate / source_rate)`.
#[must_use]
pub fn offline_resample(input: &[f32], source_rate: f32, target_rate: f32) -> Vec<f32> {
    offline_resample_interleaved(
        input,
        crate::fast_math::f32_to_f64_soft_free(source_rate),
        crate::fast_math::f32_to_f64_soft_free(target_rate),
        1,
    )
}
