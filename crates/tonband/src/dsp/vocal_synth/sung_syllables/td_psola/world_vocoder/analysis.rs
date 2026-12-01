//! Sample-rate-invariant `CheapTrick` + 24 kHz-decimated Markel-Gray all-pole vocal-tract
//! analysis, vocal-fry envelope healing, and sub-sample `D4C` inter-period aperiodicity estimation.

use alloc::vec::Vec;

use super::{
    AnalyzedFrame, FftScratch, LOG_MAG_CLAMP_MAX, LOG_MAG_CLAMP_MIN, POWER_SPECTRUM_FLOOR,
    PhraseArticulation, WorldPhraseInputs,
};
use crate::dsp::{
    microfft_wrapper::{Complex, FftImpl},
    vocal_synth::sung_syllables::td_psola::psola::sample_linear,
};

const MIN_ANALYSIS_F0_HZ: f32 = 75.0;
const MAX_ANALYSIS_F0_HZ: f32 = 500.0;
const CHEAPTRICK_WINDOW_PERIODS: f32 = 1.5;
const MIN_WINDOW_HALF_SAMPLES: usize = 12;
/// Exact Morise (2015) Step-2 linear power smoothing half-width (`f0 / 3`, total width `2 * f0 / 3`).
const SMOOTH_F0_HALF_WIDTH_FRAC: f32 = 1.0 / 3.0;
const CHEAPTRICK_Q0: f32 = 1.18;
const CHEAPTRICK_Q1: f32 = -0.09;
const SINC_SMALL_ARG: f32 = 1.0e-5;

const TARGET_LPC_SR_HZ: f32 = 24_000.0;
const MAX_LPC_DECIM: usize = 4;
const LPC_DECIM_AA_CUTOFF_HZ: f32 = 10_800.0;
const MAX_LPC_ORDER: usize = 28;
const MIN_LPC_ORDER: usize = 16;
const LPC_ORDER_PER_KHZ: f32 = 0.92;
const LPC_WINDOW_HALF_SEC: f32 = 0.018;
const LPC_PREEMPH_CORNER_HZ: f32 = 180.0;
const LPC_BW_EXPANSION_HZ: f32 = 80.0;
const LPC_DIAG_LOAD: f64 = 1.000_5;
const MAX_REFLECTION_MAG: f64 = 0.994;
const MIN_LPC_ENERGY: f64 = 1.0e-14;
const MIN_LPC_DENOM_MAG: f32 = 1.0e-6;
const LPC_ALIGN_MIN_HZ: f32 = 180.0;
const LPC_ALIGN_MAX_HZ: f32 = 4_600.0;

const SPEECH_BAND_CUTOFF_HZ: f32 = 11_400.0;
const NYQUIST_SAFE_FRAC: f32 = 0.465;
const SPEECH_BAND_ROLLOFF_HZ: f32 = 1_100.0;
const SPEECH_STOPBAND_ATTEN_LOG: f32 = -9.0;
const SUB_F0_HP_FRAC: f32 = 0.65;
const SUB_F0_HP_ATTEN_LOG: f32 = -7.5;
const HYBRID_ALLPOLE_WEIGHT: f32 = 0.80;
/// Smoothly tapers all-pole contribution into pure `CheapTrick` above `3.1 kHz`.
const ALLPOLE_TAPER_START_HZ: f32 = 3_100.0;
const ALLPOLE_TAPER_SPAN_HZ: f32 = 2_000.0;
const SINGING_WARMTH_START_HZ: f32 = 3_400.0;
const SINGING_WARMTH_SPAN_HZ: f32 = 6_600.0;
const SINGING_WARMTH_ATTEN_LOG: f32 = -0.24;

const FRY_SMOOTH_MODAL_THRESH: f32 = 0.55;
const FRY_ANCHOR_MODAL_MIN: f32 = 0.62;
const FRY_SMOOTH_VOICED_MIN: f32 = 0.28;
const FRY_SMOOTH_CENTER_W: f32 = 0.46;
const FRY_SMOOTH_SIDE_W: f32 = 0.27;

