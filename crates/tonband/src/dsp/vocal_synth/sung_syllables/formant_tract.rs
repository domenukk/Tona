//! Cycle-cached single-sinusoid Liljencrants-Fant (`LF`) glottal source with dynamic intra-note
//! Fant `Rd`/`O_q` phrasing, band-progressive glottal aperiodicity (`HNR`), low-register chest
//! coupling, smooth `hypotf` Sundberg soprano `F1` tracking, `425 Hz` tracheal anti-boxiness, and
//! phase-coherent 5-formant Klatt `formant_v7` cascade/parallel vocal tract.

use core::f32::consts::{PI, TAU};

use super::{
    CascadeResonator, FormantResonator, VoicePreset,
    formant_consonants::{
        ConsonantFrame, LATERAL_CLEAR_HOLD_FRAC, PRE_CODA_SPLIT_FRAC, SyllableSegmentTiming,
        onset_glide_duration_sec, smoothstep,
    },
    formant_engine::{MAX_F0_HZ, MIN_F0_HZ, MIN_SAFE_SR_HZ as ENGINE_MIN_SR_HZ, NYQUIST_F0_FRAC},
    phonology::{
        ConsonantManner, ConsonantPlace, FiveFormantTarget, FormantSyllablePlan, NUM_TRACT_FORMANTS,
    },
};
use crate::fast_math::ext::MissingFloatExt;

const KLATT_PARALLEL_POLARITY: [f32; NUM_TRACT_FORMANTS] = [1.0, -1.0, 1.0, -1.0, 1.0];
const PARALLEL_FORMANT_DRIVES: [f32; NUM_TRACT_FORMANTS] = [0.50, 2.00, 1.34, 1.04, 0.80];
const SINGERS_FORMANT_HZ: f32 = 3_020.0;
const SINGERS_FORMANT_BW_HZ: f32 = 500.0;
const NASAL_MURMUR_BW_HZ: f32 = 76.0;
const NASAL_UPPER_BW_HZ: f32 = 220.0;
const SUBGLOTTAL_OPEN_BW_HZ: f32 = 240.0;
const SUBGLOTTAL_F3_BW_SHARE: f32 = 0.5;
const LIP_RADIATION_CORNER_HZ: f32 = 460.0;
const VOWEL_SHELF_BASE_HZ: f32 = 2_350.0;
const VOWEL_SHELF_VEL_SPAN_HZ: f32 = 900.0;
const FRIC_TRACT_COUPLE_GAIN: f32 = 0.12;
const CASCADE_BLEND: f32 = 0.095;
const PARALLEL_BLEND: f32 = 1.20;
const SINGERS_CLUSTER_BLEND: f32 = 0.64;
const CHEST_FUND_GAIN: f32 = 0.068;
/// Low-register baritone/bass (`< 225 Hz`) Fant `Rd`/chest-coupling parameters reducing metallic
/// upper-harmonic comb buildup while preserving bright tenor/alto/soprano clarity above `225 Hz`.
const LOW_REG_PIVOT_HZ: f32 = 225.0;
const LOW_REG_SPAN_HZ: f32 = 135.0;
const LOW_REG_OQ_BOOST: f32 = 0.036;
const LOW_REG_TAU_BOOST: f32 = 0.085;
const BREATH_LOW_REG_TAU_BOOST: f32 = 0.085;
const LOW_REG_CASCADE_BOOST: f32 = 0.110;
const LOW_REG_BW_BOOST: f32 = 0.16;
const BREATH_BW_BOOST: f32 = 0.14;
const LOW_REG_UPPER_TILT_ATTEN: f32 = 0.28;
const BREATH_F3_HNR_ATTEN: f32 = 0.36;
const BREATH_F45_HNR_ATTEN: f32 = 0.44;
const BREATH_HIGH_REG_HNR_SHARE: f32 = 0.20;
const MIN_UPPER_HARM_KEEP: f32 = 0.30;
const LOW_REG_SF_DAMP: f32 = 0.42;
const LOW_REG_CHEST_BOOST: f32 = 0.075;
const CHEST_RES_BW_HZ: f32 = 102.0;
const UPPER_ASPIR_F45_BOOST: f32 = 1.85;
/// Chi & Sonderegger (2007) subglottal tracheal anti-boxiness coupling around `425 Hz`.
const TRACHEAL_BOX_CENTER_HZ: f32 = 425.0;
const TRACHEAL_BOX_HALF_WIDTH_HZ: f32 = 85.0;
const SUBGLOT_BOX_BW_MAX_HZ: f32 = 34.0;
const F1_BOX_TRIM_DEPTH: f32 = 0.26;
/// Smooth `C^1` `hypotf` Sundberg soprano `F1 >= 1.04 * F0` floor knee width (Hz).
const SOPRANO_F1_MULT: f32 = 1.04;
const SOPRANO_F1_SOFT_KNEE_HZ: f32 = 24.0;
const TRACT_STATE_DENORMAL_FLOOR: f32 = 1.0e-30;
const MIN_SAFE_SR_HZ: f32 = 1_000.0;

