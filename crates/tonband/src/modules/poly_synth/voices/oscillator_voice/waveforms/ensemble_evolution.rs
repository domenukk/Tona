//! Physically-motivated per-voice sustained evolution for ensemble/acoustic `PolySynth` patches
//! (`Horns` / `#brass`, `Strings`, and `Pad` / `#choir`), shared identically between scalar and
//! 8-lane SIMD synthesis paths.
//!
//! Models three physical mechanisms that prevent sustained notes from freezing into static
//! additive tables ("polyphonic ringtone" syndrome) while preserving `CONT_PHASE_MODULUS = 2048`
//! wrap continuity and default loudness within `±0.5 dB`:
//! 1. **Slow Ornstein-Uhlenbeck-like random-walk partial drift**: 4 golden-ratio-incommensurate
//!    slow oscillators (`0.23..1.13 Hz`, seeded per pitch/voice) exchange energy across partials
//!    out of phase (zero-mean power-conserving).
//! 2. **Formant motion**: brass `cuivre` bell-flare sweep (`Horns`), wooden corpus/bridge-hill
//!    tilt + `timbre` bow-pressure (`Strings`), and moving dual vowel formants `F1`/`F2` (`Pad`).
//! 3. **Breath / bow-rosin turbulence coupling**: wrap-safe `64`-cycle chaotic phase/air
//!    turbulence rolled off smoothly below Nyquist so high registers (`C6..C7`) never alias.

use super::{
    HIGH_DAMP_MIN_ACOUSTIC, HIGH_DAMP_MIN_STRINGS, NOTE_SEED_HZ_SCALE, NOTE_SEED_HZ_SCALE_PAD,
    high_damp_from_f0, note_seed_from_f0, partial_decay,
};
use crate::fast_math::{FastMathExt, fast_sin_norm};

/// Sub-period modulus (`64.0` cycles; divides `CONT_PHASE_MODULUS = 2048.0` by exact integer `32`)
/// used for wrap-safe breath and bow-hair turbulence carriers.
pub(super) const TURBULENCE_CYCLE_MOD: f32 = 64.0;
pub(super) const INV_TURBULENCE_CYCLE_MOD: f32 = 1.0 / TURBULENCE_CYCLE_MOD;

/// Quantizes `ratio` to an exact multiple of `1 / 64` so `cont_phase * ratio` is periodic modulo `64`
/// (and therefore periodic modulo `CONT_PHASE_MODULUS = 2048`).
#[must_use]
pub(super) const fn cycle64_ratio(ratio: f32) -> f32 {
    let numer = (ratio * TURBULENCE_CYCLE_MOD + 0.5) as u32;
    (numer as f32) * INV_TURBULENCE_CYCLE_MOD
}

pub(super) const TURB_CARRIER_A_RATIO: f32 = cycle64_ratio(6.39);
pub(super) const TURB_CARRIER_B_RATIO: f32 = cycle64_ratio(11.73);
pub(super) const TURB_MOD_RATIO: f32 = cycle64_ratio(15.31);
pub(super) const TURB_FEEDBACK_DEPTH: f32 = 2.65;
const TURB_MAX_RATIO_FOR_NYQUIST: f32 = 16.0;
const TURB_NYQUIST_CEIL_HZ: f32 = 18_500.0;
const TURB_NYQUIST_INV_SPAN_HZ: f32 = 1.0 / 4_500.0;
const TURB_AGE_RATE_HZ: f32 = 17.3;

const WALK_RATE_1_HZ: f32 = 0.23;
const WALK_RATE_2_HZ: f32 = 0.41;
const WALK_RATE_3_HZ: f32 = 0.67;
const WALK_RATE_4_HZ: f32 = 1.13;
const GOLDEN_CONJ: f32 = 0.618_034;
const SILVER_SEED: f32 = 0.414_213_57;
const BRONZE_SEED: f32 = 0.732_050_8;