const AP_WINDOW_PERIODS: f32 = 1.15;
const AP_SEARCH_PERIOD_FRAC: f32 = 0.14;
const AP_NEIGHBOR_SEARCH_MIN: isize = 2;
const AP_NEIGHBOR_SEARCH_MAX: isize = 96;
const AP_RESIDUAL_VAR_NORM: f32 = 2.0 / 3.0;
const AP_BAND_SMOOTH_HZ: f32 = 380.0;
const AP_MIN_VOICED_GATE: f32 = 0.12;
const AP_MAX_RAW: f32 = 0.99;
const AP_HP_START_HZ: f32 = 580.0;
const AP_HP_SPAN_HZ: f32 = 1_250.0;
const AP_LOW_MID_CUTOFF_HZ: f32 = 2_400.0;
const AP_HIGH_MID_CUTOFF_HZ: f32 = 4_000.0;
const AP_LOW_MID_CAP: f32 = 0.36;
const AP_ASPIRATED_CAP: f32 = 0.84;
const AP_ASPIRATED_CORR_HI: f32 = 0.65;
const AP_ASPIRATED_CORR_SPAN: f32 = 0.35;
const AP_HIGH_MID_CAP: f32 = 0.86;
const AP_TOP_CAP: f32 = 0.985;
const AP_FALLBACK_START_HZ: f32 = 3_200.0;
const AP_FALLBACK_SPAN_HZ: f32 = 8_000.0;
const AP_FALLBACK_MAX: f32 = 0.65;

#[must_use]
pub(super) fn analyze_all_frames<F: FftImpl>(
    inputs: &WorldPhraseInputs<'_>,
    hop: usize,
    scratch: &mut FftScratch,
) -> Vec<AnalyzedFrame> {
    let n_src = inputs.src.len();
    let n_frames = (n_src.saturating_sub(1)) / hop + 1;
    let mut frames = Vec::with_capacity(n_frames);
    let safe_med_f0 = inputs.med_f0.clamp(MIN_ANALYSIS_F0_HZ, MAX_ANALYSIS_F0_HZ);
    let decim = (libm::roundf(inputs.sr / TARGET_LPC_SR_HZ) as usize).clamp(1, MAX_LPC_DECIM);
    let lpc_src_cow = if decim > 1 {
        Some(super::super::super::zero_phase_one_pole_lp(
            inputs.src,
            LPC_DECIM_AA_CUTOFF_HZ,
            inputs.sr,
        ))
    } else {
        None
    };
    let lpc_src = lpc_src_cow.as_deref().unwrap_or(inputs.src);

    for f_idx in 0..n_frames {
        let center = (f_idx * hop).min(n_src - 1);
        let modal = inputs.modal_curve.get(center).copied().unwrap_or(1.0);
        let in_vowel = inputs.articulation == PhraseArticulation::MelismaOnly
            || inputs.vowel_run_id.get(center).is_some_and(|&id| id > 0);
        let voiced = if in_vowel {
            1.0
        } else {
            inputs
                .voiced_gate
                .get(center)
                .copied()
                .unwrap_or(0.0)
                .max(modal)
        };
        let local_f0 = if modal >= FRY_SMOOTH_MODAL_THRESH {
            inputs
                .f0_curve
                .get(center)
                .copied()
                .unwrap_or(safe_med_f0)
                .clamp(MIN_ANALYSIS_F0_HZ, MAX_ANALYSIS_F0_HZ)
        } else {
            safe_med_f0
        };
        let (log_mag, rms) = analyze_cheaptrick_frame::<F>(
            inputs.src,
            lpc_src,
            (inputs.sr, decim),
            (center, local_f0),
            scratch,
        );
        let aperiodicity = analyze_aperiodicity_frame::<F>(
            inputs.src,
            inputs.sr,
            (center, local_f0, voiced),
            scratch,
        );
        frames.push(AnalyzedFrame {
            log_mag,
            aperiodicity,
            rms,
            voiced,
            modal,
        });
    }
    heal_fry_envelopes(&mut frames);
    frames
}

