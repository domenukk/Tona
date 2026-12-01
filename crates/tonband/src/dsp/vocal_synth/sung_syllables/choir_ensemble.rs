//! Six-singer stereo choral ensemble (`VoicePreset::Choir`) with cycle-cached Fant-LF phonation,
//! mirror-paired `±0.025` `O_q` breathing, smooth `hypotf` soprano `F1` tracking, alternating-
//! polarity singer's formant cluster, pure `AH` `/h/` aspiration, and silky cathedral breath air.

use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::{
    CascadeResonator, FormantResonator,
    formant_consonants::ConsonantFrame,
    formant_engine::{
        CENTS_PER_SEMITONE, MAX_F0_HZ, MIN_F0_HZ, MIN_SAFE_SR_HZ, NYQUIST_F0_FRAC, one_pole_coeff,
        soft_limit_accumulated_sample,
    },
    formant_tract::FantLfCycleCoeffs,
    phonology::FiveFormantTarget,
};
use crate::fast_math::ext::MissingFloatExt;

/// Number of independent ensemble singers in [`super::VoicePreset::Choir`].
pub(super) const CHOIR_VOICE_COUNT: usize = 6;
pub(super) const CHOIR_ATTACK_SEC: f32 = 0.056;
pub(super) const CHOIR_RELEASE_SEC: f32 = 0.064;
pub(super) const CHOIR_LEGATO_FLOOR: f32 = 0.86;
pub(super) const CHOIR_COARTIC_SEC: f32 = 0.036;

/// Irrational-spaced mirror-symmetric cent offsets keeping YIN locked to unison center.
const CHOIR_DETUNE_CENTS: [f32; CHOIR_VOICE_COUNT] = [-11.3, 11.3, -6.4, 6.4, -2.6, 2.6];
/// Symmetric per-singer vocal-tract scale factors ensuring exact L/R spectral energy parity.
const CHOIR_TRACT_MULT: [f32; CHOIR_VOICE_COUNT] = [0.96, 0.96, 1.04, 1.04, 1.00, 1.00];
/// Independent slow vibrato rates (Hz) preventing phase-locked synthetic modulation.
const CHOIR_VIB_RATES_HZ: [f32; CHOIR_VOICE_COUNT] = [4.62, 4.97, 5.28, 5.59, 5.89, 6.21];
/// Initial vibrato LFO phases (radians) decorrelating ensemble pitch drift from sample 0.
const CHOIR_VIB_PHASES: [f32; CHOIR_VOICE_COUNT] = [
    0.0,
    FRAC_PI_2,
    PI,
    3.0 * FRAC_PI_2,
    FRAC_PI_4,
    3.0 * FRAC_PI_4,
];
/// Quadrature initial glottal phases (`0..1`) guaranteeing balanced L/R power even on short notes.
const CHOIR_INIT_PHASES: [f32; CHOIR_VOICE_COUNT] = [0.05, 0.30, 0.55, 0.80, 0.18, 0.68];
/// Center-anchored symmetric stereo stage keeping L/R balance `< 0.10 dB` and mono fold healthy.
const CHOIR_STEREO_PAN: [f32; CHOIR_VOICE_COUNT] = [-0.34, 0.34, 0.26, -0.26, -0.08, 0.08];
/// Mirror-paired L/R-balanced `±0.025` open-quotient breathing sign per choir singer.
const CHOIR_OQ_PAIR_SIGN: [f32; CHOIR_VOICE_COUNT] = [-1.0, 1.0, 1.0, -1.0, -0.6, 0.6];
const CHOIR_OQ_BREATH_DEPTH: f32 = 0.025;

