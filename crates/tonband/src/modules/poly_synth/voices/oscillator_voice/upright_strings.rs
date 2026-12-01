//! Plucked double-bass string voice shared by the scalar and SIMD waveform generators.
//!
//! Fitted to the University of Iowa MIS double-bass pizzicato recordings (E1 to E3, ff):
//! - harmonic partials (exact integer ratios, so a held note never clicks at the phase wrap);
//! - the finger plucks 0.32 of the speaking length, which dips the partials near H3 and H6;
//! - the string spectrum tilts as `n^-1.87`, and the fleshy fingertip is a second-order low-pass
//!   (680 Hz at C2, sinking slightly with pitch) that opens with hardness (`timbre`, which
//!   follows velocity);
//! - the body radiates fundamentals below about 64 Hz weakly (eighth-order high-pass), so the
//!   lowest notes speak through their second harmonic like a real bass;
//! - every partial decays exponentially (T60 about 2.3 s at C2), faster for higher notes and
//!   for upper partials, so the pluck is bright and the tail is round;
//! - a short inharmonic body knock marks the pluck.

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::dyadic_ratio;
use crate::fast_math::FastMathExt;

/// Partials synthesized per string.
const UPRIGHT_PARTIALS: usize = 16;

/// String excitation per partial: the pluck-point comb `0.639 + 0.361 |sin(0.32 pi n)|` times
/// the plucked-string tilt `n^-1.871`.
const UPRIGHT_STRING_WEIGHTS: [f32; UPRIGHT_PARTIALS] = [
    0.943_80, 0.263_99, 0.087_60, 0.068_55, 0.048_36, 0.025_51, 0.023_24, 0.020_30, 0.012_65,
    0.011_46, 0.011_25, 0.007_78, 0.006_70, 0.007_17, 0.005_36, 0.004_31,
];

/// Relative decay rate per partial (`sqrt(n)`): upper partials fade faster.
const UPRIGHT_DECAY_PARTIAL_SCALES: [f32; UPRIGHT_PARTIALS] = [
    1.0,
    core::f32::consts::SQRT_2,
    1.732_051,
    2.0,
    2.236_068,
    2.449_49,
    2.645_751,
    2.828_427,
    3.0,
    3.162_278,
    3.316_625,
    3.464_102,
    3.605_551,
    3.741_657,
    3.872_983,
    4.0,
];

/// Reference pitch (C2) of the pitch-dependent finger and decay laws, in Hz.
const UPRIGHT_REFERENCE_HZ: f32 = 65.41;

/// Fingertip low-pass corner at C2 and forte hardness, in Hz.
const UPRIGHT_FINGER_CORNER_HZ: f32 = 679.0;

/// Exponent of the fingertip corner over pitch: higher notes are plucked relatively darker.
const UPRIGHT_FINGER_PITCH_EXPONENT: f32 = -0.266;

/// Octaves the fingertip corner climbs per unit of hardness.
const UPRIGHT_FINGER_OCTAVES_PER_HARDNESS: f32 = 3.0;

/// Hardness at which the fingertip corner sits at its reference value (a forte pluck).
const UPRIGHT_FINGER_REFERENCE_HARDNESS: f32 = 0.52;

/// Partials above this multiple of the fingertip corner are over 60 dB down and are skipped.
const UPRIGHT_FINGER_AUDIBLE_SPAN: f32 = 32.0;

/// Body radiation high-pass corner (eighth order), in Hz.
const UPRIGHT_BODY_CORNER_HZ: f32 = 64.2;

/// Amplitude decay rate of the fundamental at C2, in nepers per second (T60 about 2.3 s).
const UPRIGHT_DECAY_RATE_AT_REFERENCE: f32 = 3.0;

/// Exponent of the decay rate over pitch: low notes ring longer than high notes.
const UPRIGHT_DECAY_PITCH_EXPONENT: f32 = 0.4;

/// Highest normalized partial frequency synthesized; partials above it are dropped (no aliasing).
const UPRIGHT_ALIAS_GUARD_NORM: f32 = 0.45;

/// RMS of the summed string partials at the onset, independent of pitch and hardness.
const UPRIGHT_OUTPUT_SCALE: f32 = 0.42;

