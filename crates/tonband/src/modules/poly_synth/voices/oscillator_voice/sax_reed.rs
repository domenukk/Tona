//! Single-reed saxophone voice shared by the scalar and SIMD waveform generators.
//!
//! A saxophone reed is one mode-locked oscillator, so every partial is an exact integer harmonic
//! and the steady tone is strictly periodic (an accordion's detuned free reeds beat; a sax does
//! not). Brightness ("edge") blooms with breath pressure after the tongued onset and scales with
//! `timbre`, a short tonguing transient adds upper harmonics at the attack, and a radiation /
//! tone-hole low-pass rolls partials off by absolute frequency so high notes stay reedy rather
//! than shrill.

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::waveforms::partial_decay;
use crate::fast_math::FastMathExt;

/// Number of exact integer reed harmonics synthesized per note.
pub(super) const SAX_PARTIALS: usize = 12;

/// Harmonic numbers, used as multipliers of the continuous phase.
const SAX_HARMONICS: [f32; SAX_PARTIALS] = [
    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0,
];

/// Harmonic amplitudes of a softly blown reed before any edge builds up.
const SAX_SOFT_WEIGHTS: [f32; SAX_PARTIALS] = [
    1.0, 0.30, 0.12, 0.07, 0.045, 0.03, 0.02, 0.015, 0.011, 0.008, 0.006, 0.0045,
];

/// Harmonic amplitudes added by a fully blown, buzzing reed edge (roughly `1/n` above H2).
const SAX_EDGE_WEIGHTS: [f32; SAX_PARTIALS] = [
    0.0, 0.32, 0.33, 0.31, 0.255, 0.22, 0.19, 0.165, 0.139, 0.122, 0.104, 0.0905,
];

/// Harmonic amplitudes of the tonguing transient at the note onset.
const SAX_TONGUE_WEIGHTS: [f32; SAX_PARTIALS] = [
    0.0, 0.06, 0.10, 0.12, 0.12, 0.11, 0.10, 0.09, 0.08, 0.07, 0.06, 0.05,
];

/// Fixed starting phase (cycles) per harmonic: an asymmetric reed wave with a moderate crest factor.
const SAX_PHASES: [f32; SAX_PARTIALS] = [
    0.0, 0.12, 0.24, 0.16, 0.29, 0.19, 0.33, 0.07, 0.41, 0.23, 0.37, 0.11,
];

/// Edge share present even at `timbre = 0`: a speaking reed always buzzes a little.
const SAX_EDGE_FLOOR: f32 = 0.35;

/// Breath-pressure rise rate (1/s) of the edge bloom after the onset (~75 % after 50 ms).
const SAX_BREATH_RISE_RATE: f32 = 30.0;

/// Decay rate (1/s) of the tonguing transient (~30 ms).
const SAX_TONGUE_DECAY_RATE: f32 = 40.0;

/// Radiation / tone-hole lattice corner frequency in Hz.
const SAX_RADIATION_CUTOFF_HZ: f32 = 3_200.0;

/// Highest normalized partial frequency synthesized; partials above it are dropped (no aliasing).
const SAX_ALIAS_GUARD_NORM: f32 = 0.45;

/// Output scale matching the previous reed patch's steady RMS so preset gains stay calibrated.
const SAX_OUTPUT_SCALE: f32 = 0.45;

/// Drive of the reed soft-clipper.
const SAX_SATURATION_DRIVE: f32 = 1.16;

/// Asymmetric bias of the reed soft-clipper (the reed's even-harmonic asymmetry).
const SAX_SATURATION_BIAS: f32 = 0.04;

/// Makeup gain after the reed soft-clipper.
const SAX_SATURATION_MAKEUP: f32 = 0.88;

