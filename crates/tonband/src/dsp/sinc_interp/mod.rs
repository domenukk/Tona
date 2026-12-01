use alloc::vec::Vec;

use crate::fast_math::{FastMathExt, ext::MissingFloatExt};

/// Number of fractional phase subdivisions in [`SINC_TABLE_256X8`].
pub const SINC_PHASES: usize = 256;
/// Number of taps per phase in [`SINC_TABLE_256X8`].
pub const SINC_TAPS: usize = 8;
/// Number of precomputed anti-aliasing cutoff tiers in [`SINC_TABLE_BANDLIMITED`].
pub const BANDLIMITED_SINC_TIERS: usize = 8;
/// Number of fractional phase subdivisions per tier in [`SINC_TABLE_BANDLIMITED`].
pub const BANDLIMITED_SINC_PHASES: usize = 64;
/// Number of unique half-symmetric phase rows (`0..=32`) per tier in [`SINC_TABLE_BANDLIMITED_HALF`].
const BANDLIMITED_HALF_PHASES: usize = BANDLIMITED_SINC_PHASES / 2 + 1;
/// Number of taps per phase row in [`SINC_TABLE_BANDLIMITED`].
pub const BANDLIMITED_SINC_TAPS: usize = 32;
/// Kaiser window shape parameter $\beta = 7.8$ ($\approx 80\text{ dB}$ sidelobe rejection).
pub const KAISER_BETA: f64 = 7.8;
/// Number of octave decimation levels in [`MipMappedSampleBuffer`] ($1\times, 2\times, 4\times, 8\times$).
pub const MIP_LEVELS: usize = 4;
/// Number of taps in the half-band anti-aliasing FIR used when building octave MIP levels.
const MIP_FIR_TAPS: usize = 63;

const SINC_LEFT_RADIUS: usize = 3;
const SINC_RIGHT_RADIUS: usize = 4;
const BANDLIMITED_LEFT_RADIUS: usize = 15;
const BANDLIMITED_RIGHT_RADIUS: usize = 16;
const HERMITE_LEFT_RADIUS: usize = 1;
const HERMITE_RIGHT_RADIUS: usize = 2;
const HERMITE_TAPS: usize = 4;
const BANDLIMITED_HALF_WIDTH: f64 = 16.0;
const STEREO_CHANNELS: usize = 2;
const MONO_CHANNELS: usize = 1;
const UNIT_STEP_EPSILON: f32 = 1.001;
const MAX_FRAC_CLAMP: f32 = 0.999_999;
const Q32_FRAC_TO_Q24_SHIFT: u32 = 8;
const Q24_INV_SCALE: f32 = 1.0 / 16_777_216.0;
const MIP_LEVEL_0_MAX_SPEED: f32 = 2.0;
const MIP_LEVEL_1_MAX_SPEED: f32 = 4.0;
const MIP_LEVEL_2_MAX_SPEED: f32 = 8.0;
const MIP_INV_DECIM: [f32; MIP_LEVELS] = [1.0, 0.5, 0.25, 0.125];

/// Upper playback-step bounds for tiers `0..7` (`tier 7` covers `step > 4.30`).
const BANDLIMITED_TIER_STEP_LIMITS: [f32; BANDLIMITED_SINC_TIERS - 1] =
    [1.15, 1.35, 1.60, 1.95, 2.40, 3.10, 4.30];

/// Normalized sinc cutoff frequencies (`1.0` = source Nyquist) per tier in [`SINC_TABLE_BANDLIMITED`].
const BANDLIMITED_TIER_CUTOFFS: [f64; BANDLIMITED_SINC_TIERS] =
    [0.76, 0.64, 0.55, 0.43, 0.33, 0.21, 0.14, 0.09];

pub(crate) const fn const_sqrt(y: f64) -> f64 {
    if y <= 0.0 {
        return 0.0;
    }
    let mut s = if y > 1.0 { y * 0.5 } else { 1.0 };
    let mut i = 0;
    while i < 16 {
        s = f64::midpoint(s, y / s);
        i += 1;
    }
    s
}

pub(crate) const fn const_bessel_i0(z: f64) -> f64 {
    let half_z = z * 0.5;
    let half_z_sq = half_z * half_z;
    let mut sum = 1.0;
    let mut term = 1.0;
    let mut k = 1;
    while k <= 24 {
        let kf = k as f64;
        term *= half_z_sq / (kf * kf);
        sum += term;
        k += 1;
    }
    sum
}

const fn const_sin_pi(x: f64) -> f64 {
    let half = x * 0.5;
    let two_n = if half >= 0.0 {
        (half + 0.5) as i64 as f64
    } else {
        (half - 0.5) as i64 as f64
    };
    let mut u = x - 2.0 * two_n;
    if u > 1.0 {
        u -= 2.0;
    } else if u < -1.0 {
        u += 2.0;
    }
    if u > 0.5 {
        u = 1.0 - u;
    } else if u < -0.5 {
        u = -1.0 - u;
    }
    let z = u * core::f64::consts::PI;
    let z2 = z * z;
    let mut sum = z;
    let mut term = z;
    let mut k = 1;
    while k <= 7 {
        let denom = ((2 * k) * (2 * k + 1)) as f64;
        term *= -z2 / denom;
        sum += term;
        k += 1;
    }
    sum
}