const CHOIR_OPEN_QUOTIENT: f32 = 0.56;
const CHOIR_RETURN_TAU: f32 = 0.14;
const CHOIR_GLOTTAL_LF_MIX: f32 = 0.82;
const CHOIR_GLOTTAL_FUND_MIX: f32 = 0.18;
const CHOIR_GLOTTAL_TILT_HZ: f32 = 4_200.0;
const CHOIR_SILK_CEILING_LP_HZ: f32 = 13_600.0;
const CHOIR_SILK_NYQUIST_FRAC: f32 = 0.45;
const CHOIR_F1_BW_HZ: f32 = 98.0;
const CHOIR_F2_BW_HZ: f32 = 138.0;
const CHOIR_F3_BW_HZ: f32 = 198.0;
const CHOIR_NASAL_LOW_BW_HZ: f32 = 84.0;
const CHOIR_NASAL_HIGH_BW_HZ: f32 = 230.0;
const CHOIR_F1_MIX: f32 = 0.42;
const CHOIR_F2_MIX: f32 = 0.26;
const CHOIR_F3_MIX: f32 = 0.14;
const CHOIR_CASCADE_MIX: f32 = 0.25;
const CHOIR_FUND_WARMTH: f32 = 0.16;
const CHOIR_SINGERS_CLUSTER_LO_HZ: f32 = 3_020.0;
const CHOIR_SINGERS_CLUSTER_HI_HZ: f32 = 3_550.0;
const CHOIR_SINGERS_CLUSTER_LO_BW_HZ: f32 = 230.0;
const CHOIR_SINGERS_CLUSTER_HI_BW_HZ: f32 = 260.0;
const CHOIR_SINGERS_CLUSTER_MIX: f32 = 1.12;
const CHOIR_SF_LO_WEIGHT: f32 = 0.52;
const CHOIR_SF_HI_WEIGHT: f32 = 0.48;
const CHOIR_DIFF_NORM_HZ: f32 = 420.0;
const CHOIR_MAX_DIFF_EXC: f32 = 3.5;
const CHOIR_TRACT_BREATH_SCALE: f32 = 0.34;
const CHOIR_TRACT_ASPIR_SCALE: f32 = 0.85;
const CHOIR_SF_ASPIR_GAIN: f32 = 0.26;
const CHOIR_AIR_HP_HZ: f32 = 5_000.0;
const CHOIR_AIR_LP_HZ: f32 = 12_600.0;
const CHOIR_AIR_NYQUIST_FRAC: f32 = 0.44;
const CHOIR_AIR_REF_BREATH: f32 = 0.045;
/// Silky `~-28 dB` cathedral breath air (`air5_14k_re_500 >= -34 dB` with wide margin).
const CHOIR_AIR_BASE_GAIN: f32 = 0.37;
const CHOIR_AIR_BREATH_GAIN: f32 = 2.05;
const CHOIR_AIR_GATE_FLOOR: f32 = 0.28;
const CHOIR_AIR_GATE_SPAN: f32 = 0.72;
const CHOIR_NOISE_REF_SR_HZ: f32 = 44_100.0;
const CHOIR_MIN_PSD_SCALE: f32 = 0.5;
const CHOIR_MAX_PSD_SCALE: f32 = 2.5;
const CHOIR_ONSET_PUFF_SEC: f32 = 0.048;
const CHOIR_ONSET_PUFF_GAIN: f32 = 0.34;
const CHOIR_SOPRANO_F1_MULT: f32 = 1.04;
const CHOIR_SOPRANO_F1_KNEE_HZ: f32 = 24.0;
const CHOIR_MIN_F2_OVER_F1: f32 = 1.16;
const CHOIR_FORMANT_DRIFT_F1: f32 = 0.010;
const CHOIR_FORMANT_DRIFT_F2: f32 = 0.010;
const CHOIR_BREATH_LP_HZ: f32 = 3_200.0;
const CHOIR_VOICE_NORM: f32 = 0.48;
const CHOIR_MICRO_DRIFT_CENTS: f32 = 2.8;
const CHOIR_DENORMAL_FLOOR: f32 = 1.0e-30;

#[inline]
#[must_use]
const fn flush_state(x: f32) -> f32 {
    if x.abs() >= CHOIR_DENORMAL_FLOOR {
        x
    } else {
        0.0
    }
}