const HORNS_SWELL_RATE: f32 = 14.0;
const HORNS_SETTLE_RATE: f32 = 2.2;
const HORNS_BLOOM_DECAY_RATE: f32 = 3.2;
const HORNS_INITIAL_FLARE_RATE: f32 = 9.0;
const HORNS_TONGUE_RATE: f32 = 24.0;
const HORNS_VIB_BASE_HZ: f32 = 4.8;
const HORNS_VIB_SEED_SPAN_HZ: f32 = 0.4;
const HORNS_VIB_DEPTH: f32 = 0.042;
const HORNS_CUIVRE_TILT_DEPTH: f32 = 0.26;
const HORNS_ODD_EVEN_DRIFT_DEPTH: f32 = 0.14;
const HORNS_BREATH_ATTACK_GAIN: f32 = 0.045;
const HORNS_BREATH_SUSTAIN_GAIN: f32 = 0.011;
const HORNS_BREATH_TIMBRE_GAIN: f32 = 0.016;
const HORNS_PARTIAL_NYQUIST_CEIL_HZ: f32 = 19_000.0;
const HORNS_PARTIAL_NYQUIST_INV_SPAN_HZ: f32 = 1.0 / 4_000.0;
const HORNS_CUIVRE_BASE: f32 = 0.14;
const HORNS_CUIVRE_TIMBRE_SQ: f32 = 1.85;
const HORNS_CUIVRE_TONGUE_BOOST: f32 = 0.24;
const HORNS_W8_TAPER: f32 = 0.110;
const HORNS_W9_TAPER: f32 = 0.092;
const HORNS_W10_TAPER: f32 = 0.076;
const HORNS_W11_TAPER: f32 = 0.063;
const HORNS_W12_TAPER: f32 = 0.052;
const HORNS_W13_TAPER: f32 = 0.042;
const HORNS_W14_TAPER: f32 = 0.034;

pub(super) const HORNS_H8_PHASE: f32 = 0.27;
pub(super) const HORNS_H9_PHASE: f32 = 0.16;
pub(super) const HORNS_H10_PHASE: f32 = 0.34;
pub(super) const HORNS_H11_PHASE: f32 = 0.09;
pub(super) const HORNS_H12_PHASE: f32 = 0.23;
pub(super) const HORNS_H13_PHASE: f32 = 0.38;
pub(super) const HORNS_H14_PHASE: f32 = 0.14;
pub(super) const HORNS_UPPER_DETUNE_GAIN: f32 = 0.24;

const STRINGS_SWELL_RATE: f32 = 16.0;
const STRINGS_BITE_RATE: f32 = 18.0;
const STRINGS_BRIDGE_TILT_DEPTH: f32 = 0.28;
const STRINGS_TIMBRE_PIVOT: f32 = 0.48;
const STRINGS_FUND_BASE: f32 = 0.34;
const STRINGS_FUND_TIMBRE_SLOPE: f32 = -0.11;
const STRINGS_SAW_BASE: f32 = 1.0;
const STRINGS_SAW_TIMBRE_SLOPE: f32 = 0.56;
const STRINGS_BODY_H2_BASE: f32 = 0.14;
const STRINGS_BRIDGE_H3_BASE: f32 = 0.11;
const STRINGS_BRIDGE_H3_TIMBRE: f32 = 0.16;
const STRINGS_ROSIN_ATTACK_GAIN: f32 = 0.042;
const STRINGS_ROSIN_SUSTAIN_GAIN: f32 = 0.020;
const STRINGS_ROSIN_TIMBRE_GAIN: f32 = 0.022;

const PAD_SWELL_RATE: f32 = 3.2;
const PAD_F1_CENTER_HZ: f32 = 610.0;
const PAD_F1_SWEEP_HZ: f32 = 155.0;
const PAD_F2_CENTER_HZ: f32 = 1_580.0;
const PAD_F2_SWEEP_HZ: f32 = 460.0;
const PAD_F1_INV_BW_OCT: f32 = 1.45;
const PAD_F2_INV_BW_OCT: f32 = 1.65;
const PAD_BREATH_BASE_GAIN: f32 = 0.016;
const PAD_BREATH_TIMBRE_GAIN: f32 = 0.018;
const PAD_LEVEL_CALIBRATION: f32 = 1.18;

const UNISON_EVOLVE_SWELL_RATE: f32 = 4.0;
const UNISON_H1_BASE: f32 = 0.48;
const UNISON_H1_DRIFT: f32 = 0.07;
const UNISON_H2_BASE: f32 = 0.19;
const UNISON_H2_DRIFT: f32 = 0.06;
const UNISON_H3_BASE: f32 = 0.08;
const UNISON_H3_TIMBRE: f32 = 0.10;
const UNISON_SAW_BASE: f32 = 0.30;
const UNISON_SAW_TIMBRE: f32 = 0.16;
const UNISON_SAW_DRIFT: f32 = 0.08;
const UNISON_LEVEL_CALIBRATION: f32 = 1.24;