/// Liljencrants-Fant peak-flow ratio `tp / O_q = 0.76` and derived open-phase angular frequency.
const LF_TP_OVER_OQ: f32 = 0.76;
const LF_OMEGA: f32 = PI / LF_TP_OVER_OQ;
const LF_OMEGA_SQ: f32 = LF_OMEGA * LF_OMEGA;
/// Exact `sin(PI / 0.76)` and `cos(PI / 0.76)` at glottal closure `phase == O_q`.
const LF_SIN_CLOSURE: f32 = -0.837_166_5;
const LF_COS_CLOSURE: f32 = -0.546_948_13;
const LF_OPEN_GATE_FLOOR: f32 = 0.08;
const LF_OPEN_GATE_SPAN: f32 = 0.92;
const LF_NEWTON_STEPS: usize = 3;

/// Dynamic intra-note Fant `Rd`/`O_q` phrasing parameters (`atk_oq` + `arch_oq` + `end_oq`).
const ATK_OQ_WINDOW_SEC: f32 = 0.030;
const ATK_OQ_DEPTH: f32 = 0.022;
const ARCH_OQ_DEPTH: f32 = 0.016;
const END_OQ_START_FRAC: f32 = 0.78;
const END_OQ_DEPTH: f32 = 0.036;

/// Voice-character physical parameters for Fant-LF phonation and singer's formant presence.
#[derive(Debug, Clone, Copy)]
pub(super) struct SingerVoiceProfile {
    pub(super) base_oq: f32,
    pub(super) base_return_tau: f32,
    pub(super) vibrato_rate_hz: f32,
    pub(super) singers_formant_gain: f32,
    pub(super) air_scale: f32,
    pub(super) bw_scale: f32,
}

#[must_use]
pub(super) const fn singer_voice_profile(voice: VoicePreset) -> SingerVoiceProfile {
    match voice {
        VoicePreset::Nova => SingerVoiceProfile {
            base_oq: 0.56,
            base_return_tau: 0.16,
            vibrato_rate_hz: 5.40,
            singers_formant_gain: 0.13,
            air_scale: 1.05,
            bw_scale: 1.02,
        },
        VoicePreset::Shimmer => SingerVoiceProfile {
            base_oq: 0.61,
            base_return_tau: 0.20,
            vibrato_rate_hz: 5.65,
            singers_formant_gain: 0.10,
            air_scale: 1.28,
            bw_scale: 1.08,
        },
        VoicePreset::Echo => SingerVoiceProfile {
            base_oq: 0.52,
            base_return_tau: 0.14,
            vibrato_rate_hz: 5.20,
            singers_formant_gain: 0.13,
            air_scale: 0.92,
            bw_scale: 0.96,
        },
        VoicePreset::Fable => SingerVoiceProfile {
            base_oq: 0.55,
            base_return_tau: 0.15,
            vibrato_rate_hz: 5.10,
            singers_formant_gain: 0.12,
            air_scale: 1.00,
            bw_scale: 1.00,
        },
        VoicePreset::Onyx => SingerVoiceProfile {
            base_oq: 0.50,
            base_return_tau: 0.14,
            vibrato_rate_hz: 4.90,
            singers_formant_gain: 0.13,
            air_scale: 0.85,
            bw_scale: 0.94,
        },
        VoicePreset::Robot => SingerVoiceProfile {
            base_oq: 0.49,
            base_return_tau: 0.14,
            vibrato_rate_hz: 5.00,
            singers_formant_gain: 0.12,
            air_scale: 0.35,
            bw_scale: 0.88,
        },
        VoicePreset::Choir => SingerVoiceProfile {
            base_oq: 0.63,
            base_return_tau: 0.26,
            vibrato_rate_hz: 5.20,
            singers_formant_gain: 0.08,
            air_scale: 1.12,
            bw_scale: 1.16,
        },
    }
}

/// Per-glottal-cycle precomputed Liljencrants-Fant (`LF`) waveform parameters.
///
/// Solves the 3-iteration Newton-Raphson zero-DC area balance and peak normalizer once per cycle
/// wrap instead of once per output sample (`~99.5%` fewer Newton solves at `0.0 ULP` delta).
#[derive(Debug, Clone, Copy)]
pub(super) struct FantLfCycleCoeffs {
    oq: f32,
    inv_oq: f32,
    inv_closed: f32,
    a: f32,
    inv_tau: f32,
    exp_end: f32,
    inv_ret_denom: f32,
    norm: f32,
}

impl Default for FantLfCycleCoeffs {
    fn default() -> Self {
        Self::new(0.56, 0.16)
    }
}

