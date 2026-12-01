//! Oscillator voice models and zero-sum stereo unison helpers for [`super::HowlerNode`].

use super::{
    HARMONIC_FOURTH_MULT, HARMONIC_GAIN_SCALE, HARMONIC_SECOND_MULT, HowlerNode, INV_TAU,
    MAX_UNISON, PWM_BASE_DUTY, PWM_COLOR_SPAN, PWM_MAX_DUTY, PWM_MIN_DUTY, PWM_UNISON_SPREAD,
    SYNC_COLOR_SCALE, SYNC_TIMBRE_SCALE, TRI_SYNC_FADE_END_PHASE_INC, TRI_SYNC_FULL_PHASE_INC,
    TRI_SYNC_HARM_NYQUIST_CEIL, TRI_SYNC_HARM_TAPER_START, TRI_SYNC_SAFE_HARM_GAIN,
};
use crate::{
    data_model::Waveform,
    dsp::LiteOscillator,
    fast_math::ext::{FastMathExt, MissingFloatExt},
};

const FM_MOD_INDEX_SCALE: f32 = 1.25;
const FM_RATIO_STEPS: f32 = 5.0;
const FM_NYQUIST_CEILING: f32 = 0.44;
const FM_MIN_SAFE_SIDEBANDS: f32 = 2.0;
const FM_SIDEBAND_BETA_LINEAR: f32 = 0.42;
const FM_SIDEBAND_BETA_QUAD: f32 = 0.025;
const PD_DEPTH_SCALE: f32 = 1.4;
const PD_BLEND_WEIGHT: f32 = 0.45;
const PD_MIN_KNEE: f32 = 0.08;
const PD_MAX_KNEE: f32 = 0.92;

const CENTS_TO_SEMITONES: f32 = 0.01;
const DUAL_LINEAR_CENTS: f32 = 0.35;
const DUAL_CUBIC_CENTS: f32 = 14.0;
const DUAL_OPPOSITE_GAIN: f32 = 0.25;
const CHORUS_BASE_CENTS: f32 = 20.0;
const CHORUS_TIMBRE_CENTS: f32 = 18.0;
const EVEN_CORE_CENTS_SCALE: f32 = 0.25;

/// Precomputed per-block zero-sum unison detune ratios, stereo L/R gains, and equal-power Mid norm.
#[derive(Debug, Clone, Copy)]
pub(super) struct UnisonVoiceMix {
    pub(super) count: usize,
    pub(super) freq_ratios: [f32; MAX_UNISON],
    pub(super) gain_l: [f32; MAX_UNISON],
    pub(super) gain_r: [f32; MAX_UNISON],
    pub(super) mono_weights: [f32; MAX_UNISON],
    pub(super) mono_norm: f32,
}