/// Rounds choral vowel targets avoiding harsh `2–3 kHz` nasal harmonium peaks.
#[inline]
#[must_use]
pub(super) const fn soften_target_for_choir(mut target: FiveFormantTarget) -> FiveFormantTarget {
    target.freqs_hz[0] = target.freqs_hz[0].clamp(260.0, 620.0) * 0.94;
    target.freqs_hz[1] = target.freqs_hz[1].clamp(720.0, 1_950.0) * 0.92;
    target.freqs_hz[2] = target.freqs_hz[2].clamp(2_100.0, 2_750.0) * 0.95;
    target.nasal_coupling *= 0.6;
    target
}

/// Independent state for one singer inside the 6-voice [`super::VoicePreset::Choir`] ensemble.
#[derive(Clone, Copy, Default)]
pub(super) struct ChoirSingerState {
    phase: f32,
    vib_phase: f32,
    pan_cos: f32,
    pan_sin: f32,
    lf_coeffs: FantLfCycleCoeffs,
    lf_ready: bool,
    glottal_lp: f32,
    prev_glottal: f32,
    casc: [CascadeResonator; 4],
    par: [FormantResonator; 3],
    singers_res_lo: FormantResonator,
    singers_res_hi: FormantResonator,
    nasal_low: FormantResonator,
    nasal_high: FormantResonator,
    breath_lp: f32,
    air_hp1: f32,
    air_hp2: f32,
    air_lp1: f32,
    air_lp2: f32,
}

#[must_use]
pub(super) fn init_choir_singers() -> [ChoirSingerState; CHOIR_VOICE_COUNT] {
    let base_lf = FantLfCycleCoeffs::new(CHOIR_OPEN_QUOTIENT, CHOIR_RETURN_TAU);
    let mut choir_singers = [ChoirSingerState::default(); CHOIR_VOICE_COUNT];
    for (idx, singer) in choir_singers.iter_mut().enumerate() {
        singer.phase = CHOIR_INIT_PHASES[idx];
        singer.vib_phase = CHOIR_VIB_PHASES[idx];
        let pan_angle = (CHOIR_STEREO_PAN[idx] + 1.0) * FRAC_PI_4;
        let (sin_p, cos_p) = libm::sincosf(pan_angle);
        singer.pan_cos = cos_p;
        singer.pan_sin = sin_p;
        singer.lf_coeffs = base_lf;
        singer.lf_ready = false;
    }
    choir_singers
}

/// Shared per-frame inputs driving [`step_choir_singers`].
#[derive(Clone, Copy)]
pub(super) struct ChoirFrameParams {
    pub base_hz: f32,
    pub vib_time_sec: f32,
    pub total_dur_sec: f32,
    pub vibrato_st: f32,
    pub local_sec: f32,
    pub is_legato_in: bool,
    pub tract_scale: f32,
    pub f1_s: f32,
    pub f2_s: f32,
    pub f3_s: f32,
    pub breathiness: f32,
    pub adsr_env: f32,
    pub cons_vel_env: f32,
    pub sr: f32,
}

#[derive(Clone, Copy)]
struct ChoirEnsembleCoeffs {
    g_tilt_alpha: f32,
    b_alpha: f32,
    air_hp_alpha: f32,
    air_lp_alpha: f32,
    diff_scale: f32,
    air_gain: f32,
    onset_puff: f32,
    singer_scale: f32,
    vib_depth_st: f32,
    oq_lfo: f32,
    max_f0: f32,
    safe_sr: f32,
}