impl FantLfCycleCoeffs {
    /// Solves the exact zero-DC Liljencrants-Fant growth exponent `a = alpha * O_q` and recovery
    /// decay constants for a single glottal cycle.
    #[inline]
    #[must_use]
    pub(super) fn new(open_quotient: f32, return_tau: f32) -> Self {
        let oq = if open_quotient.is_finite() {
            open_quotient.clamp(0.42, 0.76)
        } else {
            0.56
        };
        let tau = if return_tau.is_finite() {
            return_tau.clamp(0.10, 0.55)
        } else {
            0.16
        };
        let closed_span = 1.0 - oq;
        let inv_tau = 1.0 / tau;
        let exp_end = libm::expf(-inv_tau);
        let ret_denom = (1.0 - exp_end).max(1.0e-5);
        let ret_integral = ((tau * ret_denom - exp_end) / ret_denom).max(0.015);

        let target_k = -(closed_span / oq) * LF_SIN_CLOSURE * ret_integral;
        let mut a = (2.02 - 4.8 * target_k).clamp(-1.0, 4.0);
        for _ in 0..LF_NEWTON_STEPS {
            let exp_neg_a = libm::expf(-a);
            let f_val = LF_OMEGA * exp_neg_a - LF_OMEGA * LF_COS_CLOSURE + a * LF_SIN_CLOSURE
                - target_k * (a * a + LF_OMEGA_SQ);
            let df_val = (-LF_OMEGA * exp_neg_a + LF_SIN_CLOSURE - 2.0 * target_k * a).min(-1.0e-4);
            a = (a - f_val / df_val).clamp(-2.0, 8.0);
        }

        let neg_peak = -LF_SIN_CLOSURE;
        let peak = if a < 0.45 {
            let u_pk = ((PI - libm::atan2f(LF_OMEGA, a)) / LF_OMEGA).clamp(0.01, LF_TP_OVER_OQ);
            let pos_pk = libm::expf(a * (u_pk - 1.0)) * libm::sinf(LF_OMEGA * u_pk);
            neg_peak.max(pos_pk)
        } else {
            neg_peak
        };
        Self {
            oq,
            inv_oq: 1.0 / oq,
            inv_closed: 1.0 / closed_span,
            a,
            inv_tau,
            exp_end,
            inv_ret_denom: 1.0 / ret_denom,
            norm: 1.0 / peak.max(1.0e-4),
        }
    }

    /// Evaluates the normalized radiated glottal flow derivative and open-glottis gate at `phase`.
    #[inline]
    #[must_use]
    pub(super) fn eval(self, phase: f32) -> (f32, f32) {
        let p = if phase.is_finite() {
            phase - MissingFloatExt::floor(phase)
        } else {
            0.0
        };
        let (raw, open_gate) = if p < self.oq {
            let u = p * self.inv_oq;
            let open_flow = libm::expf(self.a * (u - 1.0)) * libm::sinf(LF_OMEGA * u);
            (
                open_flow,
                LF_OPEN_GATE_FLOOR + LF_OPEN_GATE_SPAN * libm::sinf(u * PI),
            )
        } else {
            let r = ((p - self.oq) * self.inv_closed).clamp(0.0, 1.0);
            let recovery = LF_SIN_CLOSURE
                * ((libm::expf(-r * self.inv_tau) - self.exp_end) * self.inv_ret_denom);
            (recovery, LF_OPEN_GATE_FLOOR)
        };
        (raw * self.norm, open_gate)
    }
}

/// Evaluates the exact zero-DC, single-sinusoid Liljencrants-Fant (`LF`) radiated glottal flow
/// derivative together with the open-glottis aspiration modulation gate in `[0.08, 1.0]`.
#[cfg(feature = "std")]
#[inline]
#[must_use]
pub(in crate::dsp::vocal_synth) fn eval_fant_lf_glottal(
    phase: f32,
    open_quotient: f32,
    return_tau: f32,
) -> (f32, f32) {
    FantLfCycleCoeffs::new(open_quotient, return_tau).eval(phase)
}