impl UnisonVoiceMix {
    #[inline]
    #[must_use]
    pub(super) fn build(unison_count: usize, timbre_clamped: f32) -> Self {
        let count = unison_count.clamp(1, MAX_UNISON);
        let mut freq_ratios = [1.0_f32; MAX_UNISON];
        let mut gain_l = [0.0_f32; MAX_UNISON];
        let mut gain_r = [0.0_f32; MAX_UNISON];
        let mut mono_weights = [0.0_f32; MAX_UNISON];

        if count == 1 {
            gain_l[0] = 1.0;
            gain_r[0] = 1.0;
            mono_weights[0] = 1.0;
            return Self {
                count,
                freq_ratios,
                gain_l,
                gain_r,
                mono_weights,
                mono_norm: 1.0,
            };
        }

        let t = timbre_clamped.clamp(0.0, 1.0);
        if count == 2 {
            let cents = DUAL_LINEAR_CENTS * t + DUAL_CUBIC_CENTS * t * t * t;
            freq_ratios[0] = crate::fast_math::semitone_ratio(-cents * CENTS_TO_SEMITONES);
            freq_ratios[1] = crate::fast_math::semitone_ratio(cents * CENTS_TO_SEMITONES);
            let norm = 1.0 / (1.0 + DUAL_OPPOSITE_GAIN);
            gain_l[0] = norm;
            gain_r[0] = norm * DUAL_OPPOSITE_GAIN;
            gain_l[1] = norm * DUAL_OPPOSITE_GAIN;
            gain_r[1] = norm;
            mono_weights[0] = 1.0;
            mono_weights[1] = 1.0;
            return Self {
                count,
                freq_ratios,
                gain_l,
                gain_r,
                mono_weights,
                mono_norm: 0.5,
            };
        }

        let mut mid_energy_sq = 0.0_f32;
        let mut mono_energy_sq = 0.0_f32;

        if count.is_multiple_of(2) {
            let half = count / 2;
            let core_lo = half - 1;
            let core_hi = half;
            let core_cents = EVEN_CORE_CENTS_SCALE * t;
            freq_ratios[core_lo] =
                crate::fast_math::semitone_ratio(-core_cents * CENTS_TO_SEMITONES);
            freq_ratios[core_hi] =
                crate::fast_math::semitone_ratio(core_cents * CENTS_TO_SEMITONES);
            gain_l[core_lo] = 0.62;
            gain_r[core_lo] = 0.42;
            gain_l[core_hi] = 0.42;
            gain_r[core_hi] = 0.62;
            mono_weights[core_lo] = 0.52;
            mono_weights[core_hi] = 0.52;
            // Inner pair is < 0.25 cents apart and in-phase -> coherent 1.04 fundamental core!
            mid_energy_sq += 1.04 * 1.04;
            mono_energy_sq += 1.04 * 1.04;

            let outer_pairs = (half - 1).max(1) as f32;
            let outer_w = 0.46 / libm::sqrtf(outer_pairs);
            for p in 1..half {
                let frac = ((p as f32) / outer_pairs).max(0.75);
                let cents = if t > 1.0e-4 {
                    (CHORUS_BASE_CENTS + CHORUS_TIMBRE_CENTS * t) * frac
                } else {
                    0.0
                };
                let lo = core_lo - p;
                let hi = core_hi + p;
                freq_ratios[lo] = crate::fast_math::semitone_ratio(-cents * CENTS_TO_SEMITONES);
                freq_ratios[hi] = crate::fast_math::semitone_ratio(cents * CENTS_TO_SEMITONES);
                if p.is_multiple_of(2) {
                    gain_l[lo] = 0.0;
                    gain_r[lo] = outer_w;
                    gain_l[hi] = outer_w;
                    gain_r[hi] = 0.0;
                } else {
                    gain_l[lo] = outer_w;
                    gain_r[lo] = 0.0;
                    gain_l[hi] = 0.0;
                    gain_r[hi] = outer_w;
                }
                mono_weights[lo] = outer_w;
                mono_weights[hi] = outer_w;
                let mid_p = 0.5 * outer_w;
                mid_energy_sq += 2.0 * mid_p * mid_p;
                mono_energy_sq += 2.0 * outer_w * outer_w;
            }
        } else {
            let mid_idx = count / 2;
            let pairs = mid_idx as f32;
            let outer_w = 0.68 / libm::sqrtf(pairs);
            freq_ratios[mid_idx] = 1.0;
            gain_l[mid_idx] = 1.0;
            gain_r[mid_idx] = 1.0;
            mono_weights[mid_idx] = 1.0;
            mid_energy_sq += 1.0;
            mono_energy_sq += 1.0;

            for p in 1..=mid_idx {
                let frac = ((p as f32) / pairs).max(0.75);
                let cents = if t > 1.0e-4 {
                    (CHORUS_BASE_CENTS + CHORUS_TIMBRE_CENTS * t) * frac
                } else {
                    0.0
                };
                let lo = mid_idx - p;
                let hi = mid_idx + p;
                freq_ratios[lo] = crate::fast_math::semitone_ratio(-cents * CENTS_TO_SEMITONES);
                freq_ratios[hi] = crate::fast_math::semitone_ratio(cents * CENTS_TO_SEMITONES);
                if p.is_multiple_of(2) {
                    gain_l[lo] = 0.0;
                    gain_r[lo] = outer_w;
                    gain_l[hi] = outer_w;
                    gain_r[hi] = 0.0;
                } else {
                    gain_l[lo] = outer_w;
                    gain_r[lo] = 0.0;
                    gain_l[hi] = 0.0;
                    gain_r[hi] = outer_w;
                }
                mono_weights[lo] = outer_w;
                mono_weights[hi] = outer_w;
                let mid_p = 0.5 * outer_w;
                mid_energy_sq += 2.0 * mid_p * mid_p;
                mono_energy_sq += 2.0 * outer_w * outer_w;
            }
        }

        let stereo_norm = if mid_energy_sq > 1.0e-9 {
            1.0 / libm::sqrtf(mid_energy_sq)
        } else {
            1.0
        };
        for u in 0..count {
            gain_l[u] *= stereo_norm;
            gain_r[u] *= stereo_norm;
        }
        let mono_norm = if mono_energy_sq > 1.0e-9 {
            1.0 / libm::sqrtf(mono_energy_sq)
        } else {
            1.0
        };

        Self {
            count,
            freq_ratios,
            gain_l,
            gain_r,
            mono_weights,
            mono_norm,
        }
    }
}