/// Bandlimited Nyquist rolloff factor in `[0.0, 1.0]` for turbulence carriers up to `16 * f0`.
#[inline]
#[must_use]
pub(super) fn turbulence_nyquist_damp(f0_hz: f32) -> f32 {
    let top_hz = f0_hz * TURB_MAX_RATIO_FOR_NYQUIST;
    ((TURB_NYQUIST_CEIL_HZ - top_hz) * TURB_NYQUIST_INV_SPAN_HZ).clamp(0.0, 1.0)
}

/// Evaluates two orthogonal zero-mean slow random-walk trajectories `(walk_tilt, walk_odd_even)`
/// in `[-1.0, 1.0]` from 4 golden-ratio-spaced slow frequencies seeded per note.
#[inline]
#[must_use]
pub(super) fn slow_random_walk_pair(note_age_sec: f32, note_seed: f32) -> (f32, f32) {
    let s1 = fast_sin_norm(note_age_sec * WALK_RATE_1_HZ + note_seed);
    let s2 = fast_sin_norm(note_age_sec * WALK_RATE_2_HZ + note_seed * GOLDEN_CONJ + 0.19);
    let s3 = fast_sin_norm(note_age_sec * WALK_RATE_3_HZ + note_seed * SILVER_SEED + 0.47);
    let s4 = fast_sin_norm(note_age_sec * WALK_RATE_4_HZ + note_seed * BRONZE_SEED + 0.81);
    let walk_tilt = 0.48 * s1 + 0.34 * s2 + 0.18 * s3;
    let walk_odd_even = 0.46 * s2 - 0.36 * s3 + 0.18 * s4;
    (walk_tilt, walk_odd_even)
}

/// Scalar wrap-safe breath / bow-rosin turbulence excitation in `[-1.0, 1.0]`.
#[inline]
#[must_use]
pub(super) fn scalar_turbulence_air(cont_phase: f32, note_age_sec: f32, note_seed: f32) -> f32 {
    let p64 =
        cont_phase - (cont_phase * INV_TURBULENCE_CYCLE_MOD).fast_floor() * TURBULENCE_CYCLE_MOD;
    let age_phase = note_age_sec * TURB_AGE_RATE_HZ + note_seed;
    let mod_sig = TURB_FEEDBACK_DEPTH * fast_sin_norm(p64 * TURB_MOD_RATIO + age_phase);
    let band_a = fast_sin_norm(p64 * TURB_CARRIER_A_RATIO + mod_sig + note_seed);
    let band_b =
        fast_sin_norm(p64 * TURB_CARRIER_B_RATIO - 0.75 * mod_sig + note_seed * GOLDEN_CONJ);
    0.58 * band_a + 0.42 * band_b
}

/// Bandlimited Nyquist rolloff factor in `[0.0, 1.0]` for an individual brass harmonic at `freq_hz`.
#[inline]
#[must_use]
fn horns_harmonic_nyquist_damp(freq_hz: f32) -> f32 {
    ((HORNS_PARTIAL_NYQUIST_CEIL_HZ - freq_hz) * HORNS_PARTIAL_NYQUIST_INV_SPAN_HZ).clamp(0.0, 1.0)
}

/// Evaluated per-subblock physical evolution weights for `PolySynthPatch::Horns` (`#horns`/`#brass`).
#[derive(Clone, Copy)]
pub(super) struct HornsEvolution {
    pub note_seed: f32,
    pub w1: f32,
    pub w2: f32,
    pub w3: f32,
    pub w4: f32,
    pub w5: f32,
    pub w6: f32,
    pub w7: f32,
    pub w8: f32,
    pub w9: f32,
    pub w10: f32,
    pub w11: f32,
    pub w12: f32,
    pub w13: f32,
    pub w14: f32,
    pub breath_air_gain: f32,
}