/// Replaces vocal-fry / period-doubled spectral envelopes with smooth modal anchor interpolation
/// (falling back to single-buffer 3-frame smoothing if no high-modal anchor exists).
fn heal_fry_envelopes(frames: &mut [AnalyzedFrame]) {
    if frames.len() < 3 {
        return;
    }
    let bins = frames[0].log_mag.len();
    let first_clean = frames
        .iter()
        .position(|f| f.voiced >= FRY_SMOOTH_VOICED_MIN && f.modal >= FRY_ANCHOR_MODAL_MIN);
    if let Some(first_anchor) = first_clean {
        let mut prev_anchor = first_anchor;
        for idx in 0..frames.len() {
            if frames[idx].voiced < FRY_SMOOTH_VOICED_MIN {
                continue;
            }
            if frames[idx].modal >= FRY_ANCHOR_MODAL_MIN {
                prev_anchor = idx;
                continue;
            }
            let next_anchor = (idx + 1..frames.len()).find(|&j| {
                frames[j].voiced >= FRY_SMOOTH_VOICED_MIN && frames[j].modal >= FRY_ANCHOR_MODAL_MIN
            });
            let blend_fry = (frames[idx].modal / FRY_ANCHOR_MODAL_MIN).clamp(0.0, 1.0);
            for b in 0..bins {
                let clean_v = if let Some(na) = next_anchor {
                    let span = (na - prev_anchor).max(1) as f32;
                    let t = ((idx.saturating_sub(prev_anchor)) as f32 / span).clamp(0.0, 1.0);
                    frames[prev_anchor].log_mag[b]
                        + t * (frames[na].log_mag[b] - frames[prev_anchor].log_mag[b])
                } else {
                    frames[prev_anchor].log_mag[b]
                };
                frames[idx].log_mag[b] = clean_v * (1.0 - 0.35 * blend_fry)
                    + frames[idx].log_mag[b] * (0.35 * blend_fry);
            }
        }
        return;
    }

    let mut prev_orig = frames[0].log_mag.clone();
    let mut cur_orig = Vec::with_capacity(bins);
    for idx in 1..(frames.len() - 1) {
        cur_orig.clear();
        cur_orig.extend_from_slice(&frames[idx].log_mag);
        if frames[idx].voiced >= FRY_SMOOTH_VOICED_MIN
            && frames[idx].modal < FRY_SMOOTH_MODAL_THRESH
            && frames[idx - 1].voiced >= FRY_SMOOTH_VOICED_MIN
            && frames[idx + 1].voiced >= FRY_SMOOTH_VOICED_MIN
        {
            for b in 0..bins {
                frames[idx].log_mag[b] = FRY_SMOOTH_SIDE_W
                    * (prev_orig[b] + frames[idx + 1].log_mag[b])
                    + FRY_SMOOTH_CENTER_W * cur_orig[b];
            }
        }
        core::mem::swap(&mut prev_orig, &mut cur_orig);
    }
}

fn boxcar_smooth_fractional_in_place(data: &mut [f32], rad_bins: f32, prefix: &mut [f32]) {
    let n = data.len();
    let rad_ceil = (libm::ceilf(rad_bins) as usize).clamp(1, (n / 4).max(1));
    let ext_len = n + 2 * rad_ceil;
    if n <= 2 || prefix.len() <= ext_len + 2 {
        return;
    }
    prefix[0] = 0.0;
    let mut idx = 0_usize;
    for k in (1..=rad_ceil).rev() {
        prefix[idx + 1] = prefix[idx] + data[k.min(n - 1)];
        idx += 1;
    }
    for &v in data.iter() {
        prefix[idx + 1] = prefix[idx] + v;
        idx += 1;
    }
    for k in 0..=rad_ceil {
        let mirror = (n - 2).saturating_sub(k);
        prefix[idx + 1] = prefix[idx] + data[mirror];
        idx += 1;
    }

    let r = rad_bins.clamp(0.5, rad_ceil as f32);
    let inv_width = 1.0 / (2.0 * r);
    for (i, slot) in data.iter_mut().enumerate() {
        let center = (i + rad_ceil) as f32 + 0.5;
        let lo = center - r;
        let hi = center + r;
        let lo_i = lo as usize;
        let hi_i = hi as usize;
        let lo_v = prefix[lo_i] + (lo - lo_i as f32) * (prefix[lo_i + 1] - prefix[lo_i]);
        let hi_v = prefix[hi_i] + (hi - hi_i as f32) * (prefix[hi_i + 1] - prefix[hi_i]);
        *slot = ((hi_v - lo_v) * inv_width).max(POWER_SPECTRUM_FLOOR);
    }
}

