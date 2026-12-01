use wide::f32x8;

use super::{
    super::{
        GUITAR_R2, GUITAR_R3, GUITAR_R4, GUITAR_R5, GUITAR_R6, GUITAR_R7, OscillatorVoice,
        dyadic_ratio, piano_strings, sax_reed, upright_strings,
    },
    BLEP_DROOP_BIPOLAR_SCALE, BLEP_DROOP_INV_HALF_SUPPORT, BLEP_DROOP_PULSE_MIN_PW_MULT,
    HIGH_DAMP_MIN_ACOUSTIC, NOTE_SEED_HZ_SCALE, RHODES_BELL_A_PHASE_OFFSET, RHODES_BELL_A_RATIO,
    RHODES_BELL_B_PHASE_OFFSET, RHODES_BELL_B_RATIO,
    ensemble_evolution::{
        EnsembleUnisonWeights, HORNS_H8_PHASE, HORNS_H9_PHASE, HORNS_H10_PHASE, HORNS_H11_PHASE,
        HORNS_H12_PHASE, HORNS_H13_PHASE, HORNS_H14_PHASE, HORNS_UPPER_DETUNE_GAIN, HornsEvolution,
        INV_TURBULENCE_CYCLE_MOD, PadEvolution, StringsEvolution, TURB_CARRIER_A_RATIO,
        TURB_CARRIER_B_RATIO, TURB_FEEDBACK_DEPTH, TURB_MOD_RATIO, TURBULENCE_CYCLE_MOD,
    },
    high_damp_from_f0, note_seed_from_f0, partial_decay, rhodes_tine_bell_gains,
    septic_blep_droop_coeffs,
};
use crate::{
    fast_math::{fast_floor_f32x8, fast_sin_norm, fast_sin_norm_f32x8, fast_tanh_f32x8},
    modules::poly_synth::patch::PolySynthPatch,
};

impl OscillatorVoice {
    #[inline(always)]
    #[must_use]
    pub(in super::super) fn septic_blep_droop_comp_simd(phases: f32x8, dt: f32x8) -> f32x8 {
        let dt0 = dt.as_array()[0];
        if dt0 <= 0.0 || dt0 > crate::dsp::blep::BLEP_MAX_PHASE_INC {
            return f32x8::ZERO;
        }
        let inc0 = dt0.clamp(
            crate::dsp::blep::BLEP_MIN_PHASE_INC,
            crate::dsp::blep::BLEP_MAX_PHASE_INC,
        );
        let reach = f32x8::splat(crate::dsp::blep::BLEP_HALF_SUPPORT * inc0);
        let one = f32x8::ONE;
        let mask_low = phases.simd_lt(reach);
        let mask_high = phases.simd_gt(one - reach);
        let active = mask_low | mask_high;
        if !active.any() {
            return f32x8::ZERO;
        }
        let c = septic_blep_droop_coeffs(inc0);
        let u = mask_low.select(phases, phases - one)
            * f32x8::splat(BLEP_DROOP_INV_HALF_SUPPORT / inc0);
        let u2 = u * u;
        let w = (one - u2).max(f32x8::ZERO);
        let w3 = w * w * w;
        let p34 = u2.mul_add(f32x8::splat(c[4]), f32x8::splat(c[3]));
        let p2 = u2.mul_add(p34, f32x8::splat(c[2]));
        let p1 = u2.mul_add(p2, f32x8::splat(c[1]));
        let poly = u2.mul_add(p1, f32x8::splat(c[0]));
        let corr = u * w3 * poly * f32x8::splat(BLEP_DROOP_BIPOLAR_SCALE);
        active.select(corr, f32x8::ZERO)
    }

    #[inline(always)]
    #[must_use]
    pub(in super::super) fn poly_blep_saw_simd(phases: f32x8, dt: f32x8) -> f32x8 {
        let dt0 = dt.as_array()[0];
        phases.mul_add(f32x8::splat(2.0), -f32x8::ONE)
            - crate::dsp::blep::bipolar_blep_uniform_dt_vec(phases, dt0)
    }

    #[inline(always)]
    #[must_use]
    pub(in super::super) fn poly_blep_saw_compensated_simd(phases: f32x8, dt: f32x8) -> f32x8 {
        let dt0 = dt.as_array()[0];
        let naive = phases.mul_add(f32x8::splat(2.0), -f32x8::ONE);
        if !dt0.is_finite() || dt0 <= 0.0 || dt0 > crate::dsp::blep::BLEP_MAX_PHASE_INC {
            return naive - crate::dsp::blep::bipolar_blep_uniform_dt_vec(phases, dt0);
        }
        let inc0 = dt0.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
        let reach = f32x8::splat(crate::dsp::blep::BLEP_HALF_SUPPORT * inc0);
        let one = f32x8::ONE;
        let mask_low = phases.simd_lt(reach);
        let mask_high = phases.simd_gt(one - reach);
        if !(mask_low | mask_high).any() {
            return naive;
        }
        naive
            - crate::dsp::blep::bipolar_blep_uniform_dt_vec(phases, dt0)
            - Self::septic_blep_droop_comp_simd(phases, dt)
    }