pub(crate) const fn const_sinc(x: f64) -> f64 {
    let abs_x = if x < 0.0 { -x } else { x };
    if abs_x < 1e-9 {
        1.0
    } else {
        const_sin_pi(x) / (core::f64::consts::PI * x)
    }
}

const fn build_sinc_table_256x8() -> [[f32; SINC_TAPS]; SINC_PHASES] {
    let mut table = [[0.0f32; SINC_TAPS]; SINC_PHASES];
    let inv_i0_beta = 1.0 / const_bessel_i0(KAISER_BETA);
    let half_width = (SINC_TAPS as f64) * 0.5;

    let mut phase_idx = 0;
    while phase_idx < SINC_PHASES {
        let frac = (phase_idx as f64) / (SINC_PHASES as f64);
        let mut raw_taps = [0.0f64; SINC_TAPS];
        let mut sum = 0.0f64;
        let mut tap_idx = 0;
        while tap_idx < SINC_TAPS {
            let tap_offset = (tap_idx as isize - (SINC_LEFT_RADIUS as isize)) as f64;
            let x = tap_offset - frac;
            let norm = x / half_width;
            let arg_sq = 1.0 - norm * norm;
            let w = if arg_sq <= 0.0 {
                0.0
            } else {
                const_bessel_i0(KAISER_BETA * const_sqrt(arg_sq)) * inv_i0_beta
            };
            let val = const_sinc(x) * w;
            raw_taps[tap_idx] = val;
            sum += val;
            tap_idx += 1;
        }
        let inv_sum = if sum > 1e-12 { 1.0 / sum } else { 1.0 };
        let mut f32_sum = 0.0f64;
        let mut t = 0;
        while t < SINC_TAPS {
            let wt = (raw_taps[t] * inv_sum) as f32;
            table[phase_idx][t] = wt;
            f32_sum += wt as f64;
            t += 1;
        }
        let center = if frac >= 0.5 {
            SINC_LEFT_RADIUS + 1
        } else {
            SINC_LEFT_RADIUS
        };
        table[phase_idx][center] = ((table[phase_idx][center] as f64) + (1.0 - f32_sum)) as f32;
        phase_idx += 1;
    }
    table
}

const fn build_bandlimited_kaiser_win() -> [[f64; BANDLIMITED_SINC_TAPS]; BANDLIMITED_SINC_PHASES] {
    let inv_i0_beta = 1.0 / const_bessel_i0(KAISER_BETA);
    let mut kaiser_win = [[0.0f64; BANDLIMITED_SINC_TAPS]; BANDLIMITED_SINC_PHASES];
    let mut p = 0;
    while p < BANDLIMITED_SINC_PHASES {
        let frac = (p as f64) / (BANDLIMITED_SINC_PHASES as f64);
        let mut t = 0;
        while t < BANDLIMITED_SINC_TAPS {
            let k = (t as isize - (BANDLIMITED_LEFT_RADIUS as isize)) as f64;
            let u = (k - frac) / BANDLIMITED_HALF_WIDTH;
            let arg_sq = 1.0 - u * u;
            kaiser_win[p][t] = if arg_sq <= 0.0 {
                0.0
            } else {
                const_bessel_i0(KAISER_BETA * const_sqrt(arg_sq)) * inv_i0_beta
            };
            t += 1;
        }
        p += 1;
    }
    kaiser_win
}

const BANDLIMITED_KAISER_WIN: [[f64; BANDLIMITED_SINC_TAPS]; BANDLIMITED_SINC_PHASES] =
    build_bandlimited_kaiser_win();

const fn build_bandlimited_sinc_phase_row(
    fc: f64,
    phase_idx: usize,
) -> [f32; BANDLIMITED_SINC_TAPS] {
    let mut row = [0.0f32; BANDLIMITED_SINC_TAPS];
    let frac = (phase_idx as f64) / (BANDLIMITED_SINC_PHASES as f64);
    let mut raw_taps = [0.0f64; BANDLIMITED_SINC_TAPS];
    let mut sum = 0.0f64;
    let mut tap_idx = 0;
    while tap_idx < BANDLIMITED_SINC_TAPS {
        let k = (tap_idx as isize - (BANDLIMITED_LEFT_RADIUS as isize)) as f64;
        let x = k - frac;
        let val = fc * const_sinc(fc * x) * BANDLIMITED_KAISER_WIN[phase_idx][tap_idx];
        raw_taps[tap_idx] = val;
        sum += val;
        tap_idx += 1;
    }
    let inv_sum = if sum > 1e-12 { 1.0 / sum } else { 1.0 };
    let mut f32_sum = 0.0f64;
    let mut t = 0;
    while t < BANDLIMITED_SINC_TAPS {
        let wt = (raw_taps[t] * inv_sum) as f32;
        row[t] = wt;
        f32_sum += wt as f64;
        t += 1;
    }
    let center = if frac >= 0.5 {
        BANDLIMITED_LEFT_RADIUS + 1
    } else {
        BANDLIMITED_LEFT_RADIUS
    };
    row[center] = ((row[center] as f64) + (1.0 - f32_sum)) as f32;
    row
}