/// Adapts Fant `Rd` open quotient `O_q` and return-phase `tau_a` to pitch register, velocity,
/// intra-note phrasing (`30 ms` onset adduction + *messa di voce* arch + phrase-end sigh),
/// consonant `[ɦ]`/`VOT` `oq_boost`, and alias-safe sample rate.
#[inline]
#[must_use]
pub(super) fn adapt_glottal_shape(
    profile: SingerVoiceProfile,
    (f0_hz, vel_gain, breathiness, sr, oq_boost): (f32, f32, f32, f32, f32),
    (vowel_local_sec, vowel_dur_sec, is_legato_in, is_legato_out): (f32, f32, bool, bool),
) -> (f32, f32) {
    let softness = (1.0 - vel_gain).clamp(0.0, 1.0);
    let breath = breathiness.clamp(0.0, 1.0);
    let low_reg = ((LOW_REG_PIVOT_HZ - f0_hz) / LOW_REG_SPAN_HZ).clamp(0.0, 1.0);
    let high_reg = ((f0_hz - 260.0) / 480.0).clamp(0.0, 1.0);
    let note_u = (vowel_local_sec / vowel_dur_sec.max(0.01)).clamp(0.0, 1.0);
    let atk_oq = if !is_legato_in && vowel_local_sec < ATK_OQ_WINDOW_SEC {
        ATK_OQ_DEPTH * f32::midpoint(1.0, libm::cosf((vowel_local_sec / ATK_OQ_WINDOW_SEC) * PI))
    } else {
        0.0
    };
    let arch_oq = -ARCH_OQ_DEPTH * libm::sinf(note_u * PI);
    let end_oq = if !is_legato_out && note_u > END_OQ_START_FRAC {
        END_OQ_DEPTH
            * smoothstep(((note_u - END_OQ_START_FRAC) / (1.0 - END_OQ_START_FRAC)).clamp(0.0, 1.0))
    } else {
        0.0
    };
    let dyn_oq = atk_oq + arch_oq + end_oq + oq_boost;
    let oq = (profile.base_oq + 0.085 * softness - 0.025 * vel_gain
        + LOW_REG_OQ_BOOST * low_reg
        + 0.075 * high_reg
        + dyn_oq)
        .clamp(0.44, 0.75);
    let min_alias_safe_tau = (2.4 * f0_hz) / (sr * (1.0 - oq)).max(1.0);
    let rd_tau_shift = 0.55 * dyn_oq.max(0.0) + 0.35 * dyn_oq.min(0.0);
    let tau = (profile.base_return_tau
        + 0.13 * softness
        + LOW_REG_TAU_BOOST * low_reg
        + BREATH_LOW_REG_TAU_BOOST * breath * low_reg
        + 0.06 * high_reg
        + rd_tau_shift)
        .max(min_alias_safe_tau)
        .clamp(0.11, 0.52);
    (oq, tau)
}

/// 5-formant phase-coherent cascade + parallel + singer's formant + nasal vocal-tract filter bank.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FiveFormantTract {
    casc: [CascadeResonator; NUM_TRACT_FORMANTS],
    par: [FormantResonator; NUM_TRACT_FORMANTS],
    singers_res: FormantResonator,
    chest_res: FormantResonator,
    nasal_low: FormantResonator,
    nasal_high: FormantResonator,
    prev_tract_in: f32,
    glottal_tilt_lp: f32,
    rad_alpha: f32,
    rad_norm: f32,
    last_rad_sr: f32,
}

/// Per-sample glottal, `KLGLOTT88` aspiration, and frication excitation feeding [`FiveFormantTract`].
#[derive(Debug, Clone, Copy)]
pub(super) struct TractExcitation {
    pub voiced: f32,
    pub aspir: f32,
    pub upper_aspir: f32,
    pub fric: f32,
}