#[must_use]
fn analyze_cheaptrick_frame<F: FftImpl>(
    src: &[f32],
    lpc_src: &[f32],
    (sr, decim): (f32, usize),
    (center, f0): (usize, f32),
    scratch: &mut FftScratch,
) -> (Vec<f32>, f32) {
    let n_fft = F::SIZE;
    let half_n = n_fft / 2;
    let max_half = (half_n - 1).max(MIN_WINDOW_HALF_SAMPLES);
    let half_len = (libm::roundf(CHEAPTRICK_WINDOW_PERIODS * sr / f0) as usize)
        .clamp(MIN_WINDOW_HALF_SAMPLES, max_half);
    let win_len = (2 * half_len + 1).min(n_fft);

    scratch.buf_a.fill(Complex::new(0.0, 0.0));
    let mut win_energy = 0.0_f32;
    let mut sig_energy = 0.0_f32;
    let last_src = (src.len() - 1) as isize;
    let inv_half = core::f32::consts::PI / (half_len as f32);
    for (k, slot) in scratch.buf_a.iter_mut().enumerate().take(win_len) {
        let rel = (k as isize) - (half_len as isize);
        let w = f32::midpoint(1.0, libm::cosf((rel as f32) * inv_half));
        let w2 = w * w;
        win_energy += w2;
        let idx = ((center as isize) + rel).clamp(0, last_src) as usize;
        let s = src[idx];
        sig_energy += s * s * w2;
        *slot = Complex::new(s * w, 0.0);
    }
    let frame_rms = libm::sqrtf(sig_energy / win_energy.max(POWER_SPECTRUM_FLOOR));
    let norm = 1.0 / libm::sqrtf(win_energy.max(POWER_SPECTRUM_FLOOR));
    for c in &mut scratch.buf_a[..win_len] {
        c.re *= norm;
    }
    F::forward(&mut scratch.buf_a);

    for (b, slot) in scratch.power.iter_mut().enumerate().take(half_n + 1) {
        let c = scratch.buf_a[b];
        *slot = (c.re * c.re + c.im * c.im).max(POWER_SPECTRUM_FLOOR);
    }

    let bin_hz = sr / (n_fft as f32);
    let rad_bins = (f0 * SMOOTH_F0_HALF_WIDTH_FRAC) / bin_hz;
    boxcar_smooth_fractional_in_place(&mut scratch.power, rad_bins, &mut scratch.prefix);

    for (b, &p) in scratch.power.iter().enumerate().take(half_n + 1) {
        scratch.buf_a[b] = Complex::new(0.5 * libm::logf(p.max(POWER_SPECTRUM_FLOOR)), 0.0);
    }
    for b in 1..half_n {
        scratch.buf_a[n_fft - b] = scratch.buf_a[b];
    }
    F::inverse(&mut scratch.buf_a);

    for (q, bin) in scratch
        .buf_a
        .iter_mut()
        .enumerate()
        .take(half_n + 1)
        .skip(1)
    {
        let cycles = f0 * (q as f32) / sr;
        let weight = if cycles >= 1.0 {
            0.0
        } else {
            let arg = core::f32::consts::PI * cycles;
            let l_sinc = if arg > SINC_SMALL_ARG {
                libm::sinf(arg) / arg
            } else {
                1.0
            };
            let l_comp =
                CHEAPTRICK_Q0 + 2.0 * CHEAPTRICK_Q1 * libm::cosf(core::f32::consts::TAU * cycles);
            l_sinc * l_comp
        };
        bin.re *= weight;
        bin.im = 0.0;
    }
    scratch.buf_a[0].im = 0.0;
    for q in 1..half_n {
        scratch.buf_a[n_fft - q] = Complex::new(scratch.buf_a[q].re, 0.0);
    }
    F::forward(&mut scratch.buf_a);

    let mut ct_log_mag: Vec<f32> = (0..=half_n)
        .map(|b| {
            scratch.buf_a[b]
                .re
                .clamp(LOG_MAG_CLAMP_MIN, LOG_MAG_CLAMP_MAX)
        })
        .collect();
    blend_allpole_log_mag::<F>(lpc_src, (sr, decim), (center, f0), scratch, &mut ct_log_mag);
    (ct_log_mag, frame_rms)
}