const fn build_bandlimited_sinc_tier(
    tier: usize,
) -> [[f32; BANDLIMITED_SINC_TAPS]; BANDLIMITED_SINC_PHASES] {
    let mut tier_table = [[0.0f32; BANDLIMITED_SINC_TAPS]; BANDLIMITED_SINC_PHASES];
    let fc = BANDLIMITED_TIER_CUTOFFS[tier];
    let mut phase_idx = 0;
    while phase_idx < BANDLIMITED_SINC_PHASES {
        tier_table[phase_idx] = build_bandlimited_sinc_phase_row(fc, phase_idx);
        phase_idx += 1;
    }
    tier_table
}

const fn build_bandlimited_sinc_tier_half(
    tier: usize,
) -> [[f32; BANDLIMITED_SINC_TAPS]; BANDLIMITED_HALF_PHASES] {
    let mut tier_table = [[0.0f32; BANDLIMITED_SINC_TAPS]; BANDLIMITED_HALF_PHASES];
    let fc = BANDLIMITED_TIER_CUTOFFS[tier];
    let mut phase_idx = 0;
    while phase_idx < BANDLIMITED_HALF_PHASES {
        tier_table[phase_idx] = build_bandlimited_sinc_phase_row(fc, phase_idx);
        phase_idx += 1;
    }
    tier_table
}

const fn build_mip_halfband_fir() -> [f32; MIP_FIR_TAPS] {
    let mut fir = [0.0f32; MIP_FIR_TAPS];
    let beta = 8.5;
    let inv_i0 = 1.0 / const_bessel_i0(beta);
    let center = (MIP_FIR_TAPS / 2) as isize;
    let half_len = center as f64;
    let fc2 = 0.43;
    let mut sum = 0.0f64;
    let mut i = 0;
    while i < MIP_FIR_TAPS {
        let n = (i as isize - center) as f64;
        let u = n / half_len;
        let arg_sq = 1.0 - u * u;
        let w = if arg_sq <= 0.0 {
            0.0
        } else {
            const_bessel_i0(beta * const_sqrt(arg_sq)) * inv_i0
        };
        let h = fc2 * const_sinc(fc2 * n) * w;
        fir[i] = h as f32;
        sum += h;
        i += 1;
    }
    let inv_sum = 1.0 / sum;
    let mut j = 0;
    while j < MIP_FIR_TAPS {
        fir[j] = ((fir[j] as f64) * inv_sum) as f32;
        j += 1;
    }
    fir
}

/// Compile-time 256-phase $\times$ 8-tap Kaiser-windowed ($\beta = 7.8$) sinc interpolation table in `.rodata`.
pub static SINC_TABLE_256X8: [[f32; SINC_TAPS]; SINC_PHASES] = build_sinc_table_256x8();

/// Compile-time 8-tier $\times$ 64-phase $\times$ 32-tap DC-normalized bandlimited Kaiser-sinc LUT (`64 KiB` `.rodata`, `0 B` SRAM).
pub static SINC_TABLE_BANDLIMITED: [[[f32; BANDLIMITED_SINC_TAPS]; BANDLIMITED_SINC_PHASES];
    BANDLIMITED_SINC_TIERS] = [
    build_bandlimited_sinc_tier(0),
    build_bandlimited_sinc_tier(1),
    build_bandlimited_sinc_tier(2),
    build_bandlimited_sinc_tier(3),
    build_bandlimited_sinc_tier(4),
    build_bandlimited_sinc_tier(5),
    build_bandlimited_sinc_tier(6),
    build_bandlimited_sinc_tier(7),
];

/// Half-symmetric 8-tier $\times$ 33-phase $\times$ 32-tap `.rodata` LUT (`33 KiB`), exploiting
/// exact time-reversal symmetry `row[64 - p][31 - t] == row[p][t]` so LTO `--gc-sections`
/// reclaims `~31 KiB` of `.rodata` Flash and XIP cache footprint on embedded MCUs.
static SINC_TABLE_BANDLIMITED_HALF: [[[f32; BANDLIMITED_SINC_TAPS]; BANDLIMITED_HALF_PHASES];
    BANDLIMITED_SINC_TIERS] = [
    build_bandlimited_sinc_tier_half(0),
    build_bandlimited_sinc_tier_half(1),
    build_bandlimited_sinc_tier_half(2),
    build_bandlimited_sinc_tier_half(3),
    build_bandlimited_sinc_tier_half(4),
    build_bandlimited_sinc_tier_half(5),
    build_bandlimited_sinc_tier_half(6),
    build_bandlimited_sinc_tier_half(7),
];

/// Compile-time 63-tap Kaiser-windowed ($\beta = 8.5$) anti-aliasing FIR for $2\times$ MIP decimation.
static MIP_DECIMATE_FIR: [f32; MIP_FIR_TAPS] = build_mip_halfband_fir();