impl FiveFormantTract {
    #[inline]
    pub(super) fn process(
        &mut self,
        exc: TractExcitation,
        inst_f0: f32,
        (freqs, bws, par_gains): (
            &[f32; NUM_TRACT_FORMANTS],
            &[f32; NUM_TRACT_FORMANTS],
            &[f32; NUM_TRACT_FORMANTS],
        ),
        cons: &ConsonantFrame,
        (tract_scale, vel_gain, breathiness, profile, sr): (f32, f32, f32, SingerVoiceProfile, f32),
    ) -> f32 {
        let safe_sr = sr.max(MIN_SAFE_SR_HZ);
        let breath = breathiness.clamp(0.0, 1.0);
        let low_reg = ((LOW_REG_PIVOT_HZ - inst_f0) / LOW_REG_SPAN_HZ).clamp(0.0, 1.0);
        let eff_bw_scale =
            profile.bw_scale * (1.0 + LOW_REG_BW_BOOST * low_reg + BREATH_BW_BOOST * breath);
        let tract_in = exc.voiced + exc.aspir;

        // Cached phase-coherent lead-lag lip-radiation presence shelf (`460 Hz -> 2,350 + 900*vel Hz`).
        if (safe_sr - self.last_rad_sr).abs() > 0.1 {
            let rad_w = TAU * LIP_RADIATION_CORNER_HZ / safe_sr;
            let alpha = libm::expf(-rad_w).clamp(0.40, 0.995);
            self.rad_alpha = alpha;
            self.rad_norm = 1.0
                / libm::sqrtf((1.0 + alpha * alpha - 2.0 * alpha * libm::cosf(rad_w)).max(1.0e-6));
            self.last_rad_sr = safe_sr;
        }
        let rad_voiced = (tract_in - self.rad_alpha * self.prev_tract_in) * self.rad_norm;
        self.prev_tract_in = if tract_in.abs() >= TRACT_STATE_DENORMAL_FLOOR {
            tract_in
        } else {
            0.0
        };
        let vowel_shelf_pole_hz = VOWEL_SHELF_BASE_HZ + VOWEL_SHELF_VEL_SPAN_HZ * vel_gain;
        let shelf_alpha = (1.0 - libm::expf(-TAU * vowel_shelf_pole_hz / safe_sr)).clamp(0.02, 1.0);
        self.glottal_tilt_lp += shelf_alpha * (rad_voiced - self.glottal_tilt_lp);
        if self.glottal_tilt_lp.abs() < TRACT_STATE_DENORMAL_FLOOR {
            self.glottal_tilt_lp = 0.0;
        }

        // Band-progressive glottal HNR: low formants stay periodic for warm pitch lock while
        // `F3` and `F4/F5` trade harsh deterministic comb energy for open-phase aspiration.
        let fric_couple = exc.fric * FRIC_TRACT_COUPLE_GAIN;
        let par_mid_exc = self.glottal_tilt_lp + fric_couple;
        let hnr_reg_weight =
            BREATH_HIGH_REG_HNR_SHARE + (1.0 - BREATH_HIGH_REG_HNR_SHARE) * low_reg;
        let f3_harm_keep = (1.0
            - BREATH_F3_HNR_ATTEN * breath * hnr_reg_weight
            - LOW_REG_UPPER_TILT_ATTEN * low_reg)
            .clamp(MIN_UPPER_HARM_KEEP, 1.0);
        let f45_harm_keep = (1.0
            - BREATH_F45_HNR_ATTEN * breath * hnr_reg_weight
            - LOW_REG_UPPER_TILT_ATTEN * 1.25 * low_reg)
            .clamp(MIN_UPPER_HARM_KEEP, 1.0);
        let par_f3_exc = self.glottal_tilt_lp * f3_harm_keep + fric_couple + exc.upper_aspir;
        let par_f45_exc = self.glottal_tilt_lp * f45_harm_keep
            + fric_couple
            + exc.upper_aspir * UPPER_ASPIR_F45_BOOST;

        // Subglottal open-glottis damping (`240 Hz`) + `425 Hz` tracheal anti-boxiness zone.
        let glottal_open_bw = (1.0 - cons.voiced_gain).clamp(0.0, 1.0) * SUBGLOTTAL_OPEN_BW_HZ;
        let f1_floor = inst_f0 * SOPRANO_F1_MULT;
        let smooth_f1 = f32::midpoint(freqs[0], f1_floor)
            + 0.5 * libm::hypotf(freqs[0] - f1_floor, SOPRANO_F1_SOFT_KNEE_HZ);
        let eff_f1 = smooth_f1.min(freqs[1] * 0.86);
        let box_lin = (1.0
            - ((eff_f1 - TRACHEAL_BOX_CENTER_HZ) / TRACHEAL_BOX_HALF_WIDTH_HZ).abs())
        .clamp(0.0, 1.0);
        let box_zone = box_lin * box_lin;
        let subglot_box_bw = SUBGLOT_BOX_BW_MAX_HZ * box_zone;
        let f1_box_trim = 1.0 - F1_BOX_TRIM_DEPTH * box_zone;

        let eff_freqs = [eff_f1, freqs[1], freqs[2], freqs[3], freqs[4]];
        let near_harm = (eff_f1 - inst_f0).abs() < bws[0] * 1.4
            || (eff_f1 - 2.0 * inst_f0).abs() < bws[0] * 1.2;

        let mut c_sig = tract_in;
        for (k, ((res, &freq), &bw)) in self.casc.iter_mut().zip(&eff_freqs).zip(bws).enumerate() {
            let extra_bw = match k {
                0 => glottal_open_bw + subglot_box_bw,
                1 => glottal_open_bw,
                2 => SUBGLOTTAL_F3_BW_SHARE * glottal_open_bw,
                _ => 0.0,
            };
            let base_bw = bw * eff_bw_scale + extra_bw;
            let eff_bw = if k == 0 && near_harm {
                base_bw.max(inst_f0 * 0.30)
            } else {
                base_bw
            };
            c_sig = res.process(c_sig, freq, eff_bw, safe_sr);
        }

        let mut p_sig = 0.0_f32;
        for (k, ((res, &freq), (&bw, &gain))) in self
            .par
            .iter_mut()
            .zip(&eff_freqs)
            .zip(bws.iter().zip(par_gains))
            .enumerate()
        {
            let extra_bw = match k {
                0 => glottal_open_bw + subglot_box_bw,
                1 => glottal_open_bw,
                2 => SUBGLOTTAL_F3_BW_SHARE * glottal_open_bw,
                _ => 0.0,
            };
            let par_in = match k {
                0 => tract_in * (PARALLEL_FORMANT_DRIVES[0] * f1_box_trim),
                1 => par_mid_exc * (PARALLEL_FORMANT_DRIVES[1] * cons.f2_scale),
                2 => par_f3_exc * PARALLEL_FORMANT_DRIVES[2],
                _ => par_f45_exc * PARALLEL_FORMANT_DRIVES[k],
            };
            let band = res.process(par_in, freq, bw * eff_bw_scale + extra_bw, safe_sr);
            p_sig += band * gain * KLATT_PARALLEL_POLARITY[k];
        }

        // Vowel-, velocity-, and register-scaled phase-matched singer's resonance bridging `+F3`/`-F4`.
        let f2_norm = ((freqs[1] / tract_scale.max(0.5) - 820.0) / 1_250.0).clamp(0.0, 1.0);
        let sf_reg_scale = 1.0 - LOW_REG_SF_DAMP * low_reg;
        let sf_vowel_scale = (0.72 + 0.42 * f2_norm) * (0.78 + 0.30 * vel_gain) * sf_reg_scale;
        let singer_scale = 0.65 + 0.35 * tract_scale;
        let singer_ring = -self.singers_res.process(
            par_f3_exc,
            SINGERS_FORMANT_HZ * singer_scale,
            SINGERS_FORMANT_BW_HZ,
            safe_sr,
        ) * (profile.singers_formant_gain * sf_vowel_scale);

        let chest = self
            .chest_res
            .process(exc.voiced, inst_f0, CHEST_RES_BW_HZ, safe_sr)
            * (CHEST_FUND_GAIN + LOW_REG_CHEST_BOOST * low_reg + cons.voice_bar_gain);

        let nasal_out = if cons.nasal_gain > 1.0e-4 {
            let n_lo = self.nasal_low.process(
                exc.voiced,
                cons.nasal_pole_hz * (0.72 + 0.28 * tract_scale),
                NASAL_MURMUR_BW_HZ,
                safe_sr,
            );
            let n_hi = self.nasal_high.process(
                exc.voiced,
                cons.nasal_upper_pole_hz * tract_scale,
                NASAL_UPPER_BW_HZ,
                safe_sr,
            );
            (0.88 * n_lo + 0.12 * n_hi) * cons.nasal_gain
        } else {
            0.0
        };

        let eff_cascade_blend = CASCADE_BLEND + LOW_REG_CASCADE_BOOST * low_reg;
        let oral = (c_sig * eff_cascade_blend
            + p_sig * PARALLEL_BLEND
            + singer_ring * SINGERS_CLUSTER_BLEND)
            * cons.oral_scale;
        oral + chest + nasal_out
    }
}