fn blend_allpole_log_mag<F: FftImpl>(
    lpc_src: &[f32],
    (sr, decim): (f32, usize),
    (center, local_f0): (usize, f32),
    scratch: &mut FftScratch,
    ct_log_mag: &mut [f32],
) {
    let sr_lpc = sr / (decim as f32);
    let order = (libm::roundf(sr_lpc * 0.001 * LPC_ORDER_PER_KHZ) as usize)
        .clamp(MIN_LPC_ORDER, MAX_LPC_ORDER);
    let half =
        (libm::roundf(LPC_WINDOW_HALF_SEC * sr_lpc) as usize).max(order + MIN_WINDOW_HALF_SAMPLES);
    let win_len = 2 * half + 1;
    let last_src = (lpc_src.len() - 1) as isize;
    let inv_len = core::f32::consts::TAU / (win_len as f32);
    let preemph = libm::expf(-core::f32::consts::TAU * LPC_PREEMPH_CORNER_HZ / sr_lpc);

    scratch.xw.clear();
    let mut win_energy = 0.0_f64;
    for k in 0..win_len {
        let rel_src = ((k as isize) - (half as isize)) * (decim as isize);
        let idx = ((center as isize) + rel_src).clamp(0, last_src) as usize;
        let prev_idx = idx.saturating_sub(decim);
        let pre = if k == 0 {
            lpc_src[idx]
        } else {
            lpc_src[idx] - preemph * lpc_src[prev_idx]
        };
        let w = 0.5 * (1.0 - libm::cosf((k as f32) * inv_len));
        win_energy += f64::from(w) * f64::from(w);
        scratch.xw.push(pre * w);
    }

    let bw_scale = core::f64::consts::TAU * f64::from(LPC_BW_EXPANSION_HZ) / f64::from(sr_lpc);
    let mut r = [0.0_f64; MAX_LPC_ORDER + 1];
    for (lag, r_slot) in r.iter_mut().enumerate().take(order + 1) {
        let mut acc = 0.0_f64;
        for i in 0..(win_len - lag) {
            acc += f64::from(scratch.xw[i]) * f64::from(scratch.xw[i + lag]);
        }
        let bw_arg = bw_scale * (lag as f64);
        *r_slot = acc * libm::exp(-0.5 * bw_arg * bw_arg);
    }
    r[0] *= LPC_DIAG_LOAD;
    if r[0] <= MIN_LPC_ENERGY {
        apply_band_edge_rolloffs(ct_log_mag, sr, local_f0);
        return;
    }

    let mut a = [0.0_f64; MAX_LPC_ORDER + 1];
    let mut a_prev = [0.0_f64; MAX_LPC_ORDER + 1];
    a[0] = 1.0;
    let mut err = r[0];
    for k in 1..=order {
        let mut acc = r[k];
        for j in 1..k {
            acc += a[j] * r[k - j];
        }
        let rc = (-acc / err.max(MIN_LPC_ENERGY)).clamp(-MAX_REFLECTION_MAG, MAX_REFLECTION_MAG);
        a_prev[..k].copy_from_slice(&a[..k]);
        for j in 1..k {
            a[j] = a_prev[j] + rc * a_prev[k - j];
        }
        a[k] = rc;
        err *= 1.0 - rc * rc;
        if err <= MIN_LPC_ENERGY {
            break;
        }
    }

    let gain = libm::sqrt(err.max(MIN_LPC_ENERGY) / win_energy.max(MIN_LPC_ENERGY)) as f32;
    let bin_hz = sr / (F::SIZE as f32);
    let omega_floor = core::f32::consts::TAU * MIN_ANALYSIS_F0_HZ / sr_lpc;
    let mut diff_sum = 0.0_f32;
    let mut diff_cnt = 0_usize;

    for (b, &ct_v) in ct_log_mag.iter().enumerate() {
        let freq = (b as f32) * bin_hz;
        if freq < ALLPOLE_TAPER_START_HZ + ALLPOLE_TAPER_SPAN_HZ {
            let omega_lpc = core::f32::consts::TAU * freq / sr_lpc;
            let (sin_step, cos_step) = libm::sincosf(omega_lpc);
            let (mut s_k, mut c_k) = (sin_step, cos_step);
            let (mut re_a, mut im_a) = (1.0_f32, 0.0_f32);
            for &ak in a.iter().take(order + 1).skip(1) {
                let ak_f = ak as f32;
                re_a += ak_f * c_k;
                im_a -= ak_f * s_k;
                let next_c = c_k * cos_step - s_k * sin_step;
                let next_s = s_k * cos_step + c_k * sin_step;
                c_k = next_c;
                s_k = next_s;
            }
            let a_mag = libm::hypotf(re_a, im_a).max(MIN_LPC_DENOM_MAG);
            let omega_de = omega_lpc.max(omega_floor);
            let (sin_w, cos_w) = libm::sincosf(omega_de);
            let deemph_denom =
                libm::hypotf(1.0 - preemph * cos_w, preemph * sin_w).max(MIN_LPC_DENOM_MAG);
            let lpc_mag = (gain / (a_mag * deemph_denom)).max(POWER_SPECTRUM_FLOOR);
            let lpc_lm = libm::logf(lpc_mag).clamp(LOG_MAG_CLAMP_MIN, LOG_MAG_CLAMP_MAX);
            scratch.raw_lpc[b] = lpc_lm;
            if (LPC_ALIGN_MIN_HZ..=LPC_ALIGN_MAX_HZ).contains(&freq) {
                diff_sum += ct_v - lpc_lm;
                diff_cnt += 1;
            }
        } else {
            scratch.raw_lpc[b] = ct_v;
        }
    }
    let level_offset = if diff_cnt > 0 {
        diff_sum / (diff_cnt as f32)
    } else {
        0.0
    };

    for (b, slot) in ct_log_mag.iter_mut().enumerate() {
        let freq = (b as f32) * bin_hz;
        let ap_taper =
            1.0 - ((freq - ALLPOLE_TAPER_START_HZ) / ALLPOLE_TAPER_SPAN_HZ).clamp(0.0, 1.0);
        let w_lpc = HYBRID_ALLPOLE_WEIGHT * ap_taper;
        let w_ct = 1.0 - w_lpc;
        let aligned_lpc = scratch.raw_lpc[b] + level_offset;
        *slot = (w_lpc * aligned_lpc + w_ct * (*slot)).clamp(LOG_MAG_CLAMP_MIN, LOG_MAG_CLAMP_MAX);
    }
    apply_band_edge_rolloffs(ct_log_mag, sr, local_f0);
}