    #[inline]
    #[must_use]
    pub(in super::super) fn poly_blep_pulse_simd(phases: f32x8, duty: f32, dt: f32x8) -> f32x8 {
        let one = f32x8::ONE;
        let dt_sq = dt.max(f32x8::splat(crate::dsp::blep::BLEP_MIN_PHASE_INC));
        let septic_ok = dt_sq.simd_le(f32x8::splat(crate::dsp::blep::BLEP_MAX_PHASE_INC));
        let mask = phases.simd_lt(f32x8::splat(duty));
        let mut v = mask.select(one, -one);
        let p_shifted = phases + f32x8::splat(1.0 - duty);
        let p_shifted = p_shifted - fast_floor_f32x8(p_shifted);
        if septic_ok.all() {
            v += crate::dsp::oscillator::LiteOscillator::poly_blep_vec(phases, dt_sq);
            v -= crate::dsp::oscillator::LiteOscillator::poly_blep_vec(p_shifted, dt_sq);
            if duty.min(1.0 - duty) >= BLEP_DROOP_PULSE_MIN_PW_MULT * dt_sq.as_array()[0] {
                v += Self::septic_blep_droop_comp_simd(phases, dt_sq);
                v -= Self::septic_blep_droop_comp_simd(p_shifted, dt_sq);
            }
        } else {
            let min_pw = duty.min(1.0 - duty);
            let dt_2pt = dt_sq.min(f32x8::splat(0.5 * min_pw));
            let corr_2pt = crate::dsp::blep::two_point_bipolar_blep_vec(phases, dt_2pt)
                - crate::dsp::blep::two_point_bipolar_blep_vec(p_shifted, dt_2pt);
            if septic_ok.any() {
                let corr_septic =
                    crate::dsp::oscillator::LiteOscillator::poly_blep_vec(phases, dt_sq)
                        - crate::dsp::oscillator::LiteOscillator::poly_blep_vec(p_shifted, dt_sq);
                v += septic_ok.select(corr_septic, corr_2pt);
            } else {
                v += corr_2pt;
            }
        }
        v - f32x8::splat(2.0 * duty - 1.0)
    }

    #[inline]
    #[must_use]
    fn simd_turbulence_air(p: f32x8, note_age_sec: f32, note_seed: f32) -> f32x8 {
        const TURB_AGE_RATE_HZ: f32 = 17.3;
        const GOLDEN_CONJ: f32 = 0.618_034;
        let p64 = p - fast_floor_f32x8(p * f32x8::splat(INV_TURBULENCE_CYCLE_MOD))
            * f32x8::splat(TURBULENCE_CYCLE_MOD);
        let age_phase = f32x8::splat(note_age_sec * TURB_AGE_RATE_HZ + note_seed);
        let mod_sig = fast_sin_norm_f32x8(p64 * f32x8::splat(TURB_MOD_RATIO) + age_phase)
            * f32x8::splat(TURB_FEEDBACK_DEPTH);
        let band_a = fast_sin_norm_f32x8(
            p64 * f32x8::splat(TURB_CARRIER_A_RATIO) + mod_sig + f32x8::splat(note_seed),
        );
        let band_b = fast_sin_norm_f32x8(
            p64 * f32x8::splat(TURB_CARRIER_B_RATIO) - mod_sig * f32x8::splat(0.75)
                + f32x8::splat(note_seed * GOLDEN_CONJ),
        );
        band_a * f32x8::splat(0.58) + band_b * f32x8::splat(0.42)
    }