/// Selects the precomputed anti-aliasing cutoff tier (`0..BANDLIMITED_SINC_TIERS`) for playback rate `step`.
#[inline]
#[must_use]
pub fn select_bandlimited_sinc_tier(step: f32) -> usize {
    let s = MissingFloatExt::abs(step);
    if s <= BANDLIMITED_TIER_STEP_LIMITS[3] {
        if s <= BANDLIMITED_TIER_STEP_LIMITS[1] {
            usize::from(s > BANDLIMITED_TIER_STEP_LIMITS[0])
        } else {
            2 + usize::from(s > BANDLIMITED_TIER_STEP_LIMITS[2])
        }
    } else if s <= BANDLIMITED_TIER_STEP_LIMITS[5] {
        4 + usize::from(s > BANDLIMITED_TIER_STEP_LIMITS[4])
    } else {
        6 + usize::from(s > BANDLIMITED_TIER_STEP_LIMITS[6])
    }
}

#[inline]
#[must_use]
fn phase_index_256(frac: f32) -> usize {
    let phase_f = frac.clamp(0.0, MAX_FRAC_CLAMP) * (SINC_PHASES as f32);
    (phase_f as usize).min(SINC_PHASES - 1)
}

#[inline]
#[must_use]
fn phase_index_64(frac: f32) -> usize {
    let phase_f = frac.clamp(0.0, MAX_FRAC_CLAMP) * (BANDLIMITED_SINC_PHASES as f32);
    (phase_f as usize).min(BANDLIMITED_SINC_PHASES - 1)
}

#[inline(always)]
#[must_use]
fn resolve_half_bandlimited_row(
    tier: usize,
    phase_idx: usize,
) -> (&'static [f32; BANDLIMITED_SINC_TAPS], bool) {
    let t_clamped = tier.min(BANDLIMITED_SINC_TIERS - 1);
    if phase_idx < BANDLIMITED_HALF_PHASES {
        (&SINC_TABLE_BANDLIMITED_HALF[t_clamped][phase_idx], false)
    } else {
        (
            &SINC_TABLE_BANDLIMITED_HALF[t_clamped][BANDLIMITED_SINC_PHASES - phase_idx],
            true,
        )
    }
}

#[inline(always)]
#[must_use]
const fn tap_weight(row: &[f32; BANDLIMITED_SINC_TAPS], t: usize, reversed: bool) -> f32 {
    if reversed {
        row[BANDLIMITED_SINC_TAPS - 1 - t]
    } else {
        row[t]
    }
}

#[inline]
#[must_use]
const fn clamped_tap_frame(idx: usize, tap: usize, left_radius: usize, max_frame: usize) -> usize {
    let raw = idx.saturating_add(tap).saturating_sub(left_radius);
    if raw > max_frame { max_frame } else { raw }
}

/// Evaluates 8-tap Kaiser-windowed sinc interpolation at integer frame `idx` and fractional
/// offset `frac` (`[0.0, 1.0)`) on an interleaved multi-channel buffer.
#[inline]
#[must_use]
pub fn sinc_interp_strided(data: &[f32], idx: usize, frac: f32, channels: usize, ch: usize) -> f32 {
    if data.is_empty() || channels == 0 {
        return 0.0;
    }
    let total_frames = data.len() / channels;
    if total_frames == 0 {
        return 0.0;
    }
    let taps = &SINC_TABLE_256X8[phase_index_256(frac)];

    if channels == MONO_CHANNELS
        && idx >= SINC_LEFT_RADIUS
        && total_frames > SINC_RIGHT_RADIUS
        && idx < total_frames - SINC_RIGHT_RADIUS
    {
        let win = &data[idx - SINC_LEFT_RADIUS..][..SINC_TAPS];
        let mut acc0 = 0.0f32;
        let mut acc1 = 0.0f32;
        acc0 = win[0].fast_mul_add(taps[0], acc0);
        acc1 = win[1].fast_mul_add(taps[1], acc1);
        acc0 = win[2].fast_mul_add(taps[2], acc0);
        acc1 = win[3].fast_mul_add(taps[3], acc1);
        acc0 = win[4].fast_mul_add(taps[4], acc0);
        acc1 = win[5].fast_mul_add(taps[5], acc1);
        acc0 = win[6].fast_mul_add(taps[6], acc0);
        acc1 = win[7].fast_mul_add(taps[7], acc1);
        return acc0 + acc1;
    }

    let max_frame = total_frames - 1;
    let safe_ch = ch.min(channels - 1);
    let mut acc = 0.0f32;

    for (t, &weight) in taps.iter().enumerate() {
        let frame_idx = clamped_tap_frame(idx, t, SINC_LEFT_RADIUS, max_frame);
        let sample_idx = frame_idx * channels + safe_ch;
        if let Some(&s) = data.get(sample_idx) {
            acc = s.fast_mul_add(weight, acc);
        }
    }
    acc
}