/// Body knock partials relative to the fundamental (inharmonic, woody).
const UPRIGHT_KNOCK_RATIOS: [f32; 2] = [dyadic_ratio(1.52), dyadic_ratio(2.48)];

/// Relative level of each body knock partial.
const UPRIGHT_KNOCK_SHARES: [f32; 2] = [1.0, 0.6];

/// Body knock decay rate, in nepers per second (about 36 ms).
const UPRIGHT_KNOCK_DECAY_RATE: f32 = 28.0;

/// Body knock level at zero hardness, relative to the string output.
const UPRIGHT_KNOCK_SOFT_LEVEL: f32 = 0.03;

/// Additional body knock level per unit of hardness.
const UPRIGHT_KNOCK_LEVEL_PER_HARDNESS: f32 = 0.08;

/// String energies below this are treated as silent (avoids dividing by zero).
const UPRIGHT_MIN_ENERGY: f32 = 1e-12;

/// Instantaneous partial amplitudes of one plucked note, shared by both generators.
struct UprightPartials {
    /// Amplitude of each partial; zero from `count` on.
    weights: [f32; UPRIGHT_PARTIALS],
    /// Number of synthesized partials (below the fingertip span and the alias guard).
    count: usize,
    /// Body knock amplitude at this instant.
    knock_level: f32,
}

/// Computes the partial amplitudes of a note with fundamental `dt` (f0 / `sample_rate`) at
/// `note_age_sec`.
fn upright_partials(timbre: f32, dt: f32, note_age_sec: f32, sample_rate: f32) -> UprightPartials {
    let hardness = timbre.clamp(0.0, 1.0);
    let fundamental_hz = dt * sample_rate;
    let pitch = fundamental_hz / UPRIGHT_REFERENCE_HZ;
    let hardness_octaves =
        UPRIGHT_FINGER_OCTAVES_PER_HARDNESS * (hardness - UPRIGHT_FINGER_REFERENCE_HARDNESS);
    let finger_corner_hz = UPRIGHT_FINGER_CORNER_HZ
        * pitch.fast_powf(UPRIGHT_FINGER_PITCH_EXPONENT)
        * hardness_octaves.fast_exp2();
    let audible_limit_hz = finger_corner_hz * UPRIGHT_FINGER_AUDIBLE_SPAN;
    let decay_rate =
        UPRIGHT_DECAY_RATE_AT_REFERENCE * pitch.fast_powf(UPRIGHT_DECAY_PITCH_EXPONENT);

    let mut weights = [0.0; UPRIGHT_PARTIALS];
    let mut energy = 0.0;
    let mut count = 0;
    for (index, string_weight) in UPRIGHT_STRING_WEIGHTS.iter().enumerate() {
        let harmonic = (index + 1) as f32;
        let partial_hz = harmonic * fundamental_hz;
        let is_fundamental = index == 0;
        if harmonic * dt >= UPRIGHT_ALIAS_GUARD_NORM
            || (partial_hz >= audible_limit_hz && !is_fundamental)
        {
            break;
        }
        let amplitude = string_weight
            * finger_response(partial_hz / finger_corner_hz)
            * body_response(partial_hz / UPRIGHT_BODY_CORNER_HZ);
        energy += amplitude * amplitude;
        let decay = (-decay_rate * UPRIGHT_DECAY_PARTIAL_SCALES[index] * note_age_sec).fast_exp();
        weights[index] = amplitude * decay;
        count = index + 1;
    }
    let normalization = if energy > UPRIGHT_MIN_ENERGY {
        UPRIGHT_OUTPUT_SCALE / energy.fast_sqrt()
    } else {
        0.0
    };
    for weight in &mut weights[..count] {
        *weight *= normalization;
    }

    let knock_fits = UPRIGHT_KNOCK_RATIOS[1] * dt < UPRIGHT_ALIAS_GUARD_NORM;
    let knock_level = if knock_fits {
        UPRIGHT_KNOCK_LEVEL_PER_HARDNESS.fast_mul_add(hardness, UPRIGHT_KNOCK_SOFT_LEVEL)
            * (-UPRIGHT_KNOCK_DECAY_RATE * note_age_sec).fast_exp()
    } else {
        0.0
    };
    UprightPartials {
        weights,
        count,
        knock_level,
    }
}