fn apply_band_edge_rolloffs(ct_log_mag: &mut [f32], sr: f32, local_f0: f32) {
    let n_fft = (ct_log_mag.len() - 1) * 2;
    let bin_hz = sr / (n_fft as f32);
    let hp_cutoff = (SUB_F0_HP_FRAC * local_f0).max(48.0);
    let lp_cutoff = SPEECH_BAND_CUTOFF_HZ.min(NYQUIST_SAFE_FRAC * sr);
    let lp_span = SPEECH_BAND_ROLLOFF_HZ.min((0.5 * sr - lp_cutoff).max(120.0));
    for (b, slot) in ct_log_mag.iter_mut().enumerate() {
        let freq = (b as f32) * bin_hz;
        let hp_taper = if freq < hp_cutoff {
            SUB_F0_HP_ATTEN_LOG * (1.0 - freq / hp_cutoff)
        } else {
            0.0
        };
        let stop_taper = if freq > lp_cutoff {
            let u = ((freq - lp_cutoff) / lp_span).clamp(0.0, 1.0);
            SPEECH_STOPBAND_ATTEN_LOG * u
        } else {
            0.0
        };
        let warmth_shelf = if freq > SINGING_WARMTH_START_HZ {
            let u = ((freq - SINGING_WARMTH_START_HZ) / SINGING_WARMTH_SPAN_HZ).clamp(0.0, 1.0);
            SINGING_WARMTH_ATTEN_LOG * u
        } else {
            0.0
        };
        *slot = (*slot + hp_taper + warmth_shelf + stop_taper)
            .clamp(LOG_MAG_CLAMP_MIN, LOG_MAG_CLAMP_MAX);
    }
}