/// Evaluates 8-tap Kaiser-windowed sinc interpolation on an interleaved stereo buffer.
///
/// Shares tap weights across both channels (`channels == 2`) with a single interior bounds check.
#[inline]
#[must_use]
pub fn sinc_interp_strided_stereo(data: &[f32], idx: usize, frac: f32) -> (f32, f32) {
    let total_frames = data.len() / STEREO_CHANNELS;
    if total_frames == 0 {
        return (0.0, 0.0);
    }
    let taps = &SINC_TABLE_256X8[phase_index_256(frac)];

    if idx >= SINC_LEFT_RADIUS
        && total_frames > SINC_RIGHT_RADIUS
        && idx < total_frames - SINC_RIGHT_RADIUS
    {
        let win =
            &data[(idx - SINC_LEFT_RADIUS) * STEREO_CHANNELS..][..SINC_TAPS * STEREO_CHANNELS];
        let mut l0 = 0.0f32;
        let mut r0 = 0.0f32;
        let mut l1 = 0.0f32;
        let mut r1 = 0.0f32;
        l0 = win[0].fast_mul_add(taps[0], l0);
        r0 = win[1].fast_mul_add(taps[0], r0);
        l1 = win[2].fast_mul_add(taps[1], l1);
        r1 = win[3].fast_mul_add(taps[1], r1);
        l0 = win[4].fast_mul_add(taps[2], l0);
        r0 = win[5].fast_mul_add(taps[2], r0);
        l1 = win[6].fast_mul_add(taps[3], l1);
        r1 = win[7].fast_mul_add(taps[3], r1);
        l0 = win[8].fast_mul_add(taps[4], l0);
        r0 = win[9].fast_mul_add(taps[4], r0);
        l1 = win[10].fast_mul_add(taps[5], l1);
        r1 = win[11].fast_mul_add(taps[5], r1);
        l0 = win[12].fast_mul_add(taps[6], l0);
        r0 = win[13].fast_mul_add(taps[6], r0);
        l1 = win[14].fast_mul_add(taps[7], l1);
        r1 = win[15].fast_mul_add(taps[7], r1);
        return (l0 + l1, r0 + r1);
    }

    let max_frame = total_frames - 1;
    let mut acc_l = 0.0f32;
    let mut acc_r = 0.0f32;
    for (t, &w) in taps.iter().enumerate() {
        let frame_idx = clamped_tap_frame(idx, t, SINC_LEFT_RADIUS, max_frame);
        let pair_base = frame_idx * STEREO_CHANNELS;
        if let Some(pair) = data.get(pair_base..pair_base + STEREO_CHANNELS) {
            acc_l = pair[0].fast_mul_add(w, acc_l);
            acc_r = pair[1].fast_mul_add(w, acc_r);
        }
    }
    (acc_l, acc_r)
}

/// Evaluates 32-tap bandlimited Kaiser-windowed sinc interpolation on a mono buffer using a
/// pre-selected cutoff `tier` (`0..BANDLIMITED_SINC_TIERS`).
#[inline]
#[must_use]
pub fn sinc_interp_bandlimited_mono_with_tier(
    data: &[f32],
    idx: usize,
    frac: f32,
    tier: usize,
) -> f32 {
    let total_frames = data.len();
    if total_frames == 0 {
        return 0.0;
    }
    let (row, rev) = resolve_half_bandlimited_row(tier, phase_index_64(frac));

    if idx >= BANDLIMITED_LEFT_RADIUS
        && total_frames > BANDLIMITED_RIGHT_RADIUS
        && idx < total_frames - BANDLIMITED_RIGHT_RADIUS
    {
        let win = &data[idx - BANDLIMITED_LEFT_RADIUS..][..BANDLIMITED_SINC_TAPS];
        let (s_chunks, _) = win.as_chunks::<4>();
        let (w_chunks, _) = row.as_chunks::<4>();
        let mut acc0 = 0.0f32;
        let mut acc1 = 0.0f32;
        let mut acc2 = 0.0f32;
        let mut acc3 = 0.0f32;
        if rev {
            for (ci, s) in s_chunks.iter().enumerate() {
                let w = &w_chunks[7 - ci];
                acc0 = s[0].fast_mul_add(w[3], acc0);
                acc1 = s[1].fast_mul_add(w[2], acc1);
                acc2 = s[2].fast_mul_add(w[1], acc2);
                acc3 = s[3].fast_mul_add(w[0], acc3);
            }
        } else {
            for (s, w) in s_chunks.iter().zip(w_chunks.iter()) {
                acc0 = s[0].fast_mul_add(w[0], acc0);
                acc1 = s[1].fast_mul_add(w[1], acc1);
                acc2 = s[2].fast_mul_add(w[2], acc2);
                acc3 = s[3].fast_mul_add(w[3], acc3);
            }
        }
        return (acc0 + acc1) + (acc2 + acc3);
    }

    let max_frame = total_frames - 1;
    let mut acc = 0.0f32;
    for t in 0..BANDLIMITED_SINC_TAPS {
        let frame_idx = clamped_tap_frame(idx, t, BANDLIMITED_LEFT_RADIUS, max_frame);
        acc = data[frame_idx].fast_mul_add(tap_weight(row, t, rev), acc);
    }
    acc
}

