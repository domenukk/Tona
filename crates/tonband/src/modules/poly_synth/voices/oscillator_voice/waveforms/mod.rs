mod ensemble_evolution;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
mod waveforms_simd;

use ensemble_evolution::{
    EnsembleUnisonWeights, HORNS_H8_PHASE, HORNS_H9_PHASE, HORNS_H10_PHASE, HORNS_H11_PHASE,
    HORNS_H12_PHASE, HORNS_H13_PHASE, HORNS_H14_PHASE, HORNS_UPPER_DETUNE_GAIN, HornsEvolution,
    PadEvolution, StringsEvolution, scalar_turbulence_air,
};

use super::{
    GUITAR_R2, GUITAR_R3, GUITAR_R4, GUITAR_R5, GUITAR_R6, GUITAR_R7, OscillatorVoice,
    dyadic_ratio, piano_strings, sax_reed, upright_strings,
};
use crate::{fast_math::FastMathExt, modules::poly_synth::patch::PolySynthPatch};

pub(super) const HIGH_DAMP_PIVOT_HZ: f32 = 220.5;
pub(super) const HIGH_DAMP_MIN_ACOUSTIC: f32 = 0.32;
pub(super) const HIGH_DAMP_MIN_STRINGS: f32 = 0.42;
pub(super) const NOTE_SEED_HZ_SCALE_PAD: f32 = 437.585_45 / 44_100.0;
pub(super) const NOTE_SEED_HZ_SCALE: f32 = 437.58 / 44_100.0;

/// Fourth-order Padé rational approximation of `exp(-age * rate)` for `age >= 0`.
#[inline]
#[must_use]
pub(super) fn partial_decay(note_age_sec: f32, rate: f32) -> f32 {
    let x = (note_age_sec * rate).max(0.0);
    let u = 1.0 / (1.0 + 0.5 * x + 0.12 * x * x);
    u * u
}

#[inline]
#[must_use]
pub(super) fn note_seed_from_f0(f0_hz: f32, scale: f32) -> f32 {
    let raw = f0_hz * scale;
    raw - raw.fast_floor()
}

#[inline]
#[must_use]
pub(super) fn high_damp_from_f0(f0_hz: f32, min_damp: f32) -> f32 {
    (HIGH_DAMP_PIVOT_HZ / f0_hz.max(HIGH_DAMP_PIVOT_HZ)).clamp(min_damp, 1.0)
}

pub(super) const RHODES_BELL_A_RATIO: f32 = dyadic_ratio(18.02);
pub(super) const RHODES_BELL_B_RATIO: f32 = dyadic_ratio(25.40);
pub(super) const RHODES_BELL_A_PHASE_OFFSET: f32 = 0.23;
pub(super) const RHODES_BELL_B_PHASE_OFFSET: f32 = 0.41;
const RHODES_BELL_A_NYQ_CEIL_HZ: f32 = 1_050.0;
const RHODES_BELL_A_NYQ_INV_SPAN: f32 = 1.0 / 450.0;
const RHODES_BELL_B_NYQ_CEIL_HZ: f32 = 800.0;
const RHODES_BELL_B_NYQ_INV_SPAN: f32 = 1.0 / 350.0;
const RHODES_BELL_DECAY_RATE: f32 = 6.5;
const RHODES_BELL_SUSTAIN_D2_WEIGHT: f32 = 0.14;
const RHODES_BELL_CHIME_WEIGHT: f32 = 0.55;
const RHODES_BELL_HIT_WEIGHT: f32 = 0.31;
const RHODES_BELL_A_BASE_GAIN: f32 = 0.11;
const RHODES_BELL_A_TIMBRE_GAIN: f32 = 0.14;
const RHODES_BELL_B_BASE_GAIN: f32 = 0.08;
const RHODES_BELL_B_TIMBRE_GAIN: f32 = 0.11;

/// Computes per-sample scalar amplitudes for the cantilevered electric-piano steel-tine
/// upper bell modes (`18.02 * f0` and `25.40 * f0`), rolling each off smoothly below Nyquist.
#[inline]
#[must_use]
pub(super) fn rhodes_tine_bell_gains(
    timbre: f32,
    f0_hz: f32,
    note_age_sec: f32,
    d2: f32,
    tine_hit: f32,
) -> (f32, f32) {
    let bell_env = RHODES_BELL_SUSTAIN_D2_WEIGHT * d2
        + RHODES_BELL_CHIME_WEIGHT * partial_decay(note_age_sec, RHODES_BELL_DECAY_RATE)
        + RHODES_BELL_HIT_WEIGHT * tine_hit;
    let damp_a = ((RHODES_BELL_A_NYQ_CEIL_HZ - f0_hz) * RHODES_BELL_A_NYQ_INV_SPAN).clamp(0.0, 1.0);
    let damp_b = ((RHODES_BELL_B_NYQ_CEIL_HZ - f0_hz) * RHODES_BELL_B_NYQ_INV_SPAN).clamp(0.0, 1.0);
    let gain_a = (RHODES_BELL_A_BASE_GAIN + RHODES_BELL_A_TIMBRE_GAIN * timbre) * bell_env * damp_a;
    let gain_b = (RHODES_BELL_B_BASE_GAIN + RHODES_BELL_B_TIMBRE_GAIN * timbre) * bell_env * damp_b;
    (gain_a, gain_b)
}