/// Second-order fingertip low-pass magnitude at `x` = partial frequency / fingertip corner.
#[inline]
fn finger_response(x: f32) -> f32 {
    1.0 / x.fast_mul_add(x, 1.0)
}

/// Eighth-order body radiation high-pass magnitude at `x` = frequency / body corner.
#[inline]
fn body_response(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    let x8 = x4 * x4;
    x8 / (1.0 + x8)
}

/// One upright-bass sample at the continuous (unwrapped) phase `cont_phase`.
#[inline]
pub(super) fn upright_scalar(
    cont_phase: f32,
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32 {
    use crate::fast_math::fast_sin_norm;

    let partials = upright_partials(timbre, dt, note_age_sec, sample_rate);
    let strings: f32 = (0..partials.count)
        .map(|index| partials.weights[index] * fast_sin_norm(cont_phase * (index + 1) as f32))
        .sum();
    let knock: f32 = UPRIGHT_KNOCK_RATIOS
        .iter()
        .zip(UPRIGHT_KNOCK_SHARES)
        .map(|(ratio, share)| share * fast_sin_norm(cont_phase * ratio))
        .sum();
    strings + knock * partials.knock_level
}

/// Eight upright-bass samples at the continuous (unwrapped) phases `cont_phases`.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
pub(super) fn upright_simd(
    cont_phases: f32x8,
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32x8 {
    use crate::fast_math::fast_sin_norm_f32x8;

    let partials = upright_partials(timbre, dt, note_age_sec, sample_rate);
    let strings = (0..partials.count).fold(f32x8::splat(0.0), |acc, index| {
        acc + fast_sin_norm_f32x8(cont_phases * f32x8::splat((index + 1) as f32))
            * f32x8::splat(partials.weights[index])
    });
    let knock = UPRIGHT_KNOCK_RATIOS.iter().zip(UPRIGHT_KNOCK_SHARES).fold(
        f32x8::splat(0.0),
        |acc, (ratio, share)| {
            acc + fast_sin_norm_f32x8(cont_phases * f32x8::splat(*ratio)) * f32x8::splat(share)
        },
    );
    strings + knock * f32x8::splat(partials.knock_level)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const E1_HZ: f32 = 41.2;
    const C2_HZ: f32 = 65.41;
    const C3_HZ: f32 = 130.81;
    const G4_HZ: f32 = 392.0;
    const SOFT: f32 = 0.15;
    const FORTE: f32 = 0.52;
    const ONSET_SEC: f32 = 0.0;
    /// Measured C2 pizzicato T60 (seconds) and the tolerated ratio either way.
    const C2_T60_SEC: f32 = 2.3;
    const T60_TOLERANCE_RATIO: f32 = 1.4;
    const T60_SECONDS_PER_NEPER: f32 = 6.908;

    fn onset(note_hz: f32, hardness: f32) -> UprightPartials {
        upright_partials(
            hardness,
            note_hz / SAMPLE_RATE_HZ,
            ONSET_SEC,
            SAMPLE_RATE_HZ,
        )
    }

    /// Energy above the third partial relative to the total.
    fn upper_share(partials: &UprightPartials) -> f32 {
        let total: f32 = partials.weights.iter().map(|w| w * w).sum();
        let upper: f32 = partials.weights[3..].iter().map(|w| w * w).sum();
        upper / total
    }

    /// Engine rates the voice must sound identical at.
    const OTHER_SAMPLE_RATES_HZ: [f32; 2] = [44_100.0, 96_000.0];
    /// Largest partial-amplitude difference tolerated between sample rates.
    const RATE_INVARIANCE_TOLERANCE: f32 = 1e-4;

    #[test]
    fn spectrum_is_independent_of_the_sample_rate() {
        let reference = onset(C2_HZ, FORTE);
        for sample_rate_hz in OTHER_SAMPLE_RATES_HZ {
            let other = upright_partials(FORTE, C2_HZ / sample_rate_hz, ONSET_SEC, sample_rate_hz);
            assert_eq!(
                other.count, reference.count,
                "partial count at {sample_rate_hz} Hz"
            );
            for (index, (expected, actual)) in reference
                .weights
                .iter()
                .zip(other.weights.iter())
                .enumerate()
            {
                assert!(
                    (expected - actual).abs() < RATE_INVARIANCE_TOLERANCE,
                    "partial {index} at {sample_rate_hz} Hz: {actual} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn lowest_notes_speak_through_their_second_harmonic() {
        let e1 = onset(E1_HZ, FORTE);
        assert!(
            e1.weights[0] < e1.weights[1],
            "the body must leave the E1 fundamental below its octave: {:?}",
            e1.weights
        );
        let c2 = onset(C2_HZ, FORTE);
        assert!(
            c2.weights[0] >= c2.weights.iter().copied().fold(0.0, f32::max),
            "C2 is led by its fundamental: {:?}",
            c2.weights
        );
    }

    #[test]
    fn harder_plucks_are_brighter_at_equal_level() {
        let soft = onset(C2_HZ, SOFT);
        let hard = onset(C2_HZ, FORTE);
        assert!(
            upper_share(&hard) > 2.0 * upper_share(&soft),
            "hardness must open the fingertip: soft {}, hard {}",
            upper_share(&soft),
            upper_share(&hard)
        );
        let rms = |p: &UprightPartials| p.weights.iter().map(|w| w * w).sum::<f32>().sqrt();
        assert!(
            (rms(&soft) - rms(&hard)).abs() < 1e-3,
            "velocity loudness belongs to the amp, not the string spectrum"
        );
    }

    #[test]
    fn low_notes_ring_longest_and_upper_partials_fade_first() {
        let t60 = |note_hz: f32| {
            let pitch = note_hz / UPRIGHT_REFERENCE_HZ;
            T60_SECONDS_PER_NEPER
                / (UPRIGHT_DECAY_RATE_AT_REFERENCE * pitch.powf(UPRIGHT_DECAY_PITCH_EXPONENT))
        };
        let c2_t60 = t60(C2_HZ);
        assert!(
            c2_t60 < C2_T60_SEC * T60_TOLERANCE_RATIO && c2_t60 > C2_T60_SEC / T60_TOLERANCE_RATIO,
            "C2 T60: model {c2_t60} s, reference {C2_T60_SEC} s"
        );
        assert!(t60(C3_HZ) < c2_t60, "higher notes decay faster");
        let early = onset(C2_HZ, FORTE);
        let late = upright_partials(FORTE, C2_HZ / SAMPLE_RATE_HZ, 1.0, SAMPLE_RATE_HZ);
        assert!(
            late.weights[4] / early.weights[4] < late.weights[0] / early.weights[0],
            "upper partials fade faster than the fundamental"
        );
    }

    #[test]
    fn partials_stay_below_the_alias_guard() {
        let g4 = onset(G4_HZ, 1.0);
        assert!(
            (0..g4.count).all(|index| (index + 1) as f32 * G4_HZ / SAMPLE_RATE_HZ
                < UPRIGHT_ALIAS_GUARD_NORM),
            "every synthesized partial must stay below the alias guard"
        );
        assert!(
            g4.count >= 1 && g4.weights[0] > 0.0,
            "G4 keeps its fundamental"
        );
    }

    #[test]
    fn pluck_starts_silent_and_never_clips() {
        let dt = C2_HZ / SAMPLE_RATE_HZ;
        assert!(
            upright_scalar(0.0, 1.0, dt, ONSET_SEC, SAMPLE_RATE_HZ).abs() < 1e-6,
            "string and body start at rest"
        );
        let peak = (0..4_000)
            .map(|step| {
                let note_age_sec = step as f32 / SAMPLE_RATE_HZ;
                upright_scalar(step as f32 * dt, 1.0, dt, note_age_sec, SAMPLE_RATE_HZ).abs()
            })
            .fold(0.0, f32::max);
        assert!(
            peak < 1.0,
            "a hard pluck must stay below full scale: {peak}"
        );
    }
}