/// Finds the sub-sample neighbor offset `(best_offset_samples, normalized_corr)` via integer scan
/// plus 3-point parabolic refinement so fractional periods never create fake HF residual noise.
#[must_use]
fn best_subsample_neighbor_offset(
    src: &[f32],
    cur_win: &[f32],
    weights: &[f32],
    nominal_center: f32,
    half_len: usize,
    max_delta: isize,
    cur_energy: f32,
) -> (f32, f32) {
    let n = src.len() as isize;
    let h = half_len as isize;
    let nom_i = libm::roundf(nominal_center) as isize;
    let mut best_d = 0_isize;
    let mut best_sc = f32::NEG_INFINITY;
    let mut scores = [f32::NEG_INFINITY; (2 * AP_NEIGHBOR_SEARCH_MAX as usize) + 3];

    for d in -max_delta..=max_delta {
        let c = nom_i + d;
        if c - h < 1 || c + h >= n - 1 {
            continue;
        }
        let start = (c - h) as usize;
        let src_slice = &src[start..start + cur_win.len()];
        let mut dot = 0.0_f32;
        let mut energy = 0.0_f32;
        for ((&s_val, &w_val), &cw_val) in src_slice.iter().zip(weights).zip(cur_win) {
            let cand = s_val * w_val;
            dot += cw_val * cand;
            energy += cand * cand;
        }
        let sc = dot / libm::sqrtf((energy * cur_energy).max(POWER_SPECTRUM_FLOOR));
        let slot_idx = (d + max_delta) as usize;
        if slot_idx < scores.len() {
            scores[slot_idx] = sc;
        }
        if sc > best_sc {
            best_sc = sc;
            best_d = d;
        }
    }

    let mut frac = 0.0_f32;
    if best_d > -max_delta && best_d < max_delta {
        let idx = (best_d + max_delta) as usize;
        let (y0, y1, y2) = (scores[idx - 1], scores[idx], scores[idx + 1]);
        if y0.is_finite() && y1.is_finite() && y2.is_finite() {
            let denom = 2.0 * (2.0 * y1 - y0 - y2);
            if denom.abs() > 1.0e-7 {
                frac = ((y0 - y2) / denom).clamp(-0.5, 0.5);
            }
        }
    }
    ((nom_i + best_d) as f32 + frac, best_sc.clamp(0.0, 1.0))
}