/// Branchless odd-polynomial septic BLEP `sinc^8` top-octave droop compensation constants.
///
/// Synthesizes a smooth `C^2`-continuous odd residual `dR(x) = 2 u (1 - u^2)^3 sum_{k=0..4} c_k u^(2k)`
/// (`u = x / 4` in `(-1, 1)`, `dR(0) = dR(+-4) = 0`) whose derivative sharpens the
/// 8-point septic B-spline passband up to `16 kHz` (`-22.0 dB -> -12.6 dB` vs `1 kHz`) while keeping
/// `C6` (`1,046.5 Hz`) folded aliases below `-61.8 dBc` at both `44.1 kHz` and `48 kHz`.
///
/// Omitted on MCU / `embedded-dsp` targets where downstream `LadderFilter` and `Limiter` run at `1×`
/// base rate without `2×` half-band allpass dispersion, preserving monotonic `0%`-overshoot septic
/// `PolyBLEP` transitions and Cortex-M33 Core 1 FPU headroom.
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const BLEP_DROOP_INV_HALF_SUPPORT: f32 = 1.0 / crate::dsp::blep::BLEP_HALF_SUPPORT;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const BLEP_DROOP_BIPOLAR_SCALE: f32 = 2.0;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const BLEP_DROOP_PULSE_MIN_PW_MULT: f32 = 8.0;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const BLEP_DROOP_DT_LO: f32 = 0.0038;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const BLEP_DROOP_DT_INV_SPAN: f32 = 1.0 / (0.0142 - BLEP_DROOP_DT_LO);
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const BLEP_DROOP_DT_FADEOUT_END: f32 = 0.120;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const BLEP_DROOP_DT_FADEOUT_INV_SPAN: f32 = 1.0 / (BLEP_DROOP_DT_FADEOUT_END - 0.065);
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const BLEP_DROOP_COEFFS_LO: [f32; 5] = [1.535_657, -11.937_461, 31.492_815, -45.297_9, 33.629_814];
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const BLEP_DROOP_COEFFS_HI: [f32; 5] = [1.083_088, -6.023_723, 11.260_858, -12.546_216, 7.626_42];
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const SMOOTHSTEP_THREE: f32 = 3.0;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const SMOOTHSTEP_TWO: f32 = 2.0;

/// Evaluates the 5 pitch-adaptive septic BLEP droop-compensation polynomial coefficients for `dt`.
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
#[inline]
#[must_use]
pub(super) fn septic_blep_droop_coeffs(dt: f32) -> [f32; 5] {
    let t_reg = ((dt - BLEP_DROOP_DT_LO) * BLEP_DROOP_DT_INV_SPAN).clamp(0.0, 1.0);
    let s_reg = t_reg * t_reg * (SMOOTHSTEP_THREE - SMOOTHSTEP_TWO * t_reg);
    let t_hi = ((BLEP_DROOP_DT_FADEOUT_END - dt) * BLEP_DROOP_DT_FADEOUT_INV_SPAN).clamp(0.0, 1.0);
    let s_hi = t_hi * t_hi * (SMOOTHSTEP_THREE - SMOOTHSTEP_TWO * t_hi);
    core::array::from_fn(|k| {
        let lo = BLEP_DROOP_COEFFS_LO[k];
        let hi = BLEP_DROOP_COEFFS_HI[k];
        (lo + (hi - lo) * s_reg) * s_hi
    })
}

#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
#[inline]
#[must_use]
fn eval_septic_droop_residual_at_x(x: f32, c: &[f32; 5]) -> f32 {
    let u = x * BLEP_DROOP_INV_HALF_SUPPORT;
    let u2 = u * u;
    let w = 1.0 - u2;
    let w3 = w * w * w;
    let poly = c[0] + u2 * (c[1] + u2 * (c[2] + u2 * (c[3] + u2 * c[4])));
    BLEP_DROOP_BIPOLAR_SCALE * u * w3 * poly
}

impl OscillatorVoice {
    #[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
    #[inline]
    #[must_use]
    pub(super) fn septic_blep_droop_comp_scalar(phase: f32, dt: f32) -> f32 {
        if dt <= 0.0 || dt > crate::dsp::blep::BLEP_MAX_PHASE_INC {
            return 0.0;
        }
        let inc = dt.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
        let reach = crate::dsp::blep::BLEP_HALF_SUPPORT * inc;
        if phase < reach {
            let c = septic_blep_droop_coeffs(inc);
            eval_septic_droop_residual_at_x(phase / inc, &c)
        } else if phase > 1.0 - reach {
            let c = septic_blep_droop_coeffs(inc);
            eval_septic_droop_residual_at_x((phase - 1.0) / inc, &c)
        } else {
            0.0
        }
    }

    #[inline]
    #[must_use]
    pub(super) fn poly_blep_saw_scalar(phase: f32, dt: f32) -> f32 {
        (2.0 * phase - 1.0) - crate::dsp::oscillator::LiteOscillator::poly_blep(phase, dt)
    }

    #[inline]
    #[must_use]
    pub(super) fn poly_blep_saw_compensated_scalar(phase: f32, dt: f32) -> f32 {
        #[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
        {
            Self::poly_blep_saw_scalar(phase, dt) - Self::septic_blep_droop_comp_scalar(phase, dt)
        }
        #[cfg(any(target_os = "none", feature = "embedded-dsp"))]
        {
            Self::poly_blep_saw_scalar(phase, dt)
        }
    }