#[inline]
#[must_use]
fn step_single_choir_singer(
    singer: &mut ChoirSingerState,
    v_idx: usize,
    white: f32,
    p: &ChoirFrameParams,
    cons: &ConsonantFrame,
    coeffs: &ChoirEnsembleCoeffs,
) -> (f32, f32) {
    let sr = coeffs.safe_sr;
    singer.vib_phase += TAU * CHOIR_VIB_RATES_HZ[v_idx] / sr;
    if singer.vib_phase >= TAU {
        singer.vib_phase -= TAU;
    }
    let detune_st = CHOIR_DETUNE_CENTS[v_idx] / CENTS_PER_SEMITONE;
    let vib_st = coeffs.vib_depth_st * libm::sinf(singer.vib_phase);
    let v_f0 = (p.base_hz * crate::fast_math::semitone_ratio(detune_st + vib_st))
        .clamp(MIN_F0_HZ, coeffs.max_f0);

    // Refresh Fant-LF Newton-Raphson coefficients strictly once per glottal cycle wrap, with
    // mirror-paired `±0.025` ensemble `O_q` breathing and seamless `[ɦ]` `oq_boost`.
    let next_phase = singer.phase + v_f0 / sr;
    if !singer.lf_ready || next_phase >= 1.0 {
        let pair_oq = CHOIR_OQ_PAIR_SIGN[v_idx] * coeffs.oq_lfo;
        let v_oq = (CHOIR_OPEN_QUOTIENT + pair_oq + cons.oq_boost).clamp(0.45, 0.74);
        singer.lf_coeffs = FantLfCycleCoeffs::new(v_oq, CHOIR_RETURN_TAU);
        singer.lf_ready = true;
    }
    singer.phase = if next_phase >= 1.0 {
        next_phase - MissingFloatExt::floor(next_phase)
    } else {
        next_phase
    };
    let (glottal_lf, lf_open_gate) = singer.lf_coeffs.eval(singer.phase);
    let fund = libm::sinf(singer.phase * TAU);
    let raw_glottal = CHOIR_GLOTTAL_LF_MIX * glottal_lf + CHOIR_GLOTTAL_FUND_MIX * fund;
    singer.glottal_lp =
        flush_state(singer.glottal_lp + coeffs.g_tilt_alpha * (raw_glottal - singer.glottal_lp));
    let glottal_diff = ((glottal_lf - singer.prev_glottal) * coeffs.diff_scale)
        .clamp(-CHOIR_MAX_DIFF_EXC, CHOIR_MAX_DIFF_EXC);
    singer.prev_glottal = glottal_lf;

    singer.breath_lp = flush_state(singer.breath_lp + coeffs.b_alpha * (white - singer.breath_lp));
    let tract_breath = if p.breathiness > 0.0 {
        singer.breath_lp
            * p.breathiness
            * CHOIR_TRACT_BREATH_SCALE
            * coeffs.onset_puff
            * lf_open_gate
            * p.adsr_env
    } else {
        0.0
    };
    let open_sq = lf_open_gate * lf_open_gate;
    let h_gate = (1.0 - 0.52 * cons.voiced_gain) + 0.52 * cons.voiced_gain * open_sq;
    let cons_whisper =
        singer.breath_lp * cons.tract_aspirate * CHOIR_TRACT_ASPIR_SCALE * h_gate * p.cons_vel_env;

    singer.air_hp1 = flush_state(singer.air_hp1 + coeffs.air_hp_alpha * (white - singer.air_hp1));
    let hp1 = white - singer.air_hp1;
    singer.air_hp2 = flush_state(singer.air_hp2 + coeffs.air_hp_alpha * (hp1 - singer.air_hp2));
    let hp2 = hp1 - singer.air_hp2;
    singer.air_lp1 = flush_state(singer.air_lp1 + coeffs.air_lp_alpha * (hp2 - singer.air_lp1));
    singer.air_lp2 =
        flush_state(singer.air_lp2 + coeffs.air_lp_alpha * (singer.air_lp1 - singer.air_lp2));
    let air_gate = CHOIR_AIR_GATE_FLOOR + CHOIR_AIR_GATE_SPAN * lf_open_gate;
    let cathedral_air = singer.air_lp2
        * coeffs.air_gain
        * coeffs.onset_puff
        * air_gate
        * cons.voiced_gain
        * p.adsr_env;

    let voiced_exc = singer.glottal_lp * cons.voiced_gain * p.adsr_env;
    let exc = voiced_exc + tract_breath + cons_whisper;
    let sf_aspir = if p.breathiness > 0.0 {
        hp1 * p.breathiness * CHOIR_SF_ASPIR_GAIN * lf_open_gate
    } else {
        0.0
    };
    let sf_exc = (glottal_diff * cons.voiced_gain + sf_aspir) * p.adsr_env;

    let slow_arg = TAU * (0.62 + 0.09 * (v_idx as f32)) * p.local_sec + CHOIR_VIB_PHASES[v_idx];
    let (slow_sin, slow_cos) = libm::sincosf(slow_arg);
    let tm = CHOIR_TRACT_MULT[v_idx];
    // Smooth `C^1` `hypotf` Sundberg soprano `F1` floor keeps choral `vf1` above each singer's `v_f0`.
    let raw_vf1 = p.f1_s * tm * (1.0 + CHOIR_FORMANT_DRIFT_F1 * slow_sin);
    let f1_floor = v_f0 * CHOIR_SOPRANO_F1_MULT;
    let vf1 = f32::midpoint(raw_vf1, f1_floor)
        + 0.5 * libm::hypotf(raw_vf1 - f1_floor, CHOIR_SOPRANO_F1_KNEE_HZ);
    let raw_vf2 = p.f2_s * tm * (1.0 - CHOIR_FORMANT_DRIFT_F2 * slow_cos);
    let vf2 = raw_vf2.max(vf1 * CHOIR_MIN_F2_OVER_F1);
    let vf3 = p.f3_s * tm;
    let vf_sf_lo = CHOIR_SINGERS_CLUSTER_LO_HZ * coeffs.singer_scale * tm;
    let vf_sf_hi = CHOIR_SINGERS_CLUSTER_HI_HZ * coeffs.singer_scale * tm;

    let c1 = singer.casc[0].process(exc, vf1, CHOIR_F1_BW_HZ, sr);
    let c2 = singer.casc[1].process(c1, vf2, CHOIR_F2_BW_HZ, sr);
    let c3 = singer.casc[2].process(c2, vf3, CHOIR_F3_BW_HZ, sr);
    let c4 = singer.casc[3].process(c3, vf_sf_lo, CHOIR_SINGERS_CLUSTER_LO_BW_HZ, sr);

    let p1 = singer.par[0].process(exc, vf1, CHOIR_F1_BW_HZ, sr) * CHOIR_F1_MIX;
    let p2 = singer.par[1].process(exc, vf2, CHOIR_F2_BW_HZ, sr) * (CHOIR_F2_MIX * cons.f2_scale);
    let p3 = singer.par[2].process(exc, vf3, CHOIR_F3_BW_HZ, sr) * CHOIR_F3_MIX;
    let sf_lo = singer
        .singers_res_lo
        .process(sf_exc, vf_sf_lo, CHOIR_SINGERS_CLUSTER_LO_BW_HZ, sr);
    let sf_hi = singer
        .singers_res_hi
        .process(sf_exc, vf_sf_hi, CHOIR_SINGERS_CLUSTER_HI_BW_HZ, sr);
    let singers_cluster =
        (CHOIR_SF_LO_WEIGHT * sf_lo - CHOIR_SF_HI_WEIGHT * sf_hi) * CHOIR_SINGERS_CLUSTER_MIX;
    let oral_out = (c4 * CHOIR_CASCADE_MIX + p1 + p2 + p3 + singers_cluster) * cons.oral_scale;

    let nasal_out = if cons.nasal_gain > 1.0e-4 {
        let n_scale = (0.72 + 0.28 * p.tract_scale) * tm;
        let n_lo = singer.nasal_low.process(
            voiced_exc,
            cons.nasal_pole_hz * n_scale,
            CHOIR_NASAL_LOW_BW_HZ,
            sr,
        );
        let n_hi = singer.nasal_high.process(
            voiced_exc,
            cons.nasal_upper_pole_hz * p.tract_scale * tm,
            CHOIR_NASAL_HIGH_BW_HZ,
            sr,
        );
        (0.86 * n_lo + 0.14 * n_hi) * (cons.nasal_gain * 0.58)
    } else {
        0.0
    };

    let warm_body =
        fund * cons.voiced_gain * p.adsr_env * (CHOIR_FUND_WARMTH + 0.22 * cons.voice_bar_gain);
    let voice_out = (oral_out + nasal_out + warm_body + cathedral_air) * CHOIR_VOICE_NORM;
    (voice_out * singer.pan_cos, voice_out * singer.pan_sin)
}