#[must_use]
pub(super) fn analyze_aperiodicity_frame<F: FftImpl>(
    src: &[f32],
    sr: f32,
    (center, f0, voiced): (usize, f32, f32),
    scratch: &mut FftScratch,
) -> Vec<f32> {
    let n_fft = F::SIZE;
    let half_n = n_fft / 2;
    let bin_hz = sr / (n_fft as f32);
    if voiced < AP_MIN_VOICED_GATE {
        return alloc::vec![1.0_f32; half_n + 1];
    }

    let t0_f = (sr / f0).max(MIN_WINDOW_HALF_SAMPLES as f32);
    let t0 = libm::roundf(t0_f) as usize;
    let max_half = (half_n - 1).max(MIN_WINDOW_HALF_SAMPLES);
    let half_len =
        (libm::roundf(AP_WINDOW_PERIODS * t0_f) as usize).clamp(MIN_WINDOW_HALF_SAMPLES, max_half);
    let max_delta = (libm::roundf(AP_SEARCH_PERIOD_FRAC * t0_f) as isize)
        .clamp(AP_NEIGHBOR_SEARCH_MIN, AP_NEIGHBOR_SEARCH_MAX);
    let margin = t0 + half_len + (max_delta as usize) + 3;

    if center < margin || center + margin >= src.len() {
        return (0..=half_n)
            .map(|b| {
                let f = (b as f32) * bin_hz;
                let base =
                    ((f - AP_FALLBACK_START_HZ) / AP_FALLBACK_SPAN_HZ).clamp(0.0, AP_FALLBACK_MAX);
                base * voiced + (1.0 - voiced)
            })
            .collect();
    }

    let win_len = (2 * half_len + 1).min(n_fft);
    let inv_half = core::f32::consts::PI / (half_len as f32);
    scratch.weights.clear();
    scratch.cur_win.clear();
    let cur_start = center - half_len;
    let mut cur_energy = 0.0_f32;
    for k in 0..win_len {
        let rel = (k as isize - half_len as isize) as f32;
        let w = f32::midpoint(1.0, libm::cosf(rel * inv_half));
        let cw = src[cur_start + k] * w;
        cur_energy += cw * cw;
        scratch.weights.push(w);
        scratch.cur_win.push(cw);
    }

    let (prev_center_f, corr_prev) = best_subsample_neighbor_offset(
        src,
        &scratch.cur_win,
        &scratch.weights,
        (center as f32) - t0_f,
        half_len,
        max_delta,
        cur_energy,
    );
    let (next_center_f, corr_next) = best_subsample_neighbor_offset(
        src,
        &scratch.cur_win,
        &scratch.weights,
        (center as f32) + t0_f,
        half_len,
        max_delta,
        cur_energy,
    );
    let prev_start_f = prev_center_f - (half_len as f32);
    let next_start_f = next_center_f - (half_len as f32);
    let mean_corr = f32::midpoint(corr_prev, corr_next);
    let asp_relax = ((AP_ASPIRATED_CORR_HI - mean_corr) / AP_ASPIRATED_CORR_SPAN).clamp(0.0, 1.0);
    let low_mid_cap = AP_LOW_MID_CAP + asp_relax * (AP_ASPIRATED_CAP - AP_LOW_MID_CAP);

    scratch.buf_a.fill(Complex::new(0.0, 0.0));
    scratch.buf_b.fill(Complex::new(0.0, 0.0));
    for k in 0..win_len {
        let kf = k as f32;
        let cur_v = scratch.cur_win[k];
        let prev_v = sample_linear(src, prev_start_f + kf);
        let next_v = sample_linear(src, next_start_f + kf);
        let neigh = f32::midpoint(prev_v, next_v) * scratch.weights[k];
        scratch.buf_a[k] = Complex::new(cur_v, 0.0);
        scratch.buf_b[k] = Complex::new(cur_v - neigh, 0.0);
    }
    F::forward(&mut scratch.buf_a);
    F::forward(&mut scratch.buf_b);

    for b in 0..=half_n {
        let ca = scratch.buf_a[b];
        let cb = scratch.buf_b[b];
        scratch.p_sig[b] = (ca.re * ca.re + ca.im * ca.im).max(POWER_SPECTRUM_FLOOR);
        scratch.p_noise[b] =
            (AP_RESIDUAL_VAR_NORM * (cb.re * cb.re + cb.im * cb.im)).max(POWER_SPECTRUM_FLOOR);
    }
    let smooth_rad = (AP_BAND_SMOOTH_HZ / bin_hz).max(2.0);
    boxcar_smooth_fractional_in_place(&mut scratch.p_sig, smooth_rad, &mut scratch.prefix);
    boxcar_smooth_fractional_in_place(&mut scratch.p_noise, smooth_rad, &mut scratch.prefix);

    (0..=half_n)
        .map(|b| {
            let f = (b as f32) * bin_hz;
            let raw = libm::sqrtf(
                (scratch.p_noise[b] / scratch.p_sig[b].max(POWER_SPECTRUM_FLOOR))
                    .clamp(0.0, AP_MAX_RAW),
            );
            let hp = ((f - AP_HP_START_HZ) / AP_HP_SPAN_HZ).clamp(0.0, 1.0);
            let cap = if f < AP_LOW_MID_CUTOFF_HZ {
                low_mid_cap
            } else if f < AP_HIGH_MID_CUTOFF_HZ {
                AP_HIGH_MID_CAP.max(low_mid_cap)
            } else {
                AP_TOP_CAP
            };
            let shaped = (raw * hp).min(cap);
            shaped * voiced + (1.0 - voiced)
        })
        .collect()
}