impl HornsEvolution {
    #[inline]
    #[must_use]
    pub fn evaluate(timbre: f32, f0_hz: f32, note_age_sec: f32) -> Self {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let swell = 1.0 - partial_decay(note_age_sec, HORNS_SWELL_RATE);
        let breath_settle = 0.58 + 0.42 * partial_decay(note_age_sec, HORNS_SETTLE_RATE);
        let bell_bloom = swell
            * (0.42 + 0.58 * partial_decay(note_age_sec, HORNS_BLOOM_DECAY_RATE))
            + 0.32 * partial_decay(note_age_sec, HORNS_INITIAL_FLARE_RATE);
        let vib_rate = HORNS_VIB_BASE_HZ + HORNS_VIB_SEED_SPAN_HZ * note_seed;
        let breath_vib = 1.0 + HORNS_VIB_DEPTH * fast_sin_norm(note_age_sec * vib_rate + note_seed);
        let breath_contour = (0.48 + 0.52 * swell) * breath_settle * breath_vib;
        let tonguing = partial_decay(note_age_sec, HORNS_TONGUE_RATE);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let (walk_tilt, walk_odd_even) = slow_random_walk_pair(note_age_sec, note_seed);
        let cuivre_flare = (bell_bloom + HORNS_CUIVRE_TILT_DEPTH * walk_tilt).clamp(0.12, 1.35);
        let warm_body = 1.0 - 0.14 * walk_tilt;
        let odd_mod = 1.0 + HORNS_ODD_EVEN_DRIFT_DEPTH * walk_odd_even;
        let even_mod = 1.0 - HORNS_ODD_EVEN_DRIFT_DEPTH * walk_odd_even;
        let hd_bc = high_damp * breath_contour;
        let t_clamped = timbre.clamp(0.0, 1.0);
        let cuivre_drive = (HORNS_CUIVRE_BASE + HORNS_CUIVRE_TIMBRE_SQ * t_clamped * t_clamped)
            * (cuivre_flare + HORNS_CUIVRE_TONGUE_BOOST * tonguing)
            * hd_bc;

        let air_env = HORNS_BREATH_ATTACK_GAIN * tonguing
            + (HORNS_BREATH_SUSTAIN_GAIN + HORNS_BREATH_TIMBRE_GAIN * t_clamped)
                * swell
                * (0.75 + 0.25 * walk_tilt);
        let breath_air_gain = air_env.max(0.0) * turbulence_nyquist_damp(f0_hz);

        Self {
            note_seed,
            w1: 0.38 * breath_contour * warm_body,
            w2: 0.34 * breath_contour * warm_body * even_mod,
            w3: (0.26 + 0.20 * t_clamped)
                * (0.50 + 0.50 * cuivre_flare + 0.20 * tonguing)
                * odd_mod
                * hd_bc,
            w4: (0.18 + 0.18 * t_clamped)
                * (0.42 + 0.58 * cuivre_flare + 0.16 * tonguing)
                * even_mod
                * hd_bc,
            w5: (0.12 + 0.14 * t_clamped) * (0.34 + 0.66 * cuivre_flare) * odd_mod * hd_bc,
            w6: (0.07 + 0.10 * t_clamped) * cuivre_flare * even_mod * hd_bc,
            w7: (0.04 + 0.06 * t_clamped)
                * (0.60 * cuivre_flare + 0.40 * tonguing)
                * odd_mod
                * hd_bc,
            w8: HORNS_W8_TAPER * cuivre_drive * even_mod * horns_harmonic_nyquist_damp(8.0 * f0_hz),
            w9: HORNS_W9_TAPER * cuivre_drive * odd_mod * horns_harmonic_nyquist_damp(9.0 * f0_hz),
            w10: HORNS_W10_TAPER
                * cuivre_drive
                * even_mod
                * horns_harmonic_nyquist_damp(10.0 * f0_hz),
            w11: HORNS_W11_TAPER
                * cuivre_drive
                * odd_mod
                * horns_harmonic_nyquist_damp(11.0 * f0_hz),
            w12: HORNS_W12_TAPER
                * cuivre_drive
                * even_mod
                * horns_harmonic_nyquist_damp(12.0 * f0_hz),
            w13: HORNS_W13_TAPER
                * cuivre_drive
                * odd_mod
                * horns_harmonic_nyquist_damp(13.0 * f0_hz),
            w14: HORNS_W14_TAPER
                * cuivre_drive
                * even_mod
                * horns_harmonic_nyquist_damp(14.0 * f0_hz),
            breath_air_gain,
        }
    }
}