/// Evaluates 32-tap bandlimited Kaiser-windowed sinc interpolation simultaneously on both channels
/// of an interleaved stereo buffer (`channels == 2`) using a pre-selected cutoff `tier`.
#[inline]
#[must_use]
pub fn sinc_interp_bandlimited_stereo_with_tier(
    data: &[f32],
    idx: usize,
    frac: f32,
    tier: usize,
) -> (f32, f32) {
    let total_frames = data.len() / STEREO_CHANNELS;
    if total_frames == 0 {
        return (0.0, 0.0);
    }
    let (row, rev) = resolve_half_bandlimited_row(tier, phase_index_64(frac));

    if idx >= BANDLIMITED_LEFT_RADIUS
        && total_frames > BANDLIMITED_RIGHT_RADIUS
        && idx < total_frames - BANDLIMITED_RIGHT_RADIUS
    {
        let win = &data[(idx - BANDLIMITED_LEFT_RADIUS) * STEREO_CHANNELS..]
            [..BANDLIMITED_SINC_TAPS * STEREO_CHANNELS];
        let (s_chunks, _) = win.as_chunks::<8>();
        let (w_chunks, _) = row.as_chunks::<4>();
        let mut acc_l0 = 0.0f32;
        let mut acc_r0 = 0.0f32;
        let mut acc_l1 = 0.0f32;
        let mut acc_r1 = 0.0f32;
        if rev {
            for (ci, s) in s_chunks.iter().enumerate() {
                let w = &w_chunks[7 - ci];
                acc_l0 = s[0].fast_mul_add(w[3], acc_l0);
                acc_r0 = s[1].fast_mul_add(w[3], acc_r0);
                acc_l1 = s[2].fast_mul_add(w[2], acc_l1);
                acc_r1 = s[3].fast_mul_add(w[2], acc_r1);
                acc_l0 = s[4].fast_mul_add(w[1], acc_l0);
                acc_r0 = s[5].fast_mul_add(w[1], acc_r0);
                acc_l1 = s[6].fast_mul_add(w[0], acc_l1);
                acc_r1 = s[7].fast_mul_add(w[0], acc_r1);
            }
        } else {
            for (s, w) in s_chunks.iter().zip(w_chunks.iter()) {
                acc_l0 = s[0].fast_mul_add(w[0], acc_l0);
                acc_r0 = s[1].fast_mul_add(w[0], acc_r0);
                acc_l1 = s[2].fast_mul_add(w[1], acc_l1);
                acc_r1 = s[3].fast_mul_add(w[1], acc_r1);
                acc_l0 = s[4].fast_mul_add(w[2], acc_l0);
                acc_r0 = s[5].fast_mul_add(w[2], acc_r0);
                acc_l1 = s[6].fast_mul_add(w[3], acc_l1);
                acc_r1 = s[7].fast_mul_add(w[3], acc_r1);
            }
        }
        return (acc_l0 + acc_l1, acc_r0 + acc_r1);
    }

    let max_frame = total_frames - 1;
    let mut acc_l = 0.0f32;
    let mut acc_r = 0.0f32;
    for t in 0..BANDLIMITED_SINC_TAPS {
        let w = tap_weight(row, t, rev);
        let frame_idx = clamped_tap_frame(idx, t, BANDLIMITED_LEFT_RADIUS, max_frame);
        let pair_base = frame_idx * STEREO_CHANNELS;
        if let Some(pair) = data.get(pair_base..pair_base + STEREO_CHANNELS) {
            acc_l = pair[0].fast_mul_add(w, acc_l);
            acc_r = pair[1].fast_mul_add(w, acc_r);
        }
    }
    (acc_l, acc_r)
}

/// Evaluates bandlimited Kaiser-windowed sinc interpolation simultaneously on both channels of an
/// interleaved stereo buffer (`channels == 2`).
#[inline]
#[must_use]
pub fn sinc_interp_bandlimited_stereo(
    data: &[f32],
    idx: usize,
    frac: f32,
    step: f32,
) -> (f32, f32) {
    if step <= UNIT_STEP_EPSILON {
        return sinc_interp_strided_stereo(data, idx, frac);
    }
    sinc_interp_bandlimited_stereo_with_tier(data, idx, frac, select_bandlimited_sinc_tier(step))
}

/// Evaluates 4-point 3rd-order Hermite interpolation on an interleaved stereo buffer.
///
/// Shares basis weights across both channels (`channels == 2`) with a single interior bounds check.
#[inline]
#[must_use]
pub fn hermite_4pt_stereo(data: &[f32], idx: usize, frac: f32) -> (f32, f32) {
    let total_frames = data.len() / STEREO_CHANNELS;
    if total_frames == 0 {
        return (0.0, 0.0);
    }
    let w0 = ((-0.5_f32).fast_mul_add(frac, 1.0).fast_mul_add(frac, -0.5)) * frac;
    let w1 = (1.5_f32.fast_mul_add(frac, -2.5) * frac).fast_mul_add(frac, 1.0);
    let w2 = ((-1.5_f32).fast_mul_add(frac, 2.0).fast_mul_add(frac, 0.5)) * frac;
    let w3 = 0.5_f32.fast_mul_add(frac, -0.5) * frac * frac;

    if idx >= HERMITE_LEFT_RADIUS
        && total_frames > HERMITE_RIGHT_RADIUS
        && idx < total_frames - HERMITE_RIGHT_RADIUS
    {
        let win = &data[(idx - HERMITE_LEFT_RADIUS) * STEREO_CHANNELS..]
            [..HERMITE_TAPS * STEREO_CHANNELS];
        let l = win[6].fast_mul_add(
            w3,
            win[4].fast_mul_add(w2, win[2].fast_mul_add(w1, win[0] * w0)),
        );
        let r = win[7].fast_mul_add(
            w3,
            win[5].fast_mul_add(w2, win[3].fast_mul_add(w1, win[1] * w0)),
        );
        return (l, r);
    }

    let max_frame = total_frames - 1;
    let i0 = idx.saturating_sub(HERMITE_LEFT_RADIUS).min(max_frame) * STEREO_CHANNELS;
    let i1 = idx.min(max_frame) * STEREO_CHANNELS;
    let i2 = idx.saturating_add(1).min(max_frame) * STEREO_CHANNELS;
    let i3 = idx.saturating_add(HERMITE_RIGHT_RADIUS).min(max_frame) * STEREO_CHANNELS;
    let l = data[i3].fast_mul_add(
        w3,
        data[i2].fast_mul_add(w2, data[i1].fast_mul_add(w1, data[i0] * w0)),
    );
    let r = data[i3 + 1].fast_mul_add(
        w3,
        data[i2 + 1].fast_mul_add(w2, data[i1 + 1].fast_mul_add(w1, data[i0 + 1] * w0)),
    );
    (l, r)
}