const DIPHTHONG_GLIDE_END_FRAC: f32 = 0.86;
const PHRASE_SCOOP_SEMITONES: f32 = 0.26;
const PHRASE_SCOOP_DUR_SEC: f32 = 0.048;
const VIBRATO_DELAY_SEC: f32 = 0.135;
const VIBRATO_BLOOM_SEC: f32 = 0.175;
const VIBRATO_MIN_NOTE_SEC: f32 = 0.200;
const VIBRATO_RATE_FM_HZ: f32 = 1.12;
const VIBRATO_RATE_FM_RAD: f32 = 0.26;
const VIBRATO_SHIMMER_GAIN_DEPTH: f32 = 0.032;
const MELISMA_GLIDE_VIB_FLOOR: f32 = 0.55;
const MICRO_FLUTTER_RATIO: f32 = 0.0018;

/// Expressive solo F0 trajectory returning `(inst_f0_hz, vib_shimmer_mult)`: legato portamento,
/// subtle phrase scoop, melisma-continuous raised-cosine vibrato with organic rate FM and coupled
/// amplitude shimmer, and physiological micro-flutter.
#[inline]
#[must_use]
pub(super) fn compute_expressive_singing_f0(
    (local_sec, global_sec, note_dur_sec, vib_offset_sec): (f32, f32, f32, f32),
    (start_hz, target_hz, glide_dur_sec, enable_scoop): (f32, f32, f32, bool),
    (vibrato_st, vib_rate_hz, jitter_mult, expressive, sr): (f32, f32, f32, bool, f32),
) -> (f32, f32) {
    let has_pitch_change = (target_hz - start_hz).abs() > 0.5;
    let mut base_hz = if glide_dur_sec > 1.0e-4 && local_sec < glide_dur_sec && has_pitch_change {
        let u = (local_sec / glide_dur_sec).clamp(0.0, 1.0);
        start_hz
            * libm::powf(
                target_hz / start_hz.max(20.0),
                0.5 * (1.0 - libm::cosf(u * PI)),
            )
    } else {
        target_hz
    };
    if enable_scoop && vib_offset_sec <= 0.0 && local_sec < PHRASE_SCOOP_DUR_SEC {
        let u = (local_sec / PHRASE_SCOOP_DUR_SEC).clamp(0.0, 1.0);
        let scoop_st = -PHRASE_SCOOP_SEMITONES * f32::midpoint(1.0, libm::cosf(u * PI));
        base_hz *= crate::fast_math::semitone_ratio(scoop_st);
    }
    let vib_time = local_sec + vib_offset_sec;
    let total_dur = note_dur_sec + vib_offset_sec;
    let base_bloom =
        if vibrato_st > 1.0e-5 && total_dur >= VIBRATO_MIN_NOTE_SEC && vib_time > VIBRATO_DELAY_SEC
        {
            let u = ((vib_time - VIBRATO_DELAY_SEC) / VIBRATO_BLOOM_SEC).clamp(0.0, 1.0);
            0.5 * (1.0 - libm::cosf(u * PI))
        } else {
            0.0
        };
    let glide_duck = if vib_offset_sec > 0.0
        && has_pitch_change
        && glide_dur_sec > 1.0e-4
        && local_sec < glide_dur_sec
    {
        let u = (local_sec / glide_dur_sec).clamp(0.0, 1.0);
        MELISMA_GLIDE_VIB_FLOOR + (1.0 - MELISMA_GLIDE_VIB_FLOOR) * u
    } else {
        1.0
    };
    let vib_env = base_bloom * glide_duck;
    let vib_sin = if vib_env > 1.0e-5 {
        let t_vib = vib_time - VIBRATO_DELAY_SEC;
        let rate_fm = if expressive {
            VIBRATO_RATE_FM_RAD * libm::sinf(TAU * VIBRATO_RATE_FM_HZ * t_vib)
        } else {
            0.0
        };
        libm::sinf(TAU * vib_rate_hz * t_vib + rate_fm)
    } else {
        0.0
    };
    let vib_mod_st = vibrato_st * vib_env * vib_sin;
    let vib_shimmer = if expressive {
        1.0 + VIBRATO_SHIMMER_GAIN_DEPTH * vib_env * vib_sin
    } else {
        1.0
    };
    let flutter_mult = if expressive {
        let fl = 0.52 * libm::sinf(TAU * 3.7 * global_sec + 0.4)
            + 0.31 * libm::sinf(TAU * 7.9 * global_sec + 1.7)
            + 0.17 * libm::sinf(TAU * 12.3 * global_sec + 2.9);
        (1.0 + MICRO_FLUTTER_RATIO * fl) * jitter_mult
    } else {
        1.0
    };
    let max_f0 = (NYQUIST_F0_FRAC * sr.max(ENGINE_MIN_SR_HZ)).min(MAX_F0_HZ);
    let inst_f0 = (base_hz * crate::fast_math::semitone_ratio(vib_mod_st) * flutter_mult)
        .clamp(MIN_F0_HZ, max_f0);
    (inst_f0, vib_shimmer)
}