/// Evaluated per-subblock physical evolution weights for `PolySynthPatch::Strings` (`#strings`).
#[derive(Clone, Copy)]
pub(super) struct StringsEvolution {
    pub note_seed: f32,
    pub drift_l: f32,
    pub drift_r: f32,
    pub w_fund: f32,
    pub w_body_h2: f32,
    pub w_bridge_h3: f32,
    pub saw_center_gain: f32,
    pub saw_side_gain: f32,
    pub rosin_air_gain: f32,
}

impl StringsEvolution {
    #[inline]
    #[must_use]
    pub fn evaluate(timbre: f32, f0_hz: f32, note_age_sec: f32) -> Self {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let swell = 1.0 - partial_decay(note_age_sec, STRINGS_SWELL_RATE);
        let bow_bite = partial_decay(note_age_sec, STRINGS_BITE_RATE);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_STRINGS);
        let (walk_tilt, walk_odd_even) = slow_random_walk_pair(note_age_sec, note_seed + 0.31);

        let timbre_delta = timbre.clamp(0.0, 1.0) - STRINGS_TIMBRE_PIVOT;
        let bridge_tilt = 1.0 + STRINGS_BRIDGE_TILT_DEPTH * walk_tilt;
        let corpus_warmth = 1.0 - 0.18 * walk_tilt;

        let w_fund = (STRINGS_FUND_BASE + STRINGS_FUND_TIMBRE_SLOPE * timbre_delta) * corpus_warmth;
        let w_body_h2 = STRINGS_BODY_H2_BASE * (1.0 - 0.22 * walk_odd_even) * corpus_warmth;
        let w_bridge_h3 = (STRINGS_BRIDGE_H3_BASE + STRINGS_BRIDGE_H3_TIMBRE * timbre)
            * bridge_tilt
            * (1.0 + 0.24 * walk_odd_even)
            * high_damp;

        let saw_env = (0.44 + 0.56 * swell)
            * high_damp
            * (STRINGS_SAW_BASE + STRINGS_SAW_TIMBRE_SLOPE * timbre_delta).clamp(0.52, 1.42)
            * bridge_tilt;
        let saw_center_gain = 0.31 * saw_env;
        let saw_side_gain = 0.22 * saw_env;

        let drift_l = 0.055 * walk_tilt;
        let drift_r = 0.055 * walk_odd_even;
        let rosin_env = STRINGS_ROSIN_ATTACK_GAIN * bow_bite
            + (STRINGS_ROSIN_SUSTAIN_GAIN + STRINGS_ROSIN_TIMBRE_GAIN * timbre)
                * swell
                * (0.72 + 0.28 * walk_tilt);
        let rosin_air_gain = rosin_env.max(0.0) * turbulence_nyquist_damp(f0_hz);

        Self {
            note_seed,
            drift_l,
            drift_r,
            w_fund,
            w_body_h2,
            w_bridge_h3,
            saw_center_gain,
            saw_side_gain,
            rosin_air_gain,
        }
    }
}

/// Gaussian-like Lorentzian vocal formant resonance `1 / (1 + (log2(f / f_formant) * inv_bw)^2)`.
#[inline]
#[must_use]
fn vocal_formant_gain(partial_hz: f32, formant_hz: f32, inv_bw_oct: f32) -> f32 {
    let oct = (partial_hz.max(20.0) / formant_hz.max(80.0)).fast_log2() * inv_bw_oct;
    1.0 / (1.0 + oct * oct)
}

/// Evaluated per-subblock physical evolution weights for `PolySynthPatch::Pad` (`#choir` / `#pad`).
#[derive(Clone, Copy)]
pub(super) struct PadEvolution {
    pub note_seed: f32,
    pub drift_a: f32,
    pub drift_b: f32,
    pub pwm_duty: f32,
    pub w1: f32,
    pub w2: f32,
    pub w3: f32,
    pub w4: f32,
    pub w5: f32,
    pub saw_gain: f32,
    pub pwm_gain: f32,
    pub breath_air_gain: f32,
}

impl PadEvolution {
    #[inline]
    #[must_use]
    pub fn evaluate(timbre: f32, f0_hz: f32, note_age_sec: f32) -> Self {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE_PAD);
        let swell = 0.62 + 0.38 * (1.0 - partial_decay(note_age_sec, PAD_SWELL_RATE));
        let (walk_vow_a, walk_vow_b) = slow_random_walk_pair(note_age_sec, note_seed);