    #[inline]
    fn pad_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        dt_safe: f32x8,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
        let ev = PadEvolution::evaluate(timbre, f0_hz, note_age_sec);
        let h1 = fast_sin_norm_f32x8(phases);
        let h2 = fast_sin_norm_f32x8(
            p * f32x8::splat(2.0 + 1.0 / 2048.0) + f32x8::splat(ev.note_seed * 0.5),
        );
        let h3 = fast_sin_norm_f32x8(
            p * f32x8::splat(3.0 - 1.0 / 2048.0) + f32x8::splat(ev.note_seed * 0.75),
        );
        let h4 = fast_sin_norm_f32x8(
            p * f32x8::splat(4.0 + 2.0 / 2048.0) + f32x8::splat(ev.note_seed * 0.33),
        );
        let h5 = fast_sin_norm_f32x8(
            p * f32x8::splat(5.0 - 2.0 / 2048.0) + f32x8::splat(ev.note_seed * 0.87),
        );
        let saw_c = Self::poly_blep_saw_simd(phases, dt_safe);
        let p_l_raw = p * f32x8::splat(1.0 + 3.0 / 2048.0)
            + f32x8::splat(ev.note_seed + 0.381_966 + ev.drift_a);
        let saw_l = Self::poly_blep_saw_simd(p_l_raw - fast_floor_f32x8(p_l_raw), dt_safe);
        let p_r_raw = p * f32x8::splat(1.0 - 2.0 / 2048.0)
            + f32x8::splat(ev.note_seed * 0.618 + 0.618_034 - ev.drift_b);
        let saw_r = Self::poly_blep_saw_simd(p_r_raw - fast_floor_f32x8(p_r_raw), dt_safe);
        let p_pwm_raw = p * f32x8::splat(1.0 + 1.0 / 2048.0)
            + f32x8::splat(ev.note_seed * 0.37 + 0.25 + ev.drift_b);
        let pwm = Self::poly_blep_pulse_simd(
            p_pwm_raw - fast_floor_f32x8(p_pwm_raw),
            ev.pwm_duty,
            dt_safe,
        );
        let saw_ens = saw_c * f32x8::splat(0.36) + (saw_l + saw_r) * f32x8::splat(0.32);
        let air = Self::simd_turbulence_air(p, note_age_sec, ev.note_seed)
            * f32x8::splat(ev.breath_air_gain);
        let raw = h1 * f32x8::splat(ev.w1)
            + h2 * f32x8::splat(ev.w2)
            + h3 * f32x8::splat(ev.w3)
            + h4 * f32x8::splat(ev.w4)
            + h5 * f32x8::splat(ev.w5)
            + saw_ens * f32x8::splat(ev.saw_gain)
            + pwm * f32x8::splat(ev.pwm_gain)
            + air;
        fast_tanh_f32x8(raw * f32x8::splat(1.08)) * f32x8::splat(0.90)
    }

    #[inline]
    fn guitar_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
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
        let high_damp_s = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let h1 = (fast_sin_norm_f32x8(phases)
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(1.0011) }) + f32x8::splat(note_seed + 0.31),
            ) * f32x8::splat(0.30)
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(0.9990) })
                    + f32x8::splat(0.5 * note_seed + 0.67),
            ) * f32x8::splat(0.22))
            * f32x8::splat(body_env);
        let h2 = fast_sin_norm_f32x8(p * f32x8::splat(GUITAR_R2) + f32x8::splat(0.12))
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(2.0018) }) + f32x8::splat(note_seed + 0.44),
            ) * f32x8::splat(0.28);
        let h3 = fast_sin_norm_f32x8(p * f32x8::splat(GUITAR_R3) + f32x8::splat(0.25))
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(3.0032) })
                    + f32x8::splat(0.5 * note_seed + 0.19),
            ) * f32x8::splat(0.24);
        let h4 = fast_sin_norm_f32x8(p * f32x8::splat(GUITAR_R4) + f32x8::splat(0.38))
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(4.0045) }) + f32x8::splat(note_seed + 0.53),
            ) * f32x8::splat(0.20);
        let h5 = fast_sin_norm_f32x8(p * f32x8::splat(GUITAR_R5) + f32x8::splat(0.14));
        let h6 = fast_sin_norm_f32x8(p * f32x8::splat(GUITAR_R6) + f32x8::splat(0.29));
        let h7 = fast_sin_norm_f32x8(p * f32x8::splat(GUITAR_R7) + f32x8::splat(0.17));
        let h8 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(8.018) }) + f32x8::splat(0.41),
        );

        let raw = h1 * f32x8::splat(0.42)
            + h2 * f32x8::splat((0.34 + 0.20 * timbre) * d2)
            + h3 * f32x8::splat((0.28 + 0.24 * timbre) * (d3 + 0.28 * pick) * high_damp_s)
            + h4 * f32x8::splat((0.22 + 0.22 * timbre) * (d4 + 0.26 * pick) * high_damp_s)
            + h5 * f32x8::splat((0.16 + 0.18 * timbre) * (d5 + 0.24 * pick) * high_damp_s)
            + h6 * f32x8::splat((0.11 + 0.14 * timbre) * (d6 + 0.22 * pick) * high_damp_s)
            + h7 * f32x8::splat((0.08 + 0.10 * timbre) * (d7 + 0.20 * pick) * high_damp_s)
            + h8 * f32x8::splat((0.05 + 0.08 * timbre) * pick * high_damp_s);
        (fast_tanh_f32x8(raw * f32x8::splat(1.18) + f32x8::splat(0.05)) - f32x8::splat(0.05))
            * f32x8::splat(0.90)
    }

    #[inline]
    fn rhodes_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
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
        let high_damp_s = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let h1 = (fast_sin_norm_f32x8(phases)
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(1.0011) }) + f32x8::splat(note_seed + 0.42),
            ) * f32x8::splat(0.24)
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(0.9990) })
                    + f32x8::splat(0.5 * note_seed + 0.73),
            ) * f32x8::splat(0.18))
            * f32x8::splat(body_env);
        let h2 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(2.0006) }) + f32x8::splat(0.12),
        ) + fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(2.0018) }) + f32x8::splat(note_seed + 0.31),
        ) * f32x8::splat(0.20);
        let h3 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(3.0014) }) + f32x8::splat(0.25),
        );
        let h4 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(4.0024) }) + f32x8::splat(0.14),
        );
        let h5 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(5.0036) }) + f32x8::splat(0.31),
        );
        let h6 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(6.0048) }) + f32x8::splat(0.19),
        );
        let (bell_a_gain, bell_b_gain) =
            rhodes_tine_bell_gains(timbre, f0_hz, note_age_sec, d2, tine_hit);
        let bell_a = fast_sin_norm_f32x8(
            p * f32x8::splat(RHODES_BELL_A_RATIO)
                + f32x8::splat(note_seed + RHODES_BELL_A_PHASE_OFFSET),
        );
        let bell_b = fast_sin_norm_f32x8(
            p * f32x8::splat(RHODES_BELL_B_RATIO)
                + f32x8::splat(0.5 * note_seed + RHODES_BELL_B_PHASE_OFFSET),
        );

        let raw = h1 * f32x8::splat(0.46)
            + h2 * f32x8::splat((0.32 + 0.22 * timbre) * d2)
            + h3 * f32x8::splat((0.24 + 0.22 * timbre) * (d3 + 0.22 * tine_hit) * high_damp_s)
            + h4 * f32x8::splat((0.16 + 0.18 * timbre) * (d4 + 0.20 * tine_hit) * high_damp_s)
            + h5 * f32x8::splat((0.10 + 0.12 * timbre) * (d5 + 0.16 * tine_hit) * high_damp_s)
            + h6 * f32x8::splat((0.06 + 0.08 * timbre) * (d6 + 0.14 * tine_hit) * high_damp_s)
            + bell_a * f32x8::splat(bell_a_gain)
            + bell_b * f32x8::splat(bell_b_gain);
        (fast_tanh_f32x8(raw * f32x8::splat(1.18) + f32x8::splat(0.06)) - f32x8::splat(0.06))
            * f32x8::splat(0.90)
    }

    #[inline]
    fn vibes_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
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
        let high_damp_s = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let h1 = (fast_sin_norm_f32x8(phases)
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(1.0009) }) + f32x8::splat(note_seed + 0.29),
            ) * f32x8::splat(0.22)
            + fast_sin_norm_f32x8(
                p * f32x8::splat(const { dyadic_ratio(0.9992) })
                    + f32x8::splat(0.5 * note_seed + 0.64),
            ) * f32x8::splat(0.16))
            * f32x8::splat(body_env);
        let h2 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(2.0004) }) + f32x8::splat(0.15),
        );
        let h3 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(3.0010) }) + f32x8::splat(0.28),
        );
        let h4 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(3.985) }) + f32x8::splat(0.21),
        );
        let h5 = fast_sin_norm_f32x8(
            p * f32x8::splat(const { dyadic_ratio(5.85) }) + f32x8::splat(0.34),
        );

        let raw = h1 * f32x8::splat(0.48)
            + h2 * f32x8::splat((0.32 + 0.18 * timbre) * d_h2)
            + h3 * f32x8::splat((0.22 + 0.18 * timbre) * (d_h3 + 0.24 * mallet_hit) * high_damp_s)
            + h4 * f32x8::splat(
                (0.20 + 0.20 * timbre) * (0.50 * d_h4 + 0.50 * mallet_hit) * high_damp_s,
            )
            + h5 * f32x8::splat((0.10 + 0.14 * timbre) * mallet_hit * high_damp_s);
        fast_tanh_f32x8(raw * f32x8::splat(1.16)) * f32x8::splat(0.88)
    }

    #[inline]
    fn horns_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
        let ev = HornsEvolution::evaluate(timbre, f0_hz, note_age_sec);
        let p_l =
            p * f32x8::splat(const { dyadic_ratio(1.0018) }) + f32x8::splat(ev.note_seed + 0.29);
        let p_r = p * f32x8::splat(const { dyadic_ratio(0.9983) })
            + f32x8::splat(0.5 * ev.note_seed + 0.63);

        let h1 = fast_sin_norm_f32x8(phases)
            + (fast_sin_norm_f32x8(p_l) + fast_sin_norm_f32x8(p_r)) * f32x8::splat(0.50);
        let h2 = fast_sin_norm_f32x8(p * f32x8::splat(2.0) + f32x8::splat(0.12))
            + (fast_sin_norm_f32x8(p_l * f32x8::splat(2.0) + f32x8::splat(0.12))
                + fast_sin_norm_f32x8(p_r * f32x8::splat(2.0) + f32x8::splat(0.12)))
                * f32x8::splat(0.48);
        let h3 = fast_sin_norm_f32x8(p * f32x8::splat(3.0) + f32x8::splat(0.25))
            + (fast_sin_norm_f32x8(p_l * f32x8::splat(3.0) + f32x8::splat(0.25))
                + fast_sin_norm_f32x8(p_r * f32x8::splat(3.0) + f32x8::splat(0.25)))
                * f32x8::splat(0.44);
        let h4 = fast_sin_norm_f32x8(p * f32x8::splat(4.0) + f32x8::splat(0.18))
            + (fast_sin_norm_f32x8(p_l * f32x8::splat(4.0) + f32x8::splat(0.18))
                + fast_sin_norm_f32x8(p_r * f32x8::splat(4.0) + f32x8::splat(0.18)))
                * f32x8::splat(0.40);
        let h5 = fast_sin_norm_f32x8(p * f32x8::splat(5.0) + f32x8::splat(0.31))
            + fast_sin_norm_f32x8(p_l * f32x8::splat(5.0) + f32x8::splat(0.31))
                * f32x8::splat(0.36)
            + fast_sin_norm_f32x8(p_r * f32x8::splat(5.0) + f32x8::splat(0.14))
                * f32x8::splat(0.32);
        let h6 = fast_sin_norm_f32x8(p * f32x8::splat(6.0) + f32x8::splat(0.22))
            + fast_sin_norm_f32x8(p_l * f32x8::splat(6.0) + f32x8::splat(0.22))
                * f32x8::splat(0.32);
        let h7 = fast_sin_norm_f32x8(p * f32x8::splat(7.0) + f32x8::splat(0.11));
        let h8 = fast_sin_norm_f32x8(p * f32x8::splat(8.0) + f32x8::splat(HORNS_H8_PHASE))
            + fast_sin_norm_f32x8(p_l * f32x8::splat(8.0) + f32x8::splat(HORNS_H8_PHASE))
                * f32x8::splat(HORNS_UPPER_DETUNE_GAIN);
        let h9 = fast_sin_norm_f32x8(p * f32x8::splat(9.0) + f32x8::splat(HORNS_H9_PHASE))
            + fast_sin_norm_f32x8(p_r * f32x8::splat(9.0) + f32x8::splat(HORNS_H9_PHASE))
                * f32x8::splat(HORNS_UPPER_DETUNE_GAIN);
        let h10 = fast_sin_norm_f32x8(p * f32x8::splat(10.0) + f32x8::splat(HORNS_H10_PHASE));
        let h11 = fast_sin_norm_f32x8(p * f32x8::splat(11.0) + f32x8::splat(HORNS_H11_PHASE));
        let h12 = fast_sin_norm_f32x8(p * f32x8::splat(12.0) + f32x8::splat(HORNS_H12_PHASE));
        let h13 = fast_sin_norm_f32x8(p * f32x8::splat(13.0) + f32x8::splat(HORNS_H13_PHASE));
        let h14 = fast_sin_norm_f32x8(p * f32x8::splat(14.0) + f32x8::splat(HORNS_H14_PHASE));
        let air = Self::simd_turbulence_air(p, note_age_sec, ev.note_seed + 0.17)
            * f32x8::splat(ev.breath_air_gain);

        let raw = h1 * f32x8::splat(ev.w1)
            + h2 * f32x8::splat(ev.w2)
            + h3 * f32x8::splat(ev.w3)
            + h4 * f32x8::splat(ev.w4)
            + h5 * f32x8::splat(ev.w5)
            + h6 * f32x8::splat(ev.w6)
            + h7 * f32x8::splat(ev.w7)
            + h8 * f32x8::splat(ev.w8)
            + h9 * f32x8::splat(ev.w9)
            + h10 * f32x8::splat(ev.w10)
            + h11 * f32x8::splat(ev.w11)
            + h12 * f32x8::splat(ev.w12)
            + h13 * f32x8::splat(ev.w13)
            + h14 * f32x8::splat(ev.w14)
            + air;
        (fast_tanh_f32x8(raw * f32x8::splat(1.16) + f32x8::splat(0.04)) - f32x8::splat(0.04))
            * f32x8::splat(0.88)
    }

    #[inline]
    fn accordion_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
        let note_seed = note_seed_from_f0(f0_hz, NOTE_SEED_HZ_SCALE);
        let swell = 1.0 - partial_decay(note_age_sec, 18.0);
        let bellows_settle = 0.64 + 0.36 * partial_decay(note_age_sec, 2.4);
        let shimmer_rate = 5.0 + 0.4 * note_seed;
        let bellows_shimmer = 1.0 + 0.048 * fast_sin_norm(note_age_sec * shimmer_rate + note_seed);
        let bellows_contour = (0.50 + 0.50 * swell) * bellows_settle * bellows_shimmer;
        let swell_settle = swell * bellows_settle;
        let chiff = partial_decay(note_age_sec, 30.0);
        let high_damp_s = high_damp_from_f0(f0_hz, HIGH_DAMP_MIN_ACOUSTIC);

        let p2 = p * f32x8::splat(const { dyadic_ratio(1.0023) }) + f32x8::splat(note_seed + 0.37);
        let p3 =
            p * f32x8::splat(const { dyadic_ratio(0.9978) }) + f32x8::splat(0.5 * note_seed + 0.71);

        let h1 = fast_sin_norm_f32x8(phases)
            + fast_sin_norm_f32x8(p2) * f32x8::splat(0.52)
            + fast_sin_norm_f32x8(p3) * f32x8::splat(0.46);
        let h2 = fast_sin_norm_f32x8(p * f32x8::splat(2.0) + f32x8::splat(0.12))
            + fast_sin_norm_f32x8(p2 * f32x8::splat(2.0) + f32x8::splat(0.12)) * f32x8::splat(0.48)
            + fast_sin_norm_f32x8(p3 * f32x8::splat(2.0) + f32x8::splat(0.12)) * f32x8::splat(0.42);
        let h3 = fast_sin_norm_f32x8(p * f32x8::splat(3.0) + f32x8::splat(0.24))
            + fast_sin_norm_f32x8(p2 * f32x8::splat(3.0) + f32x8::splat(0.24)) * f32x8::splat(0.46)
            + fast_sin_norm_f32x8(p3 * f32x8::splat(3.0) + f32x8::splat(0.24)) * f32x8::splat(0.40);
        let h4 = fast_sin_norm_f32x8(p * f32x8::splat(4.0) + f32x8::splat(0.16))
            + fast_sin_norm_f32x8(p2 * f32x8::splat(4.0) + f32x8::splat(0.16)) * f32x8::splat(0.40)
            + fast_sin_norm_f32x8(p3 * f32x8::splat(4.0) + f32x8::splat(0.16)) * f32x8::splat(0.34);
        let h5 = fast_sin_norm_f32x8(p * f32x8::splat(5.0) + f32x8::splat(0.29))
            + fast_sin_norm_f32x8(p2 * f32x8::splat(5.0) + f32x8::splat(0.29)) * f32x8::splat(0.36)
            + fast_sin_norm_f32x8(p3 * f32x8::splat(5.0) + f32x8::splat(0.21)) * f32x8::splat(0.30);
        let h6 = fast_sin_norm_f32x8(p * f32x8::splat(6.0) + f32x8::splat(0.19))
            + fast_sin_norm_f32x8(p2 * f32x8::splat(6.0) + f32x8::splat(0.19)) * f32x8::splat(0.32);
        let h7 = fast_sin_norm_f32x8(p * f32x8::splat(7.0) + f32x8::splat(0.33));

        let hd_bc = high_damp_s * bellows_contour;
        let d5_reed = 0.42 + 0.58 * swell * partial_decay(note_age_sec, 3.8);
        let raw = h1 * f32x8::splat(0.36 * bellows_contour)
            + h2 * f32x8::splat(0.34 * bellows_contour)
            + h3 * f32x8::splat(
                (0.28 + 0.22 * timbre) * (0.58 + 0.42 * swell_settle + 0.18 * chiff) * hd_bc,
            )
            + h4 * f32x8::splat(
                (0.20 + 0.18 * timbre) * (0.50 + 0.50 * swell_settle + 0.14 * chiff) * hd_bc,
            )
            + h5 * f32x8::splat((0.14 + 0.14 * timbre) * d5_reed * hd_bc)
            + h6 * f32x8::splat((0.09 + 0.10 * timbre) * (0.36 + 0.64 * swell_settle) * hd_bc)
            + h7 * f32x8::splat((0.05 + 0.07 * timbre) * (0.30 + 0.70 * chiff) * hd_bc);
        (fast_tanh_f32x8(raw * f32x8::splat(1.16) + f32x8::splat(0.04)) - f32x8::splat(0.04))
            * f32x8::splat(0.88)
    }

    #[inline]
    fn strings_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        dt_safe: f32x8,
        f0_hz: f32,
        note_age_sec: f32,
    ) -> f32x8 {
        let ev = StringsEvolution::evaluate(timbre, f0_hz, note_age_sec);
        let center = Self::poly_blep_saw_simd(phases, dt_safe);
        let p_l = p * f32x8::splat(const { dyadic_ratio(1.0015) })
            + f32x8::splat(ev.note_seed + 0.27 + ev.drift_l);
        let p_left = p_l - fast_floor_f32x8(p_l);
        let left = Self::poly_blep_saw_simd(p_left, dt_safe);
        let p_r = p * f32x8::splat(const { dyadic_ratio(0.9989) })
            + f32x8::splat(0.5 * ev.note_seed + 0.61 - ev.drift_r);
        let p_right = p_r - fast_floor_f32x8(p_r);
        let right = Self::poly_blep_saw_simd(p_right, dt_safe);
        let fund = fast_sin_norm_f32x8(phases);
        let body_h2 =
            fast_sin_norm_f32x8(p * f32x8::splat(2.0) + f32x8::splat(ev.note_seed * 0.5 + 0.14));
        let bridge_h3 =
            fast_sin_norm_f32x8(p * f32x8::splat(3.0) + f32x8::splat(ev.note_seed * 0.75 + 0.33));
        let rosin = Self::simd_turbulence_air(p, note_age_sec, ev.note_seed + 0.41)
            * f32x8::splat(ev.rosin_air_gain);
        let raw = fund * f32x8::splat(ev.w_fund)
            + body_h2 * f32x8::splat(ev.w_body_h2)
            + bridge_h3 * f32x8::splat(ev.w_bridge_h3)
            + center * f32x8::splat(ev.saw_center_gain)
            + (left + right) * f32x8::splat(ev.saw_side_gain)
            + rosin;
        fast_tanh_f32x8(raw * f32x8::splat(1.12)) * f32x8::splat(0.625)
    }

    #[inline]
    fn pluck_simd(
        (p, phases): (f32x8, f32x8),
        timbre: f32,
        dt_safe: f32x8,
        note_age_sec: f32,
    ) -> f32x8 {
        let body_env = 0.36 + 0.64 * partial_decay(note_age_sec, 9.0);
        let d2 = 0.24 + 0.76 * partial_decay(note_age_sec, 4.5);
        let d3 = partial_decay(note_age_sec, 6.5);
        let d4 = partial_decay(note_age_sec, 11.0);
        let d5 = partial_decay(note_age_sec, 17.0);
        let d6 = partial_decay(note_age_sec, 24.0);
        let string_twang = partial_decay(note_age_sec, 26.0) * (0.34 + 0.22 * timbre);
        let p_comb = phases + f32x8::splat(0.14 + 0.08 * timbre);
        let p_comb_wrap = p_comb - fast_floor_f32x8(p_comb);
        let p_det_raw = p * f32x8::splat(const { dyadic_ratio(1.0015) }) + f32x8::splat(0.31);
        let p_det = p_det_raw - fast_floor_f32x8(p_det_raw);
        let pluck_wave = (Self::poly_blep_saw_simd(phases, dt_safe)
            - Self::poly_blep_saw_simd(p_comb_wrap, dt_safe)
            + Self::poly_blep_saw_simd(p_det, dt_safe) * f32x8::splat(0.45))
            * f32x8::splat(string_twang);
        let strike_env = partial_decay(note_age_sec, 48.0) * (0.14 + 0.18 * timbre);
        let strike_fm = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(7.018) }))
            * f32x8::splat(strike_env);
        let h1 = fast_sin_norm_f32x8(phases) * f32x8::splat(body_env);
        let h2 = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(2.0008) }));
        let h3 = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(3.0024) }));
        let h4 = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(4.005) }));
        let h5 = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(5.010) }));
        let h6 = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(6.018) }));
        h1 * f32x8::splat(0.50)
            + h2 * f32x8::splat(0.26 * d2)
            + h3 * f32x8::splat(0.14 * d3)
            + h4 * f32x8::splat((0.09 + 0.08 * timbre) * d4)
            + h5 * f32x8::splat((0.05 + 0.06 * timbre) * d5)
            + h6 * f32x8::splat((0.03 + 0.05 * timbre) * d6)
            + pluck_wave
            + strike_fm
    }

    #[cfg(test)]
    pub(in super::super) fn generate_waveform_simd(
        patch: PolySynthPatch,
        cont_phases: &f32x8,
        timbre: f32,
        dt: f32x8,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32x8 {
        let p = *cont_phases;
        let phases = p - fast_floor_f32x8(p);
        Self::generate_waveform_simd_with_frac(
            patch,
            (&p, &phases),
            timbre,
            dt,
            note_age_sec,
            sample_rate,
        )
    }

    #[inline]
    fn sfx_simd(
        patch: PolySynthPatch,
        (p, phases): (f32x8, f32x8),
        dt_safe: f32x8,
        note_age_sec: f32,
    ) -> f32x8 {
        match patch {
            PolySynthPatch::Fire | PolySynthPatch::PlaceFire => {
                let rate = if matches!(patch, PolySynthPatch::PlaceFire) {
                    14.0
                } else {
                    5.5
                };
                let env = partial_decay(note_age_sec, rate);
                let p64 = p - fast_floor_f32x8(p * f32x8::splat(1.0 / 64.0)) * f32x8::splat(64.0);
                let mod_sig = fast_sin_norm_f32x8(
                    p64 * f32x8::splat(13.703_125) + f32x8::splat(note_age_sec * 19.0),
                ) * f32x8::splat(2.4);
                let crackle = fast_sin_norm_f32x8(p64 * f32x8::splat(7.3125) + mod_sig);
                let roar =
                    fast_sin_norm_f32x8(p64 * f32x8::splat(0.5) + crackle * f32x8::splat(0.8));
                (roar * f32x8::splat(0.55) + crackle * f32x8::splat(0.45))
                    * f32x8::splat(0.35 + 0.65 * env)
            }
            PolySynthPatch::Jump => {
                Self::poly_blep_pulse_simd(phases, 0.5, dt_safe) * f32x8::splat(0.65)
                    + fast_sin_norm_f32x8(p * f32x8::splat(2.0)) * f32x8::splat(0.35)
            }
            PolySynthPatch::PlaceSand => {
                let grain_env = partial_decay(note_age_sec, 18.0);
                let p64 = p - fast_floor_f32x8(p * f32x8::splat(1.0 / 64.0)) * f32x8::splat(64.0);
                let mod_sig =
                    fast_sin_norm_f32x8(p64 * f32x8::splat(23.406_25)) * f32x8::splat(3.1);
                let grain = fast_sin_norm_f32x8(p64 * f32x8::splat(11.171_875) + mod_sig);
                grain * f32x8::splat(0.25 + 0.75 * grain_env)
            }
            PolySynthPatch::PlaceWater => {
                let vib = 0.35 * fast_sin_norm(note_age_sec * 28.0);
                let bubble = fast_sin_norm_f32x8(p + f32x8::splat(vib));
                bubble * f32x8::splat(0.4 + 0.6 * partial_decay(note_age_sec, 7.0))
            }
            PolySynthPatch::PlaceWall => {
                let thud_env = partial_decay(note_age_sec, 22.0);
                let sub = fast_sin_norm_f32x8(p * f32x8::splat(0.5));
                let body = fast_sin_norm_f32x8(p * f32x8::splat(const { dyadic_ratio(1.414) }))
                    * f32x8::splat(thud_env);
                fast_tanh_f32x8(
                    (sub * f32x8::splat(0.75) + body * f32x8::splat(0.45)) * f32x8::splat(1.6),
                )
            }
            PolySynthPatch::Goal => {
                let shimmer = partial_decay(note_age_sec, 2.5);
                let c1 = fast_sin_norm_f32x8(phases);
                let c2 = fast_sin_norm_f32x8(p * f32x8::splat(1.25));
                let c3 = fast_sin_norm_f32x8(p * f32x8::splat(1.5));
                let c4 = fast_sin_norm_f32x8(p * f32x8::splat(2.0)) * f32x8::splat(shimmer);
                (c1 * f32x8::splat(0.35) + (c2 + c3 + c4) * f32x8::splat(0.25)) * f32x8::splat(0.9)
            }
            _ => Self::poly_blep_saw_simd(phases, dt_safe),
        }
    }

    /// Generates a SIMD (8-wide) waveform vector using `(cont_phases, exact_frac_phases)`.
    pub(in super::super) fn generate_waveform_simd_with_frac(
        patch: PolySynthPatch,
        (cont_phases, frac_phases): (&f32x8, &f32x8),
        timbre: f32,
        dt: f32x8,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32x8 {
        let nyq_mask = dt.simd_ge(f32x8::splat(crate::dsp::blep::BLEP_NYQUIST_PHASE_INC));
        if nyq_mask.all() {
            return f32x8::ZERO;
        }
        let dt_safe = dt.max(f32x8::splat(crate::dsp::blep::BLEP_MIN_PHASE_INC));
        let dt_scalar = dt_safe.as_array()[0];
        let f0_hz = dt_scalar * sample_rate;
        let p = *cont_phases;
        let phases = *frac_phases;
        let out = match patch {
            PolySynthPatch::Sine => fast_sin_norm_f32x8(phases),
            PolySynthPatch::Pad => {
                Self::pad_simd((p, phases), timbre, dt_safe, f0_hz, note_age_sec)
            }
            PolySynthPatch::Triangle => {
                let dt_tri = dt_safe.min(f32x8::splat(0.25));
                let mask = phases.simd_lt(f32x8::splat(0.5));
                let val_a = phases * f32x8::splat(4.0) - f32x8::splat(1.0);
                let val_b = f32x8::splat(3.0) - phases * f32x8::splat(4.0);
                let mut v = mask.select(val_a, val_b);
                let t_05 = phases - f32x8::splat(0.5);
                v += f32x8::splat(8.0)
                    * dt_tri
                    * crate::dsp::oscillator::LiteOscillator::poly_blamp_vec(t_05, dt_tri);
                let mask2 = phases.simd_gt(f32x8::splat(0.5));
                let t_00 = mask2.select(phases - f32x8::splat(1.0), phases);
                v -= f32x8::splat(8.0)
                    * dt_tri
                    * crate::dsp::oscillator::LiteOscillator::poly_blamp_vec(t_00, dt_tri);
                v
            }
            PolySynthPatch::Pulse => {
                let duty = (0.5 + timbre * 0.4).clamp(0.01, 0.99);
                Self::poly_blep_pulse_simd(phases, duty, dt_safe)
            }
            PolySynthPatch::Piano => {
                piano_strings::piano_simd(p, timbre, dt_scalar, note_age_sec, sample_rate)
            }
            PolySynthPatch::Guitar => Self::guitar_simd((p, phases), timbre, f0_hz, note_age_sec),
            PolySynthPatch::TinePiano => {
                Self::rhodes_simd((p, phases), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::Vibes => Self::vibes_simd((p, phases), timbre, f0_hz, note_age_sec),
            PolySynthPatch::UprightBass => {
                upright_strings::upright_simd(p, timbre, dt_scalar, note_age_sec, sample_rate)
            }
            PolySynthPatch::Horns => Self::horns_simd((p, phases), timbre, f0_hz, note_age_sec),
            PolySynthPatch::Sax => {
                sax_reed::sax_simd(p, timbre, dt_scalar, note_age_sec, sample_rate)
            }
            PolySynthPatch::Accordion => {
                Self::accordion_simd((p, phases), timbre, f0_hz, note_age_sec)
            }
            PolySynthPatch::Strings => {
                Self::strings_simd((p, phases), timbre, dt_safe, f0_hz, note_age_sec)
            }
            PolySynthPatch::Pluck => Self::pluck_simd((p, phases), timbre, dt_safe, note_age_sec),
            PolySynthPatch::Saw | PolySynthPatch::Supersaw => {
                Self::poly_blep_saw_compensated_simd(phases, dt_safe)
            }
            _ => Self::sfx_simd(patch, (p, phases), dt_safe, note_age_sec),
        };
        nyq_mask.select(f32x8::ZERO, out)
    }

    /// Generates a SIMD (8-wide) unison detuned waveform with `PolyBLEP` anti-aliasing.
    pub(in super::super) fn generate_unison_simd_with_frac(
        waveform: PolySynthPatch,
        (cont_phases, frac_phases): (&f32x8, &f32x8),
        timbre: f32,
        dt: f32x8,
        note_age_sec: f32,
        sample_rate: f32,
    ) -> f32x8 {
        let nyq_mask = dt.simd_ge(f32x8::splat(crate::dsp::blep::BLEP_NYQUIST_PHASE_INC));
        if nyq_mask.all() {
            return f32x8::ZERO;
        }
        match waveform {
            PolySynthPatch::Pad | PolySynthPatch::Strings => {
                let dt_safe = dt.max(f32x8::splat(crate::dsp::blep::BLEP_MIN_PHASE_INC));
                let f0_hz = dt_safe.as_array()[0] * sample_rate;
                let uw = EnsembleUnisonWeights::evaluate(timbre, f0_hz, note_age_sec);
                let p = *cont_phases;
                let phases = *frac_phases;
                let saw = Self::poly_blep_saw_simd(phases, dt_safe);
                let h1 = fast_sin_norm_f32x8(phases);
                let h2 = fast_sin_norm_f32x8(p * f32x8::splat(2.0));
                let h3 = fast_sin_norm_f32x8(p * f32x8::splat(3.0));
                let raw = h1 * f32x8::splat(uw.w_h1)
                    + h2 * f32x8::splat(uw.w_h2)
                    + h3 * f32x8::splat(uw.w_h3)
                    + saw * f32x8::splat(uw.w_saw);
                nyq_mask.select(f32x8::ZERO, raw)
            }
            _ => Self::generate_waveform_simd_with_frac(
                waveform,
                (cont_phases, frac_phases),
                timbre,
                dt,
                note_age_sec,
                sample_rate,
            ),
        }
    }
}