const CV_LOCUS_WINDOW_SEC: f32 = 0.036;
const CV_LOCUS_WEIGHT: f32 = 0.72;
const LABIODENTAL_CV_LOCUS_WEIGHT: f32 = 0.62;
const DENTAL_CV_LOCUS_WEIGHT: f32 = 0.54;
const UNVOICED_FRIC_CV_LOCUS_WEIGHT: f32 = 0.42;
const LATERAL_CLEAR_CV_LOCUS_WEIGHT: f32 = 0.78;
const ONSET_GLIDE_LOCUS_WEIGHT: f32 = 0.74;
const ONSET_GLIDE_HOLD_SEC: f32 = 0.014;
const ONSET_GLIDE_RELEASE_SEC: f32 = 0.034;
const RHOTIC_GLIDE_HOLD_SEC: f32 = 0.020;
const RHOTIC_GLIDE_RELEASE_SEC: f32 = 0.042;
const GLIDE_CV_HOLD_FRAC: f32 = 0.25;
const VC_LOCUS_WINDOW_SEC: f32 = 0.036;

#[inline]
#[must_use]
const fn onset_cv_locus_weight(
    manner: ConsonantManner,
    place: ConsonantPlace,
    voiced: bool,
) -> f32 {
    match place {
        ConsonantPlace::LateralClear => LATERAL_CLEAR_CV_LOCUS_WEIGHT,
        ConsonantPlace::Labiodental if !voiced => LABIODENTAL_CV_LOCUS_WEIGHT,
        ConsonantPlace::Dental if !voiced => DENTAL_CV_LOCUS_WEIGHT,
        ConsonantPlace::Glottal => 0.0,
        _ if !voiced
            && matches!(
                manner,
                ConsonantManner::SibilantAlveolar
                    | ConsonantManner::SibilantPostalveolar
                    | ConsonantManner::FricativeSoft
                    | ConsonantManner::SibilantStopCluster
                    | ConsonantManner::Affricate
            ) =>
        {
            UNVOICED_FRIC_CV_LOCUS_WEIGHT
        }
        _ => CV_LOCUS_WEIGHT,
    }
}