    #[inline]
    #[must_use]
    pub(super) fn poly_blep_pulse_scalar(phase: f32, duty: f32, dt: f32) -> f32 {
        const PULSE_DC_SCALE: f32 = 2.0;
        let dt_sq = dt.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
        let shifted = phase + 1.0 - duty;
        let shifted_norm = if shifted >= 1.0 {
            shifted - 1.0
        } else {
            shifted
        };
        let mut v = if phase < duty { 1.0 } else { -1.0 };
        if dt_sq <= crate::dsp::blep::BLEP_MAX_PHASE_INC {
            v += crate::dsp::oscillator::LiteOscillator::poly_blep(phase, dt_sq);
            v -= crate::dsp::oscillator::LiteOscillator::poly_blep(shifted_norm, dt_sq);
            #[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
            if duty.min(1.0 - duty) >= BLEP_DROOP_PULSE_MIN_PW_MULT * dt_sq {
                v += Self::septic_blep_droop_comp_scalar(phase, dt_sq);
                v -= Self::septic_blep_droop_comp_scalar(shifted_norm, dt_sq);
            }
        } else {
            let min_pw = duty.min(1.0 - duty);
            let dt_2pt = dt_sq.min(0.5 * min_pw);
            v += crate::dsp::blep::two_point_bipolar_blep(phase, dt_2pt);
            v -= crate::dsp::blep::two_point_bipolar_blep(shifted_norm, dt_2pt);
        }
        v - (PULSE_DC_SCALE * duty - 1.0)
    }