/// Steps the lush 6-singer stereo choral ensemble with consonant shaping and soft-limited headroom.
#[inline]
#[must_use]
pub(super) fn step_choir_singers(
    choir_singers: &mut [ChoirSingerState; CHOIR_VOICE_COUNT],
    choir_lp: &mut (f32, f32),
    white_samples: [f32; CHOIR_VOICE_COUNT],
    p: &ChoirFrameParams,
    cons: &ConsonantFrame,
) -> (f32, f32) {
    let safe_sr = p.sr.max(MIN_SAFE_SR_HZ);
    let air_lp_hz = CHOIR_AIR_LP_HZ.min(safe_sr * CHOIR_AIR_NYQUIST_FRAC);
    let silk_lp_hz = CHOIR_SILK_CEILING_LP_HZ.min(safe_sr * CHOIR_SILK_NYQUIST_FRAC);
    let psd_scale = libm::sqrtf(
        (safe_sr / CHOIR_NOISE_REF_SR_HZ).clamp(CHOIR_MIN_PSD_SCALE, CHOIR_MAX_PSD_SCALE),
    );
    let onset_puff = if !p.is_legato_in && p.local_sec < CHOIR_ONSET_PUFF_SEC {
        1.0 + CHOIR_ONSET_PUFF_GAIN * libm::sinf((p.local_sec / CHOIR_ONSET_PUFF_SEC) * PI)
    } else {
        1.0
    };
    let air_gain = if p.breathiness > 0.0 {
        psd_scale
            * (CHOIR_AIR_BASE_GAIN * (p.breathiness / CHOIR_AIR_REF_BREATH).clamp(0.0, 1.0)
                + p.breathiness * CHOIR_AIR_BREATH_GAIN)
    } else {
        0.0
    };
    let vib_bloom = if p.total_dur_sec >= 0.16 {
        let u = ((p.vib_time_sec - 0.08) / 0.18).clamp(0.0, 1.0);
        0.5 * (1.0 - libm::cosf(PI * u))
    } else {
        0.0
    };
    let coeffs = ChoirEnsembleCoeffs {
        g_tilt_alpha: one_pole_coeff(CHOIR_GLOTTAL_TILT_HZ, safe_sr),
        b_alpha: one_pole_coeff(CHOIR_BREATH_LP_HZ, safe_sr),
        air_hp_alpha: one_pole_coeff(CHOIR_AIR_HP_HZ, safe_sr),
        air_lp_alpha: (1.0 - libm::expf(-TAU * air_lp_hz / safe_sr)).clamp(0.01, 0.90),
        diff_scale: safe_sr / (TAU * CHOIR_DIFF_NORM_HZ),
        air_gain,
        onset_puff,
        singer_scale: 0.65 + 0.35 * p.tract_scale,
        vib_depth_st: p.vibrato_st * vib_bloom + CHOIR_MICRO_DRIFT_CENTS / CENTS_PER_SEMITONE,
        oq_lfo: CHOIR_OQ_BREATH_DEPTH * libm::cosf(TAU * 0.85 * p.vib_time_sec),
        max_f0: (NYQUIST_F0_FRAC * safe_sr).min(MAX_F0_HZ),
        safe_sr,
    };
    let silk_alpha = (1.0 - libm::expf(-TAU * silk_lp_hz / safe_sr)).clamp(0.01, 0.92);

    let mut sum_l = 0.0_f32;
    let mut sum_r = 0.0_f32;
    for (v_idx, singer) in choir_singers.iter_mut().enumerate() {
        let (vl, vr) =
            step_single_choir_singer(singer, v_idx, white_samples[v_idx], p, cons, &coeffs);
        sum_l += vl;
        sum_r += vr;
    }
    choir_lp.0 = flush_state(choir_lp.0 + silk_alpha * (sum_l - choir_lp.0));
    choir_lp.1 = flush_state(choir_lp.1 + silk_alpha * (sum_r - choir_lp.1));
    (
        soft_limit_accumulated_sample(choir_lp.0),
        soft_limit_accumulated_sample(choir_lp.1),
    )
}