/// Evaluates bandlimited Kaiser-windowed sinc interpolation when `step > 1.0` using the
/// compile-time `.rodata` half-symmetric polyphase LUT (`0` divisions, `0` `fmodf`, `0` `sinf`).
#[inline]
#[must_use]
pub fn sinc_interp_bandlimited_strided(
    data: &[f32],
    idx: usize,
    frac: f32,
    channels: usize,
    ch: usize,
    step: f32,
) -> f32 {
    if step <= UNIT_STEP_EPSILON {
        return sinc_interp_strided(data, idx, frac, channels, ch);
    }
    if data.is_empty() || channels == 0 {
        return 0.0;
    }
    if channels == MONO_CHANNELS {
        return sinc_interp_bandlimited_mono_with_tier(
            data,
            idx,
            frac,
            select_bandlimited_sinc_tier(step),
        );
    }
    let total_frames = data.len() / channels;
    if total_frames == 0 {
        return 0.0;
    }

    let tier = select_bandlimited_sinc_tier(step);
    let (row, rev) = resolve_half_bandlimited_row(tier, phase_index_64(frac));
    let safe_ch = ch.min(channels - 1);

    if channels == STEREO_CHANNELS
        && idx >= BANDLIMITED_LEFT_RADIUS
        && total_frames > BANDLIMITED_RIGHT_RADIUS
        && idx < total_frames - BANDLIMITED_RIGHT_RADIUS
    {
        let win = &data[(idx - BANDLIMITED_LEFT_RADIUS) * STEREO_CHANNELS + safe_ch..];
        let mut acc0 = 0.0f32;
        let mut acc1 = 0.0f32;
        for t in 0..BANDLIMITED_SINC_TAPS {
            let w = tap_weight(row, t, rev);
            if t & 1 == 0 {
                acc0 = win[t * STEREO_CHANNELS].fast_mul_add(w, acc0);
            } else {
                acc1 = win[t * STEREO_CHANNELS].fast_mul_add(w, acc1);
            }
        }
        return acc0 + acc1;
    }

    let max_frame = total_frames - 1;
    let mut acc = 0.0f32;
    for t in 0..BANDLIMITED_SINC_TAPS {
        let w = tap_weight(row, t, rev);
        let frame_idx = clamped_tap_frame(idx, t, BANDLIMITED_LEFT_RADIUS, max_frame);
        if let Some(&s) = data.get(frame_idx * channels + safe_ch) {
            acc = s.fast_mul_add(w, acc);
        }
    }
    acc
}

/// Pre-filtered octave MIP-map pyramid ($1\times, 2\times, 4\times, 8\times$ decimation levels)
/// for alias-free upward sample transposition across $+3$ octaves.
#[derive(Debug, Clone, PartialEq)]
pub struct MipMappedSampleBuffer {
    pub levels: [Vec<f32>; MIP_LEVELS],
    pub channels: usize,
}

impl MipMappedSampleBuffer {
    /// Builds a 4-level octave MIP-map pyramid from a mono sample buffer.
    #[inline]
    #[must_use]
    pub fn from_mono(base_data: &[f32]) -> Self {
        Self::from_interleaved(base_data, 1)
    }

    /// Builds a 4-level octave MIP-map pyramid from an interleaved sample buffer.
    #[must_use]
    pub fn from_interleaved(base_data: &[f32], channels: usize) -> Self {
        let ch_count = channels.max(1);
        let level0 = base_data.to_vec();
        let level1 = Self::decimate_2x(&level0, ch_count);
        let level2 = Self::decimate_2x(&level1, ch_count);
        let level3 = Self::decimate_2x(&level2, ch_count);
        Self {
            levels: [level0, level1, level2, level3],
            channels: ch_count,
        }
    }

    fn decimate_2x(src: &[f32], channels: usize) -> Vec<f32> {
        let src_frames = src.len() / channels;
        if src_frames < 4 {
            return src.to_vec();
        }
        let dst_frames = (src_frames / 2).max(1);
        let mut dst = Vec::with_capacity(dst_frames * channels);
        let half_taps = (MIP_FIR_TAPS / 2) as isize;
        let max_src = (src_frames - 1) as isize;

        for out_f in 0..dst_frames {
            let center = (out_f * 2) as isize;
            for ch in 0..channels {
                let mut sum = 0.0f32;
                for (t, &coeff) in MIP_DECIMATE_FIR.iter().enumerate() {
                    let src_f = (center + (t as isize) - half_taps).clamp(0, max_src) as usize;
                    sum = src[src_f * channels + ch].fast_mul_add(coeff, sum);
                }
                dst.push(sum);
            }
        }
        dst
    }