impl HowlerNode {
    #[inline]
    #[must_use]
    pub(super) fn trisync_high_register_sample(
        base_tri: f32,
        prev_phase: f32,
        phase_inc: f32,
        sync_depth: f32,
    ) -> f32 {
        let norm_depth = (sync_depth / (SYNC_TIMBRE_SCALE + SYNC_COLOR_SCALE)).clamp(0.0, 1.0);
        let h2_freq = phase_inc * HARMONIC_SECOND_MULT;
        let h2 = if h2_freq >= TRI_SYNC_HARM_NYQUIST_CEIL {
            0.0
        } else {
            let taper = if h2_freq <= TRI_SYNC_HARM_TAPER_START {
                1.0
            } else {
                (TRI_SYNC_HARM_NYQUIST_CEIL - h2_freq)
                    / (TRI_SYNC_HARM_NYQUIST_CEIL - TRI_SYNC_HARM_TAPER_START)
            };
            crate::fast_math::fast_sin_norm(prev_phase * HARMONIC_SECOND_MULT) * taper
        };
        base_tri + h2 * norm_depth * TRI_SYNC_SAFE_HARM_GAIN
    }

    #[inline]
    pub(super) fn synthesize_voice_model_sample(
        osc: &mut LiteOscillator,
        sync_phase: &mut f32,
        voice_idx: usize,
        phase_inc: f32,
        model_idx: i32,
        waveform: Waveform,
        (color_clamped, timbre_clamped): (f32, f32),
    ) -> f32 {
        let prev_phase = osc.phase;
        match model_idx {
            1 => {
                let spread_sign = if voice_idx.is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                let spread_active = f32::from(u8::from(voice_idx > 0));
                let pw = (PWM_BASE_DUTY
                    + PWM_COLOR_SPAN * color_clamped
                    + timbre_clamped * PWM_UNISON_SPREAD * spread_sign * spread_active)
                    .clamp(PWM_MIN_DUTY, PWM_MAX_DUTY);
                osc.process_sample_pw(phase_inc, pw, Waveform::Square)
            }
            2 => {
                let base_tri = osc.process_sample(phase_inc, Waveform::Triangle);
                let sync_depth =
                    timbre_clamped * SYNC_TIMBRE_SCALE + color_clamped * SYNC_COLOR_SCALE;
                if sync_depth <= 1e-3 {
                    base_tri
                } else {
                    let sync_blend = if phase_inc <= TRI_SYNC_FULL_PHASE_INC {
                        1.0
                    } else if phase_inc >= TRI_SYNC_FADE_END_PHASE_INC {
                        0.0
                    } else {
                        let t = (phase_inc - TRI_SYNC_FULL_PHASE_INC)
                            / (TRI_SYNC_FADE_END_PHASE_INC - TRI_SYNC_FULL_PHASE_INC);
                        let inv = 1.0 - t;
                        inv * inv
                    };
                    if sync_blend <= 0.0 {
                        Self::trisync_high_register_sample(
                            base_tri, prev_phase, phase_inc, sync_depth,
                        )
                    } else {
                        let slave_inc = phase_inc * (1.0 + sync_depth);
                        let next_slave = if osc.phase < prev_phase {
                            (osc.phase / phase_inc.max(1e-6)) * slave_inc
                        } else {
                            *sync_phase + slave_inc
                        };
                        let wrapped_slave = next_slave - next_slave.fast_floor();
                        *sync_phase = wrapped_slave;
                        let synced = MissingFloatExt::abs(2.0 * wrapped_slave - 1.0) * 2.0 - 1.0;
                        if sync_blend >= 1.0 {
                            synced
                        } else {
                            let high_tri = Self::trisync_high_register_sample(
                                base_tri, prev_phase, phase_inc, sync_depth,
                            );
                            high_tri + (synced - high_tri) * sync_blend
                        }
                    }
                }
            }
            3 => {
                let pure_sin = osc.process_sample(phase_inc, Waveform::Sine);
                let fm_index = timbre_clamped * FM_MOD_INDEX_SCALE;
                if fm_index <= 1e-4 {
                    pure_sin
                } else {
                    let fm_ratio =
                        1.0 + crate::fast_math::floor_f32(color_clamped * FM_RATIO_STEPS);
                    let mod_inc = (phase_inc * fm_ratio).max(1e-6);
                    let headroom_k = (FM_NYQUIST_CEILING - phase_inc).max(0.0) / mod_inc;
                    let safe_fm_index = if headroom_k <= FM_MIN_SAFE_SIDEBANDS {
                        0.0
                    } else {
                        let d = headroom_k - FM_MIN_SAFE_SIDEBANDS;
                        let max_beta = FM_SIDEBAND_BETA_LINEAR * d + FM_SIDEBAND_BETA_QUAD * d * d;
                        fm_index.min(max_beta * INV_TAU)
                    };
                    if safe_fm_index <= 1e-4 {
                        pure_sin
                    } else {
                        let mod_sig = crate::fast_math::fast_sin_norm(prev_phase * fm_ratio);
                        crate::fast_math::fast_sin_norm(prev_phase + safe_fm_index * mod_sig)
                    }
                }
            }
            _ => {
                let base_saw = osc.process_sample(phase_inc, waveform);
                let pd_amt = MissingFloatExt::abs(color_clamped - 0.5) * PD_DEPTH_SCALE;
                let shaped_saw = if pd_amt > 1e-4 {
                    let knee = color_clamped.clamp(PD_MIN_KNEE, PD_MAX_KNEE);
                    let p_pd = if prev_phase < knee {
                        0.5 * prev_phase / knee
                    } else {
                        0.5 + 0.5 * (prev_phase - knee) / (1.0 - knee)
                    };
                    let pd_wave = -crate::fast_math::fast_cos(core::f32::consts::TAU * p_pd);
                    let w = PD_BLEND_WEIGHT * pd_amt;
                    base_saw * (1.0 - w) + pd_wave * w
                } else {
                    base_saw
                };
                let harm_2 = crate::fast_math::fast_sin_norm(osc.phase * HARMONIC_SECOND_MULT);
                let harm_4 = crate::fast_math::fast_sin_norm(osc.phase * HARMONIC_FOURTH_MULT);
                let harm = ((1.0 - timbre_clamped) * harm_2 + timbre_clamped * harm_4)
                    * timbre_clamped
                    * HARMONIC_GAIN_SCALE;
                shaped_saw + harm
            }
        }
    }
}