/// Evaluates the instantaneous 5-formant vocal-tract target including diphthong trajectory,
/// post-onset CC/CCC sonorant glide (`62 ms` for retroflex `/ɹ/`), place-specific CV locus
/// (`0.62` upward `F2` sweep on `"Feel"`), and single/two-stage VC coda locus.
#[must_use]
pub(super) fn evaluate_coarticulated_target(
    local_sec: f32,
    timing: SyllableSegmentTiming,
    plan: &FormantSyllablePlan,
) -> FiveFormantTarget {
    let v_end = plan.offglide.unwrap_or(plan.nucleus);
    let glide_offset = onset_glide_duration_sec(plan.onset_glide);
    let vowel_start = timing.onset_sec + glide_offset;
    let vowel_span = (timing.coda_start_sec - vowel_start).max(0.02);
    let v_progress = ((local_sec - vowel_start) / vowel_span).clamp(0.0, 1.0);
    let dip_start = plan.diphthong_start_frac.clamp(0.20, 0.72);
    let dip_t = if plan.offglide.is_some() && v_progress > dip_start {
        let span = (DIPHTHONG_GLIDE_END_FRAC - dip_start).max(0.10);
        smoothstep(((v_progress - dip_start) / span).clamp(0.0, 1.0))
    } else {
        0.0
    };
    let mut target = plan.nucleus.lerp(v_end, dip_t);

    if let Some(glide_place) = plan.onset_glide {
        let (hold_s, rel_s) = if glide_place == ConsonantPlace::Retroflex {
            (RHOTIC_GLIDE_HOLD_SEC, RHOTIC_GLIDE_RELEASE_SEC)
        } else {
            (ONSET_GLIDE_HOLD_SEC, ONSET_GLIDE_RELEASE_SEC)
        };
        let hold_end = timing.onset_sec + hold_s;
        let rel_end = hold_end + rel_s;
        if local_sec < rel_end {
            let locus = glide_place.locus_f123(plan.nucleus);
            let gw = if local_sec <= hold_end {
                ONSET_GLIDE_LOCUS_WEIGHT
            } else {
                let u = ((local_sec - hold_end) / rel_s).clamp(0.0, 1.0);
                ONSET_GLIDE_LOCUS_WEIGHT * (1.0 - smoothstep(u))
            };
            for (dst, &loc_f) in target.freqs_hz.iter_mut().zip(&locus) {
                *dst += gw * (loc_f - *dst);
            }
        }
    }

    if let Some(onset) = plan.onset
        && timing.onset_sec > 0.0
    {
        let max_w = onset_cv_locus_weight(onset.manner, onset.place, onset.voiced);
        if max_w > 1.0e-4 {
            let locus = onset.place.locus_f123(plan.nucleus);
            let glide_start = if onset.place == ConsonantPlace::LateralClear {
                timing.onset_sec * LATERAL_CLEAR_HOLD_FRAC
            } else if onset.manner == ConsonantManner::LiquidGlide {
                timing.onset_sec * GLIDE_CV_HOLD_FRAC
            } else {
                timing.onset_sec
            };
            let glide_span = ((timing.onset_sec - glide_start) + CV_LOCUS_WINDOW_SEC).max(1.0e-4);
            let cv_w = if local_sec <= glide_start {
                max_w
            } else {
                let u = ((local_sec - glide_start) / glide_span).clamp(0.0, 1.0);
                max_w * (1.0 - smoothstep(u))
            };
            if cv_w > 1.0e-4 {
                for (dst, &loc_f) in target.freqs_hz.iter_mut().zip(&locus) {
                    *dst += cv_w * (loc_f - *dst);
                }
            }
        }
    }

    if let Some(coda) = plan.coda
        && timing.coda_sec > 0.0
    {
        let entry_cons = plan.pre_coda.unwrap_or(coda);
        let pre_start = (timing.coda_start_sec - VC_LOCUS_WINDOW_SEC).max(timing.onset_sec);
        if local_sec < timing.coda_start_sec {
            if local_sec > pre_start {
                let locus = entry_cons.place.locus_f123(v_end);
                let span = (timing.coda_start_sec - pre_start).max(1.0e-4);
                let vc_w =
                    entry_cons.place.vc_locus_blend() * smoothstep((local_sec - pre_start) / span);
                for (dst, &loc_f) in target.freqs_hz.iter_mut().zip(&locus) {
                    *dst += vc_w * (loc_f - *dst);
                }
            }
        } else if let Some(pre) = plan.pre_coda {
            let u = ((local_sec - timing.coda_start_sec) / timing.coda_sec).clamp(0.0, 1.0);
            let xfade = smoothstep(((u - (PRE_CODA_SPLIT_FRAC - 0.10)) / 0.20).clamp(0.0, 1.0));
            let loc_pre = pre.place.locus_f123(v_end);
            let loc_coda = coda.place.locus_f123(v_end);
            let vc_w =
                pre.place.vc_locus_blend() * (1.0 - xfade) + coda.place.vc_locus_blend() * xfade;
            for ((dst, &f_pre), &f_cod) in target.freqs_hz.iter_mut().zip(&loc_pre).zip(&loc_coda) {
                let loc_f = f_pre + xfade * (f_cod - f_pre);
                *dst += vc_w * (loc_f - *dst);
            }
        } else {
            let locus = coda.place.locus_f123(v_end);
            let vc_w = coda.place.vc_locus_blend();
            for (dst, &loc_f) in target.freqs_hz.iter_mut().zip(&locus) {
                *dst += vc_w * (loc_f - *dst);
            }
        }
    }
    target
}