    /// Selects octave MIP level `L in 0..MIP_LEVELS` such that `abs_speed / 2^L <= 2.0`.
    #[inline]
    #[must_use]
    const fn select_mip_level(abs_speed: f32) -> usize {
        if abs_speed <= MIP_LEVEL_0_MAX_SPEED {
            0
        } else if abs_speed <= MIP_LEVEL_1_MAX_SPEED {
            1
        } else if abs_speed <= MIP_LEVEL_2_MAX_SPEED {
            2
        } else {
            3
        }
    }

    #[inline]
    #[must_use]
    fn clamp_mip_pos(mip_q32: u64, level_frames: usize) -> Option<(usize, f32)> {
        let max_frame = level_frames.checked_sub(1)?;
        let raw_idx = mip_q32 >> crate::fast_math::Q32_SHIFT;
        if raw_idx >= (level_frames as u64) {
            Some((max_frame, 0.0))
        } else {
            let frac = ((mip_q32 as u32) >> Q32_FRAC_TO_Q24_SHIFT) as f32 * Q24_INV_SCALE;
            Some((raw_idx as usize, frac))
        }
    }

    /// Samples channel `ch` at unsigned Q32.32 base-level frame coordinate `pos_q32` with playback
    /// rate `speed`, using pure integer right-shift MIP decimation (`0` `f64`, `0` divisions).
    #[inline]
    #[must_use]
    pub fn sample_at_q32(&self, pos_q32: u64, ch: usize, speed: f32) -> f32 {
        if self.channels == 0 {
            return 0.0;
        }
        let ch_idx = ch.min(self.channels - 1);
        let abs_speed = MissingFloatExt::abs(speed);
        let level = Self::select_mip_level(abs_speed);
        let level_data = &self.levels[level];
        let level_frames = match self.channels {
            MONO_CHANNELS => level_data.len(),
            STEREO_CHANNELS => level_data.len() / STEREO_CHANNELS,
            _ => level_data.len() / self.channels,
        };
        let Some((idx, frac)) = Self::clamp_mip_pos(pos_q32 >> level, level_frames) else {
            return 0.0;
        };
        let effective_step = abs_speed * MIP_INV_DECIM[level];

        sinc_interp_bandlimited_strided(
            level_data,
            idx,
            frac,
            self.channels,
            ch_idx,
            effective_step,
        )
    }

    /// Samples both channels `(left, right)` at unsigned Q32.32 base-level frame coordinate `pos_q32`
    /// with playback rate `speed`, sharing MIP level selection and tap weights (`0` `f64`, `0` divs).
    #[inline]
    #[must_use]
    pub fn sample_stereo_at_q32(&self, pos_q32: u64, speed: f32) -> (f32, f32) {
        if self.channels < STEREO_CHANNELS {
            let m = self.sample_at_q32(pos_q32, 0, speed);
            return (m, m);
        }
        let abs_speed = MissingFloatExt::abs(speed);
        let level = Self::select_mip_level(abs_speed);
        let level_data = &self.levels[level];
        let level_frames = if self.channels == STEREO_CHANNELS {
            level_data.len() / STEREO_CHANNELS
        } else {
            level_data.len() / self.channels
        };
        let Some((idx, frac)) = Self::clamp_mip_pos(pos_q32 >> level, level_frames) else {
            return (0.0, 0.0);
        };
        let effective_step = abs_speed * MIP_INV_DECIM[level];

        if self.channels == STEREO_CHANNELS {
            sinc_interp_bandlimited_stereo(level_data, idx, frac, effective_step)
        } else {
            (
                sinc_interp_bandlimited_strided(
                    level_data,
                    idx,
                    frac,
                    self.channels,
                    0,
                    effective_step,
                ),
                sinc_interp_bandlimited_strided(
                    level_data,
                    idx,
                    frac,
                    self.channels,
                    1,
                    effective_step,
                ),
            )
        }
    }

    /// Samples channel `ch` at base-level frame coordinate `pos` (`0..base_frames`) with playback
    /// rate `speed`, automatically selecting the appropriate octave MIP level and applying
    /// bandlimited Kaiser-windowed sinc interpolation (`0` soft-float calls on Cortex-M33).
    #[inline]
    #[must_use]
    pub fn sample_at(&self, pos: f64, ch: usize, speed: f32) -> f32 {
        self.sample_at_q32(
            crate::fast_math::f64_to_u64_q32_32_soft_free(pos),
            ch,
            speed,
        )
    }

    /// Samples both channels `(left, right)` at base-level frame coordinate `pos` (`0..base_frames`)
    /// with playback rate `speed`, sharing MIP level selection and tap weights across stereo channels.
    #[inline]
    #[must_use]
    pub fn sample_stereo_at(&self, pos: f64, speed: f32) -> (f32, f32) {
        self.sample_stereo_at_q32(crate::fast_math::f64_to_u64_q32_32_soft_free(pos), speed)
    }
}

#[cfg(test)]
mod tests;