    #[inline]
    fn pad_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        dt_safe: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let ev = PadEvolution::evaluate(timbre, f0_hz, note_age_sec);
        let h1 = crate::fast_math::fast_sin_norm(phase);
        let h2 =
            crate::fast_math::fast_sin_norm(cont_phase * (2.0 + 1.0 / 2048.0) + ev.note_seed * 0.5);
        let h3 = crate::fast_math::fast_sin_norm(
            cont_phase * (3.0 - 1.0 / 2048.0) + ev.note_seed * 0.75,
        );
        let h4 = crate::fast_math::fast_sin_norm(
            cont_phase * (4.0 + 2.0 / 2048.0) + ev.note_seed * 0.33,
        );
        let h5 = crate::fast_math::fast_sin_norm(
            cont_phase * (5.0 - 2.0 / 2048.0) + ev.note_seed * 0.87,
        );
        let saw_c = Self::poly_blep_saw_scalar(phase, dt_safe);
        let p_l_raw = cont_phase * (1.0 + 3.0 / 2048.0) + ev.note_seed + 0.381_966 + ev.drift_a;
        let saw_l = Self::poly_blep_saw_scalar(p_l_raw - p_l_raw.fast_floor(), dt_safe);
        let p_r_raw =
            cont_phase * (1.0 - 2.0 / 2048.0) + ev.note_seed * 0.618 + 0.618_034 - ev.drift_b;
        let saw_r = Self::poly_blep_saw_scalar(p_r_raw - p_r_raw.fast_floor(), dt_safe);
        let p_pwm_raw = cont_phase * (1.0 + 1.0 / 2048.0) + ev.note_seed * 0.37 + 0.25 + ev.drift_b;
        let pwm =
            Self::poly_blep_pulse_scalar(p_pwm_raw - p_pwm_raw.fast_floor(), ev.pwm_duty, dt_safe);
        let saw_ens = 0.36 * saw_c + 0.32 * saw_l + 0.32 * saw_r;
        let air =
            scalar_turbulence_air(cont_phase, note_age_sec, ev.note_seed) * ev.breath_air_gain;
        let raw = ev.w1 * h1
            + ev.w2 * h2
            + ev.w3 * h3
            + ev.w4 * h4
            + ev.w5 * h5
            + ev.saw_gain * saw_ens
            + ev.pwm_gain * pwm
            + air;
        crate::fast_math::fast_tanh(raw * 1.08) * 0.90
    }

    #[inline]
    fn guitar_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let body_env = 0.12
            + 0.56 * partial_decay(note_age_sec, 1.8)
            + 0.32 * partial_decay(note_age_sec, 8.0);
        let d2 = 0.14
            + 0.52 * partial_decay(note_age_sec, 2.5)
            + 0.34 * partial_decay(note_age_sec, 7.5);
        let d3 = 0.10
            + 0.50 * partial_decay(note_age_sec, 4.0)
            + 0.40 * partial_decay(note_age_sec, 10.5);
        let d4 = 0.06
            + 0.46 * partial_decay(note_age_sec, 6.0)
            + 0.48 * partial_decay(note_age_sec, 14.0);
        let d5 = 0.38 * partial_decay(note_age_sec, 9.5) + 0.62 * partial_decay(note_age_sec, 18.0);
        let d6 = partial_decay(note_age_sec, 14.5);
        let d7 = partial_decay(note_age_sec, 20.0);
        let pick = partial_decay(note_age_sec, 26.0);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let h1 = (crate::fast_math::fast_sin_norm(phase)
            + 0.30
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(1.0011) } + note_seed + 0.31,
                )
            + 0.22
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(0.9990) } + 0.5 * note_seed + 0.67,
                ))
            * body_env;
        let h2 = (crate::fast_math::fast_sin_norm(cont_phase * GUITAR_R2 + 0.12)
            + 0.28
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(2.0018) } + note_seed + 0.44,
                ))
            * d2;
        let h3 = (crate::fast_math::fast_sin_norm(cont_phase * GUITAR_R3 + 0.25)
            + 0.24
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(3.0032) } + 0.5 * note_seed + 0.19,
                ))
            * (d3 + 0.28 * pick)
            * high_damp;
        let h4 = (crate::fast_math::fast_sin_norm(cont_phase * GUITAR_R4 + 0.38)
            + 0.20
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(4.0045) } + note_seed + 0.53,
                ))
            * (d4 + 0.26 * pick)
            * high_damp;
        let h5 = crate::fast_math::fast_sin_norm(cont_phase * GUITAR_R5 + 0.14)
            * (d5 + 0.24 * pick)
            * high_damp;
        let h6 = crate::fast_math::fast_sin_norm(cont_phase * GUITAR_R6 + 0.29)
            * (d6 + 0.22 * pick)
            * high_damp;
        let h7 = crate::fast_math::fast_sin_norm(cont_phase * GUITAR_R7 + 0.17)
            * (d7 + 0.20 * pick)
            * high_damp;
        let h8 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(8.018) } + 0.41)
            * pick
            * high_damp;

        let raw = 0.42 * h1
            + (0.34 + 0.20 * timbre) * h2
            + (0.28 + 0.24 * timbre) * h3
            + (0.22 + 0.22 * timbre) * h4
            + (0.16 + 0.18 * timbre) * h5
            + (0.11 + 0.14 * timbre) * h6
            + (0.08 + 0.10 * timbre) * h7
            + (0.05 + 0.08 * timbre) * h8;
        (crate::fast_math::fast_tanh(raw * 1.18 + 0.05) - 0.05) * 0.90
    }

    #[inline]
    fn rhodes_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let body_env = 0.16
            + 0.54 * partial_decay(note_age_sec, 1.8)
            + 0.30 * partial_decay(note_age_sec, 8.0);
        let d2 = 0.14
            + 0.50 * partial_decay(note_age_sec, 2.4)
            + 0.36 * partial_decay(note_age_sec, 7.0);
        let d3 = 0.08
            + 0.46 * partial_decay(note_age_sec, 4.5)
            + 0.46 * partial_decay(note_age_sec, 11.0);
        let d4 = 0.38 * partial_decay(note_age_sec, 7.0) + 0.62 * partial_decay(note_age_sec, 15.0);
        let d5 = partial_decay(note_age_sec, 12.5);
        let d6 = partial_decay(note_age_sec, 18.0);
        let tine_hit = partial_decay(note_age_sec, 24.0);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let h1 = (crate::fast_math::fast_sin_norm(phase)
            + 0.24
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(1.0011) } + note_seed + 0.42,
                )
            + 0.18
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(0.9990) } + 0.5 * note_seed + 0.73,
                ))
            * body_env;
        let h2 =
            (crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(2.0006) } + 0.12)
                + 0.20
                    * crate::fast_math::fast_sin_norm(
                        cont_phase * const { dyadic_ratio(2.0018) } + note_seed + 0.31,
                    ))
                * d2;
        let h3 =
            crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(3.0014) } + 0.25)
                * (d3 + 0.22 * tine_hit)
                * high_damp;
        let h4 =
            crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(4.0024) } + 0.14)
                * (d4 + 0.20 * tine_hit)
                * high_damp;
        let h5 =
            crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(5.0036) } + 0.31)
                * (d5 + 0.16 * tine_hit)
                * high_damp;
        let h6 =
            crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(6.0048) } + 0.19)
                * (d6 + 0.14 * tine_hit)
                * high_damp;
        let (bell_a_gain, bell_b_gain) =
            rhodes_tine_bell_gains(timbre, f0_hz, note_age_sec, d2, tine_hit);
        let bell_a = crate::fast_math::fast_sin_norm(
            cont_phase * RHODES_BELL_A_RATIO + note_seed + RHODES_BELL_A_PHASE_OFFSET,
        ) * bell_a_gain;
        let bell_b = crate::fast_math::fast_sin_norm(
            cont_phase * RHODES_BELL_B_RATIO + 0.5 * note_seed + RHODES_BELL_B_PHASE_OFFSET,
        ) * bell_b_gain;

        let raw = 0.46 * h1
            + (0.32 + 0.22 * timbre) * h2
            + (0.24 + 0.22 * timbre) * h3
            + (0.16 + 0.18 * timbre) * h4
            + (0.10 + 0.12 * timbre) * h5
            + (0.06 + 0.08 * timbre) * h6
            + bell_a
            + bell_b;
        (crate::fast_math::fast_tanh(raw * 1.18 + 0.06) - 0.06) * 0.90
    }

    #[inline]
    fn vibes_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let body_env = 0.12
            + 0.56 * partial_decay(note_age_sec, 2.6)
            + 0.32 * partial_decay(note_age_sec, 9.5);
        let d_h2 = 0.22
            + 0.48 * partial_decay(note_age_sec, 3.6)
            + 0.30 * partial_decay(note_age_sec, 9.5);
        let d_h3 = 0.14
            + 0.46 * partial_decay(note_age_sec, 6.0)
            + 0.40 * partial_decay(note_age_sec, 13.5);
        let d_h4 = 0.10
            + 0.44 * partial_decay(note_age_sec, 8.5)
            + 0.46 * partial_decay(note_age_sec, 17.0);
        let mallet_hit = partial_decay(note_age_sec, 22.0);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let h1 = (crate::fast_math::fast_sin_norm(phase)
            + 0.22
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(1.0009) } + note_seed + 0.29,
                )
            + 0.16
                * crate::fast_math::fast_sin_norm(
                    cont_phase * const { dyadic_ratio(0.9992) } + 0.5 * note_seed + 0.64,
                ))
            * body_env;
        let h2 =
            crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(2.0004) } + 0.15)
                * d_h2;
        let h3 =
            crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(3.0010) } + 0.28)
                * (d_h3 + 0.24 * mallet_hit)
                * high_damp;
        let h4 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(3.985) } + 0.21)
            * (0.50 * d_h4 + 0.50 * mallet_hit)
            * high_damp;
        let h5 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(5.85) } + 0.34)
            * mallet_hit
            * high_damp;

        let raw = 0.48 * h1
            + (0.32 + 0.18 * timbre) * h2
            + (0.22 + 0.18 * timbre) * h3
            + (0.20 + 0.20 * timbre) * h4
            + (0.10 + 0.14 * timbre) * h5;
        crate::fast_math::fast_tanh(raw * 1.16) * 0.88
    }

    #[inline]
    fn horns_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let ev = HornsEvolution::evaluate(timbre, f0_hz, note_age_sec);
        let p_c = cont_phase;
        let p_l = cont_phase * const { dyadic_ratio(1.0018) } + ev.note_seed + 0.29;
        let p_r = cont_phase * const { dyadic_ratio(0.9983) } + 0.5 * ev.note_seed + 0.63;

        let h1 = crate::fast_math::fast_sin_norm(phase)
            + f32::midpoint(
                crate::fast_math::fast_sin_norm(p_l),
                crate::fast_math::fast_sin_norm(p_r),
            );
        let h2 = crate::fast_math::fast_sin_norm(p_c * 2.0 + 0.12)
            + 0.48
                * (crate::fast_math::fast_sin_norm(p_l * 2.0 + 0.12)
                    + crate::fast_math::fast_sin_norm(p_r * 2.0 + 0.12));
        let h3 = crate::fast_math::fast_sin_norm(p_c * 3.0 + 0.25)
            + 0.44
                * (crate::fast_math::fast_sin_norm(p_l * 3.0 + 0.25)
                    + crate::fast_math::fast_sin_norm(p_r * 3.0 + 0.25));
        let h4 = crate::fast_math::fast_sin_norm(p_c * 4.0 + 0.18)
            + 0.40
                * (crate::fast_math::fast_sin_norm(p_l * 4.0 + 0.18)
                    + crate::fast_math::fast_sin_norm(p_r * 4.0 + 0.18));
        let h5 = crate::fast_math::fast_sin_norm(p_c * 5.0 + 0.31)
            + 0.36 * crate::fast_math::fast_sin_norm(p_l * 5.0 + 0.31)
            + 0.32 * crate::fast_math::fast_sin_norm(p_r * 5.0 + 0.14);
        let h6 = crate::fast_math::fast_sin_norm(p_c * 6.0 + 0.22)
            + 0.32 * crate::fast_math::fast_sin_norm(p_l * 6.0 + 0.22);
        let h7 = crate::fast_math::fast_sin_norm(p_c * 7.0 + 0.11);
        let h8 = crate::fast_math::fast_sin_norm(p_c * 8.0 + HORNS_H8_PHASE)
            + HORNS_UPPER_DETUNE_GAIN * crate::fast_math::fast_sin_norm(p_l * 8.0 + HORNS_H8_PHASE);
        let h9 = crate::fast_math::fast_sin_norm(p_c * 9.0 + HORNS_H9_PHASE)
            + HORNS_UPPER_DETUNE_GAIN * crate::fast_math::fast_sin_norm(p_r * 9.0 + HORNS_H9_PHASE);
        let h10 = crate::fast_math::fast_sin_norm(p_c * 10.0 + HORNS_H10_PHASE);
        let h11 = crate::fast_math::fast_sin_norm(p_c * 11.0 + HORNS_H11_PHASE);
        let h12 = crate::fast_math::fast_sin_norm(p_c * 12.0 + HORNS_H12_PHASE);
        let h13 = crate::fast_math::fast_sin_norm(p_c * 13.0 + HORNS_H13_PHASE);
        let h14 = crate::fast_math::fast_sin_norm(p_c * 14.0 + HORNS_H14_PHASE);
        let air = scalar_turbulence_air(cont_phase, note_age_sec, ev.note_seed + 0.17)
            * ev.breath_air_gain;

        let raw = ev.w1 * h1
            + ev.w2 * h2
            + ev.w3 * h3
            + ev.w4 * h4
            + ev.w5 * h5
            + ev.w6 * h6
            + ev.w7 * h7
            + ev.w8 * h8
            + ev.w9 * h9
            + ev.w10 * h10
            + ev.w11 * h11
            + ev.w12 * h12
            + ev.w13 * h13
            + ev.w14 * h14
            + air;
        (crate::fast_math::fast_tanh(raw * 1.16 + 0.04) - 0.04) * 0.88
    }

    #[inline]
    fn accordion_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let swell = 1.0 - partial_decay(note_age_sec, 18.0);
        let bellows_settle = 0.64 + 0.36 * partial_decay(note_age_sec, 2.4);
        let shimmer_rate = 5.0 + 0.4 * note_seed;
        let bellows_shimmer =
            1.0 + 0.048 * crate::fast_math::fast_sin_norm(note_age_sec * shimmer_rate + note_seed);
        let bellows_contour = (0.50 + 0.50 * swell) * bellows_settle * bellows_shimmer;
        let swell_settle = swell * bellows_settle;
        let chiff = partial_decay(note_age_sec, 30.0);
        let high_damp = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let p1 = cont_phase;
        let p2 = cont_phase * const { dyadic_ratio(1.0023) } + note_seed + 0.37;
        let p3 = cont_phase * const { dyadic_ratio(0.9978) } + 0.5 * note_seed + 0.71;

        let h1 = crate::fast_math::fast_sin_norm(phase)
            + 0.52 * crate::fast_math::fast_sin_norm(p2)
            + 0.46 * crate::fast_math::fast_sin_norm(p3);
        let h2 = crate::fast_math::fast_sin_norm(p1 * 2.0 + 0.12)
            + 0.48 * crate::fast_math::fast_sin_norm(p2 * 2.0 + 0.12)
            + 0.42 * crate::fast_math::fast_sin_norm(p3 * 2.0 + 0.12);
        let h3 = (crate::fast_math::fast_sin_norm(p1 * 3.0 + 0.24)
            + 0.46 * crate::fast_math::fast_sin_norm(p2 * 3.0 + 0.24)
            + 0.40 * crate::fast_math::fast_sin_norm(p3 * 3.0 + 0.24))
            * (0.58 + 0.42 * swell_settle + 0.18 * chiff)
            * high_damp;
        let h4 = (crate::fast_math::fast_sin_norm(p1 * 4.0 + 0.16)
            + 0.40 * crate::fast_math::fast_sin_norm(p2 * 4.0 + 0.16)
            + 0.34 * crate::fast_math::fast_sin_norm(p3 * 4.0 + 0.16))
            * (0.50 + 0.50 * swell_settle + 0.14 * chiff)
            * high_damp;
        let h5 = (crate::fast_math::fast_sin_norm(p1 * 5.0 + 0.29)
            + 0.36 * crate::fast_math::fast_sin_norm(p2 * 5.0 + 0.29)
            + 0.30 * crate::fast_math::fast_sin_norm(p3 * 5.0 + 0.21))
            * (0.42 + 0.58 * swell * partial_decay(note_age_sec, 3.8))
            * high_damp;
        let h6 = (crate::fast_math::fast_sin_norm(p1 * 6.0 + 0.19)
            + 0.32 * crate::fast_math::fast_sin_norm(p2 * 6.0 + 0.19))
            * (0.36 + 0.64 * swell_settle)
            * high_damp;
        let h7 =
            crate::fast_math::fast_sin_norm(p1 * 7.0 + 0.33) * (0.30 + 0.70 * chiff) * high_damp;

        let raw = (0.36 * h1
            + 0.34 * h2
            + (0.28 + 0.22 * timbre) * h3
            + (0.20 + 0.18 * timbre) * h4
            + (0.14 + 0.14 * timbre) * h5
            + (0.09 + 0.10 * timbre) * h6
            + (0.05 + 0.07 * timbre) * h7)
            * bellows_contour;
        (crate::fast_math::fast_tanh(raw * 1.16 + 0.04) - 0.04) * 0.88
    }

    #[inline]
    fn strings_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        dt_safe: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32 {
        let ev = StringsEvolution::evaluate(timbre, f0_hz, note_age_sec);
        let center = Self::poly_blep_saw_scalar(phase, dt_safe);
        let p_l = cont_phase * const { dyadic_ratio(1.0015) } + ev.note_seed + 0.27 + ev.drift_l;
        let p_left = p_l - p_l.fast_floor();
        let left = Self::poly_blep_saw_scalar(p_left, dt_safe);
        let p_r =
            cont_phase * const { dyadic_ratio(0.9989) } + 0.5 * ev.note_seed + 0.61 - ev.drift_r;
        let p_right = p_r - p_r.fast_floor();
        let right = Self::poly_blep_saw_scalar(p_right, dt_safe);
        let fund = crate::fast_math::fast_sin_norm(phase);
        let body_h2 = crate::fast_math::fast_sin_norm(cont_phase * 2.0 + ev.note_seed * 0.5 + 0.14);
        let bridge_h3 =
            crate::fast_math::fast_sin_norm(cont_phase * 3.0 + ev.note_seed * 0.75 + 0.33);
        let rosin = scalar_turbulence_air(cont_phase, note_age_sec, ev.note_seed + 0.41)
            * ev.rosin_air_gain;
        let raw = ev.w_fund * fund
            + ev.w_body_h2 * body_h2
            + ev.w_bridge_h3 * bridge_h3
            + ev.saw_center_gain * center
            + ev.saw_side_gain * (left + right)
            + rosin;
        crate::fast_math::fast_tanh(raw * 1.12) * 0.625
    }

    #[inline]
    fn pluck_scalar(
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        dt_safe: f32,
        note_age_sec: f32,
    ) -> f32 {
        let body_env = 0.36 + 0.64 * partial_decay(note_age_sec, 9.0);
        let d2 = 0.24 + 0.76 * partial_decay(note_age_sec, 4.5);
        let d3 = partial_decay(note_age_sec, 6.5);
        let d4 = partial_decay(note_age_sec, 11.0);
        let d5 = partial_decay(note_age_sec, 17.0);
        let d6 = partial_decay(note_age_sec, 24.0);
        let string_twang = partial_decay(note_age_sec, 26.0) * (0.34 + 0.22 * timbre);
        let comb_offset = 0.14 + 0.08 * timbre;
        let p_comb = phase + comb_offset;
        let p_comb_wrap = p_comb - p_comb.fast_floor();
        let p_det_raw = cont_phase * const { dyadic_ratio(1.0015) } + 0.31;
        let p_det = p_det_raw - p_det_raw.fast_floor();
        let pluck_wave = (Self::poly_blep_saw_scalar(phase, dt_safe)
            - Self::poly_blep_saw_scalar(p_comb_wrap, dt_safe)
            + 0.45 * Self::poly_blep_saw_scalar(p_det, dt_safe))
            * string_twang;
        let strike_env = partial_decay(note_age_sec, 48.0) * (0.14 + 0.18 * timbre);
        let strike_fm = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(7.018) })
            * strike_env;
        let h1 = crate::fast_math::fast_sin_norm(phase) * body_env;
        let h2 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(2.0008) }) * d2;
        let h3 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(3.0024) }) * d3;
        let h4 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(4.005) }) * d4;
        let h5 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(5.010) }) * d5;
        let h6 = crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(6.018) }) * d6;
        0.50 * h1
            + 0.26 * h2
            + 0.14 * h3
            + (0.09 + 0.08 * timbre) * h4
            + (0.05 + 0.06 * timbre) * h5
            + (0.03 + 0.05 * timbre) * h6
            + pluck_wave
            + strike_fm
    }

    #[cfg(test)]
    #[inline]
    pub(super) fn generate_waveform_scalar(
        patch: PolySynthPatch,
        cont_phase: f32,
        timbre: f32,
        dt: f32,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32 {
        let phase = cont_phase - cont_phase.fast_floor();
        Self::generate_waveform_scalar_with_frac(
            patch,
            (cont_phase, phase),
            timbre,
            dt,
            note_age_sec,
            sample_rate,
        )
    }

    #[inline]
    fn sfx_scalar(
        patch: PolySynthPatch,
        (cont_phase, phase): (f32, f32),
        dt_safe: f32,
        note_age_sec: f32,
    ) -> f32 {
        match patch {
            PolySynthPatch::Fire | PolySynthPatch::PlaceFire => {
                let rate = if matches!(patch, PolySynthPatch::PlaceFire) {
                    14.0
                } else {
                    5.5
                };
                let env = partial_decay(note_age_sec, rate);
                let p64 = cont_phase - (cont_phase * (1.0 / 64.0)).fast_floor() * 64.0;
                let crackle = crate::fast_math::fast_sin_norm(
                    p64 * 7.3125
                        + 2.4
                            * crate::fast_math::fast_sin_norm(
                                p64 * 13.703_125 + note_age_sec * 19.0,
                            ),
                );
                let roar = crate::fast_math::fast_sin_norm(p64 * 0.5 + 0.8 * crackle);
                (0.55 * roar + 0.45 * crackle) * (0.35 + 0.65 * env)
            }
            PolySynthPatch::Jump => {
                0.65 * Self::poly_blep_pulse_scalar(phase, 0.5, dt_safe)
                    + 0.35 * crate::fast_math::fast_sin_norm(cont_phase * 2.0)
            }
            PolySynthPatch::PlaceSand => {
                let grain_env = partial_decay(note_age_sec, 18.0);
                let p64 = cont_phase - (cont_phase * (1.0 / 64.0)).fast_floor() * 64.0;
                let grain = crate::fast_math::fast_sin_norm(
                    p64 * 11.171_875 + 3.1 * crate::fast_math::fast_sin_norm(p64 * 23.406_25),
                );
                grain * (0.25 + 0.75 * grain_env)
            }
            PolySynthPatch::PlaceWater => {
                let bubble = crate::fast_math::fast_sin_norm(
                    cont_phase + 0.35 * crate::fast_math::fast_sin_norm(note_age_sec * 28.0),
                );
                bubble * (0.4 + 0.6 * partial_decay(note_age_sec, 7.0))
            }
            PolySynthPatch::PlaceWall => {
                let thud_env = partial_decay(note_age_sec, 22.0);
                let sub = crate::fast_math::fast_sin_norm(cont_phase * 0.5);
                let body =
                    crate::fast_math::fast_sin_norm(cont_phase * const { dyadic_ratio(1.414) })
                        * thud_env;
                crate::fast_math::fast_tanh((0.75 * sub + 0.45 * body) * 1.6)
            }
            PolySynthPatch::Goal => {
                let shimmer = partial_decay(note_age_sec, 2.5);
                let c1 = crate::fast_math::fast_sin_norm(phase);
                let c2 = crate::fast_math::fast_sin_norm(cont_phase * 1.25);
                let c3 = crate::fast_math::fast_sin_norm(cont_phase * 1.5);
                let c4 = crate::fast_math::fast_sin_norm(cont_phase * 2.0) * shimmer;
                (0.35 * c1 + 0.25 * c2 + 0.25 * c3 + 0.25 * c4) * 0.9
            }
            _ => Self::poly_blep_saw_scalar(phase, dt_safe),
        }
    }

    /// Generates a single scalar waveform sample using `(cont_phase, exact_frac_phase)`
    /// and physical-modeling partial time-evolution (`note_age_sec`).
    #[inline]
    pub(super) fn generate_waveform_scalar_with_frac(
        patch: PolySynthPatch,
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        dt: f32,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32 {
        if dt >= crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
            return 0.0;
        }
        let dt_safe = dt.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
        let f0_hz = dt_safe * sample_rate;
        match patch {
            PolySynthPatch::Sine => crate::fast_math::fast_sin_norm(phase),
            PolySynthPatch::Pad => {
                Self::pad_scalar((cont_phase, phase), timbre, dt_safe, f0_hz, note_age_sec)
            }
            PolySynthPatch::Triangle => {
                let dt_tri = dt_safe.min(0.25);
                let mut v = if phase < 0.5 {
                    4.0 * phase - 1.0
                } else {
                    3.0 - 4.0 * phase
                };
                let t_05 = phase - 0.5;
                v +=
                    8.0 * dt_tri * crate::dsp::oscillator::LiteOscillator::poly_blamp(t_05, dt_tri);
                let t_00 = if phase > 0.5 { phase - 1.0 } else { phase };
                v -=
                    8.0 * dt_tri * crate::dsp::oscillator::LiteOscillator::poly_blamp(t_00, dt_tri);
                v
            }
            PolySynthPatch::Pulse => {
                let duty = (0.5 + timbre * 0.4).clamp(0.01, 0.99);
                Self::poly_blep_pulse_scalar(phase, duty, dt_safe)
            }
            PolySynthPatch::Piano => {
                piano_strings::piano_scalar(cont_phase, timbre, dt_safe, note_age_sec, sample_rate)
            }
            PolySynthPatch::Guitar => {
                Self::guitar_scalar((cont_phase, phase), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::TinePiano => {
                Self::rhodes_scalar((cont_phase, phase), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::Vibes => {
                Self::vibes_scalar((cont_phase, phase), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::UprightBass => upright_strings::upright_scalar(
                cont_phase,
                timbre,
                dt_safe,
                note_age_sec,
                sample_rate,
            ),
            PolySynthPatch::Horns => {
                Self::horns_scalar((cont_phase, phase), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::Sax => {
                sax_reed::sax_scalar(cont_phase, timbre, dt_safe, note_age_sec, sample_rate)
            }
            PolySynthPatch::Accordion => {
                Self::accordion_scalar((cont_phase, phase), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::Strings => {
                Self::strings_scalar((cont_phase, phase), timbre, dt_safe, f0_hz, note_age_sec)
            }
            PolySynthPatch::Pluck => {
                Self::pluck_scalar((cont_phase, phase), timbre, dt_safe, note_age_sec)
            }
            PolySynthPatch::Saw | PolySynthPatch::Supersaw => {
                Self::poly_blep_saw_compensated_scalar(phase, dt_safe)
            }
            _ => Self::sfx_scalar(patch, (cont_phase, phase), dt_safe, note_age_sec),
        }
    }

    #[cfg(test)]
    #[inline]
    pub(super) fn generate_unison_scalar(
        waveform: PolySynthPatch,
        cont_phase: f32,
        timbre: f32,
        dt: f32,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32 {
        let phase = cont_phase - cont_phase.fast_floor();
        Self::generate_unison_scalar_with_frac(
            waveform,
            (cont_phase, phase),
            timbre,
            dt,
            note_age_sec,
            sample_rate,
        )
    }

    /// Generates a scalar unison detuned oscillator sample with `PolyBLEP` anti-aliasing.
    #[inline]
    pub(super) fn generate_unison_scalar_with_frac(
        waveform: PolySynthPatch,
        (cont_phase, phase): (f32, f32),
        timbre: f32,
        dt: f32,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32 {
        if dt >= crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
            return 0.0;
        }
        match waveform {
            PolySynthPatch::Pad | PolySynthPatch::Strings => {
                let dt_safe = dt.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
                let f0_hz = dt_safe * sample_rate;
                let uw = EnsembleUnisonWeights::evaluate(timbre, f0_hz, note_age_sec);
                let saw = Self::poly_blep_saw_scalar(phase, dt_safe);
                let h1 = crate::fast_math::fast_sin_norm(phase);
                let h2 = crate::fast_math::fast_sin_norm(cont_phase * 2.0);
                let h3 = crate::fast_math::fast_sin_norm(cont_phase * 3.0);
                uw.w_h1 * h1 + uw.w_h2 * h2 + uw.w_h3 * h3 + uw.w_saw * saw
            }
            _ => Self::generate_waveform_scalar_with_frac(
                waveform,
                (cont_phase, phase),
                timbre,
                dt,
                note_age_sec,
                sample_rate,
            ),
        }
    }
}