        let drift_a = 0.08 * fast_sin_norm(note_age_sec * 0.37 + note_seed);
        let drift_b = 0.08 * fast_sin_norm(note_age_sec * 0.53 + note_seed * GOLDEN_CONJ);
        let pwm_duty =
            (0.46 + 0.11 * fast_sin_norm(note_age_sec * 0.43 + note_seed) + 0.08 * timbre)
                .clamp(0.22, 0.78);

        let f1_hz = PAD_F1_CENTER_HZ + PAD_F1_SWEEP_HZ * walk_vow_a;
        let f2_hz = PAD_F2_CENTER_HZ + PAD_F2_SWEEP_HZ * walk_vow_b + 260.0 * timbre;
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let fmt = |k: f32| -> f32 {
            let hz = k * f0_hz;
            let g1 = vocal_formant_gain(hz, f1_hz, PAD_F1_INV_BW_OCT);
            let g2 = vocal_formant_gain(hz, f2_hz, PAD_F2_INV_BW_OCT);
            0.55 + 0.65 * g1.max(0.85 * g2)
        };

        let upper_tilt = 1.0 + 0.22 * walk_vow_b;
        let lower_warmth = 1.0 - 0.12 * walk_vow_b;

        let breath_air_gain = (PAD_BREATH_BASE_GAIN + PAD_BREATH_TIMBRE_GAIN * timbre)
            * swell
            * (0.72 + 0.28 * walk_vow_a)
            * turbulence_nyquist_damp(f0_hz);

        Self {
            note_seed,
            drift_a,
            drift_b,
            pwm_duty,
            w1: 0.38 * PAD_LEVEL_CALIBRATION * fmt(1.0) * lower_warmth,
            w2: 0.20 * PAD_LEVEL_CALIBRATION * fmt(2.0) * lower_warmth,
            w3: (0.09 + 0.06 * timbre) * PAD_LEVEL_CALIBRATION * fmt(3.0) * upper_tilt,
            w4: (0.06 + 0.07 * timbre) * PAD_LEVEL_CALIBRATION * fmt(4.0) * upper_tilt * high_damp,
            w5: (0.04 + 0.06 * timbre) * PAD_LEVEL_CALIBRATION * fmt(5.0) * upper_tilt * high_damp,
            saw_gain: (0.20 + 0.17 * timbre)
                * PAD_LEVEL_CALIBRATION
                * swell
                * (0.90 + 0.20 * walk_vow_b),
            pwm_gain: (0.13 + 0.10 * timbre)
                * PAD_LEVEL_CALIBRATION
                * swell
                * (0.92 - 0.16 * walk_vow_a),
            breath_air_gain: breath_air_gain.max(0.0),
        }
    }
}

/// Time-evolving unison copy weights for `Pad` (`#choir`) and `Strings` (`#strings`).
#[derive(Clone, Copy)]
pub(super) struct EnsembleUnisonWeights {
    pub w_h1: f32,
    pub w_h2: f32,
    pub w_h3: f32,
    pub w_saw: f32,
}

impl EnsembleUnisonWeights {
    #[inline]
    #[must_use]
    pub fn evaluate(timbre: f32, f0_hz: f32, note_age_sec: f32) -> Self {
        let seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE_PAD);
        let swell = 0.72 + 0.28 * (1.0 - partial_decay(note_age_sec, UNISON_EVOLVE_SWELL_RATE));
        let (walk_tilt, walk_odd_even) = slow_random_walk_pair(note_age_sec, seed + 0.23);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_STRINGS);
        Self {
            w_h1: (UNISON_H1_BASE - UNISON_H1_DRIFT * walk_tilt) * UNISON_LEVEL_CALIBRATION,
            w_h2: (UNISON_H2_BASE + UNISON_H2_DRIFT * walk_odd_even) * UNISON_LEVEL_CALIBRATION,
            w_h3: -(UNISON_H3_BASE + UNISON_H3_TIMBRE * timbre)
                * (1.0 + 0.30 * walk_tilt)
                * swell
                * high_damp
                * UNISON_LEVEL_CALIBRATION,
            w_saw: (UNISON_SAW_BASE + UNISON_SAW_TIMBRE * timbre + UNISON_SAW_DRIFT * walk_tilt)
                * swell
                * UNISON_LEVEL_CALIBRATION,
        }
    }
}