/// Per-harmonic amplitudes at one instant, shared by the scalar and SIMD generators.
#[inline]
pub(super) fn sax_partial_weights(
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> [f32; SAX_PARTIALS] {
    let radiation_cutoff_norm = SAX_RADIATION_CUTOFF_HZ / sample_rate.max(1.0);
    let breath = 1.0 - partial_decay(note_age_sec, SAX_BREATH_RISE_RATE);
    let tongue = partial_decay(note_age_sec, SAX_TONGUE_DECAY_RATE);
    let edge = (SAX_EDGE_FLOOR + (1.0 - SAX_EDGE_FLOOR) * timbre.clamp(0.0, 1.0)) * breath;
    core::array::from_fn(|idx| {
        let partial_norm = SAX_HARMONICS[idx] * dt;
        if partial_norm >= SAX_ALIAS_GUARD_NORM {
            return 0.0;
        }
        let corner = partial_norm / radiation_cutoff_norm;
        let radiation = 1.0 / corner.fast_mul_add(corner, 1.0);
        let strength = SAX_TONGUE_WEIGHTS[idx].fast_mul_add(
            tongue,
            SAX_EDGE_WEIGHTS[idx].fast_mul_add(edge, SAX_SOFT_WEIGHTS[idx]),
        );
        strength * radiation * SAX_OUTPUT_SCALE
    })
}

/// One saxophone sample at the continuous (unwrapped) phase `cont_phase`.
#[inline]
pub(super) fn sax_scalar(
    cont_phase: f32,
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32 {
    let weights = sax_partial_weights(timbre, dt, note_age_sec, sample_rate);
    let raw: f32 = weights
        .iter()
        .zip(SAX_HARMONICS.iter().zip(SAX_PHASES.iter()))
        .map(|(weight, (harmonic, phase))| {
            weight * crate::fast_math::fast_sin_norm(cont_phase.fast_mul_add(*harmonic, *phase))
        })
        .sum();
    reed_soft_clip(raw)
}

/// Eight saxophone samples at the continuous (unwrapped) phases `cont_phases`.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
pub(super) fn sax_simd(
    cont_phases: f32x8,
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32x8 {
    use crate::fast_math::{fast_sin_norm_f32x8, fast_tanh_f32x8};

    let weights = sax_partial_weights(timbre, dt, note_age_sec, sample_rate);
    let raw = weights
        .iter()
        .zip(SAX_HARMONICS.iter().zip(SAX_PHASES.iter()))
        .fold(f32x8::splat(0.0), |acc, (weight, (harmonic, phase))| {
            acc + fast_sin_norm_f32x8(cont_phases * f32x8::splat(*harmonic) + f32x8::splat(*phase))
                * f32x8::splat(*weight)
        });
    (fast_tanh_f32x8(raw * f32x8::splat(SAX_SATURATION_DRIVE) + f32x8::splat(SAX_SATURATION_BIAS))
        - f32x8::splat(SAX_SATURATION_BIAS))
        * f32x8::splat(SAX_SATURATION_MAKEUP)
}

#[inline]
fn reed_soft_clip(raw: f32) -> f32 {
    (crate::fast_math::fast_tanh(raw.fast_mul_add(SAX_SATURATION_DRIVE, SAX_SATURATION_BIAS))
        - SAX_SATURATION_BIAS)
        * SAX_SATURATION_MAKEUP
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE_HZ: f32 = 44_100.0;
    const A3_HZ: f32 = 220.0;
    const A5_HZ: f32 = 880.0;
    const C7_HZ: f32 = 2_093.0;
    const STEADY_AGE_SEC: f32 = 0.5;
    const ONSET_AGE_SEC: f32 = 0.0;
    const MID_TIMBRE: f32 = 0.5;

    fn edge_energy(weights: &[f32; SAX_PARTIALS]) -> f32 {
        weights[1..].iter().map(|w| w * w).sum::<f32>() / (weights[0] * weights[0])
    }

    #[test]
    fn sax_is_a_single_mode_locked_reed() {
        let dt = A3_HZ / SAMPLE_RATE_HZ;
        for phase in [0.0_f32, 0.13, 0.37, 0.71] {
            let first_cycle = sax_scalar(phase, MID_TIMBRE, dt, STEADY_AGE_SEC, SAMPLE_RATE_HZ);
            let later_cycle =
                sax_scalar(phase + 17.0, MID_TIMBRE, dt, STEADY_AGE_SEC, SAMPLE_RATE_HZ);
            assert!(
                (first_cycle - later_cycle).abs() < 1e-4,
                "a mode-locked reed repeats every cycle (no musette beating): {first_cycle} vs {later_cycle}"
            );
        }
    }

    #[test]
    fn sax_brightness_follows_breath_and_timbre() {
        let dt = A3_HZ / SAMPLE_RATE_HZ;
        let soft = edge_energy(&sax_partial_weights(
            0.0,
            dt,
            STEADY_AGE_SEC,
            SAMPLE_RATE_HZ,
        ));
        let hard = edge_energy(&sax_partial_weights(
            1.0,
            dt,
            STEADY_AGE_SEC,
            SAMPLE_RATE_HZ,
        ));
        assert!(
            hard > soft * 2.0,
            "timbre must open the reed edge: soft {soft}, hard {hard}"
        );

        let onset = sax_partial_weights(MID_TIMBRE, dt, ONSET_AGE_SEC, SAMPLE_RATE_HZ);
        let bloomed = sax_partial_weights(MID_TIMBRE, dt, STEADY_AGE_SEC, SAMPLE_RATE_HZ);
        assert!(
            bloomed[1] > onset[1],
            "the second harmonic blooms as breath pressure builds: onset {}, bloomed {}",
            onset[1],
            bloomed[1]
        );
    }

    #[test]
    fn sax_radiation_rolls_off_by_absolute_frequency_and_never_aliases() {
        let low = sax_partial_weights(
            MID_TIMBRE,
            A3_HZ / SAMPLE_RATE_HZ,
            STEADY_AGE_SEC,
            SAMPLE_RATE_HZ,
        );
        let high = sax_partial_weights(
            MID_TIMBRE,
            A5_HZ / SAMPLE_RATE_HZ,
            STEADY_AGE_SEC,
            SAMPLE_RATE_HZ,
        );
        let eighth_harmonic = 7;
        assert!(
            high[eighth_harmonic] / high[0] < 0.5 * (low[eighth_harmonic] / low[0]),
            "H8 of A5 (7 kHz) must sit far lower relative to H1 than H8 of A3 (1.8 kHz)"
        );

        let top = sax_partial_weights(
            MID_TIMBRE,
            C7_HZ / SAMPLE_RATE_HZ,
            STEADY_AGE_SEC,
            SAMPLE_RATE_HZ,
        );
        let first_aliasing_harmonic = 9;
        assert!(
            top[first_aliasing_harmonic..].iter().all(|w| *w <= 0.0),
            "partials from H10 (20.9 kHz) up must be dropped at C7: {top:?}"
        );
        assert!(top[0] > 0.0, "the C7 fundamental must still sound");
    }
}
